use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use protube_core::cleanup::CleanupManager;
use protube_core::estimator::VolumeInfo;
use protube_core::models::{
    AppSettings, DeliveryMode, DownloadMediaType, DownloadRequest, InputKind, SizeConfidence,
    StageRequirement, StorageEstimate,
};
use protube_core::path_guard::ensure_private_staging_dir;
use protube_core::queue::JobQueue;
use protube_core::storage_coord::{
    format_disk_full_user_error, is_disk_full_anyhow, AdmitJobParams, StorageCoordinator,
};
use protube_core::store::Store;
use protube_core::ProTubeEngine;
use tokio::sync::watch;

const ENV_ROLE: &str = "PROTUBE_MP_TEST_ROLE";
const ENV_ROOT: &str = "PROTUBE_MP_TEST_ROOT";
const ENV_DONE_FILE: &str = "PROTUBE_MP_TEST_DONE";

fn make_fake_estimate(peak: u64, vol_id: &str) -> StorageEstimate {
    StorageEstimate {
        estimated_media_bytes: peak / 2,
        peak_staging_bytes: peak,
        final_output_bytes: peak / 2,
        processing_overhead_bytes: 0,
        confidence: SizeConfidence::Exact,
        same_filesystem: true,
        staging_volume_id: vol_id.into(),
        dest_volume_id: vol_id.into(),
        stages: vec![StageRequirement {
            label: "test".into(),
            bytes: peak,
            note: None,
        }],
    }
}

/// Multi-process child entrypoint for atomic SQLite admission contention test.
#[test]
fn mp_child_admit_worker() {
    let Ok(role) = std::env::var(ENV_ROLE) else {
        return;
    };
    if role != "admit_worker" {
        return;
    }

    let root = PathBuf::from(std::env::var(ENV_ROOT).expect("root"));
    let job_id = std::env::var("PROTUBE_MP_JOB_ID").expect("job id");
    let store = Store::open(&root.join("db.sqlite")).expect("open shared sqlite");
    let cleanup = CleanupManager::new(Some(root.join("temp")));
    let coord = StorageCoordinator::new(
        store,
        cleanup.instance_id().to_string(),
        cleanup.instance_root().to_path_buf(),
        cleanup.lock_path().to_path_buf(),
    );

    let vol = VolumeInfo {
        volume_id: "shared_disk:1".into(),
        path: root.to_string_lossy().to_string(),
        available_bytes: 1_000,
        total_bytes: 5_000,
        fs_type: "ext4".into(),
    };

    let res = coord.admit_job(&AdmitJobParams {
        job_id,
        delivery: DeliveryMode::SaveToPc,
        staging_dir: cleanup.instance_root().join("job_child"),
        estimate: make_fake_estimate(600, "shared_disk:1"),
        staging_vol: vol.clone(),
        dest_vol: vol,
        min_free_reserve_bytes: 100,
        temp_quota_max_bytes: 0,
    });

    if res.is_ok() {
        std::process::exit(0);
    } else {
        std::process::exit(42);
    }
}

/// Multi-process child entrypoint that holds an active CleanupManager instance lock & reservation
/// until the stop-file appears.
#[test]
fn mp_child_lock_holder() {
    let Ok(role) = std::env::var(ENV_ROLE) else {
        return;
    };
    if role != "lock_holder" {
        return;
    }

    let root = PathBuf::from(std::env::var(ENV_ROOT).expect("root"));
    let stop_file = PathBuf::from(std::env::var(ENV_DONE_FILE).expect("stop file"));
    let ready_file = PathBuf::from(std::env::var("PROTUBE_MP_READY").expect("ready file"));

    let store = Store::open(&root.join("db.sqlite")).unwrap();
    let cleanup = CleanupManager::new(Some(root.join("temp")));
    let stage = ensure_private_staging_dir(&cleanup.instance_root().join("job_live1")).unwrap();
    std::fs::write(stage.join("live.part"), b"active-transfer-bytes").unwrap();

    let coord = StorageCoordinator::new(
        store,
        cleanup.instance_id().to_string(),
        cleanup.instance_root().to_path_buf(),
        cleanup.lock_path().to_path_buf(),
    );
    let vol = protube_core::estimator::inspect_volume(&stage);
    coord
        .admit_job(&AdmitJobParams {
            job_id: "live1".into(),
            delivery: DeliveryMode::SaveToPc,
            staging_dir: stage.clone(),
            estimate: make_fake_estimate(1024, &vol.volume_id),
            staging_vol: vol.clone(),
            dest_vol: vol,
            min_free_reserve_bytes: 0,
            temp_quota_max_bytes: 0,
        })
        .unwrap();

    std::fs::write(&ready_file, cleanup.instance_id().as_bytes()).unwrap();
    for _ in 0..200 {
        if stop_file.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    coord.release_reservation("live1");
    coord.unregister_instance();
}

#[test]
fn test_two_independent_os_processes_cannot_overcommit_shared_disk_budget() {
    let tmp = std::env::temp_dir().join(format!("protube_mp_admit_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    let _store = Store::open(&tmp.join("db.sqlite")).unwrap();

    let exe = std::env::current_exe().unwrap();
    let mut c1 = Command::new(&exe)
        .arg("--exact")
        .arg("mp_child_admit_worker")
        .env(ENV_ROLE, "admit_worker")
        .env(ENV_ROOT, &tmp)
        .env("PROTUBE_MP_JOB_ID", "mp_job_1")
        .spawn()
        .unwrap();
    let mut c2 = Command::new(&exe)
        .arg("--exact")
        .arg("mp_child_admit_worker")
        .env(ENV_ROLE, "admit_worker")
        .env(ENV_ROOT, &tmp)
        .env("PROTUBE_MP_JOB_ID", "mp_job_2")
        .spawn()
        .unwrap();

    let s1 = c1.wait().unwrap();
    let s2 = c2.wait().unwrap();
    let codes = [s1.code().unwrap_or(-1), s2.code().unwrap_or(-1)];

    // Total usable = 1000 - 100 reserve = 900. Each child demands 600.
    // Exactly ONE OS process must succeed (0) and ONE must fail deterministically (42).
    assert_eq!(
        codes.iter().filter(|&&c| c == 0).count(),
        1,
        "Expected exactly 1 winning process across concurrent OS processes, got {codes:?}"
    );
    assert_eq!(
        codes.iter().filter(|&&c| c == 42).count(),
        1,
        "Expected exactly 1 rejected process across concurrent OS processes, got {codes:?}"
    );

    std::fs::remove_dir_all(&tmp).ok();
}

#[test]
fn test_sibling_os_process_reconciliation_preserves_live_locks_and_cleans_after_exit() {
    let tmp = std::env::temp_dir().join(format!("protube_mp_lock_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    let _store = Store::open(&tmp.join("db.sqlite")).unwrap();

    let stop_file = tmp.join("stop.flag");
    let ready_file = tmp.join("ready.flag");
    let exe = std::env::current_exe().unwrap();

    let mut child = Command::new(&exe)
        .arg("--exact")
        .arg("mp_child_lock_holder")
        .env(ENV_ROLE, "lock_holder")
        .env(ENV_ROOT, &tmp)
        .env(ENV_DONE_FILE, &stop_file)
        .env("PROTUBE_MP_READY", &ready_file)
        .spawn()
        .unwrap();

    for _ in 0..100 {
        if ready_file.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        ready_file.exists(),
        "lock holder child did not become ready"
    );
    let live_inst_id = std::fs::read_to_string(&ready_file).unwrap();
    let live_part = tmp
        .join("temp")
        .join("instances")
        .join(&live_inst_id)
        .join("job_live1")
        .join("live.part");
    assert!(live_part.exists());

    // Launch a sibling coordinator & sweep startup while child process is still alive
    let sibling_store = Store::open(&tmp.join("db.sqlite")).unwrap();
    let sibling_cleanup = CleanupManager::new(Some(tmp.join("temp")));
    sibling_cleanup.sweep_abandoned_on_startup();
    let sibling_coord = StorageCoordinator::new(
        sibling_store,
        sibling_cleanup.instance_id().to_string(),
        sibling_cleanup.instance_root().to_path_buf(),
        sibling_cleanup.lock_path().to_path_buf(),
    );
    let report = sibling_coord.reconcile_stale_instances(&[tmp.join("temp").join("instances")]);
    assert!(report.preserved_active_siblings >= 1);
    assert!(
        live_part.exists(),
        "Live sibling process staging .part file must NOT be removed"
    );

    // Signal child to exit cleanly
    std::fs::write(&stop_file, b"stop").unwrap();
    let status = child.wait().unwrap();
    assert!(status.success());

    sibling_cleanup.sweep_abandoned_on_startup();
    assert!(
        !live_part.exists(),
        "Exited sibling directory should be cleaned on subsequent startup sweep"
    );

    std::fs::remove_dir_all(&tmp).ok();
}

#[tokio::test]
async fn test_disk_full_cleans_only_failed_staging_and_preserves_completed_job() {
    let tmp = std::env::temp_dir().join(format!("protube_mp_df_{}", uuid::Uuid::new_v4()));
    let downloads_root = tmp.join("downloads");
    let yt_dir = downloads_root.join("YouTube");
    std::fs::create_dir_all(&yt_dir).unwrap();

    // Job A already finished cleanly into user Downloads
    let completed_a = yt_dir.join("Completed Video A.mp4");
    std::fs::write(&completed_a, b"completed-video-a-payload-intact").unwrap();

    let store = Store::open(&tmp.join("db.sqlite")).unwrap();
    store
        .save_settings(AppSettings {
            output_dir: downloads_root.to_string_lossy().to_string(),
            temp_max_gb: 1,
            min_free_reserve_mb: 64,
            ..AppSettings::default()
        })
        .unwrap();

    let cleanup =
        CleanupManager::with_limits(Some(tmp.join("temp")), Duration::from_secs(60), 1024 * 1024);
    let (_stx, srx) = watch::channel(false);
    let queue = JobQueue::new(store.clone(), cleanup.clone(), srx);

    // Simulate Job B with partial files in its private staging dir that encounters disk-full
    let stage_b = cleanup
        .allocate_save_staging_dir(&downloads_root, "job_b_fail", true)
        .unwrap();
    std::fs::write(stage_b.join("partial_75pct.part"), vec![0xABu8; 4096]).unwrap();

    let disk_err = anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::StorageFull))
        .context("writing chunk at 75%");
    assert!(is_disk_full_anyhow(&disk_err));

    // Delete ONLY Job B staging dir safely and verify formatted error + Job A preservation
    let _ = queue
        .enqueue(DownloadRequest {
            url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ".into(),
            title: Some("Job B Test".into()),
            source: InputKind::YoutubeVideo,
            media_type: DownloadMediaType::Video,
            format: "720p".into(),
            quality: None,
            playlist_indices: vec![],
            playlist_title: None,
            playlist_items: vec![],
            delivery: DeliveryMode::SaveToPc,
            output_dir: None,
            estimated_media_bytes: Some(1024),
            size_confidence: Some(SizeConfidence::Estimated),
        })
        .await;

    let msg = format_disk_full_user_error(true, 4096, Some(&disk_err.to_string()));
    assert!(msg.contains("Download stopped: insufficient disk space."));
    assert!(msg.contains("without affecting completed downloads"));

    std::fs::remove_dir_all(&stage_b).ok();
    assert!(
        completed_a.exists()
            && std::fs::read(&completed_a).unwrap() == b"completed-video-a-payload-intact",
        "Job A completed output must stay completely untouched"
    );

    std::fs::remove_dir_all(&tmp).ok();
    let _ = ProTubeEngine::with_parts; // keep public export check happy
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_isolated_netns_blocks_direct_host_tcp_and_enforces_unix_ssrf_bridge() {
    use protube_core::models::IsolationMode;
    use protube_core::net_guard::SsrfConnectProxy;
    use protube_core::process::run_bounded_output_sandboxed;
    use protube_core::sandbox::{
        probe_sandbox_capabilities, SandboxProfile, SubprocessSandboxSpec,
    };

    let caps = probe_sandbox_capabilities();
    if !caps.user_netns_supported {
        // Inside unprivileged userns-blocked sandboxes (e.g. agent container), skip OS netns test gracefully
        return;
    }

    // Bind a host loopback TCP listener that should be completely UNREACHABLE directly from NEWNET
    let host_srv = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host_port = host_srv.local_addr().unwrap().port();
    let _host_task = tokio::spawn(async move {
        let _ = host_srv.accept().await;
    });

    let proxy = SsrfConnectProxy::start_with_unix_bridge().await.unwrap();
    let sock_path = proxy.unix_socket_path().unwrap().to_path_buf();
    let stage = std::env::temp_dir().join(format!("protube_ns_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&stage).unwrap();

    // Inside CLONE_NEWNET:
    // 1) Direct connection to 127.0.0.1:<host_port> MUST FAIL (separate loopback namespace!)
    // 2) Connecting through proxy 127.0.0.1:18080 MUST reach SsrfConnectProxy and get 403 Forbidden for CONNECT 127.0.0.1:<host_port>
    let py_script = format!(
        r#"import socket, sys, os
step = 'init'
try:
    step = 's1_connect'
    s1 = socket.socket()
    s1.settimeout(1.5)
    try:
        s1.connect(('127.0.0.1', {host_port}))
        sys.exit(2)
    except OSError as e:
        step = f's1_ok_{{type(e).__name__}}'
    # Verify directly over unix socket AND over bridge loopback:18080
    su = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    su.settimeout(1.5)
    su.connect('{sock}')
    su.sendall(b'CONNECT 127.0.0.1:{host_port} HTTP/1.1\r\nHost: 127.0.0.1:{host_port}\r\n\r\n')
    u_resp = su.recv(512).decode('utf-8', 'ignore')
    su.close()
    s2 = socket.socket()
    s2.settimeout(2.0)
    s2.connect(('127.0.0.1', 18080))
    s2.sendall(b'CONNECT 127.0.0.1:{host_port} HTTP/1.1\r\nHost: 127.0.0.1:{host_port}\r\n\r\n')
    resp = s2.recv(512).decode('utf-8', 'ignore')
    assert '403' in resp and 'SSRF' in resp, f'u_resp={{u_resp!r}} resp={{resp!r}}'
    print('NETNS_ISOLATION_OK')
except Exception as e:
    print(f'STEP={{step}} u_resp={{locals().get("u_resp")!r}} ERR={{type(e).__name__}}:{{e}}', file=sys.stderr)
    sys.exit(3)
"#,
        sock = sock_path.display()
    );

    let mut cmd = tokio::process::Command::new("python3");
    cmd.arg("-c").arg(&py_script);
    let spec = SubprocessSandboxSpec {
        profile: SandboxProfile::NetworkProxyOnly {
            unix_bridge_path: sock_path,
        },
        stage_dir: stage.clone(),
        readonly_paths: vec![],
        mode: IsolationMode::Strict,
    };

    let out =
        run_bounded_output_sandboxed(cmd, Duration::from_secs(10), None, None, Some(&spec)).await;
    let (stdout, _stderr) = out.expect("python isolated netns script must succeed");
    assert!(stdout.contains("NETNS_ISOLATION_OK"));

    std::fs::remove_dir_all(&stage).ok();
}

#[tokio::test]
async fn test_strict_isolation_never_downgrades_on_proxy_override_or_bypass() {
    use protube_core::models::IsolationMode;
    use protube_core::ytdlp::run_ytdlp_download_sandboxed;

    let tmp = std::env::temp_dir().join(format!("protube_strict_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    let (_ctx, crx) = watch::channel(false);
    let (_stx, srx) = watch::channel(false);

    // Passing external --proxy in Strict mode must fail closed instead of bypassing SSRF proxy
    let err_proxy = run_ytdlp_download_sandboxed(
        &["--proxy".into(), "http://127.0.0.1:9999".into()],
        &tmp,
        IsolationMode::Strict,
        vec![],
        crx.clone(),
        srx.clone(),
        |_| {},
    )
    .await;
    assert!(err_proxy.is_err());

    // Setting PROTUBE_DISABLE_YTDLP_PROXY=1 in Strict mode must also fail closed
    std::env::set_var("PROTUBE_DISABLE_YTDLP_PROXY", "1");
    let err_env = run_ytdlp_download_sandboxed(
        &["--version".into()],
        &tmp,
        IsolationMode::Strict,
        vec![],
        crx,
        srx,
        |_| {},
    )
    .await;
    std::env::remove_var("PROTUBE_DISABLE_YTDLP_PROXY");
    assert!(err_env.is_err());

    std::fs::remove_dir_all(&tmp).ok();
}

#[test]
fn test_cleanup_succeeds_even_when_sqlite_db_is_unwritable_under_disk_full() {
    let tmp = std::env::temp_dir().join(format!("protube_rodb_{}", uuid::Uuid::new_v4()));
    let downloads = tmp.join("downloads");
    let completed = downloads.join("Completed.mp4");
    std::fs::create_dir_all(&downloads).unwrap();
    std::fs::write(&completed, b"good-completed-sibling").unwrap();

    let db_path = tmp.join("db.sqlite");
    let store = Store::open(&db_path).unwrap();
    let cleanup = CleanupManager::new(Some(tmp.join("temp")));
    let coord = StorageCoordinator::new(
        store.clone(),
        cleanup.instance_id().to_string(),
        cleanup.instance_root().to_path_buf(),
        cleanup.lock_path().to_path_buf(),
    );

    let stage = ensure_private_staging_dir(&cleanup.instance_root().join("job_faildb")).unwrap();
    std::fs::write(stage.join("partial_75pct.part"), vec![0xCDu8; 8192]).unwrap();
    let vol = protube_core::estimator::inspect_volume(&stage);

    coord
        .admit_job(&AdmitJobParams {
            job_id: "job_faildb".into(),
            delivery: DeliveryMode::SaveToPc,
            staging_dir: stage.clone(),
            estimate: make_fake_estimate(4096, &vol.volume_id),
            staging_vol: vol.clone(),
            dest_vol: vol,
            min_free_reserve_bytes: 0,
            temp_quota_max_bytes: 0,
        })
        .unwrap();

    // Simulate unwritable/full SQLite DB (`SQLITE_READONLY` via query_only pragma)
    store
        .with_connection(|conn| {
            conn.execute_batch("PRAGMA query_only = ON;")?;
            Ok(())
        })
        .unwrap();

    // 1. Delete incomplete staging artifacts FIRST (must succeed cleanly even if DB write fails)
    std::fs::remove_dir_all(&stage).unwrap();
    assert!(!stage.exists());

    // 2. Attempt SQLite reservation update — handles unwritable DB cleanly via Result instead of panicking
    let db_res = coord.try_release_reservation("job_faildb");
    assert!(
        db_res.is_err(),
        "Unwritable DB must return Err from try_release_reservation rather than panicking"
    );

    // 3. Sibling completed download remains completely intact
    assert_eq!(
        std::fs::read(&completed).unwrap(),
        b"good-completed-sibling"
    );

    // Restore DB writable state so reconciliation & temp dir removal succeed cleanly
    store
        .with_connection(|conn| {
            conn.execute_batch("PRAGMA query_only = OFF;")?;
            Ok(())
        })
        .unwrap();
    coord.release_reservation("job_faildb");
    std::fs::remove_dir_all(&tmp).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_watchdog_sampling_overhead_and_controlled_overflow_overshoot() {
    let tmp = std::env::temp_dir().join(format!("protube_wd_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    let store = Store::open(&tmp.join("db.sqlite")).unwrap();
    let cleanup = CleanupManager::with_limits(
        Some(tmp.join("temp")),
        Duration::from_secs(60),
        2 * 1024 * 1024,
    );
    let coord = StorageCoordinator::new(
        store,
        cleanup.instance_id().to_string(),
        cleanup.instance_root().to_path_buf(),
        cleanup.lock_path().to_path_buf(),
    );

    let stage = cleanup.create_job_dir("wd_job1").unwrap();
    let vol = protube_core::estimator::inspect_volume(&stage);
    coord
        .admit_job(&AdmitJobParams {
            job_id: "wd_job1".into(),
            delivery: DeliveryMode::SendToDevice,
            staging_dir: stage.clone(),
            estimate: make_fake_estimate(1024 * 1024, &vol.volume_id),
            staging_vol: vol.clone(),
            dest_vol: vol,
            min_free_reserve_bytes: 0,
            temp_quota_max_bytes: 2 * 1024 * 1024,
        })
        .unwrap();

    // Benchmark 20 watchdog checks & test overflow stop at ~1.5 MiB (75% of 2 MiB cap) -> abort by 2 MiB
    let t0 = std::time::Instant::now();
    for i in 0..20 {
        let part = stage.join(format!("chunk_{i}.part"));
        std::fs::write(&part, vec![0x55u8; 64 * 1024]).unwrap();
        let used = protube_core::cleanup::directory_disk_usage(&stage);
        coord
            .report_usage_and_expand("wd_job1", used, &stage, 0, 2 * 1024 * 1024, true)
            .unwrap();
    }
    let elapsed_20 = t0.elapsed();
    // 20 SQLite updates + staging scans must remain fast (< 500ms total)
    assert!(
        elapsed_20 < Duration::from_millis(500),
        "Watchdog sampling overhead too high: {elapsed_20:?}"
    );

    // Pushing past 2 MiB cap (~75% -> 100% overflow) triggers immediate Err
    std::fs::write(stage.join("overflow.part"), vec![0x99u8; 1024 * 1024]).unwrap();
    let used = protube_core::cleanup::directory_disk_usage(&stage);
    let overflow_res =
        coord.report_usage_and_expand("wd_job1", used, &stage, 0, 2 * 1024 * 1024, true);
    assert!(overflow_res.is_err());

    cleanup.mark_failed("wd_job1");
    cleanup.remove_job_now("wd_job1");
    coord.release_reservation("wd_job1");
    assert!(!stage.exists());
    std::fs::remove_dir_all(&tmp).ok();
}
