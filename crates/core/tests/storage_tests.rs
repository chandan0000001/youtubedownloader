use std::fs::OpenOptions;
use std::time::Duration;

use protube_core::cleanup::*;
use protube_core::estimator::*;
use protube_core::models::*;
use protube_core::storage_coord::*;
use protube_core::store::Store;
use rusqlite::params;

// ─── Estimator tests ──────────────────────────────────────────────────────────

use protube_core::models::{InspectResult, VideoFormatOption};

#[test]
fn test_video_peak_accounts_for_split_stream_muxing_coexistence() {
    let tmp = std::env::temp_dir().join(format!("protube_est_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    let settings = AppSettings {
        output_dir: tmp.to_string_lossy().to_string(),
        ..AppSettings::default()
    };
    let req = DownloadRequest {
        url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ".into(),
        title: Some("Sample".into()),
        source: InputKind::YoutubeVideo,
        media_type: DownloadMediaType::Video,
        format: "1080p".into(),
        quality: None,
        playlist_indices: vec![],
        playlist_title: None,
        playlist_items: vec![],
        delivery: DeliveryMode::SaveToPc,
        output_dir: None,
        estimated_media_bytes: None,
        size_confidence: None,
    };
    let inspect = InspectResult::Video {
        source: InputKind::YoutubeVideo,
        id: "dQw4w9WgXcQ".into(),
        url: req.url.clone(),
        title: "Sample".into(),
        channel: None,
        duration_seconds: Some(120),
        duration_text: "02:00".into(),
        thumbnail: None,
        video_formats: vec![VideoFormatOption {
            resolution: "1080p".into(),
            height: 1080,
            ext: "mp4".into(),
            approx_size_bytes: Some(500 * 1024 * 1024),
            fps: Some(60),
        }],
        audio_formats: vec![],
    };

    let est = estimate_storage_requirements(&req, Some(&inspect), &settings, &tmp, &tmp);
    assert_eq!(est.confidence, SizeConfidence::Estimated);
    assert_eq!(est.estimated_media_bytes, 500 * 1024 * 1024);
    assert!(est.peak_staging_bytes > 1000 * 1024 * 1024);
    assert!(est.same_filesystem);

    std::fs::remove_dir_all(&tmp).ok();
}

#[test]
fn test_playlist_save_to_pc_vs_send_to_device_zip_coexistence() {
    let tmp = std::env::temp_dir().join(format!("protube_pl_est_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    let settings = AppSettings {
        output_dir: tmp.to_string_lossy().to_string(),
        ..AppSettings::default()
    };
    let items: Vec<PlaylistItem> = (1..=6)
        .map(|i| PlaylistItem {
            index: i,
            id: format!("vid{i}"),
            title: format!("Item {i}"),
            url: format!("https://www.youtube.com/watch?v=dQw4w9WgX{i:02}"),
            duration_seconds: Some(180),
            duration_text: "03:00".into(),
            channel: None,
            thumbnail: None,
        })
        .collect();

    let save_req = DownloadRequest {
        url: "https://www.youtube.com/playlist?list=PL1234567890".into(),
        title: Some("PL".into()),
        source: InputKind::YoutubePlaylist,
        media_type: DownloadMediaType::Video,
        format: "1080p".into(),
        quality: None,
        playlist_indices: vec![],
        playlist_title: Some("PL".into()),
        playlist_items: items.clone(),
        delivery: DeliveryMode::SaveToPc,
        output_dir: None,
        estimated_media_bytes: None,
        size_confidence: None,
    };
    let mut device_req = save_req.clone();
    device_req.delivery = DeliveryMode::SendToDevice;

    let est_save = estimate_storage_requirements(&save_req, None, &settings, &tmp, &tmp);
    let est_dev = estimate_storage_requirements(&device_req, None, &settings, &tmp, &tmp);

    // SendToDevice bundles all items into a single ZIP coexisting with raw items (> SaveToPc transient)
    assert!(est_dev.peak_staging_bytes > est_save.peak_staging_bytes);
    assert_eq!(est_save.confidence, SizeConfidence::Estimated);
    std::fs::remove_dir_all(&tmp).ok();
}

// ─── Coordinator tests ────────────────────────────────────────────────────────

use protube_core::models::{StageRequirement, StorageEstimate};

#[test]
fn test_disk_full_classifier_detects_os_codes_and_messages() {
    #[cfg(unix)]
    {
        let enospc = std::io::Error::from_raw_os_error(libc::ENOSPC);
        assert!(is_disk_full_io_error(&enospc));
        let wrapped: anyhow::Error = anyhow::Error::new(enospc).context("writing merged chunk");
        assert!(is_disk_full_anyhow(&wrapped));

        let edquot = std::io::Error::from_raw_os_error(libc::EDQUOT);
        assert!(is_disk_full_io_error(&edquot));
    }
    assert!(is_disk_full_message(
        "ffmpeg failed: No space left on device"
    ));
    assert!(!is_disk_full_message("HTTP 403 Forbidden"));
}

#[test]
fn test_coordinator_prevents_double_counting_and_enforces_concurrent_budget() {
    const MIB: u64 = 1024 * 1024;
    let tmp = std::env::temp_dir().join(format!("protube_coord_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    let store = Store::open(&tmp.join("db.sqlite")).unwrap();
    let settings = AppSettings {
        min_free_reserve_mb: 100,
        ..AppSettings::default()
    };

    let lock1 = tmp.join("inst1.lock");
    let _f1 = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&lock1)
        .unwrap();
    let c1 = StorageCoordinator::new(store.clone(), "inst1".into(), tmp.clone(), lock1);

    let fake_vol = VolumeInfo {
        volume_id: "testvol:1".into(),
        path: tmp.to_string_lossy().to_string(),
        available_bytes: 1_000 * MIB,
        total_bytes: 2_000 * MIB,
        fs_type: "tmpfs".into(),
    };
    let mk_est = |peak| StorageEstimate {
        estimated_media_bytes: peak,
        peak_staging_bytes: peak,
        final_output_bytes: peak,
        processing_overhead_bytes: 0,
        confidence: SizeConfidence::Exact,
        same_filesystem: true,
        staging_volume_id: fake_vol.volume_id.clone(),
        dest_volume_id: fake_vol.volume_id.clone(),
        stages: vec![StageRequirement {
            label: "stage".into(),
            bytes: peak,
            note: None,
        }],
    };

    c1.admit_job(&AdmitJobParams {
        job_id: "j1".into(),
        delivery: DeliveryMode::SaveToPc,
        staging_dir: tmp.join("j1"),
        estimate: mk_est(600 * MIB),
        staging_vol: fake_vol.clone(),
        dest_vol: fake_vol.clone(),
        min_free_reserve_bytes: 100 * MIB,
        temp_quota_max_bytes: 0,
    })
    .unwrap();

    // j2 needing 400 MiB exceeds usable headroom: avail=1000 - reserve=100 - unwritten(600) = 300 MiB < 400 MiB -> rejected!
    let err = c1.admit_job(&AdmitJobParams {
        job_id: "j2".into(),
        delivery: DeliveryMode::SaveToPc,
        staging_dir: tmp.join("j2"),
        estimate: mk_est(400 * MIB),
        staging_vol: fake_vol.clone(),
        dest_vol: fake_vol.clone(),
        min_free_reserve_bytes: 100 * MIB,
        temp_quota_max_bytes: 0,
    });
    assert!(err.is_err());

    // Suppose j1 already wrote 300 MiB to disk so OS avail fell from 1000 -> 700 MiB,
    // and j1's unwritten remaining is 600 - 300 = 300 MiB. Usable = 700 - 100 - 300 = 300 MiB (no double count!).
    store
        .with_connection(|conn| {
            conn.execute(
                "UPDATE storage_reservations SET materialized_bytes = ?1 WHERE job_id = 'j1'",
                params![(300 * MIB) as i64],
            )?;
            Ok(())
        })
        .unwrap();
    let vol_after_write = VolumeInfo {
        available_bytes: 700 * MIB,
        ..fake_vol.clone()
    };
    let pre = c1
        .build_preflight(
            mk_est(250 * MIB),
            &vol_after_write,
            Some(&vol_after_write),
            DeliveryMode::SaveToPc,
            &settings,
            None,
        )
        .unwrap();
    assert_eq!(pre.staging_volume.other_reserved_bytes, 300 * MIB);
    assert_eq!(pre.staging_volume.usable_bytes, 300 * MIB);
    assert!(pre.ready);

    c1.release_reservation("j1");
    std::fs::remove_dir_all(&tmp).ok();
}

#[test]
fn test_crash_reconciliation_cleans_dead_instance_and_preserves_unknown_dirs() {
    let tmp = std::env::temp_dir().join(format!("protube_rec_{}", uuid::Uuid::new_v4()));
    let managed_root = tmp.join("instances");
    let dead_inst_dir = managed_root.join("protube_inst_999999_deadbeef");
    let dead_job_dir = dead_inst_dir.join("job_abc");
    let user_dir = tmp.join("my_unrelated_folder");
    std::fs::create_dir_all(&dead_job_dir).unwrap();
    std::fs::create_dir_all(&user_dir).unwrap();
    std::fs::write(dead_job_dir.join("partial.part"), b"12345").unwrap();
    std::fs::write(user_dir.join("keep.txt"), b"important").unwrap();

    let store = Store::open(&tmp.join("db.sqlite")).unwrap();
    let dead_lock = dead_inst_dir.join(".lock");
    std::fs::write(&dead_lock, b"").unwrap();

    store
        .with_connection(|conn| {
            conn.execute(
                "INSERT INTO storage_instances
                 (instance_id, pid, process_start_ticks, boot_id, lock_path, instance_dir, started_at, last_heartbeat)
                 VALUES ('dead_inst', 999999, 123, 'old-boot-id', ?1, ?2, 1, 1)",
                params![
                    dead_lock.to_string_lossy().to_string(),
                    dead_inst_dir.to_string_lossy().to_string(),
                ],
            )?;
            conn.execute(
                "INSERT INTO storage_reservations
                 (job_id, instance_id, pid, process_start_ticks, boot_id, volume_id,
                  staging_volume_id, dest_volume_id, delivery_mode, state, size_confidence,
                  reserved_peak_bytes, materialized_bytes, final_dest_bytes, staging_dir,
                  cleanup_pending, created_at, updated_at, expires_at)
                 VALUES ('dead_job', 'dead_inst', 999999, 123, 'old-boot-id', 'dev:1',
                         'dev:1', 'dev:1', 'save_to_pc', 'downloading', 'unknown',
                         500, 5, 0, ?1, 0, 1, 1, 9999999999)",
                params![dead_job_dir.to_string_lossy().to_string()],
            )?;
            Ok(())
        })
        .unwrap();

    let live_dir = managed_root.join("live_inst");
    std::fs::create_dir_all(&live_dir).unwrap();
    let coord = StorageCoordinator::new(
        store.clone(),
        "live_inst".into(),
        live_dir.clone(),
        live_dir.join(".lock"),
    );

    let r1 = coord.reconcile_stale_instances(std::slice::from_ref(&managed_root));
    assert_eq!(r1.cleaned_instances, 1);
    assert_eq!(r1.released_reservations, 1);
    assert!(!dead_job_dir.exists());
    assert!(user_dir.join("keep.txt").exists());
    assert!(coord.list_active_reservations().is_empty());

    // Idempotent second run
    let r2 = coord.reconcile_stale_instances(&[managed_root]);
    assert_eq!(r2.cleaned_instances, 0);

    std::fs::remove_dir_all(&tmp).ok();
}

// ─── Cleanup tests ────────────────────────────────────────────────────────────

#[test]
fn test_active_transfer_prevents_premature_cleanup_and_expires_after_release() {
    let root = std::env::temp_dir().join(format!("protube_clean_{}", uuid::Uuid::new_v4()));
    let mgr =
        CleanupManager::with_limits(Some(root.clone()), Duration::from_millis(60), 1024 * 1024);

    let dir = mgr.create_job_dir("job1").unwrap();
    let file = dir.join("movie.mp4");
    std::fs::write(&file, b"video-data").unwrap();
    mgr.mark_download_ready("job1", 10);

    let guard = mgr.acquire_transfer("job1", &file).unwrap();
    assert_eq!(mgr.active_transfer_count("job1"), 1);
    assert_eq!(mgr.job_state("job1"), Some(TempJobState::Transferring));

    std::thread::sleep(Duration::from_millis(90));
    mgr.sweep_lifecycle();
    assert!(
        file.exists(),
        "file must not be deleted while transfer is active"
    );

    guard.mark_fully_served();
    drop(guard);
    assert_eq!(mgr.active_transfer_count("job1"), 0);
    assert_eq!(
        mgr.job_state("job1"),
        Some(TempJobState::SuccessfullyServed)
    );

    // Immediately after drop, retention window protects resume
    mgr.sweep_lifecycle();
    assert!(
        file.exists(),
        "file should stay available during resume retention window"
    );

    std::thread::sleep(Duration::from_millis(90));
    mgr.sweep_lifecycle();
    assert!(
        !dir.exists(),
        "expired inactive temp directory should be removed"
    );

    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn test_simultaneous_transfers_and_storage_cap_eviction() {
    let root = std::env::temp_dir().join(format!("protube_cap_{}", uuid::Uuid::new_v4()));
    let mgr = CleanupManager::with_limits(
        Some(root.clone()),
        Duration::from_secs(60),
        100, // 100 byte budget
    );

    let d1 = mgr.create_job_dir("j1").unwrap();
    let f1 = d1.join("a.mp4");
    std::fs::write(&f1, vec![1u8; 80]).unwrap();
    mgr.mark_download_ready("j1", 80);

    let g1 = mgr.acquire_transfer("j1", &f1).unwrap();
    let g2 = mgr.acquire_transfer("j1", &f1).unwrap();
    assert_eq!(mgr.active_transfer_count("j1"), 2);
    g1.mark_fully_served();
    drop(g1);
    assert_eq!(mgr.active_transfer_count("j1"), 1);
    g2.mark_fully_served();
    drop(g2);

    std::thread::sleep(Duration::from_millis(10));
    let d2 = mgr.create_job_dir("j2").unwrap();
    let f2 = d2.join("b.mp4");
    std::fs::write(&f2, vec![2u8; 80]).unwrap();
    mgr.mark_download_ready("j2", 80);

    mgr.sweep_lifecycle();
    assert!(
        !d1.exists(),
        "oldest served entry should be evicted when storage exceeds cap"
    );
    assert!(d2.exists(), "newest entry within cap should remain");

    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn test_interrupted_or_partial_transfer_is_not_marked_served_or_evicted() {
    let root = std::env::temp_dir().join(format!("protube_partial_{}", uuid::Uuid::new_v4()));
    let mgr = CleanupManager::with_limits(Some(root.clone()), Duration::from_secs(60), 100);

    let d1 = mgr.create_job_dir("j1").unwrap();
    let f1 = d1.join("movie.mp4");
    std::fs::write(&f1, vec![1u8; 90]).unwrap();
    mgr.mark_download_ready("j1", 90);

    // Simulated partial 206 or interrupted connection: drop WITHOUT mark_fully_served()
    let g1 = mgr.acquire_transfer("j1", &f1).unwrap();
    drop(g1);

    assert_eq!(mgr.job_state("j1"), Some(TempJobState::Ready));

    // Second item pushes total over cap, but j1 was NOT fully delivered so must remain Ready
    let d2 = mgr.create_job_dir("j2").unwrap();
    let f2 = d2.join("b.mp4");
    std::fs::write(&f2, vec![2u8; 40]).unwrap();
    mgr.mark_download_ready("j2", 40);

    mgr.sweep_lifecycle();
    assert!(
        f1.exists(),
        "interrupted or partial transfer must remain resumable and never be prematurely evicted"
    );

    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn test_process_temp_isolation_keeps_live_sibling_and_preserves_unknown_dirs() {
    let root = std::env::temp_dir().join(format!("protube_iso_{}", uuid::Uuid::new_v4()));

    let mgr1 =
        CleanupManager::with_limits(Some(root.clone()), Duration::from_millis(20), 1024 * 1024);
    let d1 = mgr1.create_job_dir("web_dl").unwrap();
    let f1 = d1.join("partial.part");
    std::fs::write(&f1, b"downloading").unwrap();

    // Simulate a crashed prior run whose lock is now free (legacy proc_ folder)
    let crashed_dir = root.join("proc_999999_deadbeef");
    std::fs::create_dir_all(crashed_dir.join("job_old")).unwrap();
    std::fs::write(crashed_dir.join("job_old/stale.mp4"), b"stale").unwrap();
    std::fs::write(crashed_dir.join(".lock"), b"").unwrap();

    // Simulate a verified managed crashed instance with valid marker and free lock
    let crashed_inst = root.join("instances/protube_inst_888888_cafebabe");
    std::fs::create_dir_all(&crashed_inst).unwrap();
    let marker = InstanceMarker {
        app: "protube".to_string(),
        schema: 1,
        instance_id: "protube_inst_888888_cafebabe".to_string(),
        pid: 888888,
    };
    std::fs::write(
        crashed_inst.join(INSTANCE_MARKER_FILE),
        serde_json::to_vec(&marker).unwrap(),
    )
    .unwrap();
    std::fs::write(crashed_inst.join(".lock"), b"").unwrap();

    // Simulate an unrelated directory & a corrupted-marker directory -> MUST be preserved!
    let unrelated_dir = root.join("user_custom_folder");
    std::fs::create_dir_all(&unrelated_dir).unwrap();
    std::fs::write(unrelated_dir.join("important.txt"), b"keep me").unwrap();

    let corrupt_inst = root.join("instances/protube_inst_777777_00112233");
    std::fs::create_dir_all(&corrupt_inst).unwrap();
    std::fs::write(corrupt_inst.join(INSTANCE_MARKER_FILE), b"{bad json").unwrap();
    std::fs::write(corrupt_inst.join(".lock"), b"").unwrap();

    // Directory without `.lock` -> conservatively preserved!
    let lockless_inst = root.join("instances/protube_inst_666666_aabbccdd");
    std::fs::create_dir_all(&lockless_inst).unwrap();
    let marker2 = InstanceMarker {
        app: "protube".to_string(),
        schema: 1,
        instance_id: "protube_inst_666666_aabbccdd".to_string(),
        pid: 666666,
    };
    std::fs::write(
        lockless_inst.join(INSTANCE_MARKER_FILE),
        serde_json::to_vec(&marker2).unwrap(),
    )
    .unwrap();

    let mgr2 =
        CleanupManager::with_limits(Some(root.clone()), Duration::from_millis(20), 1024 * 1024);
    mgr2.sweep_abandoned_on_startup();
    std::thread::sleep(Duration::from_millis(30));
    mgr2.sweep_lifecycle();

    assert!(f1.exists(), "live sibling download must survive");
    assert!(
        !crashed_dir.exists(),
        "legacy crashed dir with free lock must be cleaned"
    );
    assert!(
        !crashed_inst.exists(),
        "verified crashed managed instance with free lock must be cleaned"
    );
    assert!(
        unrelated_dir.join("important.txt").exists(),
        "unrelated directories must never be deleted on startup"
    );
    assert!(
        corrupt_inst.exists(),
        "corrupted marker directories must be preserved conservatively"
    );
    assert!(
        lockless_inst.exists(),
        "directories lacking .lock must not be deleted solely due to missing lock"
    );

    drop(mgr1);
    drop(mgr2);
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn test_oversized_undownloaded_result_survives_sweep_and_blocks_new_phone_jobs() {
    let root = std::env::temp_dir().join(format!("protube_oversize_{}", uuid::Uuid::new_v4()));
    let mgr = CleanupManager::with_limits(Some(root.clone()), Duration::from_secs(60), 100);

    let d1 = mgr.create_job_dir("big_job").unwrap();
    let f1 = d1.join("4k_bundle.zip");
    std::fs::write(&f1, vec![7u8; 500]).unwrap();
    mgr.mark_download_ready("big_job", 500);

    mgr.sweep_lifecycle();
    assert!(
        f1.exists(),
        "finished undownloaded oversized result must remain downloadable until retention expires"
    );
    assert!(mgr.ensure_capacity_for_new_job().is_err());

    let guard = mgr.acquire_transfer("big_job", &f1).unwrap();
    guard.mark_fully_served();
    drop(guard);
    mgr.sweep_lifecycle();
    assert!(!f1.exists());
    assert!(mgr.ensure_capacity_for_new_job().is_ok());

    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn test_atomic_storage_reservation_and_active_overflow_detection() {
    let root = std::env::temp_dir().join(format!("protube_res_{}", uuid::Uuid::new_v4()));
    let mgr = CleanupManager::with_storage_policy(
        Some(root.clone()),
        Duration::from_secs(60),
        Duration::from_secs(30),
        1000,
        0,
    );

    mgr.reserve_storage("j1", 600).unwrap();
    assert!(
        mgr.reserve_storage("j2", 500).is_err(),
        "two concurrent jobs must not claim overlapping 1000-byte capacity"
    );
    mgr.reserve_storage("j2", 300).unwrap();

    let _ = mgr.create_job_dir("j1").unwrap();
    // Active growth beyond budget (600 + 300 = 900; growing j1 to 750 => 750 + 300 = 1050 > 1000)
    assert!(
        mgr.report_active_usage("j1", 750).is_err(),
        "active temp overflow must trigger error"
    );
    mgr.remove_job_now("j1");
    mgr.reserve_storage("j3", 700).unwrap();

    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn test_remove_job_defers_while_transfer_active_and_executes_on_release() {
    let root = std::env::temp_dir().join(format!("protube_def_{}", uuid::Uuid::new_v4()));
    let mgr = CleanupManager::with_limits(Some(root.clone()), Duration::from_secs(60), 10_000);

    let d1 = mgr.create_job_dir("j_defer").unwrap();
    let f1 = d1.join("video.mp4");
    std::fs::write(&f1, b"active-stream-bytes").unwrap();
    mgr.mark_download_ready("j_defer", 19);

    let guard = mgr.acquire_transfer("j_defer", &f1).unwrap();
    // Explicit removal during active transfer MUST defer deletion, NOT delete immediately!
    mgr.remove_job_now("j_defer");
    assert!(
        f1.exists(),
        "directory must survive while TransferGuard is alive"
    );
    assert_eq!(mgr.deferred_delete_count(), 1);
    assert!(
        mgr.acquire_transfer("j_defer", &f1).is_err(),
        "new transfer must not attach to a directory marked for deferred deletion"
    );

    drop(guard);
    assert!(
        !d1.exists(),
        "deferred deletion must execute automatically as soon as active transfer drops to 0"
    );

    std::fs::remove_dir_all(&root).ok();
}
