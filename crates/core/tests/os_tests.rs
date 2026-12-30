use std::time::Duration;

use protube_core::detector::sanitize_filename;
use protube_core::models::{DownloadMediaType, InputKind, IsolationMode, IsolationTier};
use protube_core::path_guard::*;
use protube_core::paths::display_path;
use protube_core::process::*;
use protube_core::sandbox::*;
use protube_core::tty_prompt::*;
use tokio::process::Command;
use tokio::sync::watch;

// ─── Sandbox tests ────────────────────────────────────────────────────────────

#[test]
fn test_probe_sandbox_capabilities_and_strict_policy_preflight() {
    let caps = probe_sandbox_capabilities();
    assert!(!caps.platform.is_empty());
    // Auto and BestEffort always succeed preflight regardless of container vs bare-metal host
    assert!(enforce_policy_preflight(IsolationMode::Auto, true).is_ok());
    assert!(enforce_policy_preflight(IsolationMode::BestEffort, false).is_ok());

    let res = enforce_policy_preflight(IsolationMode::Strict, true);
    if caps.hard_os_net_isolation_for_downloads == IsolationTier::StrictOs {
        assert!(res.is_ok());
    } else {
        assert!(res.is_err());
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn test_landlock_denies_write_outside_stage_dir() {
    let caps = probe_sandbox_capabilities();
    if caps.landlock_abi.is_none() {
        return;
    }
    let tmp = std::env::temp_dir().join(format!("protube_ll_{}", uuid::Uuid::new_v4()));
    let stage = tmp.join("stage");
    let outside = tmp.join("outside_forbidden");
    std::fs::create_dir_all(&stage).unwrap();
    std::fs::create_dir_all(&outside).unwrap();

    let forbidden_file = outside.join("escape.txt");
    let allowed_file = stage.join("ok.txt");

    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(format!(
        "echo ok > '{}' && (! echo pwn > '{}')",
        allowed_file.display(),
        forbidden_file.display()
    ));
    let spec = SubprocessSandboxSpec {
        profile: SandboxProfile::AirgappedMediaTool,
        stage_dir: stage.clone(),
        readonly_paths: vec![],
        mode: IsolationMode::Auto,
    };
    let out = protube_core::process::run_bounded_output_sandboxed(
        cmd,
        std::time::Duration::from_secs(10),
        None,
        None,
        Some(&spec),
    )
    .await;
    assert!(
        out.is_ok(),
        "Landlock child must write inside stage & fail writing outside: {out:?}"
    );
    assert!(allowed_file.exists());
    assert!(!forbidden_file.exists());

    std::fs::remove_dir_all(&tmp).ok();
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn test_strict_netns_large_stdout_and_timeout_no_fd_deadlock() {
    use std::time::Duration;
    let caps = probe_sandbox_capabilities();
    if caps.hard_os_net_isolation_for_downloads != IsolationTier::StrictOs {
        return;
    }
    let proxy = protube_core::net_guard::SsrfConnectProxy::start_with_unix_bridge()
        .await
        .unwrap();
    let sock = proxy.unix_socket_path().unwrap().to_path_buf();
    let tmp = std::env::temp_dir().join(format!("protube_fd_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();

    // Emit >256 KB (>64 KB pipe buffer) while bridge is running in the same netns/pgid.
    let mut cmd = Command::new("sh");
    cmd.args([
        "-c",
        "python3 -c 'import sys; sys.stdout.write(\"{\\\"payload\\\":\\\"\" + \"A\"*262144 + \"\\\"}\")'",
    ]);
    let spec = SubprocessSandboxSpec {
        profile: SandboxProfile::NetworkProxyOnly {
            unix_bridge_path: sock.clone(),
        },
        stage_dir: tmp.clone(),
        readonly_paths: vec![],
        mode: IsolationMode::Strict,
    };
    let (out, _err) = protube_core::process::run_bounded_output_sandboxed(
        cmd,
        Duration::from_secs(10),
        None,
        None,
        Some(&spec),
    )
    .await
    .expect("Large stdout with strict bridge must complete without Command::spawn/pipe deadlock");
    assert!(out.len() > 262144);

    // Also ensure a stalled child inside strict netns times out promptly and cleans up pgid.
    let mut stall_cmd = Command::new("sh");
    stall_cmd.args(["-c", "sleep 30"]);
    let stall_spec = SubprocessSandboxSpec {
        profile: SandboxProfile::NetworkProxyOnly {
            unix_bridge_path: sock,
        },
        stage_dir: tmp.clone(),
        readonly_paths: vec![],
        mode: IsolationMode::Strict,
    };
    let t0 = std::time::Instant::now();
    let stall_res = protube_core::process::run_bounded_output_sandboxed(
        stall_cmd,
        Duration::from_millis(300),
        None,
        None,
        Some(&stall_spec),
    )
    .await;
    assert!(stall_res.is_err());
    assert!(
        t0.elapsed() < Duration::from_secs(5),
        "Timeout should fire promptly even with strict bridge running"
    );

    std::fs::remove_dir_all(&tmp).ok();
}

// ─── Path guard tests ─────────────────────────────────────────────────────────

#[test]
fn test_remote_blocks_traversal_and_absolute_paths() {
    let base = std::env::temp_dir().join(format!("protube_path_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&base).unwrap();

    assert!(resolve_output_dir(&base, Some("/etc"), RequestOrigin::Remote).is_err());
    assert!(resolve_output_dir(&base, Some("../escape"), RequestOrigin::Remote).is_err());
    assert!(resolve_output_dir(&base, Some("sub/../../escape"), RequestOrigin::Remote).is_err());

    let sub = resolve_output_dir(&base, Some("music/albums"), RequestOrigin::Remote).unwrap();
    assert!(sub.starts_with(std::fs::canonicalize(&base).unwrap()));

    std::fs::remove_dir_all(&base).ok();
}

#[cfg(unix)]
#[test]
fn test_remote_blocks_symlink_escape() {
    let base = std::env::temp_dir().join(format!("protube_sym_{}", uuid::Uuid::new_v4()));
    let outside = std::env::temp_dir().join(format!("protube_out_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&base).unwrap();
    std::fs::create_dir_all(&outside).unwrap();

    let link = base.join("escape_link");
    std::os::unix::fs::symlink(&outside, &link).unwrap();

    assert!(resolve_output_dir(&base, Some("escape_link"), RequestOrigin::Remote).is_err());
    assert!(resolve_output_dir(&base, Some("escape_link/nested"), RequestOrigin::Remote).is_err());

    std::fs::remove_dir_all(&base).ok();
    std::fs::remove_dir_all(&outside).ok();
}

#[test]
fn test_reserve_unique_file_path_no_overwrite() {
    let base = std::env::temp_dir().join(format!("protube_uniq_{}", uuid::Uuid::new_v4()));
    let p1 = reserve_unique_file_path(&base, "video [1080p]", "mp4").unwrap();
    let p2 = reserve_unique_file_path(&base, "video [1080p]", "mp4").unwrap();
    assert_ne!(p1, p2);
    assert!(p2.file_name().unwrap().to_string_lossy().contains("(1)"));
    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn test_platform_folders_creation_deletion_recovery_and_file_conflict() {
    let tmp = std::env::temp_dir().join(format!("protube_plat_{}", uuid::Uuid::new_v4()));
    let root = tmp.join("ProDownloader");

    let yt = resolve_platform_download_dir(
        &root,
        InputKind::YoutubeVideo,
        DownloadMediaType::Video,
        true,
    )
    .unwrap();
    assert_eq!(yt.file_name().unwrap(), "YouTube");
    assert!(yt.is_dir());

    let ig = resolve_platform_download_dir(
        &root,
        InputKind::Instagram,
        DownloadMediaType::Original,
        true,
    )
    .unwrap();
    assert_eq!(ig.file_name().unwrap(), "Instagram");

    let tw =
        resolve_platform_download_dir(&root, InputKind::Twitter, DownloadMediaType::Original, true)
            .unwrap();
    assert_eq!(tw.file_name().unwrap(), "X");

    let mu = resolve_platform_download_dir(
        &root,
        InputKind::YoutubeMusic,
        DownloadMediaType::Audio,
        true,
    )
    .unwrap();
    assert_eq!(mu.file_name().unwrap(), "Music");

    // Flat mode
    let flat = resolve_platform_download_dir(
        &root,
        InputKind::YoutubeVideo,
        DownloadMediaType::Video,
        false,
    )
    .unwrap();
    assert_eq!(flat, std::fs::canonicalize(&root).unwrap());

    // User deletes entire ProDownloader tree -> next download recreates cleanly
    std::fs::remove_dir_all(&root).unwrap();
    assert!(!root.exists());
    let recreated = resolve_platform_download_dir(
        &root,
        InputKind::YoutubeVideo,
        DownloadMediaType::Video,
        true,
    )
    .unwrap();
    assert!(recreated.is_dir());

    // User accidentally creates a file where a subfolder should be -> clean error
    std::fs::remove_dir_all(&recreated).unwrap();
    std::fs::write(&recreated, b"not a dir").unwrap();
    assert!(resolve_platform_download_dir(
        &root,
        InputKind::YoutubeVideo,
        DownloadMediaType::Video,
        true
    )
    .is_err());

    std::fs::remove_dir_all(&tmp).ok();
}

#[cfg(unix)]
#[test]
fn test_playlist_contained_subdir_blocks_symlinks_and_escapes() {
    let tmp = std::env::temp_dir().join(format!("protube_pldir_{}", uuid::Uuid::new_v4()));
    let approved = tmp.join("YouTube");
    let outside = tmp.join("OutsideSecret");
    std::fs::create_dir_all(&approved).unwrap();
    std::fs::create_dir_all(&outside).unwrap();

    // Legitimate playlist folder succeeds and stays inside approved root
    let ok_dir = resolve_contained_subdir(&approved, "My ../ Cool: Playlist").unwrap();
    assert!(ok_dir.starts_with(std::fs::canonicalize(&approved).unwrap()));
    assert!(ok_dir.is_dir());

    // Pre-planted symlink pointing outside must be rejected
    let safe_name = sanitize_filename("Evil Playlist");
    let link_path = approved.join(&safe_name);
    std::os::unix::fs::symlink(&outside, &link_path).unwrap();
    assert!(resolve_contained_subdir(&approved, "Evil Playlist").is_err());

    // Even an intra-root symlink pointing to another dir inside approved is rejected strictly
    let sibling = approved.join("LegitTarget");
    std::fs::create_dir_all(&sibling).unwrap();
    let sym_in = approved.join("SymLinkInside");
    std::os::unix::fs::symlink(&sibling, &sym_in).unwrap();
    assert!(resolve_contained_subdir(&approved, "SymLinkInside").is_err());

    std::fs::remove_dir_all(&tmp).ok();
}

#[test]
fn test_publish_staged_file_atomic_no_overwrite_and_rejects_symlinks() {
    let tmp = std::env::temp_dir().join(format!("protube_pub_{}", uuid::Uuid::new_v4()));
    let stage = ensure_private_staging_dir(&tmp.join("stage")).unwrap();
    let dest = tmp.join("dest");
    std::fs::create_dir_all(&dest).unwrap();

    let s1 = stage.join("one.bin");
    let s2 = stage.join("two.bin");
    std::fs::write(&s1, b"first-video").unwrap();
    std::fs::write(&s2, b"second-video").unwrap();

    let p1 = publish_staged_file(&s1, &dest, "Movie", "mp4").unwrap();
    assert_eq!(std::fs::read(&p1).unwrap(), b"first-video");
    assert!(!s1.exists());

    // Same stem collides cleanly without overwriting p1
    let p2 = publish_staged_file(&s2, &dest, "Movie", "mp4").unwrap();
    assert_ne!(p1, p2);
    assert_eq!(std::fs::read(&p1).unwrap(), b"first-video");
    assert_eq!(std::fs::read(&p2).unwrap(), b"second-video");

    #[cfg(unix)]
    {
        let link_src = stage.join("bad_link.bin");
        std::os::unix::fs::symlink(&p1, &link_src).unwrap();
        assert!(publish_staged_file(&link_src, &dest, "Evil", "mp4").is_err());

        let outside = tmp.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        let sym_dest = tmp.join("sym_dest");
        std::os::unix::fs::symlink(&outside, &sym_dest).unwrap();
        let s3 = stage.join("three.bin");
        std::fs::write(&s3, b"x").unwrap();
        assert!(publish_staged_file(&s3, &sym_dest, "Movie", "mp4").is_err());
    }

    std::fs::remove_dir_all(&tmp).ok();
}

// ─── Paths tests ──────────────────────────────────────────────────────────────

#[test]
fn extended_paths_are_only_changed_for_display() {
    assert_eq!(
        display_path(r"\\?\C:\Users\a\file.mp4"),
        r"C:\Users\a\file.mp4"
    );
    assert_eq!(
        display_path(r"\\?\UNC\server\share\file"),
        r"\\server\share\file"
    );
    assert_eq!(display_path("/tmp/file"), "/tmp/file");
}

// ─── Process tests ────────────────────────────────────────────────────────────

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
    run_streaming_lines(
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

// ─── TTY prompt tests ─────────────────────────────────────────────────────────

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
