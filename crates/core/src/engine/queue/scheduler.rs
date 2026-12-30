use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{bail, Result};
use chrono::Utc;
use tokio::sync::{broadcast, watch, Mutex, Notify};
use uuid::Uuid;

use crate::cleanup::CleanupManager;
use crate::detector::derive_authoritative_source;
use crate::estimator::{
    estimate_storage_requirements, inspect_volume, min_free_reserve_bytes, temp_quota_max_bytes,
};
use crate::models::{
    DeliveryMode, DownloadRequest, InputKind, JobEvent, JobRecord, JobStatus, SocialMediaItem,
};
use crate::path_guard::{resolve_output_dir, resolve_platform_download_dir, RequestOrigin};
use crate::sandbox::{
    enforce_policy_preflight, probe_sandbox_capabilities, resolve_isolation_tier,
};
use crate::storage_coord::{AdmitJobParams, StorageCoordinator};
use crate::store::Store;

use super::runner::safe_delete_staging_dir;
use super::types::{
    default_max_pending_jobs, JobQueue, PendingWork, QueueFullError, SchedulerState, SlotGuard,
    MAX_RETAINED_FINISHED_JOBS,
};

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
                | InputKind::Reddit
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

    pub(super) async fn release_active_slot(&self, job_id: &str) {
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

    #[doc(hidden)]
    pub fn emit(&self, job: JobRecord) {
        let _ = self.events_tx.send(JobEvent { job });
    }

    #[doc(hidden)]
    pub async fn pending_retry_items_for_test(&self) -> Vec<SocialMediaItem> {
        self.state
            .lock()
            .await
            .pending
            .back()
            .map(|p| p.retry_social_items.clone())
            .unwrap_or_default()
    }

    #[doc(hidden)]
    pub async fn update_job<F>(&self, id: &str, f: F)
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
    #[doc(hidden)]
    pub async fn update_active_progress<F>(&self, id: &str, f: F)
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
}
