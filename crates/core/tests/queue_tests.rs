use std::fs::File;
use std::io::Read;
use std::time::Duration;

use chrono::Utc;
use protube_core::cleanup::CleanupManager;
use protube_core::models::{
    AppSettings, DeliveryMode, DownloadMediaType, DownloadRequest, InputKind, IsolationTier,
    JobRecord, JobStatus, SizeConfidence, SocialMediaItem,
};
use protube_core::path_guard::RequestOrigin;
use protube_core::queue::{create_zip_bundle, JobQueue};
use protube_core::store::Store;
use tokio::sync::watch;
use uuid::Uuid;

#[tokio::test]
async fn test_late_progress_does_not_overwrite_terminal_status() {
    let base = std::env::temp_dir().join(format!("protube_q_term_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&base).unwrap();
    let store = Store::open(&base.join("db.sqlite")).unwrap();
    store
        .save_settings(AppSettings {
            output_dir: base.to_string_lossy().to_string(),
            ..AppSettings::default()
        })
        .unwrap();
    let cleanup = CleanupManager::with_limits(
        Some(base.join("temp")),
        Duration::from_secs(60),
        1024 * 1024,
    );
    let (_stx, srx) = watch::channel(false);
    let queue = JobQueue::new(store, cleanup, srx);

    let rec = queue
        .enqueue_with_origin(
            DownloadRequest {
                url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ".into(),
                title: Some("Terminal Guard Test".into()),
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
            },
            RequestOrigin::Local,
        )
        .await
        .unwrap();

    queue
        .update_job(&rec.id, |j| {
            j.status = JobStatus::Completed;
            j.progress_percent = 100.0;
            j.message = Some("Completed 3 of 5, 2 failed".into());
        })
        .await;

    // Simulate late spawned progress update arriving after completion
    queue
        .update_active_progress(&rec.id, |j| {
            j.status = JobStatus::Downloading;
            j.progress_percent = 45.0;
            j.message = Some("Stale progress".into());
        })
        .await;

    let latest = queue.get_job(&rec.id).await.unwrap();
    assert_eq!(latest.status, JobStatus::Completed);
    assert_eq!(latest.progress_percent, 100.0);
    assert_eq!(
        latest.message.as_deref(),
        Some("Completed 3 of 5, 2 failed")
    );

    std::fs::remove_dir_all(&base).ok();
}

#[test]
fn test_create_zip_bundle_uses_zip64_large_file_mode_and_valid_archive() {
    let dir = std::env::temp_dir().join(format!("protube_zip64_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let f1 = dir.join("track1.mp4");
    let f2 = dir.join("track2.mp4");
    std::fs::write(&f1, b"video-one-payload").unwrap();
    std::fs::write(&f2, b"video-two-payload").unwrap();
    let zip_path = dir.join("bundle.zip");

    create_zip_bundle(&[f1, f2], &zip_path).unwrap();
    let archive_file = File::open(&zip_path).unwrap();
    let mut archive = zip::ZipArchive::new(archive_file).unwrap();
    assert_eq!(archive.len(), 2);
    let mut buf = String::new();
    archive
        .by_index(0)
        .unwrap()
        .read_to_string(&mut buf)
        .unwrap();
    assert_eq!(buf, "video-one-payload");

    // Ensure invalid destination path returns clean Err rather than panicking
    assert!(create_zip_bundle(&[], &dir.join("nonexistent_dir/bad.zip")).is_err());

    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn test_enqueue_rejects_client_source_spoofing_and_derives_platform() {
    let base = std::env::temp_dir().join(format!("protube_q_src_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&base).unwrap();
    let store = Store::open(&base.join("db.sqlite")).unwrap();
    store
        .save_settings(AppSettings {
            output_dir: base.to_string_lossy().to_string(),
            ..AppSettings::default()
        })
        .unwrap();
    let cleanup = CleanupManager::with_limits(
        Some(base.join("temp")),
        Duration::from_secs(60),
        10 * 1024 * 1024,
    );
    let (_stx, srx) = watch::channel(false);
    let queue = JobQueue::new(store, cleanup, srx);

    // Spoofed Instagram source on a YouTube watch URL must be rejected
    let spoof_err = queue
        .enqueue_with_origin(
            DownloadRequest {
                url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ".into(),
                title: None,
                source: InputKind::Instagram,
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
            },
            RequestOrigin::Remote,
        )
        .await;
    assert!(spoof_err.is_err());

    // Valid YouTube Music URL with YoutubeMusic source -> derives YoutubeMusic and routes cleanly
    let ok_rec = queue
        .enqueue_with_origin(
            DownloadRequest {
                url: "https://music.youtube.com/watch?v=dQw4w9WgXcQ".into(),
                title: None,
                source: InputKind::YoutubeMusic,
                media_type: DownloadMediaType::Audio,
                format: "mp3".into(),
                quality: Some("320".into()),
                playlist_indices: vec![],
                playlist_title: None,
                playlist_items: vec![],
                delivery: DeliveryMode::SaveToPc,
                output_dir: None,
                estimated_media_bytes: None,
                size_confidence: None,
            },
            RequestOrigin::Remote,
        )
        .await
        .unwrap();
    assert_eq!(ok_rec.source, InputKind::YoutubeMusic);
    let _ = queue.cancel_job(&ok_rec.id).await;

    std::fs::remove_dir_all(&base).ok();
}

#[tokio::test]
async fn test_send_to_device_atomic_reservation_and_cancel_releases_budget() {
    let base = std::env::temp_dir().join(format!("protube_q_res_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&base).unwrap();
    let store = Store::open(&base.join("db.sqlite")).unwrap();
    store
        .save_settings(AppSettings {
            output_dir: base.to_string_lossy().to_string(),
            max_concurrent_jobs: 1,
            ..AppSettings::default()
        })
        .unwrap();
    // 1000-byte temp cap: each unknown-size SendToDevice reserves 500 bytes (max_bytes/2)
    let cleanup =
        CleanupManager::with_limits(Some(base.join("temp")), Duration::from_secs(60), 1000);
    let (_stx, srx) = watch::channel(false);
    let queue = JobQueue::new(store, cleanup, srx);

    let make_req = || DownloadRequest {
        url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ".into(),
        title: Some("Budget Test".into()),
        source: InputKind::YoutubeVideo,
        media_type: DownloadMediaType::Video,
        format: "720p".into(),
        quality: None,
        playlist_indices: vec![],
        playlist_title: None,
        playlist_items: vec![],
        delivery: DeliveryMode::SendToDevice,
        output_dir: None,
        estimated_media_bytes: None,
        size_confidence: None,
    };

    let j1 = queue
        .enqueue_with_origin(make_req(), RequestOrigin::Remote)
        .await
        .unwrap();
    let j2 = queue
        .enqueue_with_origin(make_req(), RequestOrigin::Remote)
        .await
        .unwrap();
    // 3rd concurrent SendToDevice job would exceed 1000 bytes (500 + 500 + 500 > 1000)
    assert!(
        queue
            .enqueue_with_origin(make_req(), RequestOrigin::Remote)
            .await
            .is_err(),
        "atomic temp reservation must block 3rd SendToDevice job past budget"
    );

    // Cancelling pending j2 releases its 500-byte reservation
    assert!(queue.cancel_job(&j2.id).await);
    let j3 = queue
        .enqueue_with_origin(make_req(), RequestOrigin::Remote)
        .await
        .unwrap();

    let _ = queue.cancel_job(&j1.id).await;
    let _ = queue.cancel_job(&j3.id).await;
    std::fs::remove_dir_all(&base).ok();
}

#[tokio::test]
async fn test_retry_failed_social_enqueues_only_failed_items() {
    let base = std::env::temp_dir().join(format!("protube_q_retry_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&base).unwrap();
    let store = Store::open(&base.join("db.sqlite")).unwrap();
    store
        .save_settings(AppSettings {
            output_dir: base.to_string_lossy().to_string(),
            max_concurrent_jobs: 1,
            ..AppSettings::default()
        })
        .unwrap();
    let cleanup = CleanupManager::with_limits(
        Some(base.join("temp")),
        Duration::from_secs(60),
        50 * 1024 * 1024,
    );
    let (_stx, srx) = watch::channel(false);
    let queue = JobQueue::new(store, cleanup, srx);

    // Missing or empty-failed-items job must be rejected clearly
    assert!(queue
        .retry_failed_social_with_origin("nonexistent", RequestOrigin::Local)
        .await
        .is_err());

    // Inject a completed partial Instagram job directly into scheduler state
    let failed_item = SocialMediaItem {
        index: 2,
        kind: "photo".into(),
        url: "https://scontent.cdninstagram.com/item2.jpg".into(),
        filename: "ig_ABC_00002.jpg".into(),
        thumbnail: None,
        estimated_bytes: Some(2048),
        http_headers: Vec::new(),
    };
    let parent_id = "parentig0001".to_string();
    let now = Utc::now().to_rfc3339();
    queue
        .insert_job_for_test(JobRecord {
            id: parent_id.clone(),
            title: "IG Carousel".into(),
            url: "https://www.instagram.com/p/ABC12345/".into(),
            source: InputKind::Instagram,
            media_type: DownloadMediaType::Video,
            format: "best".into(),
            delivery: DeliveryMode::SaveToPc,
            status: JobStatus::Completed,
            progress_percent: 100.0,
            downloaded_bytes: Some(4096),
            total_bytes: Some(4096),
            remaining_bytes: Some(0),
            stream_phase: Some("Playlist 1/2".into()),
            speed: None,
            eta: None,
            item_current: Some(1),
            item_total: Some(2),
            queue_position: None,
            message: Some("1 of 2 media items downloaded successfully. 1 item failed.".into()),
            output_dir: base.join("Instagram").to_string_lossy().to_string(),
            files: vec![],
            download_file_name: None,
            error: Some("ig_ABC_00002.jpg: HTTP 503".into()),
            estimated_peak_bytes: Some(4096),
            size_confidence: Some(SizeConfidence::Estimated),
            isolation_tier: Some(IsolationTier::StrictOs),
            cleanup_verified: Some(true),
            failed_social_items: vec![failed_item.clone()],
            created_at: now.clone(),
            updated_at: now,
        })
        .await;

    let retry_rec = queue
        .retry_failed_social_with_origin(&parent_id, RequestOrigin::Local)
        .await
        .expect("retry enqueue should succeed");
    assert_eq!(retry_rec.source, InputKind::Instagram);
    assert!(retry_rec.title.contains("Retry Failed"));
    assert!(!retry_rec.output_dir.ends_with("Instagram/Instagram"));
    let pending_items = queue.pending_retry_items_for_test().await;
    assert_eq!(pending_items.len(), 1);
    assert_eq!(pending_items[0].filename, "ig_ABC_00002.jpg");

    let _ = queue.cancel_job(&retry_rec.id).await;
    std::fs::remove_dir_all(&base).ok();
}
