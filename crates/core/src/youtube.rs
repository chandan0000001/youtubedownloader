use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde_json::Value;
use tokio::sync::watch;

use crate::detector::{
    extract_youtube_video_id, format_duration, sanitize_filename, validate_and_classify_input,
};
use crate::ffmpeg::probe_video_dimensions;
use crate::models::{
    AppSettings, AudioFormatOption, DownloadMediaType, InputKind, InspectResult, VideoFormatOption,
};
use crate::net_guard::resolve_and_validate_url;
use crate::path_guard::ensure_directory_ready;
use crate::ytdlp::{apply_cookie_args, YtDlpProgress};

const STANDARD_TIERS: &[(u32, &str)] = &[
    (144, "144p"),
    (240, "240p"),
    (360, "360p"),
    (480, "480p"),
    (720, "720p"),
    (1080, "1080p"),
    (1440, "1440p"),
    (2160, "2160p"),
];

pub fn default_audio_options(duration_seconds: Option<u64>) -> Vec<AudioFormatOption> {
    let dur = duration_seconds.unwrap_or(0);
    let mut options = Vec::new();
    for (fmt, label_prefix) in [("mp3", "MP3"), ("m4a", "M4A"), ("wav", "WAV")] {
        for bitrate in ["320", "192", "128"] {
            if fmt == "wav" && bitrate != "320" {
                continue;
            }
            let approx = if dur > 0 {
                if fmt == "wav" {
                    Some(dur * 176_400)
                } else {
                    let kbps: u64 = bitrate.parse().unwrap_or(192);
                    Some((dur * kbps * 1000) / 8)
                }
            } else {
                None
            };
            let label = if fmt == "wav" {
                "WAV Lossless".to_string()
            } else {
                format!("{label_prefix} {bitrate}k")
            };
            options.push(AudioFormatOption {
                format: fmt.to_string(),
                bitrate: bitrate.to_string(),
                label,
                approx_size_bytes: approx,
            });
        }
    }
    options
}

pub async fn inspect_youtube_video(
    url: &str,
    source: InputKind,
    settings: &AppSettings,
) -> Result<InspectResult> {
    let _ = validate_and_classify_input(url)?;
    let canonical = if let Some(vid) = extract_youtube_video_id(url) {
        if source == InputKind::YoutubeMusic {
            format!("https://music.youtube.com/watch?v={vid}")
        } else {
            format!("https://www.youtube.com/watch?v={vid}")
        }
    } else {
        url.trim().to_string()
    };

    let _ = resolve_and_validate_url(&canonical).await?;

    let mut args = vec![
        "--dump-single-json".into(),
        "--no-playlist".into(),
        "--skip-download".into(),
    ];
    apply_cookie_args(&mut args, settings);
    args.push(canonical.clone());

    let info = crate::ytdlp::run_ytdlp_json_sandboxed(
        &args,
        settings.isolation_mode,
        crate::ytdlp::cookie_readonly_paths(settings),
    )
    .await?;
    check_live_or_premiere_allowed(&info)?;
    let id = info["id"].as_str().unwrap_or("video").to_string();
    let title = info["title"]
        .as_str()
        .unwrap_or("YouTube Video")
        .to_string();
    let channel = info["channel"]
        .as_str()
        .or_else(|| info["uploader"].as_str())
        .map(ToString::to_string);
    let duration_seconds = info["duration"].as_f64().map(|d| d.max(0.0) as u64);
    let duration_text = format_duration(duration_seconds);
    let thumbnail = pick_best_thumbnail(&info);

    let video_formats = extract_video_formats(&info);
    let audio_formats = default_audio_options(duration_seconds);

    Ok(InspectResult::Video {
        source,
        id,
        url: canonical,
        title,
        channel,
        duration_seconds,
        duration_text,
        thumbnail,
        video_formats,
        audio_formats,
    })
}

fn pick_best_thumbnail(info: &Value) -> Option<String> {
    if let Some(t) = info["thumbnail"].as_str() {
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    info["thumbnails"]
        .as_array()
        .and_then(|arr| arr.last())
        .and_then(|t| t["url"].as_str())
        .map(ToString::to_string)
}

fn extract_video_formats(info: &Value) -> Vec<VideoFormatOption> {
    let formats = info["formats"].as_array();
    let Some(fmts) = formats else {
        return vec![VideoFormatOption {
            resolution: "720p".into(),
            height: 720,
            ext: "mp4".into(),
            approx_size_bytes: None,
            fps: None,
        }];
    };

    let best_audio_size: u64 = fmts
        .iter()
        .filter(|f| f["vcodec"].as_str() == Some("none") && f["acodec"].as_str() != Some("none"))
        .filter_map(|f| {
            f["filesize"]
                .as_u64()
                .or_else(|| f["filesize_approx"].as_u64())
        })
        .max()
        .unwrap_or(0);

    let mut tiers: BTreeMap<u32, VideoFormatOption> = BTreeMap::new();
    for f in fmts {
        let vcodec = f["vcodec"].as_str().unwrap_or("none");
        if vcodec == "none" {
            continue;
        }
        let h = f["height"].as_u64().unwrap_or(0) as u32;
        if h == 0 {
            continue;
        }
        let Some(&(tier_h, tier_label)) = STANDARD_TIERS
            .iter()
            .rev()
            .find(|&&(th, _)| h >= th.saturating_sub(30))
        else {
            continue;
        };

        let raw_size = f["filesize"]
            .as_u64()
            .or_else(|| f["filesize_approx"].as_u64());
        let has_audio = f["acodec"].as_str().unwrap_or("none") != "none";
        let approx_size_bytes = raw_size.map(|s| if has_audio { s } else { s + best_audio_size });
        let fps = f["fps"].as_f64().map(|x| x.round() as u32);

        tiers
            .entry(tier_h)
            .and_modify(|existing| {
                let new_sz = approx_size_bytes.unwrap_or(0);
                let old_sz = existing.approx_size_bytes.unwrap_or(0);
                if new_sz > old_sz {
                    existing.approx_size_bytes = approx_size_bytes;
                    existing.fps = fps;
                }
            })
            .or_insert(VideoFormatOption {
                resolution: tier_label.to_string(),
                height: tier_h,
                ext: "mp4".into(),
                approx_size_bytes,
                fps,
            });
    }

    let mut list: Vec<VideoFormatOption> = tiers.into_values().collect();
    list.sort_by_key(|a| std::cmp::Reverse(a.height));
    if list.is_empty() {
        list.push(VideoFormatOption {
            resolution: "720p".into(),
            height: 720,
            ext: "mp4".into(),
            approx_size_bytes: None,
            fps: None,
        });
    }
    list
}

#[allow(clippy::too_many_arguments)]
pub async fn download_youtube_media<F>(
    url: &str,
    title_hint: Option<&str>,
    media_type: DownloadMediaType,
    format: &str,
    quality: Option<&str>,
    dest_dir: &Path,
    filename_prefix: Option<&str>,
    settings: &AppSettings,
    cancel_rx: watch::Receiver<bool>,
    shutdown_rx: watch::Receiver<bool>,
    on_progress: F,
) -> Result<PathBuf>
where
    F: FnMut(YtDlpProgress),
{
    download_youtube_media_staged(
        url,
        title_hint,
        media_type,
        format,
        quality,
        dest_dir,
        None,
        filename_prefix,
        settings,
        cancel_rx,
        shutdown_rx,
        on_progress,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn download_youtube_media_staged<F>(
    url: &str,
    title_hint: Option<&str>,
    media_type: DownloadMediaType,
    format: &str,
    quality: Option<&str>,
    dest_dir: &Path,
    staging_root: Option<&Path>,
    filename_prefix: Option<&str>,
    settings: &AppSettings,
    cancel_rx: watch::Receiver<bool>,
    shutdown_rx: watch::Receiver<bool>,
    mut on_progress: F,
) -> Result<PathBuf>
where
    F: FnMut(YtDlpProgress),
{
    let _ = validate_and_classify_input(url)?;
    let _ = resolve_and_validate_url(url).await?;
    ensure_directory_ready(dest_dir)?;

    let safe_prefix = filename_prefix
        .map(|p| {
            let trimmed_end = p.trim_end_matches(' ');
            let had_space = p.ends_with(' ');
            let clean_p = sanitize_filename(trimmed_end);
            if had_space {
                format!("{clean_p} ")
            } else {
                clean_p
            }
        })
        .unwrap_or_default();

    let (target_ext, requested_tag) = match media_type {
        DownloadMediaType::Audio => {
            let audio_fmt = match format.to_lowercase().as_str() {
                "m4a" => "m4a",
                "wav" => "wav",
                _ => "mp3",
            };
            (audio_fmt, String::new())
        }
        DownloadMediaType::Video | DownloadMediaType::Original => {
            let h: u32 = format.trim().trim_end_matches('p').parse().unwrap_or(1080);
            ("mp4", format!(" [{h}p]"))
        }
    };

    let base_stem = sanitize_filename(title_hint.unwrap_or("video"));
    let stage_base = staging_root.unwrap_or(dest_dir);
    let raw_stage_dir = stage_base.join(format!("yt_{}", uuid::Uuid::new_v4().simple()));
    let job_stage_dir = crate::path_guard::ensure_private_staging_dir(&raw_stage_dir)?;
    let stage_template = job_stage_dir.join("stage_item.%(ext)s");

    let mut args = vec![
        "--no-playlist".into(),
        "--break-on-reject".into(),
        "--match-filter".into(),
        "!is_live & live_status!=is_upcoming".into(),
        "--concurrent-fragments".into(),
        "8".into(),
        "--http-chunk-size".into(),
        "10M".into(),
        "--retries".into(),
        "8".into(),
        "--fragment-retries".into(),
        "8".into(),
        "--file-access-retries".into(),
        "5".into(),
        "-o".into(),
        stage_template.to_string_lossy().to_string(),
    ];
    apply_cookie_args(&mut args, settings);

    match media_type {
        DownloadMediaType::Audio => {
            let bitrate = quality.unwrap_or(&settings.default_audio_bitrate);
            args.extend([
                "-f".into(),
                "bestaudio[protocol^=m3u8]/bestaudio/best".into(),
                "-x".into(),
                "--audio-format".into(),
                target_ext.into(),
                "--audio-quality".into(),
                if target_ext == "wav" {
                    "0".into()
                } else {
                    format!("{bitrate}K")
                },
                "--add-metadata".into(),
            ]);
            if settings.embed_thumbnail && target_ext != "wav" {
                args.push("--embed-thumbnail".into());
                if target_ext == "m4a" {
                    args.extend(["--ppa".into(), "EmbedThumbnail+ffmpeg_o:-f mp4".into()]);
                }
            }
        }
        DownloadMediaType::Video | DownloadMediaType::Original => {
            let height: u32 = format.trim().trim_end_matches('p').parse().unwrap_or(1080);
            let (selector, sort) = youtube_video_selector(height);
            args.extend([
                "-f".into(),
                selector,
                "-S".into(),
                sort,
                "--merge-output-format".into(),
                "mp4".into(),
            ]);
        }
    }

    args.push(url.to_string());
    let ro_paths = crate::ytdlp::cookie_readonly_paths(settings);
    let dl_res = crate::ytdlp::run_ytdlp_download_sandboxed(
        &args,
        &job_stage_dir,
        settings.isolation_mode,
        ro_paths,
        cancel_rx,
        shutdown_rx,
        &mut on_progress,
    )
    .await;

    if let Err(e) = dl_res {
        std::fs::remove_dir_all(&job_stage_dir).ok();
        return Err(e);
    }

    on_progress(YtDlpProgress {
        percent: 0.0,
        downloaded_bytes: None,
        total_bytes: None,
        remaining_bytes: None,
        speed: None,
        eta: None,
        stage: "muxing".into(),
        stream_phase: "Verifying and publishing final file".into(),
    });
    let produced = find_newest_created_file(&job_stage_dir)
        .context("download finished but output file was not found")?;
    if !produced.exists() {
        std::fs::remove_dir_all(&job_stage_dir).ok();
        bail!("expected output file missing after yt-dlp finished");
    }

    // For video downloads, tag the filename with the actual downloaded resolution (e.g. [1080p]
    // or [360p] when a playlist caps at max 2160p and a video tops out lower).
    let actual_tag = if matches!(
        media_type,
        DownloadMediaType::Video | DownloadMediaType::Original
    ) {
        if let Some((w, h)) = probe_video_dimensions(&produced).await {
            if let Some(label) = map_dimensions_to_tier_label(w, h) {
                format!(" [{label}]")
            } else {
                requested_tag
            }
        } else {
            requested_tag
        }
    } else {
        requested_tag
    };

    let full_stem = if safe_prefix.is_empty() {
        format!("{base_stem}{actual_tag}")
    } else {
        format!("{safe_prefix}{base_stem}{actual_tag}")
    };

    let publish_res =
        crate::path_guard::publish_staged_file(&produced, dest_dir, &full_stem, target_ext);
    std::fs::remove_dir_all(&job_stage_dir).ok();
    publish_res
}

/// Reject active livestreams and upcoming premieres before downloading, while allowing
/// completed streams (`was_live`) and normal / ended premieres (`not_live`).
pub fn check_live_or_premiere_allowed(info: &Value) -> Result<()> {
    let live_status = info["live_status"].as_str().unwrap_or("");
    let is_live = info["is_live"].as_bool() == Some(true) || live_status == "is_live";
    if is_live {
        bail!(
            "This video is currently streaming live. ProTube blocks active livestreams — please try again after the stream has ended."
        );
    }
    if live_status == "is_upcoming" {
        bail!(
            "This video is an upcoming premiere/livestream that has not finished airing yet. Please try again after it ends."
        );
    }
    Ok(())
}

/// Map probed video stream `(width, height)` to the closest standard tier label (`144p`..`2160p`),
/// handling landscape, ultrawide (e.g. `1920x800`), and portrait Shorts (`1080x1920`).
pub fn map_dimensions_to_tier_label(width: u32, height: u32) -> Option<&'static str> {
    if width == 0 || height == 0 {
        return None;
    }
    let effective = if width > height {
        height.max((width * 9) / 16)
    } else {
        width
    };
    STANDARD_TIERS
        .iter()
        .rev()
        .find(|&&(th, _)| effective >= th.saturating_sub(30))
        .map(|&(_, label)| label)
        .or(Some("144p"))
}

/// Prefer chunked segmented adaptive streams (`m3u8_native` Video + Audio, merged via FFmpeg)
/// so 720p+ and large > 50 MiB videos download fragments concurrently without 403 throttling,
/// falling back cleanly to standard DASH/progressive streams when HLS is absent.
/// Portrait videos (`aspect_ratio < 1`, e.g. 1080x1920 YouTube Shorts) are matched by `width<=H`
/// before falling back to `height<=H` for landscape/square videos so selecting 1080p on a Short
/// downloads 1080x1920 instead of downgrading to 480x854.
fn youtube_video_selector(height: u32) -> (String, String) {
    let selector = format!(
        "bestvideo[width<={height}][aspect_ratio<1][protocol^=m3u8]+bestaudio[protocol^=m3u8]/bestvideo[height<={height}][protocol^=m3u8]+bestaudio[protocol^=m3u8]/bestvideo[width<={height}][aspect_ratio<1][protocol^=m3u8]+bestaudio/bestvideo[height<={height}][protocol^=m3u8]+bestaudio/bestvideo[width<={height}][aspect_ratio<1]+bestaudio/bestvideo[height<={height}]+bestaudio/best[width<={height}][aspect_ratio<1]/best[height<={height}]/best"
    );
    let sort = format!("res:{height},ext:mp4:m4a");
    (selector, sort)
}

fn find_newest_created_file(dir: &Path) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .filter(|p| {
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
            !matches!(ext, "part" | "ytdl" | "temp" | "webp" | "jpg" | "png")
        })
        .collect();

    candidates.sort_by_key(|p| {
        p.metadata()
            .and_then(|m| m.modified())
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH)
    });
    candidates.pop()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_youtube_selector_prefers_chunked_separate_video_audio_and_exact_res() {
        let (sel_720, sort_720) = youtube_video_selector(720);
        assert!(sel_720.contains("bestvideo[width<=720][aspect_ratio<1][protocol^=m3u8]+bestaudio"));
        assert!(sel_720.contains("bestvideo[height<=720][protocol^=m3u8]+bestaudio"));
        assert!(sel_720.contains("bestvideo[width<=720][aspect_ratio<1]+bestaudio"));
        assert!(sel_720.contains("bestvideo[height<=720]+bestaudio"));
        assert_eq!(sort_720, "res:720,ext:mp4:m4a");

        let (sel_2160, sort_2160) = youtube_video_selector(2160);
        assert!(
            sel_2160.contains("bestvideo[width<=2160][aspect_ratio<1][protocol^=m3u8]+bestaudio")
        );
        assert!(sel_2160.contains("bestvideo[height<=2160][protocol^=m3u8]+bestaudio"));
        assert_eq!(sort_2160, "res:2160,ext:mp4:m4a");
    }

    #[test]
    fn test_map_dimensions_to_tier_label_handles_landscape_ultrawide_and_shorts() {
        assert_eq!(map_dimensions_to_tier_label(3840, 2160), Some("2160p"));
        assert_eq!(map_dimensions_to_tier_label(1920, 1080), Some("1080p"));
        assert_eq!(map_dimensions_to_tier_label(640, 360), Some("360p"));
        assert_eq!(map_dimensions_to_tier_label(1920, 800), Some("1080p"));
        assert_eq!(map_dimensions_to_tier_label(1080, 1920), Some("1080p"));
        assert_eq!(map_dimensions_to_tier_label(360, 640), Some("360p"));
    }

    #[test]
    fn test_check_live_or_premiere_allowed_denies_active_allows_ended() {
        assert!(check_live_or_premiere_allowed(&json!({ "is_live": true })).is_err());
        assert!(check_live_or_premiere_allowed(&json!({ "live_status": "is_live" })).is_err());
        assert!(check_live_or_premiere_allowed(&json!({ "live_status": "is_upcoming" })).is_err());
        assert!(check_live_or_premiere_allowed(
            &json!({ "is_live": false, "live_status": "was_live" })
        )
        .is_ok());
        assert!(check_live_or_premiere_allowed(&json!({ "live_status": "not_live" })).is_ok());
    }
}
