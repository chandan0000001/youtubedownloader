use anyhow::{bail, Result};

use crate::detector::format_duration;
use crate::models::{AppSettings, InspectResult, SearchResultItem};
use crate::youtube::default_audio_options;
use crate::ytdlp::{apply_cookie_args, run_ytdlp_json};

pub async fn search_youtube(
    query: &str,
    limit: usize,
    settings: &AppSettings,
) -> Result<InspectResult> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        bail!("Search query cannot be empty");
    }
    let count = limit.clamp(1, 15);
    let search_expr = format!("ytsearch{count}:{trimmed}");

    let mut args = vec![
        "--flat-playlist".into(),
        "--dump-single-json".into(),
        "--skip-download".into(),
    ];
    apply_cookie_args(&mut args, settings);
    args.push(search_expr);

    let info = run_ytdlp_json(&args).await?;
    let entries = info["entries"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("No results found for '{trimmed}'"))?;

    let mut results = Vec::new();
    for (idx, entry) in entries.iter().enumerate() {
        let id = entry["id"].as_str().unwrap_or("").to_string();
        if id.is_empty() {
            continue;
        }
        let title = entry["title"]
            .as_str()
            .unwrap_or("Unknown Track")
            .to_string();
        let duration_seconds = entry["duration"].as_f64().map(|d| d.max(0.0) as u64);
        let thumbnail = entry["thumbnails"]
            .as_array()
            .and_then(|arr| arr.last())
            .and_then(|t| t["url"].as_str())
            .map(ToString::to_string)
            .or_else(|| Some(format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg")));

        results.push(SearchResultItem {
            index: idx + 1,
            id: id.clone(),
            title,
            url: format!("https://www.youtube.com/watch?v={id}"),
            channel: entry["channel"]
                .as_str()
                .or_else(|| entry["uploader"].as_str())
                .map(ToString::to_string),
            duration_seconds,
            duration_text: format_duration(duration_seconds),
            thumbnail,
        });
    }

    if results.is_empty() {
        bail!("No results found for '{trimmed}'");
    }

    Ok(InspectResult::Search {
        query: trimmed.to_string(),
        results,
        audio_formats: default_audio_options(None),
    })
}
