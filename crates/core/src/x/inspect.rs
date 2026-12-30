use std::path::Path;
use std::sync::LazyLock;

use anyhow::Result;
use regex::Regex;
use serde_json::Value;

use crate::detector::{sanitize_filename, validate_and_classify_input};
use crate::models::{AppSettings, InputKind, InspectResult, SocialMediaItem};
use crate::net_guard::{fetch_validated_json, resolve_and_validate_url};
use crate::ytdlp::{apply_cookie_args, run_ytdlp_json};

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

#[doc(hidden)]
pub fn infer_x_image_ext_and_orig_url(raw_url: &str) -> (String, String) {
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

#[doc(hidden)]
pub fn parse_vxtwitter(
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

#[doc(hidden)]
pub fn parse_fxtwitter(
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
