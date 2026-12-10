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
            "cd youtubedownloader && .\\install.ps1".to_string(),
        ]
    } else {
        vec![
            "protube update --manual".to_string(),
            format!("git clone {REPO_HTTPS_URL}"),
            "cd youtubedownloader && ./install.sh".to_string(),
        ]
    }
}

fn updater_client(timeout_secs: u64) -> Result<Client> {
    Ok(Client::builder()
        .user_agent(concat!("ProTube-Updater/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(timeout_secs))
        .build()?)
}

pub fn cleanup_stale_updater_leftovers() {
    let Ok(exe_path) = std::env::current_exe() else {
        return;
    };
    let Some(parent) = exe_path.parent() else {
        return;
    };
    let Some(stem) = exe_path.file_stem().and_then(|s| s.to_str()) else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        let is_temp_update = name_str.starts_with(".protube_update_") && name_str.ends_with(".tmp");
        let is_old_backup = name_str.starts_with(&format!("{stem}.bak."))
            || name_str.starts_with(&format!("{stem}.exe.old"));
        if is_temp_update || is_old_backup {
            let _ = std::fs::remove_file(entry.path());
        }
    }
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
}

async fn evaluate_single_release(
    client: &Client,
    rel: &serde_json::Value,
    asset_name: &str,
    allow_http_loopback: bool,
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
        if !is_allowed_update_url(dl, allow_http_loopback) {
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

    // Must verify SHA256SUMS.txt is actually published and contains this platform binary
    let sums_resp = client.get(&sha256sums_url).send().await.ok()?;
    let sums_text = sums_resp.error_for_status().ok()?.text().await.ok()?;
    let sums_hash = parse_sha256_for_asset(&sums_text, asset_name)?;

    let mut manifest_opt: Option<ReleaseManifest> = None;
    if let Some(ref m_url) = manifest_url {
        if let Ok(m_resp) = client.get(m_url).send().await {
            if let Ok(ok_resp) = m_resp.error_for_status() {
                if let Ok(parsed) = ok_resp.json::<ReleaseManifest>().await {
                    manifest_opt = Some(parsed);
                }
            }
        }
    }

    if let Some(ref manifest) = manifest_opt {
        let manifest_asset = manifest.assets.get(asset_name)?;
        if !manifest_asset.sha256.eq_ignore_ascii_case(&sums_hash) {
            // Inconsistent release artifacts — never advertise partial/corrupt release
            return None;
        }
        let semver = parse_semver(&manifest.version)?;
        let short_sha = if !manifest.short_sha.trim().is_empty() {
            Some(manifest.short_sha.chars().take(12).collect())
        } else if !manifest.commit_sha.trim().is_empty() {
            Some(manifest.commit_sha.chars().take(12).collect())
        } else {
            extract_short_sha_from_release(rel)
        };
        let notes = if !manifest.release_notes.is_empty() {
            manifest.release_notes.clone()
        } else {
            extract_release_notes_from_body(rel["body"].as_str().unwrap_or(""))
        };
        return Some(CandidateRelease {
            semver,
            version_str: format!("{}.{}.{}", semver.0, semver.1, semver.2),
            remote_sha: short_sha,
            tag_name,
            release_notes: notes,
            binary_url,
            sha256sums_url,
            manifest_url,
            expected_sha256: sums_hash,
            expected_size_bytes: Some(manifest_asset.size_bytes).or(binary_size),
            is_rolling,
        });
    }

    // Legacy fallback when release-manifest.json is not present
    let parsed_semver = if is_rolling {
        parse_semver(CURRENT_VERSION)?
    } else {
        parse_semver(&tag_name)?
    };
    let remote_sha = extract_short_sha_from_release(rel);
    let release_notes = extract_release_notes_from_body(rel["body"].as_str().unwrap_or(""));

    Some(CandidateRelease {
        semver: parsed_semver,
        version_str: format!(
            "{}.{}.{}",
            parsed_semver.0, parsed_semver.1, parsed_semver.2
        ),
        remote_sha,
        tag_name,
        release_notes,
        binary_url,
        sha256sums_url,
        manifest_url,
        expected_sha256: sums_hash,
        expected_size_bytes: binary_size,
        is_rolling,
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
    let api_base = format!("https://api.github.com/repos/{REPO_SLUG}");
    check_for_update_from_api_base(
        &api_base,
        CURRENT_VERSION,
        current_git_sha(),
        release_asset_name(),
        None,
        timeout_secs,
        false,
    )
    .await
}

pub async fn check_for_update_with_store(
    store: &Store,
    timeout_secs: u64,
) -> Result<UpdateCheckInfo> {
    let api_base = format!("https://api.github.com/repos/{REPO_SLUG}");
    check_for_update_from_api_base(
        &api_base,
        CURRENT_VERSION,
        current_git_sha(),
        release_asset_name(),
        Some(store),
        timeout_secs,
        false,
    )
    .await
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
    let client = updater_client(timeout_secs)?;
    let mut info = UpdateCheckInfo::base_unavailable(current_sha.to_string());
    info.current_version = current_version.to_string();

    let mut raw_releases: Vec<serde_json::Value> = Vec::new();
    let mut saw_rate_limit = false;
    let mut saw_network_error = false;
    let mut last_err = None;

    for endpoint in [
        format!("{api_base}/releases/tags/latest"),
        format!("{api_base}/releases?per_page=10"),
    ] {
        match client
            .get(&endpoint)
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
        {
            Ok(resp) => {
                let status = resp.status();
                let rl_zero = resp
                    .headers()
                    .get("x-ratelimit-remaining")
                    .and_then(|v| v.to_str().ok())
                    .is_some_and(|v| v.trim() == "0");
                if status.as_u16() == 429 || (status.as_u16() == 403 && rl_zero) {
                    saw_rate_limit = true;
                    continue;
                }
                if status.is_success() {
                    if let Ok(json) = resp.json::<serde_json::Value>().await {
                        if let Some(arr) = json.as_array() {
                            raw_releases.extend(arr.iter().cloned());
                        } else if json.is_object() {
                            raw_releases.push(json);
                        }
                    }
                } else if status.as_u16() != 404 {
                    last_err = Some(format!("GitHub Releases API returned HTTP {status}"));
                }
            }
            Err(e) => {
                saw_network_error = true;
                last_err = Some(e.to_string());
            }
        }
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
            info.status_message = Some(
                "Offline or unreachable GitHub endpoint. Check your internet connection."
                    .to_string(),
            );
            return Ok(info);
        }
        if let Some(msg) = last_err {
            info.status_message = Some(msg);
        } else {
            info.status_message = Some("No published GitHub releases found yet.".to_string());
        }
        return Ok(info);
    }

    let cur_semver = parse_semver(current_version).unwrap_or((0, 0, 0));
    let mut best_upgrade: Option<CandidateRelease> = None;

    for rel in &raw_releases {
        if let Some(cand) =
            evaluate_single_release(&client, rel, asset_name, allow_http_loopback).await
        {
            if is_candidate_upgrade(cur_semver, current_sha, &cand) {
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

    Ok(info)
}

pub async fn run_update_cli(source_mode: bool, init_git: bool, check_only: bool) -> Result<()> {
    cleanup_stale_updater_leftovers();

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
        return Ok(());
    }
    if info.rate_limited {
        println!("GitHub API rate limit reached; try again shortly or update manually.");
        print_manual_update_instructions();
        return Ok(());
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
        return Ok(());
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
        return Ok(());
    }

    if init_git || source_mode {
        run_manual_source_update(true, false).await?;
        if let Some(ref st) = store {
            let _ = st.set_skipped_update_id(None);
        }
        return Ok(());
    }

    if let (Some(bin_url), Some(sums_url)) = (&info.binary_url, &info.sha256sums_url) {
        let exe_path = std::env::current_exe().context("Cannot determine executable path")?;
        match update_from_prebuilt_release(
            bin_url,
            sums_url,
            release_asset_name(),
            &exe_path,
            info.expected_sha256.as_deref(),
            info.expected_size_bytes,
            false,
        )
        .await
        {
            Ok(()) => {
                if let Some(ref st) = store {
                    let _ = st.set_skipped_update_id(None);
                }
                println!(
                    "\nProTube binary updated to v{} ({})! Restart protube to use the new version.\n",
                    info.available_version.as_deref().unwrap_or(CURRENT_VERSION),
                    info.remote_sha.as_deref().unwrap_or("latest")
                );
                return Ok(());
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
    Ok(())
}

pub fn print_manual_update_instructions() {
    println!("Manual update instructions:");
    println!("  Option 1 (Managed safe rebuild): protube update --manual");
    println!("  Option 2 (Fresh git clone & install):");
    println!("    git clone {REPO_HTTPS_URL}");
    println!("    cd youtubedownloader");
    if cfg!(windows) {
        println!("    .\\install.ps1\n");
    } else {
        println!("    ./install.sh\n");
    }
}

pub async fn update_from_prebuilt_release(
    binary_url: &str,
    sums_url: &str,
    asset_name: &str,
    target_exe: &Path,
    expected_manifest_sha: Option<&str>,
    expected_size_bytes: Option<u64>,
    allow_http_loopback: bool,
) -> Result<()> {
    if !is_allowed_update_url(binary_url, allow_http_loopback)
        || !is_allowed_update_url(sums_url, allow_http_loopback)
    {
        bail!("Refusing non-HTTPS update URL");
    }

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
    let staged = parent.join(format!(".protube_update_{}.tmp", std::process::id()));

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

    let dl_result: Result<(String, u64)> = async {
        use tokio::io::AsyncWriteExt;
        let mut file = tokio::fs::File::create(&staged)
            .await
            .with_context(|| format!("Create staged binary {:?}", staged))?;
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
            let _ = std::fs::remove_file(&staged);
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

    install_staged_binary_with_rollback(&staged, target_exe, true)
}

pub fn install_staged_binary_with_rollback(
    staged: &Path,
    target_exe: &Path,
    run_smoke_check: bool,
) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(staged, std::fs::Permissions::from_mode(0o755))
            .context("Set executable permissions on staged binary")?;
    }

    let backup = if cfg!(windows) {
        target_exe.with_extension(format!("exe.old.{}", std::process::id()))
    } else {
        target_exe.with_extension(format!("bak.{}", std::process::id()))
    };

    let had_existing = target_exe.exists();
    if had_existing {
        let _ = std::fs::remove_file(&backup);
        std::fs::rename(target_exe, &backup).with_context(|| {
            format!(
                "Back up existing executable {:?} before replacement",
                target_exe
            )
        })?;
    }

    if let Err(e) = std::fs::rename(staged, target_exe) {
        if had_existing && backup.exists() {
            let _ = std::fs::rename(&backup, target_exe);
        }
        let _ = std::fs::remove_file(staged);
        return Err(e).context("Move staged binary into destination (rolled back previous binary)");
    }

    if run_smoke_check {
        let ok = std::process::Command::new(target_exe)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            let _ = std::fs::remove_file(target_exe);
            if had_existing && backup.exists() {
                let _ = std::fs::rename(&backup, target_exe);
            }
            bail!(
                "New binary failed `--version` smoke verification; rolled back to previous binary"
            );
        }
    }

    if had_existing && backup.exists() {
        // On Windows a running binary renamed to `.old` stays locked until exit and is swept next startup.
        let _ = std::fs::remove_file(&backup);
    }
    Ok(())
}

pub fn is_official_origin_url(raw: &str) -> bool {
    let trimmed = raw.trim().trim_end_matches('/').trim_end_matches(".git");
    trimmed.eq_ignore_ascii_case("https://github.com/chandan0000001/youtubedownloader")
        || trimmed.eq_ignore_ascii_case("git@github.com:chandan0000001/youtubedownloader")
        || trimmed.eq_ignore_ascii_case("ssh://git@github.com/chandan0000001/youtubedownloader")
}

pub fn validate_checkout_safe_for_replacement(checkout_dir: &Path) -> Result<()> {
    if !checkout_dir.join(".git").exists() {
        return Ok(());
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
) -> Result<()> {
    let managed_src = protube_core::paths::protube_data_dir().join("src");
    let cwd = std::env::current_dir()?;

    if let Some(dev_repo) = find_git_repo_dir(&cwd) {
        if dev_repo != managed_src {
            println!("\nDetected local git repository at: {}", dev_repo.display());
            println!("ProTube will NEVER delete or overwrite your development checkout.");
            println!("Update manually in that directory using:");
            println!("  git pull --ff-only origin main");
            if cfg!(windows) {
                println!("  .\\install.ps1\n");
            } else {
                println!("  ./install.sh\n");
            }
            return Ok(());
        }
    }

    let npm_bin = if cfg!(windows) { "npm.cmd" } else { "npm" };
    if !check_tool_available("git").await
        || !check_tool_available("cargo").await
        || !check_tool_available(npm_bin).await
    {
        println!("\nSource rebuild requires `git`, `cargo` (Rust), and `npm` (Node.js) in PATH.");
        print_manual_update_instructions();
        return Ok(());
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
            return Ok(());
        }
    }

    let parent = managed_src
        .parent()
        .context("Invalid ProTube data directory")?;
    std::fs::create_dir_all(parent)?;
    let staging_src = parent.join(format!("src-staging-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging_src);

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

        let current_exe = std::env::current_exe()?;
        let staged_copy = current_exe
            .parent()
            .context("Executable has no parent directory")?
            .join(format!(".protube_update_src_{}.tmp", std::process::id()));
        std::fs::copy(&built_bin, &staged_copy)?;
        install_staged_binary_with_rollback(&staged_copy, &current_exe, true)?;

        // Only replace old managed checkout after new binary is built, verified, and installed
        let backup_src = parent.join(format!("src-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&backup_src);
        let had_old_src = managed_src.exists();
        if had_old_src {
            std::fs::rename(&managed_src, &backup_src)?;
        }
        if let Err(e) = std::fs::rename(&staging_src, &managed_src) {
            if had_old_src && backup_src.exists() {
                let _ = std::fs::rename(&backup_src, &managed_src);
            }
            return Err(e.into());
        }
        if had_old_src && backup_src.exists() {
            let _ = std::fs::remove_dir_all(&backup_src);
        }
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
    Ok(())
}

async fn run_cmd_inherit(bin: &str, args: &[&str], dir: &Path) -> Result<()> {
    let status = tokio::process::Command::new(bin)
        .args(args)
        .current_dir(dir)
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .await
        .with_context(|| format!("Failed to execute `{bin}`"))?;
    if !status.success() {
        bail!("Command `{bin} {}` exited with {}", args.join(" "), status);
    }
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
            Some("ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"),
            None,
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
}
