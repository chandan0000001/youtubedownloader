use std::path::PathBuf;
use std::time::Duration;

use protube_core::cleanup::CleanupManager;
use protube_core::migration::{migrate_legacy_db_in_dirs, MigrationOutcome};
use protube_core::models::{
    DeliveryMode, DownloadMediaType, DownloadRequest, HistoryEntry, InputKind, JobStatus,
};
use protube_core::path_guard::RequestOrigin;
use protube_core::queue::{JobQueue, QueueFullError};
use protube_core::store::Store;
use tokio::sync::watch;

fn sample_req(title: &str) -> DownloadRequest {
    DownloadRequest {
        url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ".into(),
        title: Some(title.into()),
        source: InputKind::YoutubeVideo,
        media_type: DownloadMediaType::Video,
        format: "720p".into(),
        quality: None,
        playlist_indices: vec![],
        playlist_title: None,
        playlist_items: vec![],
        delivery: DeliveryMode::SaveToPc,
        output_dir: None,
    }
}

#[tokio::test]
async fn test_bounded_pending_queue_and_pending_cancellation_releases_capacity() {
    let tmp = std::env::temp_dir().join(format!("protube_qtest_{}", uuid::Uuid::new_v4()));
    let store = Store::open(&tmp.join("db.sqlite")).unwrap();
    let mut cfg = store.get_settings().unwrap();
    cfg.output_dir = tmp.join("downloads").to_string_lossy().to_string();
    cfg.max_concurrent_jobs = 1;
    store.save_settings(cfg).unwrap();

    let cleanup = CleanupManager::new(Some(tmp.join("tmp")));
    let (stx, srx) = watch::channel(false);
    // Use max_pending = 2; keep concurrency = 1
    let queue = JobQueue::with_limits(store, cleanup, 2, srx);

    // Enqueue 3 jobs rapidly: 1st enters active/dispatches or sits briefly; at least 2 fit in pending
    let j1 = queue.enqueue(sample_req("one")).await.unwrap();
    // Yield so dispatcher pops j1 into active
    tokio::task::yield_now().await;
    let j2 = queue.enqueue(sample_req("two")).await.unwrap();
    let j3 = queue.enqueue(sample_req("three")).await.unwrap();

    // 4th job should hit QueueFullError (pending == 2)
    let err = queue.enqueue(sample_req("four")).await.unwrap_err();
    assert!(err.downcast_ref::<QueueFullError>().is_some());

    // Cancel pending job j2 -> capacity immediately frees
    assert!(queue.cancel_job(&j2.id).await);
    let j2_rec = queue.get_job(&j2.id).await.unwrap();
    assert_eq!(j2_rec.status, JobStatus::Cancelled);

    // Now a new job fits into the pending queue
    let j5 = queue.enqueue(sample_req("five")).await.unwrap();
    assert_eq!(j5.status, JobStatus::Queued);

    queue.cancel_job(&j1.id).await;
    queue.cancel_job(&j3.id).await;
    queue.cancel_job(&j5.id).await;
    let _ = stx.send(true);
    std::fs::remove_dir_all(&tmp).ok();
}

#[tokio::test]
async fn test_dynamic_concurrency_updates_without_deadlock() {
    let tmp = std::env::temp_dir().join(format!("protube_conc_{}", uuid::Uuid::new_v4()));
    let store = Store::open(&tmp.join("db.sqlite")).unwrap();
    let mut cfg = store.get_settings().unwrap();
    cfg.output_dir = tmp.join("downloads").to_string_lossy().to_string();
    cfg.max_concurrent_jobs = 3;
    store.save_settings(cfg).unwrap();

    let cleanup = CleanupManager::new(Some(tmp.join("tmp")));
    let (stx, srx) = watch::channel(false);
    let queue = JobQueue::with_limits(store, cleanup, 16, srx);

    // Rapidly adjust concurrency limits up and down
    for limit in [2, 5, 1, 4, 2, 3] {
        queue.update_concurrency(limit).await;
        let (_act, _pend, max_c, _max_p) = queue.stats().await;
        assert_eq!(max_c, limit);
    }

    // Remote origin rejects arbitrary output_dir
    let mut bad_req = sample_req("remote_escape");
    bad_req.output_dir = Some("/etc".into());
    assert!(queue
        .enqueue_with_origin(bad_req, RequestOrigin::Remote)
        .await
        .is_err());

    let _ = stx.send(true);
    tokio::time::sleep(Duration::from_millis(20)).await;
    std::fs::remove_dir_all(&tmp).ok();
}

#[test]
fn test_migration_preserves_history_and_handles_conflicts() {
    let tmp = std::env::temp_dir().join(format!("protube_mig_{}", uuid::Uuid::new_v4()));
    let protube_dir = tmp.join("protube");
    let legacy_dir = tmp.join("hermes");

    // 1. Fresh install -> NoneNeeded
    assert_eq!(
        migrate_legacy_db_in_dirs(&protube_dir, std::slice::from_ref(&legacy_dir)).unwrap(),
        MigrationOutcome::NoneNeeded
    );

    // 2. Populate legacy DB with settings + history
    let legacy_store = Store::open(&legacy_dir.join("db.sqlite")).unwrap();
    let mut legacy_settings = legacy_store.get_settings().unwrap();
    legacy_settings.default_video_quality = "2160p".into();
    legacy_store.save_settings(legacy_settings).unwrap();
    legacy_store
        .add_history(&HistoryEntry {
            id: "legacy_1".into(),
            title: "Legacy Song".into(),
            url: "https://youtu.be/abc".into(),
            source: "youtube_music".into(),
            format: "mp3".into(),
            delivery: "save_to_pc".into(),
            file_paths: vec![PathBuf::from("/tmp/legacy.mp3")
                .to_string_lossy()
                .to_string()],
            total_size_bytes: 5120,
            created_at: "2026-12-10T00:00:00Z".into(),
        })
        .unwrap();
    drop(legacy_store);

    // 3. Migrate -> Migrated
    let res = migrate_legacy_db_in_dirs(&protube_dir, std::slice::from_ref(&legacy_dir)).unwrap();
    assert!(matches!(res, MigrationOutcome::Migrated { .. }));

    let migrated_store = Store::open(&protube_dir.join("db.sqlite")).unwrap();
    assert_eq!(
        migrated_store.get_settings().unwrap().default_video_quality,
        "2160p"
    );
    let hist = migrated_store.list_history(10).unwrap();
    assert_eq!(hist.len(), 1);
    assert_eq!(hist[0].title, "Legacy Song");

    // 4. Subsequent run when both exist -> Conflict, never overwrites ProTube data
    let mut updated = migrated_store.get_settings().unwrap();
    updated.default_video_quality = "1440p".into();
    migrated_store.save_settings(updated).unwrap();
    drop(migrated_store);

    let conflict = migrate_legacy_db_in_dirs(&protube_dir, &[legacy_dir]).unwrap();
    assert!(matches!(conflict, MigrationOutcome::Conflict { .. }));

    let after = Store::open(&protube_dir.join("db.sqlite")).unwrap();
    assert_eq!(after.get_settings().unwrap().default_video_quality, "1440p");

    std::fs::remove_dir_all(&tmp).ok();
}
