use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{bail, Result};
use chrono::Utc;
use tokio::sync::watch;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

use crate::cleanup::directory_disk_usage;
use crate::detector::sanitize_filename;
use crate::estimator::inspect_volume;
use crate::instagram::{download_instagram_retry_items_staged, download_instagram_staged};
use crate::models::{
    BatchDownloadOutcome, DeliveryMode, DownloadRequest, HistoryEntry, InputKind, InspectResult,
    JobFile, JobStatus, PlaylistItem, SocialMediaItem,
};
use crate::path_guard::is_symlink_or_reparse;
use crate::playlist::{download_playlist_items_staged, inspect_playlist};
use crate::reddit::download_reddit_staged;
use crate::storage_coord::{format_disk_full_user_error, is_disk_full_anyhow};
use crate::twitter::download_twitter_staged;
use crate::youtube::download_youtube_media_staged;

use super::types::{JobQueue, PendingWork};

impl JobQueue {
    pub(super) async fn run_job(&self, work: PendingWork) {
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
            InputKind::Reddit => {
                download_reddit_staged(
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
                                    Some(format!("Downloading Reddit ({:.0}%)...", p.percent));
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

pub(super) fn safe_delete_staging_dir(dir: &Path) -> bool {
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

#[doc(hidden)]
pub fn create_zip_bundle(files: &[PathBuf], zip_path: &Path) -> Result<()> {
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
