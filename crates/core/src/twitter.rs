use std::path::Path;
use std::sync::LazyLock;

use anyhow::{bail, Result};
use regex::Regex;
use serde_json::Value;
use tokio::sync::watch;

use crate::detector::{sanitize_filename, validate_and_classify_input};
use crate::models::{AppSettings, BatchDownloadOutcome, InputKind, InspectResult, SocialMediaItem};
use crate::net_guard::{fetch_validated_json, resolve_and_validate_url};
use crate::path_guard::ensure_directory_ready;
use crate::ytdlp::{apply_cookie_args, run_ytdlp_json, YtDlpProgress};

static X_STATUS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^https?://(?:www\.|mobile\.|m\.)?(?:twitter\.com|x\.com|fxtwitter\.com|vxtwitter\.com)/([^/]+)/status/(\d+)")
        .expect("valid regex")
});

fn is_image_ext(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "jpg" | "jpeg" | "png" | "webp" | "avif"
    )
}

fn infer_x_image_ext_and_orig_url(raw_url: &str) -> (String, String) {
    if let Ok(mut parsed) = url::Url::parse(raw_url) {
        let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
        let query_format = parsed
            .query_pairs()
            .find(|(k, _)| k == "format")
            .map(|(_, v)| v.to_ascii_lowercase());
        let path_ext = Path::new(parsed.path())
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase());
        let ext = query_format
            .or(path_ext)
            .filter(|e| is_image_ext(e))
            .unwrap_or_else(|| "jpg".to_string());

        if host == "pbs.twimg.com" && parsed.path().starts_with("/media/") {
            let mut pairs: Vec<(String, String)> = parsed
                .query_pairs()
                .filter(|(k, _)| k != "name")
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();
            pairs.push(("name".into(), "orig".into()));
            {
                let mut q = parsed.query_pairs_mut();
                q.clear();
                for (k, v) in pairs {
                    q.append_pair(&k, &v);
                }
            }
            return (ext, parsed.to_string());
        }
        return (ext, raw_url.to_string());
    }
    ("jpg".into(), raw_url.to_string())
}

fn pick_best_fx_video_url(media: &Value) -> Option<&str> {
    if let Some(formats) = media["formats"].as_array() {
        let best_mp4 = formats
            .iter()
            .filter_map(|f| {
                let u = f["url"].as_str()?;
                let container = f["container"].as_str().unwrap_or("");
                let is_mp4 = container.eq_ignore_ascii_case("mp4") || u.contains(".mp4");
                if !is_mp4 {
                    return None;
                }
                let bitrate = f["bitrate"].as_u64().unwrap_or(0);
                Some((bitrate, u))
            })
            .max_by_key(|(b, _)| *b)
            .map(|(_, u)| u);
        if best_mp4.is_some() {
            return best_mp4;
        }
    }
    media["url"].as_str()
}

pub async fn inspect_twitter(url: &str, settings: &AppSettings) -> Result<InspectResult> {
    let _ = validate_and_classify_input(url)?;
    let _ = resolve_and_validate_url(url).await?;

    let x_cap = X_STATUS_RE.captures(url.trim());
    let tweet_id_opt = x_cap.as_ref().and_then(|c| c.get(2)).map(|m| m.as_str());

    if let Some(caps) = x_cap {
        let user = caps.get(1).map(|m| m.as_str()).unwrap_or("i");
        let tweet_id = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        if !tweet_id.is_empty() {
            let endpoints = [
                (
                    format!("https://api.fxtwitter.com/{user}/status/{tweet_id}"),
                    false,
                ),
                (
                    format!("https://api.vxtwitter.com/{user}/status/{tweet_id}"),
                    true,
                ),
                (
                    format!("https://api.fixupx.com/{user}/status/{tweet_id}"),
                    false,
                ),
            ];
            for (ep, is_vx) in endpoints {
                if let Ok(data) = fetch_validated_json(&ep).await {
                    let parsed = if is_vx {
                        parse_vxtwitter(&data, tweet_id)
                    } else {
                        parse_fxtwitter(&data, tweet_id)
                    };
                    if let Some((title, author, items)) = parsed {
                        let thumb = items.first().and_then(|i| {
                            i.thumbnail.clone().or_else(|| {
                                if i.kind == "photo" {
                                    Some(i.url.clone())
                                } else {
                                    None
                                }
                            })
                        });
                        return Ok(InspectResult::Social {
                            source: InputKind::Twitter,
                            url: url.trim().to_string(),
                            title,
                            author,
                            thumbnail: thumb,
                            items,
                            authentication: Some("Not required".to_string()),
                        });
                    }
                }
            }
        }
    }

    let mut args = vec!["--dump-single-json".into(), "--skip-download".into()];
    apply_cookie_args(&mut args, settings);
    args.push(url.trim().to_string());
    let info = run_ytdlp_json(&args).await?;

    let title = info["title"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("X Post")
        .to_string();
    let author = info["uploader"]
        .as_str()
        .or_else(|| info["uploader_id"].as_str())
        .map(ToString::to_string);
    let thumb = info["thumbnail"].as_str().map(ToString::to_string);
    let tid = tweet_id_opt.unwrap_or("post");

    let mut items = Vec::new();
    if let Some(entries) = info["entries"].as_array() {
        for (i, entry) in entries.iter().enumerate() {
            let direct = entry["url"]
                .as_str()
                .or_else(|| entry["webpage_url"].as_str())
                .unwrap_or(url.trim());
            let ext = entry["ext"].as_str().unwrap_or("mp4");
            let vcodec = entry["vcodec"].as_str().unwrap_or("");
            let is_photo = is_image_ext(ext) && (vcodec.is_empty() || vcodec == "none");
            let kind = if is_photo { "photo" } else { "video" };
            let est = entry["filesize"]
                .as_u64()
                .or_else(|| entry["filesize_approx"].as_u64());
            items.push(SocialMediaItem {
                index: i + 1,
                kind: kind.into(),
                url: direct.to_string(),
                filename: format!("x_{tid}_{}.{ext}", i + 1),
                thumbnail: entry["thumbnail"].as_str().map(ToString::to_string),
                estimated_bytes: est,
                http_headers: Vec::new(),
            });
        }
    }

    if items.is_empty() {
        let ext = info["ext"].as_str().unwrap_or("mp4");
        let vcodec = info["vcodec"].as_str().unwrap_or("");
        let is_photo = is_image_ext(ext) && (vcodec.is_empty() || vcodec == "none");
        let direct_url = info["url"].as_str().unwrap_or(url.trim()).to_string();
        let est = info["filesize"]
            .as_u64()
            .or_else(|| info["filesize_approx"].as_u64());
        items.push(SocialMediaItem {
            index: 1,
            kind: if is_photo { "photo" } else { "video" }.into(),
            url: direct_url,
            filename: format!("{}.{ext}", sanitize_filename(&title)),
            thumbnail: thumb.clone(),
            estimated_bytes: est,
            http_headers: Vec::new(),
        });
    }

    Ok(InspectResult::Social {
        source: InputKind::Twitter,
        url: url.trim().to_string(),
        title,
        author,
        thumbnail: thumb,
        items,
        authentication: Some("Not required".to_string()),
    })
}

fn parse_vxtwitter(
    data: &Value,
    tweet_id: &str,
) -> Option<(String, Option<String>, Vec<SocialMediaItem>)> {
    let author = data["user_screen_name"]
        .as_str()
        .or_else(|| data["user_name"].as_str())
        .map(ToString::to_string);
    let text = data["text"].as_str().unwrap_or("X Post");
    let title = if text.trim().is_empty() {
        format!("X_{tweet_id}")
    } else {
        text.chars().take(80).collect()
    };

    let mut items = Vec::new();
    if let Some(arr) = data["media_extended"].as_array() {
        for (i, m) in arr.iter().enumerate() {
            let Some(media_url) = m["url"].as_str().filter(|u| !u.is_empty()) else {
                continue;
            };
            let mtype = m["type"].as_str().unwrap_or("image");
            let kind = match mtype {
                "video" => "video",
                "gif" => "gif",
                _ => "photo",
            };
            let (ext, final_url) = if kind == "photo" {
                infer_x_image_ext_and_orig_url(media_url)
            } else {
                ("mp4".to_string(), media_url.to_string())
            };
            items.push(SocialMediaItem {
                index: i + 1,
                kind: kind.to_string(),
                url: final_url,
                filename: format!("x_{tweet_id}_{}.{ext}", i + 1),
                thumbnail: m["thumbnail_url"].as_str().map(ToString::to_string),
                estimated_bytes: m["size"].as_u64().or_else(|| m["filesize"].as_u64()),
                http_headers: Vec::new(),
            });
        }
    } else if let Some(urls) = data["mediaURLs"].as_array() {
        for (i, u) in urls.iter().enumerate() {
            let Some(media_url) = u.as_str().filter(|u| !u.is_empty()) else {
                continue;
            };
            let is_vid = media_url.contains(".mp4") || media_url.contains("/vid/");
            let kind = if is_vid { "video" } else { "photo" };
            let (ext, final_url) = if is_vid {
                ("mp4".to_string(), media_url.to_string())
            } else {
                infer_x_image_ext_and_orig_url(media_url)
            };
            items.push(SocialMediaItem {
                index: i + 1,
                kind: kind.into(),
                url: final_url,
                filename: format!("x_{tweet_id}_{}.{ext}", i + 1),
                thumbnail: None,
                estimated_bytes: None,
                http_headers: Vec::new(),
            });
        }
    }

    if items.is_empty() {
        None
    } else {
        Some((title, author, items))
    }
}

fn parse_fxtwitter(
    data: &Value,
    tweet_id: &str,
) -> Option<(String, Option<String>, Vec<SocialMediaItem>)> {
    let tweet = &data["tweet"];
    if tweet.is_null() {
        return None;
    }
    let author = tweet["author"]["screen_name"]
        .as_str()
        .or_else(|| tweet["author"]["name"].as_str())
        .map(ToString::to_string);
    let text = tweet["text"].as_str().unwrap_or("X Post");
    let title = if text.trim().is_empty() {
        format!("X_{tweet_id}")
    } else {
        text.chars().take(80).collect()
    };

    let mut items = Vec::new();
    if let Some(all) = tweet["media"]["all"].as_array() {
        for (i, m) in all.iter().enumerate() {
            let mtype = m["type"].as_str().unwrap_or("photo");
            let kind = match mtype {
                "video" => "video",
                "gif" => "gif",
                _ => "photo",
            };
            let media_url = if kind == "photo" {
                m["url"].as_str()
            } else {
                pick_best_fx_video_url(m)
            };
            let Some(media_url) = media_url.filter(|u| !u.is_empty()) else {
                continue;
            };
            let (ext, final_url) = if kind == "photo" {
                infer_x_image_ext_and_orig_url(media_url)
            } else {
                ("mp4".to_string(), media_url.to_string())
            };
            items.push(SocialMediaItem {
                index: i + 1,
                kind: kind.into(),
                url: final_url,
                filename: format!("x_{tweet_id}_{}.{ext}", i + 1),
                thumbnail: m["thumbnail_url"].as_str().map(ToString::to_string),
                estimated_bytes: m["size"].as_u64().or_else(|| m["filesize"].as_u64()),
                http_headers: Vec::new(),
            });
        }
    }

    if items.is_empty() {
        None
    } else {
        Some((title, author, items))
    }
}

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

fn split_stem_ext(filename: &str) -> (String, String) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_parse_vxtwitter_and_fxtwitter_payloads() {
        let vx = json!({
            "user_screen_name": "dev_user",
            "text": "Demo clip post",
            "media_extended": [
                { "type": "video", "url": "https://video.twimg.com/clip.mp4", "thumbnail_url": "https://pbs.twimg.com/thumb.jpg" },
                { "type": "image", "url": "https://pbs.twimg.com/img.jpg" }
            ]
        });
        let (title, author, items) = parse_vxtwitter(&vx, "12345").unwrap();
        assert_eq!(title, "Demo clip post");
        assert_eq!(author.as_deref(), Some("dev_user"));
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].kind, "video");
        assert_eq!(items[0].filename, "x_12345_1.mp4");
        assert_eq!(items[1].kind, "photo");
        assert_eq!(items[1].filename, "x_12345_2.jpg");

        let fx = json!({
            "tweet": {
                "author": { "screen_name": "fx_user" },
                "text": "FX post",
                "media": {
                    "all": [
                        { "type": "gif", "url": "https://video.twimg.com/anim.mp4" }
                    ]
                }
            }
        });
        let (_, fx_author, fx_items) = parse_fxtwitter(&fx, "999").unwrap();
        assert_eq!(fx_author.as_deref(), Some("fx_user"));
        assert_eq!(fx_items.len(), 1);
        assert_eq!(fx_items[0].kind, "gif");
        assert_eq!(
            split_stem_ext("x_post.webm"),
            ("x_post".into(), "webm".into())
        );

        let (png_ext, orig_url) = infer_x_image_ext_and_orig_url(
            "https://pbs.twimg.com/media/AbCdEf?format=png&name=large",
        );
        assert_eq!(png_ext, "png");
        assert!(orig_url.contains("name=orig"));

        let fx_multi_bitrate = json!({
            "tweet": {
                "author": { "screen_name": "hd_user" },
                "text": "Multi bitrate",
                "media": {
                    "all": [
                        {
                            "type": "video",
                            "url": "https://video.twimg.com/low.mp4",
                            "formats": [
                                { "container": "mp4", "bitrate": 832000, "url": "https://video.twimg.com/low.mp4" },
                                { "container": "mp4", "bitrate": 2176000, "url": "https://video.twimg.com/hd1080.mp4" }
                            ]
                        },
                        {
                            "type": "gif",
                            "url": "https://video.twimg.com/tweet_video/loop.mp4"
                        }
                    ]
                }
            }
        });
        let (_, _, hd_items) = parse_fxtwitter(&fx_multi_bitrate, "777").unwrap();
        assert_eq!(hd_items[0].url, "https://video.twimg.com/hd1080.mp4");
        assert_eq!(hd_items[1].kind, "gif");
        assert!(hd_items[1].filename.ends_with(".mp4"));
    }
}
