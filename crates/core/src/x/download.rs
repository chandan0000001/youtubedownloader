use std::path::Path;

use anyhow::{bail, Result};
use tokio::sync::watch;

use crate::detector::{sanitize_filename, validate_and_classify_input};
use crate::models::{AppSettings, BatchDownloadOutcome, InspectResult};
use crate::net_guard::resolve_and_validate_url;
use crate::path_guard::ensure_directory_ready;
use crate::ytdlp::{apply_cookie_args, YtDlpProgress};

use super::inspect::inspect_twitter;

pub async fn download_twitter<F>(
    url: &str,
    dest_dir: &Path,
    settings: &AppSettings,
    cancel_rx: watch::Receiver<bool>,
    shutdown_rx: watch::Receiver<bool>,
    on_progress: F,
) -> Result<BatchDownloadOutcome>
where
    F: FnMut(YtDlpProgress),
{
    download_twitter_staged(
        url,
        dest_dir,
        None,
        settings,
        cancel_rx,
        shutdown_rx,
        on_progress,
    )
    .await
}

pub async fn download_twitter_staged<F>(
    url: &str,
    dest_dir: &Path,
    staging_root: Option<&Path>,
    settings: &AppSettings,
    cancel_rx: watch::Receiver<bool>,
    shutdown_rx: watch::Receiver<bool>,
    mut on_progress: F,
) -> Result<BatchDownloadOutcome>
where
    F: FnMut(YtDlpProgress),
{
    let _ = validate_and_classify_input(url)?;
    let _ = resolve_and_validate_url(url).await?;
    ensure_directory_ready(dest_dir)?;

    if let Ok(InspectResult::Social { items, .. }) = inspect_twitter(url, settings).await {
        if !items.is_empty() && items.iter().all(|i| i.url.starts_with("http")) {
            let outcome = crate::chunked::download_direct_social_items_in_stage(
                &items,
                dest_dir,
                staging_root,
                cancel_rx.clone(),
                shutdown_rx.clone(),
                &mut on_progress,
            )
            .await?;
            if !outcome.files.is_empty() {
                return Ok(outcome);
            }
        }
    }

    let stage_base = staging_root.unwrap_or(dest_dir);
    let raw_stage_dir = stage_base.join(format!("x_{}", uuid::Uuid::new_v4().simple()));
    let stage_dir = crate::path_guard::ensure_private_staging_dir(&raw_stage_dir)?;
    let out_tmpl = stage_dir.join("%(uploader,creator|x)s_%(id)s.%(ext)s");
    let mut args = vec![
        "--concurrent-fragments".into(),
        "6".into(),
        "--http-chunk-size".into(),
        "8M".into(),
        "-o".into(),
        out_tmpl.to_string_lossy().to_string(),
    ];
    apply_cookie_args(&mut args, settings);
    args.push(url.to_string());

    let ro_paths = crate::ytdlp::cookie_readonly_paths(settings);
    let res = crate::ytdlp::run_ytdlp_download_sandboxed(
        &args,
        &stage_dir,
        settings.isolation_mode,
        ro_paths,
        cancel_rx,
        shutdown_rx,
        on_progress,
    )
    .await;
    if let Err(e) = res {
        std::fs::remove_dir_all(&stage_dir).ok();
        return Err(e);
    }

    ensure_directory_ready(dest_dir)?;
    let mut moved = Vec::new();
    for entry in std::fs::read_dir(&stage_dir)?.flatten() {
        let p = entry.path();
        if p.is_file() {
            let fname = p
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "x_media.mp4".into());
            let (stem, ext) = split_stem_ext(&fname);
            match crate::path_guard::publish_staged_file(&p, dest_dir, &stem, &ext) {
                Ok(target) => moved.push(target),
                Err(err) => {
                    std::fs::remove_dir_all(&stage_dir).ok();
                    return Err(err);
                }
            }
        }
    }
    std::fs::remove_dir_all(&stage_dir).ok();

    if moved.is_empty() {
        bail!("X/Twitter download produced no files");
    }
    let total_items = moved.len();
    Ok(BatchDownloadOutcome {
        files: moved,
        total_items,
        failed_items: Vec::new(),
        failed_media_items: Vec::new(),
    })
}

#[doc(hidden)]
pub fn split_stem_ext(filename: &str) -> (String, String) {
    let p = Path::new(filename);
    let stem = p
        .file_stem()
        .map(|s| sanitize_filename(&s.to_string_lossy()))
        .unwrap_or_else(|| "media".into());
    let ext = p
        .extension()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "mp4".into());
    (stem, ext)
}
