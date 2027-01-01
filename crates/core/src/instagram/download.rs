use std::path::Path;

use anyhow::{bail, Result};
use tokio::sync::watch;

use crate::detector::{sanitize_filename, validate_and_classify_input};
use crate::gallerydl::{
    apply_instagram_cookie_args, classify_instagram_error, has_instagram_auth_configured,
    instagram_cookie_readonly_paths,
};
use crate::models::{AppSettings, BatchDownloadOutcome, InspectResult, SocialMediaItem};
use crate::net_guard::resolve_and_validate_url;
use crate::path_guard::ensure_directory_ready;
use crate::ytdlp::{run_ytdlp_download_sandboxed, YtDlpProgress};

use super::extract::{inspect_instagram_detailed, is_image_ext, is_reel_kind};

pub async fn download_instagram<F>(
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
    download_instagram_staged(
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

pub async fn download_instagram_retry_items_staged<F>(
    items: &[SocialMediaItem],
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
    if items.is_empty() {
        bail!("No failed Instagram items to retry");
    }
    ensure_directory_ready(dest_dir)?;
    let outcome = crate::chunked::download_direct_social_items_in_stage(
        items,
        dest_dir,
        staging_root,
        cancel_rx,
        shutdown_rx,
        &mut on_progress,
    )
    .await?;

    if !outcome.files.is_empty() {
        return Ok(outcome);
    }
    let reason = outcome.failed_items.join("; ");
    let kind = classify_instagram_error(&reason);
    bail!(
        "{}",
        kind.format_user_error(&reason, has_instagram_auth_configured(settings))
    );
}

pub async fn download_instagram_staged<F>(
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

    let details = inspect_instagram_detailed(url, settings).await?;
    let items = match &details.inspect {
        InspectResult::Social { items, .. } => items.clone(),
        _ => bail!("Unexpected inspect result kind for Instagram"),
    };

    if !details.requires_page_download && !items.is_empty() {
        let outcome = crate::chunked::download_direct_social_items_in_stage(
            &items,
            dest_dir,
            staging_root,
            cancel_rx,
            shutdown_rx,
            &mut on_progress,
        )
        .await?;

        if !outcome.files.is_empty() {
            return Ok(outcome);
        }
        let reason = outcome.failed_items.join("; ");
        let kind = classify_instagram_error(&reason);
        bail!(
            "{}",
            kind.format_user_error(&reason, has_instagram_auth_configured(settings))
        );
    }

    // Stream fallback via sandboxed yt-dlp (DASH/HLS streams on single reels/videos)
    let stage_base = staging_root.unwrap_or(dest_dir);
    let raw_stage_dir = stage_base.join(format!("ig_{}", uuid::Uuid::new_v4().simple()));
    let stage_dir = crate::path_guard::ensure_private_staging_dir(&raw_stage_dir)?;
    let sc = sanitize_filename(&details.target.shortcode);
    let out_tmpl = stage_dir.join(format!("ig_{sc}_%(autonumber)05d.%(ext)s"));
    let mut args = vec![
        "--concurrent-fragments".into(),
        "8".into(),
        "--http-chunk-size".into(),
        "4M".into(),
        "-f".into(),
        "bestvideo*+bestaudio/best".into(),
        "-o".into(),
        out_tmpl.to_string_lossy().to_string(),
    ];
    let mut ro_paths = Vec::new();
    if has_instagram_auth_configured(settings) {
        apply_instagram_cookie_args(&mut args, settings);
        ro_paths = instagram_cookie_readonly_paths(settings);
    }
    args.push(details.target.canonical_url.clone());

    let res = run_ytdlp_download_sandboxed(
        &args,
        &stage_dir,
        settings.isolation_mode,
        ro_paths,
        cancel_rx.clone(),
        shutdown_rx.clone(),
        &mut on_progress,
    )
    .await;
    if let Err(e) = res {
        std::fs::remove_dir_all(&stage_dir).ok();
        if !items.is_empty() && items.iter().all(|i| i.kind == "video") {
            let outcome = crate::chunked::download_direct_social_items_in_stage(
                &items,
                dest_dir,
                staging_root,
                cancel_rx,
                shutdown_rx,
                &mut on_progress,
            )
            .await?;
            if !outcome.files.is_empty() {
                return Ok(outcome);
            }
        }
        return Err(e);
    }

    let mut staged_files: Vec<std::path::PathBuf> = std::fs::read_dir(&stage_dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    staged_files.sort();

    if is_reel_kind(&details.target.post_kind)
        && !staged_files.is_empty()
        && staged_files.iter().all(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(is_image_ext)
        })
    {
        std::fs::remove_dir_all(&stage_dir).ok();
        bail!("Instagram Reel video stream unavailable (thumbnail-only fallback rejected)");
    }

    ensure_directory_ready(dest_dir)?;
    let mut moved = Vec::new();
    for p in staged_files {
        let fname = p
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "ig_media.mp4".into());
        let (stem, ext) = split_stem_ext(&fname);
        match crate::path_guard::publish_staged_file(&p, dest_dir, &stem, &ext) {
            Ok(target) => moved.push(target),
            Err(err) => {
                std::fs::remove_dir_all(&stage_dir).ok();
                return Err(err);
            }
        }
    }
    std::fs::remove_dir_all(&stage_dir).ok();

    if moved.is_empty() {
        bail!("Instagram download produced no files");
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
