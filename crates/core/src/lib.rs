pub mod chunked;
pub mod cleanup;
pub mod dependencies;
pub mod detector;
pub mod estimator;
pub mod ffmpeg;
pub mod gallerydl;
pub mod instagram;
pub mod models;
pub mod net_guard;
pub mod path_guard;
pub mod paths;
pub mod playlist;
pub mod process;
pub mod queue;
pub mod sandbox;
pub mod storage_coord;
pub mod store;
pub mod tty_prompt;
pub mod twitter;
pub mod youtube;
pub mod ytdlp;

use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use tokio::sync::{broadcast, watch};

use cleanup::{CleanupManager, TransferGuard};
use detector::{has_playlist_param, validate_and_classify_input};
use estimator::{estimate_storage_requirements, inspect_volume};
use instagram::inspect_instagram;
use models::{
    AppSettings, DeliveryMode, DownloadMediaType, DownloadRequest, HistoryEntry, InputKind,
    InspectResult, InspectWithStorage, JobEvent, JobRecord, PrepareStep, PrepareStepStatus,
    StoragePreflight,
};
use path_guard::RequestOrigin;
use playlist::inspect_playlist;
use queue::JobQueue;
use sandbox::probe_sandbox_capabilities;
use storage_coord::{probe_os_quota_support, StorageCoordinator};
use store::Store;
use twitter::inspect_twitter;
use youtube::inspect_youtube_video;

#[derive(Clone)]
pub struct ProTubeEngine {
    pub store: Store,
    pub cleanup: CleanupManager,
    pub storage: StorageCoordinator,
    pub queue: JobQueue,
    shutdown_tx: watch::Sender<bool>,
}

impl ProTubeEngine {
    pub fn init() -> Result<Self> {
        let store = Store::open_default()?;
        let cleanup = CleanupManager::new(None);
        Ok(Self::with_parts(store, cleanup))
    }

    pub fn with_parts(store: Store, cleanup: CleanupManager) -> Self {
        cleanup.sweep_abandoned_on_startup();
        let storage = StorageCoordinator::new(
            store.clone(),
            cleanup.instance_id().to_string(),
            cleanup.instance_root().to_path_buf(),
            cleanup.lock_path().to_path_buf(),
        );
        let mut managed_roots = vec![cleanup.temp_root_canon().join("instances")];
        if let Ok(s) = store.get_settings() {
            managed_roots.push(
                PathBuf::from(&s.output_dir)
                    .join(".protube_tmp")
                    .join("instances"),
            );
        }
        let _ = storage.reconcile_stale_instances(&managed_roots);

        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let queue = JobQueue::with_storage(
            store.clone(),
            cleanup.clone(),
            storage.clone(),
            shutdown_rx.clone(),
        );

        // Single shared lifecycle cleanup + instance heartbeat task (cleanly exits on shutdown)
        let cleanup_bg = cleanup.clone();
        let storage_bg = storage.clone();
        let mut shutdown_bg = shutdown_rx;
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let mut interval = tokio::time::interval(Duration::from_secs(60));
                interval.tick().await; // skip immediate first tick after startup sweep
                loop {
                    tokio::select! {
                        _ = interval.tick() => {
                            cleanup_bg.sweep_lifecycle();
                            storage_bg.touch_heartbeat();
                        }
                        _ = shutdown_bg.changed() => {
                            if *shutdown_bg.borrow() {
                                break;
                            }
                        }
                    }
                }
            });
        }

        Self {
            store,
            cleanup,
            storage,
            queue,
            shutdown_tx,
        }
    }

    pub fn trigger_shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
        self.storage.unregister_instance();
    }

    pub async fn inspect(&self, raw_input: &str, force_playlist: bool) -> Result<InspectResult> {
        let settings = self.store.get_settings()?;
        let trimmed = raw_input.trim();
        let mut kind = validate_and_classify_input(trimmed)?;
        if force_playlist
            && matches!(kind, InputKind::YoutubeVideo | InputKind::YoutubeMusic)
            && has_playlist_param(trimmed)
        {
            kind = InputKind::YoutubePlaylist;
        }

        match kind {
            InputKind::YoutubePlaylist => inspect_playlist(trimmed, &settings).await,
            InputKind::YoutubeVideo => {
                inspect_youtube_video(trimmed, InputKind::YoutubeVideo, &settings).await
            }
            InputKind::YoutubeMusic => {
                inspect_youtube_video(trimmed, InputKind::YoutubeMusic, &settings).await
            }
            InputKind::Instagram => inspect_instagram(trimmed, &settings).await,
            InputKind::Twitter => inspect_twitter(trimmed, &settings).await,
        }
    }

    /// Concurrently validate + inspect media metadata while scanning filesystem volumes,
    /// storage limits, and active cross-process reservations without reserving capacity yet.
    pub async fn inspect_with_storage(
        &self,
        raw_input: &str,
        force_playlist: bool,
    ) -> Result<InspectWithStorage> {
        let trimmed = raw_input.trim().to_string();
        let settings = self.store.get_settings()?;
        validate_and_classify_input(&trimmed)?;

        let staging_probe = self.staging_probe_root(&settings, DeliveryMode::SaveToPc);
        let dest_probe = PathBuf::from(&settings.output_dir);

        let inspect_fut = self.inspect(&trimmed, force_playlist);
        let vol_fut = tokio::task::spawn_blocking(move || {
            let sv = inspect_volume(&staging_probe);
            let dv = inspect_volume(&dest_probe);
            (sv, dv, staging_probe, dest_probe)
        });

        let is_ig_share = detector::is_instagram_share_url(&trimmed);
        let inspect_res = inspect_fut.await;
        let vol_res = vol_fut.await;
        let inspect = inspect_res?;
        let (staging_vol, dest_vol, staging_probe, dest_probe) = vol_res?;

        let sample_req = build_default_req_from_inspect(&inspect, &settings);
        let estimate = estimate_storage_requirements(
            &sample_req,
            Some(&inspect),
            &settings,
            &staging_probe,
            &dest_probe,
        );
        let preflight = self.storage.build_preflight(
            estimate,
            &staging_vol,
            Some(&dest_vol),
            sample_req.delivery,
            &settings,
            None,
        )?;

        let mut steps = Vec::new();
        if matches!(
            &inspect,
            InspectResult::Social {
                source: InputKind::Instagram,
                ..
            }
        ) {
            steps.push(PrepareStep {
                id: "url".into(),
                label: "Analyze Instagram URL".into(),
                status: PrepareStepStatus::Done,
                detail: Some("Validated Instagram URL".into()),
            });
            if is_ig_share {
                steps.push(PrepareStep {
                    id: "resolve_share".into(),
                    label: "Resolve shared URL".into(),
                    status: PrepareStepStatus::Done,
                    detail: Some("Canonical media target resolved".into()),
                });
            }
            let item_count = match &inspect {
                InspectResult::Social { items, .. } => items.len(),
                _ => 0,
            };
            steps.push(PrepareStep {
                id: "meta".into(),
                label: "Extract all media items".into(),
                status: PrepareStepStatus::Done,
                detail: Some(format!("{item_count} item(s) at best available source")),
            });
        } else {
            steps.push(PrepareStep {
                id: "url".into(),
                label: "Analyze media URL".into(),
                status: PrepareStepStatus::Done,
                detail: Some("Validated platform URL".into()),
            });
            steps.push(PrepareStep {
                id: "meta".into(),
                label: "Fetch media information".into(),
                status: PrepareStepStatus::Done,
                detail: Some("Loaded available formats & streams".into()),
            });
        }
        steps.push(PrepareStep {
            id: "disk".into(),
            label: "Check available storage".into(),
            status: PrepareStepStatus::Done,
            detail: Some(format!(
                "{} usable",
                detector::format_bytes_compact(preflight.staging_volume.usable_bytes)
            )),
        });
        steps.push(PrepareStep {
            id: "estimate".into(),
            label: "Calculate peak storage requirements".into(),
            status: if preflight.ready {
                PrepareStepStatus::Done
            } else {
                PrepareStepStatus::Failed
            },
            detail: Some(format!(
                "{} peak",
                detector::format_bytes_compact(preflight.estimate.peak_staging_bytes)
            )),
        });

        Ok(InspectWithStorage {
            inspect,
            preflight,
            steps,
        })
    }

    pub fn preflight_download(
        &self,
        req: &DownloadRequest,
        inspect: Option<&InspectResult>,
        origin: RequestOrigin,
    ) -> Result<StoragePreflight> {
        let settings = self.store.get_settings()?;
        let approved_root = PathBuf::from(&settings.output_dir);
        let dest_dir = if req.delivery == DeliveryMode::SaveToPc {
            path_guard::resolve_output_dir(&approved_root, req.output_dir.as_deref(), origin)?
        } else {
            self.cleanup.instance_root().to_path_buf()
        };
        let staging_probe = self.staging_probe_root(&settings, req.delivery);
        let staging_vol = inspect_volume(&staging_probe);
        let dest_vol = inspect_volume(&dest_dir);
        let estimate =
            estimate_storage_requirements(req, inspect, &settings, &staging_probe, &dest_dir);

        self.storage.build_preflight(
            estimate,
            &staging_vol,
            Some(&dest_vol),
            req.delivery,
            &settings,
            None,
        )
    }

    fn staging_probe_root(&self, settings: &AppSettings, delivery: DeliveryMode) -> PathBuf {
        if delivery == DeliveryMode::SaveToPc && settings.staging_on_dest_volume {
            PathBuf::from(&settings.output_dir).join(".protube_tmp")
        } else {
            self.cleanup.instance_root().to_path_buf()
        }
    }

    pub fn diagnostics(&self, include_host_paths: bool) -> Result<serde_json::Value> {
        let settings = self.store.get_settings()?;
        let caps = probe_sandbox_capabilities();
        let dest_path = PathBuf::from(&settings.output_dir);
        let dest_vol = inspect_volume(&dest_path);
        let temp_vol = inspect_volume(self.cleanup.temp_root_canon());
        let quota_report = probe_os_quota_support(&dest_path);
        let reservations = self.storage.list_active_reservations();

        Ok(serde_json::json!({
            "instance_id": self.cleanup.instance_id(),
            "sandbox": caps,
            "quota": quota_report,
            "isolation_mode": settings.isolation_mode,
            "temp_quota_max_bytes": estimator::temp_quota_max_bytes(&settings),
            "min_free_reserve_bytes": estimator::min_free_reserve_bytes(&settings),
            "destination_volume": {
                "volume_id": dest_vol.volume_id,
                "fs_type": dest_vol.fs_type,
                "available_bytes": dest_vol.available_bytes,
                "total_bytes": dest_vol.total_bytes,
                "path": if include_host_paths { Some(dest_vol.path) } else { None::<String> },
            },
            "temp_volume": {
                "volume_id": temp_vol.volume_id,
                "fs_type": temp_vol.fs_type,
                "available_bytes": temp_vol.available_bytes,
                "total_bytes": temp_vol.total_bytes,
                "path": if include_host_paths { Some(temp_vol.path) } else { None::<String> },
            },
            "active_reservations": reservations,
        }))
    }

    pub async fn enqueue(&self, req: DownloadRequest) -> Result<JobRecord> {
        self.queue
            .enqueue_with_origin(req, RequestOrigin::Local)
            .await
    }

    pub async fn enqueue_remote(&self, req: DownloadRequest) -> Result<JobRecord> {
        self.queue
            .enqueue_with_origin(req, RequestOrigin::Remote)
            .await
    }

    pub async fn retry_failed_social(
        &self,
        job_id: &str,
        origin: RequestOrigin,
    ) -> Result<JobRecord> {
        self.queue
            .retry_failed_social_with_origin(job_id, origin)
            .await
    }

    pub async fn cancel_job(&self, id: &str) -> bool {
        self.queue.cancel_job(id).await
    }

    pub async fn list_jobs(&self) -> Vec<JobRecord> {
        self.queue.list_jobs().await
    }

    pub async fn get_job(&self, id: &str) -> Option<JobRecord> {
        self.queue.get_job(id).await
    }

    pub fn acquire_transfer(
        &self,
        job_id: &str,
        file_path: &std::path::Path,
    ) -> Result<TransferGuard> {
        self.cleanup.acquire_transfer(job_id, file_path)
    }

    pub fn refresh_transfer_activity(&self, job_id: &str) {
        self.cleanup.refresh_transfer_activity(job_id);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<JobEvent> {
        self.queue.subscribe()
    }

    pub fn get_settings(&self) -> Result<AppSettings> {
        self.store.get_settings()
    }

    pub async fn save_settings(&self, settings: AppSettings) -> Result<AppSettings> {
        let saved = self.store.save_settings(settings)?;
        self.queue
            .update_concurrency(saved.max_concurrent_jobs)
            .await;
        Ok(saved)
    }

    pub fn list_history(&self, limit: usize) -> Result<Vec<HistoryEntry>> {
        self.store.list_history(limit)
    }

    pub fn clear_history(&self) -> Result<()> {
        self.store.clear_history()
    }
}

fn build_default_req_from_inspect(
    inspect: &InspectResult,
    settings: &AppSettings,
) -> DownloadRequest {
    match inspect {
        InspectResult::Video {
            source,
            url,
            title,
            video_formats,
            audio_formats,
            ..
        } => {
            let is_audio = *source == InputKind::YoutubeMusic;
            if is_audio {
                let sz = audio_formats
                    .iter()
                    .find(|a| {
                        a.format == settings.default_audio_format
                            && a.bitrate == settings.default_audio_bitrate
                    })
                    .and_then(|a| a.approx_size_bytes);
                DownloadRequest {
                    url: url.clone(),
                    title: Some(title.clone()),
                    source: *source,
                    media_type: DownloadMediaType::Audio,
                    format: settings.default_audio_format.clone(),
                    quality: Some(settings.default_audio_bitrate.clone()),
                    playlist_indices: vec![],
                    playlist_title: None,
                    playlist_items: vec![],
                    delivery: DeliveryMode::SaveToPc,
                    output_dir: None,
                    estimated_media_bytes: sz,
                    size_confidence: sz.map(|_| models::SizeConfidence::Estimated),
                }
            } else {
                let opt = video_formats
                    .iter()
                    .find(|v| v.resolution == settings.default_video_quality)
                    .or_else(|| video_formats.first());
                let sz = opt.and_then(|v| v.approx_size_bytes);
                DownloadRequest {
                    url: url.clone(),
                    title: Some(title.clone()),
                    source: *source,
                    media_type: DownloadMediaType::Video,
                    format: opt
                        .map(|v| v.resolution.clone())
                        .unwrap_or_else(|| settings.default_video_quality.clone()),
                    quality: None,
                    playlist_indices: vec![],
                    playlist_title: None,
                    playlist_items: vec![],
                    delivery: DeliveryMode::SaveToPc,
                    output_dir: None,
                    estimated_media_bytes: sz,
                    size_confidence: sz.map(|_| models::SizeConfidence::Estimated),
                }
            }
        }
        InspectResult::Playlist {
            url, title, items, ..
        } => DownloadRequest {
            url: url.clone(),
            title: Some(title.clone()),
            source: InputKind::YoutubePlaylist,
            media_type: DownloadMediaType::Video,
            format: settings.default_video_quality.clone(),
            quality: None,
            playlist_indices: items.iter().map(|i| i.index).collect(),
            playlist_title: Some(title.clone()),
            playlist_items: items.clone(),
            delivery: DeliveryMode::SaveToPc,
            output_dir: None,
            estimated_media_bytes: None,
            size_confidence: None,
        },
        InspectResult::Social {
            source,
            url,
            title,
            items,
            ..
        } => {
            let known_sum: u64 = items.iter().filter_map(|i| i.estimated_bytes).sum();
            let all_known = !items.is_empty() && items.iter().all(|i| i.estimated_bytes.is_some());
            DownloadRequest {
                url: url.clone(),
                title: Some(title.clone()),
                source: *source,
                media_type: DownloadMediaType::Original,
                format: "original".into(),
                quality: None,
                playlist_indices: vec![],
                playlist_title: None,
                playlist_items: vec![],
                delivery: DeliveryMode::SaveToPc,
                output_dir: None,
                estimated_media_bytes: if known_sum > 0 {
                    Some(known_sum)
                } else {
                    Some((items.len().max(1) as u64) * 24 * 1024 * 1024)
                },
                size_confidence: Some(if all_known {
                    models::SizeConfidence::Estimated
                } else {
                    models::SizeConfidence::Unknown
                }),
            }
        }
    }
}
