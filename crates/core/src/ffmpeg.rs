use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{bail, Result};
use tokio::process::Command;
use tokio::sync::watch;

use crate::models::IsolationMode;
use crate::process::{run_bounded_output_sandboxed, run_streaming_lines_sandboxed};
use crate::sandbox::{SandboxProfile, SubprocessSandboxSpec};

fn airgapped_spec(stage_dir: &Path, readonly: Vec<PathBuf>) -> SubprocessSandboxSpec {
    SubprocessSandboxSpec {
        profile: SandboxProfile::AirgappedMediaTool,
        stage_dir: stage_dir.to_path_buf(),
        readonly_paths: readonly,
        mode: IsolationMode::Auto,
    }
}

pub async fn check_ffmpeg_available() -> bool {
    Command::new("ffmpeg")
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .map(|s| s.success())
        .unwrap_or(false)
}

pub async fn run_ffmpeg(args: &[&str]) -> Result<String> {
    let scratch = crate::paths::protube_temp_dir().join("ffmpeg_scratch");
    std::fs::create_dir_all(&scratch).ok();
    run_ffmpeg_in_stage(args, &scratch, Vec::new()).await
}

pub async fn run_ffmpeg_in_stage(
    args: &[&str],
    stage_dir: &Path,
    readonly: Vec<PathBuf>,
) -> Result<String> {
    let mut cmd = Command::new("ffmpeg");
    cmd.arg("-y")
        .arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .args(args);

    let spec = airgapped_spec(stage_dir, readonly);
    let (stdout, _stderr) =
        run_bounded_output_sandboxed(cmd, Duration::from_secs(300), None, None, Some(&spec))
            .await
            .map_err(|e| {
                let msg = e.to_string();
                anyhow::anyhow!("ffmpeg failed: {msg}")
            })?;
    Ok(stdout)
}

pub async fn embed_audio_metadata(
    input_file: &Path,
    title: &str,
    artist: Option<&str>,
    thumbnail_path: Option<&Path>,
) -> Result<()> {
    let Some(ext) = input_file.extension().and_then(|e| e.to_str()) else {
        return Ok(());
    };
    let ext_lower = ext.to_lowercase();
    if ext_lower == "wav" {
        return Ok(());
    }

    let tmp_out = input_file.with_extension(format!("tagged.{ext_lower}"));
    let mut args: Vec<String> = vec![
        "-protocol_whitelist".into(),
        "file,pipe".into(),
        "-i".into(),
        input_file.to_string_lossy().to_string(),
    ];

    let has_thumb =
        thumbnail_path.is_some_and(|p| p.exists()) && matches!(ext_lower.as_str(), "mp3" | "m4a");
    if let Some(thumb) = thumbnail_path {
        if has_thumb {
            args.extend([
                "-protocol_whitelist".into(),
                "file,pipe".into(),
                "-i".into(),
                thumb.to_string_lossy().to_string(),
                "-map".into(),
                "0:a".into(),
                "-map".into(),
                "1:v".into(),
                "-c:a".into(),
                "copy".into(),
                "-c:v".into(),
                "mjpeg".into(),
                "-disposition:v:0".into(),
                "attached_pic".into(),
            ]);
        }
    }
    if !has_thumb {
        args.extend(["-c".into(), "copy".into()]);
    }

    args.extend(["-metadata".into(), format!("title={title}")]);
    if let Some(a) = artist {
        if !a.trim().is_empty() {
            args.extend(["-metadata".into(), format!("artist={a}")]);
        }
    }
    if ext_lower == "m4a" {
        args.extend(["-f".into(), "mp4".into()]);
    }
    args.push(tmp_out.to_string_lossy().to_string());

    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let stage_dir = input_file.parent().unwrap_or_else(|| Path::new("."));
    let mut ro = vec![input_file.to_path_buf()];
    if let Some(thumb) = thumbnail_path.filter(|p| p.exists()) {
        ro.push(thumb.to_path_buf());
    }
    match run_ffmpeg_in_stage(&arg_refs, stage_dir, ro).await {
        Ok(_) if tmp_out.exists() => {
            if let Err(e) = std::fs::rename(&tmp_out, input_file) {
                std::fs::remove_file(&tmp_out).ok();
                bail!("failed to finalize tagged audio file: {e}");
            }
        }
        Ok(_) => {
            std::fs::remove_file(&tmp_out).ok();
        }
        Err(e) => {
            std::fs::remove_file(&tmp_out).ok();
            if crate::storage_coord::is_disk_full_anyhow(&e) {
                return Err(e);
            }
        }
    }
    Ok(())
}

fn is_mp4_compatible_audio_codec(codec: Option<&str>) -> bool {
    let Some(c) = codec.map(|s| s.trim().to_ascii_lowercase()) else {
        return false;
    };
    c.starts_with("mp4a")
        || c == "aac"
        || c == "mp3"
        || c == "mp2"
        || c == "ac-3"
        || c == "ac3"
        || c == "ec-3"
        || c == "eac3"
        || c == "alac"
}

/// Mux separately downloaded YouTube video + audio tracks into a single MP4 file.
/// Copies the video stream losslessly (`-c:v copy`) and copies compatible audio
/// (AAC/M4A/MP3) or transcodes Opus/Vorbis audio to AAC 192k for universal playback.
#[allow(clippy::too_many_arguments)]
pub async fn merge_video_and_audio(
    video_path: &Path,
    audio_path: &Path,
    output_path: &Path,
    video_codec: Option<&str>,
    audio_codec: Option<&str>,
    cancel_rx: watch::Receiver<bool>,
    shutdown_rx: watch::Receiver<bool>,
) -> Result<()> {
    let mut cmd = Command::new("ffmpeg");
    cmd.arg("-y")
        .arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .arg("-protocol_whitelist")
        .arg("file,pipe")
        .arg("-i")
        .arg(video_path)
        .arg("-protocol_whitelist")
        .arg("file,pipe")
        .arg("-i")
        .arg(audio_path)
        .arg("-map")
        .arg("0:v:0")
        .arg("-map")
        .arg("1:a:0");

    let audio_copy = is_mp4_compatible_audio_codec(audio_codec)
        || audio_path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("m4a"));

    let _ = video_codec;
    cmd.args(["-c:v", "copy"]);
    if audio_copy {
        cmd.args(["-c:a", "copy"]);
    } else {
        cmd.args(["-c:a", "aac", "-b:a", "192k"]);
    }

    cmd.args(["-movflags", "+faststart"]).arg(output_path);

    let stage_dir = output_path.parent().unwrap_or_else(|| Path::new("."));
    let mut ro = vec![video_path.to_path_buf(), audio_path.to_path_buf()];
    if let Some(p) = video_path.parent() {
        ro.push(p.to_path_buf());
    }
    if let Some(p) = audio_path.parent() {
        ro.push(p.to_path_buf());
    }
    let spec = airgapped_spec(stage_dir, ro);

    run_streaming_lines_sandboxed(
        cmd,
        Duration::from_secs(600),
        cancel_rx,
        shutdown_rx,
        Some(&spec),
        |_line| {},
    )
    .await
    .map_err(|e| anyhow::anyhow!("ffmpeg video+audio merge failed: {e}"))?;

    if !output_path.exists() {
        bail!("ffmpeg finished but merged MP4 file is missing");
    }
    Ok(())
}

/// Remux a single non-MP4 progressive stream into an MP4 container.
pub async fn remux_to_mp4(
    input_path: &Path,
    output_path: &Path,
    cancel_rx: watch::Receiver<bool>,
    shutdown_rx: watch::Receiver<bool>,
) -> Result<()> {
    let mut cmd = Command::new("ffmpeg");
    cmd.arg("-y")
        .arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .arg("-protocol_whitelist")
        .arg("file,pipe")
        .arg("-i")
        .arg(input_path)
        .args(["-c", "copy", "-movflags", "+faststart"])
        .arg(output_path);

    let stage_dir = output_path.parent().unwrap_or_else(|| Path::new("."));
    let mut ro = vec![input_path.to_path_buf()];
    if let Some(p) = input_path.parent() {
        ro.push(p.to_path_buf());
    }
    let spec = airgapped_spec(stage_dir, ro);

    run_streaming_lines_sandboxed(
        cmd,
        Duration::from_secs(300),
        cancel_rx,
        shutdown_rx,
        Some(&spec),
        |_line| {},
    )
    .await
    .map_err(|e| anyhow::anyhow!("ffmpeg remux failed: {e}"))?;

    if !output_path.exists() {
        bail!("ffmpeg remux finished but output MP4 is missing");
    }
    Ok(())
}

/// Inspect the actual `(width, height)` of the primary video stream using `ffprobe`.
pub async fn probe_video_dimensions(path: &Path) -> Option<(u32, u32)> {
    let mut cmd = Command::new("ffprobe");
    cmd.args([
        "-v",
        "error",
        "-select_streams",
        "v:0",
        "-show_entries",
        "stream=width,height",
        "-of",
        "csv=p=0:s=x",
    ])
    .arg(path);

    let stage_dir = path.parent().unwrap_or_else(|| Path::new("."));
    let spec = airgapped_spec(stage_dir, vec![path.to_path_buf()]);
    let (stdout, _stderr) =
        run_bounded_output_sandboxed(cmd, Duration::from_secs(15), None, None, Some(&spec))
            .await
            .ok()?;
    let line = stdout.lines().next()?.trim();
    let (w_str, h_str) = line.split_once('x')?;
    let w: u32 = w_str.trim().parse().ok()?;
    let h: u32 = h_str.trim().parse().ok()?;
    if w > 0 && h > 0 {
        Some((w, h))
    } else {
        None
    }
}
