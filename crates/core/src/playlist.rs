use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{bail, Result};
use tokio::sync::{watch, Mutex, Semaphore};

use crate::detector::{format_duration, sanitize_filename, validate_and_classify_input};
use crate::models::{
    AppSettings, BatchDownloadOutcome, DownloadMediaType, InspectResult, PlaylistItem,
};
use crate::net_guard::resolve_and_validate_url;
use crate::path_guard::ensure_directory_ready;
use crate::youtube::{default_audio_options, download_youtube_media};
use crate::ytdlp::{apply_cookie_args, run_ytdlp_json};

pub async fn inspect_playlist(url: &str, settings: &AppSettings) -> Result<InspectResult> {
    let _ = validate_and_classify_input(url)?;
    let _ = resolve_and_validate_url(url).await?;

    let mut args = vec![
        "--flat-playlist".into(),
        "--dump-single-json".into(),
        "--yes-playlist".into(),
    ];
    apply_cookie_args(&mut args, settings);
    args.push(url.trim().to_string());

    let info = run_ytdlp_json(&args).await?;
    let id = info["id"].as_str().unwrap_or("playlist").to_string();
    let title = info["title"]
        .as_str()
        .unwrap_or("YouTube Playlist")
        .to_string();
    let channel = info["channel"]
        .as_str()
        .or_else(|| info["uploader"].as_str())
        .map(ToString::to_string);
    let thumbnail = info["thumbnails"]
        .as_array()
        .and_then(|arr| arr.last())
        .and_then(|t| t["url"].as_str())
        .map(ToString::to_string);

    let entries = info["entries"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("Playlist has no entries"))?;

    let mut items = Vec::new();
    for (idx, entry) in entries.iter().enumerate() {
        let vid_id = entry["id"].as_str().unwrap_or("").to_string();
        let entry_title = entry["title"].as_str().unwrap_or("Untitled").to_string();
        if entry_title == "[Private video]" || entry_title == "[Deleted video]" {
            continue;
        }
        let item_url = entry["url"]
            .as_str()
            .map(|u| {
                if u.starts_with("http") {
                    u.to_string()
                } else {
                    format!("https://www.youtube.com/watch?v={u}")
                }
            })
            .unwrap_or_else(|| format!("https://www.youtube.com/watch?v={vid_id}"));

        let duration_seconds = entry["duration"].as_f64().map(|d| d.max(0.0) as u64);
        let item_thumb = entry["thumbnails"]
            .as_array()
            .and_then(|arr| arr.last())
            .and_then(|t| t["url"].as_str())
            .map(ToString::to_string)
            .or_else(|| {
                if !vid_id.is_empty() {
                    Some(format!("https://i.ytimg.com/vi/{vid_id}/hqdefault.jpg"))
                } else {
                    None
                }
            });

        items.push(PlaylistItem {
            index: idx + 1,
            id: vid_id,
            title: entry_title,
            url: item_url,
            duration_seconds,
            duration_text: format_duration(duration_seconds),
            channel: entry["channel"]
                .as_str()
                .or_else(|| entry["uploader"].as_str())
                .map(ToString::to_string),
            thumbnail: item_thumb,
        });
    }

    if items.is_empty() {
        bail!("No playable videos found in playlist");
    }

    Ok(InspectResult::Playlist {
        id,
        url: url.trim().to_string(),
        title,
        channel,
        item_count: items.len(),
        thumbnail: thumbnail.or_else(|| items.first().and_then(|i| i.thumbnail.clone())),
        items,
        default_video_qualities: vec![
            "2160p".into(),
            "1440p".into(),
            "1080p".into(),
            "720p".into(),
            "480p".into(),
            "360p".into(),
        ],
        audio_formats: default_audio_options(None),
    })
}

#[derive(Debug, Clone)]
pub struct PlaylistProgress {
    pub completed: usize,
    pub total: usize,
    pub overall_percent: f32,
    pub current_title: String,
    pub downloaded_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    pub remaining_bytes: Option<u64>,
    pub speed: Option<String>,
    pub eta: Option<String>,
}

#[allow(clippy::too_many_arguments)]
pub async fn download_playlist_items<F>(
    playlist_title: &str,
    items: Vec<PlaylistItem>,
    media_type: DownloadMediaType,
    format: &str,
    quality: Option<&str>,
    base_dest_dir: &Path,
    settings: &AppSettings,
    cancel_rx: watch::Receiver<bool>,
    shutdown_rx: watch::Receiver<bool>,
    on_progress: F,
) -> Result<BatchDownloadOutcome>
where
    F: Fn(PlaylistProgress) + Send + Sync + 'static,
{
    if items.is_empty() {
        bail!("No playlist items selected");
    }

    let folder_name = sanitize_filename(playlist_title);
    let playlist_dir = base_dest_dir.join(folder_name);
    ensure_directory_ready(&playlist_dir)?;

    let concurrency = settings.max_concurrent_jobs.clamp(1, 4);
    let total = items.len();
    let pad_width = total.to_string().len().max(2);
    let fmt = format.to_string();
    let qual = quality.map(ToString::to_string);
    let cfg = settings.clone();

    run_playlist_workers(
        items,
        concurrency,
        cancel_rx,
        shutdown_rx,
        on_progress,
        move |item, cancel_clone, shutdown_clone, mut cb_item| {
            let item_dir = playlist_dir.clone();
            let fmt = fmt.clone();
            let qual = qual.clone();
            let cfg = cfg.clone();
            let prefix = format!("{:0width$} - ", item.index, width = pad_width);

            async move {
                download_youtube_media(
                    &item.url,
                    Some(&item.title),
                    media_type,
                    &fmt,
                    qual.as_deref(),
                    &item_dir,
                    Some(&prefix),
                    &cfg,
                    cancel_clone,
                    shutdown_clone,
                    &mut *cb_item,
                )
                .await
            }
        },
    )
    .await
}

async fn run_playlist_workers<F, FetchFn, Fut>(
    items: Vec<PlaylistItem>,
    concurrency: usize,
    cancel_rx: watch::Receiver<bool>,
    shutdown_rx: watch::Receiver<bool>,
    on_progress: F,
    fetcher: FetchFn,
) -> Result<BatchDownloadOutcome>
where
    F: Fn(PlaylistProgress) + Send + Sync + 'static,
    FetchFn: Fn(
            PlaylistItem,
            watch::Receiver<bool>,
            watch::Receiver<bool>,
            Box<dyn FnMut(crate::ytdlp::YtDlpProgress) + Send>,
        ) -> Fut
        + Send
        + Sync
        + 'static,
    Fut: Future<Output = Result<PathBuf>> + Send + 'static,
{
    let total = items.len();
    let sem = Arc::new(Semaphore::new(concurrency.clamp(1, 4)));
    let completed = Arc::new(Mutex::new(0usize));
    let downloaded_files = Arc::new(Mutex::new(Vec::<(usize, PathBuf)>::new()));
    let cb = Arc::new(on_progress);
    let fetcher = Arc::new(fetcher);

    let mut handles = Vec::with_capacity(total);
    for (pos, item) in items.into_iter().enumerate() {
        let permit = sem.clone().acquire_owned().await?;
        if *cancel_rx.borrow() || *shutdown_rx.borrow() {
            drop(permit);
            break;
        }

        let cancel_clone = cancel_rx.clone();
        let shutdown_clone = shutdown_rx.clone();
        let completed_ref = completed.clone();
        let files_ref = downloaded_files.clone();
        let cb_ref = cb.clone();
        let fetch_ref = fetcher.clone();

        let handle = tokio::spawn(async move {
            let _permit = permit;
            let title_for_cb = item.title.clone();
            let item_label = format!("#{}: {}", item.index, item.title);
            let cb_inner = cb_ref.clone();
            let completed_inner = completed_ref.clone();

            let progress_box: Box<dyn FnMut(crate::ytdlp::YtDlpProgress) + Send> =
                Box::new(move |p| {
                    let done_now = completed_inner.try_lock().map(|g| *g).unwrap_or(0);
                    let overall =
                        (((done_now as f32) + (p.percent / 100.0)) / (total as f32)) * 100.0;
                    cb_inner(PlaylistProgress {
                        completed: done_now,
                        total,
                        overall_percent: overall.clamp(0.0, 99.5),
                        current_title: title_for_cb.clone(),
                        downloaded_bytes: p.downloaded_bytes,
                        total_bytes: p.total_bytes,
                        remaining_bytes: p.remaining_bytes,
                        speed: p.speed,
                        eta: p.eta,
                    });
                });

            let res = fetch_ref(item.clone(), cancel_clone, shutdown_clone, progress_box).await;

            match res {
                Ok(path) => {
                    let mut done_guard = completed_ref.lock().await;
                    *done_guard += 1;
                    let done_count = *done_guard;
                    drop(done_guard);

                    files_ref.lock().await.push((pos, path));
                    cb_ref(PlaylistProgress {
                        completed: done_count,
                        total,
                        overall_percent: ((done_count as f32) / (total as f32)) * 100.0,
                        current_title: item.title,
                        downloaded_bytes: None,
                        total_bytes: None,
                        remaining_bytes: None,
                        speed: None,
                        eta: None,
                    });
                    Ok(())
                }
                Err(e) => Err(format!("{item_label} ({e})")),
            }
        });
        handles.push(handle);
    }

    let mut errors = Vec::new();
    for h in handles {
        match h.await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => errors.push(e),
            Err(e) => errors.push(e.to_string()),
        }
    }

    if *cancel_rx.borrow() || *shutdown_rx.borrow() {
        bail!("Cancelled by user");
    }

    let mut files = downloaded_files.lock().await.clone();
    files.sort_by_key(|(pos, _)| *pos);
    let ordered: Vec<PathBuf> = files.into_iter().map(|(_, p)| p).collect();

    if ordered.is_empty() {
        bail!(
            "All playlist items failed: {}",
            errors.first().cloned().unwrap_or_default()
        );
    }

    Ok(BatchDownloadOutcome {
        files: ordered,
        total_items: total,
        failed_items: errors,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn dummy_item(idx: usize) -> PlaylistItem {
        PlaylistItem {
            index: idx,
            id: format!("id_{idx}"),
            title: format!("Track {idx}"),
            url: format!("https://www.youtube.com/watch?v=dQw4w9WgX{idx:02}"),
            duration_seconds: Some(60),
            duration_text: "01:00".into(),
            channel: None,
            thumbnail: None,
        }
    }

    #[tokio::test]
    async fn test_playlist_partial_failures_report_exact_counts() {
        let tmp = std::env::temp_dir().join(format!("protube_pl_p_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let items: Vec<PlaylistItem> = (1..=5).map(dummy_item).collect();
        let (_c_tx, c_rx) = watch::channel(false);
        let (_s_tx, s_rx) = watch::channel(false);
        let dir = tmp.clone();

        let out = run_playlist_workers(
            items,
            2,
            c_rx,
            s_rx,
            |_| {},
            move |item, _, _, _| {
                let d = dir.clone();
                async move {
                    if item.index == 2 || item.index == 4 {
                        bail!("video unavailable");
                    }
                    let f = d.join(format!("{}.mp4", item.index));
                    std::fs::write(&f, b"ok")?;
                    Ok(f)
                }
            },
        )
        .await
        .unwrap();

        assert_eq!(out.total_items, 5);
        assert_eq!(out.files.len(), 3);
        assert_eq!(out.failed_items.len(), 2);
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[tokio::test]
    async fn test_playlist_cancellation_awaits_running_tasks_and_returns_cancelled() {
        let tmp = std::env::temp_dir().join(format!("protube_pl_c_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let items: Vec<PlaylistItem> = (1..=5).map(dummy_item).collect();
        let (c_tx, c_rx) = watch::channel(false);
        let (_s_tx, s_rx) = watch::channel(false);
        let dir = tmp.clone();

        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(30)).await;
            let _ = c_tx.send(true);
        });

        let res = run_playlist_workers(
            items,
            1,
            c_rx,
            s_rx,
            |_| {},
            move |item, _cancel, _shutdown, _| {
                let d = dir.clone();
                async move {
                    tokio::time::sleep(Duration::from_millis(60)).await;
                    let f = d.join(format!("{}.mp4", item.index));
                    std::fs::write(&f, b"ok")?;
                    Ok(f)
                }
            },
        )
        .await;

        assert!(res
            .unwrap_err()
            .to_string()
            .to_lowercase()
            .contains("cancelled"));
        std::fs::remove_dir_all(&tmp).ok();
    }
}
