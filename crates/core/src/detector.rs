use std::sync::LazyLock;

use anyhow::{bail, Result};
use regex::Regex;
use url::Url;

use crate::models::InputKind;
use crate::net_guard::{normalize_host, validate_http_url_syntax};

static YT_VIDEO_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^https?://(?:(?:www|m|music)\.)?(?:youtube\.com|youtube-nocookie\.com)/(?:watch\?(?:.*&)?v=|shorts/|embed/|live/)([a-zA-Z0-9_-]{11})|^https?://youtu\.be/([a-zA-Z0-9_-]{11})",
    )
    .expect("valid regex")
});

static URL_LIKE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:[a-z][a-z0-9+.-]*://|javascript:|data:|file:|vbscript:)")
        .expect("valid regex")
});

fn is_exact_or_subdomain(host: &str, domain: &str) -> bool {
    host == domain || host.ends_with(&format!(".{domain}"))
}

fn is_youtube_host(host: &str) -> bool {
    is_exact_or_subdomain(host, "youtube.com")
        || is_exact_or_subdomain(host, "youtu.be")
        || is_exact_or_subdomain(host, "youtube-nocookie.com")
}

fn is_instagram_host(host: &str) -> bool {
    is_exact_or_subdomain(host, "instagram.com")
}

fn is_twitter_host(host: &str) -> bool {
    is_exact_or_subdomain(host, "x.com")
        || is_exact_or_subdomain(host, "twitter.com")
        || is_exact_or_subdomain(host, "fxtwitter.com")
        || is_exact_or_subdomain(host, "vxtwitter.com")
        || is_exact_or_subdomain(host, "fixupx.com")
}

fn is_instagram_post_url(url: &Url) -> bool {
    let Some(mut segments) = url.path_segments() else {
        return false;
    };
    let Some(kind) = segments.next() else {
        return false;
    };
    let Some(code) = segments.next() else {
        return false;
    };
    matches!(kind, "reel" | "reels" | "p" | "tv")
        && !code.is_empty()
        && code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn is_twitter_status_url(url: &Url) -> bool {
    let Some(mut segments) = url.path_segments() else {
        return false;
    };
    let Some(user) = segments.next() else {
        return false;
    };
    let Some(status) = segments.next() else {
        return false;
    };
    let Some(id) = segments.next() else {
        return false;
    };
    !user.is_empty()
        && status == "status"
        && !id.is_empty()
        && id.chars().all(|c| c.is_ascii_digit())
}

pub fn looks_like_url(raw: &str) -> bool {
    URL_LIKE_RE.is_match(raw.trim())
}

/// Strictly validate and classify a supported platform URL.
/// Rejects unsupported protocols, embedded credentials, lookalike domains, and restricted network targets.
pub fn validate_and_classify_input(raw: &str) -> Result<InputKind> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("Input cannot be empty");
    }

    if !looks_like_url(trimmed) {
        bail!("Enter a supported URL beginning with http:// or https://");
    }

    let parsed: Url = validate_http_url_syntax(trimmed)?;
    let host = normalize_host(parsed.host_str().unwrap_or(""));

    if is_instagram_host(&host) {
        if !is_instagram_post_url(&parsed) {
            bail!("Unsupported Instagram URL: expected a post, reel, or video URL");
        }
        return Ok(InputKind::Instagram);
    }
    if is_twitter_host(&host) {
        if !is_twitter_status_url(&parsed) {
            bail!("Unsupported X/Twitter URL: expected a post URL containing /status/ followed by an ID");
        }
        return Ok(InputKind::Twitter);
    }
    if is_youtube_host(&host) {
        let has_list = extract_youtube_playlist_id(trimmed).is_some();
        let has_v = extract_youtube_video_id(trimmed).is_some();

        if has_list && (parsed.path().starts_with("/playlist") || !has_v) {
            return Ok(InputKind::YoutubePlaylist);
        }
        if has_v && host == "music.youtube.com" {
            return Ok(InputKind::YoutubeMusic);
        }
        if has_v {
            return Ok(InputKind::YoutubeVideo);
        }
        bail!("Unsupported YouTube URL: expected a video or playlist URL");
    }

    bail!("Unsupported domain '{host}': only YouTube, Instagram, and X/Twitter URLs are permitted");
}

pub fn has_playlist_param(raw: &str) -> bool {
    extract_youtube_playlist_id(raw).is_some()
}

pub fn extract_youtube_video_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let parsed = validate_http_url_syntax(trimmed).ok()?;
    let host = normalize_host(parsed.host_str()?);
    if !is_youtube_host(&host) {
        return None;
    }
    if host == "youtu.be" || host.ends_with(".youtu.be") {
        let seg = parsed.path_segments()?.next()?;
        if seg.len() == 11
            && seg
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Some(seg.to_string());
        }
    }
    if let Some((_, val)) = parsed.query_pairs().find(|(k, _)| k == "v") {
        if val.len() == 11
            && val
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Some(val.to_string());
        }
    }
    YT_VIDEO_RE.captures(trimmed).and_then(|c| {
        c.get(1)
            .or_else(|| c.get(2))
            .map(|m| m.as_str().to_string())
    })
}

pub fn extract_youtube_playlist_id(raw: &str) -> Option<String> {
    let parsed = validate_http_url_syntax(raw.trim()).ok()?;
    let host = normalize_host(parsed.host_str()?);
    if !is_youtube_host(&host) {
        return None;
    }
    let id = parsed
        .query_pairs()
        .find(|(k, v)| k == "list" && !v.is_empty())
        .map(|(_, v)| v.to_string())?;
    id.chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        .then_some(id)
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
    let base: String = if trimmed.is_empty() {
        "media".to_string()
    } else {
        trimmed.chars().take(120).collect()
    };

    // Guard against Windows reserved device filenames (CON, PRN, AUX, NUL, COM1..9, LPT1..9)
    let upper = base.to_ascii_uppercase();
    let stem_upper = upper.split('.').next().unwrap_or("");
    let is_win_reserved = matches!(
        stem_upper,
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );
    if is_win_reserved {
        format!("_{base}")
    } else {
        base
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
pub fn parse_index_selection(expr: &str, max_len: usize) -> Result<Vec<usize>> {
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
                bail!("Range '{p}' is out of bounds (1..={max_len})");
            }
            for i in start..=end {
                if !out.contains(&i) {
                    out.push(i);
                }
            }
        } else {
            let idx: usize = p.parse()?;
            if idx == 0 || idx > max_len {
                bail!("Index '{idx}' is out of bounds (1..={max_len})");
            }
            if !out.contains(&idx) {
                out.push(idx);
            }
        }
    }

    if out.is_empty() {
        bail!("No valid indices selected");
    }
    out.sort_unstable();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_classify_valid_platforms() {
        assert_eq!(
            validate_and_classify_input("https://www.youtube.com/watch?v=dQw4w9WgXcQ").unwrap(),
            InputKind::YoutubeVideo
        );
        assert_eq!(
            validate_and_classify_input("https://youtu.be/dQw4w9WgXcQ").unwrap(),
            InputKind::YoutubeVideo
        );
        assert_eq!(
            validate_and_classify_input("https://www.youtube.com/playlist?list=PL123456").unwrap(),
            InputKind::YoutubePlaylist
        );
        assert_eq!(
            validate_and_classify_input("https://music.youtube.com/watch?v=dQw4w9WgXcQ").unwrap(),
            InputKind::YoutubeMusic
        );
        assert_eq!(
            validate_and_classify_input("https://www.instagram.com/reel/ABC123/").unwrap(),
            InputKind::Instagram
        );
        assert_eq!(
            validate_and_classify_input("https://x.com/user/status/123456789").unwrap(),
            InputKind::Twitter
        );
        assert!(validate_and_classify_input("blinding lights the weeknd").is_err());
        assert!(validate_and_classify_input("https://youtube.com").is_err());
        assert!(validate_and_classify_input("https://youtube.com/watch").is_err());
        assert!(validate_and_classify_input("https://www.instagram.com").is_err());
        assert!(validate_and_classify_input("https://x.com").is_err());
        assert!(validate_and_classify_input("https://twitter.com/user").is_err());
    }

    #[test]
    fn test_reject_lookalike_and_malicious_urls() {
        assert!(
            validate_and_classify_input("https://youtube.com.evil.com/watch?v=dQw4w9WgXcQ")
                .is_err()
        );
        assert!(validate_and_classify_input("https://notyoutube.com/watch?v=dQw4w9WgXcQ").is_err());
        assert!(validate_and_classify_input("https://evil.com/?next=youtube.com").is_err());
        assert!(validate_and_classify_input(
            "https://user:pass@www.youtube.com/watch?v=dQw4w9WgXcQ"
        )
        .is_err());
        assert!(validate_and_classify_input("file:///etc/passwd").is_err());
        assert!(validate_and_classify_input("javascript:alert(1)").is_err());
        assert!(validate_and_classify_input("http://127.0.0.1:8080/admin").is_err());
        assert!(validate_and_classify_input("http://169.254.169.254/latest/meta-data").is_err());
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
        assert_eq!(
            sanitize_filename("Hello/World:Test?*"),
            "Hello_World_Test__"
        );
        assert_eq!(sanitize_filename("..."), "media");
        assert_eq!(sanitize_filename("CON"), "_CON");
        assert_eq!(sanitize_filename("nul.txt"), "_nul.txt");
    }
}
