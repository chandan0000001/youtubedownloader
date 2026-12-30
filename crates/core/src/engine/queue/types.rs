use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::{broadcast, watch, Mutex, Notify};

use crate::cleanup::CleanupManager;
use crate::models::{DownloadRequest, JobEvent, JobRecord, SocialMediaItem};
use crate::storage_coord::StorageCoordinator;
use crate::store::Store;

pub(super) const MAX_RETAINED_FINISHED_JOBS: usize = 100;

pub fn default_max_pending_jobs() -> usize {
    std::env::var("PROTUBE_MAX_PENDING")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(32)
        .clamp(1, 500)
}

#[derive(Debug)]
pub struct QueueFullError {
    pub capacity: usize,
}

impl std::fmt::Display for QueueFullError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Pending download queue is full (capacity: {}). Try again shortly or cancel pending jobs.",
            self.capacity
        )
    }
}

impl std::error::Error for QueueFullError {}

pub(super) struct PendingWork {
    pub(super) job_id: String,
    pub(super) req: DownloadRequest,
    pub(super) retry_social_items: Vec<SocialMediaItem>,
    pub(super) dest_dir: PathBuf,
    pub(super) staging_dir: PathBuf,
    pub(super) estimated_peak_bytes: u64,
    pub(super) min_free_reserve: u64,
    pub(super) temp_quota_max: u64,
    pub(super) cancel_rx: watch::Receiver<bool>,
}

pub(super) struct SchedulerState {
    pub(super) max_concurrency: usize,
    pub(super) max_pending: usize,
    pub(super) active_count: usize,
    pub(super) pending: VecDeque<PendingWork>,
    pub(super) jobs: HashMap<String, JobRecord>,
    pub(super) order: VecDeque<String>,
    pub(super) cancel_txs: HashMap<String, watch::Sender<bool>>,
}

#[derive(Clone)]
pub struct JobQueue {
    pub(super) store: Store,
    pub(super) cleanup: CleanupManager,
    pub(super) storage: StorageCoordinator,
    pub(super) state: Arc<Mutex<SchedulerState>>,
    pub(super) work_notify: Arc<Notify>,
    pub(super) events_tx: broadcast::Sender<JobEvent>,
    pub(super) shutdown_rx: watch::Receiver<bool>,
}

pub(super) struct SlotGuard {
    pub(super) job_id: String,
    pub(super) queue: JobQueue,
}

impl Drop for SlotGuard {
    fn drop(&mut self) {
        let queue = self.queue.clone();
        let job_id = self.job_id.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                queue.release_active_slot(&job_id).await;
            });
        }
    }
}
