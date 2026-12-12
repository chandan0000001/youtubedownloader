use std::sync::LazyLock;

use anyhow::{bail, Result};
use regex::Regex;
use url::Url;

use crate::models::InputKind;
use crate::net_guard::{normalize_host, validate_http_url_syntax};

static URL_LIKE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:[a-z][a-z0-9+.-]*://|javascript:|data:|file:|vbscript:)")
        .expect("valid regex")
});

const YOUTUBE_MAIN_HOSTS: [&str; 5] = [
    "youtube.com",
    "www.youtube.com",
    "m.youtube.com",
    "music.youtube.com",
    "youtube-nocookie.com",
];

fn is_youtube_main_host(host: &str) -> bool {
    YOUTUBE_MAIN_HOSTS.contains(&host) || host == "www.youtube-nocookie.com"
}

fn is_youtu_be_host(host: &str) -> bool {
    host == "youtu.be"
}

fn is_youtube_host(host: &str) -> bool {
    is_youtube_main_host(host) || is_youtu_be_host(host)
}

pub fn is_instagram_host(host: &str) -> bool {
    matches!(
        host,
        "instagram.com" | "www.instagram.com" | "m.instagram.com"
    )
}

fn is_twitter_host(host: &str) -> bool {
    matches!(
        host,
        "x.com"
            | "www.x.com"
            | "mobile.x.com"
            | "m.x.com"
            | "twitter.com"
            | "www.twitter.com"
            | "mobile.twitter.com"
            | "m.twitter.com"
            | "fxtwitter.com"
            | "vxtwitter.com"
            | "fixupx.com"
    )
}

pub fn is_valid_youtube_video_id(id: &str) -> bool {
    id.len() == 11
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn is_valid_youtube_playlist_id(id: &str) -> bool {
    (2..=128).contains(&id.len())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn non_empty_path_segments(url: &Url) -> Vec<&str> {
    url.path_segments()
        .map(|segs| segs.filter(|s| !s.is_empty()).collect())
        .unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeferredInstagramKind {
    Story,
    Highlight,
    ProfileOrCollection,
}

fn is_valid_ig_shortcode(code: &str) -> bool {
    (3..=64).contains(&code.len())
        && code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn is_valid_ig_username(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    !name.is_empty()
        && name.len() <= 40
        && !matches!(
            lower.as_str(),
            "p" | "reel"
                | "reels"
                | "tv"
                | "share"
                | "stories"
                | "explore"
                | "accounts"
                | "s"
                | "challenge"
                | "direct"
        )
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
}

/// Extract `(kind, shortcode)` for direct Instagram post/reel/TV URLs (`/p/<id>`, `/reel/<id>`,
/// `/reels/<id>`, `/tv/<id>`, or `/<user>/<kind>/<id>`). Returns `None` for `/share/...` URLs
/// so share tokens are never mistaken for media shortcodes.
pub fn extract_instagram_post_parts(raw: &str) -> Option<(String, String)> {
    let parsed = validate_http_url_syntax(raw.trim()).ok()?;
    let host = normalize_host(parsed.host_str()?);
    if !is_instagram_host(&host) {
        return None;
    }
    let segs = non_empty_path_segments(&parsed);
    match segs.as_slice() {
        [kind, code] => {
            let k = kind.to_ascii_lowercase();
            (matches!(k.as_str(), "reel" | "reels" | "p" | "tv") && is_valid_ig_shortcode(code))
                .then(|| (k, (*code).to_string()))
        }
        [user, kind, code] => {
            let k = kind.to_ascii_lowercase();
            (is_valid_ig_username(user)
                && matches!(k.as_str(), "reel" | "reels" | "p" | "tv")
                && is_valid_ig_shortcode(code))
            .then(|| (k, (*code).to_string()))
        }
        _ => None,
    }
}

/// Returns `true` when the URL is an Instagram share link (`/share/<token>`,
/// `/share/p/<token>`, `/share/reel/<token>`, `/share/reels/<token>`, `/share/tv/<token>`).
pub fn is_instagram_share_url(raw: &str) -> bool {
    let Ok(parsed) = validate_http_url_syntax(raw.trim()) else {
        return false;
    };
    let host = normalize_host(parsed.host_str().unwrap_or(""));
    if !is_instagram_host(&host) {
        return false;
    }
    let segs = non_empty_path_segments(&parsed);
    match segs.as_slice() {
        [s, token] if s.eq_ignore_ascii_case("share") => is_valid_ig_shortcode(token),
        [s, kind, token] if s.eq_ignore_ascii_case("share") => {
            let k = kind.to_ascii_lowercase();
            matches!(k.as_str(), "reel" | "reels" | "p" | "tv") && is_valid_ig_shortcode(token)
        }
        _ => false,
    }
}

pub fn classify_deferred_instagram_url(url: &Url) -> Option<DeferredInstagramKind> {
    let segs = non_empty_path_segments(url);
    match segs.as_slice() {
        [s, rest @ ..] if s.eq_ignore_ascii_case("stories") => {
            if rest
                .first()
                .is_some_and(|seg| seg.eq_ignore_ascii_case("highlights"))
            {
                Some(DeferredInstagramKind::Highlight)
            } else {
                Some(DeferredInstagramKind::Story)
            }
        }
        [s, ..] if s.eq_ignore_ascii_case("s") => Some(DeferredInstagramKind::Story),
        [user, sub, ..] if is_valid_ig_username(user) && sub.eq_ignore_ascii_case("highlights") => {
            Some(DeferredInstagramKind::Highlight)
        }
        [user] if is_valid_ig_username(user) => Some(DeferredInstagramKind::ProfileOrCollection),
        [user, tab, ..]
            if is_valid_ig_username(user)
                && matches!(
                    tab.to_ascii_lowercase().as_str(),
                    "reels"
                        | "posts"
                        | "tagged"
                        | "saved"
                        | "followers"
                        | "following"
                        | "info"
                        | "guide"
                ) =>
        {
            Some(DeferredInstagramKind::ProfileOrCollection)
        }
        _ => None,
    }
}

pub fn deferred_instagram_error_message(kind: DeferredInstagramKind) -> String {
    match kind {
        DeferredInstagramKind::Story => "Instagram Stories are not supported in ProTube v0.1.6 yet (deferred feature). Public stories may be accessed externally via https://www.snapgram.io/instagram-story-downloader/ (open manually if desired; ProTube does not forward your URL or credentials, and external tools cannot access private stories).".to_string(),
        DeferredInstagramKind::Highlight => "Instagram Highlights are not supported in ProTube v0.1.6 yet (deferred feature).".to_string(),
        DeferredInstagramKind::ProfileOrCollection => "Instagram profile pictures, full profiles, and account tabs are not supported in ProTube v0.1.6 yet (deferred feature). Submit a specific /p/, /reel/, /reels/, /tv/, or /share/ post URL.".to_string(),
    }
}

fn is_instagram_post_url(url: &Url) -> bool {
    let raw = url.as_str();
    extract_instagram_post_parts(raw).is_some() || is_instagram_share_url(raw)
}

fn is_twitter_status_url(url: &Url) -> bool {
    let segs = non_empty_path_segments(url);
    if !(segs.len() == 3 || (segs.len() == 5 && matches!(segs[3], "photo" | "video"))) {
        return false;
    }
    let user = segs[0];
    let status = segs[1];
    let id = segs[2];
    if segs.len() == 5 && !segs[4].chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    !user.is_empty()
        && user.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && status.eq_ignore_ascii_case("status")
        && !id.is_empty()
        && id.len() <= 32
        && id.chars().all(|c| c.is_ascii_digit())
}

pub fn looks_like_url(raw: &str) -> bool {
    URL_LIKE_RE.is_match(raw.trim())
}

/// Strictly validate and classify a supported platform URL using structured URL parsing.
/// Rejects unsupported protocols, embedded credentials, arbitrary subdomains, malformed paths,
/// partial/oversized video IDs, and restricted network targets.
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
        if is_instagram_post_url(&parsed) {
            return Ok(InputKind::Instagram);
        }
        if let Some(deferred) = classify_deferred_instagram_url(&parsed) {
            bail!("{}", deferred_instagram_error_message(deferred));
        }
        bail!("Unsupported Instagram URL: expected a valid post, reel, TV, or share path like /p/<id>, /reel/<id>, /reels/<id>, /tv/<id>, or /share/<token>");
    }
    if is_twitter_host(&host) {
        if !is_twitter_status_url(&parsed) {
            bail!("Unsupported X/Twitter URL: expected a valid post path like /<user>/status/<id>");
        }
        return Ok(InputKind::Twitter);
    }
    if is_youtube_host(&host) {
        let segs = non_empty_path_segments(&parsed);
        let list_id = extract_youtube_playlist_id_from_url(&parsed, &host);
        let video_id = extract_youtube_video_id_from_url(&parsed, &host);

        if is_youtu_be_host(&host) {
            if segs.len() != 1 || video_id.is_none() {
                bail!("Invalid youtu.be URL: expected https://youtu.be/<11-char-id>");
            }
            if list_id.is_some() && segs.is_empty() {
                return Ok(InputKind::YoutubePlaylist);
            }
            return Ok(InputKind::YoutubeVideo);
        }

        // Strict path shapes on main youtube.com hosts
        match segs.as_slice() {
            ["playlist"] => {
                if list_id.is_some() {
                    return Ok(InputKind::YoutubePlaylist);
                }
                bail!("Invalid YouTube playlist URL: missing valid list= parameter");
            }
            ["watch"] => {
                if let Some(_vid) = video_id {
                    if host == "music.youtube.com" {
                        return Ok(InputKind::YoutubeMusic);
                    }
                    return Ok(InputKind::YoutubeVideo);
                }
                if list_id.is_some() && !parsed.query_pairs().any(|(k, _)| k == "v") {
                    return Ok(InputKind::YoutubePlaylist);
                }
                bail!("Invalid YouTube watch URL: expected a valid 11-character v= video ID");
            }
            ["shorts" | "embed" | "live", id] => {
                if is_valid_youtube_video_id(id) {
                    if host == "music.youtube.com" {
                        return Ok(InputKind::YoutubeMusic);
                    }
                    return Ok(InputKind::YoutubeVideo);
                }
                bail!("Invalid YouTube media ID '{id}': expected exact 11-character ID");
            }
            _ => {
                bail!("Unsupported YouTube path: expected /watch, /shorts/<id>, /embed/<id>, /live/<id>, or /playlist");
            }
        }
    }

    bail!("Unsupported domain '{host}': only YouTube, Instagram, and X/Twitter URLs are permitted");
}

/// Derive authoritative server-side platform source from a validated URL and validate whether a
/// client-supplied `requested_source` and playlist/override intent are consistent with it.
pub fn derive_authoritative_source(
    url: &str,
    requested_source: InputKind,
    has_playlist_request: bool,
) -> Result<InputKind> {
    let base = validate_and_classify_input(url)?;
    let has_list = has_playlist_param(url);

    let derived = match (base, requested_source) {
        (same, req) if same == req => same,
        // A watch?v=...&list=... URL is classified as Video/Music by default unless user chose playlist mode
        (InputKind::YoutubeVideo | InputKind::YoutubeMusic, InputKind::YoutubePlaylist)
            if has_list =>
        {
            InputKind::YoutubePlaylist
        }
        // Reject inconsistent platform spoofing (e.g. claiming Instagram for a YouTube URL)
        (actual, req) => {
            if has_playlist_request && matches!(req, InputKind::YoutubePlaylist) && !has_list {
                bail!("Playlist download requested for URL without a valid playlist list= ID");
            }
            bail!(
                "Client source '{:?}' conflicts with validated URL platform '{:?}'",
                req,
                actual
            );
        }
    };

    if has_playlist_request && derived != InputKind::YoutubePlaylist {
        bail!("Playlist options are only valid for YouTube playlist URLs");
    }

    Ok(derived)
}

pub fn has_playlist_param(raw: &str) -> bool {
    extract_youtube_playlist_id(raw).is_some()
}

fn extract_youtube_video_id_from_url(parsed: &Url, host: &str) -> Option<String> {
    let segs = non_empty_path_segments(parsed);
    if is_youtu_be_host(host) {
        if segs.len() == 1 && is_valid_youtube_video_id(segs[0]) {
            return Some(segs[0].to_string());
        }
        return None;
    }

    if !is_youtube_main_host(host) {
        return None;
    }

    match segs.as_slice() {
        ["watch"] => {
            let mut v_vals = parsed
                .query_pairs()
                .filter(|(k, _)| k == "v")
                .map(|(_, v)| v);
            let first = v_vals.next()?;
            if v_vals.next().is_some() {
                return None; // Reject ambiguous duplicate v= parameters
            }
            is_valid_youtube_video_id(&first).then(|| first.to_string())
        }
        ["shorts" | "embed" | "live", id] => {
            is_valid_youtube_video_id(id).then(|| (*id).to_string())
        }
        _ => None,
    }
}

fn extract_youtube_playlist_id_from_url(parsed: &Url, host: &str) -> Option<String> {
    if !is_youtube_host(host) {
        return None;
    }
    let id = parsed
        .query_pairs()
        .find(|(k, v)| k == "list" && !v.is_empty())
        .map(|(_, v)| v.to_string())?;
    is_valid_youtube_playlist_id(&id).then_some(id)
}

pub fn extract_youtube_video_id(raw: &str) -> Option<String> {
    let parsed = validate_http_url_syntax(raw.trim()).ok()?;
    let host = normalize_host(parsed.host_str()?);
    extract_youtube_video_id_from_url(&parsed, &host)
}

pub fn extract_youtube_playlist_id(raw: &str) -> Option<String> {
    let parsed = validate_http_url_syntax(raw.trim()).ok()?;
    let host = normalize_host(parsed.host_str()?);
    extract_youtube_playlist_id_from_url(&parsed, &host)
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

pub fn format_bytes_compact(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.2} GB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MB", b / MIB)
    } else if b >= KIB {
        format!("{:.0} KB", b / KIB)
    } else {
        format!("{bytes} B")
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
            validate_and_classify_input("https://www.youtube.com/shorts/dQw4w9WgXcQ").unwrap(),
            InputKind::YoutubeVideo
        );
        assert_eq!(
            validate_and_classify_input("https://www.youtube.com/live/dQw4w9WgXcQ").unwrap(),
            InputKind::YoutubeVideo
        );
        assert_eq!(
            validate_and_classify_input("https://www.youtube.com/embed/dQw4w9WgXcQ").unwrap(),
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
        assert_eq!(
            validate_and_classify_input("https://x.com/user/status/123456789/photo/1").unwrap(),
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
    fn test_reject_invalid_youtube_shapes_and_partial_ids() {
        // Too short or too long IDs (partial match traps)
        assert!(validate_and_classify_input("https://www.youtube.com/watch?v=short").is_err());
        assert!(
            validate_and_classify_input("https://www.youtube.com/watch?v=dQw4w9WgXcQEXTRA")
                .is_err()
        );
        assert!(
            validate_and_classify_input("https://www.youtube.com/shorts/dQw4w9WgXcQEXTRA").is_err()
        );
        assert!(validate_and_classify_input("https://youtu.be/dQw4w9WgXcQ/extra").is_err());
        assert!(validate_and_classify_input("https://youtu.be/dQw4w9WgXcQEXTRA").is_err());
        assert!(
            validate_and_classify_input("https://www.youtube.com/watch/extra?v=dQw4w9WgXcQ")
                .is_err()
        );
        assert!(
            validate_and_classify_input("https://www.youtube.com/shorts/dQw4w9WgXcQ/extra")
                .is_err()
        );
        assert!(validate_and_classify_input(
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&v=aaaaaaaaaaa"
        )
        .is_err());
        assert!(
            validate_and_classify_input("https://evil.youtube.com/watch?v=dQw4w9WgXcQ").is_err()
        );
        assert!(validate_and_classify_input("https://www.instagram.com/p/AB/extra").is_err());
        assert!(validate_and_classify_input("https://x.com/user/status/123456/retweets").is_err());
    }

    #[test]
    fn test_derive_authoritative_source_prevents_spoofing() {
        assert_eq!(
            derive_authoritative_source(
                "https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=PL12345",
                InputKind::YoutubePlaylist,
                true
            )
            .unwrap(),
            InputKind::YoutubePlaylist
        );
        assert!(derive_authoritative_source(
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            InputKind::Instagram,
            false
        )
        .is_err());
        assert!(derive_authoritative_source(
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            InputKind::YoutubePlaylist,
            true
        )
        .is_err());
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
