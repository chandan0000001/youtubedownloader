use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{bail, Result};
use chrono::Utc;
use tokio::sync::{broadcast, watch, Mutex, RwLock, Semaphore};
use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

use crate::cleanup::CleanupManager;
use crate::detector::sanitize_filename;
use crate::instagram::download_instagram;
use crate::models::{
    DeliveryMode, DownloadRequest, HistoryEntry, InputKind, InspectResult,
    JobEvent, JobFile, JobRecord, JobStatus, PlaylistItem,
};
use crate::playlist::{download_playlist_items, inspect_playlist};
use crate::store::Store;
use crate::twitter::download_twitter;
use crate::youtube::download_youtube_media;

struct JobControl {
    cancel_tx: watch::Sender<bool>,
    temp_dir: Option<PathBuf>,
}

#[derive(Clone)]
pub struct JobQueue {
    store: Store,
    cleanup: CleanupManager,
    jobs: Arc<RwLock<HashMap<String, JobRecord>>>,
    order: Arc<RwLock<Vec<String>>>,
    controls: Arc<Mutex<HashMap<String, JobControl>>>,
    events_tx: broadcast::Sender<JobEvent>,
    semaphore: Arc<Mutex<(usize, Arc<Semaphore>)>>,
}

impl JobQueue {
    pub fn new(store: Store, cleanup: CleanupManager) -> Self {
        let concurrency = store
            .get_settings()
            .map(|s| s.max_concurrent_jobs.clamp(1, 6))
            .unwrap_or(3);
        let (events_tx, _) = broadcast::channel(512);
        Self {
            store,
            cleanup,
            jobs: Arc::new(RwLock::new(HashMap::new())),
            order: Arc::new(RwLock::new(Vec::new())),
            controls: Arc::new(Mutex::new(HashMap::new())),
            events_tx,
            semaphore: Arc::new(Mutex::new((concurrency, Arc::new(Semaphore::new(concurrency))))),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<JobEvent> {
        self.events_tx.subscribe()
    }

    pub async fn list_jobs(&self) -> Vec<JobRecord> {
        let order = self.order.read().await;
        let jobs = self.jobs.read().await;
        order
            .iter()
            .rev()
            .filter_map(|id| jobs.get(id).cloned())
            .collect()
    }

    pub async fn get_job(&self, id: &str) -> Option<JobRecord> {
        self.jobs.read().await.get(id).cloned()
    }

    pub async fn mark_file_delivered(&self, id: &str) {
        let mut ctrl_guard = self.controls.lock().await;
        if let Some(ctrl) = ctrl_guard.get_mut(id) {
            if let Some(temp_dir) = ctrl.temp_dir.take() {
                self.cleanup.remove_dir_now(&temp_dir);
            }
        }
    }

    pub async fn cancel_job(&self, id: &str) -> bool {
        let mut existed = false;
        if let Some(ctrl) = self.controls.lock().await.get(id) {
            ctrl.cancel_tx.send(true).ok();
            existed = true;
        }
        if let Some(job) = self.jobs.write().await.get_mut(id) {
            if !matches!(
                job.status,
                JobStatus::Completed | JobStatus::Failed | JobStatus::Cancelled
            ) {
                job.status = JobStatus::Cancelled;
                job.message = Some("Cancelled".into());
                job.updated_at = Utc::now().to_rfc3339();
                let snapshot = job.clone();
                let _ = self.events_tx.send(JobEvent { job: snapshot });
                existed = true;
            }
        }
        existed
    }

    pub async fn enqueue(&self, req: DownloadRequest) -> Result<JobRecord> {
        let settings = self.store.get_settings()?;
        let desired_conc = settings.max_concurrent_jobs.clamp(1, 6);
        let sem = {
            let mut guard = self.semaphore.lock().await;
            if guard.0 != desired_conc {
                *guard = (desired_conc, Arc::new(Semaphore::new(desired_conc)));
            }
            guard.1.clone()
        };

        let job_id = Uuid::new_v4().simple().to_string()[..12].to_string();
        let now = Utc::now().to_rfc3339();
        let title = req
            .title
            .clone()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| req.url.clone());

        let dest_dir = match req.delivery {
            DeliveryMode::SaveToPc => {
                let raw = req
                    .output_dir
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&settings.output_dir);
                PathBuf::from(raw)
            }
            DeliveryMode::SendToDevice => self.cleanup.create_job_dir(&job_id)?,
        };

        let temp_dir_for_ctrl = if req.delivery == DeliveryMode::SendToDevice {
            Some(dest_dir.clone())
        } else {
            None
        };

        let (cancel_tx, cancel_rx) = watch::channel(false);
        self.controls.lock().await.insert(
            job_id.clone(),
            JobControl {
                cancel_tx,
                temp_dir: temp_dir_for_ctrl,
            },
        );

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
            queue_position: None,
            message: Some("Queued...".into()),
            output_dir: dest_dir.to_string_lossy().to_string(),
            files: Vec::new(),
            download_file_name: None,
            error: None,
            created_at: now.clone(),
            updated_at: now,
        };

        self.jobs.write().await.insert(job_id.clone(), record.clone());
        self.order.write().await.push(job_id.clone());
        self.emit(record.clone());

        let queue = self.clone();
        tokio::spawn(async move {
            queue.run_job(job_id, req, dest_dir, sem, cancel_rx).await;
        });

        Ok(record)
    }

    fn emit(&self, job: JobRecord) {
        let _ = self.events_tx.send(JobEvent { job });
    }

    async fn update_job<F>(&self, id: &str, f: F)
    where
        F: FnOnce(&mut JobRecord),
    {
        let mut jobs = self.jobs.write().await;
        if let Some(job) = jobs.get_mut(id) {
            f(job);
            job.updated_at = Utc::now().to_rfc3339();
            let snapshot = job.clone();
            drop(jobs);
            self.emit(snapshot);
        }
    }

    async fn run_job(
        self,
        job_id: String,
        req: DownloadRequest,
        dest_dir: PathBuf,
        sem: Arc<Semaphore>,
        mut cancel_rx: watch::Receiver<bool>,
    ) {
        let permit = tokio::select! {
            p = sem.acquire_owned() => match p {
                Ok(p) => p,
                Err(_) => return,
            },
            _ = cancel_rx.changed() => {
                if *cancel_rx.borrow() {
                    self.update_job(&job_id, |j| {
                        j.status = JobStatus::Cancelled;
                        j.message = Some("Cancelled".into());
                    }).await;
                    if req.delivery == DeliveryMode::SendToDevice {
                        self.cleanup.remove_dir_now(&dest_dir);
                    }
                    return;
                }
                return;
            }
        };

        if *cancel_rx.borrow() {
            drop(permit);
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

        self.update_job(&job_id, |j| {
            j.status = JobStatus::Downloading;
            j.queue_position = None;
            j.message = Some("Starting download...".into());
        })
        .await;

        let settings = self.store.get_settings().unwrap_or_default();
        let result = self
            .execute_download(&job_id, &req, &dest_dir, &settings, cancel_rx.clone())
            .await;

        drop(permit);

        match result {
            Ok(mut files) => {
                if req.delivery == DeliveryMode::SendToDevice && files.len() > 1 {
                    self.update_job(&job_id, |j| {
                        j.status = JobStatus::Packaging;
                        j.progress_percent = 99.0;
                        j.message = Some(format!("Packaging {} files into ZIP...", files.len()));
                    })
                    .await;
                    let zip_name = format!(
                        "{}.zip",
                        sanitize_filename(
                            req.playlist_title
                                .as_deref()
                                .or(req.title.as_deref())
                                .unwrap_or("mediahub_bundle")
                        )
                    );
                    let zip_path = dest_dir.join(&zip_name);
                    match tokio::task::spawn_blocking({
                        let files_clone = files.clone();
                        let zip_clone = zip_path.clone();
                        move || create_zip_bundle(&files_clone, &zip_clone)
                    })
                    .await
                    {
                        Ok(Ok(())) => {
                            files = vec![zip_path];
                        }
                        Ok(Err(e)) => {
                            tracing::warn!("ZIP creation failed, keeping individual files: {e}");
                        }
                        Err(e) => {
                            tracing::warn!("ZIP task panic: {e}");
                        }
                    }
                }

                let job_files: Vec<JobFile> = files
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
                    self.cleanup.release_active(&dest_dir);
                }

                let history_title = self
                    .jobs
                    .read()
                    .await
                    .get(&job_id)
                    .map(|j| j.title.clone())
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

                self.update_job(&job_id, |j| {
                    j.status = JobStatus::Completed;
                    j.progress_percent = 100.0;
                    j.speed = None;
                    j.eta = None;
                    j.files = job_files;
                    j.download_file_name = dl_name;
                    j.message = Some(match req.delivery {
                        DeliveryMode::SaveToPc => "Saved to Downloads".into(),
                        DeliveryMode::SendToDevice => "Ready to save to your device".into(),
                    });
                })
                .await;
            }
            Err(e) => {
                let err_msg = e.to_string();
                let is_cancel = *cancel_rx.borrow() || err_msg.to_lowercase().contains("cancelled");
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
    ) -> Result<Vec<PathBuf>> {
        let queue_ref = self.clone();
        let jid = job_id.to_string();
        let rt = tokio::runtime::Handle::current();

        match req.source {
            InputKind::YoutubePlaylist => {
                let (pl_title, all_items): (String, Vec<PlaylistItem>) = if !req.playlist_items.is_empty() {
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
                    move |p| {
                        let q = queue_ref.clone();
                        let id = jid.clone();
                        rt.spawn(async move {
                            q.update_job(&id, |j| {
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
                                j.message = Some(format!(
                                    "Playlist {}/{}: {}",
                                    p.completed.min(p.total),
                                    p.total,
                                    p.current_title
                                ));
                            })
                            .await;
                        });
                    },
                )
                .await
            }
            InputKind::Instagram => {
                let sub_dir = if req.delivery == DeliveryMode::SaveToPc {
                    dest_dir.to_path_buf()
                } else {
                    dest_dir.to_path_buf()
                };
                download_instagram(&req.url, &sub_dir, settings, cancel_rx, move |p| {
                    let q = queue_ref.clone();
                    let id = jid.clone();
                    rt.spawn(async move {
                        q.update_job(&id, |j| {
                            j.progress_percent = p.percent;
                            j.downloaded_bytes = p.downloaded_bytes;
                            j.total_bytes = p.total_bytes;
                            j.remaining_bytes = p.remaining_bytes;
                            j.stream_phase = Some(p.stream_phase);
                            j.speed = p.speed;
                            j.eta = p.eta;
                            j.message = Some(format!("Downloading Instagram ({:.0}%)...", p.percent));
                        })
                        .await;
                    });
                })
                .await
            }
            InputKind::Twitter => {
                download_twitter(&req.url, dest_dir, settings, cancel_rx, move |p| {
                    let q = queue_ref.clone();
                    let id = jid.clone();
                    rt.spawn(async move {
                        q.update_job(&id, |j| {
                            j.progress_percent = p.percent;
                            j.downloaded_bytes = p.downloaded_bytes;
                            j.total_bytes = p.total_bytes;
                            j.remaining_bytes = p.remaining_bytes;
                            j.stream_phase = Some(p.stream_phase);
                            j.speed = p.speed;
                            j.eta = p.eta;
                            j.message = Some(format!("Downloading X/Twitter ({:.0}%)...", p.percent));
                        })
                        .await;
                    });
                })
                .await
            }
            InputKind::YoutubeVideo | InputKind::YoutubeMusic | InputKind::SearchQuery => {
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
                    move |p| {
                        let q = queue_ref.clone();
                        let id = jid.clone();
                        rt.spawn(async move {
                            q.update_job(&id, |j| {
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
                Ok(vec![path])
            }
        }
    }
}

fn create_zip_bundle(files: &[PathBuf], zip_path: &Path) -> Result<()> {
    let out = File::create(zip_path)?;
    let mut zip = ZipWriter::new(out);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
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
