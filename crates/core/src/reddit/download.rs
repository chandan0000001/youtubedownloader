use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use tokio::sync::watch;
use url::Url;

use crate::detector::{sanitize_filename, validate_and_classify_input};
use crate::models::{AppSettings, BatchDownloadOutcome, InputKind, InspectResult, IsolationMode};
use crate::net_guard::{resolve_and_validate_url, SsrfConnectProxy};
use crate::path_guard::ensure_directory_ready;
use crate::process::{default_metadata_timeout, run_bounded_output_sandboxed};
use crate::sandbox::{probe_sandbox_capabilities, SandboxProfile, SubprocessSandboxSpec};
use crate::ytdlp::YtDlpProgress;

use super::embed::{
    build_reddit_embed_url, is_reddit_share_or_short_url, parse_reddit_embed_html,
    ParsedRedditEmbed,
};

async fn run_sandboxed_curl_text(
    target_url: &str,
    mode: IsolationMode,
    head_only_location: bool,
) -> Result<(String, String)> {
    let caps = probe_sandbox_capabilities();
    let scratch_dir = crate::paths::protube_temp_dir().join("reddit_scratch");
    std::fs::create_dir_all(&scratch_dir).ok();

    let proxy = if caps.user_netns_supported {
        SsrfConnectProxy::start_with_unix_bridge().await?
    } else {
        SsrfConnectProxy::start().await?
    };
    if caps.user_netns_supported
        && proxy.unix_socket_path().is_none()
        && mode == IsolationMode::Strict
    {
        bail!("Strict isolation requires AF_UNIX SSRF proxy socket bridge.");
    }
    let proxy_url = if caps.user_netns_supported && proxy.unix_socket_path().is_some() {
        "http://127.0.0.1:18080".to_string()
    } else {
        proxy.proxy_url()
    };

    let mut cmd = tokio::process::Command::new("curl");
    cmd.arg("--silent")
        .arg("--show-error")
        .arg("--fail-with-body")
        .arg("--proto")
        .arg("=https")
        .arg("--proto-redir")
        .arg("=https")
        .arg("--max-redirs")
        .arg("8")
        .arg("--proxy")
        .arg(&proxy_url)
        .arg("-A")
        .arg("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
        .arg("-H")
        .arg("Accept: text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8")
        .arg("-H")
        .arg("Accept-Language: en-US,en;q=0.9")
        .arg("-H")
        .arg("Sec-Fetch-Dest: document")
        .arg("-H")
        .arg("Sec-Fetch-Mode: navigate")
        .arg("-H")
        .arg("Sec-Fetch-Site: none");

    if head_only_location {
        cmd.arg("--location")
            .arg("-o")
            .arg(if cfg!(windows) { "NUL" } else { "/dev/null" })
            .arg("-w")
            .arg("%{url_effective}");
    } else {
        cmd.arg("--location");
    }
    cmd.arg(target_url);

    let sock_path = match proxy.unix_socket_path() {
        Some(p) => p.to_path_buf(),
        None => {
            if mode == IsolationMode::Strict {
                bail!("Strict isolation requires bound AF_UNIX bridge socket before spawn.");
            }
            scratch_dir.join(".unused_reddit_bridge.sock")
        }
    };
    let spec = SubprocessSandboxSpec {
        profile: SandboxProfile::NetworkProxyOnly {
            unix_bridge_path: sock_path,
        },
        stage_dir: scratch_dir,
        readonly_paths: Vec::new(),
        mode,
    };

    run_bounded_output_sandboxed(cmd, default_metadata_timeout(), None, None, Some(&spec)).await
}

async fn inspect_reddit_inner(
    url: &str,
    mode: IsolationMode,
) -> Result<(String, ParsedRedditEmbed)> {
    let _ = validate_and_classify_input(url)?;
    let (parsed, _, _) = resolve_and_validate_url(url).await?;

    let canonical = if is_reddit_share_or_short_url(&parsed) {
        let (eff_url, _) = run_sandboxed_curl_text(parsed.as_str(), mode, true)
            .await
            .context("Failed to resolve Reddit share link")?;
        let eff_parsed = Url::parse(eff_url.trim())
            .with_context(|| format!("Invalid resolved Reddit URL: {eff_url}"))?;
        let host = eff_parsed.host_str().unwrap_or("").to_ascii_lowercase();
        if !crate::detector::is_reddit_host(&host) {
            bail!("Refused Reddit share redirect to non-Reddit host '{host}'");
        }
        eff_parsed
    } else {
        parsed
    };

    let embed_url = build_reddit_embed_url(&canonical)?;
    let (html_body, _) = run_sandboxed_curl_text(&embed_url, mode, false)
        .await
        .context("Failed to fetch Reddit embed metadata")?;
    let parsed_embed = parse_reddit_embed_html(&html_body, canonical.as_str())?;
    Ok((canonical.to_string(), parsed_embed))
}

pub async fn inspect_reddit(url: &str, settings: &AppSettings) -> Result<InspectResult> {
    let (canonical, parsed) = inspect_reddit_inner(url, settings.isolation_mode).await?;
    Ok(InspectResult::Social {
        source: InputKind::Reddit,
        url: canonical,
        title: parsed.title,
        author: parsed.author,
        thumbnail: parsed.thumbnail,
        items: parsed.items,
        authentication: Some("Not required".to_string()),
    })
}

pub async fn download_reddit_staged<F>(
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
    let (_canonical, parsed) = inspect_reddit_inner(url, settings.isolation_mode).await?;
    ensure_directory_ready(dest_dir)?;

    let has_hls = parsed.items.iter().any(|i| {
        i.kind == "video" || i.url.contains("HLSPlaylist.m3u8") || i.url.contains(".m3u8")
    });

    if !has_hls {
        return crate::chunked::download_direct_social_items_in_stage(
            &parsed.items,
            dest_dir,
            staging_root,
            cancel_rx,
            shutdown_rx,
            &mut on_progress,
        )
        .await;
    }

    let video_item = parsed
        .items
        .iter()
        .find(|i| i.kind == "video" || i.url.contains(".m3u8"))
        .context("Reddit video stream URL missing")?;

    let stage_base = staging_root.unwrap_or(dest_dir);
    let raw_stage_dir = stage_base.join(format!("reddit_{}", uuid::Uuid::new_v4().simple()));
    let stage_dir = crate::path_guard::ensure_private_staging_dir(&raw_stage_dir)?;
    let out_tmpl = stage_dir.join("stage_item.%(ext)s");

    let args = vec![
        "--no-playlist".into(),
        "--concurrent-fragments".into(),
        "8".into(),
        "--retries".into(),
        "8".into(),
        "--fragment-retries".into(),
        "8".into(),
        "--merge-output-format".into(),
        "mp4".into(),
        "-o".into(),
        out_tmpl.to_string_lossy().to_string(),
        video_item.url.clone(),
    ];

    let dl_res = crate::ytdlp::run_ytdlp_download_sandboxed(
        &args,
        &stage_dir,
        settings.isolation_mode,
        Vec::new(),
        cancel_rx,
        shutdown_rx,
        &mut on_progress,
    )
    .await;

    if let Err(e) = dl_res {
        std::fs::remove_dir_all(&stage_dir).ok();
        return Err(e);
    }

    on_progress(YtDlpProgress {
        percent: 0.0,
        downloaded_bytes: None,
        total_bytes: None,
        remaining_bytes: None,
        speed: None,
        eta: None,
        stage: "muxing".into(),
        stream_phase: "Verifying and publishing final file".into(),
    });

    let mut moved: Vec<PathBuf> = Vec::new();
    let stem = sanitize_filename(&format!("{} [{}]", parsed.title, parsed.post_id));
    for entry in std::fs::read_dir(&stage_dir)?.flatten() {
        let p = entry.path();
        if p.is_file() {
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("mp4")
                .to_string();
            if matches!(ext.as_str(), "part" | "ytdl" | "temp") {
                continue;
            }
            match crate::path_guard::publish_staged_file(&p, dest_dir, &stem, &ext) {
                Ok(target) => moved.push(target),
                Err(err) => {
                    std::fs::remove_dir_all(&stage_dir).ok();
                    return Err(err);
                }
            }
        }
    }
    std::fs::remove_dir_all(&stage_dir).ok();

    if moved.is_empty() {
        bail!("Reddit video download produced no output file");
    }
    let total_items = moved.len();
    Ok(BatchDownloadOutcome {
        files: moved,
        total_items,
        failed_items: Vec::new(),
        failed_media_items: Vec::new(),
    })
}
