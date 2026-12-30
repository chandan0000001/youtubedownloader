use std::time::Duration;

use anyhow::bail;
use protube_core::detector::{extract_instagram_post_parts, sanitize_filename};
use protube_core::gallerydl::{
    classify_instagram_error, parse_gallerydl_dump_json, validate_instagram_cookie_str,
    InstagramFailureKind,
};
use protube_core::instagram::{
    canonicalize_post_url, extract_via_page_data_sjs, parse_embed_html_for_items,
    parse_graphql_node, parse_page_data_sjs_for_items, resolve_canonical_instagram_target,
    resolve_share_url_inner, split_stem_ext as ig_split_stem_ext,
};
use protube_core::models::{AppSettings, DownloadMediaType, PlaylistItem};
use protube_core::playlist::{
    download_playlist_items, run_playlist_workers, PlaylistProgressAggregator,
};
use protube_core::twitter::{
    infer_x_image_ext_and_orig_url, parse_fxtwitter, parse_vxtwitter,
    split_stem_ext as x_split_stem_ext,
};
use protube_core::youtube::{
    check_live_or_premiere_allowed, map_dimensions_to_tier_label, youtube_video_selector,
};
use protube_core::ytdlp::parse_progress_line;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::watch;

// ─── X / Twitter tests ────────────────────────────────────────────────────────

#[test]
fn test_parse_vxtwitter_and_fxtwitter_payloads() {
    let vx = json!({
        "user_screen_name": "dev_user",
        "text": "Demo clip post",
        "media_extended": [
            { "type": "video", "url": "https://video.twimg.com/clip.mp4", "thumbnail_url": "https://pbs.twimg.com/thumb.jpg" },
            { "type": "image", "url": "https://pbs.twimg.com/img.jpg" }
        ]
    });
    let (title, author, items) = parse_vxtwitter(&vx, "12345").unwrap();
    assert_eq!(title, "Demo clip post");
    assert_eq!(author.as_deref(), Some("dev_user"));
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].kind, "video");
    assert_eq!(items[0].filename, "x_12345_1.mp4");
    assert_eq!(items[1].kind, "photo");
    assert_eq!(items[1].filename, "x_12345_2.jpg");

    let fx = json!({
        "tweet": {
            "author": { "screen_name": "fx_user" },
            "text": "FX post",
            "media": {
                "all": [
                    { "type": "gif", "url": "https://video.twimg.com/anim.mp4" }
                ]
            }
        }
    });
    let (_, fx_author, fx_items) = parse_fxtwitter(&fx, "999").unwrap();
    assert_eq!(fx_author.as_deref(), Some("fx_user"));
    assert_eq!(fx_items.len(), 1);
    assert_eq!(fx_items[0].kind, "gif");
    assert_eq!(
        x_split_stem_ext("x_post.webm"),
        ("x_post".into(), "webm".into())
    );

    let (png_ext, orig_url) =
        infer_x_image_ext_and_orig_url("https://pbs.twimg.com/media/AbCdEf?format=png&name=large");
    assert_eq!(png_ext, "png");
    assert!(orig_url.contains("name=orig"));

    let fx_multi_bitrate = json!({
        "tweet": {
            "author": { "screen_name": "hd_user" },
            "text": "Multi bitrate",
            "media": {
                "all": [
                    {
                        "type": "video",
                        "url": "https://video.twimg.com/low.mp4",
                        "formats": [
                            { "container": "mp4", "bitrate": 832000, "url": "https://video.twimg.com/low.mp4" },
                            { "container": "mp4", "bitrate": 2176000, "url": "https://video.twimg.com/hd1080.mp4" }
                        ]
                    },
                    {
                        "type": "gif",
                        "url": "https://video.twimg.com/tweet_video/loop.mp4"
                    }
                ]
            }
        }
    });
    let (_, _, hd_items) = parse_fxtwitter(&fx_multi_bitrate, "777").unwrap();
    assert_eq!(hd_items[0].url, "https://video.twimg.com/hd1080.mp4");
    assert_eq!(hd_items[1].kind, "gif");
    assert!(hd_items[1].filename.ends_with(".mp4"));
}

// ─── YouTube video & playlist tests ───────────────────────────────────────────

#[test]
fn test_youtube_selector_prefers_chunked_separate_video_audio_and_exact_res() {
    let (sel_720, sort_720) = youtube_video_selector(720);
    assert!(sel_720.contains("bestvideo[width<=720][aspect_ratio<1][protocol^=m3u8]+bestaudio"));
    assert!(sel_720.contains("bestvideo[height<=720][protocol^=m3u8]+bestaudio"));
    assert!(sel_720.contains("bestvideo[width<=720][aspect_ratio<1]+bestaudio"));
    assert!(sel_720.contains("bestvideo[height<=720]+bestaudio"));
    assert_eq!(sort_720, "res:720,ext:mp4:m4a");

    let (sel_2160, sort_2160) = youtube_video_selector(2160);
    assert!(sel_2160.contains("bestvideo[width<=2160][aspect_ratio<1][protocol^=m3u8]+bestaudio"));
    assert!(sel_2160.contains("bestvideo[height<=2160][protocol^=m3u8]+bestaudio"));
    assert_eq!(sort_2160, "res:2160,ext:mp4:m4a");
}

#[test]
fn test_map_dimensions_to_tier_label_handles_landscape_ultrawide_and_shorts() {
    assert_eq!(map_dimensions_to_tier_label(3840, 2160), Some("2160p"));
    assert_eq!(map_dimensions_to_tier_label(1920, 1080), Some("1080p"));
    assert_eq!(map_dimensions_to_tier_label(640, 360), Some("360p"));
    assert_eq!(map_dimensions_to_tier_label(1920, 800), Some("1080p"));
    assert_eq!(map_dimensions_to_tier_label(1080, 1920), Some("1080p"));
    assert_eq!(map_dimensions_to_tier_label(360, 640), Some("360p"));
}

#[test]
fn test_check_live_or_premiere_allowed_denies_active_allows_ended() {
    assert!(check_live_or_premiere_allowed(&json!({ "is_live": true })).is_err());
    assert!(check_live_or_premiere_allowed(&json!({ "live_status": "is_live" })).is_err());
    assert!(check_live_or_premiere_allowed(&json!({ "live_status": "is_upcoming" })).is_err());
    assert!(check_live_or_premiere_allowed(
        &json!({ "is_live": false, "live_status": "was_live" })
    )
    .is_ok());
    assert!(check_live_or_premiere_allowed(&json!({ "live_status": "not_live" })).is_ok());
}

#[test]
fn test_playlist_aggregator_never_regresses_downloaded_bytes_across_workers() {
    let mut agg = PlaylistProgressAggregator::new(3);
    agg.update_item(0, 50.0, 50_000_000, 100_000_000, 2_000_000.0);
    agg.last_emit = std::time::Instant::now() - Duration::from_secs(1);
    agg.update_item(1, 20.0, 40_000_000, 200_000_000, 3_000_000.0);
    let s1 = agg.snapshot("Track 2".into(), false);
    assert_eq!(s1.downloaded_bytes, Some(90_000_000));
    assert_eq!(s1.total_bytes, Some(300_000_000));
    assert_eq!(s1.speed.as_deref(), Some("4.77MiB/s"));

    agg.update_item(0, 80.0, 80_000_000, 100_000_000, 2_500_000.0);
    let s2 = agg.snapshot("Track 1".into(), false);
    assert_eq!(s2.downloaded_bytes, Some(120_000_000));
    assert!(s2.overall_percent > s1.overall_percent);
}

fn dummy_playlist_item(idx: usize) -> PlaylistItem {
    PlaylistItem {
        index: idx,
        id: format!("id_{idx}"),
        title: format!("Track {idx}"),
        url: format!("https://www.youtube.com/watch?v=dQw4w9WgX{idx:02}"),
        duration_seconds: Some(60),
        duration_text: "01:00".into(),
        channel: None,
        thumbnail: None,
    }
}

#[tokio::test]
async fn test_playlist_partial_failures_report_exact_counts() {
    let tmp = std::env::temp_dir().join(format!("protube_pl_p_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    let items: Vec<PlaylistItem> = (1..=5).map(dummy_playlist_item).collect();
    let (_c_tx, c_rx) = watch::channel(false);
    let (_s_tx, s_rx) = watch::channel(false);
    let dir = tmp.clone();

    let out = run_playlist_workers(
        items,
        2,
        c_rx,
        s_rx,
        |_| {},
        move |item, _, _, _| {
            let d = dir.clone();
            async move {
                if item.index == 2 || item.index == 4 {
                    bail!("video unavailable");
                }
                let f = d.join(format!("{}.mp4", item.index));
                std::fs::write(&f, b"ok")?;
                Ok(f)
            }
        },
    )
    .await
    .unwrap();

    assert_eq!(out.total_items, 5);
    assert_eq!(out.files.len(), 3);
    assert_eq!(out.failed_items.len(), 2);
    std::fs::remove_dir_all(&tmp).ok();
}

#[tokio::test]
async fn test_playlist_cancellation_awaits_running_tasks_and_returns_cancelled() {
    let tmp = std::env::temp_dir().join(format!("protube_pl_c_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    let items: Vec<PlaylistItem> = (1..=5).map(dummy_playlist_item).collect();
    let (c_tx, c_rx) = watch::channel(false);
    let (_s_tx, s_rx) = watch::channel(false);
    let dir = tmp.clone();

    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(30)).await;
        let _ = c_tx.send(true);
    });

    let res = run_playlist_workers(
        items,
        1,
        c_rx,
        s_rx,
        |_| {},
        move |item, _cancel, _shutdown, _| {
            let d = dir.clone();
            async move {
                tokio::time::sleep(Duration::from_millis(60)).await;
                let f = d.join(format!("{}.mp4", item.index));
                std::fs::write(&f, b"ok")?;
                Ok(f)
            }
        },
    )
    .await;

    assert!(res
        .unwrap_err()
        .to_string()
        .to_lowercase()
        .contains("cancelled"));
    std::fs::remove_dir_all(&tmp).ok();
}

#[cfg(unix)]
#[tokio::test]
async fn test_download_playlist_items_rejects_symlink_playlist_dir() {
    let tmp = std::env::temp_dir().join(format!("protube_pl_sym_{}", uuid::Uuid::new_v4()));
    let base = tmp.join("Downloads");
    let outside = tmp.join("Outside");
    std::fs::create_dir_all(&base).unwrap();
    std::fs::create_dir_all(&outside).unwrap();

    let pl_name = sanitize_filename("Attack Playlist");
    std::os::unix::fs::symlink(&outside, base.join(&pl_name)).unwrap();

    let (_c_tx, c_rx) = watch::channel(false);
    let (_s_tx, s_rx) = watch::channel(false);
    let settings = AppSettings::default();
    let res = download_playlist_items(
        "Attack Playlist",
        vec![dummy_playlist_item(1)],
        DownloadMediaType::Video,
        "720p",
        None,
        &base,
        &settings,
        c_rx,
        s_rx,
        |_| {},
    )
    .await;
    assert!(res.is_err());
    std::fs::remove_dir_all(&tmp).ok();
}

// ─── yt-dlp progress parser tests ─────────────────────────────────────────────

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

// ─── Instagram & gallery-dl tests ─────────────────────────────────────────────

#[test]
fn parses_mixed_carousel_preserving_order_and_skipping_preview_thumbnails() {
    let json = r#"[
        [2, {"post_shortcode": "Mix123", "username": "creator", "description": "Carousel sample", "count": 4}],
        [3, "https://cdn.example/s1.jpg", {"media_id": "101", "extension": "jpg", "filesize": 120000}],
        [3, "https://cdn.example/s2.mp4", {"media_id": "102", "extension": "mp4", "display_url": "https://cdn.example/s2_thumb.jpg", "filesize": 450000, "_http_headers": {"Referer": "https://www.instagram.com/", "Cookie": "secret=dropme"}}],
        [3, "https://cdn.example/s2_thumb.jpg", {"media_id": "102p", "extension": "jpg"}],
        [3, "https://cdn.example/s3.png", {"media_id": "103", "extension": "png", "filesize": 98000}],
        [3, "https://cdn.example/s4.mp4", {"media_id": "104", "extension": "mp4", "filesize": 510000}]
    ]"#;

    let post = parse_gallerydl_dump_json(json, "Mix123", "Fallback").unwrap();
    assert_eq!(post.shortcode, "Mix123");
    assert_eq!(post.author.as_deref(), Some("creator"));
    assert_eq!(post.items.len(), 4);
    assert_eq!(post.items[0].filename, "ig_Mix123_00001.jpg");
    assert_eq!(post.items[0].kind, "photo");
    assert_eq!(post.items[1].filename, "ig_Mix123_00002.mp4");
    assert_eq!(post.items[1].kind, "video");
    assert_eq!(
        post.items[1].http_headers,
        vec![("Referer".into(), "https://www.instagram.com/".into())]
    );
    assert_eq!(post.items[2].filename, "ig_Mix123_00003.png");
    assert_eq!(post.items[3].filename, "ig_Mix123_00004.mp4");
}

#[test]
fn rejects_incomplete_carousel_and_classifies_instagram_errors() {
    let incomplete = r#"[
        [2, {"post_shortcode": "Inc1", "count": 5}],
        [3, "https://cdn.example/1.jpg", {"media_id": "1", "extension": "jpg"}],
        [-1, {"error": "HttpError", "message": "429 Too Many Requests"}]
    ]"#;
    let err = parse_gallerydl_dump_json(incomplete, "Inc1", "Fallback")
        .unwrap_err()
        .to_string();
    assert!(err.contains("Incomplete extraction"));
    assert!(err.contains("429 Too Many Requests"));

    assert_eq!(
        classify_instagram_error("HTTP redirect to login page (/accounts/login/)"),
        InstagramFailureKind::AuthenticationRequired
    );
    assert_eq!(
        classify_instagram_error(
            "HttpError: '401 Unauthorized' for 'https://www.instagram.com/api/v1/media/4047612691783142175/info/'"
        ),
        InstagramFailureKind::AuthenticationRequired
    );
    assert_eq!(
        classify_instagram_error("HTTP 429 Too Many Requests"),
        InstagramFailureKind::RateLimited
    );
    assert_eq!(
        classify_instagram_error("This account is private"),
        InstagramFailureKind::PrivateContentDenied
    );
    assert_eq!(
        classify_instagram_error("HTTP 404 Not Found (post deleted)"),
        InstagramFailureKind::ContentUnavailable
    );
    assert_eq!(
        classify_instagram_error("Redirect to /challenge/ session expired"),
        InstagramFailureKind::SessionExpired
    );
    assert!(!InstagramFailureKind::RateLimited.should_retry_with_auth());
    assert!(!InstagramFailureKind::NetworkFailure.should_retry_with_auth());
    assert!(InstagramFailureKind::AuthenticationRequired.should_retry_with_auth());

    let guest_msg = InstagramFailureKind::AuthenticationRequired.format_user_error(
        "HttpError: '401 Unauthorized' for 'https://www.instagram.com/api/v1/media/4048405140587280773/info/'",
        false,
    );
    assert!(guest_msg.contains("This can also occur with public posts"));
    assert!(guest_msg.contains("Settings -> Instagram Auth"));
    assert!(!guest_msg.contains("HttpError"));
    assert!(!guest_msg.contains("/api/v1/media/"));

    let expired_msg =
        InstagramFailureKind::AuthenticationRequired.format_user_error("401 Unauthorized", true);
    assert!(expired_msg.contains("expired or invalid session"));
    assert!(expired_msg.contains("Settings -> Instagram Auth"));
}

#[test]
fn validates_netscape_instagram_cookies_and_rejects_missing_sessionid() {
    let good = "# Netscape HTTP Cookie File\n.instagram.com\tTRUE\t/\tTRUE\t1893456000\tsessionid\tabc123token\n";
    assert_eq!(validate_instagram_cookie_str(good).unwrap(), 1);

    let missing_session =
        "# Netscape HTTP Cookie File\n.instagram.com\tTRUE\t/\tTRUE\t1893456000\tcsrftoken\tzzz\n";
    assert!(validate_instagram_cookie_str(missing_session).is_err());

    let wrong_domain =
        "# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t1893456000\tsessionid\tabc123\n";
    assert!(validate_instagram_cookie_str(wrong_domain).is_err());
}

#[test]
fn test_parse_graphql_carousel_and_single_media() {
    let carousel = json!({
        "edge_sidecar_to_children": {
            "edges": [
                {
                    "node": {
                        "is_video": true,
                        "video_url": "https://cdn.example/v1.mp4",
                        "display_url": "https://cdn.example/t1.jpg"
                    }
                },
                {
                    "node": {
                        "is_video": false,
                        "display_url": "https://cdn.example/p2.png"
                    }
                }
            ]
        }
    });
    let mut items = Vec::new();
    let (missing_vid, exp) = parse_graphql_node(&carousel, "ABC123", &mut items);
    assert!(!missing_vid);
    assert_eq!(exp, Some(2));
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].kind, "video");
    assert_eq!(items[0].filename, "ig_ABC123_00001.mp4");
    assert_eq!(items[1].kind, "photo");
    assert_eq!(items[1].filename, "ig_ABC123_00002.png");

    let single = json!({
        "is_video": true,
        "video_url": "https://cdn.example/reel.mp4"
    });
    let mut single_items = Vec::new();
    let (missing, _) = parse_graphql_node(&single, "REEL99", &mut single_items);
    assert!(!missing);
    assert_eq!(single_items.len(), 1);
    assert_eq!(single_items[0].filename, "ig_REEL99_00001.mp4");
    assert_eq!(
        ig_split_stem_ext("my clip?.mp4"),
        ("my clip_".into(), "mp4".into())
    );
}

#[test]
fn test_reel_and_incomplete_carousel_never_fall_back_to_single_thumbnail() {
    let html_with_thumb_only = r#"
        <html><body>
        <img class="EmbeddedMediaImage" src="https://scontent.cdninstagram.com/v/thumb_only.jpg" />
        </body></html>
    "#;
    let reel_res = parse_embed_html_for_items(html_with_thumb_only, "REEL_XYZ", "reel");
    assert!(reel_res.items.is_empty());

    let photo_res = parse_embed_html_for_items(html_with_thumb_only, "PHOTO_XYZ", "p");
    assert_eq!(photo_res.items.len(), 1);
    assert_eq!(photo_res.items[0].kind, "photo");
    assert_eq!(photo_res.items[0].filename, "ig_PHOTO_XYZ_00001.jpg");
    assert!(!photo_res.incomplete_carousel);

    let incomplete_sidecar_html = r#"
        <script>var x = {"__typename":"GraphSidecar","carousel_media_count":4};</script>
        <img class="EmbeddedMediaImage" src="https://scontent.cdninstagram.com/v/cover.jpg" />
    "#;
    let inc = parse_embed_html_for_items(incomplete_sidecar_html, "SIDE_4", "p");
    assert!(inc.items.is_empty());
    assert!(inc.incomplete_carousel);

    let html_missing_video = r#"
        <script>window.__additionalDataLoaded('extra', {"shortcode_media":{"is_video":true,"video_url":null,"display_url":"https://scontent.cdninstagram.com/v/t.jpg"}});</script>
        <img class="EmbeddedMediaImage" src="https://scontent.cdninstagram.com/v/thumb_only.jpg" />
    "#;
    assert!(
        parse_embed_html_for_items(html_missing_video, "VID_NULL", "p")
            .items
            .is_empty()
    );
}

#[tokio::test]
async fn test_share_url_resolution_follows_canonical_redirect_and_html_meta() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 2048];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.contains("/share/GmTlUB_wr") {
                    let loc = format!("http://127.0.0.1:{port}/p/DgsAkxKGMsf/?utm_source=ig_web");
                    let resp = format!(
                        "HTTP/1.1 302 Found\r\nLocation: {loc}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                } else if req.contains("/p/DgsAkxKGMsf") {
                    assert!(
                        req.to_ascii_lowercase()
                            .contains("sec-fetch-mode: navigate"),
                        "expected Sec-Fetch-Mode: navigate header on share resolution"
                    );
                    let html = r#"<html><head><link rel="canonical" href="https://www.instagram.com/p/DgsAkxKGMsf/" /></head></html>"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
                        html.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                } else if req.contains("/share/htmltoken") {
                    let html = r#"<html><head><link rel="canonical" href="https://www.instagram.com/reel/HTMLREEL1/" /></head></html>"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
                        html.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                } else {
                    let _ = sock
                        .write_all(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        )
                        .await;
                }
            });
        }
    });

    let resolved =
        resolve_share_url_inner(&format!("http://127.0.0.1:{port}/share/GmTlUB_wr"), true)
            .await
            .unwrap();
    assert!(resolved.resolved_from_share);
    assert_eq!(resolved.post_kind, "p");
    assert_eq!(resolved.shortcode, "DgsAkxKGMsf");
    assert_eq!(
        resolved.canonical_url,
        "https://www.instagram.com/p/DgsAkxKGMsf/"
    );

    let resolved_html =
        resolve_share_url_inner(&format!("http://127.0.0.1:{port}/share/htmltoken"), true)
            .await
            .unwrap();
    assert_eq!(resolved_html.shortcode, "HTMLREEL1");
    assert_eq!(resolved_html.post_kind, "reel");
}

#[tokio::test]
async fn test_page_data_sjs_polaris_extracts_carousels_gating_and_ignores_img_index() {
    let resolved_idx =
        resolve_canonical_instagram_target("https://www.instagram.com/p/Dgu0wankfmF/?img_index=5");
    drop(resolved_idx);
    let (kind, sc) =
        extract_instagram_post_parts("https://www.instagram.com/p/Dgu0wankfmF/?img_index=5")
            .unwrap();
    assert_eq!(
        canonicalize_post_url(&kind, &sc),
        "https://www.instagram.com/p/Dgu0wankfmF/"
    );

    let carousel_html = format!(
        r#"<html><body><script type="application/json" data-sjs>{}</script></body></html>"#,
        json!({
            "require": [[ "RelayPrefetchedStreamCache", "next", [], {
                "__bbox": {
                    "result": {
                        "data": {
                            "xig_polaris_media": {
                                "if_not_gated_logged_out": {
                                    "media_type": 8,
                                    "user": { "username": "creator_name" },
                                    "caption": { "text": "Mixed carousel caption\nSecond line" },
                                    "carousel_media_count": 3,
                                    "carousel_media": [
                                        {
                                            "__typename": "XIGPolarisImageMedia",
                                            "media_type": 1,
                                            "display_uri": "https://cdn.example/crop_640.webp?stp=dst-jpg_e35_s640x640",
                                            "image_versions2": {
                                                "candidates": [
                                                    { "url": "https://cdn.example/full_1080x1440.webp?efg=original" },
                                                    { "url": "https://cdn.example/med_640.webp?stp=dst-jpg_e35_s640x640" },
                                                    { "url": "https://cdn.example/tiny_150.webp?stp=s150x150" }
                                                ]
                                            }
                                        },
                                        {
                                            "__typename": "XIGPolarisVideoMedia",
                                            "media_type": 2,
                                            "video_versions": [
                                                { "type": 101, "url": "https://cdn.example/slide2.mp4" }
                                            ],
                                            "image_versions2": {
                                                "candidates": [
                                                    { "url": "https://cdn.example/slide2_thumb.jpg", "width": 1080, "height": 1920 }
                                                ]
                                            }
                                        },
                                        {
                                            "__typename": "XIGPolarisImageMedia",
                                            "media_type": 1,
                                            "image_versions2": {
                                                "candidates": [
                                                    { "url": "https://cdn.example/slide3.jpg", "width": 1080, "height": 1350 }
                                                ]
                                            }
                                        }
                                    ]
                                }
                            }
                        }
                    }
                }
            }]]
        })
    );
    let parsed = parse_page_data_sjs_for_items(&carousel_html, "Dgu0wankfmF", "p");
    assert!(!parsed.incomplete_carousel);
    assert!(!parsed.saw_missing_video);
    assert_eq!(parsed.author.as_deref(), Some("creator_name"));
    assert_eq!(parsed.title.as_deref(), Some("Mixed carousel caption"));
    assert_eq!(parsed.items.len(), 3);
    assert_eq!(parsed.items[0].kind, "photo");
    assert_eq!(
        parsed.items[0].url,
        "https://cdn.example/full_1080x1440.webp?efg=original"
    );
    assert_eq!(parsed.items[0].filename, "ig_Dgu0wankfmF_00001.webp");
    assert_eq!(parsed.items[1].kind, "video");
    assert_eq!(parsed.items[1].url, "https://cdn.example/slide2.mp4");
    assert_eq!(parsed.items[1].filename, "ig_Dgu0wankfmF_00002.mp4");
    assert_eq!(parsed.items[2].kind, "photo");
    assert_eq!(parsed.items[2].filename, "ig_Dgu0wankfmF_00003.jpg");

    let missing_vid_html = format!(
        r#"<html><body><script data-sjs>{}</script></body></html>"#,
        json!({
            "xig_polaris_media": {
                "if_not_gated_logged_out": {
                    "media_type": 8,
                    "carousel_media": [
                        {
                            "__typename": "XIGPolarisVideoMedia",
                            "media_type": 2,
                            "video_versions": [],
                            "image_versions2": {
                                "candidates": [
                                    { "url": "https://cdn.example/cover_only.jpg", "width": 1080, "height": 1920 }
                                ]
                            }
                        }
                    ]
                }
            }
        })
    );
    let mv = parse_page_data_sjs_for_items(&missing_vid_html, "MIXBAD", "p");
    assert!(mv.saw_missing_video);
    assert!(mv.items.is_empty());

    let gated_html = r#"<html><script data-sjs>{"xig_polaris_media":{"if_not_gated_logged_out":null}}</script></html>"#;
    let gated = parse_page_data_sjs_for_items(gated_html, "GATED1", "p");
    assert!(gated.auth_gated);
    assert!(gated.items.is_empty());

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let doc_html = carousel_html.clone();
    tokio::spawn(async move {
        let Ok((mut sock, _)) = listener.accept().await else {
            return;
        };
        let mut buf = [0u8; 2048];
        let n = sock.read(&mut buf).await.unwrap_or(0);
        let req = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
        assert!(req.contains("sec-fetch-dest: document"));
        assert!(req.contains("sec-fetch-site: none"));
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{doc_html}",
            doc_html.len()
        );
        let _ = sock.write_all(resp.as_bytes()).await;
    });
    let doc_res = extract_via_page_data_sjs(
        &format!("http://127.0.0.1:{port}/p/Dgu0wankfmF/"),
        "Dgu0wankfmF",
        "p",
        true,
    )
    .await
    .unwrap();
    assert_eq!(doc_res.items.len(), 3);
}
