use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{bail, Result};
use tokio::process::Command;

use crate::process::run_bounded_output;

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
    let mut cmd = Command::new("ffmpeg");
    cmd.arg("-y")
        .arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .args(args);

    let (stdout, _stderr) = run_bounded_output(cmd, Duration::from_secs(300), None, None)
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
    args.push(tmp_out.to_string_lossy().to_string());

    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    if run_ffmpeg(&arg_refs).await.is_ok() && tmp_out.exists() {
        if let Err(e) = std::fs::rename(&tmp_out, input_file) {
            std::fs::remove_file(&tmp_out).ok();
            bail!("failed to finalize tagged audio file: {e}");
        }
    } else {
        std::fs::remove_file(&tmp_out).ok();
    }
    Ok(())
}
