use std::time::Duration;

use anyhow::{bail, Result};
use protube_core::store::Store;
use reqwest::Client;

use super::manifest::{
    extract_release_notes_from_body, extract_short_sha_from_release, format_cache_age,
    is_allowed_update_url, normalize_release_notes, parse_semver, parse_sha256_for_asset,
    release_could_be_upgrade, sha_matches, unix_now_secs, updater_client_with, CachedUpdateCheck,
    CandidateRelease, ReleaseManifest, UpdateCheckInfo, UpdaterCheckOptions, UPDATE_CACHE_KEY,
};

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

#[doc(hidden)]
pub fn is_candidate_upgrade(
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
