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

/// Handle returned by [`spawn_enter_watcher`]. Dropping it cancels watching cleanly
/// so background reader threads never accumulate or block Tokio runtime teardown.
pub struct EnterWatcherHandle {
    #[cfg(unix)]
    wake_wr_fd: std::os::unix::io::RawFd,
    #[cfg(unix)]
    join: Option<std::thread::JoinHandle<()>>,
}

impl Drop for EnterWatcherHandle {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            if self.wake_wr_fd >= 0 {
                let b = [1u8; 1];
                unsafe {
                    libc::write(self.wake_wr_fd, b.as_ptr() as *const libc::c_void, 1);
                    libc::close(self.wake_wr_fd);
                }
                self.wake_wr_fd = -1;
            }
            if let Some(join) = self.join.take() {
                let _ = join.join();
            }
        }
        #[cfg(not(unix))]
        {
            let mut slot = non_unix_enter_sender()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            *slot = None;
        }
    }
}

#[cfg(not(unix))]
fn non_unix_enter_sender(
) -> &'static std::sync::Mutex<Option<tokio::sync::mpsc::UnboundedSender<()>>> {
    static TX_SLOT: std::sync::OnceLock<
        std::sync::Mutex<Option<tokio::sync::mpsc::UnboundedSender<()>>>,
    > = std::sync::OnceLock::new();
    TX_SLOT.get_or_init(|| std::sync::Mutex::new(None))
}

/// Spawn a cancellable watcher that notifies on `Enter` keystrokes without using
/// `tokio::io::stdin()` (which cannot be cancelled on Tokio runtime shutdown).
pub fn spawn_enter_watcher() -> (
    Option<EnterWatcherHandle>,
    tokio::sync::mpsc::UnboundedReceiver<()>,
) {
    #[cfg(unix)]
    {
        spawn_unix_enter_watcher_for_fd(libc::STDIN_FILENO)
    }
    #[cfg(not(unix))]
    {
        use std::sync::atomic::{AtomicBool, Ordering};
        static THREAD_SPAWNED: AtomicBool = AtomicBool::new(false);

        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        {
            let mut slot = non_unix_enter_sender()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            *slot = Some(tx);
        }

        if THREAD_SPAWNED
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            let res = std::thread::Builder::new()
                .name("protube-pairing-enter".to_string())
                .spawn(move || {
                    let stdin = std::io::stdin();
                    let mut line = String::new();
                    loop {
                        line.clear();
                        match stdin.read_line(&mut line) {
                            Ok(0) | Err(_) => break,
                            Ok(_) => {
                                let guard = non_unix_enter_sender()
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner());
                                if let Some(active_tx) = guard.as_ref() {
                                    let _ = active_tx.send(());
                                }
                            }
                        }
                    }
                    THREAD_SPAWNED.store(false, Ordering::Release);
                });
            if res.is_err() {
                THREAD_SPAWNED.store(false, Ordering::Release);
            }
        }

        (Some(EnterWatcherHandle {}), rx)
    }
}

#[cfg(unix)]
fn spawn_unix_enter_watcher_for_fd(
    input_fd: std::os::unix::io::RawFd,
) -> (
    Option<EnterWatcherHandle>,
    tokio::sync::mpsc::UnboundedReceiver<()>,
) {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let mut pipefds = [-1i32; 2];
    if unsafe { libc::pipe2(pipefds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
        return (None, rx);
    }
    let wake_rd_fd = pipefds[0];
    let wake_wr_fd = pipefds[1];

    let join = match std::thread::Builder::new()
        .name("protube-pairing-enter".to_string())
        .spawn(move || {
            let mut fds = [
                libc::pollfd {
                    fd: input_fd,
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: wake_rd_fd,
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            let mut buf = [0u8; 256];
            loop {
                fds[0].revents = 0;
                fds[1].revents = 0;
                let rc = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
                if rc < 0 {
                    let err = std::io::Error::last_os_error();
                    if err.kind() == std::io::ErrorKind::Interrupted {
                        continue;
                    }
                    break;
                }
                if fds[1].revents != 0 {
                    break;
                }
                if (fds[0].revents & libc::POLLIN) != 0 {
                    let n = unsafe {
                        libc::read(input_fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len())
                    };
                    if n == 0 {
                        break;
                    }
                    if n < 0 {
                        let err = std::io::Error::last_os_error();
                        if matches!(
                            err.kind(),
                            std::io::ErrorKind::Interrupted | std::io::ErrorKind::WouldBlock
                        ) {
                            continue;
                        }
                        break;
                    }
                    if buf[..n as usize].iter().any(|&b| b == b'\n' || b == b'\r')
                        && tx.send(()).is_err()
                    {
                        break;
                    }
                } else if (fds[0].revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL)) != 0 {
                    break;
                }
            }
            unsafe {
                libc::close(wake_rd_fd);
            }
        }) {
        Ok(h) => h,
        Err(_) => {
            unsafe {
                libc::close(wake_rd_fd);
                libc::close(wake_wr_fd);
            }
            return (None, rx);
        }
    };

    (
        Some(EnterWatcherHandle {
            wake_wr_fd,
            join: Some(join),
        }),
        rx,
    )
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

    #[cfg(unix)]
    #[test]
    fn test_enter_watcher_stops_cleanly_without_orphan_threads() {
        let mut fds = [-1i32; 2];
        assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
        let rd = fds[0];
        let wr = fds[1];

        let (handle, mut rx) = spawn_unix_enter_watcher_for_fd(rd);
        let handle = handle.expect("unix enter watcher should spawn");

        // Writing Enter notifies the receiver immediately.
        assert_eq!(
            unsafe { libc::write(wr, b"\n".as_ptr() as *const libc::c_void, 1) },
            1
        );
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        rt.block_on(async {
            tokio::time::timeout(std::time::Duration::from_secs(2), rx.recv())
                .await
                .expect("Enter notification must arrive promptly")
                .expect("Enter notification channel must be open");
        });

        // Dropping handle while write end stays open must wake poll() and join immediately
        // without leaking the worker thread.
        let started = std::time::Instant::now();
        drop(handle);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "EnterWatcherHandle drop took too long: {:?}",
            started.elapsed()
        );
        assert!(rx.try_recv().is_err());

        unsafe {
            libc::close(rd);
            libc::close(wr);
        }
    }
}
