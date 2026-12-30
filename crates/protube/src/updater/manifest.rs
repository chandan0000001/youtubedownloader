use std::collections::HashMap;
use std::time::Duration;

use anyhow::Result;
use reqwest::Client;
use serde::{Deserialize, Serialize};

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
    pub(super) fn base_unavailable(current_sha: String) -> Self {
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

#[doc(hidden)]
pub fn updater_client_with(timeout: Duration, connect_timeout: Duration) -> Result<Client> {
    Ok(Client::builder()
        .user_agent(concat!("ProTube-Updater/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(connect_timeout)
        .timeout(timeout)
        .build()?)
}

#[doc(hidden)]
pub fn updater_client(timeout_secs: u64) -> Result<Client> {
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

#[doc(hidden)]
pub const UPDATE_CACHE_KEY: &str = "update_check_cache_v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[doc(hidden)]
pub struct CachedUpdateCheck {
    pub checked_at_epoch: u64,
    pub checked_at_iso: String,
    pub api_base: String,
    pub current_version: String,
    pub current_sha: String,
    pub asset_name: String,
    pub info: UpdateCheckInfo,
}

#[doc(hidden)]
pub fn unix_now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[doc(hidden)]
pub fn format_cache_age(age_secs: u64) -> String {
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

#[doc(hidden)]
pub fn is_allowed_update_url(url: &str, allow_http_loopback: bool) -> bool {
    if url.starts_with("https://") {
        return true;
    }
    allow_http_loopback
        && (url.starts_with("http://127.0.0.1:") || url.starts_with("http://[::1]:"))
}

#[doc(hidden)]
pub fn extract_short_sha_from_release(json: &serde_json::Value) -> Option<String> {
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

#[doc(hidden)]
pub fn extract_release_notes_from_body(body: &str) -> Vec<String> {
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
#[doc(hidden)]
pub struct CandidateRelease {
    pub semver: (u64, u64, u64),
    pub version_str: String,
    pub remote_sha: Option<String>,
    pub tag_name: String,
    pub release_notes: Vec<String>,
    pub binary_url: String,
    pub sha256sums_url: String,
    pub manifest_url: Option<String>,
    pub expected_sha256: String,
    pub expected_size_bytes: Option<u64>,
    pub is_rolling: bool,
    pub dependencies: Option<protube_core::dependencies::DependencyRequirementsMeta>,
}

#[doc(hidden)]
pub fn extract_semver_from_release_title(title: &str) -> Option<(u64, u64, u64)> {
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

#[doc(hidden)]
pub fn normalize_release_notes(version: &str, notes: Vec<String>) -> Vec<String> {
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

#[doc(hidden)]
pub fn release_could_be_upgrade(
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
