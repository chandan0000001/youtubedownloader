use std::path::Path;
use std::sync::LazyLock;

use anyhow::{bail, Result};
use regex::Regex;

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
use crate::models::{AppSettings, InputKind, InspectResult, SocialMediaItem};
use crate::net_guard::{
    default_max_metadata_bytes, fetch_validated_instagram_navigation, normalize_host,
    read_bounded_response_bytes, resolve_and_validate_url,
};
use crate::ytdlp::run_ytdlp_json_sandboxed;

use super::native::{extract_via_embed, extract_via_page_data_sjs, pick_social_thumbnail};

static CANONICAL_LINK_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?is)<link[^>]+rel=["']canonical["'][^>]+href=["']([^"']+)["']|<meta[^>]+property=["']og:url["'][^>]+content=["']([^"']+)["']"#,
    )
    .expect("valid regex")
});

pub(super) static SIDECAR_HINT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#""__typename"\s*:\s*"(?:GraphSidecar|XDTGraphSidecar)"|"edge_sidecar_to_children"|"carousel_media_count"\s*:\s*(\d+)"#)
        .expect("valid regex")
});

pub(super) fn is_image_ext(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "jpg" | "jpeg" | "png" | "webp" | "heic" | "avif"
    )
}

pub(super) fn infer_ext_from_url(raw_url: &str, default_ext: &str) -> String {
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

pub(super) fn is_reel_kind(kind: &str) -> bool {
    kind.eq_ignore_ascii_case("reel")
        || kind.eq_ignore_ascii_case("reels")
        || kind.eq_ignore_ascii_case("tv")
}

pub(super) fn format_ig_filename(shortcode: &str, index: usize, ext: &str) -> String {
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

#[doc(hidden)]
pub fn canonicalize_post_url(kind: &str, shortcode: &str) -> String {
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

#[doc(hidden)]
#[derive(Debug, Clone)]
pub struct NativeExtractResult {
    pub items: Vec<SocialMediaItem>,
    pub title: Option<String>,
    pub author: Option<String>,
    pub incomplete_carousel: bool,
    pub saw_missing_video: bool,
    pub requires_dash_ytdlp: bool,
    pub auth_gated: bool,
    pub known_image_post: bool,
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

#[doc(hidden)]
pub async fn resolve_share_url_inner(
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
