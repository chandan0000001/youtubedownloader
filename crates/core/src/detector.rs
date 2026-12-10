use regex::Regex;
use std::sync::LazyLock;
use url::Url;

use crate::models::InputKind;

static YT_VIDEO_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:youtube\.com/(?:watch\?(?:.*&)?v=|shorts/|embed/|live/)|youtu\.be/)([a-zA-Z0-9_-]{11})")
        .expect("valid regex")
});

static YT_PLAYLIST_ID_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)[?&]list=([a-zA-Z0-9_-]+)").expect("valid regex"));

static IG_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^https?://(?:www\.|m\.)?instagram\.com/").expect("valid regex")
});

static X_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^https?://(?:www\.|mobile\.|m\.)?(?:twitter\.com|x\.com|fxtwitter\.com|vxtwitter\.com)/")
        .expect("valid regex")
});

pub fn classify_input(raw: &str) -> InputKind {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return InputKind::SearchQuery;
    }

    if IG_RE.is_match(trimmed) {
        return InputKind::Instagram;
    }
    if X_RE.is_match(trimmed) {
        return InputKind::Twitter;
    }

    let lower = trimmed.to_lowercase();
    if let Ok(parsed) = Url::parse(trimmed) {
        let host = parsed.host_str().unwrap_or("").to_lowercase();
        let is_yt_host = host.contains("youtube.com") || host == "youtu.be" || host.ends_with(".youtu.be");
        if is_yt_host {
            let has_list = parsed.query_pairs().any(|(k, v)| k == "list" && !v.is_empty());
            let is_explicit_playlist = parsed.path().starts_with("/playlist")
                || (has_list && extract_youtube_video_id(trimmed).is_none())
                || (has_list && !lower.contains("start_radio=1") && !lower.contains("list=rd"));

            if parsed.path().starts_with("/playlist") || (has_list && extract_youtube_video_id(trimmed).is_none()) {
                return InputKind::YoutubePlaylist;
            }
            if host.starts_with("music.youtube.") {
                return if is_explicit_playlist {
                    InputKind::YoutubePlaylist
                } else {
                    InputKind::YoutubeMusic
                };
            }
            if is_explicit_playlist && !parsed.query_pairs().any(|(k, _)| k == "v") {
                return InputKind::YoutubePlaylist;
            }
            // If URL has both v= and non-RD list=, let caller/inspect check or treat as playlist when /playlist
            if parsed.path().starts_with("/playlist") {
                return InputKind::YoutubePlaylist;
            }
            return InputKind::YoutubeVideo;
        }
    }

    if lower.starts_with("http://") || lower.starts_with("https://") {
        if lower.contains("youtube.com") || lower.contains("youtu.be") {
            if lower.contains("/playlist") || (YT_PLAYLIST_ID_RE.is_match(trimmed) && !YT_VIDEO_RE.is_match(trimmed)) {
                return InputKind::YoutubePlaylist;
            }
            if lower.contains("music.youtube.com") {
                return InputKind::YoutubeMusic;
            }
            return InputKind::YoutubeVideo;
        }
    }

    InputKind::SearchQuery
}

pub fn has_playlist_param(raw: &str) -> bool {
    YT_PLAYLIST_ID_RE.is_match(raw.trim())
}

pub fn extract_youtube_video_id(raw: &str) -> Option<String> {
    YT_VIDEO_RE
        .captures(raw.trim())
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

pub fn extract_youtube_playlist_id(raw: &str) -> Option<String> {
    YT_PLAYLIST_ID_RE
        .captures(raw.trim())
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

pub fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "media".to_string()
    } else {
        trimmed.chars().take(120).collect()
    }
}

pub fn format_duration(seconds: Option<u64>) -> String {
    match seconds {
        None => "Unknown".to_string(),
        Some(0) => "00:00".to_string(),
        Some(s) => {
            let h = s / 3600;
            let m = (s % 3600) / 60;
            let sec = s % 60;
            if h > 0 {
                format!("{h}:{m:02}:{sec:02}")
            } else {
                format!("{m:02}:{sec:02}")
            }
        }
    }
}

/// Parse playlist selection expressions such as "all", "1-5,8,10-12" into 1-based sorted unique indices.
pub fn parse_index_selection(expr: &str, max_len: usize) -> anyhow::Result<Vec<usize>> {
    let trimmed = expr.trim().to_lowercase();
    if trimmed.is_empty() || trimmed == "all" || trimmed == "*" {
        return Ok((1..=max_len).collect());
    }

    let mut out = Vec::new();
    for part in trimmed.split(',') {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        if let Some((start_s, end_s)) = p.split_once('-') {
            let start: usize = start_s.trim().parse()?;
            let end: usize = end_s.trim().parse()?;
            if start == 0 || end == 0 || start > end || end > max_len {
                anyhow::bail!("Range '{p}' is out of bounds (1..={max_len})");
            }
            for i in start..=end {
                if !out.contains(&i) {
                    out.push(i);
                }
            }
        } else {
            let idx: usize = p.parse()?;
            if idx == 0 || idx > max_len {
                anyhow::bail!("Index '{idx}' is out of bounds (1..={max_len})");
            }
            if !out.contains(&idx) {
                out.push(idx);
            }
        }
    }

    if out.is_empty() {
        anyhow::bail!("No valid indices selected");
    }
    out.sort_unstable();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_classify_input() {
        assert_eq!(
            classify_input("https://www.youtube.com/watch?v=dQw4w9WgXcQ"),
            InputKind::YoutubeVideo
        );
        assert_eq!(
            classify_input("https://www.youtube.com/playlist?list=PL123456"),
            InputKind::YoutubePlaylist
        );
        assert_eq!(
            classify_input("https://music.youtube.com/watch?v=dQw4w9WgXcQ"),
            InputKind::YoutubeMusic
        );
        assert_eq!(
            classify_input("https://www.instagram.com/reel/ABC123/"),
            InputKind::Instagram
        );
        assert_eq!(
            classify_input("https://x.com/user/status/123456789"),
            InputKind::Twitter
        );
        assert_eq!(
            classify_input("blinding lights the weeknd"),
            InputKind::SearchQuery
        );
    }

    #[test]
    fn test_parse_index_selection() {
        assert_eq!(parse_index_selection("all", 3).unwrap(), vec![1, 2, 3]);
        assert_eq!(parse_index_selection("1-3,5", 6).unwrap(), vec![1, 2, 3, 5]);
        assert!(parse_index_selection("0-2", 5).is_err());
        assert!(parse_index_selection("1-10", 5).is_err());
    }

    #[test]
    fn test_sanitize_filename() {
        assert_eq!(sanitize_filename("Hello/World:Test?*"), "Hello_World_Test__");
        assert_eq!(sanitize_filename("..."), "media");
    }
}
