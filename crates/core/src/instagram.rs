use std::cmp::Reverse;
use std::collections::HashSet;
use std::path::Path;
use std::sync::LazyLock;

use anyhow::{bail, Result};
use regex::Regex;
use serde_json::Value;
use tokio::sync::watch;

use crate::dependencies::{resolve_executable_in_path, PathResolution};
use crate::detector::{
    classify_deferred_instagram_url, deferred_instagram_error_message,
    extract_instagram_post_parts, is_instagram_host, is_instagram_share_url, sanitize_filename,
    validate_and_classify_input,
};
use crate::gallerydl::{
    apply_instagram_cookie_args, classify_instagram_error, has_instagram_auth_configured,
    instagram_cookie_readonly_paths, run_gallerydl_instagram_json, InstagramFailureKind,
};
use crate::models::{AppSettings, BatchDownloadOutcome, InputKind, InspectResult, SocialMediaItem};
use crate::net_guard::{
    default_max_metadata_bytes, fetch_validated_instagram_document_text,
    fetch_validated_instagram_navigation, fetch_validated_text, normalize_host,
    read_bounded_response_bytes, resolve_and_validate_url,
};
use crate::path_guard::ensure_directory_ready;
use crate::ytdlp::{run_ytdlp_download_sandboxed, run_ytdlp_json_sandboxed, YtDlpProgress};

static DATA_SJS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)<script\b[^>]*\bdata-sjs\b[^>]*>(\{.+?\})</script>"#).expect("valid regex")
});

static GQL_JSON_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"window\.__additionalDataLoaded\([^,]+,\s*(\{.*?\})\);"#).expect("valid regex")
});

static EMBED_IMG_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"class=["']EmbeddedMediaImage["'][^>]*src=["']([^"']+)["']"#).expect("valid regex")
});

static CANONICAL_LINK_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?is)<link[^>]+rel=["']canonical["'][^>]+href=["']([^"']+)["']|<meta[^>]+property=["']og:url["'][^>]+content=["']([^"']+)["']"#,
    )
    .expect("valid regex")
});

static SIDECAR_HINT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#""__typename"\s*:\s*"(?:GraphSidecar|XDTGraphSidecar)"|"edge_sidecar_to_children"|"carousel_media_count"\s*:\s*(\d+)"#)
        .expect("valid regex")
});

fn is_image_ext(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "jpg" | "jpeg" | "png" | "webp" | "heic" | "avif"
    )
}

fn infer_ext_from_url(raw_url: &str, default_ext: &str) -> String {
    if let Ok(parsed) = url::Url::parse(raw_url) {
        if let Some(ext) = Path::new(parsed.path())
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
        {
            if matches!(
                ext.as_str(),
                "mp4" | "mov" | "webm" | "mkv" | "jpg" | "jpeg" | "png" | "webp" | "heic" | "avif"
            ) {
                return ext;
            }
        }
    }
    default_ext.to_string()
}

fn is_reel_kind(kind: &str) -> bool {
    kind.eq_ignore_ascii_case("reel")
        || kind.eq_ignore_ascii_case("reels")
        || kind.eq_ignore_ascii_case("tv")
}

fn format_ig_filename(shortcode: &str, index: usize, ext: &str) -> String {
    let sc = if shortcode.trim().is_empty() {
        "item".to_string()
    } else {
        sanitize_filename(shortcode.trim())
    };
    let clean_ext = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    let final_ext = if clean_ext.is_empty() {
        "mp4"
    } else {
        clean_ext.as_str()
    };
    format!("ig_{sc}_{index:05}.{final_ext}")
}

fn canonicalize_post_url(kind: &str, shortcode: &str) -> String {
    let norm_kind = match kind.to_ascii_lowercase().as_str() {
        "reel" | "reels" => "reel",
        "tv" => "tv",
        _ => "p",
    };
    format!("https://www.instagram.com/{norm_kind}/{shortcode}/")
}

#[derive(Debug, Clone)]
pub struct ResolvedInstagramTarget {
    pub canonical_url: String,
    pub post_kind: String,
    pub shortcode: String,
    pub resolved_from_share: bool,
}

#[derive(Debug, Clone)]
pub struct InstagramInspectDetails {
    pub target: ResolvedInstagramTarget,
    pub inspect: InspectResult,
    pub used_ytdlp_fallback: bool,
    pub requires_page_download: bool,
}

#[derive(Debug, Clone)]
struct NativeExtractResult {
    items: Vec<SocialMediaItem>,
    title: Option<String>,
    author: Option<String>,
    incomplete_carousel: bool,
    saw_missing_video: bool,
    requires_dash_ytdlp: bool,
    auth_gated: bool,
    known_image_post: bool,
}

fn extract_canonical_from_html(html: &str) -> Option<String> {
    for cap in CANONICAL_LINK_RE.captures_iter(html) {
        if let Some(m) = cap.get(1).or_else(|| cap.get(2)) {
            let candidate = m.as_str().replace("&amp;", "&").trim().to_string();
            if !candidate.is_empty() {
                return Some(candidate);
            }
        }
    }
    None
}

async fn resolve_share_url_inner(
    raw_url: &str,
    allow_loopback_for_test: bool,
) -> Result<ResolvedInstagramTarget> {
    let (final_url, resp) =
        fetch_validated_instagram_navigation(raw_url, allow_loopback_for_test).await?;
    let final_str = final_url.to_string();

    if let Some((kind, shortcode)) = extract_instagram_post_parts(&final_str) {
        return Ok(ResolvedInstagramTarget {
            canonical_url: canonicalize_post_url(&kind, &shortcode),
            post_kind: kind,
            shortcode,
            resolved_from_share: true,
        });
    }

    if let Some(deferred) = classify_deferred_instagram_url(&final_url) {
        bail!("{}", deferred_instagram_error_message(deferred));
    }

    if final_url.path().contains("/accounts/login") {
        bail!("Authentication required: Instagram share link redirected to login page");
    }
    if final_url.path().contains("/challenge") {
        bail!("Session expired or challenged: Instagram share link redirected to challenge");
    }

    let status = resp.status();
    if status.as_u16() == 404 {
        bail!("HTTP 404 Not Found: Instagram share link unavailable or deleted");
    }
    if status.as_u16() == 429 {
        bail!("HTTP 429 Too Many Requests: Instagram share resolution rate limited");
    }

    let bytes = read_bounded_response_bytes(resp, default_max_metadata_bytes()).await?;
    let html = String::from_utf8_lossy(&bytes);
    if let Some(canon_str) = extract_canonical_from_html(&html) {
        if let Ok(canon_url) = url::Url::parse(&canon_str) {
            let host = normalize_host(canon_url.host_str().unwrap_or(""));
            if !allow_loopback_for_test && !is_instagram_host(&host) {
                bail!("Refused non-Instagram canonical target host '{host}'");
            }
            if let Some((kind, shortcode)) = extract_instagram_post_parts(&canon_str) {
                return Ok(ResolvedInstagramTarget {
                    canonical_url: canonicalize_post_url(&kind, &shortcode),
                    post_kind: kind,
                    shortcode,
                    resolved_from_share: true,
                });
            }
            if let Some(deferred) = classify_deferred_instagram_url(&canon_url) {
                bail!("{}", deferred_instagram_error_message(deferred));
            }
        }
    }

    bail!("Share URL did not resolve to a direct Instagram post, reel, or TV URL")
}

/// Resolve an Instagram post/reel/TV or `/share/` URL to its validated canonical target.
/// Never treats a `/share/<token>` token as the media shortcode.
pub async fn resolve_canonical_instagram_target(raw_url: &str) -> Result<ResolvedInstagramTarget> {
    let trimmed = raw_url.trim();
    let _ = validate_and_classify_input(trimmed)?;
    let _ = resolve_and_validate_url(trimmed).await?;

    if let Some((kind, shortcode)) = extract_instagram_post_parts(trimmed) {
        return Ok(ResolvedInstagramTarget {
            canonical_url: canonicalize_post_url(&kind, &shortcode),
            post_kind: kind,
            shortcode,
            resolved_from_share: false,
        });
    }

    if is_instagram_share_url(trimmed) {
        return resolve_share_url_inner(trimmed, false).await;
    }

    bail!("Unsupported Instagram URL path")
}

pub async fn inspect_instagram(url: &str, settings: &AppSettings) -> Result<InspectResult> {
    let details = inspect_instagram_detailed(url, settings).await?;
    Ok(details.inspect)
}

pub async fn inspect_instagram_detailed(
    url: &str,
    settings: &AppSettings,
) -> Result<InstagramInspectDetails> {
    let trimmed = url.trim();
    let _ = validate_and_classify_input(trimmed)?;
    let _ = resolve_and_validate_url(trimmed).await?;

    let gallerydl_ready = matches!(
        resolve_executable_in_path("gallery-dl", None),
        PathResolution::Found(_)
    );

    let target = match resolve_canonical_instagram_target(trimmed).await {
        Ok(t) => t,
        Err(share_err) => {
            if is_instagram_share_url(trimmed) && gallerydl_ready {
                let kind_fail = classify_instagram_error(&share_err.to_string());
                if let Some(details) =
                    try_gallerydl_extraction(trimmed, settings, "share", false, true).await?
                {
                    return Ok(details);
                }
                let _ = kind_fail;
            }
            return Err(share_err);
        }
    };

    // 1. Primary path: Native Rust anonymous page data-sjs / embed extractor
    let page_res = extract_via_page_data_sjs(
        &target.canonical_url,
        &target.shortcode,
        &target.post_kind,
        false,
    )
    .await;
    let page_auth_err = matches!(
        &page_res,
        Err(e)
            if matches!(
                classify_instagram_error(&e.to_string()),
                InstagramFailureKind::AuthenticationRequired | InstagramFailureKind::SessionExpired
            )
    );
    let mut native = page_res.ok();
    let page_complete = native
        .as_ref()
        .is_some_and(|n| is_native_complete(n, &target));
    if !page_complete {
        if let Ok(embed_res) = extract_via_embed(&target.shortcode, &target.post_kind).await {
            let prev_auth = page_auth_err || native.as_ref().is_some_and(|n| n.auth_gated);
            if is_native_complete(&embed_res, &target) || native.is_none() {
                native = Some(NativeExtractResult {
                    auth_gated: embed_res.auth_gated || prev_auth,
                    ..embed_res
                });
            }
        }
    }

    if let Some(n) = native.as_ref().filter(|n| is_native_complete(n, &target)) {
        let items = n.items.clone();
        let thumb = pick_social_thumbnail(&items);
        let shortcode = target.shortcode.clone();
        let title = n
            .title
            .clone()
            .unwrap_or_else(|| format!("Instagram {shortcode}"));
        let author = n.author.clone();
        let requires_page_dl =
            n.requires_dash_ytdlp && items.len() == 1 && items[0].kind == "video";
        return Ok(InstagramInspectDetails {
            inspect: InspectResult::Social {
                source: InputKind::Instagram,
                url: target.canonical_url.clone(),
                title,
                author,
                thumbnail: thumb,
                items,
                authentication: Some("Not required".to_string()),
            },
            target,
            used_ytdlp_fallback: false,
            requires_page_download: requires_page_dl,
        });
    }

    // 2. Controlled escalation: gallery-dl (--dump-json) with response-based auth retry
    let mut gdl_err: Option<anyhow::Error> = None;
    let mut gdl_auth_rejected = false;
    if gallerydl_ready {
        match run_gallerydl_with_auth_retry(&target, settings).await {
            Ok((post, auth_label)) => {
                let thumb = post
                    .thumbnail
                    .or_else(|| pick_social_thumbnail(&post.items));
                return Ok(InstagramInspectDetails {
                    inspect: InspectResult::Social {
                        source: InputKind::Instagram,
                        url: target.canonical_url.clone(),
                        title: post.title,
                        author: post.author,
                        thumbnail: thumb,
                        items: post.items,
                        authentication: Some(auth_label),
                    },
                    target,
                    used_ytdlp_fallback: false,
                    requires_page_download: false,
                });
            }
            Err(e) => {
                let kind = classify_instagram_error(&e.to_string());
                gdl_auth_rejected = matches!(
                    kind,
                    InstagramFailureKind::AuthenticationRequired
                        | InstagramFailureKind::SessionExpired
                        | InstagramFailureKind::PrivateContentDenied
                        | InstagramFailureKind::AgeOrEligibilityRestricted
                );
                let allow_ytdlp_probe = matches!(kind, InstagramFailureKind::ExtractorFailure)
                    || (is_reel_kind(&target.post_kind)
                        && !has_instagram_auth_configured(settings)
                        && matches!(kind, InstagramFailureKind::AuthenticationRequired));
                if !allow_ytdlp_probe {
                    return Err(e);
                }
                gdl_err = Some(e);
            }
        }
    }

    // 3. Controlled yt-dlp fallback for video/reel streams when gallery-dl is unavailable or returned extractor error
    let blocked_by_incomplete = native.as_ref().is_some_and(|n| n.incomplete_carousel);
    let known_image_only = native.as_ref().is_some_and(|n| n.known_image_post);
    let auth_gated =
        gdl_auth_rejected || page_auth_err || native.as_ref().is_some_and(|n| n.auth_gated);
    let ytdlp_allowed = !blocked_by_incomplete && !known_image_only;
    if ytdlp_allowed {
        if let Ok(details) = inspect_via_ytdlp_fallback(&target, settings).await {
            return Ok(details);
        }
    }

    if let Some(e) = gdl_err {
        return Err(e);
    }
    if auth_gated {
        bail!(
            "{}",
            InstagramFailureKind::AuthenticationRequired.format_user_error(
                "Anonymous guest access gated",
                has_instagram_auth_configured(settings)
            )
        );
    }
    if !gallerydl_ready {
        bail!(
            "Instagram post/carousel extraction requires gallery-dl (>= 1.32.20), which is missing from PATH. Run `protube setup` or `protube --doctor` to install it."
        );
    }

    bail!("Instagram extraction returned no downloadable media items")
}

fn is_native_complete(n: &NativeExtractResult, target: &ResolvedInstagramTarget) -> bool {
    !n.items.is_empty()
        && !n.incomplete_carousel
        && !n.saw_missing_video
        && !(is_reel_kind(&target.post_kind) && n.items.iter().all(|i| i.kind == "photo"))
}

async fn try_gallerydl_extraction(
    raw_url: &str,
    settings: &AppSettings,
    fallback_shortcode: &str,
    use_auth: bool,
    resolved_from_share: bool,
) -> Result<Option<InstagramInspectDetails>> {
    match run_gallerydl_instagram_json(raw_url, settings, use_auth, fallback_shortcode).await {
        Ok(post) => {
            let sc = post.shortcode.clone();
            let canonical = canonicalize_post_url("p", &sc);
            let thumb = post
                .thumbnail
                .or_else(|| pick_social_thumbnail(&post.items));
            let target = ResolvedInstagramTarget {
                canonical_url: canonical.clone(),
                post_kind: "p".into(),
                shortcode: sc,
                resolved_from_share,
            };
            Ok(Some(InstagramInspectDetails {
                inspect: InspectResult::Social {
                    source: InputKind::Instagram,
                    url: canonical,
                    title: post.title,
                    author: post.author,
                    thumbnail: thumb,
                    items: post.items,
                    authentication: Some(if use_auth {
                        "Authenticated session".to_string()
                    } else {
                        "Not required".to_string()
                    }),
                },
                target,
                used_ytdlp_fallback: false,
                requires_page_download: false,
            }))
        }
        Err(first_err) => {
            let kind = classify_instagram_error(&first_err.to_string());
            let had_auth = has_instagram_auth_configured(settings);
            if !use_auth && kind.should_retry_with_auth() && had_auth {
                match run_gallerydl_instagram_json(raw_url, settings, true, fallback_shortcode)
                    .await
                {
                    Ok(post) => {
                        let sc = post.shortcode.clone();
                        let canonical = canonicalize_post_url("p", &sc);
                        let thumb = post
                            .thumbnail
                            .or_else(|| pick_social_thumbnail(&post.items));
                        let target = ResolvedInstagramTarget {
                            canonical_url: canonical.clone(),
                            post_kind: "p".into(),
                            shortcode: sc,
                            resolved_from_share,
                        };
                        return Ok(Some(InstagramInspectDetails {
                            inspect: InspectResult::Social {
                                source: InputKind::Instagram,
                                url: canonical,
                                title: post.title,
                                author: post.author,
                                thumbnail: thumb,
                                items: post.items,
                                authentication: Some("Authenticated session".to_string()),
                            },
                            target,
                            used_ytdlp_fallback: false,
                            requires_page_download: false,
                        }));
                    }
                    Err(auth_err) => {
                        let akind = classify_instagram_error(&auth_err.to_string());
                        bail!("{}", akind.format_user_error(&auth_err.to_string(), true));
                    }
                }
            }
            bail!(
                "{}",
                kind.format_user_error(&first_err.to_string(), had_auth)
            );
        }
    }
}

async fn run_gallerydl_with_auth_retry(
    target: &ResolvedInstagramTarget,
    settings: &AppSettings,
) -> Result<(crate::gallerydl::GalleryDlExtractedPost, String)> {
    // Always attempt anonymous public extraction first
    match run_gallerydl_instagram_json(&target.canonical_url, settings, false, &target.shortcode)
        .await
    {
        Ok(post) => Ok((post, "Not required".to_string())),
        Err(first_err) => {
            let err_str = first_err.to_string();
            let kind = classify_instagram_error(&err_str);
            let had_auth = has_instagram_auth_configured(settings);

            if kind.should_retry_with_auth() && had_auth {
                match run_gallerydl_instagram_json(
                    &target.canonical_url,
                    settings,
                    true,
                    &target.shortcode,
                )
                .await
                {
                    Ok(post) => Ok((post, "Authenticated session".to_string())),
                    Err(auth_err) => {
                        let akind = classify_instagram_error(&auth_err.to_string());
                        bail!("{}", akind.format_user_error(&auth_err.to_string(), true));
                    }
                }
            } else {
                bail!("{}", kind.format_user_error(&err_str, had_auth));
            }
        }
    }
}

async fn inspect_via_ytdlp_fallback(
    target: &ResolvedInstagramTarget,
    settings: &AppSettings,
) -> Result<InstagramInspectDetails> {
    let mut args = vec!["--dump-single-json".into(), "--skip-download".into()];
    let mut ro_paths = Vec::new();
    if has_instagram_auth_configured(settings) {
        apply_instagram_cookie_args(&mut args, settings);
        ro_paths = instagram_cookie_readonly_paths(settings);
    }
    args.push(target.canonical_url.clone());

    let info = run_ytdlp_json_sandboxed(&args, settings.isolation_mode, ro_paths).await?;

    let title = info["title"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Instagram Media")
        .to_string();
    let author = info["uploader"]
        .as_str()
        .or_else(|| info["channel"].as_str())
        .map(ToString::to_string);
    let thumb = info["thumbnail"].as_str().map(ToString::to_string);

    let mut items = Vec::new();
    if let Some(entries) = info["entries"].as_array() {
        for (i, entry) in entries.iter().enumerate() {
            let entry_url = entry["url"]
                .as_str()
                .or_else(|| entry["webpage_url"].as_str())
                .unwrap_or(&target.canonical_url);
            let raw_ext = entry["ext"].as_str().unwrap_or("mp4");
            let ext = if raw_ext.is_empty() { "mp4" } else { raw_ext };
            let vcodec = entry["vcodec"].as_str().unwrap_or("");
            let is_photo = is_image_ext(ext) && (vcodec.is_empty() || vcodec == "none");
            let est = entry["filesize"]
                .as_u64()
                .or_else(|| entry["filesize_approx"].as_u64());
            items.push(SocialMediaItem {
                index: i + 1,
                kind: if is_photo { "photo" } else { "video" }.into(),
                url: entry_url.to_string(),
                filename: format_ig_filename(&target.shortcode, i + 1, ext),
                thumbnail: entry["thumbnail"].as_str().map(ToString::to_string),
                estimated_bytes: est,
                http_headers: Vec::new(),
            });
        }
    }

    if items.is_empty() {
        let ext = info["ext"].as_str().unwrap_or("mp4");
        let vcodec = info["vcodec"].as_str().unwrap_or("");
        let has_video_fmt = info["formats"].as_array().is_some_and(|arr| {
            arr.iter().any(|f| {
                f["vcodec"]
                    .as_str()
                    .is_some_and(|v| !v.is_empty() && v != "none")
            })
        });
        let is_photo =
            is_image_ext(ext) && !has_video_fmt && (vcodec.is_empty() || vcodec == "none");
        let est = info["filesize"]
            .as_u64()
            .or_else(|| info["filesize_approx"].as_u64());
        let direct_url = info["url"]
            .as_str()
            .unwrap_or(&target.canonical_url)
            .to_string();
        let req_page = direct_url.contains(".m3u8") || has_video_fmt;
        items.push(SocialMediaItem {
            index: 1,
            kind: if is_photo { "photo" } else { "video" }.into(),
            url: direct_url,
            filename: format_ig_filename(&target.shortcode, 1, ext),
            thumbnail: thumb.clone(),
            estimated_bytes: est,
            http_headers: Vec::new(),
        });

        if is_reel_kind(&target.post_kind) && items.iter().all(|i| i.kind == "photo") {
            bail!("Instagram Reel video stream could not be extracted (thumbnail-only fallback rejected)");
        }

        return Ok(InstagramInspectDetails {
            inspect: InspectResult::Social {
                source: InputKind::Instagram,
                url: target.canonical_url.clone(),
                title,
                author,
                thumbnail: thumb,
                items,
                authentication: Some(if has_instagram_auth_configured(settings) {
                    "Configured session available".to_string()
                } else {
                    "Not required".to_string()
                }),
            },
            target: target.clone(),
            used_ytdlp_fallback: true,
            requires_page_download: req_page,
        });
    }

    if is_reel_kind(&target.post_kind) && items.iter().all(|i| i.kind == "photo") {
        bail!(
            "Instagram Reel video stream could not be extracted (thumbnail-only fallback rejected)"
        );
    }

    Ok(InstagramInspectDetails {
        inspect: InspectResult::Social {
            source: InputKind::Instagram,
            url: target.canonical_url.clone(),
            title,
            author,
            thumbnail: thumb,
            items,
            authentication: Some("Not required".to_string()),
        },
        target: target.clone(),
        used_ytdlp_fallback: true,
        requires_page_download: false,
    })
}

fn pick_social_thumbnail(items: &[SocialMediaItem]) -> Option<String> {
    items.first().and_then(|i| {
        i.thumbnail
            .clone()
            .or_else(|| (i.kind == "photo").then(|| i.url.clone()))
    })
}

async fn extract_via_page_data_sjs(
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

fn parse_page_data_sjs_for_items(html: &str, shortcode: &str, kind: &str) -> NativeExtractResult {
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

async fn extract_via_embed(shortcode: &str, kind: &str) -> Result<NativeExtractResult> {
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

fn parse_embed_html_for_items(html: &str, shortcode: &str, kind: &str) -> NativeExtractResult {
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

fn parse_graphql_node(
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

pub async fn download_instagram<F>(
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
    download_instagram_staged(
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

pub async fn download_instagram_retry_items_staged<F>(
    items: &[SocialMediaItem],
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
    if items.is_empty() {
        bail!("No failed Instagram items to retry");
    }
    ensure_directory_ready(dest_dir)?;
    let outcome = crate::chunked::download_direct_social_items_in_stage(
        items,
        dest_dir,
        staging_root,
        cancel_rx,
        shutdown_rx,
        &mut on_progress,
    )
    .await?;

    if !outcome.files.is_empty() {
        return Ok(outcome);
    }
    let reason = outcome.failed_items.join("; ");
    let kind = classify_instagram_error(&reason);
    bail!(
        "{}",
        kind.format_user_error(&reason, has_instagram_auth_configured(settings))
    );
}

pub async fn download_instagram_staged<F>(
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

    let details = inspect_instagram_detailed(url, settings).await?;
    let items = match &details.inspect {
        InspectResult::Social { items, .. } => items.clone(),
        _ => bail!("Unexpected inspect result kind for Instagram"),
    };

    if !details.requires_page_download && !items.is_empty() {
        let outcome = crate::chunked::download_direct_social_items_in_stage(
            &items,
            dest_dir,
            staging_root,
            cancel_rx,
            shutdown_rx,
            &mut on_progress,
        )
        .await?;

        if !outcome.files.is_empty() {
            return Ok(outcome);
        }
        let reason = outcome.failed_items.join("; ");
        let kind = classify_instagram_error(&reason);
        bail!(
            "{}",
            kind.format_user_error(&reason, has_instagram_auth_configured(settings))
        );
    }

    // Stream fallback via sandboxed yt-dlp (DASH/HLS streams on single reels/videos)
    let stage_base = staging_root.unwrap_or(dest_dir);
    let raw_stage_dir = stage_base.join(format!("ig_{}", uuid::Uuid::new_v4().simple()));
    let stage_dir = crate::path_guard::ensure_private_staging_dir(&raw_stage_dir)?;
    let sc = sanitize_filename(&details.target.shortcode);
    let out_tmpl = stage_dir.join(format!("ig_{sc}_%(autonumber)05d.%(ext)s"));
    let mut args = vec![
        "--concurrent-fragments".into(),
        "6".into(),
        "--http-chunk-size".into(),
        "8M".into(),
        "-f".into(),
        "bestvideo*+bestaudio/best".into(),
        "-o".into(),
        out_tmpl.to_string_lossy().to_string(),
    ];
    let mut ro_paths = Vec::new();
    if has_instagram_auth_configured(settings) {
        apply_instagram_cookie_args(&mut args, settings);
        ro_paths = instagram_cookie_readonly_paths(settings);
    }
    args.push(details.target.canonical_url.clone());

    let res = run_ytdlp_download_sandboxed(
        &args,
        &stage_dir,
        settings.isolation_mode,
        ro_paths,
        cancel_rx.clone(),
        shutdown_rx.clone(),
        &mut on_progress,
    )
    .await;
    if let Err(e) = res {
        std::fs::remove_dir_all(&stage_dir).ok();
        if !items.is_empty() && items.iter().all(|i| i.kind == "video") {
            let outcome = crate::chunked::download_direct_social_items_in_stage(
                &items,
                dest_dir,
                staging_root,
                cancel_rx,
                shutdown_rx,
                &mut on_progress,
            )
            .await?;
            if !outcome.files.is_empty() {
                return Ok(outcome);
            }
        }
        return Err(e);
    }

    let mut staged_files: Vec<std::path::PathBuf> = std::fs::read_dir(&stage_dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    staged_files.sort();

    if is_reel_kind(&details.target.post_kind)
        && !staged_files.is_empty()
        && staged_files.iter().all(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(is_image_ext)
        })
    {
        std::fs::remove_dir_all(&stage_dir).ok();
        bail!("Instagram Reel video stream unavailable (thumbnail-only fallback rejected)");
    }

    ensure_directory_ready(dest_dir)?;
    let mut moved = Vec::new();
    for p in staged_files {
        let fname = p
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "ig_media.mp4".into());
        let (stem, ext) = split_stem_ext(&fname);
        match crate::path_guard::publish_staged_file(&p, dest_dir, &stem, &ext) {
            Ok(target) => moved.push(target),
            Err(err) => {
                std::fs::remove_dir_all(&stage_dir).ok();
                return Err(err);
            }
        }
    }
    std::fs::remove_dir_all(&stage_dir).ok();

    if moved.is_empty() {
        bail!("Instagram download produced no files");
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
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn test_parse_graphql_carousel_and_single_media() {
        let carousel = json!({
            "edge_sidecar_to_children": {
                "edges": [
                    {
                        "node": {
                            "is_video": true,
                            "video_url": "https://cdn.example/v1.mp4",
                            "display_url": "https://cdn.example/t1.jpg"
                        }
                    },
                    {
                        "node": {
                            "is_video": false,
                            "display_url": "https://cdn.example/p2.png"
                        }
                    }
                ]
            }
        });
        let mut items = Vec::new();
        let (missing_vid, exp) = parse_graphql_node(&carousel, "ABC123", &mut items);
        assert!(!missing_vid);
        assert_eq!(exp, Some(2));
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].kind, "video");
        assert_eq!(items[0].filename, "ig_ABC123_00001.mp4");
        assert_eq!(items[1].kind, "photo");
        assert_eq!(items[1].filename, "ig_ABC123_00002.png");

        let single = json!({
            "is_video": true,
            "video_url": "https://cdn.example/reel.mp4"
        });
        let mut single_items = Vec::new();
        let (missing, _) = parse_graphql_node(&single, "REEL99", &mut single_items);
        assert!(!missing);
        assert_eq!(single_items.len(), 1);
        assert_eq!(single_items[0].filename, "ig_REEL99_00001.mp4");
        assert_eq!(
            split_stem_ext("my clip?.mp4"),
            ("my clip_".into(), "mp4".into())
        );
    }

    #[test]
    fn test_reel_and_incomplete_carousel_never_fall_back_to_single_thumbnail() {
        let html_with_thumb_only = r#"
            <html><body>
            <img class="EmbeddedMediaImage" src="https://scontent.cdninstagram.com/v/thumb_only.jpg" />
            </body></html>
        "#;
        // For a Reel URL, thumbnail-only HTML MUST return empty (never a jpg!)
        let reel_res = parse_embed_html_for_items(html_with_thumb_only, "REEL_XYZ", "reel");
        assert!(reel_res.items.is_empty());

        // Plain photo /p/ post without sidecar hints extracts the embedded photo cleanly
        let photo_res = parse_embed_html_for_items(html_with_thumb_only, "PHOTO_XYZ", "p");
        assert_eq!(photo_res.items.len(), 1);
        assert_eq!(photo_res.items[0].kind, "photo");
        assert_eq!(photo_res.items[0].filename, "ig_PHOTO_XYZ_00001.jpg");
        assert!(!photo_res.incomplete_carousel);

        // Sidecar post that only surfaces 1 cover photo in HTML MUST be flagged incomplete!
        let incomplete_sidecar_html = r#"
            <script>var x = {"__typename":"GraphSidecar","carousel_media_count":4};</script>
            <img class="EmbeddedMediaImage" src="https://scontent.cdninstagram.com/v/cover.jpg" />
        "#;
        let inc = parse_embed_html_for_items(incomplete_sidecar_html, "SIDE_4", "p");
        assert!(inc.items.is_empty());
        assert!(inc.incomplete_carousel);

        // Video post in GQL with null video_url MUST NOT silently downgrade to thumbnail photo
        let html_missing_video = r#"
            <script>window.__additionalDataLoaded('extra', {"shortcode_media":{"is_video":true,"video_url":null,"display_url":"https://scontent.cdninstagram.com/v/t.jpg"}});</script>
            <img class="EmbeddedMediaImage" src="https://scontent.cdninstagram.com/v/thumb_only.jpg" />
        "#;
        assert!(
            parse_embed_html_for_items(html_missing_video, "VID_NULL", "p")
                .items
                .is_empty()
        );
    }

    #[tokio::test]
    async fn test_share_url_resolution_follows_canonical_redirect_and_html_meta() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    if req.contains("/share/GmTlUB_wr") {
                        let loc =
                            format!("http://127.0.0.1:{port}/p/DgsAkxKGMsf/?utm_source=ig_web");
                        let resp = format!(
                            "HTTP/1.1 302 Found\r\nLocation: {loc}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    } else if req.contains("/p/DgsAkxKGMsf") {
                        assert!(
                            req.to_ascii_lowercase()
                                .contains("sec-fetch-mode: navigate"),
                            "expected Sec-Fetch-Mode: navigate header on share resolution"
                        );
                        let html = r#"<html><head><link rel="canonical" href="https://www.instagram.com/p/DgsAkxKGMsf/" /></head></html>"#;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
                            html.len()
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    } else if req.contains("/share/htmltoken") {
                        let html = r#"<html><head><link rel="canonical" href="https://www.instagram.com/reel/HTMLREEL1/" /></head></html>"#;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
                            html.len()
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    } else {
                        let _ = sock
                            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .await;
                    }
                });
            }
        });

        let resolved =
            resolve_share_url_inner(&format!("http://127.0.0.1:{port}/share/GmTlUB_wr"), true)
                .await
                .unwrap();
        assert!(resolved.resolved_from_share);
        assert_eq!(resolved.post_kind, "p");
        assert_eq!(resolved.shortcode, "DgsAkxKGMsf");
        assert_eq!(
            resolved.canonical_url,
            "https://www.instagram.com/p/DgsAkxKGMsf/"
        );

        let resolved_html =
            resolve_share_url_inner(&format!("http://127.0.0.1:{port}/share/htmltoken"), true)
                .await
                .unwrap();
        assert_eq!(resolved_html.shortcode, "HTMLREEL1");
        assert_eq!(resolved_html.post_kind, "reel");
    }

    #[tokio::test]
    async fn test_page_data_sjs_polaris_extracts_carousels_gating_and_ignores_img_index() {
        // 1. Canonicalization ignores ?img_index= presentation parameter
        let resolved_idx = resolve_canonical_instagram_target(
            "https://www.instagram.com/p/Dgu0wankfmF/?img_index=5",
        );
        // Check deterministic parsing via extract_instagram_post_parts + canonicalize_post_url
        drop(resolved_idx);
        let (kind, sc) =
            extract_instagram_post_parts("https://www.instagram.com/p/Dgu0wankfmF/?img_index=5")
                .unwrap();
        assert_eq!(
            canonicalize_post_url(&kind, &sc),
            "https://www.instagram.com/p/Dgu0wankfmF/"
        );

        // 2. XIGPolarisImageMedia candidates omit width/height: index 0 without stp= MUST beat tiny stp= thumbnails
        let carousel_html = format!(
            r#"<html><body><script type="application/json" data-sjs>{}</script></body></html>"#,
            json!({
                "require": [[ "RelayPrefetchedStreamCache", "next", [], {
                    "__bbox": {
                        "result": {
                            "data": {
                                "xig_polaris_media": {
                                    "if_not_gated_logged_out": {
                                        "media_type": 8,
                                        "user": { "username": "creator_name" },
                                        "caption": { "text": "Mixed carousel caption\nSecond line" },
                                        "carousel_media_count": 3,
                                        "carousel_media": [
                                            {
                                                "__typename": "XIGPolarisImageMedia",
                                                "media_type": 1,
                                                "display_uri": "https://cdn.example/crop_640.webp?stp=dst-jpg_e35_s640x640",
                                                "image_versions2": {
                                                    "candidates": [
                                                        { "url": "https://cdn.example/full_1080x1440.webp?efg=original" },
                                                        { "url": "https://cdn.example/med_640.webp?stp=dst-jpg_e35_s640x640" },
                                                        { "url": "https://cdn.example/tiny_150.webp?stp=s150x150" }
                                                    ]
                                                }
                                            },
                                            {
                                                "__typename": "XIGPolarisVideoMedia",
                                                "media_type": 2,
                                                "video_versions": [
                                                    { "type": 101, "url": "https://cdn.example/slide2.mp4" }
                                                ],
                                                "image_versions2": {
                                                    "candidates": [
                                                        { "url": "https://cdn.example/slide2_thumb.jpg", "width": 1080, "height": 1920 }
                                                    ]
                                                }
                                            },
                                            {
                                                "__typename": "XIGPolarisImageMedia",
                                                "media_type": 1,
                                                "image_versions2": {
                                                    "candidates": [
                                                        { "url": "https://cdn.example/slide3.jpg", "width": 1080, "height": 1350 }
                                                    ]
                                                }
                                            }
                                        ]
                                    }
                                }
                            }
                        }
                    }
                }]]
            })
        );
        let parsed = parse_page_data_sjs_for_items(&carousel_html, "Dgu0wankfmF", "p");
        assert!(!parsed.incomplete_carousel);
        assert!(!parsed.saw_missing_video);
        assert_eq!(parsed.author.as_deref(), Some("creator_name"));
        assert_eq!(parsed.title.as_deref(), Some("Mixed carousel caption"));
        assert_eq!(parsed.items.len(), 3);
        assert_eq!(parsed.items[0].kind, "photo");
        assert_eq!(
            parsed.items[0].url,
            "https://cdn.example/full_1080x1440.webp?efg=original"
        );
        assert_eq!(parsed.items[0].filename, "ig_Dgu0wankfmF_00001.webp");
        assert_eq!(parsed.items[1].kind, "video");
        assert_eq!(parsed.items[1].url, "https://cdn.example/slide2.mp4");
        assert_eq!(parsed.items[1].filename, "ig_Dgu0wankfmF_00002.mp4");
        assert_eq!(parsed.items[2].kind, "photo");
        assert_eq!(parsed.items[2].filename, "ig_Dgu0wankfmF_00003.jpg");

        // 3. Video item without video_versions MUST set saw_missing_video (no thumbnail fallback!)
        let missing_vid_html = format!(
            r#"<html><body><script data-sjs>{}</script></body></html>"#,
            json!({
                "xig_polaris_media": {
                    "if_not_gated_logged_out": {
                        "media_type": 8,
                        "carousel_media": [
                            {
                                "__typename": "XIGPolarisVideoMedia",
                                "media_type": 2,
                                "video_versions": [],
                                "image_versions2": {
                                    "candidates": [
                                        { "url": "https://cdn.example/cover_only.jpg", "width": 1080, "height": 1920 }
                                    ]
                                }
                            }
                        ]
                    }
                }
            })
        );
        let mv = parse_page_data_sjs_for_items(&missing_vid_html, "MIXBAD", "p");
        assert!(mv.saw_missing_video);
        assert!(mv.items.is_empty());

        // 4. Null if_not_gated_logged_out marks auth_gated = true cleanly
        let gated_html = r#"<html><script data-sjs>{"xig_polaris_media":{"if_not_gated_logged_out":null}}</script></html>"#;
        let gated = parse_page_data_sjs_for_items(gated_html, "GATED1", "p");
        assert!(gated.auth_gated);
        assert!(gated.items.is_empty());

        // 5. End-to-end loopback document fetch via fetch_validated_instagram_document_text
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let doc_html = carousel_html.clone();
        tokio::spawn(async move {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            let mut buf = [0u8; 2048];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
            assert!(req.contains("sec-fetch-dest: document"));
            assert!(req.contains("sec-fetch-site: none"));
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{doc_html}",
                doc_html.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        });
        let doc_res = extract_via_page_data_sjs(
            &format!("http://127.0.0.1:{port}/p/Dgu0wankfmF/"),
            "Dgu0wankfmF",
            "p",
            true,
        )
        .await
        .unwrap();
        assert_eq!(doc_res.items.len(), 3);
    }
}
