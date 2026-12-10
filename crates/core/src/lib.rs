pub mod cleanup;
pub mod detector;
pub mod ffmpeg;
pub mod instagram;
pub mod migration;
pub mod models;
pub mod net_guard;
pub mod path_guard;
pub mod playlist;
pub mod process;
pub mod queue;
pub mod search;
pub mod store;
pub mod twitter;
pub mod youtube;
pub mod ytdlp;

use std::time::Duration;

use anyhow::Result;
use tokio::sync::{broadcast, watch};

use cleanup::{CleanupManager, TransferGuard};
use detector::{has_playlist_param, validate_and_classify_input};
use instagram::inspect_instagram;
use models::{
    AppSettings, DownloadRequest, HistoryEntry, InputKind, InspectResult, JobEvent, JobRecord,
};
use path_guard::RequestOrigin;
use playlist::inspect_playlist;
use queue::JobQueue;
use search::search_youtube;
use store::Store;
use twitter::inspect_twitter;
use youtube::inspect_youtube_video;

#[derive(Clone)]
pub struct ProTubeEngine {
    pub store: Store,
    pub cleanup: CleanupManager,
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
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let queue = JobQueue::new(store.clone(), cleanup.clone(), shutdown_rx.clone());

        // Single shared lifecycle cleanup task (cleanly exits on shutdown)
        let cleanup_bg = cleanup.clone();
        let mut shutdown_bg = shutdown_rx;
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let mut interval = tokio::time::interval(Duration::from_secs(60));
                interval.tick().await; // skip immediate first tick after startup sweep
                loop {
                    tokio::select! {
                        _ = interval.tick() => {
                            cleanup_bg.sweep_lifecycle();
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
            queue,
            shutdown_tx,
        }
    }

    pub fn trigger_shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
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
            InputKind::SearchQuery => search_youtube(trimmed, 8, &settings).await,
        }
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
