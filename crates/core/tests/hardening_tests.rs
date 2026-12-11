use std::time::Duration;

use protube_core::cleanup::CleanupManager;
use protube_core::models::{
    DeliveryMode, DownloadMediaType, DownloadRequest, InputKind, JobStatus,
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
        estimated_media_bytes: None,
        size_confidence: None,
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
    let queue = JobQueue::with_limits(store, cleanup, 2, srx);

    let j1 = queue.enqueue(sample_req("one")).await.unwrap();
    tokio::task::yield_now().await;
    let j2 = queue.enqueue(sample_req("two")).await.unwrap();
    let j3 = queue.enqueue(sample_req("three")).await.unwrap();

    let err = queue.enqueue(sample_req("four")).await.unwrap_err();
    assert!(err.downcast_ref::<QueueFullError>().is_some());

    assert!(queue.cancel_job(&j2.id).await);
    let j2_rec = queue.get_job(&j2.id).await.unwrap();
    assert_eq!(j2_rec.status, JobStatus::Cancelled);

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

    for limit in [2, 5, 1, 4, 2, 3] {
        queue.update_concurrency(limit).await;
        let (_act, _pend, max_c, _max_p) = queue.stats().await;
        assert_eq!(max_c, limit);
    }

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
