use std::path::{Path, PathBuf};
use std::process::Stdio;

use anyhow::{bail, Context, Result};
use serde_json::Value;
use tokio::process::Command;
use tokio::sync::watch;

use crate::models::{AppSettings, IsolationMode, IsolationTier};
use crate::net_guard::SsrfConnectProxy;
use crate::process::{
    cleanup_partial_artifacts, default_inactivity_timeout, default_metadata_timeout,
    run_bounded_output_sandboxed, run_streaming_lines_sandboxed,
};
use crate::sandbox::{probe_sandbox_capabilities, SandboxProfile, SubprocessSandboxSpec};

async fn maybe_attach_ssrf_proxy(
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
            bail!("Strict isolation refuses external --proxy override on yt-dlp.");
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
            tracing::warn!("Could not start SSRF guard proxy for yt-dlp: {err}");
            Ok(None)
        }
    }
}

fn build_ytdlp_sandbox_spec(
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
pub struct YtDlpProgress {
    pub percent: f32,
    pub downloaded_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    pub remaining_bytes: Option<u64>,
    pub speed: Option<String>,
    pub eta: Option<String>,
    pub stage: String,
    pub stream_phase: String,
}

pub async fn check_ytdlp_available() -> bool {
    Command::new("yt-dlp")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn apply_cookie_args(args: &mut Vec<String>, settings: &AppSettings) {
    match settings.cookie_source.as_str() {
        "file" => {
            let p = settings.cookie_file_path.trim();
            if !p.is_empty() && Path::new(p).exists() {
                args.push("--cookies".into());
                args.push(p.to_string());
            }
        }
        "chrome" | "brave" | "firefox" | "chromium" => {
            args.push("--cookies-from-browser".into());
            args.push(settings.cookie_source.clone());
        }
        _ => {}
    }
}

pub fn cookie_readonly_paths(settings: &AppSettings) -> Vec<PathBuf> {
    if settings.cookie_source == "file" {
        let p = settings.cookie_file_path.trim();
        if !p.is_empty() && Path::new(p).exists() {
            return vec![PathBuf::from(p)];
        }
    }
    Vec::new()
}

pub async fn run_ytdlp_json(args: &[String]) -> Result<Value> {
    run_ytdlp_json_sandboxed(args, IsolationMode::Auto, Vec::new()).await
}

pub async fn run_ytdlp_json_sandboxed(
    args: &[String],
    mode: IsolationMode,
    readonly_paths: Vec<PathBuf>,
) -> Result<Value> {
    let caps = probe_sandbox_capabilities();
    let scratch_dir = crate::paths::protube_temp_dir().join("inspect_scratch");
    std::fs::create_dir_all(&scratch_dir).ok();

    let mut cmd = Command::new("yt-dlp");
    cmd.arg("--ignore-config")
        .arg("--no-remote-components")
        .arg("--no-warnings")
        .arg("--no-exec");
    let proxy_guard =
        maybe_attach_ssrf_proxy(&mut cmd, args, caps.user_netns_supported, mode).await?;
    cmd.args(args);

    let spec = build_ytdlp_sandbox_spec(&scratch_dir, proxy_guard.as_ref(), mode, readonly_paths)?;
    let (stdout, _stderr) =
        run_bounded_output_sandboxed(cmd, default_metadata_timeout(), None, None, Some(&spec))
            .await
            .map_err(|e| anyhow::anyhow!("yt-dlp error: {e}"))?;

    let parsed: Value =
        serde_json::from_str(stdout.trim()).context("parse yt-dlp JSON metadata")?;
    Ok(parsed)
}

pub async fn run_ytdlp_download<F>(
    args: &[String],
    work_dir: &Path,
    cancel_rx: watch::Receiver<bool>,
    shutdown_rx: watch::Receiver<bool>,
    on_progress: F,
) -> Result<()>
where
    F: FnMut(YtDlpProgress),
{
    let _ = run_ytdlp_download_sandboxed(
        args,
        work_dir,
        IsolationMode::Auto,
        Vec::new(),
        cancel_rx,
        shutdown_rx,
        on_progress,
    )
    .await?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub async fn run_ytdlp_download_sandboxed<F>(
    args: &[String],
    work_dir: &Path,
    mode: IsolationMode,
    readonly_paths: Vec<PathBuf>,
    cancel_rx: watch::Receiver<bool>,
    shutdown_rx: watch::Receiver<bool>,
    mut on_progress: F,
) -> Result<IsolationTier>
where
    F: FnMut(YtDlpProgress),
{
    let caps = probe_sandbox_capabilities();
    let mut cmd = Command::new("yt-dlp");
    let is_audio_extract = args.iter().any(|a| a == "-x");
    cmd.arg("--ignore-config")
        .arg("--no-remote-components")
        .arg("--newline")
        .arg("--progress")
        .arg("--no-colors")
        .arg("--no-exec");
    let proxy_guard =
        maybe_attach_ssrf_proxy(&mut cmd, args, caps.user_netns_supported, mode).await?;
    cmd.arg("--progress-template")
        .arg("download:DL_PROG|%(progress._percent_str)s|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress._speed_str)s|%(progress._eta_str)s|%(progress.status)s|%(progress.fragment_index)s|%(progress.fragment_count)s")
        .args(args);

    let spec = build_ytdlp_sandbox_spec(work_dir, proxy_guard.as_ref(), mode, readonly_paths)?;
    let tier = crate::sandbox::enforce_policy_preflight(spec.mode, true)?;

    let mut current_phase = if is_audio_extract {
        "Audio Track".to_string()
    } else {
        "Downloading".to_string()
    };
    let mut seen_first_dest = false;
    let mut rejected_live_or_upcoming = false;

    let res = run_streaming_lines_sandboxed(
        cmd,
        default_inactivity_timeout(),
        cancel_rx,
        shutdown_rx,
        Some(&spec),
        |text| {
            if text.contains("does not pass filter") || text.contains("Rejected") {
                rejected_live_or_upcoming = true;
            }
            if text.contains("[download] Destination:") {
                let lower = text.to_lowercase();
                if is_audio_extract
                    || (lower.contains(".f")
                        && (lower.contains(".m4a")
                            || lower.contains(".webm")
                            || lower.contains(".opus"))
                        && seen_first_dest)
                {
                    current_phase = "Audio Track".into();
                } else if lower.contains(".mp4") || lower.contains(".webm") {
                    current_phase = if !seen_first_dest {
                        "Video Track".into()
                    } else {
                        "Audio Track".into()
                    };
                }
                seen_first_dest = true;
            } else if text.contains("[Merger]") {
                current_phase = "FFmpeg Merging".into();
                on_progress(YtDlpProgress {
                    percent: 0.0,
                    downloaded_bytes: None,
                    total_bytes: None,
                    remaining_bytes: Some(0),
                    speed: None,
                    eta: None,
                    stage: "muxing".into(),
                    stream_phase: current_phase.clone(),
                });
                return;
            } else if text.contains("[EmbedThumbnail]") || text.contains("[Metadata]") {
                current_phase = if text.contains("[EmbedThumbnail]") {
                    "Embedding thumbnail"
                } else {
                    "Writing metadata"
                }
                .into();
                on_progress(YtDlpProgress {
                    percent: 0.0,
                    downloaded_bytes: None,
                    total_bytes: None,
                    remaining_bytes: None,
                    speed: None,
                    eta: None,
                    stage: "muxing".into(),
                    stream_phase: current_phase.clone(),
                });
                return;
            } else if text.contains("[ExtractAudio]") || text.contains("[ffmpeg]") {
                current_phase = if args.iter().any(|a| a == "wav") {
                    "WAV conversion"
                } else if args.iter().any(|a| a == "m4a") {
                    "M4A conversion"
                } else {
                    "MP3 conversion"
                }
                .into();
                on_progress(YtDlpProgress {
                    percent: 0.0,
                    downloaded_bytes: None,
                    total_bytes: None,
                    remaining_bytes: Some(0),
                    speed: None,
                    eta: None,
                    stage: "muxing".into(),
                    stream_phase: current_phase.clone(),
                });
                return;
            }

            if let Some(prog) = parse_progress_line(text, &current_phase) {
                on_progress(prog);
            }
        },
    )
    .await;

    if let Err(err) = res {
        cleanup_partial_artifacts(work_dir);
        if rejected_live_or_upcoming {
            bail!(
                "Blocked: active livestreams and upcoming premieres cannot be downloaded until they finish"
            );
        }
        bail!("yt-dlp download failed: {err}");
    }

    Ok(tier)
}

fn parse_opt_u64(raw: &str) -> Option<u64> {
    let t = raw.trim();
    if t.is_empty() || t == "NA" || t == "None" || t == "N/A" {
        return None;
    }
    t.parse::<u64>()
        .ok()
        .or_else(|| t.parse::<f64>().ok().map(|v| v.max(0.0) as u64))
}

fn parse_progress_line(line: &str, phase: &str) -> Option<YtDlpProgress> {
    let rest = line.strip_prefix("DL_PROG|")?;
    let parts: Vec<&str> = rest.split('|').collect();
    if parts.len() < 7 {
        return None;
    }

    let pct_str = parts[0].trim().trim_end_matches('%').trim();
    let downloaded_bytes = parse_opt_u64(parts[1]);
    let total_exact = parse_opt_u64(parts[2]);
    let total_est = parse_opt_u64(parts[3]);
    let total_bytes = total_exact.or(total_est);
    let remaining_bytes = match (total_bytes, downloaded_bytes) {
        (Some(tot), Some(dl)) => Some(tot.saturating_sub(dl)),
        _ => None,
    };

    let percent = pct_str
        .parse::<f32>()
        .unwrap_or_else(|_| match (downloaded_bytes, total_bytes) {
            (Some(dl), Some(tot)) if tot > 0 => ((dl as f32) / (tot as f32)) * 100.0,
            _ => 0.0,
        })
        .clamp(0.0, 100.0);

    let speed_raw = parts[4].trim();
    let speed = if speed_raw.is_empty()
        || speed_raw == "N/A"
        || speed_raw == "Unknown"
        || speed_raw == "NA"
    {
        None
    } else {
        Some(speed_raw.to_string())
    };

    let eta_raw = parts[5].trim();
    let eta = if eta_raw.is_empty() || eta_raw == "N/A" || eta_raw == "Unknown" || eta_raw == "NA" {
        None
    } else {
        Some(eta_raw.to_string())
    };

    let status_raw = parts[6].trim();
    let stage = if status_raw == "finished" {
        "muxing".to_string()
    } else {
        "downloading".to_string()
    };

    let frag_idx = parts.get(7).and_then(|s| parse_opt_u64(s));
    let frag_cnt = parts.get(8).and_then(|s| parse_opt_u64(s));
    let stream_phase = match (frag_idx, frag_cnt) {
        (Some(idx), Some(cnt)) if cnt > 1 => format!("{phase} · Chunk {idx}/{cnt}"),
        _ => phase.to_string(),
    };

    Some(YtDlpProgress {
        percent,
        downloaded_bytes,
        total_bytes,
        remaining_bytes,
        speed,
        eta,
        stage,
        stream_phase,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_progress_line_with_chunks_and_bytes() {
        let p = parse_progress_line(
            "DL_PROG| 45.2%|45200000|100000000|NA| 8.20MiB/s|00:07|downloading|12|38",
            "Video Track",
        )
        .unwrap();
        assert!((p.percent - 45.2).abs() < 0.01);
        assert_eq!(p.downloaded_bytes, Some(45_200_000));
        assert_eq!(p.total_bytes, Some(100_000_000));
        assert_eq!(p.remaining_bytes, Some(54_800_000));
        assert_eq!(p.speed.as_deref(), Some("8.20MiB/s"));
        assert_eq!(p.eta.as_deref(), Some("00:07"));
        assert_eq!(p.stage, "downloading");
        assert_eq!(p.stream_phase, "Video Track · Chunk 12/38");
    }

    #[test]
    fn test_parse_progress_line_estimates_missing_fields_and_finished_stage() {
        let p = parse_progress_line(
            "DL_PROG|NA|500|NA|1000.0|Unknown|NA|finished",
            "Audio Track",
        )
        .unwrap();
        assert!((p.percent - 50.0).abs() < 0.01);
        assert_eq!(p.total_bytes, Some(1000));
        assert_eq!(p.remaining_bytes, Some(500));
        assert!(p.speed.is_none());
        assert!(p.eta.is_none());
        assert_eq!(p.stage, "muxing");
        assert_eq!(p.stream_phase, "Audio Track");

        assert!(parse_progress_line("other output line", "Video").is_none());
        assert!(parse_progress_line("DL_PROG|only|two", "Video").is_none());
    }
}
