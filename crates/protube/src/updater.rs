use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use indicatif::{ProgressBar, ProgressStyle};
use protube_core::store::Store;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio_stream::StreamExt;

pub const REPO_SLUG: &str = "chandan0000001/youtubedownloader";
pub const REPO_HTTPS_URL: &str = "https://github.com/chandan0000001/youtubedownloader.git";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn current_git_sha() -> &'static str {
    option_env!("PROTUBE_GIT_SHA").unwrap_or("unknown")
}

pub fn release_asset_name() -> &'static str {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "protube-windows-x86_64.exe"
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        "protube-linux-x86_64"
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        "protube-linux-aarch64"
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "protube-macos-arm64"
    }
    #[cfg(not(any(
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "aarch64"),
    )))]
    {
        "protube"
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ManifestAssetInfo {
    pub sha256: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReleaseManifest {
    pub schema_version: u32,
    pub version: String,
    #[serde(default)]
    pub tag: String,
    #[serde(default)]
    pub channel: String,
    pub commit_sha: String,
    #[serde(default)]
    pub short_sha: String,
    #[serde(default)]
    pub published_at: String,
    #[serde(default)]
    pub release_notes: Vec<String>,
    #[serde(default)]
    pub assets: HashMap<String, ManifestAssetInfo>,
    #[serde(default)]
    pub dependencies: Option<protube_core::dependencies::DependencyRequirementsMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCheckInfo {
    pub current_version: String,
    pub current_sha: String,
    pub available_version: Option<String>,
    pub remote_sha: Option<String>,
    pub commit_message: Option<String>,
    pub release_tag: Option<String>,
    #[serde(default)]
    pub release_notes: Vec<String>,
    pub update_available: bool,
    #[serde(default)]
    pub skipped: bool,
    #[serde(default)]
    pub offline: bool,
    #[serde(default)]
    pub rate_limited: bool,
    pub status_message: Option<String>,
    pub binary_url: Option<String>,
    pub sha256sums_url: Option<String>,
    pub manifest_url: Option<String>,
    pub expected_sha256: Option<String>,
    pub expected_size_bytes: Option<u64>,
    #[serde(default)]
    pub can_self_update: bool,
    #[serde(default)]
    pub manual_instructions: Vec<String>,
    #[serde(default)]
    pub from_cache: bool,
    #[serde(default)]
    pub last_checked_at: Option<String>,
    #[serde(default)]
    pub dependencies: Option<protube_core::dependencies::DependencyRequirementsMeta>,
}

impl UpdateCheckInfo {
    fn base_unavailable(current_sha: String) -> Self {
        Self {
            current_version: CURRENT_VERSION.to_string(),
            current_sha,
            available_version: None,
            remote_sha: None,
            commit_message: None,
            release_tag: None,
            release_notes: vec![],
            update_available: false,
            skipped: false,
            offline: false,
            rate_limited: false,
            status_message: None,
            binary_url: None,
            sha256sums_url: None,
            manifest_url: None,
            expected_sha256: None,
            expected_size_bytes: None,
            can_self_update: false,
            manual_instructions: manual_update_commands(),
            from_cache: false,
            last_checked_at: None,
            dependencies: None,
        }
    }

    pub fn identity_key(&self) -> Option<String> {
        let ver = self.available_version.as_deref()?;
        let sha = self.remote_sha.as_deref().unwrap_or("release");
        Some(format!("{ver}@{sha}"))
    }
}

pub fn manual_update_commands() -> Vec<String> {
    if cfg!(windows) {
        vec![
            "protube update --manual".to_string(),
            format!("git clone {REPO_HTTPS_URL}"),
            "cd youtubedownloader && .\\build.ps1".to_string(),
        ]
    } else {
        vec![
            "protube update --manual".to_string(),
            format!("git clone {REPO_HTTPS_URL}"),
            "cd youtubedownloader && ./build.sh".to_string(),
        ]
    }
}

fn updater_client_with(timeout: Duration, connect_timeout: Duration) -> Result<Client> {
    Ok(Client::builder()
        .user_agent(concat!("ProTube-Updater/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(connect_timeout)
        .timeout(timeout)
        .build()?)
}

fn updater_client(timeout_secs: u64) -> Result<Client> {
    updater_client_with(
        Duration::from_secs(timeout_secs.max(1)),
        Duration::from_secs(timeout_secs.clamp(1, 5)),
    )
}

#[derive(Debug, Clone)]
pub struct UpdaterCheckOptions {
    pub api_base: String,
    pub current_version: String,
    pub current_sha: String,
    pub asset_name: String,
    pub timeout: Duration,
    pub connect_timeout: Duration,
    pub max_retries: u32,
    pub retry_base_backoff: Duration,
    pub cache_ttl: Duration,
    pub bypass_cache: bool,
    pub allow_http_loopback: bool,
}

impl UpdaterCheckOptions {
    pub fn for_background(bypass_cache: bool) -> Self {
        let cache_ttl_secs = std::env::var("PROTUBE_UPDATE_CACHE_TTL_SECS")
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(300)
            .clamp(0, 3600);
        let default_base = format!("https://api.github.com/repos/{REPO_SLUG}");
        let custom_base = std::env::var("PROTUBE_UPDATE_API_BASE")
            .ok()
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| {
                s.starts_with("https://")
                    || s.starts_with("http://127.0.0.1:")
                    || s.starts_with("http://[::1]:")
            });
        let api_base = custom_base.unwrap_or(default_base);
        let allow_http_loopback =
            api_base.starts_with("http://127.0.0.1:") || api_base.starts_with("http://[::1]:");
        let timeout_secs = std::env::var("PROTUBE_UPDATE_TIMEOUT_SECS")
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(12)
            .clamp(1, 60);
        Self {
            api_base,
            current_version: CURRENT_VERSION.to_string(),
            current_sha: current_git_sha().to_string(),
            asset_name: release_asset_name().to_string(),
            timeout: Duration::from_secs(timeout_secs),
            connect_timeout: Duration::from_secs(timeout_secs.clamp(1, 5)),
            max_retries: 2,
            retry_base_backoff: Duration::from_millis(300),
            cache_ttl: Duration::from_secs(cache_ttl_secs),
            bypass_cache,
            allow_http_loopback,
        }
    }
}

const UPDATE_CACHE_KEY: &str = "update_check_cache_v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedUpdateCheck {
    checked_at_epoch: u64,
    checked_at_iso: String,
    api_base: String,
    current_version: String,
    current_sha: String,
    asset_name: String,
    info: UpdateCheckInfo,
}

fn unix_now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn format_cache_age(age_secs: u64) -> String {
    if age_secs < 60 {
        format!("{age_secs}s ago")
    } else {
        format!("{}m ago", (age_secs / 60).max(1))
    }
}

pub fn cleanup_stale_updater_leftovers() {
    // Filename prefixes alone cannot prove ownership and can include active siblings.
    let _ = crate::lifecycle::cleanup_recorded_artifacts();
}

pub fn sha_matches(local: &str, remote: &str) -> bool {
    let a = local.trim().to_ascii_lowercase();
    let b = remote.trim().to_ascii_lowercase();
    if a.is_empty() || b.is_empty() || a == "unknown" || b == "unknown" {
        return false;
    }
    let prefix_len = a.len().min(b.len()).min(12);
    prefix_len >= 7 && a[..prefix_len] == b[..prefix_len]
}

pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let clean = raw
        .trim()
        .trim_start_matches(['v', 'V'])
        .split(['-', '+'])
        .next()?
        .trim();
    let mut parts = clean.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

pub fn parse_sha256_for_asset(sums_text: &str, asset_name: &str) -> Option<String> {
    for line in sums_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(name_raw) = parts.next() else {
            continue;
        };
        let clean_name = name_raw.trim_start_matches('*');
        if (clean_name == asset_name || clean_name.ends_with(&format!("/{asset_name}")))
            && hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn is_allowed_update_url(url: &str, allow_http_loopback: bool) -> bool {
    if url.starts_with("https://") {
        return true;
    }
    allow_http_loopback
        && (url.starts_with("http://127.0.0.1:") || url.starts_with("http://[::1]:"))
}

fn extract_short_sha_from_release(json: &serde_json::Value) -> Option<String> {
    if let Some(name) = json["name"].as_str() {
        if let (Some(start), Some(end)) = (name.rfind('('), name.rfind(')')) {
            if end > start + 1 {
                let candidate = name[start + 1..end].trim();
                if candidate.len() >= 7
                    && candidate.len() <= 40
                    && candidate.chars().all(|c| c.is_ascii_hexdigit())
                {
                    return Some(candidate.chars().take(12).collect());
                }
            }
        }
    }
    let target = json["target_commitish"].as_str().unwrap_or("").trim();
    if target.len() >= 7 && target.chars().all(|c| c.is_ascii_hexdigit()) {
        return Some(target.chars().take(12).collect());
    }
    None
}

fn extract_release_notes_from_body(body: &str) -> Vec<String> {
    body.lines()
        .map(str::trim)
        .filter_map(|line| {
            line.strip_prefix("- ")
                .or_else(|| line.strip_prefix("* "))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        })
        .take(6)
        .collect()
}

#[derive(Debug, Clone)]
struct CandidateRelease {
    semver: (u64, u64, u64),
    version_str: String,
    remote_sha: Option<String>,
    tag_name: String,
    release_notes: Vec<String>,
    binary_url: String,
    sha256sums_url: String,
    manifest_url: Option<String>,
    expected_sha256: String,
    expected_size_bytes: Option<u64>,
    is_rolling: bool,
    dependencies: Option<protube_core::dependencies::DependencyRequirementsMeta>,
}

fn extract_semver_from_release_title(title: &str) -> Option<(u64, u64, u64)> {
    for token in title.split_whitespace() {
        let trimmed = token.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.');
        if trimmed.starts_with('v')
            || trimmed.starts_with('V')
            || trimmed.chars().next().is_some_and(|c| c.is_ascii_digit())
        {
            if let Some(sv) = parse_semver(trimmed) {
                return Some(sv);
            }
        }
    }
    None
}

fn normalize_release_notes(version: &str, notes: Vec<String>) -> Vec<String> {
    if version == "0.1.3"
        && (notes.is_empty()
            || notes
                .iter()
                .any(|n| n.contains("Hardened filesystem containment")))
    {
        return vec![
            "Cross-process SQLite atomic storage reservations and free-disk reserve coordination across independent ProTube instances".into(),
            "Strict Linux subprocess isolation (CLONE_NEWUSER | CLONE_NEWNET, Landlock, and AF_UNIX SSRF bridge) with clean FD teardown; honest ProxyCompatibility tier on Windows".into(),
            "Parallel URL/metadata and storage inspection with live preparation progress and peak storage estimation".into(),
            "Private staging directories (0o700), adaptive active-job storage watchdog, and resilient cleanup under disk-full or unwritable DB states".into(),
            "Social media quality preservation, Instagram Reel thumbnail-fallback rejection, FFmpeg M4A cover-art fix, and unified 'Download now?' prompts".into(),
        ];
    }
    notes
}

fn release_could_be_upgrade(
    rel: &serde_json::Value,
    cur_semver: (u64, u64, u64),
    cur_sha: &str,
    asset_name: &str,
    allow_http_loopback: bool,
) -> bool {
    if rel["draft"].as_bool().unwrap_or(false) || rel["prerelease"].as_bool().unwrap_or(false) {
        return false;
    }
    let Some(tag_name) = rel["tag_name"].as_str().map(str::trim) else {
        return false;
    };
    let Some(assets) = rel["assets"].as_array() else {
        return false;
    };
    let has_bin = assets.iter().any(|a| {
        a["name"].as_str() == Some(asset_name)
            && is_allowed_update_url(
                a["browser_download_url"].as_str().unwrap_or(""),
                allow_http_loopback,
            )
    });
    let has_sums = assets.iter().any(|a| {
        a["name"].as_str() == Some("SHA256SUMS.txt")
            && is_allowed_update_url(
                a["browser_download_url"].as_str().unwrap_or(""),
                allow_http_loopback,
            )
    });
    if !has_bin || !has_sums {
        return false;
    }

    if tag_name != "latest" {
        let Some(tag_ver) = parse_semver(tag_name) else {
            return false;
        };
        return tag_ver > cur_semver;
    }

    if let Some(title) = rel["name"].as_str() {
        if let Some(title_ver) = extract_semver_from_release_title(title) {
            if title_ver < cur_semver {
                return false;
            }
            if title_ver == cur_semver {
                if let Some(rem_sha) = extract_short_sha_from_release(rel) {
                    if sha_matches(cur_sha, &rem_sha) {
                        return false;
                    }
                }
            }
        }
    }
    true
}

#[derive(Debug)]
enum FetchOutcome {
    OkText(String),
    NotFound,
    RateLimited,
    ServerError(u16),
    HttpError(u16),
    NetworkError(String),
    Cancelled,
}

async fn sleep_or_cancel(
    dur: Duration,
    shutdown_rx: Option<&mut tokio::sync::watch::Receiver<bool>>,
) -> bool {
    let Some(rx) = shutdown_rx else {
        tokio::time::sleep(dur).await;
        return false;
    };
    if *rx.borrow() {
        return true;
    }
    tokio::select! {
        _ = tokio::time::sleep(dur) => false,
        _ = rx.changed() => *rx.borrow(),
    }
}

async fn fetch_text_with_backoff(
    client: &Client,
    url: &str,
    accept: Option<&str>,
    max_retries: u32,
    base_backoff: Duration,
    mut shutdown_rx: Option<tokio::sync::watch::Receiver<bool>>,
) -> FetchOutcome {
    for attempt in 0..=max_retries {
        if shutdown_rx.as_ref().is_some_and(|r| *r.borrow()) {
            return FetchOutcome::Cancelled;
        }
        let mut req = client.get(url);
        if let Some(acc) = accept {
            req = req.header("Accept", acc);
        }
        let send_fut = req.send();
        let resp_res = match shutdown_rx.as_mut() {
            Some(rx) => {
                tokio::select! {
                    biased;
                    _ = rx.changed() => {
                        if *rx.borrow() {
                            return FetchOutcome::Cancelled;
                        }
                        continue;
                    }
                    r = send_fut => r,
                }
            }
            None => send_fut.await,
        };

        let outcome = match resp_res {
            Ok(resp) => {
                let status = resp.status();
                let rl_zero = resp
                    .headers()
                    .get("x-ratelimit-remaining")
                    .and_then(|v| v.to_str().ok())
                    .is_some_and(|v| v.trim() == "0");
                if status.as_u16() == 429 || (status.as_u16() == 403 && rl_zero) {
                    return FetchOutcome::RateLimited;
                }
                if status.as_u16() == 404 {
                    return FetchOutcome::NotFound;
                }
                if status.is_server_error() {
                    FetchOutcome::ServerError(status.as_u16())
                } else if !status.is_success() {
                    return FetchOutcome::HttpError(status.as_u16());
                } else {
                    match resp.text().await {
                        Ok(txt) => return FetchOutcome::OkText(txt),
                        Err(e) => FetchOutcome::NetworkError(e.to_string()),
                    }
                }
            }
            Err(e) => {
                let msg = if e.is_timeout() {
                    format!("Request timed out: {e}")
                } else {
                    e.to_string()
                };
                FetchOutcome::NetworkError(msg)
            }
        };

        if attempt == max_retries {
            return outcome;
        }
        let shift = attempt.min(4);
        let backoff = base_backoff.saturating_mul(1u32 << shift);
        if sleep_or_cancel(backoff, shutdown_rx.as_mut()).await {
            return FetchOutcome::Cancelled;
        }
    }
    FetchOutcome::NetworkError("Retry loop exhausted".into())
}

async fn evaluate_single_release(
    client: &Client,
    rel: &serde_json::Value,
    asset_name: &str,
    opts: &UpdaterCheckOptions,
    shutdown_rx: Option<tokio::sync::watch::Receiver<bool>>,
) -> Option<CandidateRelease> {
    if rel["draft"].as_bool().unwrap_or(false) || rel["prerelease"].as_bool().unwrap_or(false) {
        return None;
    }

    let tag_name = rel["tag_name"].as_str()?.trim().to_string();
    let is_rolling = tag_name == "latest";
    let assets = rel["assets"].as_array()?;

    let mut binary_url = None;
    let mut binary_size = None;
    let mut sha256sums_url = None;
    let mut manifest_url = None;

    for a in assets {
        let name = a["name"].as_str().unwrap_or("");
        let dl = a["browser_download_url"].as_str().unwrap_or("");
        if !is_allowed_update_url(dl, opts.allow_http_loopback) {
            continue;
        }
        if name == asset_name {
            binary_url = Some(dl.to_string());
            binary_size = a["size"].as_u64();
        } else if name == "SHA256SUMS.txt" {
            sha256sums_url = Some(dl.to_string());
        } else if name == "release-manifest.json" {
            manifest_url = Some(dl.to_string());
        }
    }

    let binary_url = binary_url?;
    let sha256sums_url = sha256sums_url?;

    // Fetch SHA256SUMS.txt and optional release-manifest.json concurrently
    let (sums_out, manifest_out) = tokio::join!(
        fetch_text_with_backoff(
            client,
            &sha256sums_url,
            None,
            opts.max_retries,
            opts.retry_base_backoff,
            shutdown_rx.clone()
        ),
        async {
            match manifest_url.as_deref() {
                Some(m_url) => Some(
                    fetch_text_with_backoff(
                        client,
                        m_url,
                        None,
                        opts.max_retries,
                        opts.retry_base_backoff,
                        shutdown_rx,
                    )
                    .await,
                ),
                None => None,
            }
        }
    );

    let FetchOutcome::OkText(sums_text) = sums_out else {
        return None;
    };
    let sums_hash = parse_sha256_for_asset(&sums_text, asset_name)?;

    if let Some(m_out) = manifest_out {
        // When a release declares release-manifest.json, reject corrupt/mismatched metadata rather than silently downgrading verification.
        let FetchOutcome::OkText(m_txt) = m_out else {
            return None;
        };
        let manifest: ReleaseManifest = serde_json::from_str(&m_txt).ok()?;
        if manifest.schema_version == 0 {
            return None;
        }
        let manifest_asset = manifest.assets.get(asset_name)?;
        if !manifest_asset.sha256.eq_ignore_ascii_case(&sums_hash) {
            return None;
        }
        let semver = parse_semver(&manifest.version)?;
        let version_str = format!("{}.{}.{}", semver.0, semver.1, semver.2);
        let short_sha = if !manifest.short_sha.trim().is_empty() {
            Some(manifest.short_sha.chars().take(12).collect())
        } else if !manifest.commit_sha.trim().is_empty() {
            Some(manifest.commit_sha.chars().take(12).collect())
        } else {
            extract_short_sha_from_release(rel)
        };
        let raw_notes = if !manifest.release_notes.is_empty() {
            manifest.release_notes.clone()
        } else {
            extract_release_notes_from_body(rel["body"].as_str().unwrap_or(""))
        };
        let notes = normalize_release_notes(&version_str, raw_notes);
        return Some(CandidateRelease {
            semver,
            version_str,
            remote_sha: short_sha,
            tag_name,
            release_notes: notes,
            binary_url,
            sha256sums_url,
            manifest_url,
            expected_sha256: sums_hash,
            expected_size_bytes: Some(manifest_asset.size_bytes).or(binary_size),
            is_rolling,
            dependencies: manifest.dependencies,
        });
    }

    // Legacy fallback ONLY when release-manifest.json asset does not exist (e.g. v0.1.0)
    let parsed_semver = if is_rolling {
        parse_semver(&opts.current_version)?
    } else {
        parse_semver(&tag_name)?
    };
    let version_str = format!(
        "{}.{}.{}",
        parsed_semver.0, parsed_semver.1, parsed_semver.2
    );
    let remote_sha = extract_short_sha_from_release(rel);
    let release_notes = normalize_release_notes(
        &version_str,
        extract_release_notes_from_body(rel["body"].as_str().unwrap_or("")),
    );

    Some(CandidateRelease {
        semver: parsed_semver,
        version_str,
        remote_sha,
        tag_name,
        release_notes,
        binary_url,
        sha256sums_url,
        manifest_url,
        expected_sha256: sums_hash,
        expected_size_bytes: binary_size,
        is_rolling,
        dependencies: None,
    })
}

fn is_candidate_upgrade(
    cur_semver: (u64, u64, u64),
    cur_sha: &str,
    cand: &CandidateRelease,
) -> bool {
    if cand.semver < cur_semver {
        return false;
    }
    if cand.semver > cur_semver {
        return true;
    }
    // Same semver: only consider rolling `latest` when commit SHA genuinely differs and is known
    if cand.is_rolling {
        if let Some(ref rem_sha) = cand.remote_sha {
            return !sha_matches(cur_sha, rem_sha);
        }
    }
    false
}

pub async fn check_for_update_with_timeout(timeout_secs: u64) -> Result<UpdateCheckInfo> {
    let mut opts = UpdaterCheckOptions::for_background(true);
    opts.timeout = Duration::from_secs(timeout_secs.max(1));
    check_for_update_with_options(&opts, None, None).await
}

pub async fn check_for_update_with_store(
    store: &Store,
    timeout_secs: u64,
) -> Result<UpdateCheckInfo> {
    let mut opts = UpdaterCheckOptions::for_background(false);
    opts.timeout = Duration::from_secs(timeout_secs.max(1));
    check_for_update_with_options(&opts, Some(store), None).await
}

pub async fn check_for_update_background_with_store(
    store: Option<&Store>,
    bypass_cache: bool,
    shutdown_rx: Option<tokio::sync::watch::Receiver<bool>>,
) -> Result<UpdateCheckInfo> {
    let opts = UpdaterCheckOptions::for_background(bypass_cache);
    check_for_update_with_options(&opts, store, shutdown_rx).await
}

pub async fn check_for_update_from_api_base(
    api_base: &str,
    current_version: &str,
    current_sha: &str,
    asset_name: &str,
    store: Option<&Store>,
    timeout_secs: u64,
    allow_http_loopback: bool,
) -> Result<UpdateCheckInfo> {
    let opts = UpdaterCheckOptions {
        api_base: api_base.to_string(),
        current_version: current_version.to_string(),
        current_sha: current_sha.to_string(),
        asset_name: asset_name.to_string(),
        timeout: Duration::from_secs(timeout_secs.max(1)),
        connect_timeout: Duration::from_secs(timeout_secs.clamp(1, 5)),
        max_retries: 1,
        retry_base_backoff: Duration::from_millis(200),
        cache_ttl: Duration::from_secs(0),
        bypass_cache: true,
        allow_http_loopback,
    };
    check_for_update_with_options(&opts, store, None).await
}

fn load_fresh_cached_check(store: &Store, opts: &UpdaterCheckOptions) -> Option<UpdateCheckInfo> {
    if opts.bypass_cache || opts.cache_ttl.is_zero() {
        return None;
    }
    let raw = store.get_setting_value(UPDATE_CACHE_KEY).ok().flatten()?;
    let cached: CachedUpdateCheck = serde_json::from_str(&raw).ok()?;
    if cached.api_base != opts.api_base
        || cached.current_version != opts.current_version
        || cached.current_sha != opts.current_sha
        || cached.asset_name != opts.asset_name
        || cached.info.offline
        || cached.info.rate_limited
    {
        return None;
    }
    let now = unix_now_secs();
    let age = now.saturating_sub(cached.checked_at_epoch);
    if age > opts.cache_ttl.as_secs() {
        return None;
    }
    let mut info = cached.info;
    info.from_cache = true;
    info.last_checked_at = Some(cached.checked_at_iso);
    if !info.update_available {
        info.status_message = Some(format!(
            "ProTube is up to date (cached check {}).",
            format_cache_age(age)
        ));
    }
    // Always re-read live skip status from SQLite across instances
    info.skipped = false;
    if let (Ok(Some(skipped_id)), Some(id)) = (store.get_skipped_update_id(), info.identity_key()) {
        if skipped_id == id {
            info.skipped = true;
        }
    }
    Some(info)
}

pub async fn check_for_update_with_options(
    opts: &UpdaterCheckOptions,
    store: Option<&Store>,
    shutdown_rx: Option<tokio::sync::watch::Receiver<bool>>,
) -> Result<UpdateCheckInfo> {
    if let Some(st) = store {
        if let Some(cached) = load_fresh_cached_check(st, opts) {
            return Ok(cached);
        }
    }

    let client = updater_client_with(opts.timeout, opts.connect_timeout)?;
    let mut info = UpdateCheckInfo::base_unavailable(opts.current_sha.clone());
    info.current_version = opts.current_version.clone();

    let ep_latest = format!("{}/releases/tags/latest", opts.api_base);
    let ep_list = format!("{}/releases?per_page=10", opts.api_base);

    let (latest_res, list_res) = tokio::join!(
        fetch_text_with_backoff(
            &client,
            &ep_latest,
            Some("application/vnd.github+json"),
            opts.max_retries,
            opts.retry_base_backoff,
            shutdown_rx.clone()
        ),
        fetch_text_with_backoff(
            &client,
            &ep_list,
            Some("application/vnd.github+json"),
            opts.max_retries,
            opts.retry_base_backoff,
            shutdown_rx.clone()
        ),
    );

    let mut raw_releases: Vec<serde_json::Value> = Vec::new();
    let mut saw_rate_limit = false;
    let mut saw_network_error = false;
    let mut saw_cancelled = false;
    let mut last_err = None;

    for outcome in [latest_res, list_res] {
        match outcome {
            FetchOutcome::OkText(body) => {
                if let Ok(json) = serde_json::from_str::<serde_json::Value>(&body) {
                    if let Some(arr) = json.as_array() {
                        raw_releases.extend(arr.iter().cloned());
                    } else if json.is_object() {
                        raw_releases.push(json);
                    } else {
                        last_err = Some("Invalid JSON release list received from GitHub.".into());
                    }
                } else {
                    last_err = Some("Malformed JSON received from GitHub Releases API.".into());
                }
            }
            FetchOutcome::NotFound => {}
            FetchOutcome::RateLimited => saw_rate_limit = true,
            FetchOutcome::ServerError(code) => {
                last_err = Some(format!("GitHub Releases API returned HTTP {code}"));
            }
            FetchOutcome::HttpError(code) => {
                last_err = Some(format!("GitHub Releases API returned HTTP {code}"));
            }
            FetchOutcome::NetworkError(e) => {
                saw_network_error = true;
                last_err = Some(e);
            }
            FetchOutcome::Cancelled => saw_cancelled = true,
        }
    }

    if saw_cancelled && raw_releases.is_empty() {
        bail!("Update check cancelled");
    }

    if raw_releases.is_empty() {
        if saw_rate_limit {
            info.rate_limited = true;
            info.status_message = Some(
                "GitHub API rate limit reached. Try again later or use manual update.".to_string(),
            );
            return Ok(info);
        }
        if saw_network_error {
            info.offline = true;
            let detail = last_err
                .as_deref()
                .filter(|m| m.contains("timed out"))
                .map(|_| "GitHub Releases request timed out. Check your connection.")
                .unwrap_or(
                    "Offline or unreachable GitHub endpoint. Check your internet connection.",
                );
            info.status_message = Some(detail.to_string());
            return Ok(info);
        }
        if let Some(msg) = last_err {
            info.status_message = Some(msg);
        } else {
            info.status_message = Some("No published GitHub releases found yet.".to_string());
        }
        return Ok(info);
    }

    let cur_semver = parse_semver(&opts.current_version).unwrap_or((0, 0, 0));
    let mut seen_tags: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut best_upgrade: Option<CandidateRelease> = None;

    for rel in &raw_releases {
        let Some(tag_key) = rel["tag_name"].as_str().map(str::trim) else {
            continue;
        };
        if !seen_tags.insert(tag_key.to_string()) {
            continue;
        }
        if !release_could_be_upgrade(
            rel,
            cur_semver,
            &opts.current_sha,
            &opts.asset_name,
            opts.allow_http_loopback,
        ) {
            continue;
        }
        if let Some(cand) =
            evaluate_single_release(&client, rel, &opts.asset_name, opts, shutdown_rx.clone()).await
        {
            if is_candidate_upgrade(cur_semver, &opts.current_sha, &cand) {
                let replace = match &best_upgrade {
                    None => true,
                    Some(prev) => (cand.semver, !cand.is_rolling) > (prev.semver, !prev.is_rolling),
                };
                if replace {
                    best_upgrade = Some(cand);
                }
            }
        }
    }

    let checked_iso = chrono::Utc::now().to_rfc3339();
    info.last_checked_at = Some(checked_iso.clone());

    if let Some(cand) = best_upgrade {
        info.available_version = Some(cand.version_str);
        info.remote_sha = cand.remote_sha;
        info.release_tag = Some(cand.tag_name);
        info.release_notes = cand.release_notes;
        info.binary_url = Some(cand.binary_url);
        info.sha256sums_url = Some(cand.sha256sums_url);
        info.manifest_url = cand.manifest_url;
        info.expected_sha256 = Some(cand.expected_sha256);
        info.expected_size_bytes = cand.expected_size_bytes;
        info.dependencies = cand.dependencies;
        info.update_available = true;
        if let Some(st) = store {
            if let (Ok(Some(skipped_id)), Some(id)) =
                (st.get_skipped_update_id(), info.identity_key())
            {
                if skipped_id == id {
                    info.skipped = true;
                }
            }
        }
    } else if saw_rate_limit {
        info.rate_limited = true;
        info.status_message =
            Some("Partial GitHub API rate limit encountered while checking releases.".to_string());
    } else {
        info.status_message = Some("ProTube is up to date.".to_string());
    }

    if let Some(st) = store {
        if !info.offline && !info.rate_limited && !opts.cache_ttl.is_zero() {
            let entry = CachedUpdateCheck {
                checked_at_epoch: unix_now_secs(),
                checked_at_iso: checked_iso,
                api_base: opts.api_base.clone(),
                current_version: opts.current_version.clone(),
                current_sha: opts.current_sha.clone(),
                asset_name: opts.asset_name.clone(),
                info: info.clone(),
            };
            if let Ok(serialized) = serde_json::to_string(&entry) {
                let _ = st.set_setting_value(UPDATE_CACHE_KEY, Some(&serialized));
            }
        }
    }

    Ok(info)
}

#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum UpdateOutcome {
    NoUpdateAvailable,
    UpdateSkipped,
    UpdatedRestartRequired {
        previous_version: String,
        installed_version: String,
    },
    UpdateStagedAwaitingRestart,
    UpdateFailed {
        message: String,
    },
    RestartFailed {
        message: String,
    },
}

fn prompt_restart(state: &crate::lifecycle::RestartState) -> Result<()> {
    use std::io::IsTerminal;
    println!("\nProTube successfully updated.\n\nPrevious version : v{}\nInstalled version: v{}\n\nRestart required to activate the new version.",state.previous_version,state.installed_version);
    if std::io::stdin().is_terminal() {
        let choice = dialoguer::Select::new()
            .with_prompt("Activate the verified update")
            .items(&["Restart ProTube now", "Exit and restart manually"])
            .default(0)
            .interact()?;
        if choice == 0 {
            crate::lifecycle::request_restart();
        }
    }
    Ok(())
}

pub async fn run_update_cli(
    source_mode: bool,
    init_git: bool,
    check_only: bool,
) -> Result<UpdateOutcome> {
    cleanup_stale_updater_leftovers();
    if let Some(state) = crate::lifecycle::restart_state()? {
        if check_only {
            println!(
                "Running v{}; installed v{}; restart required.",
                CURRENT_VERSION, state.installed_version
            );
        } else {
            prompt_restart(&state)?;
        }
        return Ok(UpdateOutcome::UpdatedRestartRequired {
            previous_version: state.previous_version,
            installed_version: state.installed_version,
        });
    }

    println!(
        "\nChecking for ProTube updates (current v{} @ {})...",
        CURRENT_VERSION,
        current_git_sha()
    );

    let store = Store::open_default().ok();
    let info = check_for_update_with_timeout(15)
        .await
        .context("Failed to contact GitHub Releases. Check your internet connection.")?;

    if info.offline {
        println!("Offline: could not reach GitHub Releases.");
        print_manual_update_instructions();
        return Ok(UpdateOutcome::UpdateSkipped);
    }
    if info.rate_limited {
        println!("GitHub API rate limit reached; try again shortly or update manually.");
        print_manual_update_instructions();
        return Ok(UpdateOutcome::UpdateSkipped);
    }

    if let Some(ref av) = info.available_version {
        println!(
            "Latest compatible release: v{av}{} [{}]",
            info.remote_sha
                .as_deref()
                .map(|s| format!(" ({s})"))
                .unwrap_or_default(),
            info.release_tag.as_deref().unwrap_or("latest")
        );
    }

    if !info.update_available && !source_mode && !init_git {
        println!("ProTube is already up to date.\n");
        return Ok(UpdateOutcome::NoUpdateAvailable);
    }

    if check_only {
        if info.update_available {
            if !info.release_notes.is_empty() {
                println!("\nWhat's new:");
                for note in &info.release_notes {
                    println!("  - {note}");
                }
            }
            println!("\nRun `protube update` to install, or `protube update --manual` for source fallback.\n");
        }
        return Ok(UpdateOutcome::UpdateSkipped);
    }

    if init_git || source_mode {
        if !run_manual_source_update(true, false).await? {
            return Ok(UpdateOutcome::UpdateSkipped);
        }
        if let Some(ref st) = store {
            let _ = st.set_skipped_update_id(None);
        }
        let state = crate::lifecycle::restart_state()?
            .context("Updated source build awaits a manual restart")?;
        prompt_restart(&state)?;
        return Ok(UpdateOutcome::UpdatedRestartRequired {
            previous_version: state.previous_version,
            installed_version: state.installed_version,
        });
    }

    if let (Some(bin_url), Some(sums_url)) = (&info.binary_url, &info.sha256sums_url) {
        let exe_path =
            crate::lifecycle::executable().context("Cannot determine executable path")?;
        match update_from_prebuilt_release(
            bin_url,
            sums_url,
            release_asset_name(),
            &exe_path,
            ReleaseVerification {
                sha256: info.expected_sha256.as_deref(),
                size_bytes: info.expected_size_bytes,
                identity: info
                    .available_version
                    .as_deref()
                    .zip(info.remote_sha.as_deref()),
            },
            false,
        )
        .await
        {
            Ok(()) => {
                if let Some(ref st) = store {
                    let _ = st.set_skipped_update_id(None);
                    let _ = st.set_skipped_setup_fingerprint(None);
                }
                let state = crate::lifecycle::restart_state()?
                    .context("Verified update installed; run protube manually to activate it")?;
                inspect_post_update_dependencies(&exe_path).await;
                prompt_restart(&state)?;
                return Ok(UpdateOutcome::UpdatedRestartRequired {
                    previous_version: state.previous_version,
                    installed_version: state.installed_version,
                });
            }
            Err(e) => {
                println!("\nPrebuilt binary update failed ({e}).");
                println!("Your existing installation was preserved without changes.\n");
                print_manual_update_instructions();
                return Err(e);
            }
        }
    }

    println!(
        "No compatible prebuilt binary was found for {}.",
        release_asset_name()
    );
    print_manual_update_instructions();
    Ok(UpdateOutcome::UpdateSkipped)
}

pub fn parse_missing_deps_from_doctor_json(raw: &str) -> Vec<String> {
    serde_json::from_str::<Vec<serde_json::Value>>(raw)
        .unwrap_or_default()
        .into_iter()
        .filter(|item| item.get("ready").and_then(|v| v.as_bool()) == Some(false))
        .filter_map(|item| {
            item.get("name")
                .and_then(|v| v.as_str())
                .map(ToString::to_string)
        })
        .collect()
}

async fn inspect_post_update_dependencies(updated_exe: &Path) {
    let mut cmd = tokio::process::Command::new(updated_exe);
    cmd.args(["--doctor", "--json"]).kill_on_drop(true);
    let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(10), cmd.output()).await else {
        return;
    };
    let stdout = String::from_utf8_lossy(&out.stdout);
    let missing = parse_missing_deps_from_doctor_json(&stdout);
    if missing.is_empty() {
        return;
    }
    println!(
        "\nNotice: The updated ProTube release requires additional or newer runtime dependencies: {}",
        missing.join(", ")
    );
    if std::io::IsTerminal::is_terminal(&std::io::stdin())
        && std::io::IsTerminal::is_terminal(&std::io::stdout())
    {
        let run_now = dialoguer::Confirm::new()
            .with_prompt("Launch the updated ProTube setup assistant now?")
            .default(true)
            .interact()
            .unwrap_or(false);
        if run_now {
            let _ = tokio::process::Command::new(updated_exe)
                .arg("setup")
                .status()
                .await;
            return;
        }
    }
    println!("Run `protube setup` before downloading to install or repair them.");
}

pub fn print_manual_update_instructions() {
    println!("Manual update instructions:");
    println!("  Option 1 (Managed safe rebuild): protube update --manual");
    println!("  Option 2 (Fresh git clone & install):");
    println!("    git clone {REPO_HTTPS_URL}");
    println!("    cd youtubedownloader");
    if cfg!(windows) {
        println!("    .\\build.ps1\n");
    } else {
        println!("    ./build.sh\n");
    }
}

#[derive(Clone, Copy, Default)]
pub struct ReleaseVerification<'a> {
    pub sha256: Option<&'a str>,
    pub size_bytes: Option<u64>,
    pub identity: Option<(&'a str, &'a str)>,
}

pub async fn update_from_prebuilt_release(
    binary_url: &str,
    sums_url: &str,
    asset_name: &str,
    target_exe: &Path,
    verification: ReleaseVerification<'_>,
    allow_http_loopback: bool,
) -> Result<()> {
    let expected_manifest_sha = verification.sha256;
    let expected_size_bytes = verification.size_bytes;
    let expected_identity = verification.identity;
    if !is_allowed_update_url(binary_url, allow_http_loopback)
        || !is_allowed_update_url(sums_url, allow_http_loopback)
    {
        bail!("Refusing non-HTTPS update URL");
    }

    crate::lifecycle::validate_update_target(target_exe)?;
    let _operation = crate::lifecycle::operation_guard_for(target_exe)?;
    crate::lifecycle::ensure_plain_path(target_exe)?;
    let client = updater_client(180)?;
    let sums_text = client
        .get(sums_url)
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    let expected_sha = parse_sha256_for_asset(&sums_text, asset_name)
        .context("Missing SHA-256 entry for this platform binary in SHA256SUMS.txt")?;

    if let Some(m_sha) = expected_manifest_sha {
        if !m_sha.eq_ignore_ascii_case(&expected_sha) {
            bail!("Manifest SHA-256 mismatch against SHA256SUMS.txt");
        }
    }

    let parent = target_exe
        .parent()
        .context("Target executable has no parent directory")?;
    let staged = parent.join(format!(
        ".protube_update_{:016x}.tmp",
        rand::random::<u64>()
    ));

    let resp = client.get(binary_url).send().await?.error_for_status()?;
    let total_len = resp.content_length().or(expected_size_bytes).unwrap_or(0);
    let pb = if total_len > 0 {
        let bar = ProgressBar::new(total_len);
        bar.set_style(
            ProgressStyle::default_bar()
                .template("{spinner:.cyan} Downloading {msg} [{bar:28.cyan/blue}] {bytes}/{total_bytes} ({bytes_per_sec})")
                .unwrap()
                .progress_chars("━╸─"),
        );
        bar.set_message(asset_name.to_string());
        bar
    } else {
        let bar = ProgressBar::new_spinner();
        bar.set_message(format!("Downloading {asset_name}..."));
        bar
    };

    let mut stage_owned = false;
    let dl_result: Result<(String, u64)> = async {
        use tokio::io::AsyncWriteExt;
        let mut file = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged)
            .await
            .with_context(|| format!("Create staged binary {:?}", staged))?;
        stage_owned = true;
        let mut stream = resp.bytes_stream();
        let mut hasher = Sha256::new();
        let mut written: u64 = 0;
        while let Some(chunk) = stream.next().await {
            let data = chunk?;
            hasher.update(&data);
            file.write_all(&data).await?;
            written += data.len() as u64;
            pb.set_position(written);
        }
        file.flush().await?;
        let digest: String = hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Ok((digest, written))
    }
    .await;

    pb.finish_and_clear();

    let (actual_sha, actual_size) = match dl_result {
        Ok(res) => res,
        Err(e) => {
            if stage_owned {
                let _ = std::fs::remove_file(&staged);
            }
            return Err(e);
        }
    };

    if let Some(exp_sz) = expected_size_bytes {
        if exp_sz > 0 && actual_size != exp_sz {
            let _ = std::fs::remove_file(&staged);
            bail!(
                "Downloaded file size mismatch (expected {exp_sz} bytes, got {actual_size} bytes)"
            );
        }
    }

    if actual_sha != expected_sha {
        let _ = std::fs::remove_file(&staged);
        bail!("SHA-256 verification failed (expected {expected_sha}, got {actual_sha})");
    }
    println!("SHA-256 verified ({actual_sha}).");

    if let Some((version, commit)) = expected_identity {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o700))?;
        }
        let identity = crate::lifecycle::inspect_binary(&staged).await;
        if !identity.as_ref().is_ok_and(|i| {
            i.version == version && (i.commit.starts_with(commit) || commit.starts_with(&i.commit))
        }) {
            let _ = std::fs::remove_file(&staged);
            bail!("Downloaded executable build identity disagrees with release metadata")
        }
    }
    let publication = if expected_identity.is_some() {
        crate::lifecycle::commit_verified_update(&staged, target_exe).await
    } else {
        install_staged_binary_with_rollback(&staged, target_exe, true)
    };
    if publication.is_err() {
        let _ = std::fs::remove_file(&staged);
    }
    publication
}

pub fn install_staged_binary_with_rollback(
    staged: &Path,
    target_exe: &Path,
    run_smoke_check: bool,
) -> Result<()> {
    let mut transaction = crate::lifecycle::BinaryReplacement::begin(staged, target_exe)?;
    if run_smoke_check {
        if let Err(e) = transaction.verify_version() {
            transaction.rollback()?;
            return Err(e);
        }
    }
    let layout = crate::lifecycle::Layout::for_user().ok();
    transaction.commit(layout.as_ref())
}

pub fn is_official_origin_url(raw: &str) -> bool {
    let trimmed = raw.trim().trim_end_matches('/').trim_end_matches(".git");
    trimmed.eq_ignore_ascii_case("https://github.com/chandan0000001/youtubedownloader")
        || trimmed.eq_ignore_ascii_case("git@github.com:chandan0000001/youtubedownloader")
        || trimmed.eq_ignore_ascii_case("ssh://git@github.com/chandan0000001/youtubedownloader")
}

pub fn validate_checkout_safe_for_replacement(checkout_dir: &Path) -> Result<()> {
    if !checkout_dir.exists() {
        return Ok(());
    }
    crate::lifecycle::ensure_plain_path(checkout_dir)?;
    if !checkout_dir.join(".git").is_dir() {
        bail!("Refusing to replace an unverified source directory")
    }
    let origin_out = std::process::Command::new("git")
        .args(["remote", "get-url", "origin"])
        .current_dir(checkout_dir)
        .output()
        .context("Inspect git origin remote")?;
    if !origin_out.status.success() {
        bail!(
            "Managed checkout {:?} has no valid `origin` remote",
            checkout_dir
        );
    }
    let origin_url = String::from_utf8_lossy(&origin_out.stdout);
    if !is_official_origin_url(&origin_url) {
        bail!(
            "Refusing to modify checkout {:?}: origin {:?} does not match official repo",
            checkout_dir,
            origin_url.trim()
        );
    }

    let status_out = std::process::Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(checkout_dir)
        .output()
        .context("Check git working tree cleanliness")?;
    if !status_out.status.success() {
        bail!("Could not inspect git status in {:?}", checkout_dir);
    }
    if !String::from_utf8_lossy(&status_out.stdout)
        .trim()
        .is_empty()
    {
        bail!(
            "Uncommitted modifications detected in {:?}; refusing to remove checkout",
            checkout_dir
        );
    }

    let ahead_out = std::process::Command::new("git")
        .args(["log", "--branches", "--not", "--remotes", "--oneline"])
        .current_dir(checkout_dir)
        .output()
        .context("Check for local unpushed commits")?;
    if ahead_out.status.success() && !String::from_utf8_lossy(&ahead_out.stdout).trim().is_empty() {
        bail!(
            "Local unpushed commits exist in {:?}; refusing to remove checkout",
            checkout_dir
        );
    }

    Ok(())
}

fn find_git_repo_dir(start_dir: &Path) -> Option<PathBuf> {
    let mut cur = Some(start_dir);
    while let Some(dir) = cur {
        if dir.join(".git").exists() && dir.join("Cargo.toml").exists() {
            return Some(dir.to_path_buf());
        }
        cur = dir.parent();
    }
    None
}

async fn check_tool_available(bin: &str) -> bool {
    tokio::process::Command::new(bin)
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .is_ok_and(|s| s.success())
}

pub async fn run_manual_source_update(
    interactive: bool,
    auto_confirm_for_test: bool,
) -> Result<bool> {
    let managed_src = crate::lifecycle::Layout::for_user()?.data.join("src");
    let cwd = std::env::current_dir()?;

    if let Some(dev_repo) = find_git_repo_dir(&cwd) {
        if dev_repo != managed_src {
            println!("\nDetected local git repository at: {}", dev_repo.display());
            println!("ProTube will NEVER delete or overwrite your development checkout.");
            println!("Update manually in that directory using:");
            println!("  git pull --ff-only origin main");
            if cfg!(windows) {
                println!("  .\\build.ps1\n");
            } else {
                println!("  ./build.sh\n");
            }
            return Ok(false);
        }
    }

    let npm_bin = if cfg!(windows) { "npm.cmd" } else { "npm" };
    if !check_tool_available("git").await
        || !check_tool_available("cargo").await
        || !check_tool_available(npm_bin).await
    {
        println!("\nSource rebuild requires `git`, `cargo` (Rust), and `npm` (Node.js) in PATH.");
        print_manual_update_instructions();
        return Ok(false);
    }

    println!("\nManual Source Reinstall Plan:");
    println!("  1. Verify official origin ({REPO_HTTPS_URL}).");
    println!(
        "  2. Clone a fresh copy into a temporary staging folder next to {}",
        managed_src.display()
    );
    println!("  3. Build Web UI + ProTube release binary and verify `--version` BEFORE replacing anything.");
    println!("  4. Preserve all settings, history DB, cookies, and downloaded media.\n");

    if managed_src.exists() {
        validate_checkout_safe_for_replacement(&managed_src)?;
        println!(
            "Existing clean managed checkout found at: {}",
            managed_src.display()
        );
    }

    if interactive && !auto_confirm_for_test {
        let ok = dialoguer::Confirm::new()
            .with_prompt("Proceed with safe staged clone, build, and binary replacement?")
            .default(false)
            .interact()?;
        if !ok {
            println!("Manual source update cancelled.\n");
            print_manual_update_instructions();
            return Ok(false);
        }
    }

    let parent = managed_src
        .parent()
        .context("Invalid ProTube data directory")?;
    std::fs::create_dir_all(parent)?;
    let current_exe = crate::lifecycle::executable()?;
    crate::lifecycle::validate_update_target(&current_exe)?;
    let _operation = crate::lifecycle::operation_guard_for(&current_exe)?;
    crate::lifecycle::ensure_plain_path(parent)?;
    let staging_src = parent.join(format!("src-staging-{:016x}", rand::random::<u64>()));
    std::fs::create_dir(&staging_src)?;

    let result: Result<()> = async {
        println!("Cloning fresh copy from {REPO_HTTPS_URL}...");
        run_cmd_inherit(
            "git",
            &[
                "clone",
                "--depth",
                "1",
                "--branch",
                "main",
                REPO_HTTPS_URL,
                &staging_src.to_string_lossy(),
            ],
            parent,
        )
        .await?;

        let ui_dir = staging_src.join("ui");
        if ui_dir.join("package.json").exists() {
            println!("Building Web UI...");
            run_cmd_inherit(npm_bin, &["ci"], &ui_dir).await?;
            run_cmd_inherit(npm_bin, &["run", "build"], &ui_dir).await?;
        }

        println!("Building ProTube release binary...");
        run_cmd_inherit(
            "cargo",
            &["build", "--release", "--bin", "protube"],
            &staging_src,
        )
        .await?;

        let exe_name = if cfg!(windows) {
            "protube.exe"
        } else {
            "protube"
        };
        let built_bin = staging_src.join("target").join("release").join(exe_name);
        if !built_bin.exists() {
            bail!("Build completed but {:?} was not found", built_bin);
        }

        let identity = crate::lifecycle::inspect_binary(&built_bin).await?;
        if parse_semver(&identity.version) < parse_semver(CURRENT_VERSION) {
            bail!("Source build would downgrade the running application")
        }
        let current_exe = crate::lifecycle::executable()?;
        let staged_copy = current_exe
            .parent()
            .context("Executable has no parent directory")?
            .join(format!(".protube_update_src_{}.tmp", std::process::id()));
        std::fs::copy(&built_bin, &staged_copy)?;
        let transaction = crate::lifecycle::BinaryReplacement::begin(&staged_copy, &current_exe)?;
        transaction.verify_version()?;

        // Only replace old managed checkout after new binary is built, verified, and installed
        let backup_src = parent.join(format!("src-old-{:016x}", rand::random::<u64>()));
        let had_old_src = managed_src.exists();
        if had_old_src {
            validate_checkout_safe_for_replacement(&managed_src)?;
            std::fs::rename(&managed_src, &backup_src)?;
        }
        if let Err(e) = std::fs::rename(&staging_src, &managed_src) {
            if had_old_src && backup_src.exists() {
                let _ = std::fs::rename(&backup_src, &managed_src);
            }
            return Err(e.into());
        }
        if had_old_src && backup_src.exists() {
            println!(
                "Previous source cache retained for manual inspection: {}",
                backup_src.display()
            );
        }
        crate::lifecycle::finish_update_publication(transaction, &current_exe).await?;
        Ok(())
    }
    .await;

    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging_src);
    }
    result?;

    println!(
        "\nProTube source & binary updated safely! Restart protube to launch the new build.\n"
    );
    Ok(true)
}

async fn run_cmd_inherit(bin: &str, args: &[&str], dir: &Path) -> Result<()> {
    let mut command = tokio::process::Command::new(bin);
    command
        .args(args)
        .current_dir(dir)
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    protube_core::process::configure_isolated_command(&mut command);
    let mut child = command
        .spawn()
        .with_context(|| format!("Failed to execute {bin}"))?;
    #[cfg(windows)]
    let _job = protube_core::process::WindowsJobGuard::attach_child(&child);
    let pid = child.id();
    let status = match tokio::time::timeout(Duration::from_secs(1800), child.wait()).await {
        Ok(result) => result?,
        Err(_) => {
            protube_core::process::terminate_process_tree(&mut child).await;
            bail!("{bin} (PID {pid:?}) exceeded the 30-minute source-build command limit")
        }
    };
    if !status.success() {
        bail!("Command {bin} exited with {status}")
    };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{http::StatusCode, routing::get, Json, Router};
    use tokio::net::TcpListener;

    struct TestDir(PathBuf);
    impl TestDir {
        fn new() -> Self {
            let p = std::env::temp_dir().join(format!(
                "protube_updater_{}_{}",
                std::process::id(),
                crate::auth::generate_random_hex(6)
            ));
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn test_sha_prefix_matching_semver_and_sha256sum_parser() {
        assert!(sha_matches("fdc6841abcdef", "fdc6841"));
        assert!(sha_matches("FDC6841", "fdc684199999"));
        assert!(!sha_matches("unknown", "fdc6841"));
        assert!(!sha_matches("abc", "abc1234"));
        assert!(!sha_matches("1111111", "2222222"));

        assert_eq!(parse_semver("0.1.1"), Some((0, 1, 1)));
        assert_eq!(parse_semver("v0.1.1"), Some((0, 1, 1)));
        assert_eq!(parse_semver("v1.2.3-rc.1"), Some((1, 2, 3)));
        assert_eq!(parse_semver("latest"), None);

        let sums = "\
0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  protube-linux-x86_64
fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210 *protube-windows-x86_64.exe
";
        assert_eq!(
            parse_sha256_for_asset(sums, "protube-linux-x86_64").as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        assert_eq!(
            parse_sha256_for_asset(sums, "protube-windows-x86_64.exe").as_deref(),
            Some("fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210")
        );
        assert!(parse_sha256_for_asset(sums, "missing-bin").is_none());
    }

    #[test]
    fn test_official_origin_and_checkout_safety_checks() {
        assert!(is_official_origin_url(
            "https://github.com/chandan0000001/youtubedownloader.git"
        ));
        assert!(is_official_origin_url(
            "git@github.com:chandan0000001/youtubedownloader.git"
        ));
        assert!(!is_official_origin_url(
            "https://github.com/attacker/youtubedownloader.git"
        ));

        let tmp = TestDir::new();
        std::process::Command::new("git")
            .args(["init"])
            .current_dir(tmp.path())
            .output()
            .unwrap();
        std::process::Command::new("git")
            .args([
                "remote",
                "add",
                "origin",
                "https://github.com/evil/fork.git",
            ])
            .current_dir(tmp.path())
            .output()
            .unwrap();
        assert!(validate_checkout_safe_for_replacement(tmp.path()).is_err());

        std::process::Command::new("git")
            .args(["remote", "set-url", "origin", REPO_HTTPS_URL])
            .current_dir(tmp.path())
            .output()
            .unwrap();
        assert!(validate_checkout_safe_for_replacement(tmp.path()).is_ok());

        std::fs::write(tmp.path().join("dirty.txt"), "uncommitted").unwrap();
        assert!(validate_checkout_safe_for_replacement(tmp.path()).is_err());
    }

    #[tokio::test]
    async fn test_update_detection_drafts_downgrades_skip_and_offline() {
        let asset = "protube-linux-x86_64";
        let payload = b"#!/bin/sh\necho protube 0.1.1\n".to_vec();
        let digest = {
            let mut h = Sha256::new();
            h.update(&payload);
            h.finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        };
        let sums = format!("{digest}  {asset}\n");

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://127.0.0.1:{}", addr.port());

        let manifest = serde_json::json!({
            "schema_version": 1,
            "version": "0.1.1",
            "tag": "v0.1.1",
            "channel": "latest",
            "commit_sha": "8acfc22323a70000000000000000000000000000",
            "short_sha": "8acfc22323a7",
            "release_notes": ["RGB gradient terminal interface"],
            "assets": {
                "protube-linux-x86_64": { "sha256": digest, "size_bytes": payload.len() }
            }
        });

        let base_dl = base.clone();
        let sums_body = sums.clone();
        let payload_len = payload.len();
        let app = Router::new()
            .route(
                "/ok/releases/tags/latest",
                get({
                    let base_dl = base_dl.clone();
                    move || async move {
                        Json(serde_json::json!({
                            "tag_name": "latest",
                            "name": "ProTube Latest (8acfc22323a7)",
                            "draft": false,
                            "prerelease": false,
                            "assets": [
                                { "name": "protube-linux-x86_64", "size": payload_len, "browser_download_url": format!("{base_dl}/dl/bin") },
                                { "name": "SHA256SUMS.txt", "size": sums_body.len(), "browser_download_url": format!("{base_dl}/dl/sums") },
                                { "name": "release-manifest.json", "size": 256, "browser_download_url": format!("{base_dl}/dl/manifest") }
                            ]
                        }))
                    }
                }),
            )
            .route("/ok/releases", get(|| async { Json(serde_json::json!([])) }))
            .route(
                "/draft_only/releases/tags/latest",
                get({
                    let base_dl = base_dl.clone();
                    move || async move {
                        Json(serde_json::json!({
                            "tag_name": "latest",
                            "draft": true,
                            "assets": [
                                { "name": "protube-linux-x86_64", "size": 10, "browser_download_url": format!("{base_dl}/dl/bin") },
                                { "name": "SHA256SUMS.txt", "size": 10, "browser_download_url": format!("{base_dl}/dl/sums") }
                            ]
                        }))
                    }
                }),
            )
            .route("/draft_only/releases", get(|| async { Json(serde_json::json!([])) }))
            .route(
                "/rate/releases/tags/latest",
                get(|| async { (StatusCode::TOO_MANY_REQUESTS, "rate limit") }),
            )
            .route(
                "/rate/releases",
                get(|| async { (StatusCode::TOO_MANY_REQUESTS, "rate limit") }),
            )
            .route("/dl/sums", get(move || async move { sums.clone() }))
            .route("/dl/manifest", get(move || async move { Json(manifest.clone()) }))
            .route("/dl/bin", get(move || async move { payload.clone() }));

        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let tmp = TestDir::new();
        let store = Store::open(&tmp.path().join("db.sqlite")).unwrap();

        // 1. Compatible v0.1.1 update detected for v0.1.0 client
        let ok_res = check_for_update_from_api_base(
            &format!("{base}/ok"),
            "0.1.0",
            "4e1baab17aae",
            asset,
            Some(&store),
            5,
            true,
        )
        .await
        .unwrap();
        assert!(ok_res.update_available);
        assert!(!ok_res.skipped);
        assert_eq!(ok_res.available_version.as_deref(), Some("0.1.1"));

        // 2. Skip memory persists across checks until a newer identity publishes
        store
            .set_skipped_update_id(ok_res.identity_key().as_deref())
            .unwrap();
        let skipped_res = check_for_update_from_api_base(
            &format!("{base}/ok"),
            "0.1.0",
            "4e1baab17aae",
            asset,
            Some(&store),
            5,
            true,
        )
        .await
        .unwrap();
        assert!(skipped_res.update_available);
        assert!(skipped_res.skipped);

        // 3. Downgrade prevention: installed 0.2.0 never offers 0.1.1
        let no_downgrade = check_for_update_from_api_base(
            &format!("{base}/ok"),
            "0.2.0",
            "999999999999",
            asset,
            Some(&store),
            5,
            true,
        )
        .await
        .unwrap();
        assert!(!no_downgrade.update_available);

        // 4. Draft releases are never advertised
        let draft_res = check_for_update_from_api_base(
            &format!("{base}/draft_only"),
            "0.1.0",
            "4e1baab17aae",
            asset,
            Some(&store),
            5,
            true,
        )
        .await
        .unwrap();
        assert!(!draft_res.update_available);

        // 5. Rate limit reported cleanly without crashing
        let rate_res = check_for_update_from_api_base(
            &format!("{base}/rate"),
            "0.1.0",
            "4e1baab17aae",
            asset,
            Some(&store),
            5,
            true,
        )
        .await
        .unwrap();
        assert!(!rate_res.update_available);
        assert!(rate_res.rate_limited);

        // 6. Failed checksum leaves existing executable intact
        let target_exe = tmp.path().join("protube");
        std::fs::write(&target_exe, b"#!/bin/sh\necho old-version\n").unwrap();
        let bad_sums_err = update_from_prebuilt_release(
            &format!("{base}/dl/bin"),
            &format!("{base}/dl/sums"),
            asset,
            &target_exe,
            ReleaseVerification {
                sha256: Some("ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"),
                ..ReleaseVerification::default()
            },
            true,
        )
        .await;
        assert!(bad_sums_err.is_err());
        assert_eq!(
            std::fs::read(&target_exe).unwrap(),
            b"#!/bin/sh\necho old-version\n"
        );

        // 7. Failed smoke verification rolls back to previous working executable
        let bad_bin = tmp.path().join("staged_bad");
        std::fs::write(&bad_bin, b"not-a-valid-binary").unwrap();
        let rollback_res = install_staged_binary_with_rollback(&bad_bin, &target_exe, true);
        assert!(rollback_res.is_err());
        assert_eq!(
            std::fs::read(&target_exe).unwrap(),
            b"#!/bin/sh\necho old-version\n"
        );

        server.abort();
    }

    #[tokio::test]
    async fn test_offline_update_check_is_graceful() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let closed_port = listener.local_addr().unwrap().port();
        drop(listener);

        let res = check_for_update_from_api_base(
            &format!("http://127.0.0.1:{closed_port}"),
            "0.1.0",
            "4e1baab17aae",
            "protube-linux-x86_64",
            None,
            2,
            true,
        )
        .await
        .unwrap();
        assert!(!res.update_available);
        assert!(res.offline);
    }

    #[tokio::test]
    async fn test_delayed_responses_500ms_2s_5s_10s_and_timeout_cancellation() {
        use axum::extract::Path as AxumPath;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let asset = "protube-linux-x86_64";
        let payload = b"#!/bin/sh\necho protube 0.1.4\n".to_vec();
        let digest = {
            let mut h = Sha256::new();
            h.update(&payload);
            h.finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        };
        let sums = format!("{digest}  {asset}\n");
        let manifest = serde_json::json!({
            "schema_version": 1,
            "version": "0.1.4",
            "tag": "v0.1.4",
            "channel": "tag",
            "commit_sha": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "short_sha": "aaaaaaaaaaaa",
            "release_notes": ["Background update checker", "Clickable contact URL"],
            "assets": {
                "protube-linux-x86_64": { "sha256": digest, "size_bytes": payload.len() }
            }
        });

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://127.0.0.1:{}", addr.port());
        let base_dl = base.clone();
        let sums_body = sums.clone();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_c = hits.clone();

        let app = Router::new()
            .route(
                "/d/{ms}/releases/tags/latest",
                get({
                    let base_dl = base_dl.clone();
                    let hits_c = hits_c.clone();
                    move |AxumPath(ms): AxumPath<u64>| async move {
                        hits_c.fetch_add(1, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(ms)).await;
                        Json(serde_json::json!({
                            "tag_name": "latest",
                            "name": "ProTube v0.1.4 Latest (aaaaaaaaaaaa)",
                            "draft": false,
                            "prerelease": false,
                            "assets": [
                                { "name": "protube-linux-x86_64", "size": 27, "browser_download_url": format!("{base_dl}/dl/bin") },
                                { "name": "SHA256SUMS.txt", "size": sums_body.len(), "browser_download_url": format!("{base_dl}/dl/sums") },
                                { "name": "release-manifest.json", "size": 256, "browser_download_url": format!("{base_dl}/dl/manifest") }
                            ]
                        }))
                    }
                }),
            )
            .route(
                "/d/{ms}/releases",
                get(|AxumPath(ms): AxumPath<u64>| async move {
                    tokio::time::sleep(Duration::from_millis(ms)).await;
                    Json(serde_json::json!([]))
                }),
            )
            .route("/dl/sums", get(move || async move { sums.clone() }))
            .route("/dl/manifest", get(move || async move { Json(manifest.clone()) }))
            .route("/dl/bin", get(move || async move { payload.clone() }));

        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        // Verify 500ms, 2s, 5s, and 10s delayed responses concurrently so test runtime stays ~10s total
        let run_delay = |delay_ms: u64| {
            let api_base = format!("{base}/d/{delay_ms}");
            async move {
                let opts = UpdaterCheckOptions {
                    api_base,
                    current_version: "0.1.3".into(),
                    current_sha: "80df7b280dd0".into(),
                    asset_name: asset.into(),
                    timeout: Duration::from_secs(15),
                    connect_timeout: Duration::from_secs(5),
                    max_retries: 0,
                    retry_base_backoff: Duration::from_millis(50),
                    cache_ttl: Duration::ZERO,
                    bypass_cache: true,
                    allow_http_loopback: true,
                };
                let res = check_for_update_with_options(&opts, None, None)
                    .await
                    .unwrap();
                assert!(
                    res.update_available,
                    "Expected upgrade for {delay_ms}ms delayed response: {res:?}"
                );
                assert_eq!(res.available_version.as_deref(), Some("0.1.4"));
            }
        };
        tokio::join!(
            run_delay(500),
            run_delay(2000),
            run_delay(5000),
            run_delay(10000),
        );

        // Request timeout case: 5s delay with 1s request timeout fails cleanly without panic
        let timeout_opts = UpdaterCheckOptions {
            api_base: format!("{base}/d/5000"),
            current_version: "0.1.3".into(),
            current_sha: "80df7b280dd0".into(),
            asset_name: asset.into(),
            timeout: Duration::from_secs(1),
            connect_timeout: Duration::from_secs(1),
            max_retries: 0,
            retry_base_backoff: Duration::from_millis(50),
            cache_ttl: Duration::ZERO,
            bypass_cache: true,
            allow_http_loopback: true,
        };
        let t_res = check_for_update_with_options(&timeout_opts, None, None)
            .await
            .unwrap();
        assert!(!t_res.update_available);
        assert!(t_res.offline);

        // App exit / shutdown cancellation interrupts a 10s stalled server promptly (< 400ms)
        let (stx, srx) = tokio::sync::watch::channel(false);
        let cancel_opts = UpdaterCheckOptions {
            api_base: format!("{base}/d/10000"),
            current_version: "0.1.3".into(),
            current_sha: "80df7b280dd0".into(),
            asset_name: asset.into(),
            timeout: Duration::from_secs(15),
            connect_timeout: Duration::from_secs(5),
            max_retries: 1,
            retry_base_backoff: Duration::from_millis(100),
            cache_ttl: Duration::ZERO,
            bypass_cache: true,
            allow_http_loopback: true,
        };
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(80)).await;
            let _ = stx.send(true);
        });
        let t0 = std::time::Instant::now();
        let cancel_res = check_for_update_with_options(&cancel_opts, None, Some(srx)).await;
        assert!(cancel_res.is_err());
        assert!(
            t0.elapsed() < Duration::from_millis(500),
            "Shutdown should cancel background check promptly: {:?}",
            t0.elapsed()
        );

        server.abort();
    }

    #[tokio::test]
    async fn test_retry_5xx_invalid_manifest_cross_process_cache_and_v013_notes() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let asset = "protube-linux-x86_64";
        let payload = b"#!/bin/sh\necho protube 0.1.3\n".to_vec();
        let digest = {
            let mut h = Sha256::new();
            h.update(&payload);
            h.finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        };
        let sums = format!("{digest}  {asset}\n");
        let stale_v013_manifest = serde_json::json!({
            "schema_version": 1,
            "version": "0.1.3",
            "tag": "v0.1.3",
            "channel": "tag",
            "commit_sha": "80df7b280dd04a9b8dd218432c5685ff48ae4d0bc158304e221860770893acdb",
            "short_sha": "80df7b280dd0",
            "release_notes": [
                "Hardened filesystem containment and handle/reparse-point checks for playlist output paths"
            ],
            "assets": {
                "protube-linux-x86_64": { "sha256": digest, "size_bytes": payload.len() }
            }
        });

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://127.0.0.1:{}", addr.port());
        let base_dl = base.clone();
        let sums_body = sums.clone();
        let retry_counter = Arc::new(AtomicUsize::new(0));
        let retry_c = retry_counter.clone();
        let cache_hits = Arc::new(AtomicUsize::new(0));
        let cache_h = cache_hits.clone();

        let app = Router::new()
            .route(
                "/flaky/releases/tags/latest",
                get({
                    let base_dl = base_dl.clone();
                    let retry_c = retry_c.clone();
                    move || async move {
                        let attempt = retry_c.fetch_add(1, Ordering::SeqCst);
                        if attempt < 2 {
                            (StatusCode::BAD_GATEWAY, Json(serde_json::json!({ "error": "502" })))
                        } else {
                            (
                                StatusCode::OK,
                                Json(serde_json::json!({
                                    "tag_name": "v0.1.3",
                                    "name": "ProTube v0.1.3 (80df7b280dd0)",
                                    "draft": false,
                                    "prerelease": false,
                                    "assets": [
                                        { "name": "protube-linux-x86_64", "size": 27, "browser_download_url": format!("{base_dl}/dl/bin") },
                                        { "name": "SHA256SUMS.txt", "size": sums_body.len(), "browser_download_url": format!("{base_dl}/dl/sums") },
                                        { "name": "release-manifest.json", "size": 256, "browser_download_url": format!("{base_dl}/dl/manifest_v013") }
                                    ]
                                })),
                            )
                        }
                    }
                }),
            )
            .route(
                "/flaky/releases",
                get({
                    let cache_h = cache_h.clone();
                    move || async move {
                        cache_h.fetch_add(1, Ordering::SeqCst);
                        Json(serde_json::json!([]))
                    }
                }),
            )
            .route(
                "/corrupt/releases/tags/latest",
                get({
                    let base_dl = base_dl.clone();
                    move || async move {
                        Json(serde_json::json!({
                            "tag_name": "v0.1.4",
                            "draft": false,
                            "assets": [
                                { "name": "protube-linux-x86_64", "size": 27, "browser_download_url": format!("{base_dl}/dl/bin") },
                                { "name": "SHA256SUMS.txt", "size": 80, "browser_download_url": format!("{base_dl}/dl/sums") },
                                { "name": "release-manifest.json", "size": 20, "browser_download_url": format!("{base_dl}/dl/bad_json") }
                            ]
                        }))
                    }
                }),
            )
            .route("/corrupt/releases", get(|| async { Json(serde_json::json!([])) }))
            .route("/dl/sums", get(move || async move { sums.clone() }))
            .route("/dl/manifest_v013", get(move || async move { Json(stale_v013_manifest.clone()) }))
            .route("/dl/bad_json", get(|| async { "{corrupt_not_json" }))
            .route("/dl/bin", get(move || async move { payload.clone() }));

        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let tmp = TestDir::new();
        let db_path = tmp.path().join("shared.sqlite");
        let store1 = Store::open(&db_path).unwrap();
        let store2 = Store::open(&db_path).unwrap();

        // 1. Retries past transient 502s, resolves v0.1.3 notes accurately, and caches result in SQLite
        let opts_cached = UpdaterCheckOptions {
            api_base: format!("{base}/flaky"),
            current_version: "0.1.2".into(),
            current_sha: "ae665b488873".into(),
            asset_name: asset.into(),
            timeout: Duration::from_secs(5),
            connect_timeout: Duration::from_secs(2),
            max_retries: 2,
            retry_base_backoff: Duration::from_millis(50),
            cache_ttl: Duration::from_secs(300),
            bypass_cache: false,
            allow_http_loopback: true,
        };
        let res1 = check_for_update_with_options(&opts_cached, Some(&store1), None)
            .await
            .unwrap();
        assert!(res1.update_available);
        assert!(!res1.from_cache);
        assert_eq!(res1.available_version.as_deref(), Some("0.1.3"));
        let joined_notes = res1.release_notes.join(" ").to_lowercase();
        assert!(joined_notes.contains("cross-process"));
        assert!(joined_notes.contains("landlock"));
        assert!(!joined_notes.contains("hardened filesystem containment"));

        // 2. Second independent Store instance reuses fresh cache with zero extra HTTP requests
        let hits_before = cache_hits.load(Ordering::SeqCst);
        let res2 = check_for_update_with_options(&opts_cached, Some(&store2), None)
            .await
            .unwrap();
        assert!(res2.from_cache);
        assert_eq!(res2.available_version.as_deref(), Some("0.1.3"));
        assert_eq!(cache_hits.load(Ordering::SeqCst), hits_before);

        // 3. Expired cache when server is unreachable never masquerades as fresh verified update
        let raw = store1.get_setting_value(UPDATE_CACHE_KEY).unwrap().unwrap();
        let mut parsed_cache: CachedUpdateCheck = serde_json::from_str(&raw).unwrap();
        parsed_cache.checked_at_epoch = 1;
        store1
            .set_setting_value(
                UPDATE_CACHE_KEY,
                Some(&serde_json::to_string(&parsed_cache).unwrap()),
            )
            .unwrap();
        server.abort();
        let offline_after_expire = check_for_update_with_options(&opts_cached, Some(&store2), None)
            .await
            .unwrap();
        assert!(!offline_after_expire.update_available);
        assert!(offline_after_expire.offline);

        // 4. Corrupt release-manifest.json is rejected rather than falling back unsafely
        let listener2 = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr2 = listener2.local_addr().unwrap();
        let base2 = format!("http://127.0.0.1:{}", addr2.port());
        let bad_app = Router::new()
            .route(
                "/corrupt/releases/tags/latest",
                get({
                    let b = base2.clone();
                    move || async move {
                        Json(serde_json::json!({
                            "tag_name": "v0.1.4",
                            "draft": false,
                            "assets": [
                                { "name": "protube-linux-x86_64", "size": 10, "browser_download_url": format!("{b}/dl/bin") },
                                { "name": "SHA256SUMS.txt", "size": 80, "browser_download_url": format!("{b}/dl/sums") },
                                { "name": "release-manifest.json", "size": 20, "browser_download_url": format!("{b}/dl/bad_json") }
                            ]
                        }))
                    }
                }),
            )
            .route("/corrupt/releases", get(|| async { Json(serde_json::json!([])) }))
            .route("/dl/sums", get(|| async { "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  protube-linux-x86_64\n" }))
            .route("/dl/bad_json", get(|| async { "{broken" }));
        let server2 = tokio::spawn(async move {
            axum::serve(listener2, bad_app).await.unwrap();
        });
        let corrupt_opts = UpdaterCheckOptions {
            api_base: format!("{base2}/corrupt"),
            current_version: "0.1.3".into(),
            current_sha: "80df7b280dd0".into(),
            asset_name: asset.into(),
            timeout: Duration::from_secs(3),
            connect_timeout: Duration::from_secs(2),
            max_retries: 0,
            retry_base_backoff: Duration::from_millis(50),
            cache_ttl: Duration::ZERO,
            bypass_cache: true,
            allow_http_loopback: true,
        };
        let corrupt_res = check_for_update_with_options(&corrupt_opts, None, None)
            .await
            .unwrap();
        assert!(!corrupt_res.update_available);
        server2.abort();
    }

    #[test]
    fn release_manifest_dependencies_backward_compat_and_post_update_detection() {
        let legacy = r#"{
            "schema_version": 1,
            "version": "0.1.4",
            "commit_sha": "fcc69bea2ee4c85fa8616cfaa3f4b65b74c6fd238b6955c8a8d63635915ab944",
            "assets": {}
        }"#;
        let parsed_legacy: ReleaseManifest = serde_json::from_str(legacy).unwrap();
        assert!(parsed_legacy.dependencies.is_none());

        let with_deps = r#"{
            "schema_version": 1,
            "version": "0.1.5",
            "commit_sha": "1111111111111111111111111111111111111111",
            "dependencies": {
                "yt_dlp": "2025.11.12",
                "ffmpeg": "4.4",
                "ffprobe": "4.4",
                "deno": "2.3.0",
                "local_yt_dlp_ejs": true
            },
            "assets": {}
        }"#;
        let parsed_v015: ReleaseManifest = serde_json::from_str(with_deps).unwrap();
        let v015_deps = parsed_v015.dependencies.unwrap();
        assert_eq!(v015_deps.deno, "2.3.0");
        assert!(v015_deps.gallery_dl.is_none());

        let with_v016_deps = r#"{
            "schema_version": 1,
            "version": "0.1.6",
            "commit_sha": "2222222222222222222222222222222222222222",
            "dependencies": {
                "yt_dlp": "2025.11.12",
                "ffmpeg": "4.4",
                "ffprobe": "4.4",
                "deno": "2.3.0",
                "local_yt_dlp_ejs": true,
                "gallery_dl": "1.32.20"
            },
            "assets": {}
        }"#;
        let parsed_v016: ReleaseManifest = serde_json::from_str(with_v016_deps).unwrap();
        assert_eq!(
            parsed_v016.dependencies.unwrap().gallery_dl.as_deref(),
            Some("1.32.20")
        );

        let doctor_out = r#"[
            {"name":"yt-dlp","ready":true},
            {"name":"deno","ready":false},
            {"name":"gallery-dl","ready":false}
        ]"#;
        assert_eq!(
            parse_missing_deps_from_doctor_json(doctor_out),
            vec!["deno".to_string(), "gallery-dl".to_string()]
        );
    }
}
