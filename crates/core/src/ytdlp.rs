use std::path::Path;
use std::process::Stdio;

use anyhow::{bail, Context, Result};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::watch;

use crate::models::AppSettings;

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

pub async fn run_ytdlp_json(args: &[String]) -> Result<Value> {
    let mut cmd = Command::new("yt-dlp");
    cmd.arg("--ignore-config")
        .arg("--no-warnings")
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let output = cmd.output().await.context("failed to run yt-dlp (is yt-dlp installed?)")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("yt-dlp error: {}", summarize_ytdlp_error(&stderr));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: Value = serde_json::from_str(stdout.trim()).context("parse yt-dlp JSON metadata")?;
    Ok(parsed)
}

pub async fn run_ytdlp_download<F>(
    args: &[String],
    mut cancel_rx: watch::Receiver<bool>,
    mut on_progress: F,
) -> Result<()>
where
    F: FnMut(YtDlpProgress),
{
    let mut cmd = Command::new("yt-dlp");
    cmd.arg("--ignore-config")
        .arg("--newline")
        .arg("--no-colors")
        .arg("--progress-template")
        .arg("download:DL_PROG|%(progress._percent_str)s|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress._speed_str)s|%(progress._eta_str)s|%(progress.status)s")
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd.spawn().context("failed to spawn yt-dlp")?;
    let stdout = child.stdout.take().context("capture yt-dlp stdout")?;
    let stderr = child.stderr.take().context("capture yt-dlp stderr")?;

    let mut out_lines = BufReader::new(stdout).lines();
    let stderr_handle = tokio::spawn(async move {
        let mut lines = BufReader::new(stderr).lines();
        let mut buf = Vec::new();
        while let Ok(Some(line)) = lines.next_line().await {
            buf.push(line);
        }
        buf.join("\n")
    });

    let mut current_phase = "Downloading".to_string();
    let mut seen_first_dest = false;

    loop {
        tokio::select! {
            changed = cancel_rx.changed() => {
                if changed.is_ok() && *cancel_rx.borrow() {
                    child.kill().await.ok();
                    bail!("Cancelled by user");
                }
            }
            line = out_lines.next_line() => {
                match line {
                    Ok(Some(text)) => {
                        if text.contains("[download] Destination:") {
                            let lower = text.to_lowercase();
                            if lower.contains(".f") && (lower.contains(".m4a") || lower.contains(".webm") || lower.contains(".opus")) && seen_first_dest {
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
                                percent: 99.0,
                                downloaded_bytes: None,
                                total_bytes: None,
                                remaining_bytes: Some(0),
                                speed: None,
                                eta: None,
                                stage: "muxing".into(),
                                stream_phase: current_phase.clone(),
                            });
                            continue;
                        } else if text.contains("[ExtractAudio]") || text.contains("[ffmpeg]") {
                            current_phase = "FFmpeg Audio Encode".into();
                            on_progress(YtDlpProgress {
                                percent: 99.0,
                                downloaded_bytes: None,
                                total_bytes: None,
                                remaining_bytes: Some(0),
                                speed: None,
                                eta: None,
                                stage: "muxing".into(),
                                stream_phase: current_phase.clone(),
                            });
                            continue;
                        }

                        if let Some(prog) = parse_progress_line(&text, &current_phase) {
                            on_progress(prog);
                        }
                    }
                    Ok(None) => break,
                    Err(e) => bail!("yt-dlp stdout read error: {e}"),
                }
            }
        }
    }

    let status = child.wait().await.context("wait for yt-dlp")?;
    let stderr_text = stderr_handle.await.unwrap_or_default();
    if !status.success() {
        bail!("yt-dlp download failed: {}", summarize_ytdlp_error(&stderr_text));
    }
    Ok(())
}

fn parse_opt_u64(raw: &str) -> Option<u64> {
    let t = raw.trim();
    if t.is_empty() || t == "NA" || t == "None" || t == "N/A" {
        return None;
    }
    t.parse::<u64>().ok().or_else(|| t.parse::<f64>().ok().map(|v| v.max(0.0) as u64))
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

    let percent = pct_str.parse::<f32>().unwrap_or_else(|_| {
        match (downloaded_bytes, total_bytes) {
            (Some(dl), Some(tot)) if tot > 0 => ((dl as f32) / (tot as f32)) * 100.0,
            _ => 0.0,
        }
    }).clamp(0.0, 100.0);

    let speed_raw = parts[4].trim();
    let speed = if speed_raw.is_empty() || speed_raw == "N/A" || speed_raw == "Unknown" || speed_raw == "NA" {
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

    Some(YtDlpProgress {
        percent,
        downloaded_bytes,
        total_bytes,
        remaining_bytes,
        speed,
        eta,
        stage,
        stream_phase: phase.to_string(),
    })
}

pub fn summarize_ytdlp_error(stderr: &str) -> String {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    for line in lines.iter().rev() {
        if line.starts_with("ERROR:") {
            return line.trim_start_matches("ERROR:").trim().to_string();
        }
    }
    lines.last().copied().unwrap_or("Unknown yt-dlp error").to_string()
}
