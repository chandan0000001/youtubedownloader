//! Sandboxed `gallery-dl` integration and Instagram cookie/error classification.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde_json::Value;
use tokio::process::Command;

use crate::detector::sanitize_filename;
use crate::models::{AppSettings, IsolationMode, SocialMediaItem};
use crate::net_guard::SsrfConnectProxy;
use crate::path_guard::is_symlink_or_reparse;
use crate::paths::protube_config_dir;
use crate::process::{default_metadata_timeout, run_bounded_output_sandboxed};
use crate::sandbox::{probe_sandbox_capabilities, SandboxProfile, SubprocessSandboxSpec};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstagramFailureKind {
    AuthenticationRequired,
    SessionExpired,
    PrivateContentDenied,
    AgeOrEligibilityRestricted,
    ContentUnavailable,
    RateLimited,
    NetworkFailure,
    UnsupportedUrl,
    PartialExtraction,
    ExtractorFailure,
}

impl InstagramFailureKind {
    pub fn should_retry_with_auth(self) -> bool {
        matches!(
            self,
            Self::AuthenticationRequired
                | Self::PrivateContentDenied
                | Self::AgeOrEligibilityRestricted
        )
    }

    pub fn format_user_error(self, detail: &str, had_configured_auth: bool) -> String {
        tracing::warn!(
            failure_kind = ?self,
            had_configured_auth = had_configured_auth,
            "Instagram extraction error detail: {detail}"
        );
        match self {
            Self::AuthenticationRequired => {
                if had_configured_auth {
                    "Instagram rejected the configured session cookies while retrieving this post's media (expired or invalid session).\n\nReplace or refresh your Instagram session cookies in Settings -> Instagram Auth, then retry.".to_string()
                } else {
                    "Instagram requires authentication to retrieve this post's complete media. This can also occur with public posts.\n\nConfigure Instagram session cookies in Settings -> Instagram Auth, then retry.".to_string()
                }
            }
            Self::SessionExpired => {
                "Your Instagram session expired or requires security verification on Instagram.\n\nRemove or replace your Instagram session cookies in Settings -> Instagram Auth, then retry.".to_string()
            }
            Self::PrivateContentDenied => {
                "Private Instagram content: only accounts authorized to view this post can download it using configured Instagram session cookies in Settings -> Instagram Auth.".to_string()
            }
            Self::AgeOrEligibilityRestricted => {
                if had_configured_auth {
                    "Instagram age- or eligibility-restricted post cannot be accessed with the current account.".to_string()
                } else {
                    "Instagram age- or eligibility-restricted post requires an authorized account session.\n\nConfigure Instagram session cookies in Settings -> Instagram Auth, then retry.".to_string()
                }
            }
            Self::ContentUnavailable => {
                "Instagram post is unavailable or has been deleted.".to_string()
            }
            Self::RateLimited => {
                "Instagram rate limit reached. Wait a few minutes before trying again (do not repeatedly retry).".to_string()
            }
            Self::NetworkFailure => {
                "Network failure while contacting Instagram. Check your connection and retry.".to_string()
            }
            Self::UnsupportedUrl => detail.to_string(),
            Self::PartialExtraction => {
                format!("Instagram extractor returned incomplete media metadata ({detail}).")
            }
            Self::ExtractorFailure => {
                "Could not extract media from this Instagram post anonymously. If this is a public post blocked for guests, configure Instagram session cookies in Settings -> Instagram Auth, then retry.".to_string()
            }
        }
    }
}

fn contains_http_status(lower: &str, code: &str) -> bool {
    let bytes = lower.as_bytes();
    for (idx, _) in lower.match_indices(code) {
        let prev_ok = idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric();
        let next_idx = idx + code.len();
        let next_ok = next_idx == bytes.len() || !bytes[next_idx].is_ascii_alphanumeric();
        if prev_ok && next_ok {
            return true;
        }
    }
    false
}

pub fn classify_instagram_error(raw: &str) -> InstagramFailureKind {
    let lower = raw.to_ascii_lowercase();
    if contains_http_status(&lower, "429")
        || lower.contains("rate limit")
        || lower.contains("too many requests")
        || lower.contains("please wait a few minutes")
    {
        return InstagramFailureKind::RateLimited;
    }
    if lower.contains("checkpoint")
        || lower.contains("/challenge")
        || lower.contains("session expired")
        || lower.contains("invalid session")
        || lower.contains("logged out")
        || (lower.contains("cookie") && lower.contains("expired"))
    {
        return InstagramFailureKind::SessionExpired;
    }
    if lower.contains("private account")
        || lower.contains("only visible to followers")
        || lower.contains("this account is private")
        || lower.contains("follow this account")
    {
        return InstagramFailureKind::PrivateContentDenied;
    }
    if lower.contains("age-restricted")
        || lower.contains("age restricted")
        || lower.contains("age gate")
        || lower.contains("18+")
        || lower.contains("under 18")
        || lower.contains("18 years")
        || lower.contains("eligibility")
        || lower.contains("restricted profile")
    {
        return InstagramFailureKind::AgeOrEligibilityRestricted;
    }
    if contains_http_status(&lower, "401")
        || lower.contains("401 unauthorized")
        || lower.contains("unauthorized")
        || lower.contains("login")
        || lower.contains("accounts/login")
        || lower.contains("authentication required")
        || lower.contains("not logged in")
    {
        return InstagramFailureKind::AuthenticationRequired;
    }
    if contains_http_status(&lower, "404")
        || lower.contains("not found")
        || lower.contains("isn't available")
        || lower.contains("page not found")
        || lower.contains("deleted")
        || lower.contains("unavailable")
    {
        return InstagramFailureKind::ContentUnavailable;
    }
    if lower.contains("timed out")
        || lower.contains("dns")
        || lower.contains("connection")
        || lower.contains("reset by peer")
        || lower.contains("tls")
        || lower.contains("proxy")
    {
        return InstagramFailureKind::NetworkFailure;
    }
    if lower.contains("incomplete") || lower.contains("partial") {
        return InstagramFailureKind::PartialExtraction;
    }
    if lower.contains("unsupported") || lower.contains("deferred") {
        return InstagramFailureKind::UnsupportedUrl;
    }
    InstagramFailureKind::ExtractorFailure
}

pub fn has_instagram_auth_configured(settings: &AppSettings) -> bool {
    match settings.instagram_cookie_source.trim() {
        "file" => {
            let p = settings.instagram_cookie_file_path.trim();
            !p.is_empty() && Path::new(p).is_file()
        }
        "chrome" | "brave" | "firefox" | "chromium" => true,
        _ => false,
    }
}

pub fn managed_instagram_cookie_path() -> PathBuf {
    protube_config_dir().join("instagram_cookies.txt")
}

/// Validate Netscape cookies.txt text for Instagram domain entries and an active `sessionid`
/// without exposing or logging secret cookie values.
pub fn validate_instagram_cookie_str(raw: &str) -> Result<usize> {
    if raw.len() > 2 * 1024 * 1024 {
        bail!("Cookie content exceeds maximum allowed 2 MiB size");
    }
    let mut ig_count = 0usize;
    let mut has_sessionid = false;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 7 {
            continue;
        }
        let domain = cols[0].trim().to_ascii_lowercase();
        if domain.contains("instagram.com") {
            ig_count += 1;
            if cols[5].trim() == "sessionid" && !cols[6].trim().is_empty() {
                has_sessionid = true;
            }
        }
    }

    if ig_count == 0 {
        bail!("Cookie file contains no .instagram.com entries in Netscape cookies.txt format");
    }
    if !has_sessionid {
        bail!("Cookie file contains instagram.com rows but no active 'sessionid' cookie");
    }
    Ok(ig_count)
}

/// Inspect a Netscape cookie file for valid structure and Instagram domain entries
/// without exposing or logging secret cookie values.
pub fn validate_instagram_cookie_file(path: &Path) -> Result<usize> {
    let meta = std::fs::symlink_metadata(path)
        .with_context(|| format!("inspect Instagram cookie file {:?}", path))?;
    if is_symlink_or_reparse(&meta) {
        bail!("Refusing symlink or reparse-point cookie file");
    }
    if !meta.is_file() {
        bail!("Instagram cookie path is not a regular file");
    }
    if meta.len() > 2 * 1024 * 1024 {
        bail!("Cookie file exceeds maximum allowed 2 MiB size");
    }

    let raw = std::fs::read_to_string(path).context("read Instagram cookie file as UTF-8")?;
    validate_instagram_cookie_str(&raw)
}

fn write_private_cookie_bytes(cfg_dir: &Path, content: &[u8]) -> Result<PathBuf> {
    std::fs::create_dir_all(cfg_dir).context("create ProTube config dir")?;
    let dest = cfg_dir.join("instagram_cookies.txt");

    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let tmp = cfg_dir.join(format!(".ig_cookies_{}.tmp", uuid::Uuid::new_v4().simple()));
        let mut f = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(content)?;
        f.sync_all()?;
        std::fs::rename(&tmp, &dest)?;
    }

    #[cfg(not(unix))]
    {
        std::fs::write(&dest, content)?;
    }

    Ok(dest)
}

/// Securely copy a user-provided Netscape cookie file into ProTube's private config directory
/// with 0600 permissions (Unix), isolated from YouTube/X cookies.
pub fn import_instagram_cookie_file(source: &Path) -> Result<(PathBuf, usize)> {
    let count = validate_instagram_cookie_file(source)?;
    let content = std::fs::read(source).context("read validated Instagram cookie file")?;
    let dest = write_private_cookie_bytes(&protube_config_dir(), &content)?;
    Ok((dest, count))
}

/// Securely store validated Netscape cookie text into ProTube's private config directory
/// (used by local web UI cookie upload), isolated from YouTube/X cookies.
pub fn import_instagram_cookie_content(raw: &str) -> Result<(PathBuf, usize)> {
    let count = validate_instagram_cookie_str(raw)?;
    let dest = write_private_cookie_bytes(&protube_config_dir(), raw.as_bytes())?;
    Ok((dest, count))
}

pub fn remove_managed_instagram_cookie_file() -> Result<()> {
    let dest = managed_instagram_cookie_path();
    if dest.exists() {
        let meta = std::fs::symlink_metadata(&dest)?;
        if !is_symlink_or_reparse(&meta) {
            std::fs::remove_file(&dest)?;
        }
    }
    Ok(())
}

pub fn apply_instagram_cookie_args(args: &mut Vec<String>, settings: &AppSettings) {
    match settings.instagram_cookie_source.as_str() {
        "file" => {
            let p = settings.instagram_cookie_file_path.trim();
            if !p.is_empty() && Path::new(p).is_file() {
                args.push("--cookies".into());
                args.push(p.to_string());
            }
        }
        "chrome" | "brave" | "firefox" | "chromium" => {
            args.push("--cookies-from-browser".into());
            args.push(settings.instagram_cookie_source.clone());
        }
        _ => {}
    }
}

pub fn instagram_cookie_readonly_paths(settings: &AppSettings) -> Vec<PathBuf> {
    if settings.instagram_cookie_source == "file" {
        let p = settings.instagram_cookie_file_path.trim();
        if !p.is_empty() && Path::new(p).is_file() {
            return vec![PathBuf::from(p)];
        }
    }
    Vec::new()
}

async fn maybe_attach_ssrf_proxy_for_gallerydl(
    cmd: &mut Command,
    args: &[String],
    use_unix_netns: bool,
    mode: IsolationMode,
) -> Result<Option<SsrfConnectProxy>> {
    let disable_env = std::env::var("PROTUBE_DISABLE_YTDLP_PROXY").ok().as_deref() == Some("1");
    if disable_env {
        if mode == IsolationMode::Strict {
            bail!("Strict isolation refuses PROTUBE_DISABLE_YTDLP_PROXY bypass.");
        }
        return Ok(None);
    }
    let has_user_proxy = args
        .iter()
        .any(|a| a == "--proxy" || a.starts_with("--proxy="));
    if has_user_proxy {
        if mode == IsolationMode::Strict {
            bail!("Strict isolation refuses external --proxy override on gallery-dl.");
        }
        return Ok(None);
    }
    let started = if use_unix_netns {
        SsrfConnectProxy::start_with_unix_bridge().await
    } else {
        SsrfConnectProxy::start().await
    };
    match started {
        Ok(proxy) => {
            if use_unix_netns && proxy.unix_socket_path().is_none() && mode == IsolationMode::Strict
            {
                bail!("Strict isolation requires AF_UNIX SSRF proxy socket bridge, which was unavailable.");
            }
            let url = if use_unix_netns && proxy.unix_socket_path().is_some() {
                "http://127.0.0.1:18080".to_string()
            } else {
                proxy.proxy_url()
            };
            cmd.arg("--proxy").arg(&url);
            cmd.env("HTTP_PROXY", &url)
                .env("HTTPS_PROXY", &url)
                .env("ALL_PROXY", &url)
                .env("http_proxy", &url)
                .env("https_proxy", &url)
                .env("all_proxy", &url)
                .env_remove("NO_PROXY")
                .env_remove("no_proxy");
            Ok(Some(proxy))
        }
        Err(err) => {
            if mode == IsolationMode::Strict {
                bail!("Strict isolation requires SSRF proxy bridge, which failed to start: {err}");
            }
            tracing::warn!("Could not start SSRF guard proxy for gallery-dl: {err}");
            Ok(None)
        }
    }
}

fn build_gallerydl_sandbox_spec(
    work_dir: &Path,
    proxy: Option<&SsrfConnectProxy>,
    mode: IsolationMode,
    readonly_paths: Vec<PathBuf>,
) -> Result<SubprocessSandboxSpec> {
    let sock_path = match proxy.and_then(|p| p.unix_socket_path()) {
        Some(p) => p.to_path_buf(),
        None => {
            if mode == IsolationMode::Strict {
                bail!("Strict isolation requires a bound SSRF AF_UNIX bridge socket before spawn.");
            }
            work_dir.join(".unused_bridge.sock")
        }
    };
    Ok(SubprocessSandboxSpec {
        profile: SandboxProfile::NetworkProxyOnly {
            unix_bridge_path: sock_path,
        },
        stage_dir: work_dir.to_path_buf(),
        readonly_paths,
        mode,
    })
}

#[derive(Debug, Clone)]
pub struct GalleryDlExtractedPost {
    pub shortcode: String,
    pub title: String,
    pub author: Option<String>,
    pub thumbnail: Option<String>,
    pub expected_count: Option<usize>,
    pub items: Vec<SocialMediaItem>,
}

fn is_video_ext(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "mp4" | "mov" | "webm" | "mkv" | "m4v"
    )
}

fn clean_ext(raw_ext: &str, url: &str) -> String {
    let normalized = raw_ext.trim().trim_start_matches('.').to_ascii_lowercase();
    if matches!(
        normalized.as_str(),
        "jpg" | "jpeg" | "png" | "webp" | "heic" | "avif" | "mp4" | "mov" | "webm" | "mkv"
    ) {
        return normalized;
    }
    if let Ok(parsed) = url::Url::parse(url) {
        if let Some(ext) = Path::new(parsed.path())
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
        {
            if matches!(
                ext.as_str(),
                "jpg" | "jpeg" | "png" | "webp" | "heic" | "avif" | "mp4" | "mov" | "webm"
            ) {
                return ext;
            }
        }
    }
    "jpg".to_string()
}

/// Parse `gallery-dl --dump-json` stdout array into deterministic ordered `SocialMediaItem` slides,
/// rejecting preview thumbnails, deduplicating repeated entries, and surfacing embedded extractor errors.
pub fn parse_gallerydl_dump_json(
    raw_json: &str,
    fallback_shortcode: &str,
    fallback_title: &str,
) -> Result<GalleryDlExtractedPost> {
    let trimmed = raw_json.trim();
    if trimmed.is_empty() {
        bail!("gallery-dl returned empty JSON output");
    }
    let root: Value = serde_json::from_str(trimmed).context("parse gallery-dl JSON output")?;
    let msgs = root
        .as_array()
        .context("gallery-dl JSON output must be a message array")?;

    let mut shortcode = fallback_shortcode.trim().to_string();
    let mut author: Option<String> = None;
    let mut title = fallback_title.trim().to_string();
    let mut expected_count: Option<usize> = None;
    let mut raw_urls: Vec<(String, Value)> = Vec::new();
    let mut errors: Vec<String> = Vec::new();

    for msg in msgs {
        let Some(arr) = msg.as_array() else {
            continue;
        };
        let Some(code) = arr.first().and_then(Value::as_i64) else {
            continue;
        };
        match code {
            -1 => {
                if let Some(info) = arr.get(1) {
                    let err_type = info["error"].as_str().unwrap_or("Error");
                    let err_msg = info["message"].as_str().unwrap_or("");
                    errors.push(format!("{err_type}: {err_msg}").trim().to_string());
                }
            }
            2 => {
                // Message.Directory -> [2, kwdict]
                if let Some(meta) = arr.get(1) {
                    if let Some(sc) = meta["post_shortcode"]
                        .as_str()
                        .or_else(|| meta["shortcode"].as_str())
                        .filter(|s| !s.is_empty())
                    {
                        shortcode = sc.to_string();
                    }
                    if author.is_none() {
                        author = meta["username"]
                            .as_str()
                            .or_else(|| meta["user"]["username"].as_str())
                            .map(ToString::to_string);
                    }
                    if let Some(c) = meta["count"].as_u64() {
                        expected_count = Some(c as usize);
                    }
                    if title.is_empty() || title == fallback_title {
                        if let Some(desc) = meta["description"]
                            .as_str()
                            .filter(|s| !s.trim().is_empty())
                        {
                            title = desc.chars().take(80).collect();
                        }
                    }
                }
            }
            3 => {
                // Message.Url -> [3, url, kwdict]
                if let (Some(url), Some(meta)) = (
                    arr.get(1).and_then(Value::as_str).filter(|u| !u.is_empty()),
                    arr.get(2),
                ) {
                    raw_urls.push((url.to_string(), meta.clone()));
                }
            }
            _ => {}
        }
    }

    if !errors.is_empty() && raw_urls.is_empty() {
        bail!("{}", errors.join("; "));
    }

    if shortcode.is_empty() {
        shortcode = "item".to_string();
    }
    let clean_sc = sanitize_filename(&shortcode);
    if title.is_empty() {
        title = format!("Instagram {clean_sc}");
    }

    let mut seen_ids = HashSet::new();
    let mut seen_urls = HashSet::new();
    let mut items = Vec::new();
    let mut thumb: Option<String> = None;

    for (url, meta) in raw_urls {
        if let Some(sc) = meta["post_shortcode"]
            .as_str()
            .or_else(|| meta["shortcode"].as_str())
            .filter(|s| !s.is_empty())
        {
            shortcode = sc.to_string();
        }
        if author.is_none() {
            author = meta["username"]
                .as_str()
                .or_else(|| meta["user"]["username"].as_str())
                .map(ToString::to_string);
        }
        if expected_count.is_none() {
            if let Some(c) = meta["count"].as_u64() {
                expected_count = Some(c as usize);
            }
        }

        let media_id = meta["media_id"].as_str().unwrap_or("");
        // Skip preview/thumbnail entries marked with trailing 'p' when gallery-dl previews enabled
        if media_id.ends_with('p') && meta["video_url"].as_str().is_none() {
            if thumb.is_none() {
                thumb = Some(url.clone());
            }
            continue;
        }

        let dedup_id = if !media_id.is_empty() {
            format!("id:{media_id}")
        } else {
            format!("url:{url}")
        };
        if !seen_ids.insert(dedup_id) || !seen_urls.insert(url.clone()) {
            continue;
        }

        let raw_ext = meta["extension"].as_str().unwrap_or("");
        let ext = clean_ext(raw_ext, &url);
        let kind = if is_video_ext(&ext) || meta["video_url"].as_str().is_some() {
            "video"
        } else {
            "photo"
        };

        let mut headers = Vec::new();
        if let Some(map) = meta["_http_headers"].as_object() {
            for (k, v) in map {
                if let Some(vs) = v.as_str() {
                    if matches!(
                        k.to_ascii_lowercase().as_str(),
                        "user-agent" | "referer" | "accept"
                    ) {
                        headers.push((k.clone(), vs.to_string()));
                    }
                }
            }
        }

        let idx = items.len() + 1;
        let display_thumb = meta["display_url"]
            .as_str()
            .filter(|u| !u.is_empty() && *u != url)
            .map(ToString::to_string)
            .or_else(|| (kind == "photo").then(|| url.clone()));
        if thumb.is_none() {
            thumb = display_thumb.clone();
        }

        let sc_part = sanitize_filename(&shortcode);
        items.push(SocialMediaItem {
            index: idx,
            kind: kind.to_string(),
            url,
            filename: format!("ig_{sc_part}_{idx:05}.{ext}"),
            thumbnail: display_thumb,
            estimated_bytes: meta["filesize"].as_u64(),
            http_headers: headers,
        });
    }

    if let Some(exp) = expected_count {
        if !items.is_empty() && items.len() < exp {
            bail!(
                "Incomplete extraction: expected {exp} carousel items but got {} ({})",
                items.len(),
                errors.join("; ")
            );
        }
    }
    if items.is_empty() {
        bail!("gallery-dl extracted zero media items");
    }

    Ok(GalleryDlExtractedPost {
        shortcode,
        title,
        author,
        thumbnail: thumb,
        expected_count,
        items,
    })
}

pub async fn run_gallerydl_instagram_json(
    url: &str,
    settings: &AppSettings,
    use_auth: bool,
    fallback_shortcode: &str,
) -> Result<GalleryDlExtractedPost> {
    let caps = probe_sandbox_capabilities();
    let scratch_dir = crate::paths::protube_temp_dir().join("gdl_inspect_scratch");
    std::fs::create_dir_all(&scratch_dir).ok();

    let mut args = vec![
        "--config-ignore".to_string(),
        "--no-mtime".to_string(),
        "--dump-json".to_string(),
        "-o".to_string(),
        "extractor.instagram.videos=merged".to_string(),
        "-o".to_string(),
        "extractor.instagram.previews=false".to_string(),
        "-o".to_string(),
        "extractor.instagram.warn-images=false".to_string(),
    ];

    let mut ro_paths = Vec::new();
    if use_auth {
        apply_instagram_cookie_args(&mut args, settings);
        ro_paths = instagram_cookie_readonly_paths(settings);
    }
    args.push(url.trim().to_string());

    let mut cmd = Command::new("gallery-dl");
    let proxy_guard = maybe_attach_ssrf_proxy_for_gallerydl(
        &mut cmd,
        &args,
        caps.user_netns_supported,
        settings.isolation_mode,
    )
    .await?;
    cmd.args(&args);

    let spec = build_gallerydl_sandbox_spec(
        &scratch_dir,
        proxy_guard.as_ref(),
        settings.isolation_mode,
        ro_paths,
    )?;

    let (stdout, stderr) =
        run_bounded_output_sandboxed(cmd, default_metadata_timeout(), None, None, Some(&spec))
            .await
            .map_err(|e| {
                let msg = e.to_string();
                anyhow::anyhow!("gallery-dl failed: {msg}")
            })?;

    if stdout.trim().is_empty() && !stderr.trim().is_empty() {
        bail!("gallery-dl error: {}", stderr.trim());
    }

    parse_gallerydl_dump_json(&stdout, fallback_shortcode, "Instagram Media")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mixed_carousel_preserving_order_and_skipping_preview_thumbnails() {
        let json = r#"[
            [2, {"post_shortcode": "Mix123", "username": "creator", "description": "Carousel sample", "count": 4}],
            [3, "https://cdn.example/s1.jpg", {"media_id": "101", "extension": "jpg", "filesize": 120000}],
            [3, "https://cdn.example/s2.mp4", {"media_id": "102", "extension": "mp4", "display_url": "https://cdn.example/s2_thumb.jpg", "filesize": 450000, "_http_headers": {"Referer": "https://www.instagram.com/", "Cookie": "secret=dropme"}}],
            [3, "https://cdn.example/s2_thumb.jpg", {"media_id": "102p", "extension": "jpg"}],
            [3, "https://cdn.example/s3.png", {"media_id": "103", "extension": "png", "filesize": 98000}],
            [3, "https://cdn.example/s4.mp4", {"media_id": "104", "extension": "mp4", "filesize": 510000}]
        ]"#;

        let post = parse_gallerydl_dump_json(json, "Mix123", "Fallback").unwrap();
        assert_eq!(post.shortcode, "Mix123");
        assert_eq!(post.author.as_deref(), Some("creator"));
        assert_eq!(post.items.len(), 4);
        assert_eq!(post.items[0].filename, "ig_Mix123_00001.jpg");
        assert_eq!(post.items[0].kind, "photo");
        assert_eq!(post.items[1].filename, "ig_Mix123_00002.mp4");
        assert_eq!(post.items[1].kind, "video");
        // Cookie header must NEVER be propagated into item HTTP headers
        assert_eq!(
            post.items[1].http_headers,
            vec![("Referer".into(), "https://www.instagram.com/".into())]
        );
        assert_eq!(post.items[2].filename, "ig_Mix123_00003.png");
        assert_eq!(post.items[3].filename, "ig_Mix123_00004.mp4");
    }

    #[test]
    fn rejects_incomplete_carousel_and_classifies_instagram_errors() {
        let incomplete = r#"[
            [2, {"post_shortcode": "Inc1", "count": 5}],
            [3, "https://cdn.example/1.jpg", {"media_id": "1", "extension": "jpg"}],
            [-1, {"error": "HttpError", "message": "429 Too Many Requests"}]
        ]"#;
        let err = parse_gallerydl_dump_json(incomplete, "Inc1", "Fallback")
            .unwrap_err()
            .to_string();
        assert!(err.contains("Incomplete extraction"));
        assert!(err.contains("429 Too Many Requests"));

        assert_eq!(
            classify_instagram_error("HTTP redirect to login page (/accounts/login/)"),
            InstagramFailureKind::AuthenticationRequired
        );
        assert_eq!(
            classify_instagram_error(
                "HttpError: '401 Unauthorized' for 'https://www.instagram.com/api/v1/media/4047612691783142175/info/'"
            ),
            InstagramFailureKind::AuthenticationRequired
        );
        assert_eq!(
            classify_instagram_error("HTTP 429 Too Many Requests"),
            InstagramFailureKind::RateLimited
        );
        assert_eq!(
            classify_instagram_error("This account is private"),
            InstagramFailureKind::PrivateContentDenied
        );
        assert_eq!(
            classify_instagram_error("HTTP 404 Not Found (post deleted)"),
            InstagramFailureKind::ContentUnavailable
        );
        assert_eq!(
            classify_instagram_error("Redirect to /challenge/ session expired"),
            InstagramFailureKind::SessionExpired
        );
        assert!(!InstagramFailureKind::RateLimited.should_retry_with_auth());
        assert!(!InstagramFailureKind::NetworkFailure.should_retry_with_auth());
        assert!(InstagramFailureKind::AuthenticationRequired.should_retry_with_auth());

        let guest_msg = InstagramFailureKind::AuthenticationRequired.format_user_error(
            "HttpError: '401 Unauthorized' for 'https://www.instagram.com/api/v1/media/4048405140587280773/info/'",
            false,
        );
        assert!(guest_msg.contains("This can also occur with public posts"));
        assert!(guest_msg.contains("Settings -> Instagram Auth"));
        assert!(!guest_msg.contains("HttpError"));
        assert!(!guest_msg.contains("/api/v1/media/"));

        let expired_msg = InstagramFailureKind::AuthenticationRequired
            .format_user_error("401 Unauthorized", true);
        assert!(expired_msg.contains("expired or invalid session"));
        assert!(expired_msg.contains("Settings -> Instagram Auth"));
    }

    #[test]
    fn validates_netscape_instagram_cookies_and_rejects_missing_sessionid() {
        let good = "# Netscape HTTP Cookie File\n.instagram.com\tTRUE\t/\tTRUE\t1893456000\tsessionid\tabc123token\n";
        assert_eq!(validate_instagram_cookie_str(good).unwrap(), 1);

        let missing_session =
            "# Netscape HTTP Cookie File\n.instagram.com\tTRUE\t/\tTRUE\t1893456000\tcsrftoken\tzzz\n";
        assert!(validate_instagram_cookie_str(missing_session).is_err());

        let wrong_domain =
            "# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t1893456000\tsessionid\tabc123\n";
        assert!(validate_instagram_cookie_str(wrong_domain).is_err());
    }
}
