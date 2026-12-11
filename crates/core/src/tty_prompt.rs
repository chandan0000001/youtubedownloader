use anyhow::Result;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TtyPromptOutcome {
    Line(String),
    InterruptedByWake,
    Quit,
    FallbackToStandardPrompt,
}

/// Whether this platform supports keystroke-aware raw terminal prompt interruption
/// for immediate idle notifications. On targets without raw-wake support (e.g., Windows
/// without an extra console-input dependency), callers fall back to `dialoguer::Input`
/// and display pending background notifications at the next safe UI boundary.
pub const fn supports_async_prompt_wake() -> bool {
    cfg!(unix)
}

/// Read an interactive terminal line while watching an external wakeup receiver.
///
/// On Unix TTYs, if a wakeup arrives while the user has NOT started typing
/// (`buf.is_empty()`), this erases the idle prompt line and returns
/// `InterruptedByWake`. If the user has already typed partial input, the wakeup
/// is ignored so partially typed text is never corrupted.
///
/// On non-Unix targets (including Windows), this immediately returns
/// `FallbackToStandardPrompt` so the caller uses standard `dialoguer::Input`
/// and renders background notifications safely at command/download boundaries.
#[cfg(unix)]
pub async fn read_line_with_wake(
    prompt_display: String,
    wake_rx: tokio::sync::oneshot::Receiver<()>,
) -> Result<TtyPromptOutcome> {
    use std::io::Write as _;
    use std::os::unix::io::RawFd;
    use std::sync::Arc;

    struct TermiosRestoreGuard {
        fd: RawFd,
        orig: libc::termios,
        active: bool,
    }

    impl Drop for TermiosRestoreGuard {
        fn drop(&mut self) {
            if self.active {
                unsafe {
                    libc::tcsetattr(self.fd, libc::TCSANOW, &self.orig);
                }
            }
        }
    }

    struct PipeFdGuard(RawFd, RawFd);
    impl Drop for PipeFdGuard {
        fn drop(&mut self) {
            unsafe {
                if self.0 >= 0 {
                    libc::close(self.0);
                }
                if self.1 >= 0 {
                    libc::close(self.1);
                }
            }
        }
    }

    let mut pipefds = [-1i32; 2];
    if unsafe { libc::pipe2(pipefds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
        anyhow::bail!(std::io::Error::last_os_error());
    }
    let rd_fd = pipefds[0];
    let wr_fd = pipefds[1];
    let pipe_guard = Arc::new(PipeFdGuard(rd_fd, wr_fd));

    let pipe_for_wake = pipe_guard.clone();
    let wake_task = tokio::spawn(async move {
        let _keep_alive = pipe_for_wake;
        if wake_rx.await.is_ok() {
            let b = [1u8; 1];
            unsafe {
                libc::write(wr_fd, b.as_ptr() as *const libc::c_void, 1);
            }
        }
    });

    let pipe_for_blocking = pipe_guard;
    let res = tokio::task::spawn_blocking(move || -> Result<TtyPromptOutcome> {
        let _keep_alive = pipe_for_blocking;
        let fd = libc::STDIN_FILENO;
        let mut orig: libc::termios = unsafe { std::mem::zeroed() };
        if unsafe { libc::tcgetattr(fd, &mut orig) } != 0 {
            anyhow::bail!(std::io::Error::last_os_error());
        }
        let mut raw = orig;
        raw.c_lflag &= !(libc::ICANON | libc::ECHO | libc::ISIG);
        raw.c_iflag &= !(libc::IXON | libc::ICRNL);
        raw.c_cc[libc::VMIN] = 1;
        raw.c_cc[libc::VTIME] = 0;

        let mut term_guard = TermiosRestoreGuard {
            fd,
            orig,
            active: false,
        };
        if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &raw) } != 0 {
            anyhow::bail!(std::io::Error::last_os_error());
        }
        term_guard.active = true;

        {
            let mut err = std::io::stderr().lock();
            let _ = write!(err, "{prompt_display}");
            let _ = err.flush();
        }

        let mut buf = String::new();
        let mut pending_utf8 = Vec::<u8>::new();
        let mut in_esc = false;
        let mut esc_seq = Vec::<u8>::new();

        loop {
            let mut pfds = [
                libc::pollfd {
                    fd,
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: rd_fd,
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            let pr = unsafe { libc::poll(pfds.as_mut_ptr(), 2, -1) };
            if pr < 0 {
                if unsafe { *libc::__errno_location() } == libc::EINTR {
                    continue;
                }
                return Err(std::io::Error::last_os_error().into());
            }

            if (pfds[1].revents & libc::POLLIN) != 0 {
                let mut drain = [0u8; 32];
                let _ = unsafe {
                    libc::read(rd_fd, drain.as_mut_ptr() as *mut libc::c_void, drain.len())
                };
                if buf.is_empty() && pending_utf8.is_empty() {
                    let mut err = std::io::stderr().lock();
                    let _ = write!(err, "\r\x1b[2K");
                    let _ = err.flush();
                    return Ok(TtyPromptOutcome::InterruptedByWake);
                }
            }

            if (pfds[0].revents & (libc::POLLIN | libc::POLLHUP)) != 0 {
                let mut byte_buf = [0u8; 128];
                let n = unsafe {
                    libc::read(
                        fd,
                        byte_buf.as_mut_ptr() as *mut libc::c_void,
                        byte_buf.len(),
                    )
                };
                if n <= 0 {
                    let mut err = std::io::stderr().lock();
                    let _ = writeln!(err);
                    return Ok(TtyPromptOutcome::Quit);
                }
                for &b in &byte_buf[..n as usize] {
                    if in_esc {
                        if esc_seq.is_empty() && !matches!(b, b'[' | b'O' | b']') {
                            in_esc = false;
                            esc_seq.clear();
                        } else {
                            esc_seq.push(b);
                            if ((0x40..=0x7e).contains(&b) && esc_seq.len() > 1)
                                || esc_seq.len() > 16
                            {
                                in_esc = false;
                                esc_seq.clear();
                            }
                            continue;
                        }
                    }
                    match b {
                        0x1b => {
                            in_esc = true;
                            esc_seq.clear();
                        }
                        b'\r' | b'\n' => {
                            let mut err = std::io::stderr().lock();
                            let _ = write!(err, "\r\n");
                            let _ = err.flush();
                            return Ok(TtyPromptOutcome::Line(buf));
                        }
                        0x03 => {
                            let mut err = std::io::stderr().lock();
                            let _ = write!(err, "^C\r\n");
                            let _ = err.flush();
                            return Ok(TtyPromptOutcome::Quit);
                        }
                        0x04 => {
                            if buf.is_empty() {
                                let mut err = std::io::stderr().lock();
                                let _ = write!(err, "\r\n");
                                let _ = err.flush();
                                return Ok(TtyPromptOutcome::Quit);
                            }
                        }
                        0x7f | 0x08 => {
                            pending_utf8.clear();
                            if buf.pop().is_some() {
                                let mut err = std::io::stderr().lock();
                                let _ = write!(err, "\x08 \x08");
                                let _ = err.flush();
                            }
                        }
                        0x15 => {
                            pending_utf8.clear();
                            let count = buf.chars().count();
                            buf.clear();
                            if count > 0 {
                                let mut err = std::io::stderr().lock();
                                for _ in 0..count {
                                    let _ = write!(err, "\x08 \x08");
                                }
                                let _ = err.flush();
                            }
                        }
                        _ if b < 0x20 => {}
                        _ => {
                            pending_utf8.push(b);
                            if let Ok(s) = std::str::from_utf8(&pending_utf8) {
                                buf.push_str(s);
                                let mut err = std::io::stderr().lock();
                                let _ = write!(err, "{s}");
                                let _ = err.flush();
                                pending_utf8.clear();
                            } else if pending_utf8.len() >= 4 {
                                pending_utf8.clear();
                            }
                        }
                    }
                }
            }
        }
    })
    .await?;

    wake_task.abort();
    res
}

#[cfg(not(unix))]
pub async fn read_line_with_wake(
    _prompt_display: String,
    _wake_rx: tokio::sync::oneshot::Receiver<()>,
) -> Result<TtyPromptOutcome> {
    Ok(TtyPromptOutcome::FallbackToStandardPrompt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_prompt_platform_contract_matches_os() {
        let (_tx, rx) = tokio::sync::oneshot::channel::<()>();
        if supports_async_prompt_wake() {
            assert_eq!(std::env::consts::FAMILY, "unix");
            drop(rx);
        } else {
            let outcome = read_line_with_wake("Media URL".into(), rx).await.unwrap();
            assert_eq!(outcome, TtyPromptOutcome::FallbackToStandardPrompt);
        }
    }
}
