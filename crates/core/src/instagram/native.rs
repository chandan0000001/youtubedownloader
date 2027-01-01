use std::cmp::Reverse;
use std::collections::HashSet;
use std::sync::LazyLock;

use anyhow::Result;
use regex::Regex;
use serde_json::Value;

use crate::models::SocialMediaItem;
use crate::net_guard::{fetch_validated_instagram_document_text, fetch_validated_text};

use super::extract::{
    format_ig_filename, infer_ext_from_url, is_reel_kind, NativeExtractResult, SIDECAR_HINT_RE,
};

static DATA_SJS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)<script\b[^>]*\bdata-sjs\b[^>]*>(\{.+?\})</script>"#).expect("valid regex")
});
static GQL_JSON_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"window\.__additionalDataLoaded\([^,]+,\s*(\{.*?\})\);"#).expect("valid regex")
});
static EMBED_IMG_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"class=["']EmbeddedMediaImage["'][^>]*src=["']([^"']+)["']"#).expect("valid regex")
});

pub(super) fn pick_social_thumbnail(items: &[SocialMediaItem]) -> Option<String> {
    items.first().and_then(|i| {
        i.thumbnail
            .clone()
            .or_else(|| (i.kind == "photo").then(|| i.url.clone()))
    })
}

#[doc(hidden)]
pub async fn extract_via_page_data_sjs(
    canonical_url: &str,
    shortcode: &str,
    kind: &str,
    allow_loopback_for_test: bool,
) -> Result<NativeExtractResult> {
    let (_final_url, html) =
        fetch_validated_instagram_document_text(canonical_url, allow_loopback_for_test).await?;
    Ok(parse_page_data_sjs_for_items(&html, shortcode, kind))
}

fn find_xig_polaris_media(val: &Value) -> Option<&Value> {
    match val {
        Value::Object(map) => {
            if let Some(v) = map.get("xig_polaris_media").filter(|v| v.is_object()) {
                return Some(v);
            }
            for child in map.values() {
                if let Some(found) = find_xig_polaris_media(child) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => arr.iter().find_map(find_xig_polaris_media),
        _ => None,
    }
}

#[doc(hidden)]
pub fn parse_page_data_sjs_for_items(
    html: &str,
    shortcode: &str,
    kind: &str,
) -> NativeExtractResult {
    for cap in DATA_SJS_RE.captures_iter(html) {
        let Some(json_str) = cap.get(1).map(|m| m.as_str()) else {
            continue;
        };
        if !json_str.contains("xig_polaris_media") {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(json_str) else {
            continue;
        };
        let Some(xig) = find_xig_polaris_media(&val) else {
            continue;
        };

        let product = &xig["if_not_gated_logged_out"];
        if !product.is_object() {
            return NativeExtractResult {
                items: Vec::new(),
                title: None,
                author: None,
                incomplete_carousel: false,
                saw_missing_video: false,
                requires_dash_ytdlp: false,
                auth_gated: true,
                known_image_post: false,
            };
        }

        let author = product["user"]["username"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(ToString::to_string);
        let caption_title = product["caption"]["text"]
            .as_str()
            .and_then(|t| t.lines().find(|l| !l.trim().is_empty()))
            .map(|l| l.trim().chars().take(80).collect::<String>());
        let title = caption_title.or_else(|| author.as_ref().map(|a| format!("Post by @{a}")));

        let mut items = Vec::new();
        let (saw_missing_video, expected_count) =
            parse_graphql_node(product, shortcode, &mut items);

        let expected_hint = product["carousel_media_count"]
            .as_u64()
            .map(|n| n as usize)
            .or(expected_count);
        let is_carousel = product["carousel_media"].as_array().is_some()
            || product["media_type"].as_i64() == Some(8);
        let incomplete_carousel =
            is_carousel && (items.is_empty() || expected_hint.is_some_and(|exp| items.len() < exp));
        let requires_dash_ytdlp = !is_carousel
            && items.len() == 1
            && items[0].kind == "video"
            && (product["is_dash_eligible"].as_bool().unwrap_or(false)
                || product["video_dash_manifest"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty()));
        let known_image_post = !is_reel_kind(kind)
            && ((product["media_type"].as_i64() == Some(1))
                || (!items.is_empty() && items.iter().all(|i| i.kind == "photo")));

        return NativeExtractResult {
            items,
            title,
            author,
            incomplete_carousel,
            saw_missing_video,
            requires_dash_ytdlp,
            auth_gated: false,
            known_image_post,
        };
    }

    NativeExtractResult {
        items: Vec::new(),
        title: None,
        author: None,
        incomplete_carousel: false,
        saw_missing_video: false,
        requires_dash_ytdlp: false,
        auth_gated: false,
        known_image_post: false,
    }
}

pub(super) async fn extract_via_embed(shortcode: &str, kind: &str) -> Result<NativeExtractResult> {
    let seg = if kind.eq_ignore_ascii_case("reel") || kind.eq_ignore_ascii_case("reels") {
        "reel"
    } else if kind.eq_ignore_ascii_case("tv") {
        "tv"
    } else {
        "p"
    };
    let embed_url = format!("https://www.instagram.com/{seg}/{shortcode}/embed/captioned/");
    let html = fetch_validated_text(&embed_url).await?;
    Ok(parse_embed_html_for_items(&html, shortcode, kind))
}

#[doc(hidden)]
pub fn parse_embed_html_for_items(html: &str, shortcode: &str, kind: &str) -> NativeExtractResult {
    let mut items = Vec::new();
    let mut saw_missing_video = false;
    let mut expected_count = None;
    let mut saw_sidecar_hint = false;

    for cap in SIDECAR_HINT_RE.captures_iter(html) {
        saw_sidecar_hint = true;
        if let Some(m) = cap.get(1) {
            if let Ok(n) = m.as_str().parse::<usize>() {
                expected_count = Some(n);
            }
        }
    }

    if let Some(caps) = GQL_JSON_RE.captures(html) {
        if let Some(json_str) = caps.get(1).map(|m| m.as_str()) {
            if let Ok(val) = serde_json::from_str::<Value>(json_str) {
                let media = &val["shortcode_media"];
                if !media.is_null() {
                    let (missing_vid, gql_expected) =
                        parse_graphql_node(media, shortcode, &mut items);
                    saw_missing_video |= missing_vid;
                    if gql_expected.is_some() {
                        expected_count = gql_expected;
                    }
                }
            }
        }
    }

    // Never downgrade a Reel/TV post, an HTML sidecar post, or a video with failed extraction to a single thumbnail image.
    if items.is_empty() && !is_reel_kind(kind) && !saw_missing_video && !saw_sidecar_hint {
        if let Some(caps) = EMBED_IMG_RE.captures(html) {
            if let Some(src) = caps.get(1).map(|m| m.as_str().replace("&amp;", "&")) {
                let ext = infer_ext_from_url(&src, "jpg");
                items.push(SocialMediaItem {
                    index: 1,
                    kind: "photo".into(),
                    url: src,
                    filename: format_ig_filename(shortcode, 1, &ext),
                    thumbnail: None,
                    estimated_bytes: None,
                    http_headers: vec![("Referer".into(), "https://www.instagram.com/".into())],
                });
            }
        }
    }

    let incomplete_carousel =
        saw_sidecar_hint && (items.len() < expected_count.unwrap_or(2) || items.is_empty());

    NativeExtractResult {
        items,
        title: None,
        author: None,
        incomplete_carousel,
        saw_missing_video,
        requires_dash_ytdlp: false,
        auth_gated: false,
        known_image_post: false,
    }
}

fn is_node_video(node: &Value) -> bool {
    node["is_video"].as_bool().unwrap_or(false)
        || node["media_type"].as_i64() == Some(2)
        || node["__typename"]
            .as_str()
            .is_some_and(|t| t.to_ascii_lowercase().contains("video"))
        || node["video_versions"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
}

fn pick_best_video_candidate(node: &Value) -> Option<String> {
    if let Some(vurl) = node["video_url"].as_str().filter(|u| !u.is_empty()) {
        return Some(vurl.to_string());
    }
    let versions = node["video_versions"].as_array()?;
    versions
        .iter()
        .enumerate()
        .filter_map(|(i, v)| {
            let u = v["url"].as_str().filter(|s| !s.is_empty())?;
            let area = v["width"].as_u64().unwrap_or(0) * v["height"].as_u64().unwrap_or(0);
            Some((area, Reverse(i), u.to_string()))
        })
        .max_by_key(|(area, rev_idx, _)| (*area, *rev_idx))
        .map(|(_, _, u)| u)
}

fn pick_best_image_candidate(item: &Value) -> Option<String> {
    if let Some(candidates) = item["image_versions2"]["candidates"].as_array() {
        if let Some((_, _, _, u)) = candidates
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                let u = c["url"].as_str().filter(|s| !s.is_empty())?;
                let area = c["width"].as_u64().unwrap_or(0) * c["height"].as_u64().unwrap_or(0);
                // Instagram carousel image_versions2 candidates frequently omit width/height;
                // index 0 without an `stp=` crop/downscale parameter is the full-resolution original.
                let uncropped = !u.contains("stp=");
                Some((area, uncropped, Reverse(i), u.to_string()))
            })
            .max_by_key(|(area, uncropped, rev_idx, _)| (*area, *uncropped, *rev_idx))
        {
            return Some(u);
        }
    }
    item["display_url"]
        .as_str()
        .filter(|u| !u.is_empty())
        .map(ToString::to_string)
}

fn push_node_media_item(
    node: &Value,
    shortcode: &str,
    items: &mut Vec<SocialMediaItem>,
    seen_urls: &mut HashSet<String>,
) -> bool {
    let headers = vec![("Referer".into(), "https://www.instagram.com/".into())];
    if is_node_video(node) {
        if let Some(vurl) = pick_best_video_candidate(node) {
            if seen_urls.insert(vurl.clone()) {
                let ext = infer_ext_from_url(&vurl, "mp4");
                let idx = items.len() + 1;
                items.push(SocialMediaItem {
                    index: idx,
                    kind: "video".into(),
                    url: vurl,
                    filename: format_ig_filename(shortcode, idx, &ext),
                    thumbnail: pick_best_image_candidate(node),
                    estimated_bytes: None,
                    http_headers: headers,
                });
            }
            return false;
        }
        return true;
    }

    if let Some(purl) = pick_best_image_candidate(node) {
        if seen_urls.insert(purl.clone()) {
            let ext = infer_ext_from_url(&purl, "jpg");
            let idx = items.len() + 1;
            items.push(SocialMediaItem {
                index: idx,
                kind: "photo".into(),
                url: purl,
                filename: format_ig_filename(shortcode, idx, &ext),
                thumbnail: None,
                estimated_bytes: None,
                http_headers: headers,
            });
        }
    }
    false
}

#[doc(hidden)]
pub fn parse_graphql_node(
    node: &Value,
    shortcode: &str,
    items: &mut Vec<SocialMediaItem>,
) -> (bool, Option<usize>) {
    let mut saw_missing_video = false;
    let mut seen_urls = HashSet::new();

    if let Some(edges) = node["edge_sidecar_to_children"]["edges"].as_array() {
        let exp = edges.len();
        for edge in edges {
            let child = &edge["node"];
            saw_missing_video |= push_node_media_item(child, shortcode, items, &mut seen_urls);
        }
        return (saw_missing_video, Some(exp));
    }

    if let Some(carousel_media) = node["carousel_media"].as_array() {
        let exp = carousel_media.len();
        for child in carousel_media {
            saw_missing_video |= push_node_media_item(child, shortcode, items, &mut seen_urls);
        }
        return (saw_missing_video, Some(exp));
    }

    saw_missing_video |= push_node_media_item(node, shortcode, items, &mut seen_urls);
    (saw_missing_video, None)
}
