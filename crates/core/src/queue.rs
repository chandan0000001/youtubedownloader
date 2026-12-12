use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{bail, Result};
use chrono::Utc;
use tokio::sync::{broadcast, watch, Mutex, Notify};
use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

use crate::cleanup::{directory_disk_usage, CleanupManager};
use crate::detector::{derive_authoritative_source, sanitize_filename};
use crate::estimator::{
    estimate_storage_requirements, inspect_volume, min_free_reserve_bytes, temp_quota_max_bytes,
};
use crate::instagram::{download_instagram_retry_items_staged, download_instagram_staged};
use crate::models::{
    BatchDownloadOutcome, DeliveryMode, DownloadRequest, HistoryEntry, InputKind, InspectResult,
    JobEvent, JobFile, JobRecord, JobStatus, PlaylistItem, SocialMediaItem,
};
use crate::path_guard::{
    is_symlink_or_reparse, resolve_output_dir, resolve_platform_download_dir, RequestOrigin,
};
use crate::playlist::{download_playlist_items_staged, inspect_playlist};
use crate::sandbox::{
    enforce_policy_preflight, probe_sandbox_capabilities, resolve_isolation_tier,
};
use crate::storage_coord::{
    format_disk_full_user_error, is_disk_full_anyhow, AdmitJobParams, StorageCoordinator,
};
use crate::store::Store;
use crate::twitter::download_twitter_staged;
use crate::youtube::download_youtube_media_staged;

const MAX_RETAINED_FINISHED_JOBS: usize = 100;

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

struct PendingWork {
    job_id: String,
    req: DownloadRequest,
    retry_social_items: Vec<SocialMediaItem>,
    dest_dir: PathBuf,
    staging_dir: PathBuf,
    estimated_peak_bytes: u64,
    min_free_reserve: u64,
    temp_quota_max: u64,
    cancel_rx: watch::Receiver<bool>,
}

struct SchedulerState {
    max_concurrency: usize,
    max_pending: usize,
    active_count: usize,
    pending: VecDeque<PendingWork>,
    jobs: HashMap<String, JobRecord>,
    order: VecDeque<String>,
    cancel_txs: HashMap<String, watch::Sender<bool>>,
}

#[derive(Clone)]
pub struct JobQueue {
    store: Store,
    cleanup: CleanupManager,
    storage: StorageCoordinator,
    state: Arc<Mutex<SchedulerState>>,
    work_notify: Arc<Notify>,
    events_tx: broadcast::Sender<JobEvent>,
    shutdown_rx: watch::Receiver<bool>,
}

struct SlotGuard {
    job_id: String,
    queue: JobQueue,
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

impl JobQueue {
    pub fn new(store: Store, cleanup: CleanupManager, shutdown_rx: watch::Receiver<bool>) -> Self {
        Self::with_limits(store, cleanup, default_max_pending_jobs(), shutdown_rx)
    }

    pub fn with_storage(
        store: Store,
        cleanup: CleanupManager,
        storage: StorageCoordinator,
        shutdown_rx: watch::Receiver<bool>,
    ) -> Self {
        Self::with_all(
            store,
            cleanup,
            storage,
            default_max_pending_jobs(),
            shutdown_rx,
        )
    }

    pub fn with_limits(
        store: Store,
        cleanup: CleanupManager,
        max_pending: usize,
        shutdown_rx: watch::Receiver<bool>,
    ) -> Self {
        let storage = StorageCoordinator::new(
            store.clone(),
            cleanup.instance_id().to_string(),
            cleanup.instance_root().to_path_buf(),
            cleanup.lock_path().to_path_buf(),
        );
        Self::with_all(store, cleanup, storage, max_pending, shutdown_rx)
    }

    fn with_all(
        store: Store,
        cleanup: CleanupManager,
        storage: StorageCoordinator,
        max_pending: usize,
        shutdown_rx: watch::Receiver<bool>,
    ) -> Self {
        let concurrency = store
            .get_settings()
            .map(|s| s.max_concurrent_jobs.clamp(1, 6))
            .unwrap_or(3);
        let (events_tx, _) = broadcast::channel(512);

        let queue = Self {
            store,
            cleanup,
            storage,
            state: Arc::new(Mutex::new(SchedulerState {
                max_concurrency: concurrency,
                max_pending: max_pending.max(1),
                active_count: 0,
                pending: VecDeque::new(),
                jobs: HashMap::new(),
                order: VecDeque::new(),
                cancel_txs: HashMap::new(),
            })),
            work_notify: Arc::new(Notify::new()),
            events_tx,
            shutdown_rx,
        };

        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let dispatcher = queue.clone();
            handle.spawn(async move {
                dispatcher.dispatcher_loop().await;
            });
        }

        queue
    }

    pub fn subscribe(&self) -> broadcast::Receiver<JobEvent> {
        self.events_tx.subscribe()
    }

    pub async fn update_concurrency(&self, new_limit: usize) {
        let clamped = new_limit.clamp(1, 6);
        {
            let mut st = self.state.lock().await;
            st.max_concurrency = clamped;
        }
        self.work_notify.notify_waiters();
    }

    pub async fn stats(&self) -> (usize, usize, usize, usize) {
        let st = self.state.lock().await;
        (
            st.active_count,
            st.pending.len(),
            st.max_concurrency,
            st.max_pending,
        )
    }

    pub async fn list_jobs(&self) -> Vec<JobRecord> {
        let st = self.state.lock().await;
        st.order
            .iter()
            .rev()
            .filter_map(|id| st.jobs.get(id).cloned())
            .collect()
    }

    pub async fn get_job(&self, id: &str) -> Option<JobRecord> {
        self.state.lock().await.jobs.get(id).cloned()
    }

    #[doc(hidden)]
    pub async fn insert_job_for_test(&self, job: JobRecord) {
        let mut st = self.state.lock().await;
        let id = job.id.clone();
        st.jobs.insert(id.clone(), job);
        st.order.push_back(id);
    }

    pub async fn cancel_job(&self, id: &str) -> bool {
        let mut st = self.state.lock().await;
        let mut changed_events = Vec::new();
        let mut existed = false;

        if let Some(pos) = st.pending.iter().position(|p| p.job_id == id) {
            if let Some(removed) = st.pending.remove(pos) {
                if removed.req.delivery == DeliveryMode::SendToDevice {
                    self.cleanup.mark_cancelled(&removed.job_id);
                    self.cleanup.remove_job_now(&removed.job_id);
                } else {
                    safe_delete_staging_dir(&removed.staging_dir);
                }
                self.storage.release_reservation(&removed.job_id);
            }
            st.cancel_txs.remove(id);
            if let Some(job) = st.jobs.get_mut(id) {
                job.status = JobStatus::Cancelled;
                job.queue_position = None;
                job.message = Some("Cancelled".into());
                job.updated_at = Utc::now().to_rfc3339();
                changed_events.push(job.clone());
            }
            Self::recompute_queue_positions_locked(&mut st, &mut changed_events);
            existed = true;
        } else if let Some(tx) = st.cancel_txs.get(id) {
            let _ = tx.send(true);
            if let Some(job) = st.jobs.get_mut(id) {
                if !matches!(
                    job.status,
                    JobStatus::Completed | JobStatus::Failed | JobStatus::Cancelled
                ) {
                    job.status = JobStatus::Cancelled;
                    job.message = Some("Cancelling...".into());
                    job.updated_at = Utc::now().to_rfc3339();
                    changed_events.push(job.clone());
                }
            }
            existed = true;
        }

        drop(st);
        for ev in changed_events {
            self.emit(ev);
        }
        existed
    }

    pub async fn enqueue(&self, req: DownloadRequest) -> Result<JobRecord> {
        self.enqueue_with_origin(req, RequestOrigin::Local).await
    }

    pub async fn enqueue_with_origin(
        &self,
        req: DownloadRequest,
        origin: RequestOrigin,
    ) -> Result<JobRecord> {
        self.enqueue_internal(req, Vec::new(), origin).await
    }

    /// Retry only the failed social media items from a completed partial Instagram carousel job.
    pub async fn retry_failed_social_with_origin(
        &self,
        job_id: &str,
        origin: RequestOrigin,
    ) -> Result<JobRecord> {
        let (title, url, source, media_type, format, delivery, output_dir, failed_items) = {
            let st = self.state.lock().await;
            let job = st
                .jobs
                .get(job_id)
                .ok_or_else(|| anyhow::anyhow!("Download job '{job_id}' was not found"))?;
            if job.source != InputKind::Instagram {
                bail!("Partial-item retry is currently supported for Instagram jobs only");
            }
            if job.failed_social_items.is_empty() {
                bail!("This job has no failed media items to retry");
            }
            (
                job.title.clone(),
                job.url.clone(),
                job.source,
                job.media_type,
                job.format.clone(),
                job.delivery,
                job.output_dir.clone(),
                job.failed_social_items.clone(),
            )
        };

        let settings = self.store.get_settings()?;
        let base_override = if delivery == DeliveryMode::SaveToPc && !output_dir.is_empty() {
            let dir_path = PathBuf::from(&output_dir);
            let stripped = if settings.organize_by_platform
                && dir_path.file_name().and_then(|s| s.to_str()) == Some("Instagram")
            {
                dir_path.parent().map(Path::to_path_buf)
            } else {
                Some(dir_path)
            };
            stripped.map(|p| p.to_string_lossy().to_string())
        } else {
            None
        };

        let est_sum: u64 = failed_items.iter().filter_map(|i| i.estimated_bytes).sum();

        let retry_title = if title.ends_with("(Retry Failed)") {
            title
        } else {
            format!("{title} (Retry Failed)")
        };

        let req = DownloadRequest {
            url,
            title: Some(retry_title),
            source,
            media_type,
            format,
            quality: None,
            playlist_indices: Vec::new(),
            playlist_title: None,
            playlist_items: Vec::new(),
            delivery,
            output_dir: base_override,
            estimated_media_bytes: (est_sum > 0).then_some(est_sum),
            size_confidence: None,
        };

        self.enqueue_internal(req, failed_items, origin).await
    }

    async fn enqueue_internal(
        &self,
        mut req: DownloadRequest,
        retry_social_items: Vec<SocialMediaItem>,
        origin: RequestOrigin,
    ) -> Result<JobRecord> {
        // Validate URL and derive platform server-side; reject client platform spoofing.
        let has_playlist_request = !req.playlist_items.is_empty()
            || !req.playlist_indices.is_empty()
            || req
                .playlist_title
                .as_deref()
                .map(|t| !t.trim().is_empty())
                .unwrap_or(false);
        let derived_source =
            derive_authoritative_source(&req.url, req.source, has_playlist_request)?;
        req.source = derived_source;

        let settings = self.store.get_settings()?;
        let approved_root = PathBuf::from(&settings.output_dir);

        // Enforce strict isolation policy preflight when user configures strict isolation
        let active_isolation_tier = if matches!(
            derived_source,
            InputKind::YoutubeVideo
                | InputKind::YoutubeMusic
                | InputKind::YoutubePlaylist
                | InputKind::Instagram
                | InputKind::Twitter
        ) {
            enforce_policy_preflight(settings.isolation_mode, true)?
        } else {
            resolve_isolation_tier(probe_sandbox_capabilities(), true)
        };

        let dest_dir = match req.delivery {
            DeliveryMode::SaveToPc => {
                let base = resolve_output_dir(&approved_root, req.output_dir.as_deref(), origin)?;
                resolve_platform_download_dir(
                    &base,
                    derived_source,
                    req.media_type,
                    settings.organize_by_platform,
                )?
            }
            DeliveryMode::SendToDevice => {
                self.cleanup.ensure_capacity_for_new_job()?;
                PathBuf::new()
            }
        };

        let mut st = self.state.lock().await;
        if st.pending.len() >= st.max_pending {
            return Err(QueueFullError {
                capacity: st.max_pending,
            }
            .into());
        }

        let job_id = Uuid::new_v4().simple().to_string()[..12].to_string();
        let (final_dest_dir, staging_dir) = if req.delivery == DeliveryMode::SendToDevice {
            let dir = self.cleanup.create_job_dir(&job_id)?;
            (dir.clone(), dir)
        } else {
            let stg = self.cleanup.allocate_save_staging_dir(
                &approved_root,
                &job_id,
                settings.staging_on_dest_volume,
            )?;
            (dest_dir.clone(), stg)
        };

        let mut estimate =
            estimate_storage_requirements(&req, None, &settings, &staging_dir, &final_dest_dir);

        // Preserve explicit small CleanupManager test budgets alongside AppSettings limits
        let settings_temp_quota = temp_quota_max_bytes(&settings);
        let cleanup_cap = self.cleanup.max_bytes();
        let effective_temp_quota = if cleanup_cap > 0 && cleanup_cap < settings_temp_quota {
            cleanup_cap
        } else {
            settings_temp_quota
        };
        if req.delivery == DeliveryMode::SendToDevice
            && effective_temp_quota > 0
            && effective_temp_quota < estimate.peak_staging_bytes
        {
            estimate.peak_staging_bytes = (effective_temp_quota / 2).max(1);
        }

        let min_reserve = if cleanup_cap > 0 && cleanup_cap < settings_temp_quota {
            self.cleanup.min_free_disk_bytes()
        } else {
            min_free_reserve_bytes(&settings)
        };

        if req.delivery == DeliveryMode::SendToDevice {
            if let Err(err) = self
                .cleanup
                .reserve_storage(&job_id, estimate.peak_staging_bytes)
            {
                self.cleanup.remove_job_now(&job_id);
                return Err(err);
            }
        }

        let staging_vol = inspect_volume(&staging_dir);
        let dest_vol = if req.delivery == DeliveryMode::SaveToPc {
            inspect_volume(&final_dest_dir)
        } else {
            staging_vol.clone()
        };

        let admit_res = self.storage.admit_job(&AdmitJobParams {
            job_id: job_id.clone(),
            delivery: req.delivery,
            staging_dir: staging_dir.clone(),
            estimate: estimate.clone(),
            staging_vol,
            dest_vol,
            min_free_reserve_bytes: min_reserve,
            temp_quota_max_bytes: effective_temp_quota,
        });
        if let Err(err) = admit_res {
            if req.delivery == DeliveryMode::SendToDevice {
                self.cleanup.mark_failed(&job_id);
                self.cleanup.remove_job_now(&job_id);
            } else {
                safe_delete_staging_dir(&staging_dir);
            }
            return Err(err);
        }

        let now = Utc::now().to_rfc3339();
        let title = req
            .title
            .clone()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| req.url.clone());

        let (cancel_tx, cancel_rx) = watch::channel(false);
        let q_pos = st.pending.len() + 1;

        let record = JobRecord {
            id: job_id.clone(),
            title,
            url: req.url.clone(),
            source: req.source,
            media_type: req.media_type,
            format: req.format.clone(),
            delivery: req.delivery,
            status: JobStatus::Queued,
            progress_percent: 0.0,
            downloaded_bytes: None,
            total_bytes: None,
            remaining_bytes: None,
            stream_phase: None,
            speed: None,
            eta: None,
            item_current: None,
            item_total: None,
            queue_position: Some(q_pos),
            message: Some(format!("Queued (#{q_pos})")),
            output_dir: final_dest_dir.to_string_lossy().to_string(),
            files: Vec::new(),
            download_file_name: None,
            error: None,
            estimated_peak_bytes: Some(estimate.peak_staging_bytes),
            size_confidence: Some(estimate.confidence),
            isolation_tier: Some(active_isolation_tier),
            cleanup_verified: None,
            failed_social_items: Vec::new(),
            created_at: now.clone(),
            updated_at: now,
        };

        st.cancel_txs.insert(job_id.clone(), cancel_tx);
        st.jobs.insert(job_id.clone(), record.clone());
        st.order.push_back(job_id.clone());
        st.pending.push_back(PendingWork {
            job_id,
            req,
            retry_social_items,
            dest_dir: final_dest_dir,
            staging_dir,
            estimated_peak_bytes: estimate.peak_staging_bytes,
            min_free_reserve: min_reserve,
            temp_quota_max: effective_temp_quota,
            cancel_rx,
        });
        Self::prune_finished_locked(&mut st);

        drop(st);
        self.emit(record.clone());
        self.work_notify.notify_one();

        Ok(record)
    }

    async fn dispatcher_loop(self) {
        let mut shutdown = self.shutdown_rx.clone();
        loop {
            let dispatched = {
                let mut st = self.state.lock().await;
                let mut batch = Vec::new();
                while st.active_count < st.max_concurrency {
                    let Some(work) = st.pending.pop_front() else {
                        break;
                    };
                    if *work.cancel_rx.borrow() {
                        continue;
                    }
                    st.active_count += 1;
                    if let Some(job) = st.jobs.get_mut(&work.job_id) {
                        job.status = JobStatus::Downloading;
                        job.queue_position = None;
                        job.message = Some("Starting download...".into());
                        job.updated_at = Utc::now().to_rfc3339();
                        self.emit(job.clone());
                    }
                    batch.push(work);
                }
                if !batch.is_empty() {
                    let mut updates = Vec::new();
                    Self::recompute_queue_positions_locked(&mut st, &mut updates);
                    for u in updates {
                        self.emit(u);
                    }
                }
                batch
            };

            for work in dispatched {
                let q = self.clone();
                tokio::spawn(async move {
                    let _slot = SlotGuard {
                        job_id: work.job_id.clone(),
                        queue: q.clone(),
                    };
                    q.run_job(work).await;
                });
            }

            if *shutdown.borrow() {
                break;
            }

            tokio::select! {
                _ = self.work_notify.notified() => {}
                _ = shutdown.changed() => {
                    if *shutdown.borrow() {
                        break;
                    }
                }
            }
        }
    }

    async fn release_active_slot(&self, job_id: &str) {
        {
            let mut st = self.state.lock().await;
            st.active_count = st.active_count.saturating_sub(1);
            st.cancel_txs.remove(job_id);
            Self::prune_finished_locked(&mut st);
        }
        self.work_notify.notify_one();
    }

    fn recompute_queue_positions_locked(st: &mut SchedulerState, out_events: &mut Vec<JobRecord>) {
        for (idx, p) in st.pending.iter().enumerate() {
            let pos = idx + 1;
            if let Some(job) = st.jobs.get_mut(&p.job_id) {
                if job.queue_position != Some(pos) {
                    job.queue_position = Some(pos);
                    job.message = Some(format!("Queued (#{pos})"));
                    job.updated_at = Utc::now().to_rfc3339();
                    out_events.push(job.clone());
                }
            }
        }
    }

    fn prune_finished_locked(st: &mut SchedulerState) {
        let mut finished_ids = Vec::new();
        for id in &st.order {
            if let Some(job) = st.jobs.get(id) {
                if matches!(
                    job.status,
                    JobStatus::Completed | JobStatus::Failed | JobStatus::Cancelled
                ) {
                    finished_ids.push(id.clone());
                }
            }
        }
        if finished_ids.len() <= MAX_RETAINED_FINISHED_JOBS {
            return;
        }
        let excess = finished_ids.len() - MAX_RETAINED_FINISHED_JOBS;
        let remove_set: std::collections::HashSet<String> =
            finished_ids.into_iter().take(excess).collect();
        for id in &remove_set {
            st.jobs.remove(id);
        }
        st.order.retain(|id| !remove_set.contains(id));
    }

    fn emit(&self, job: JobRecord) {
        let _ = self.events_tx.send(JobEvent { job });
    }

    async fn update_job<F>(&self, id: &str, f: F)
    where
        F: FnOnce(&mut JobRecord),
    {
        let mut st = self.state.lock().await;
        if let Some(job) = st.jobs.get_mut(id) {
            f(job);
            job.updated_at = Utc::now().to_rfc3339();
            let snapshot = job.clone();
            drop(st);
            self.emit(snapshot);
        }
    }

    /// Apply an in-flight progress update only while the job is not in a terminal state,
    /// preventing late spawned callbacks from overwriting `Completed`, `Failed`, or `Cancelled`.
    async fn update_active_progress<F>(&self, id: &str, f: F)
    where
        F: FnOnce(&mut JobRecord),
    {
        let mut st = self.state.lock().await;
        if let Some(job) = st.jobs.get_mut(id) {
            if job.status.is_terminal() {
                return;
            }
            f(job);
            job.updated_at = Utc::now().to_rfc3339();
            let snapshot = job.clone();
            drop(st);
            self.emit(snapshot);
        }
    }

    async fn run_job(&self, work: PendingWork) {
        let PendingWork {
            job_id,
            req,
            retry_social_items,
            dest_dir,
            staging_dir,
            estimated_peak_bytes,
            min_free_reserve,
            temp_quota_max,
            cancel_rx,
        } = work;

        if *cancel_rx.borrow() || *self.shutdown_rx.borrow() {
            if req.delivery == DeliveryMode::SendToDevice {
                self.cleanup.mark_cancelled(&job_id);
                self.cleanup.remove_job_now(&job_id);
            } else {
                safe_delete_staging_dir(&staging_dir);
            }
            self.storage.release_reservation(&job_id);
            self.update_job(&job_id, |j| {
                j.status = JobStatus::Cancelled;
                j.cleanup_verified = Some(!staging_dir.exists());
                j.message = Some("Cancelled".into());
            })
            .await;
            return;
        }

        self.storage.update_state(&job_id, "downloading", None);
        let settings = self.store.get_settings().unwrap_or_default();
        let cancel_tx = {
            let st = self.state.lock().await;
            st.cancel_txs.get(&job_id).cloned()
        };
        let storage_abort_reason: Arc<std::sync::Mutex<Option<String>>> =
            Arc::new(std::sync::Mutex::new(None));

        // Adaptive active-job storage watchdog (zero polling when idle).
        let watchdog = {
            let cleanup = self.cleanup.clone();
            let storage = self.storage.clone();
            let dir = staging_dir.clone();
            let jid = job_id.clone();
            let delivery = req.delivery;
            let ctx = cancel_tx.clone();
            let abort_reason = storage_abort_reason.clone();
            let mut crx = cancel_rx.clone();
            let mut srx = self.shutdown_rx.clone();
            let allow_auto_expand = !(delivery == DeliveryMode::SendToDevice && temp_quota_max > 0);
            tokio::spawn(async move {
                loop {
                    let used = directory_disk_usage(&dir);
                    let vol = inspect_volume(&dir);
                    let margin = vol.available_bytes.saturating_sub(min_free_reserve);
                    let pct_consumed = if estimated_peak_bytes > 0 {
                        (used as f64) / (estimated_peak_bytes as f64)
                    } else {
                        0.0
                    };
                    let next_ms = if margin < 256 * 1024 * 1024 || pct_consumed > 0.85 {
                        150
                    } else if margin < 1024 * 1024 * 1024 || pct_consumed > 0.50 {
                        400
                    } else {
                        900
                    };

                    if delivery == DeliveryMode::SendToDevice {
                        if let Err(err) = cleanup.report_active_usage(&jid, used) {
                            if let Ok(mut guard) = abort_reason.lock() {
                                *guard = Some(err.to_string());
                            }
                            if let Some(tx) = &ctx {
                                let _ = tx.send(true);
                            }
                            break;
                        }
                    }

                    if let Err(err) = storage.report_usage_and_expand(
                        &jid,
                        used,
                        &dir,
                        min_free_reserve,
                        temp_quota_max,
                        delivery == DeliveryMode::SendToDevice,
                    ) {
                        let _ = allow_auto_expand;
                        if let Ok(mut guard) = abort_reason.lock() {
                            *guard = Some(err.to_string());
                        }
                        if let Some(tx) = &ctx {
                            let _ = tx.send(true);
                        }
                        break;
                    }

                    tokio::select! {
                        _ = tokio::time::sleep(std::time::Duration::from_millis(next_ms)) => {}
                        _ = crx.changed() => {
                            if *crx.borrow() {
                                break;
                            }
                        }
                        _ = srx.changed() => {
                            if *srx.borrow() {
                                break;
                            }
                        }
                    }
                }
            })
        };

        let dl_result = self
            .execute_download(
                &job_id,
                &req,
                &retry_social_items,
                &dest_dir,
                &staging_dir,
                &settings,
                cancel_rx.clone(),
            )
            .await;
        watchdog.abort();
        let storage_err = storage_abort_reason.lock().ok().and_then(|mut g| g.take());

        let result: Result<BatchDownloadOutcome> = match (dl_result, storage_err) {
            (_, Some(limit_msg)) => Err(anyhow::anyhow!(limit_msg)),
            (Ok(mut outcome), None) => {
                if req.delivery == DeliveryMode::SendToDevice && outcome.files.len() > 1 {
                    let current_usage = directory_disk_usage(&staging_dir);
                    let payload_bytes: u64 = outcome
                        .files
                        .iter()
                        .filter_map(|p| p.metadata().ok().map(|m| m.len()))
                        .sum();
                    if let Err(limit_err) = self
                        .cleanup
                        .report_active_usage(&job_id, current_usage.saturating_add(payload_bytes))
                    {
                        return self
                            .fail_storage_and_cleanup(
                                &job_id,
                                req.delivery,
                                &staging_dir,
                                limit_err,
                            )
                            .await;
                    }
                    if let Err(limit_err) = self.storage.report_usage_and_expand(
                        &job_id,
                        current_usage.saturating_add(payload_bytes),
                        &staging_dir,
                        min_free_reserve,
                        temp_quota_max,
                        true,
                    ) {
                        return self
                            .fail_storage_and_cleanup(
                                &job_id,
                                req.delivery,
                                &staging_dir,
                                limit_err,
                            )
                            .await;
                    }
                    self.storage.update_state(&job_id, "packaging", None);
                    self.update_job(&job_id, |j| {
                        j.status = JobStatus::Packaging;
                        j.progress_percent = 99.0;
                        j.message = Some(format!(
                            "Packaging {} files into ZIP...",
                            outcome.files.len()
                        ));
                    })
                    .await;
                    let zip_name = format!(
                        "{}.zip",
                        sanitize_filename(
                            req.playlist_title
                                .as_deref()
                                .or(req.title.as_deref())
                                .unwrap_or("protube_bundle")
                        )
                    );
                    let zip_path = dest_dir.join(&zip_name);
                    match tokio::task::spawn_blocking({
                        let files_clone = outcome.files.clone();
                        let zip_clone = zip_path.clone();
                        move || create_zip_bundle(&files_clone, &zip_clone)
                    })
                    .await
                    {
                        Ok(Ok(())) => {
                            outcome.files = vec![zip_path];
                            Ok(outcome)
                        }
                        Ok(Err(e)) => {
                            std::fs::remove_file(&zip_path).ok();
                            Err(anyhow::anyhow!("ZIP packaging failed: {e}"))
                        }
                        Err(e) => {
                            std::fs::remove_file(&zip_path).ok();
                            Err(anyhow::anyhow!("ZIP packaging task failed: {e}"))
                        }
                    }
                } else {
                    Ok(outcome)
                }
            }
            (Err(e), None) => Err(e),
        };

        match result {
            Ok(outcome) => {
                let job_files: Vec<JobFile> = outcome
                    .files
                    .iter()
                    .map(|p| JobFile {
                        name: p
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| "file".into()),
                        path: p.to_string_lossy().to_string(),
                        size_bytes: p.metadata().map(|m| m.len()).unwrap_or(0),
                    })
                    .collect();

                let total_bytes: u64 = job_files.iter().map(|f| f.size_bytes).sum();
                let dl_name = job_files.first().map(|f| f.name.clone());
                let file_paths: Vec<String> = job_files.iter().map(|f| f.path.clone()).collect();

                if req.delivery == DeliveryMode::SendToDevice {
                    self.cleanup.mark_download_ready(&job_id, total_bytes);
                    self.storage.update_state(&job_id, "ready", Some(1800));
                } else {
                    safe_delete_staging_dir(&staging_dir);
                    self.storage.release_reservation(&job_id);
                }

                let history_title = self
                    .get_job(&job_id)
                    .await
                    .map(|j| j.title)
                    .unwrap_or_else(|| "Download".into());

                self.store
                    .add_history(&HistoryEntry {
                        id: job_id.clone(),
                        title: history_title,
                        url: req.url.clone(),
                        source: serde_json::to_string(&req.source)
                            .unwrap_or_default()
                            .trim_matches('"')
                            .to_string(),
                        format: req.format.clone(),
                        delivery: serde_json::to_string(&req.delivery)
                            .unwrap_or_default()
                            .trim_matches('"')
                            .to_string(),
                        file_paths,
                        total_size_bytes: total_bytes,
                        created_at: Utc::now().to_rfc3339(),
                    })
                    .ok();

                let partial_msg = if outcome.failed_items.is_empty() {
                    None
                } else if req.source == InputKind::Instagram {
                    let ok_n = outcome.files.len();
                    let tot_n = outcome.total_items;
                    let fail_n = outcome.failed_items.len();
                    Some(format!(
                        "{ok_n} of {tot_n} media items downloaded successfully. {fail_n} item{} failed.",
                        if fail_n == 1 { "" } else { "s" }
                    ))
                } else {
                    Some(format!(
                        "Completed {} of {}, {} failed",
                        outcome.files.len(),
                        outcome.total_items,
                        outcome.failed_items.len()
                    ))
                };
                let partial_err = if outcome.failed_items.is_empty() {
                    None
                } else {
                    Some(outcome.failed_items.join("; "))
                };
                let failed_social_items = outcome.failed_media_items;

                self.update_job(&job_id, |j| {
                    j.status = JobStatus::Completed;
                    j.progress_percent = 100.0;
                    j.downloaded_bytes = (total_bytes > 0).then_some(total_bytes);
                    j.total_bytes = (total_bytes > 0).then_some(total_bytes);
                    j.remaining_bytes = Some(0);
                    j.stream_phase = if outcome.total_items > 1 {
                        Some(format!(
                            "Playlist {}/{}",
                            job_files.len(),
                            outcome.total_items
                        ))
                    } else {
                        None
                    };
                    j.item_current = (outcome.total_items > 1).then_some(job_files.len());
                    j.speed = None;
                    j.eta = None;
                    j.files = job_files;
                    j.download_file_name = dl_name;
                    j.error = partial_err;
                    j.failed_social_items = failed_social_items;
                    j.cleanup_verified = Some(req.delivery == DeliveryMode::SaveToPc);
                    j.message = Some(partial_msg.unwrap_or_else(|| match req.delivery {
                        DeliveryMode::SaveToPc => "Saved to Downloads".into(),
                        DeliveryMode::SendToDevice => "Ready to save to your device".into(),
                    }));
                })
                .await;
            }
            Err(e) => {
                if is_disk_full_anyhow(&e) {
                    return self
                        .fail_storage_and_cleanup(&job_id, req.delivery, &staging_dir, e)
                        .await;
                }

                let err_msg = e.to_string();
                let is_cancel = (*cancel_rx.borrow() || *self.shutdown_rx.borrow())
                    || err_msg.to_lowercase().contains("cancelled");
                let cleaned = if req.delivery == DeliveryMode::SendToDevice {
                    if is_cancel {
                        self.cleanup.mark_cancelled(&job_id);
                    } else {
                        self.cleanup.mark_failed(&job_id);
                    }
                    self.cleanup.remove_job_now(&job_id);
                    !staging_dir.exists()
                } else {
                    safe_delete_staging_dir(&staging_dir)
                };
                if cleaned {
                    self.storage.release_reservation(&job_id);
                } else {
                    self.storage
                        .mark_cleanup_pending(&job_id, directory_disk_usage(&staging_dir));
                }

                self.update_job(&job_id, |j| {
                    if is_cancel {
                        j.status = JobStatus::Cancelled;
                        j.message = Some("Cancelled".into());
                    } else {
                        j.status = JobStatus::Failed;
                        j.error = Some(err_msg.clone());
                        j.message = Some(format!("Failed: {err_msg}"));
                    }
                    j.cleanup_verified = Some(cleaned);
                    j.speed = None;
                    j.eta = None;
                })
                .await;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_download(
        &self,
        job_id: &str,
        req: &DownloadRequest,
        retry_social_items: &[SocialMediaItem],
        dest_dir: &Path,
        staging_dir: &Path,
        settings: &crate::models::AppSettings,
        cancel_rx: watch::Receiver<bool>,
    ) -> Result<BatchDownloadOutcome> {
        crate::dependencies::require_for_source(req.source).await?;
        let queue_ref = self.clone();
        let jid = job_id.to_string();
        let rt = tokio::runtime::Handle::current();
        let shutdown_rx = self.shutdown_rx.clone();

        match req.source {
            InputKind::YoutubePlaylist => {
                let (pl_title, all_items): (String, Vec<PlaylistItem>) =
                    if !req.playlist_items.is_empty() {
                        (
                            req.playlist_title
                                .clone()
                                .unwrap_or_else(|| "YouTube Playlist".into()),
                            req.playlist_items.clone(),
                        )
                    } else {
                        match inspect_playlist(&req.url, settings).await? {
                            InspectResult::Playlist { title, items, .. } => (title, items),
                            _ => bail!("Failed to resolve playlist items"),
                        }
                    };

                let selected: Vec<PlaylistItem> = if req.playlist_indices.is_empty() {
                    all_items
                } else {
                    all_items
                        .into_iter()
                        .filter(|item| req.playlist_indices.contains(&item.index))
                        .collect()
                };
                if selected.is_empty() {
                    bail!("No playlist items matched your selection");
                }
                let total_selected = selected.len();
                self.update_job(job_id, |j| {
                    j.title = pl_title.clone();
                    j.item_current = Some(0);
                    j.item_total = Some(total_selected);
                })
                .await;

                download_playlist_items_staged(
                    &pl_title,
                    selected,
                    req.media_type,
                    &req.format,
                    req.quality.as_deref(),
                    dest_dir,
                    Some(staging_dir),
                    settings,
                    cancel_rx,
                    shutdown_rx,
                    move |p| {
                        let q = queue_ref.clone();
                        let id = jid.clone();
                        rt.spawn(async move {
                            q.update_active_progress(&id, |j| {
                                j.status = JobStatus::Downloading;
                                j.progress_percent = p.overall_percent;
                                j.downloaded_bytes = p.downloaded_bytes;
                                j.total_bytes = p.total_bytes;
                                j.remaining_bytes = p.remaining_bytes;
                                j.stream_phase = Some(format!(
                                    "Playlist {}/{}",
                                    p.completed.min(p.total),
                                    p.total
                                ));
                                j.item_current = Some(p.completed);
                                j.item_total = Some(p.total);
                                j.speed = p.speed;
                                j.eta = p.eta;
                                j.message = Some(p.current_title);
                            })
                            .await;
                        });
                    },
                )
                .await
            }
            InputKind::Instagram => {
                if !retry_social_items.is_empty() {
                    download_instagram_retry_items_staged(
                        retry_social_items,
                        dest_dir,
                        Some(staging_dir),
                        settings,
                        cancel_rx,
                        shutdown_rx,
                        move |p| {
                            let q = queue_ref.clone();
                            let id = jid.clone();
                            rt.spawn(async move {
                                q.update_active_progress(&id, |j| {
                                    j.progress_percent = p.percent.min(99.9);
                                    j.downloaded_bytes = p.downloaded_bytes;
                                    j.total_bytes = p.total_bytes;
                                    j.remaining_bytes = p.remaining_bytes;
                                    j.stream_phase = Some(p.stream_phase);
                                    j.speed = p.speed;
                                    j.eta = p.eta;
                                    j.message = Some(format!(
                                        "Retrying failed Instagram items ({:.0}%)...",
                                        p.percent
                                    ));
                                })
                                .await;
                            });
                        },
                    )
                    .await
                } else {
                    download_instagram_staged(
                        &req.url,
                        dest_dir,
                        Some(staging_dir),
                        settings,
                        cancel_rx,
                        shutdown_rx,
                        move |p| {
                            let q = queue_ref.clone();
                            let id = jid.clone();
                            rt.spawn(async move {
                                q.update_active_progress(&id, |j| {
                                    j.progress_percent = p.percent.min(99.9);
                                    j.downloaded_bytes = p.downloaded_bytes;
                                    j.total_bytes = p.total_bytes;
                                    j.remaining_bytes = p.remaining_bytes;
                                    j.stream_phase = Some(p.stream_phase);
                                    j.speed = p.speed;
                                    j.eta = p.eta;
                                    j.message = Some(format!(
                                        "Downloading Instagram ({:.0}%)...",
                                        p.percent
                                    ));
                                })
                                .await;
                            });
                        },
                    )
                    .await
                }
            }
            InputKind::Twitter => {
                download_twitter_staged(
                    &req.url,
                    dest_dir,
                    Some(staging_dir),
                    settings,
                    cancel_rx,
                    shutdown_rx,
                    move |p| {
                        let q = queue_ref.clone();
                        let id = jid.clone();
                        rt.spawn(async move {
                            q.update_active_progress(&id, |j| {
                                j.progress_percent = p.percent.min(99.9);
                                j.downloaded_bytes = p.downloaded_bytes;
                                j.total_bytes = p.total_bytes;
                                j.remaining_bytes = p.remaining_bytes;
                                j.stream_phase = Some(p.stream_phase);
                                j.speed = p.speed;
                                j.eta = p.eta;
                                j.message =
                                    Some(format!("Downloading X/Twitter ({:.0}%)...", p.percent));
                            })
                            .await;
                        });
                    },
                )
                .await
            }
            InputKind::YoutubeVideo | InputKind::YoutubeMusic => {
                let path = download_youtube_media_staged(
                    &req.url,
                    req.title.as_deref(),
                    req.media_type,
                    &req.format,
                    req.quality.as_deref(),
                    dest_dir,
                    Some(staging_dir),
                    None,
                    settings,
                    cancel_rx,
                    shutdown_rx,
                    move |p| {
                        let q = queue_ref.clone();
                        let id = jid.clone();
                        rt.spawn(async move {
                            q.update_active_progress(&id, |j| {
                                j.status = if p.stage == "muxing" {
                                    JobStatus::Muxing
                                } else {
                                    JobStatus::Downloading
                                };
                                j.progress_percent = p.percent.min(99.9);
                                if p.downloaded_bytes.is_some() {
                                    j.downloaded_bytes = p.downloaded_bytes;
                                }
                                if p.total_bytes.is_some() {
                                    j.total_bytes = p.total_bytes;
                                }
                                if p.remaining_bytes.is_some() {
                                    j.remaining_bytes = p.remaining_bytes;
                                }
                                j.stream_phase = Some(p.stream_phase.clone());
                                j.speed = p.speed;
                                j.eta = p.eta;
                                j.message = Some(if p.stage == "muxing" {
                                    p.stream_phase.clone()
                                } else {
                                    format!("{} {:.1}%", p.stream_phase, p.percent)
                                });
                            })
                            .await;
                        });
                    },
                )
                .await?;
                Ok(BatchDownloadOutcome {
                    files: vec![path],
                    total_items: 1,
                    failed_items: Vec::new(),
                    failed_media_items: Vec::new(),
                })
            }
        }
    }

    /// Disk-full recovery handler:
    /// 1) Child processes have already been killed & reaped before reaching here.
    /// 2) Delete ONLY this job's private incomplete staging artifacts FIRST (frees space for SQLite!).
    /// 3) Verify deletion; release reservation if verified, otherwise mark cleanup_pending.
    /// 4) Report clear user-facing storage error without affecting sibling jobs' completed files.
    async fn fail_storage_and_cleanup(
        &self,
        job_id: &str,
        delivery: DeliveryMode,
        staging_dir: &Path,
        err: anyhow::Error,
    ) {
        let pre_bytes = directory_disk_usage(staging_dir);
        let cleanup_verified = if delivery == DeliveryMode::SendToDevice {
            self.cleanup.mark_failed(job_id);
            self.cleanup.remove_job_now(job_id);
            !staging_dir.exists()
        } else {
            safe_delete_staging_dir(staging_dir)
        };

        let ledger_err = if cleanup_verified {
            self.storage.try_release_reservation(job_id).err()
        } else {
            let rem = directory_disk_usage(staging_dir);
            self.storage.try_mark_cleanup_pending(job_id, rem).err()
        };

        let mut user_msg =
            format_disk_full_user_error(cleanup_verified, pre_bytes, Some(&err.to_string()));
        if let Some(db_err) = ledger_err {
            tracing::warn!(
                "Disk-full staging cleanup succeeded for {job_id}, but SQLite ledger update failed ({db_err}); next startup reconciliation will finish ledger cleanup."
            );
            user_msg.push_str("\nNote: SQLite ledger update was deferred while disk/database remained unwritable.");
        }
        self.update_job(job_id, |j| {
            j.status = JobStatus::Failed;
            j.error = Some(user_msg.clone());
            j.message = Some(user_msg.clone());
            j.cleanup_verified = Some(cleanup_verified);
            j.speed = None;
            j.eta = None;
        })
        .await;
    }
}

fn safe_delete_staging_dir(dir: &Path) -> bool {
    if !dir.exists() {
        return true;
    }
    if let Ok(m) = std::fs::symlink_metadata(dir) {
        if is_symlink_or_reparse(&m) {
            return false;
        }
    }
    // Verify dir lives inside an explicitly managed ProTube staging/temp instance folder
    let is_managed_job_dir = dir
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with("job_") || n.starts_with("save_job_"))
        && dir
            .parent()
            .and_then(|p| p.parent())
            .and_then(|pp| pp.file_name())
            .and_then(|n| n.to_str())
            == Some("instances");
    if !is_managed_job_dir {
        tracing::warn!("Refusing staging cleanup of unverified path {:?}", dir);
        return false;
    }
    let _ = std::fs::remove_dir_all(dir);
    !dir.exists()
}

fn create_zip_bundle(files: &[PathBuf], zip_path: &Path) -> Result<()> {
    let out = File::create(zip_path)?;
    let mut zip = ZipWriter::new(out);
    let options = SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Stored)
        .large_file(true);
    let mut buf = vec![0u8; 1024 * 64];

    for path in files {
        if !path.exists() || !path.is_file() {
            continue;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "file".into());
        zip.start_file(name, options)?;
        let mut f = File::open(path)?;
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            zip.write_all(&buf[..n])?;
        }
    }
    zip.finish()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AppSettings, DownloadMediaType};
    use std::time::Duration;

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
        {
            let mut st = queue.state.lock().await;
            st.jobs.insert(
                parent_id.clone(),
                JobRecord {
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
                    message: Some(
                        "1 of 2 media items downloaded successfully. 1 item failed.".into(),
                    ),
                    output_dir: base.join("Instagram").to_string_lossy().to_string(),
                    files: vec![],
                    download_file_name: None,
                    error: Some("ig_ABC_00002.jpg: HTTP 503".into()),
                    estimated_peak_bytes: Some(4096),
                    size_confidence: Some(crate::models::SizeConfidence::Estimated),
                    isolation_tier: Some(crate::models::IsolationTier::StrictOs),
                    cleanup_verified: Some(true),
                    failed_social_items: vec![failed_item.clone()],
                    created_at: now.clone(),
                    updated_at: now,
                },
            );
        }

        let retry_rec = queue
            .retry_failed_social_with_origin(&parent_id, RequestOrigin::Local)
            .await
            .expect("retry enqueue should succeed");
        assert_eq!(retry_rec.source, InputKind::Instagram);
        assert!(retry_rec.title.contains("Retry Failed"));
        assert!(!retry_rec.output_dir.ends_with("Instagram/Instagram"));
        {
            let st = queue.state.lock().await;
            let pending = st.pending.back().expect("pending retry work");
            assert_eq!(pending.retry_social_items.len(), 1);
            assert_eq!(pending.retry_social_items[0].filename, "ig_ABC_00002.jpg");
        }

        let _ = queue.cancel_job(&retry_rec.id).await;
        std::fs::remove_dir_all(&base).ok();
    }
}
