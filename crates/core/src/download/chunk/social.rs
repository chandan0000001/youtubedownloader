use std::path::Path;

use anyhow::{bail, Result};
use tokio::sync::watch;
use uuid::Uuid;

use crate::detector::sanitize_filename;
use crate::models::{BatchDownloadOutcome, SocialMediaItem};
use crate::ytdlp::YtDlpProgress;

use super::range::{StreamTrackSpec, CHUNKED_THRESHOLD_BYTES};
use super::tracks::download_tracks_with_threshold_and_progress;

/// Download a slice of extracted direct social media items (`Instagram` / `X`) into `dest_dir`,
/// automatically engaging > 50 MiB parallel chunked download + merge for large videos and recording
/// any per-item failures cleanly instead of silently skipping them.
pub async fn download_direct_social_items<F>(
    items: &[SocialMediaItem],
    dest_dir: &Path,
    cancel_rx: watch::Receiver<bool>,
    shutdown_rx: watch::Receiver<bool>,
    on_progress: F,
) -> Result<BatchDownloadOutcome>
where
    F: FnMut(YtDlpProgress),
{
    download_direct_social_items_in_stage(
        items,
        dest_dir,
        None,
        cancel_rx,
        shutdown_rx,
        on_progress,
    )
    .await
}

pub async fn download_direct_social_items_in_stage<F>(
    items: &[SocialMediaItem],
    dest_dir: &Path,
    stage_root: Option<&Path>,
    cancel_rx: watch::Receiver<bool>,
    shutdown_rx: watch::Receiver<bool>,
    on_progress: F,
) -> Result<BatchDownloadOutcome>
where
    F: FnMut(YtDlpProgress),
{
    download_direct_social_items_inner(
        items,
        dest_dir,
        stage_root,
        cancel_rx,
        shutdown_rx,
        false,
        on_progress,
    )
    .await
}

#[doc(hidden)]
pub async fn download_direct_social_items_with_options<F>(
    items: &[SocialMediaItem],
    dest_dir: &Path,
    cancel_rx: watch::Receiver<bool>,
    shutdown_rx: watch::Receiver<bool>,
    allow_loopback_for_test: bool,
    on_progress: F,
) -> Result<BatchDownloadOutcome>
where
    F: FnMut(YtDlpProgress),
{
    download_direct_social_items_inner(
        items,
        dest_dir,
        None,
        cancel_rx,
        shutdown_rx,
        allow_loopback_for_test,
        on_progress,
    )
    .await
}

async fn download_direct_social_items_inner<F>(
    items: &[SocialMediaItem],
    dest_dir: &Path,
    stage_root: Option<&Path>,
    cancel_rx: watch::Receiver<bool>,
    shutdown_rx: watch::Receiver<bool>,
    allow_loopback_for_test: bool,
    mut on_progress: F,
) -> Result<BatchDownloadOutcome>
where
    F: FnMut(YtDlpProgress),
{
    let base = stage_root.unwrap_or(dest_dir);
    let raw_stage_dir = base.join(format!("social_{}", Uuid::new_v4().simple()));
    let stage_dir = crate::path_guard::ensure_private_staging_dir(&raw_stage_dir)?;
    let mut saved = Vec::new();
    let mut failed_items = Vec::new();
    let mut failed_media_items = Vec::new();
    let total = items.len();

    for (idx, item) in items.iter().enumerate() {
        if *cancel_rx.borrow() || *shutdown_rx.borrow() {
            std::fs::remove_dir_all(&stage_dir).ok();
            bail!("Cancelled by user");
        }
        let p = Path::new(&item.filename);
        let stem = p
            .file_stem()
            .map(|s| sanitize_filename(&s.to_string_lossy()))
            .unwrap_or_else(|| "media".into());
        let ext = p
            .extension()
            .map(|s| s.to_string_lossy().to_string())
            .filter(|e| !e.is_empty())
            .unwrap_or_else(|| "mp4".into());

        let staged_file = stage_dir.join(format!("item_{idx}.{ext}"));
        let spec = StreamTrackSpec {
            label: format!("Item {}/{total}", idx + 1),
            url: item.url.clone(),
            headers: item.http_headers.clone(),
            known_size: item.estimated_bytes,
            ext: ext.clone(),
            video_codec: None,
            audio_codec: None,
            dest_file: staged_file.clone(),
        };

        let phase = if total > 1 {
            format!("Item {}/{total}", idx + 1)
        } else {
            "Downloading".to_string()
        };

        let res = download_tracks_with_threshold_and_progress(
            vec![spec],
            &stage_dir,
            phase,
            cancel_rx.clone(),
            shutdown_rx.clone(),
            CHUNKED_THRESHOLD_BYTES,
            allow_loopback_for_test,
            |mut prog| {
                if total > 1 {
                    let base = (idx as f32 / total as f32) * 100.0;
                    prog.percent = (base + prog.percent / (total as f32)).clamp(0.0, 99.5);
                }
                on_progress(prog);
            },
        )
        .await;

        match res {
            Ok(_) if staged_file.exists() => {
                match crate::path_guard::publish_staged_file(&staged_file, dest_dir, &stem, &ext) {
                    Ok(out_path) => saved.push(out_path),
                    Err(pub_err) => {
                        std::fs::remove_file(&staged_file).ok();
                        if crate::storage_coord::is_disk_full_anyhow(&pub_err) {
                            failed_items.push(format!(
                                "Item #{} ({}): disk full during publish: {pub_err}",
                                idx + 1,
                                item.filename
                            ));
                            failed_media_items.push(item.clone());
                            for (rem_idx, rem_item) in items.iter().enumerate().skip(idx + 1) {
                                failed_items.push(format!(
                                    "Item #{} ({}): skipped after filesystem full",
                                    rem_idx + 1,
                                    rem_item.filename
                                ));
                                failed_media_items.push(rem_item.clone());
                            }
                            std::fs::remove_dir_all(&stage_dir).ok();
                            if saved.is_empty() {
                                return Err(pub_err);
                            }
                            break;
                        }
                        failed_items.push(format!(
                            "Item #{} ({}): publish error: {pub_err}",
                            idx + 1,
                            item.filename
                        ));
                        failed_media_items.push(item.clone());
                    }
                }
            }
            Ok(_) => {
                std::fs::remove_file(&staged_file).ok();
                failed_items.push(format!(
                    "Item #{} ({}): empty file produced",
                    idx + 1,
                    item.filename
                ));
                failed_media_items.push(item.clone());
            }
            Err(e) => {
                std::fs::remove_file(&staged_file).ok();
                if *cancel_rx.borrow() || *shutdown_rx.borrow() {
                    std::fs::remove_dir_all(&stage_dir).ok();
                    return Err(e);
                }
                if crate::storage_coord::is_disk_full_anyhow(&e) {
                    failed_items.push(format!(
                        "Item #{} ({}): disk full: {e}",
                        idx + 1,
                        item.filename
                    ));
                    failed_media_items.push(item.clone());
                    for (rem_idx, rem_item) in items.iter().enumerate().skip(idx + 1) {
                        failed_items.push(format!(
                            "Item #{} ({}): skipped after filesystem full",
                            rem_idx + 1,
                            rem_item.filename
                        ));
                        failed_media_items.push(rem_item.clone());
                    }
                    std::fs::remove_dir_all(&stage_dir).ok();
                    if saved.is_empty() {
                        return Err(e);
                    }
                    break;
                }
                failed_items.push(format!("Item #{} ({}): {e}", idx + 1, item.filename));
                failed_media_items.push(item.clone());
            }
        }
    }

    std::fs::remove_dir_all(&stage_dir).ok();
    Ok(BatchDownloadOutcome {
        files: saved,
        total_items: total,
        failed_items,
        failed_media_items,
    })
}
