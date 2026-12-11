//! Local executable diagnostics. No package managers or network requests are used.
use serde::Serialize;
use std::time::Duration;
use tokio::process::Command;

#[derive(Debug, Serialize)]
pub struct Dependency {
    pub name: &'static str,
    pub ready: bool,
    pub detail: String,
    pub feature: &'static str,
}

async fn output(command: &str, args: &[&str]) -> Option<(bool, String)> {
    let mut cmd = Command::new(command);
    cmd.args(args).kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(8), cmd.output())
        .await
        .ok()?
        .ok()?;
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    Some((out.status.success(), text))
}

pub fn version_at_least(text: &str, minimum: &[u32]) -> bool {
    text.split_whitespace()
        .filter_map(|part| {
            let part = part.trim_start_matches('n');
            let values: Vec<u32> = part
                .split(['.', '-'])
                .take(3)
                .map(str::parse)
                .collect::<Result<_, _>>()
                .ok()?;
            (values.len() >= 2).then_some(values)
        })
        .any(|values| values.as_slice() >= minimum)
}

pub async fn check() -> Vec<Dependency> {
    let (yt, ff, probe, deno) = tokio::join!(
        output("yt-dlp", &["--version"]),
        output("ffmpeg", &["-version"]),
        output("ffprobe", &["-version"]),
        output("deno", &["--version"])
    );
    let yt_ready = yt
        .as_ref()
        .is_some_and(|(ok, s)| *ok && version_at_least(s, &[2025, 11, 12]));
    let mut result = vec![];
    for (name, value, ready, feature) in [
        ("yt-dlp", yt, yt_ready, "downloads"),
        (
            "ffmpeg",
            ff.clone(),
            ff.as_ref()
                .is_some_and(|(ok, s)| *ok && version_at_least(s, &[4, 4])),
            "media processing",
        ),
        (
            "ffprobe",
            probe.clone(),
            probe
                .as_ref()
                .is_some_and(|(ok, s)| *ok && version_at_least(s, &[4, 4])),
            "media verification",
        ),
        (
            "deno",
            deno.clone(),
            deno.as_ref()
                .is_some_and(|(ok, s)| *ok && version_at_least(s, &[2, 3, 0])),
            "YouTube JavaScript",
        ),
    ] {
        result.push(Dependency {
            name,
            ready,
            detail: value
                .map(|(_, s)| s.lines().next().unwrap_or("").to_string())
                .unwrap_or_else(|| "Missing, inaccessible, or timed out. Check PATH.".into()),
            feature,
        });
    }
    // With no URL yt-dlp prints its local component inventory and exits with usage status.
    let inventory = if yt_ready {
        output(
            "yt-dlp",
            &[
                "--ignore-config",
                "--no-remote-components",
                "--verbose",
                "--simulate",
            ],
        )
        .await
        .map(|(_, s)| s)
        .unwrap_or_default()
    } else {
        String::new()
    };
    result.push(Dependency {
        name: "yt-dlp-ejs",
        ready: inventory.contains("yt_dlp_ejs-"),
        detail: "Use an official bundled yt-dlp executable or a distribution with matching local yt-dlp-ejs. Remote components stay disabled.".into(),
        feature: "YouTube JavaScript",
    });
    result
}

pub async fn require_for_source(source: crate::models::InputKind) -> anyhow::Result<()> {
    let youtube = matches!(
        source,
        crate::models::InputKind::YoutubeVideo
            | crate::models::InputKind::YoutubeMusic
            | crate::models::InputKind::YoutubePlaylist
    );
    let missing: Vec<_> = check()
        .await
        .into_iter()
        .filter(|d| !d.ready && (youtube || d.feature != "YouTube JavaScript"))
        .map(|d| d.name)
        .collect();
    if !missing.is_empty() {
        anyhow::bail!("Missing or incompatible requirements: {}. Run protube --doctor and the installation assistant.", missing.join(", "));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_boundaries() {
        assert!(super::version_at_least("deno 2.3.0 (stable)", &[2, 3, 0]));
        assert!(!super::version_at_least("deno 2.2.9", &[2, 3, 0]));
        assert!(super::version_at_least("ffmpeg version n9.1", &[4, 4]));
        assert!(!super::version_at_least("not an executable", &[4, 4]));
    }
}
