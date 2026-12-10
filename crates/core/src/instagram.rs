use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use anyhow::bail;
use anyhow::Result;
use regex::Regex;
use serde_json::Value;
use tokio::sync::watch;

use crate::detector::{sanitize_filename, validate_and_classify_input};
use crate::models::{AppSettings, InputKind, InspectResult, SocialMediaItem};
use crate::net_guard::{fetch_validated_text, resolve_and_validate_url, stream_validated_to_file};
use crate::path_guard::{ensure_directory_ready, reserve_unique_file_path};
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

pub async fn inspect_instagram(url: &str, settings: &AppSettings) -> Result<InspectResult> {
    let _ = validate_and_classify_input(url)?;
    let _ = resolve_and_validate_url(url).await?;

    if let Some(caps) = IG_POST_RE.captures(url.trim()) {
        let kind = caps.get(1).map(|m| m.as_str()).unwrap_or("p");
        let shortcode = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        if !shortcode.is_empty() {
            if let Ok(items) = extract_via_embed(shortcode, kind).await {
                if !items.is_empty() {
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
                    kind: if ext == "jpg" || ext == "png" || ext == "webp" {
                        "photo".into()
                    } else {
                        "video".into()
                    },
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
    let seg = if kind.eq_ignore_ascii_case("reel") || kind.eq_ignore_ascii_case("reels") {
        "reel"
    } else {
        "p"
    };
    let embed_url = format!("https://www.instagram.com/{seg}/{shortcode}/embed/captioned/");
    let html = fetch_validated_text(&embed_url).await?;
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
    shutdown_rx: watch::Receiver<bool>,
    mut on_progress: F,
) -> Result<Vec<PathBuf>>
where
    F: FnMut(YtDlpProgress),
{
    let _ = validate_and_classify_input(url)?;
    let _ = resolve_and_validate_url(url).await?;
    std::fs::create_dir_all(dest_dir)?;

    if let Some(caps) = IG_POST_RE.captures(url.trim()) {
        let kind = caps.get(1).map(|m| m.as_str()).unwrap_or("p");
        let shortcode = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        if !shortcode.is_empty() {
            if let Ok(items) = extract_via_embed(shortcode, kind).await {
                if !items.is_empty() {
                    let mut saved = Vec::new();
                    let total = items.len();
                    for (idx, item) in items.into_iter().enumerate() {
                        if *cancel_rx.borrow() || *shutdown_rx.borrow() {
                            bail!("Cancelled by user");
                        }
                        let (stem, ext) = split_stem_ext(&item.filename);
                        let out_path = reserve_unique_file_path(dest_dir, &stem, &ext)?;
                        if stream_validated_to_file(&item.url, &out_path).await.is_ok()
                            && out_path.exists()
                        {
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
                        } else {
                            std::fs::remove_file(&out_path).ok();
                        }
                    }
                    if !saved.is_empty() {
                        return Ok(saved);
                    }
                }
            }
        }
    }

    let stage_dir = dest_dir.join(format!(".protube_ig_{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&stage_dir)?;
    let out_tmpl = stage_dir.join("ig_%(id)s_%(autonumber)s.%(ext)s");
    let mut args = vec!["-o".into(), out_tmpl.to_string_lossy().to_string()];
    apply_cookie_args(&mut args, settings);
    args.push(url.to_string());

    let res = run_ytdlp_download(&args, &stage_dir, cancel_rx, shutdown_rx, on_progress).await;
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
                .unwrap_or_else(|| "ig_media.mp4".into());
            let (stem, ext) = split_stem_ext(&fname);
            let target = reserve_unique_file_path(dest_dir, &stem, &ext)?;
            if std::fs::rename(&p, &target).is_err() {
                std::fs::copy(&p, &target)?;
            }
            moved.push(target);
        }
    }
    std::fs::remove_dir_all(&stage_dir).ok();

    if moved.is_empty() {
        bail!("Instagram download produced no files (for private/login-walled posts, configure cookies in Settings)");
    }
    Ok(moved)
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
