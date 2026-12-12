use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use tokio::sync::{watch, Mutex, Semaphore};

use crate::detector::{format_duration, validate_and_classify_input};
use crate::models::{
    AppSettings, BatchDownloadOutcome, DownloadMediaType, InspectResult, PlaylistItem,
};
use crate::net_guard::resolve_and_validate_url;
use crate::path_guard::resolve_contained_subdir;
use crate::youtube::default_audio_options;
use crate::ytdlp::apply_cookie_args;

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

    let info = crate::ytdlp::run_ytdlp_json_sandboxed(
        &args,
        settings.isolation_mode,
        crate::ytdlp::cookie_readonly_paths(settings),
    )
    .await?;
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
    download_playlist_items_staged(
        playlist_title,
        items,
        media_type,
        format,
        quality,
        base_dest_dir,
        None,
        settings,
        cancel_rx,
        shutdown_rx,
        on_progress,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn download_playlist_items_staged<F>(
    playlist_title: &str,
    items: Vec<PlaylistItem>,
    media_type: DownloadMediaType,
    format: &str,
    quality: Option<&str>,
    base_dest_dir: &Path,
    staging_root: Option<&Path>,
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

    let playlist_dir = resolve_contained_subdir(base_dest_dir, playlist_title)?;
    let stage_root_owned = staging_root.map(Path::to_path_buf);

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
            let item_stage = stage_root_owned.clone();
            let fmt = fmt.clone();
            let qual = qual.clone();
            let cfg = cfg.clone();
            let prefix = format!("{:0width$} - ", item.index, width = pad_width);

            async move {
                crate::youtube::download_youtube_media_staged(
                    &item.url,
                    Some(&item.title),
                    media_type,
                    &fmt,
                    qual.as_deref(),
                    &item_dir,
                    item_stage.as_deref(),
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

#[derive(Default, Clone)]
struct ItemTransferState {
    percent: f32,
    downloaded: u64,
    total: u64,
    speed_bps: f64,
    finished: bool,
}

struct PlaylistProgressAggregator {
    total_items: usize,
    completed_count: usize,
    items: Vec<ItemTransferState>,
    last_emit: Instant,
}

impl PlaylistProgressAggregator {
    fn new(total_items: usize) -> Self {
        Self {
            total_items,
            completed_count: 0,
            items: vec![ItemTransferState::default(); total_items],
            last_emit: Instant::now() - Duration::from_secs(1),
        }
    }

    fn update_item(&mut self, pos: usize, pct: f32, dl: u64, tot: u64, speed_bps: f64) -> bool {
        if let Some(slot) = self.items.get_mut(pos) {
            slot.percent = pct.clamp(0.0, 99.9);
            slot.downloaded = slot.downloaded.max(dl);
            slot.total = slot.total.max(tot).max(slot.downloaded);
            slot.speed_bps = speed_bps;
        }
        let now = Instant::now();
        if now.duration_since(self.last_emit) >= Duration::from_millis(150) {
            self.last_emit = now;
            true
        } else {
            false
        }
    }

    fn finish_item(&mut self, pos: usize, final_bytes: u64) {
        self.completed_count += 1;
        if let Some(slot) = self.items.get_mut(pos) {
            slot.finished = true;
            slot.percent = 100.0;
            slot.speed_bps = 0.0;
            if final_bytes > 0 {
                slot.downloaded = final_bytes;
                slot.total = final_bytes;
            } else {
                slot.downloaded = slot.total.max(slot.downloaded);
                slot.total = slot.downloaded;
            }
        }
        self.last_emit = Instant::now();
    }

    fn snapshot(&self, current_title: String, completed_only: bool) -> PlaylistProgress {
        let dl_sum: u64 = self.items.iter().map(|i| i.downloaded).sum();
        let tot_sum: u64 = self.items.iter().map(|i| i.total.max(i.downloaded)).sum();
        let pct_sum: f32 = self
            .items
            .iter()
            .map(|i| if i.finished { 100.0 } else { i.percent })
            .sum();
        let overall = if self.total_items > 0 {
            let cap = if self.completed_count >= self.total_items {
                100.0
            } else {
                99.5
            };
            (pct_sum / (self.total_items as f32)).clamp(0.0, cap)
        } else {
            0.0
        };

        let rem = tot_sum.saturating_sub(dl_sum);
        let speed_bps: f64 = self
            .items
            .iter()
            .map(|i| if i.finished { 0.0 } else { i.speed_bps })
            .sum();

        let (speed, eta) = if !completed_only && speed_bps > 1.0 {
            let s = format_playlist_speed(speed_bps);
            let e = if rem > 0 {
                Some(format_duration(Some(
                    (rem as f64 / speed_bps).round() as u64
                )))
            } else {
                None
            };
            (Some(s), e)
        } else {
            (None, None)
        };

        PlaylistProgress {
            completed: self.completed_count,
            total: self.total_items,
            overall_percent: overall,
            current_title,
            downloaded_bytes: (dl_sum > 0).then_some(dl_sum),
            total_bytes: (tot_sum > 0).then_some(tot_sum),
            remaining_bytes: (tot_sum > 0).then_some(rem),
            speed,
            eta,
        }
    }
}

fn parse_speed_bps(raw: Option<&str>) -> f64 {
    let Some(s) = raw.map(str::trim) else {
        return 0.0;
    };
    let lower = s.to_ascii_lowercase();
    let (num_part, mult) = if let Some(v) = lower.strip_suffix("gib/s") {
        (v, 1024.0 * 1024.0 * 1024.0)
    } else if let Some(v) = lower.strip_suffix("mib/s") {
        (v, 1024.0 * 1024.0)
    } else if let Some(v) = lower.strip_suffix("kib/s") {
        (v, 1024.0)
    } else if let Some(v) = lower.strip_suffix("gb/s") {
        (v, 1_000_000_000.0)
    } else if let Some(v) = lower.strip_suffix("mb/s") {
        (v, 1_000_000.0)
    } else if let Some(v) = lower.strip_suffix("kb/s") {
        (v, 1_000.0)
    } else if let Some(v) = lower.strip_suffix("b/s") {
        (v, 1.0)
    } else {
        return 0.0;
    };
    num_part.trim().parse::<f64>().unwrap_or(0.0) * mult
}

fn format_playlist_speed(bps: f64) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    const KIB: f64 = 1024.0;
    if bps >= MIB {
        format!("{:.2}MiB/s", bps / MIB)
    } else if bps >= KIB {
        format!("{:.1}KiB/s", bps / KIB)
    } else {
        format!("{:.0}B/s", bps)
    }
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
    let agg = Arc::new(StdMutex::new(PlaylistProgressAggregator::new(total)));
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
        let agg_ref = agg.clone();
        let files_ref = downloaded_files.clone();
        let cb_ref = cb.clone();
        let fetch_ref = fetcher.clone();

        let handle = tokio::spawn(async move {
            let _permit = permit;
            let title_for_cb = item.title.clone();
            let item_label = format!("#{}: {}", item.index, item.title);
            let cb_inner = cb_ref.clone();
            let agg_inner = agg_ref.clone();

            let mut track_base = 0u64;
            let mut prev_track_dl = 0u64;
            let mut prev_track_tot = 0u64;

            let progress_box: Box<dyn FnMut(crate::ytdlp::YtDlpProgress) + Send> =
                Box::new(move |p| {
                    let dl = p.downloaded_bytes.unwrap_or(0);
                    let tot = p.total_bytes.unwrap_or(dl);
                    if prev_track_tot > 0 && dl + 64 * 1024 < prev_track_dl {
                        track_base = track_base.saturating_add(prev_track_dl.max(prev_track_tot));
                    }
                    prev_track_dl = dl;
                    prev_track_tot = tot.max(dl);

                    let item_dl = track_base.saturating_add(dl);
                    let item_tot = track_base.saturating_add(tot.max(dl));
                    let speed_bps = parse_speed_bps(p.speed.as_deref());

                    let maybe_snap = agg_inner.lock().ok().and_then(|mut g| {
                        if g.update_item(pos, p.percent, item_dl, item_tot, speed_bps) {
                            Some(g.snapshot(title_for_cb.clone(), false))
                        } else {
                            None
                        }
                    });
                    if let Some(snap) = maybe_snap {
                        cb_inner(snap);
                    }
                });

            let res = fetch_ref(item.clone(), cancel_clone, shutdown_clone, progress_box).await;

            match res {
                Ok(path) => {
                    let actual_sz = path.metadata().map(|m| m.len()).unwrap_or(0);
                    files_ref.lock().await.push((pos, path));

                    let snap = agg_ref.lock().ok().map(|mut g| {
                        g.finish_item(pos, actual_sz);
                        g.snapshot(item.title, true)
                    });
                    if let Some(s) = snap {
                        cb_ref(s);
                    }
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
        failed_media_items: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_playlist_aggregator_never_regresses_downloaded_bytes_across_workers() {
        let mut agg = PlaylistProgressAggregator::new(3);
        agg.update_item(0, 50.0, 50_000_000, 100_000_000, 2_000_000.0);
        agg.last_emit = Instant::now() - Duration::from_secs(1);
        agg.update_item(1, 20.0, 40_000_000, 200_000_000, 3_000_000.0);
        let s1 = agg.snapshot("Track 2".into(), false);
        assert_eq!(s1.downloaded_bytes, Some(90_000_000));
        assert_eq!(s1.total_bytes, Some(300_000_000));
        assert_eq!(s1.speed.as_deref(), Some("4.77MiB/s"));

        // Even when worker 0 emits a lower byte report (e.g. second track), total downloaded stays monotonic
        agg.update_item(0, 80.0, 80_000_000, 100_000_000, 2_500_000.0);
        let s2 = agg.snapshot("Track 1".into(), false);
        assert_eq!(s2.downloaded_bytes, Some(120_000_000));
        assert!(s2.overall_percent > s1.overall_percent);
    }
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

    #[cfg(unix)]
    #[tokio::test]
    async fn test_download_playlist_items_rejects_symlink_playlist_dir() {
        let tmp = std::env::temp_dir().join(format!("protube_pl_sym_{}", uuid::Uuid::new_v4()));
        let base = tmp.join("Downloads");
        let outside = tmp.join("Outside");
        std::fs::create_dir_all(&base).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        let pl_name = crate::detector::sanitize_filename("Attack Playlist");
        std::os::unix::fs::symlink(&outside, base.join(&pl_name)).unwrap();

        let (_c_tx, c_rx) = watch::channel(false);
        let (_s_tx, s_rx) = watch::channel(false);
        let settings = AppSettings::default();
        let res = download_playlist_items(
            "Attack Playlist",
            vec![dummy_item(1)],
            DownloadMediaType::Video,
            "720p",
            None,
            &base,
            &settings,
            c_rx,
            s_rx,
            |_| {},
        )
        .await;
        assert!(res.is_err());
        std::fs::remove_dir_all(&tmp).ok();
    }
}
