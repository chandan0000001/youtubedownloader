use std::collections::HashSet;
use std::path::Path;
use std::sync::LazyLock;

use anyhow::{bail, Result};
use regex::Regex;
use serde_json::Value;
use url::Url;

use crate::models::SocialMediaItem;

static TRACKING_CTX_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"data-faceplate-tracking-context="([^"]+)""#).expect("valid tracking regex")
});
static GALLERY_LI_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)<li\b[^>]*\bslot="page-\d+"[^>]*>(.*?)</li>"#)
        .expect("valid gallery li regex")
});
static SRCSET_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"srcset="([^"]+)""#).expect("valid srcset regex"));
static IMG_SRC_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"<img\b[^>]*\bsrc="([^"]+)""#).expect("valid img src regex"));
static IMG_ALT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"<img\b[^>]*\balt="([^"]+)""#).expect("valid img alt regex"));
static CANONICAL_UPDATER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"id="canonical-url-updater"[^>]*\bvalue="([^"]+)""#)
        .expect("valid canonical updater regex")
});
static VREDD_HLS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"https://v\.redd\.it/[A-Za-z0-9]+/HLSPlaylist\.m3u8[^"'<>\s]*"#)
        .expect("valid vredd hls regex")
});
static IREDD_IMG_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"https://i\.redd\.it/[A-Za-z0-9]+\.(?:jpg|jpeg|png|webp|gif)(?:\?[^"'<>\s\\]*)?"#)
        .expect("valid iredd img regex")
});
static REDDIT_ID_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"/(?:comments|gallery)/([A-Za-z0-9]{4,16})"#).expect("valid reddit id regex")
});

fn unescape_html_basic(raw: &str) -> String {
    raw.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

fn infer_image_ext(url_str: &str) -> String {
    if let Ok(parsed) = Url::parse(url_str) {
        if let Some(ext) = Path::new(parsed.path())
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
        {
            if matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp" | "gif") {
                return ext;
            }
        }
    }
    "jpg".to_string()
}

fn pick_best_srcset_url(srcset_raw: &str) -> Option<String> {
    let decoded = unescape_html_basic(srcset_raw);
    let mut best: Option<(u32, String)> = None;
    for part in decoded.split(',') {
        let mut tokens = part.split_whitespace();
        let Some(u) = tokens.next() else {
            continue;
        };
        if !u.starts_with("https://") {
            continue;
        }
        let w = tokens
            .next()
            .and_then(|t| t.trim_end_matches('w').parse::<u32>().ok())
            .unwrap_or(0);
        if best.as_ref().is_none_or(|(bw, _)| w >= *bw) {
            best = Some((w, u.to_string()));
        }
    }
    best.map(|(_, u)| u)
}

fn title_from_canonical_url(canonical: &str) -> Option<String> {
    let parsed = Url::parse(canonical).ok()?;
    let segs: Vec<&str> = parsed.path_segments()?.filter(|s| !s.is_empty()).collect();
    for w in segs.windows(3) {
        if w[0].eq_ignore_ascii_case("comments") && !w[2].trim().is_empty() {
            let pretty = w[2].replace('_', " ").trim().to_string();
            if !pretty.is_empty() {
                return Some(pretty);
            }
        }
    }
    None
}

pub(crate) fn is_reddit_share_or_short_url(url: &Url) -> bool {
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    if host == "redd.it" || host == "www.redd.it" {
        return true;
    }
    let segs: Vec<&str> = url
        .path_segments()
        .map(|s| s.filter(|p| !p.is_empty()).collect())
        .unwrap_or_default();
    segs.len() >= 4 && segs[2].eq_ignore_ascii_case("s")
}

pub(crate) fn build_reddit_embed_url(canonical: &Url) -> Result<String> {
    let path = canonical.path();
    let trimmed = if path.is_empty() { "/" } else { path };
    Ok(format!(
        "https://embed.reddit.com{trimmed}?ref_source=embed&ref=share&embed=true"
    ))
}

fn reddit_browser_headers() -> Vec<(String, String)> {
    vec![
        (
            "User-Agent".into(),
            "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36".into(),
        ),
        (
            "Accept".into(),
            "image/avif,image/webp,image/apng,image/*,*/*;q=0.8".into(),
        ),
    ]
}

#[derive(Debug, Clone)]
pub struct ParsedRedditEmbed {
    pub post_id: String,
    pub post_type: String,
    pub title: String,
    pub author: Option<String>,
    pub thumbnail: Option<String>,
    pub items: Vec<SocialMediaItem>,
}

pub fn parse_reddit_embed_html(html_body: &str, canonical_url: &str) -> Result<ParsedRedditEmbed> {
    let mut post_id = REDDIT_ID_RE
        .captures(canonical_url)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
        .unwrap_or_else(|| "post".to_string());
    let mut post_type = String::new();
    let mut post_url = String::new();
    let mut subreddit: Option<String> = None;

    for cap in TRACKING_CTX_RE.captures_iter(html_body) {
        let decoded = unescape_html_basic(&cap[1]);
        if let Ok(json) = serde_json::from_str::<Value>(&decoded) {
            if let Some(pid) = json["post"]["id"].as_str() {
                post_id = pid.strip_prefix("t3_").unwrap_or(pid).to_string();
            }
            if let Some(pt) = json["post"]["type"].as_str() {
                if !pt.is_empty() {
                    post_type = pt.to_ascii_lowercase();
                }
            }
            if let Some(pu) = json["post"]["url"].as_str() {
                if !pu.is_empty() {
                    post_url = pu.to_string();
                }
            }
            if let Some(sub) = json["subreddit"]["name"].as_str() {
                if !sub.is_empty() {
                    subreddit = Some(format!("r/{sub}"));
                }
            }
            if !post_type.is_empty() {
                break;
            }
        }
    }

    let canonical_from_html = CANONICAL_UPDATER_RE
        .captures(html_body)
        .and_then(|c| c.get(1))
        .map(|m| unescape_html_basic(m.as_str()));

    let mut title = String::new();
    for cap in IMG_ALT_RE.captures_iter(html_body) {
        let alt = unescape_html_basic(&cap[1]).trim().to_string();
        if alt.is_empty()
            || alt.eq_ignore_ascii_case("subreddit icon")
            || alt.eq_ignore_ascii_case("media poster")
            || alt.eq_ignore_ascii_case("video poster")
        {
            continue;
        }
        if let Some((_, rest)) = alt.split_once(" - ") {
            if !rest.trim().is_empty() {
                title = rest.trim().to_string();
                break;
            }
        } else {
            title = alt;
            break;
        }
    }
    if title.is_empty() {
        if let Some(t) = canonical_from_html
            .as_deref()
            .and_then(title_from_canonical_url)
            .or_else(|| title_from_canonical_url(canonical_url))
        {
            title = t;
        } else {
            title = format!("Reddit Post {post_id}");
        }
    }

    if matches!(post_type.as_str(), "text" | "self") {
        bail!(
            "This Reddit post is text-only and contains no downloadable images, GIFs, or videos."
        );
    }

    let mut items = Vec::new();
    let hdrs = reddit_browser_headers();

    if let Some(hls_m) = VREDD_HLS_RE.find(html_body) {
        let hls_url = unescape_html_basic(hls_m.as_str());
        let kind = if post_type == "gif" { "gif" } else { "video" };
        items.push(SocialMediaItem {
            index: 1,
            kind: kind.to_string(),
            url: hls_url,
            filename: format!("reddit_{post_id}.mp4"),
            thumbnail: None,
            estimated_bytes: None,
            http_headers: hdrs.clone(),
        });
    }

    if items.is_empty() {
        let mut seen = HashSet::new();
        for cap in GALLERY_LI_RE.captures_iter(html_body) {
            let block = &cap[1];
            let best_url = SRCSET_RE
                .captures(block)
                .and_then(|s| pick_best_srcset_url(&s[1]))
                .or_else(|| {
                    IMG_SRC_RE
                        .captures(block)
                        .map(|s| unescape_html_basic(&s[1]))
                });
            let Some(media_url) = best_url else {
                continue;
            };
            if !seen.insert(media_url.clone()) {
                continue;
            }
            let ext = infer_image_ext(&media_url);
            let kind = if ext == "gif" { "gif" } else { "photo" };
            let idx = items.len() + 1;
            items.push(SocialMediaItem {
                index: idx,
                kind: kind.to_string(),
                url: media_url.clone(),
                filename: format!("reddit_{post_id}_{idx:05}.{ext}"),
                thumbnail: Some(media_url),
                estimated_bytes: None,
                http_headers: hdrs.clone(),
            });
        }
    }

    if items.is_empty() {
        let direct_candidate = if !post_url.is_empty()
            && (post_url.contains("i.redd.it/")
                || matches!(
                    infer_image_ext(&post_url).as_str(),
                    "jpg" | "jpeg" | "png" | "webp" | "gif"
                ) && (post_type == "image" || post_type == "gif"))
        {
            Some(post_url.clone())
        } else {
            IREDD_IMG_RE
                .find(html_body)
                .map(|m| unescape_html_basic(m.as_str()))
        };

        if let Some(media_url) = direct_candidate {
            let ext = infer_image_ext(&media_url);
            let kind = if ext == "gif" || post_type == "gif" {
                "gif"
            } else {
                "photo"
            };
            items.push(SocialMediaItem {
                index: 1,
                kind: kind.to_string(),
                url: media_url.clone(),
                filename: format!("reddit_{post_id}.{ext}"),
                thumbnail: Some(media_url),
                estimated_bytes: None,
                http_headers: hdrs,
            });
        }
    }

    if items.is_empty() {
        if let Ok(parsed) = Url::parse(&post_url) {
            if let Some(h) = parsed.host_str() {
                if !crate::detector::is_reddit_host(&h.to_ascii_lowercase())
                    && !h.ends_with("redd.it")
                {
                    bail!("This Reddit post links externally ({h}) and contains no Reddit-hosted media.");
                }
            }
        }
        bail!("No downloadable media was found in this Reddit post.");
    }

    let thumbnail = items.first().and_then(|i| i.thumbnail.clone());
    Ok(ParsedRedditEmbed {
        post_id,
        post_type,
        title,
        author: subreddit,
        thumbnail,
        items,
    })
}
