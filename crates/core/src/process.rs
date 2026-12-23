use std::collections::VecDeque;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::watch;

const MAX_STDERR_BYTES: usize = 64 * 1024;
const MAX_STDOUT_BYTES: usize = 64 * 1024 * 1024; // JSON metadata cap (64 MB for rich YouTube / playlist dumps)
const MAX_STREAM_LINE_BYTES: usize = 64 * 1024;
const PIPE_DRAIN_AFTER_EXIT_TIMEOUT: Duration = Duration::from_secs(2);

async fn drain_task_bounded<T>(mut handle: tokio::task::JoinHandle<T>, fallback: T) -> T {
    match tokio::time::timeout(PIPE_DRAIN_AFTER_EXIT_TIMEOUT, &mut handle).await {
        Ok(Ok(val)) => val,
        Ok(Err(_)) => fallback,
        Err(_) => {
            handle.abort();
            fallback
        }
    }
}

pub fn default_metadata_timeout() -> Duration {
    let secs = std::env::var("PROTUBE_METADATA_TIMEOUT_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(45)
        .clamp(5, 300);
    Duration::from_secs(secs)
}

pub fn default_inactivity_timeout() -> Duration {
    let secs = std::env::var("PROTUBE_INACTIVITY_TIMEOUT_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(120)
        .clamp(15, 3600);
    Duration::from_secs(secs)
}

/// Bounded tail buffer that retains only the most recent `cap` bytes without unbounded growth.
pub struct BoundedTailBuffer {
    cap: usize,
    buf: VecDeque<u8>,
}

impl BoundedTailBuffer {
    pub fn new(cap: usize) -> Self {
        Self {
            cap,
            buf: VecDeque::with_capacity(cap.min(4096)),
        }
    }

    pub fn push_line(&mut self, line: &str) {
        for &b in line.as_bytes() {
            if self.buf.len() >= self.cap {
                self.buf.pop_front();
            }
            self.buf.push_back(b);
        }
        if self.buf.len() >= self.cap {
            self.buf.pop_front();
        }
        self.buf.push_back(b'\n');
    }

    pub fn into_string_lossy(self) -> String {
        let vec: Vec<u8> = self.buf.into_iter().collect();
        String::from_utf8_lossy(&vec).to_string()
    }
}

/// Read lines up to `max_bytes` total without accumulating unbounded memory.
async fn read_bounded_lines<R: AsyncRead + Unpin>(reader: R, max_bytes: usize) -> Result<String> {
    let mut reader = reader;
    let mut chunk = [0u8; 8192];
    let mut captured = Vec::with_capacity(max_bytes.min(64 * 1024));
    let mut truncated = false;
    loop {
        let count = reader.read(&mut chunk).await?;
        if count == 0 {
            break;
        }
        let available = max_bytes.saturating_sub(captured.len());
        let keep = available.min(count);
        captured.extend_from_slice(&chunk[..keep]);
        truncated |= keep < count;
    }
    if truncated {
        tracing::debug!(
            "Subprocess output exceeded {max_bytes} byte cap; tail/extra lines discarded"
        );
    }
    Ok(String::from_utf8_lossy(&captured).into_owned())
}

async fn read_tail_lines<R: AsyncRead + Unpin>(reader: R, cap: usize) -> String {
    let mut reader = reader;
    let mut chunk = [0u8; 8192];
    let mut tail = VecDeque::with_capacity(cap.min(4096));
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(count) => {
                for byte in &chunk[..count] {
                    if tail.len() >= cap {
                        tail.pop_front();
                    }
                    if cap > 0 {
                        tail.push_back(*byte);
                    }
                }
            }
        }
    }
    String::from_utf8_lossy(&tail.into_iter().collect::<Vec<_>>()).into_owned()
}

/// Read and drain one line while retaining at most `max_bytes`, including when a
/// subprocess emits a huge line without a newline.
async fn read_capped_line<R: tokio::io::AsyncBufRead + Unpin>(
    reader: &mut R,
    max_bytes: usize,
) -> std::io::Result<Option<String>> {
    let mut captured = Vec::with_capacity(max_bytes.min(4096));
    let mut saw_data = false;
    loop {
        let (consume, ended) = {
            let available = reader.fill_buf().await?;
            if available.is_empty() {
                return if saw_data {
                    Ok(Some(String::from_utf8_lossy(&captured).into_owned()))
                } else {
                    Ok(None)
                };
            }
            let line_end = available.iter().position(|b| *b == b'\n');
            let consume = line_end.map_or(available.len(), |idx| idx + 1);
            let content_len = line_end.unwrap_or(available.len());
            let keep = content_len.min(max_bytes.saturating_sub(captured.len()));
            captured.extend_from_slice(&available[..keep]);
            (consume, line_end.is_some())
        };
        saw_data |= consume > 0;
        reader.consume(consume);
        if ended {
            return Ok(Some(String::from_utf8_lossy(&captured).into_owned()));
        }
    }
}

pub fn configure_isolated_command(cmd: &mut Command) {
    cmd.kill_on_drop(true);
    #[cfg(unix)]
    {
        // Place child and all descendants (e.g. FFmpeg) into their own process group
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }
}

#[cfg(windows)]
pub struct WindowsJobGuard {
    handle: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
unsafe impl Send for WindowsJobGuard {}
#[cfg(windows)]
unsafe impl Sync for WindowsJobGuard {}

#[cfg(windows)]
impl WindowsJobGuard {
    pub fn attach_child(child: &Child) -> Option<Self> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
            SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };

        let proc_handle = child.raw_handle()?;
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return None;
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 || AssignProcessToJobObject(job, proc_handle as _) == 0 {
                CloseHandle(job);
                return None;
            }
            Some(Self { handle: job })
        }
    }
}

#[cfg(windows)]
impl Drop for WindowsJobGuard {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.handle);
        }
    }
}

/// Gracefully terminate a managed process and its entire descendant tree (e.g. yt-dlp + FFmpeg),
/// then forcefully kill and reap so no zombies or orphaned descendants remain.
pub async fn terminate_process_tree(child: &mut Child) {
    let Some(pid) = child.id() else {
        let _ = child.wait().await;
        return;
    };

    #[cfg(unix)]
    {
        let pgid = -(pid as libc::pid_t);
        // Send graceful SIGTERM to process group first
        unsafe {
            libc::kill(pgid, libc::SIGTERM);
        }
        let exited = tokio::time::timeout(Duration::from_millis(1500), child.wait()).await;
        // Always sweep the entire process group (including bridge or child workers) with SIGKILL
        unsafe {
            libc::kill(pgid, libc::SIGKILL);
        }
        if exited.is_ok() {
            return;
        }
        let _ = child.kill().await;
        let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
    }

    #[cfg(windows)]
    {
        let mut kill_cmd = Command::new("taskkill");
        kill_cmd
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let _ = tokio::time::timeout(Duration::from_secs(3), kill_cmd.status()).await;
        let _ = child.kill().await;
        let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
    }
}

pub async fn run_bounded_output(
    cmd: Command,
    timeout: Duration,
    cancel_rx: Option<watch::Receiver<bool>>,
    shutdown_rx: Option<watch::Receiver<bool>>,
) -> Result<(String, String)> {
    run_bounded_output_sandboxed(cmd, timeout, cancel_rx, shutdown_rx, None).await
}

/// Execute a short-lived command (e.g. metadata extraction or ffprobe) with optional OS sandbox,
/// concurrent bounded stdout/stderr consumption, timeout, and cancellation + shutdown support.
pub async fn run_bounded_output_sandboxed(
    mut cmd: Command,
    timeout: Duration,
    mut cancel_rx: Option<watch::Receiver<bool>>,
    mut shutdown_rx: Option<watch::Receiver<bool>>,
    sandbox: Option<&crate::sandbox::SubprocessSandboxSpec>,
) -> Result<(String, String)> {
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(spec) = sandbox {
        cmd.kill_on_drop(true);
        let prog = Path::new(cmd.as_std().get_program()).to_path_buf();
        crate::sandbox::configure_sandboxed_command(&mut cmd, spec, Some(&prog))?;
    } else {
        configure_isolated_command(&mut cmd);
    }

    let mut child = cmd.spawn().context("failed to spawn subprocess")?;
    #[cfg(windows)]
    let _job_guard = WindowsJobGuard::attach_child(&child);

    let stdout = child.stdout.take().context("capture stdout")?;
    let stderr = child.stderr.take().context("capture stderr")?;

    let out_task = tokio::spawn(read_bounded_lines(stdout, MAX_STDOUT_BYTES));
    let err_task = tokio::spawn(read_tail_lines(stderr, MAX_STDERR_BYTES));

    let sleep = tokio::time::sleep(timeout);
    tokio::pin!(sleep);

    let wait_res = loop {
        tokio::select! {
            status = child.wait() => {
                break status.map_err(anyhow::Error::from);
            }
            _ = &mut sleep => {
                terminate_process_tree(&mut child).await;
                let _ = drain_task_bounded(out_task, Ok(String::new())).await;
                let _ = drain_task_bounded(err_task, String::new()).await;
                bail!("Subprocess timed out after {}s", timeout.as_secs());
            }
            _ = async {
                match cancel_rx.as_mut() {
                    Some(rx) => { let _ = rx.changed().await; }
                    None => std::future::pending::<()>().await,
                }
            } => {
                if cancel_rx.as_ref().is_some_and(|r| *r.borrow()) {
                    terminate_process_tree(&mut child).await;
                    let _ = drain_task_bounded(out_task, Ok(String::new())).await;
                    let _ = drain_task_bounded(err_task, String::new()).await;
                    bail!("Cancelled by user");
                }
            }
            _ = async {
                match shutdown_rx.as_mut() {
                    Some(rx) => { let _ = rx.changed().await; }
                    None => std::future::pending::<()>().await,
                }
            } => {
                if shutdown_rx.as_ref().is_some_and(|r| *r.borrow()) {
                    terminate_process_tree(&mut child).await;
                    let _ = drain_task_bounded(out_task, Ok(String::new())).await;
                    let _ = drain_task_bounded(err_task, String::new()).await;
                    bail!("Aborted due to ProTube shutdown");
                }
            }
        }
    };

    let status = wait_res?;
    let out_str = drain_task_bounded(out_task, Ok(String::new())).await?;
    let err_str = drain_task_bounded(err_task, String::new()).await;

    if !status.success() {
        if crate::storage_coord::is_disk_full_message(&err_str) {
            bail!(
                "No space left on device ({}): {}",
                status,
                last_non_empty_line(&err_str)
            );
        }
        bail!(
            "Subprocess exited with {}: {}",
            status,
            last_non_empty_line(&err_str)
        );
    }

    Ok((out_str, err_str))
}

pub async fn run_streaming_lines<F>(
    cmd: Command,
    inactivity_timeout: Duration,
    cancel_rx: watch::Receiver<bool>,
    shutdown_rx: watch::Receiver<bool>,
    on_stdout_line: F,
) -> Result<String>
where
    F: FnMut(&str),
{
    run_streaming_lines_sandboxed(
        cmd,
        inactivity_timeout,
        cancel_rx,
        shutdown_rx,
        None,
        on_stdout_line,
    )
    .await
}

/// Execute a long-running streaming command (like `yt-dlp` downloads) consuming stdout lines
/// and bounded stderr concurrently, resetting an inactivity watchdog on every line emitted.
pub async fn run_streaming_lines_sandboxed<F>(
    mut cmd: Command,
    inactivity_timeout: Duration,
    mut cancel_rx: watch::Receiver<bool>,
    mut shutdown_rx: watch::Receiver<bool>,
    sandbox: Option<&crate::sandbox::SubprocessSandboxSpec>,
    mut on_stdout_line: F,
) -> Result<String>
where
    F: FnMut(&str),
{
    if *cancel_rx.borrow() {
        bail!("Cancelled by user");
    }
    if *shutdown_rx.borrow() {
        bail!("Aborted due to ProTube shutdown");
    }

    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(spec) = sandbox {
        cmd.kill_on_drop(true);
        let prog = Path::new(cmd.as_std().get_program()).to_path_buf();
        crate::sandbox::configure_sandboxed_command(&mut cmd, spec, Some(&prog))?;
    } else {
        configure_isolated_command(&mut cmd);
    }

    let mut child = cmd.spawn().context("failed to spawn subprocess")?;
    #[cfg(windows)]
    let _job_guard = WindowsJobGuard::attach_child(&child);

    let stdout = child.stdout.take().context("capture stdout")?;
    let stderr = child.stderr.take().context("capture stderr")?;

    let mut out_reader = BufReader::new(stdout);
    let mut err_reader = BufReader::new(stderr);
    let mut err_tail = BoundedTailBuffer::new(MAX_STDERR_BYTES);

    let mut out_closed = false;
    let mut err_closed = false;
    let deadline = tokio::time::sleep(inactivity_timeout);
    tokio::pin!(deadline);

    while !out_closed || !err_closed {
        tokio::select! {
            _ = cancel_rx.changed() => {
                if *cancel_rx.borrow() {
                    terminate_process_tree(&mut child).await;
                    bail!("Cancelled by user");
                }
            }
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    terminate_process_tree(&mut child).await;
                    bail!("Aborted due to ProTube shutdown");
                }
            }
            _ = &mut deadline => {
                terminate_process_tree(&mut child).await;
                bail!("Download stalled (no subprocess activity for {}s)", inactivity_timeout.as_secs());
            }
            line = read_capped_line(&mut out_reader, MAX_STREAM_LINE_BYTES), if !out_closed => {
                match line {
                    Ok(Some(text)) => {
                        deadline.as_mut().reset(tokio::time::Instant::now() + inactivity_timeout);
                        on_stdout_line(&text);
                    }
                    Ok(None) => out_closed = true,
                    Err(e) => {
                        terminate_process_tree(&mut child).await;
                        bail!("stdout read error: {e}");
                    }
                }
            }
            eline = read_capped_line(&mut err_reader, MAX_STREAM_LINE_BYTES), if !err_closed => {
                match eline {
                    Ok(Some(text)) => {
                        deadline.as_mut().reset(tokio::time::Instant::now() + inactivity_timeout);
                        err_tail.push_line(&text);
                        on_stdout_line(&text);
                    }
                    Ok(None) => err_closed = true,
                    Err(_) => err_closed = true,
                }
            }
        }
    }

    let status = match tokio::time::timeout(Duration::from_secs(10), child.wait()).await {
        Ok(res) => res.context("wait for subprocess")?,
        Err(_) => {
            terminate_process_tree(&mut child).await;
            bail!("Subprocess failed to exit after closing output streams");
        }
    };
    let stderr_text = err_tail.into_string_lossy();
    if !status.success() {
        if crate::storage_coord::is_disk_full_message(&stderr_text) {
            bail!(
                "No space left on device: {}",
                last_non_empty_line(&stderr_text)
            );
        }
        bail!("{}", last_non_empty_line(&stderr_text));
    }
    Ok(stderr_text)
}

pub fn cleanup_partial_artifacts(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            if matches!(ext, "part" | "ytdl" | "temp") {
                std::fs::remove_file(&path).ok();
            }
        }
    }
}

fn last_non_empty_line(text: &str) -> String {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    for line in lines.iter().rev() {
        if let Some(rest) = line.strip_prefix("ERROR:") {
            return rest.trim().to_string();
        }
    }
    lines
        .last()
        .copied()
        .unwrap_or("Subprocess failed with no output")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_bounded_tail_buffer_caps_memory() {
        let mut buf = BoundedTailBuffer::new(32);
        for i in 0..100 {
            buf.push_line(&format!("line_{i:03}_payload"));
        }
        let s = buf.into_string_lossy();
        assert!(s.len() <= 32);
        assert!(s.contains("line_099"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn test_cancellation_kills_process_tree() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "sleep 30 & wait"]);
        let (tx, rx) = watch::channel(false);
        let (_stx, srx) = watch::channel(false);

        let cancel_trigger = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(120)).await;
            let _ = tx.send(true);
        });

        let res = run_bounded_output(cmd, Duration::from_secs(10), Some(rx), Some(srx)).await;
        cancel_trigger.await.unwrap();
        assert!(res.is_err());
        assert!(res.unwrap_err().to_string().contains("Cancelled"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn test_metadata_timeout_terminates_hanging_process() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "sleep 15"]);
        let res = run_bounded_output(cmd, Duration::from_millis(150), None, None).await;
        assert!(res.is_err());
        assert!(res.unwrap_err().to_string().contains("timed out"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn test_large_stderr_does_not_hang_or_oom() {
        let mut cmd = Command::new("sh");
        cmd.args([
            "-c",
            "awk 'BEGIN { for (i=0; i<20000; i++) print \"ERR_LINE_\" i \"_PADDING_DATA\" > \"/dev/stderr\"; print \"{\\\"ok\\\":true}\" }'",
        ]);
        let res = run_bounded_output(cmd, Duration::from_secs(5), None, None).await;
        assert!(res.is_ok());
        let (out, err) = res.unwrap();
        assert!(out.contains("\"ok\":true"));
        assert!(err.len() <= MAX_STDERR_BYTES);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn test_large_json_stdout_over_8mb_is_not_truncated() {
        let mut cmd = tokio::process::Command::new("sh");
        cmd.args([
            "-c",
            "awk 'BEGIN { printf \"{\\\"items\\\":[0\"; for (i=1; i<=1200000; i++) printf \",\" i; printf \"]}\" }'",
        ]);
        let (out, _) = run_bounded_output(cmd, Duration::from_secs(10), None, None)
            .await
            .expect("10+ MB JSON stdout should succeed");
        assert!(
            out.len() > 8 * 1024 * 1024,
            "expected > 8 MiB payload, got {} bytes",
            out.len()
        );
        assert!(out.ends_with("]}"));
    }
}

#[cfg(test)]
mod progress_stream_tests {
    #[tokio::test]
    async fn stdout_and_stderr_are_both_delivered() {
        let mut command;
        #[cfg(unix)]
        {
            command = tokio::process::Command::new("sh");
            command.args(["-c", "echo OUT; echo DL_PROG >&2"]);
        }
        #[cfg(windows)]
        {
            command = tokio::process::Command::new("cmd");
            command.args(["/C", "echo OUT & echo DL_PROG 1>&2"]);
        }
        let (_cancel, cancel) = tokio::sync::watch::channel(false);
        let (_shutdown, shutdown) = tokio::sync::watch::channel(false);
        let mut lines = Vec::new();
        super::run_streaming_lines(
            command,
            std::time::Duration::from_secs(5),
            cancel,
            shutdown,
            |line| lines.push(line.to_string()),
        )
        .await
        .unwrap();
        assert!(lines.iter().any(|line| line.trim() == "OUT"));
        assert!(lines.iter().any(|line| line.trim() == "DL_PROG"));
    }
}
