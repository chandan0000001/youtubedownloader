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

use crate::cleanup::CleanupManager;
use crate::detector::{sanitize_filename, validate_and_classify_input};
use crate::instagram::download_instagram;
use crate::models::{
    BatchDownloadOutcome, DeliveryMode, DownloadRequest, HistoryEntry, InputKind, InspectResult,
    JobEvent, JobFile, JobRecord, JobStatus, PlaylistItem,
};
use crate::path_guard::{resolve_output_dir, resolve_platform_download_dir, RequestOrigin};
use crate::playlist::{download_playlist_items, inspect_playlist};
use crate::store::Store;
use crate::twitter::download_twitter;
use crate::youtube::download_youtube_media;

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
    dest_dir: PathBuf,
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

    pub fn with_limits(
        store: Store,
        cleanup: CleanupManager,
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
                    self.cleanup.remove_dir_now(&removed.dest_dir);
                }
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
        // Validate input URL/query before allocating queue slot or filesystem resources
        let _ = validate_and_classify_input(&req.url)?;

        let settings = self.store.get_settings()?;
        let approved_root = PathBuf::from(&settings.output_dir);

        let dest_dir = match req.delivery {
            DeliveryMode::SaveToPc => {
                let base = resolve_output_dir(&approved_root, req.output_dir.as_deref(), origin)?;
                resolve_platform_download_dir(
                    &base,
                    req.source,
                    req.media_type,
                    settings.organize_by_platform,
                )?
            }
            DeliveryMode::SendToDevice => {
                self.cleanup.ensure_capacity_for_new_job()?;
                // Create temp dir only after checking queue capacity and temp storage budget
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
        let final_dest_dir = if req.delivery == DeliveryMode::SendToDevice {
            self.cleanup.create_job_dir(&job_id)?
        } else {
            dest_dir
        };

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
            created_at: now.clone(),
            updated_at: now,
        };

        st.cancel_txs.insert(job_id.clone(), cancel_tx);
        st.jobs.insert(job_id.clone(), record.clone());
        st.order.push_back(job_id.clone());
        st.pending.push_back(PendingWork {
            job_id,
            req,
            dest_dir: final_dest_dir,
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
                    q.run_job(work.job_id, work.req, work.dest_dir, work.cancel_rx)
                        .await;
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

    async fn run_job(
        &self,
        job_id: String,
        req: DownloadRequest,
        dest_dir: PathBuf,
        cancel_rx: watch::Receiver<bool>,
    ) {
        if *cancel_rx.borrow() || *self.shutdown_rx.borrow() {
            self.update_job(&job_id, |j| {
                j.status = JobStatus::Cancelled;
                j.message = Some("Cancelled".into());
            })
            .await;
            if req.delivery == DeliveryMode::SendToDevice {
                self.cleanup.remove_dir_now(&dest_dir);
            }
            return;
        }

        let settings = self.store.get_settings().unwrap_or_default();
        let result: Result<BatchDownloadOutcome> = match self
            .execute_download(&job_id, &req, &dest_dir, &settings, cancel_rx.clone())
            .await
        {
            Ok(mut outcome) => {
                if req.delivery == DeliveryMode::SendToDevice && outcome.files.len() > 1 {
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
                        Ok(Err(e)) => Err(anyhow::anyhow!("ZIP packaging failed: {e}")),
                        Err(e) => Err(anyhow::anyhow!("ZIP packaging task failed: {e}")),
                    }
                } else {
                    Ok(outcome)
                }
            }
            Err(e) => Err(e),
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
                    j.message = Some(partial_msg.unwrap_or_else(|| match req.delivery {
                        DeliveryMode::SaveToPc => "Saved to Downloads".into(),
                        DeliveryMode::SendToDevice => "Ready to save to your device".into(),
                    }));
                })
                .await;
            }
            Err(e) => {
                let err_msg = e.to_string();
                let is_cancel = *cancel_rx.borrow()
                    || *self.shutdown_rx.borrow()
                    || err_msg.to_lowercase().contains("cancelled");
                if req.delivery == DeliveryMode::SendToDevice {
                    self.cleanup.remove_dir_now(&dest_dir);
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
                    j.speed = None;
                    j.eta = None;
                })
                .await;
            }
        }
    }

    async fn execute_download(
        &self,
        job_id: &str,
        req: &DownloadRequest,
        dest_dir: &Path,
        settings: &crate::models::AppSettings,
        cancel_rx: watch::Receiver<bool>,
    ) -> Result<BatchDownloadOutcome> {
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

                download_playlist_items(
                    &pl_title,
                    selected,
                    req.media_type,
                    &req.format,
                    req.quality.as_deref(),
                    dest_dir,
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
                download_instagram(
                    &req.url,
                    dest_dir,
                    settings,
                    cancel_rx,
                    shutdown_rx,
                    move |p| {
                        let q = queue_ref.clone();
                        let id = jid.clone();
                        rt.spawn(async move {
                            q.update_active_progress(&id, |j| {
                                j.progress_percent = p.percent;
                                j.downloaded_bytes = p.downloaded_bytes;
                                j.total_bytes = p.total_bytes;
                                j.remaining_bytes = p.remaining_bytes;
                                j.stream_phase = Some(p.stream_phase);
                                j.speed = p.speed;
                                j.eta = p.eta;
                                j.message =
                                    Some(format!("Downloading Instagram ({:.0}%)...", p.percent));
                            })
                            .await;
                        });
                    },
                )
                .await
            }
            InputKind::Twitter => {
                download_twitter(
                    &req.url,
                    dest_dir,
                    settings,
                    cancel_rx,
                    shutdown_rx,
                    move |p| {
                        let q = queue_ref.clone();
                        let id = jid.clone();
                        rt.spawn(async move {
                            q.update_active_progress(&id, |j| {
                                j.progress_percent = p.percent;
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
                let path = download_youtube_media(
                    &req.url,
                    req.title.as_deref(),
                    req.media_type,
                    &req.format,
                    req.quality.as_deref(),
                    dest_dir,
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
                                j.progress_percent = p.percent;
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
                                    "Merging / converting with FFmpeg...".into()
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
                })
            }
        }
    }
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
}
