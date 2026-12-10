use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use anyhow::{bail, Result};
use regex::Regex;
use reqwest::Client;
use serde_json::Value;
use tokio::sync::watch;

use crate::detector::sanitize_filename;
use crate::models::{AppSettings, InputKind, InspectResult, SocialMediaItem};
use crate::twitter::futures_util_helper::stream_download_file;
use crate::ytdlp::{apply_cookie_args, run_ytdlp_download, run_ytdlp_json, YtDlpProgress};

static IG_POST_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)instagram\.com/(reel|reels|p|tv)/([a-zA-Z0-9_-]+)").expect("valid regex")
});

static EMBED_IMG_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"class=["']EmbeddedMediaImage["'][^>]*src=["']([^"']+)["']"#).expect("valid regex")
});

static GQL_JSON_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"window\.__additionalDataLoaded\([^,]+,\s*(\{.*?\})\);"#).expect("valid regex")
});

fn http_client() -> Client {
    Client::builder()
        .user_agent("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .expect("reqwest client")
}

pub async fn inspect_instagram(url: &str, settings: &AppSettings) -> Result<InspectResult> {
    if let Some(caps) = IG_POST_RE.captures(url.trim()) {
        let kind = caps.get(1).map(|m| m.as_str()).unwrap_or("p");
        let shortcode = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        if !shortcode.is_empty() {
            if let Ok(items) = extract_via_embed(shortcode, kind).await {
                if !items.is_empty() {
                    let thumb = items.first().and_then(|i| i.thumbnail.clone().or_else(|| {
                        if i.kind == "photo" { Some(i.url.clone()) } else { None }
                    }));
                    return Ok(InspectResult::Social {
                        source: InputKind::Instagram,
                        url: url.trim().to_string(),
                        title: format!("Instagram {shortcode}"),
                        author: None,
                        thumbnail: thumb,
                        items,
                    });
                }
            }
        }
    }

    // Fallback to yt-dlp (handles Reels, videos, and cookie-authenticated posts)
    let mut args = vec!["--dump-single-json".into(), "--skip-download".into()];
    apply_cookie_args(&mut args, settings);
    args.push(url.trim().to_string());
    let info = run_ytdlp_json(&args).await?;

    let mut items = Vec::new();
    if let Some(entries) = info["entries"].as_array() {
        for (i, entry) in entries.iter().enumerate() {
            if let Some(u) = entry["url"].as_str() {
                let ext = entry["ext"].as_str().unwrap_or("mp4");
                items.push(SocialMediaItem {
                    index: i + 1,
                    kind: if ext == "jpg" || ext == "png" || ext == "webp" { "photo".into() } else { "video".into() },
                    url: u.to_string(),
                    filename: format!("ig_{}.{ext}", i + 1),
                    thumbnail: entry["thumbnail"].as_str().map(ToString::to_string),
                });
            }
        }
    }

    let title = info["title"]
        .as_str()
        .unwrap_or("Instagram Media")
        .to_string();
    let author = info["uploader"].as_str().map(ToString::to_string);
    let thumb = info["thumbnail"].as_str().map(ToString::to_string);
    if items.is_empty() {
        let ext = info["ext"].as_str().unwrap_or("mp4");
        items.push(SocialMediaItem {
            index: 1,
            kind: "video".into(),
            url: info["url"].as_str().unwrap_or(url.trim()).to_string(),
            filename: format!("{}.{ext}", sanitize_filename(&title)),
            thumbnail: thumb.clone(),
        });
    }

    Ok(InspectResult::Social {
        source: InputKind::Instagram,
        url: url.trim().to_string(),
        title,
        author,
        thumbnail: thumb,
        items,
    })
}

async fn extract_via_embed(shortcode: &str, kind: &str) -> Result<Vec<SocialMediaItem>> {
    let client = http_client();
    let seg = if kind.eq_ignore_ascii_case("reel") || kind.eq_ignore_ascii_case("reels") {
        "reel"
    } else {
        "p"
    };
    let embed_url = format!("https://www.instagram.com/{seg}/{shortcode}/embed/captioned/");
    let resp = client.get(&embed_url).send().await?;
    if !resp.status().is_success() {
        bail!("embed HTTP {}", resp.status());
    }
    let html = resp.text().await?;
    let mut items = Vec::new();

    if let Some(caps) = GQL_JSON_RE.captures(&html) {
        if let Some(json_str) = caps.get(1).map(|m| m.as_str()) {
            if let Ok(val) = serde_json::from_str::<Value>(json_str) {
                let media = &val["shortcode_media"];
                if !media.is_null() {
                    parse_graphql_node(media, shortcode, &mut items);
                }
            }
        }
    }

    if items.is_empty() {
        if let Some(caps) = EMBED_IMG_RE.captures(&html) {
            if let Some(src) = caps.get(1).map(|m| m.as_str().replace("&amp;", "&")) {
                items.push(SocialMediaItem {
                    index: 1,
                    kind: "photo".into(),
                    url: src,
                    filename: format!("ig_{shortcode}_1.jpg"),
                    thumbnail: None,
                });
            }
        }
    }

    Ok(items)
}

fn parse_graphql_node(node: &Value, shortcode: &str, items: &mut Vec<SocialMediaItem>) {
    if let Some(edges) = node["edge_sidecar_to_children"]["edges"].as_array() {
        for (i, edge) in edges.iter().enumerate() {
            let child = &edge["node"];
            if child["is_video"].as_bool().unwrap_or(false) {
                if let Some(vurl) = child["video_url"].as_str() {
                    items.push(SocialMediaItem {
                        index: i + 1,
                        kind: "video".into(),
                        url: vurl.to_string(),
                        filename: format!("ig_{shortcode}_{}.mp4", i + 1),
                        thumbnail: child["display_url"].as_str().map(ToString::to_string),
                    });
                }
            } else if let Some(purl) = child["display_url"].as_str() {
                items.push(SocialMediaItem {
                    index: i + 1,
                    kind: "photo".into(),
                    url: purl.to_string(),
                    filename: format!("ig_{shortcode}_{}.jpg", i + 1),
                    thumbnail: None,
                });
            }
        }
        return;
    }

    if node["is_video"].as_bool().unwrap_or(false) {
        if let Some(vurl) = node["video_url"].as_str() {
            items.push(SocialMediaItem {
                index: 1,
                kind: "video".into(),
                url: vurl.to_string(),
                filename: format!("ig_{shortcode}.mp4"),
                thumbnail: node["display_url"].as_str().map(ToString::to_string),
            });
        }
    } else if let Some(purl) = node["display_url"].as_str() {
        items.push(SocialMediaItem {
            index: 1,
            kind: "photo".into(),
            url: purl.to_string(),
            filename: format!("ig_{shortcode}.jpg"),
            thumbnail: None,
        });
    }
}

pub async fn download_instagram<F>(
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

    // Fast path for photo / carousel posts discovered via embed
    if let Some(caps) = IG_POST_RE.captures(url.trim()) {
        let kind = caps.get(1).map(|m| m.as_str()).unwrap_or("p");
        let shortcode = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        if !shortcode.is_empty() {
            if let Ok(items) = extract_via_embed(shortcode, kind).await {
                if !items.is_empty() {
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
        }
    }

    // Fallback: yt-dlp (great for Reels, videos, and cookie-authenticated posts)
    let out_tmpl = dest_dir.join("ig_%(id)s_%(autonumber)s.%(ext)s");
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
        bail!("Instagram download produced no files (for private/login-walled posts, configure cookies in Settings)");
    }
    Ok(files)
}
