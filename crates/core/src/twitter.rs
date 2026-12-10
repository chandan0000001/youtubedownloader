use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use anyhow::{bail, Result};
use futures_util_helper::stream_download_file;
use regex::Regex;
use reqwest::Client;
use serde_json::Value;
use tokio::sync::watch;

use crate::detector::sanitize_filename;
use crate::models::{AppSettings, InputKind, InspectResult, SocialMediaItem};
use crate::ytdlp::{apply_cookie_args, run_ytdlp_download, run_ytdlp_json, YtDlpProgress};

static X_STATUS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)https?://(?:www\.|mobile\.|m\.)?(?:twitter\.com|x\.com|fxtwitter\.com|vxtwitter\.com)/([^/]+)/status/(\d+)")
        .expect("valid regex")
});

fn http_client() -> Client {
    Client::builder()
        .user_agent("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .expect("reqwest client")
}

pub async fn inspect_twitter(url: &str, settings: &AppSettings) -> Result<InspectResult> {
    if let Some(caps) = X_STATUS_RE.captures(url.trim()) {
        let user = caps.get(1).map(|m| m.as_str()).unwrap_or("i");
        let tweet_id = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        if !tweet_id.is_empty() {
            let client = http_client();
            let endpoints = [
                (format!("https://api.vxtwitter.com/{user}/status/{tweet_id}"), true),
                (format!("https://api.fxtwitter.com/{user}/status/{tweet_id}"), false),
                (format!("https://api.fixupx.com/{user}/status/{tweet_id}"), false),
            ];
            for (ep, is_vx) in endpoints {
                if let Ok(resp) = client.get(&ep).send().await {
                    if resp.status().is_success() {
                        if let Ok(data) = resp.json::<Value>().await {
                            let parsed = if is_vx {
                                parse_vxtwitter(&data, tweet_id)
                            } else {
                                parse_fxtwitter(&data, tweet_id)
                            };
                            if let Some((title, author, items)) = parsed {
                                let thumb = items.first().and_then(|i| i.thumbnail.clone().or_else(|| {
                                    if i.kind == "photo" { Some(i.url.clone()) } else { None }
                                }));
                                return Ok(InspectResult::Social {
                                    source: InputKind::Twitter,
                                    url: url.trim().to_string(),
                                    title,
                                    author,
                                    thumbnail: thumb,
                                    items,
                                });
                            }
                        }
                    }
                }
            }
        }
    }

    // Fallback to yt-dlp metadata extraction
    let mut args = vec!["--dump-single-json".into(), "--skip-download".into()];
    apply_cookie_args(&mut args, settings);
    args.push(url.trim().to_string());
    let info = run_ytdlp_json(&args).await?;

    let title = info["title"].as_str().unwrap_or("X Post").to_string();
    let author = info["uploader"].as_str().map(ToString::to_string);
    let thumb = info["thumbnail"].as_str().map(ToString::to_string);
    let direct_url = info["url"].as_str().unwrap_or(url.trim()).to_string();

    Ok(InspectResult::Social {
        source: InputKind::Twitter,
        url: url.trim().to_string(),
        title: title.clone(),
        author,
        thumbnail: thumb.clone(),
        items: vec![SocialMediaItem {
            index: 1,
            kind: "video".into(),
            url: direct_url,
            filename: format!("{}.mp4", sanitize_filename(&title)),
            thumbnail: thumb,
        }],
    })
}

fn parse_vxtwitter(data: &Value, tweet_id: &str) -> Option<(String, Option<String>, Vec<SocialMediaItem>)> {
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
            let Some(media_url) = m["url"].as_str() else { continue };
            let mtype = m["type"].as_str().unwrap_or("image");
            let kind = match mtype {
                "video" => "video",
                "gif" => "gif",
                _ => "photo",
            };
            let ext = if kind == "photo" { "jpg" } else { "mp4" };
            items.push(SocialMediaItem {
                index: i + 1,
                kind: kind.to_string(),
                url: media_url.to_string(),
                filename: format!("x_{tweet_id}_{}.{ext}", i + 1),
                thumbnail: m["thumbnail_url"].as_str().map(ToString::to_string),
            });
        }
    } else if let Some(urls) = data["mediaURLs"].as_array() {
        for (i, u) in urls.iter().enumerate() {
            let Some(media_url) = u.as_str() else { continue };
            let is_vid = media_url.contains(".mp4") || media_url.contains("/vid/");
            let kind = if is_vid { "video" } else { "photo" };
            let ext = if is_vid { "mp4" } else { "jpg" };
            items.push(SocialMediaItem {
                index: i + 1,
                kind: kind.into(),
                url: media_url.to_string(),
                filename: format!("x_{tweet_id}_{}.{ext}", i + 1),
                thumbnail: None,
            });
        }
    }

    if items.is_empty() {
        None
    } else {
        Some((title, author, items))
    }
}

fn parse_fxtwitter(data: &Value, tweet_id: &str) -> Option<(String, Option<String>, Vec<SocialMediaItem>)> {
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
            let Some(media_url) = m["url"].as_str() else { continue };
            let mtype = m["type"].as_str().unwrap_or("photo");
            let kind = match mtype {
                "video" => "video",
                "gif" => "gif",
                _ => "photo",
            };
            let ext = if kind == "photo" { "jpg" } else { "mp4" };
            items.push(SocialMediaItem {
                index: i + 1,
                kind: kind.into(),
                url: media_url.to_string(),
                filename: format!("x_{tweet_id}_{}.{ext}", i + 1),
                thumbnail: m["thumbnail_url"].as_str().map(ToString::to_string),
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
    mut on_progress: F,
) -> Result<Vec<PathBuf>>
where
    F: FnMut(YtDlpProgress),
{
    std::fs::create_dir_all(dest_dir)?;
    if let Ok(InspectResult::Social { items, .. }) = inspect_twitter(url, settings).await {
        if !items.is_empty() && items.iter().all(|i| i.url.starts_with("http")) {
            let client = http_client();
            let mut saved = Vec::new();
            let total = items.len();
            for (idx, item) in items.into_iter().enumerate() {
                if *cancel_rx.borrow() {
                    bail!("Cancelled by user");
                }
                let out_path = dest_dir.join(&item.filename);
                if stream_download_file(&client, &item.url, &out_path).await.is_ok() && out_path.exists() {
                    saved.push(out_path);
                    on_progress(YtDlpProgress {
                        percent: (((idx + 1) as f32) / (total as f32)) * 100.0,
                        downloaded_bytes: None,
                        total_bytes: None,
                        remaining_bytes: None,
                        speed: None,
                        eta: None,
                        stage: "downloading".into(),
                        stream_phase: format!("Item {}/{total}", idx + 1),
                    });
                }
            }
            if !saved.is_empty() {
                return Ok(saved);
            }
        }
    }

    // Fallback to yt-dlp
    let out_tmpl = dest_dir.join("%(uploader,creator|x)s_%(id)s.%(ext)s");
    let mut args = vec!["-o".into(), out_tmpl.to_string_lossy().to_string()];
    apply_cookie_args(&mut args, settings);
    args.push(url.to_string());
    run_ytdlp_download(&args, cancel_rx, on_progress).await?;

    let files: Vec<PathBuf> = std::fs::read_dir(dest_dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    if files.is_empty() {
        bail!("X/Twitter download produced no files");
    }
    Ok(files)
}

pub(crate) mod futures_util_helper {
    use std::path::Path;
    use anyhow::{bail, Result};
    use reqwest::Client;
    use tokio::io::AsyncWriteExt;

    pub async fn stream_download_file(client: &Client, url: &str, dest: &Path) -> Result<()> {
        let mut resp = client.get(url).send().await?;
        if !resp.status().is_success() {
            bail!("HTTP {}", resp.status());
        }
        let mut file = tokio::fs::File::create(dest).await?;
        while let Some(chunk) = resp.chunk().await? {
            file.write_all(&chunk).await?;
        }
        file.flush().await?;
        Ok(())
    }
}
