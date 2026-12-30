use protube_core::detector::{
    derive_authoritative_source, parse_index_selection, sanitize_filename,
    validate_and_classify_input,
};
use protube_core::models::InputKind;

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
    assert!(validate_and_classify_input("https://www.youtube.com/watch?v=short").is_err());
    assert!(
        validate_and_classify_input("https://www.youtube.com/watch?v=dQw4w9WgXcQEXTRA").is_err()
    );
    assert!(
        validate_and_classify_input("https://www.youtube.com/shorts/dQw4w9WgXcQEXTRA").is_err()
    );
    assert!(validate_and_classify_input("https://youtu.be/dQw4w9WgXcQ/extra").is_err());
    assert!(validate_and_classify_input("https://youtu.be/dQw4w9WgXcQEXTRA").is_err());
    assert!(
        validate_and_classify_input("https://www.youtube.com/watch/extra?v=dQw4w9WgXcQ").is_err()
    );
    assert!(
        validate_and_classify_input("https://www.youtube.com/shorts/dQw4w9WgXcQ/extra").is_err()
    );
    assert!(validate_and_classify_input(
        "https://www.youtube.com/watch?v=dQw4w9WgXcQ&v=aaaaaaaaaaa"
    )
    .is_err());
    assert!(validate_and_classify_input("https://evil.youtube.com/watch?v=dQw4w9WgXcQ").is_err());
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
        validate_and_classify_input("https://youtube.com.evil.com/watch?v=dQw4w9WgXcQ").is_err()
    );
    assert!(validate_and_classify_input("https://notyoutube.com/watch?v=dQw4w9WgXcQ").is_err());
    assert!(validate_and_classify_input("https://evil.com/?next=youtube.com").is_err());
    assert!(
        validate_and_classify_input("https://user:pass@www.youtube.com/watch?v=dQw4w9WgXcQ")
            .is_err()
    );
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

#[test]
fn test_reddit_url_classification() {
    assert_eq!(
        validate_and_classify_input("https://www.reddit.com/r/Odisha/comments/1yvp8bk/puri_and_the_enchantment_of_the_full_moon/").unwrap(),
        InputKind::Reddit
    );
    assert_eq!(
        validate_and_classify_input("https://www.reddit.com/r/Btechtards/s/ELEnpQkpaw").unwrap(),
        InputKind::Reddit
    );
    assert_eq!(
        validate_and_classify_input("https://redd.it/1yvp8bk").unwrap(),
        InputKind::Reddit
    );
    assert!(validate_and_classify_input("https://www.reddit.com/r/Odisha/").is_err());
    assert!(validate_and_classify_input("https://www.reddit.com/").is_err());
    assert!(validate_and_classify_input("https://reddit.com.evil.com/r/test/s/abc123").is_err());
}
