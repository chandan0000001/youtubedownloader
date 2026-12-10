pub mod cleanup;
pub mod detector;
pub mod ffmpeg;
pub mod instagram;
pub mod models;
pub mod playlist;
pub mod queue;
pub mod search;
pub mod store;
pub mod twitter;
pub mod youtube;
pub mod ytdlp;

use std::time::Duration;

use anyhow::Result;

use cleanup::CleanupManager;
use detector::{classify_input, has_playlist_param};
use instagram::inspect_instagram;
use models::{AppSettings, DownloadRequest, HistoryEntry, InputKind, InspectResult, JobEvent, JobRecord};
use playlist::inspect_playlist;
use queue::JobQueue;
use search::search_youtube;
use store::Store;
use tokio::sync::broadcast;
use twitter::inspect_twitter;
use youtube::inspect_youtube_video;

#[derive(Clone)]
pub struct MediaHub {
    pub store: Store,
    pub cleanup: CleanupManager,
    pub queue: JobQueue,
}

impl MediaHub {
    pub fn init() -> Result<Self> {
        let store = Store::open_default()?;
        let cleanup = CleanupManager::new(None);
        cleanup.sweep_stale(Duration::from_secs(30 * 60));
        let queue = JobQueue::new(store.clone(), cleanup.clone());

        // Background stale temp file reaper (every 5 minutes)
        let cleanup_bg = cleanup.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let mut interval = tokio::time::interval(Duration::from_secs(5 * 60));
                loop {
                    interval.tick().await;
                    cleanup_bg.sweep_stale(Duration::from_secs(30 * 60));
                }
            });
        }

        Ok(Self {
            store,
            cleanup,
            queue,
        })
    }

    pub async fn inspect(&self, raw_input: &str, force_playlist: bool) -> Result<InspectResult> {
        let settings = self.store.get_settings()?;
        let trimmed = raw_input.trim();
        let mut kind = classify_input(trimmed);
        if force_playlist && has_playlist_param(trimmed) {
            kind = InputKind::YoutubePlaylist;
        }

        match kind {
            InputKind::YoutubePlaylist => inspect_playlist(trimmed, &settings).await,
            InputKind::YoutubeVideo => inspect_youtube_video(trimmed, InputKind::YoutubeVideo, &settings).await,
            InputKind::YoutubeMusic => inspect_youtube_video(trimmed, InputKind::YoutubeMusic, &settings).await,
            InputKind::Instagram => inspect_instagram(trimmed, &settings).await,
            InputKind::Twitter => inspect_twitter(trimmed, &settings).await,
            InputKind::SearchQuery => search_youtube(trimmed, 8, &settings).await,
        }
    }

    pub async fn enqueue(&self, req: DownloadRequest) -> Result<JobRecord> {
        self.queue.enqueue(req).await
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

    pub async fn mark_file_delivered(&self, id: &str) {
        self.queue.mark_file_delivered(id).await;
    }

    pub fn subscribe(&self) -> broadcast::Receiver<JobEvent> {
        self.queue.subscribe()
    }

    pub fn get_settings(&self) -> Result<AppSettings> {
        self.store.get_settings()
    }

    pub fn save_settings(&self, settings: AppSettings) -> Result<AppSettings> {
        self.store.save_settings(settings)
    }

    pub fn list_history(&self, limit: usize) -> Result<Vec<HistoryEntry>> {
        self.store.list_history(limit)
    }

    pub fn clear_history(&self) -> Result<()> {
        self.store.clear_history()
    }
}
