use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc as StdArc;

use protube_core::chunked::{
    compute_chunk_ranges, download_direct_social_items_with_options,
    download_tracks_with_threshold_and_progress, parse_content_range_strict,
    parse_content_range_total, StreamTrackSpec, CHUNKED_THRESHOLD_BYTES, MAX_CHUNKS_PER_FILE,
};
use protube_core::models::SocialMediaItem;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::watch;
use uuid::Uuid;

#[test]
fn test_compute_chunk_ranges_threshold_and_coverage() {
    // <= 50 MB stays single unsplit range
    let r_small = compute_chunk_ranges(CHUNKED_THRESHOLD_BYTES);
    assert_eq!(r_small, vec![(0, CHUNKED_THRESHOLD_BYTES - 1)]);

    // > 50 MB splits into multiple chunks covering every byte cleanly
    let size_60m = 60 * 1024 * 1024;
    let r_60 = compute_chunk_ranges(size_60m);
    assert!(r_60.len() >= 7);
    assert_eq!(r_60.first().unwrap().0, 0);
    assert_eq!(r_60.last().unwrap().1, size_60m - 1);
    for w in r_60.windows(2) {
        assert_eq!(w[0].1 + 1, w[1].0);
    }

    // Large 2.5 GB video caps chunk count cleanly without explosion
    let size_2_5g = 2_560 * 1024 * 1024;
    let r_big = compute_chunk_ranges(size_2_5g);
    assert!(r_big.len() <= (MAX_CHUNKS_PER_FILE as usize) + 1);
    assert_eq!(r_big.first().unwrap().0, 0);
    assert_eq!(r_big.last().unwrap().1, size_2_5g - 1);
}

#[test]
fn test_parse_content_range_strict_and_total() {
    let cr = parse_content_range_strict("bytes 0-0/104857600").unwrap();
    assert_eq!((cr.start, cr.end, cr.total), (0, 0, 104_857_600));
    assert_eq!(parse_content_range_total("bytes 100-199/500"), Some(500));
    assert_eq!(parse_content_range_total("bytes 0-0/*"), None);
    assert!(parse_content_range_strict("bytes 200-100/500").is_none()); // inverted
    assert!(parse_content_range_strict("bytes 0-500/500").is_none()); // end >= total
    assert!(parse_content_range_strict("items 0-1/10").is_none()); // wrong unit
    assert!(parse_content_range_strict("invalid").is_none());
}

async fn spawn_range_test_server(payload: StdArc<Vec<u8>>, honor_ranges: bool) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let data = payload.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let Ok(n) = socket.read(&mut buf).await else {
                    return;
                };
                if n == 0 {
                    return;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                let range_hdr = req.lines().find_map(|line| {
                    let lower = line.to_ascii_lowercase();
                    lower
                        .strip_prefix("range:")
                        .map(|_| line.split_once(':').unwrap().1.trim().to_string())
                });

                if honor_ranges {
                    if let Some(r) = range_hdr {
                        if let Some(spec) = r.strip_prefix("bytes=") {
                            if let Some((s, e)) = spec.split_once('-') {
                                let start: usize = s.parse().unwrap_or(0);
                                let end: usize = e
                                    .parse::<usize>()
                                    .unwrap_or(data.len() - 1)
                                    .min(data.len() - 1);
                                if start <= end && start < data.len() {
                                    let slice = &data[start..=end];
                                    let hdr = format!(
                                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n",
                                        start,
                                        end,
                                        data.len(),
                                        slice.len()
                                    );
                                    let _ = socket.write_all(hdr.as_bytes()).await;
                                    let _ = socket.write_all(slice).await;
                                    return;
                                }
                            }
                        }
                    }
                }

                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    data.len()
                );
                let _ = socket.write_all(hdr.as_bytes()).await;
                let _ = socket.write_all(&data).await;
            });
        }
    });

    format!("http://127.0.0.1:{}/media.mp4", addr.port())
}

#[tokio::test]
async fn test_chunked_download_and_merge_integrity() {
    // Deterministic ~2.1 MB payload with a threshold of 512 KB -> exercises multi-chunk parallel workers + sequential merge!
    let payload_len = 2 * 1024 * 1024 + 13_579;
    let payload: Vec<u8> = (0..payload_len)
        .map(|i| ((i * 31 + 7) % 251) as u8)
        .collect();
    let payload_arc = StdArc::new(payload.clone());
    let url = spawn_range_test_server(payload_arc, true).await;

    let tmp = std::env::temp_dir().join(format!("protube_chunk_test_{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&tmp).unwrap();
    let dest = tmp.join("video.mp4");

    let spec = StreamTrackSpec {
        label: "Video Track".into(),
        url,
        headers: vec![],
        known_size: Some(payload_len as u64),
        ext: "mp4".into(),
        video_codec: Some("avc1".into()),
        audio_codec: None,
        dest_file: dest.clone(),
    };

    let (_ctx, cancel_rx) = watch::channel(false);
    let (_stx, shutdown_rx) = watch::channel(false);

    let outcomes = download_tracks_with_threshold_and_progress(
        vec![spec],
        &tmp,
        "Video Chunked".into(),
        cancel_rx,
        shutdown_rx,
        512 * 1024,
        true,
        |_| {},
    )
    .await
    .unwrap();

    assert_eq!(outcomes.len(), 1);
    assert!(outcomes[0].used_chunked);
    assert!(outcomes[0].chunk_count > 1);
    assert_eq!(outcomes[0].bytes_written, payload_len as u64);

    let on_disk = std::fs::read(&dest).unwrap();
    assert_eq!(on_disk, payload);

    std::fs::remove_dir_all(&tmp).ok();
}

#[tokio::test]
async fn test_parallel_split_video_and_audio_chunked_download() {
    let video_len = 2 * 1024 * 1024 + 4_096;
    let audio_len = 384 * 1024 + 512;
    let video_payload: Vec<u8> = (0..video_len).map(|i| ((i * 17 + 3) % 251) as u8).collect();
    let audio_payload: Vec<u8> = (0..audio_len).map(|i| ((i * 13 + 9) % 241) as u8).collect();

    let video_url = spawn_range_test_server(StdArc::new(video_payload.clone()), true).await;
    let audio_url = spawn_range_test_server(StdArc::new(audio_payload.clone()), true).await;

    let tmp = std::env::temp_dir().join(format!("protube_split_test_{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&tmp).unwrap();
    let v_dest = tmp.join("video_track.mp4");
    let a_dest = tmp.join("audio_track.m4a");

    let specs = vec![
        StreamTrackSpec {
            label: "Video Track".into(),
            url: video_url,
            headers: vec![],
            known_size: Some(video_len as u64),
            ext: "mp4".into(),
            video_codec: Some("avc1".into()),
            audio_codec: None,
            dest_file: v_dest.clone(),
        },
        StreamTrackSpec {
            label: "Audio Track".into(),
            url: audio_url,
            headers: vec![],
            known_size: Some(audio_len as u64),
            ext: "m4a".into(),
            video_codec: None,
            audio_codec: Some("mp4a.40.2".into()),
            dest_file: a_dest.clone(),
        },
    ];

    let (_ctx, cancel_rx) = watch::channel(false);
    let (_stx, shutdown_rx) = watch::channel(false);

    let outcomes = download_tracks_with_threshold_and_progress(
        specs,
        &tmp,
        "Video+Audio Chunked".into(),
        cancel_rx,
        shutdown_rx,
        512 * 1024,
        true,
        |_| {},
    )
    .await
    .unwrap();

    assert_eq!(outcomes.len(), 2);
    // Video (> 512 KB threshold) used chunked format + merge; Audio (< 512 KB) used single stream
    assert!(outcomes[0].used_chunked);
    assert!(outcomes[0].chunk_count > 1);
    assert!(!outcomes[1].used_chunked);
    assert_eq!(std::fs::read(&v_dest).unwrap(), video_payload);
    assert_eq!(std::fs::read(&a_dest).unwrap(), audio_payload);

    std::fs::remove_dir_all(&tmp).ok();
}

#[tokio::test]
async fn test_non_range_server_falls_back_to_single_stream() {
    let payload: Vec<u8> = (0..1_200_000).map(|i| (i % 239) as u8).collect();
    let url = spawn_range_test_server(StdArc::new(payload.clone()), false).await;

    let tmp = std::env::temp_dir().join(format!("protube_stream_test_{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&tmp).unwrap();
    let dest = tmp.join("video.mp4");

    let spec = StreamTrackSpec {
        label: "Video Track".into(),
        url,
        headers: vec![],
        known_size: Some(payload.len() as u64),
        ext: "mp4".into(),
        video_codec: None,
        audio_codec: None,
        dest_file: dest.clone(),
    };

    let (_ctx, cancel_rx) = watch::channel(false);
    let (_stx, shutdown_rx) = watch::channel(false);

    let outcomes = download_tracks_with_threshold_and_progress(
        vec![spec],
        &tmp,
        "Direct Stream".into(),
        cancel_rx,
        shutdown_rx,
        256 * 1024,
        true,
        |_| {},
    )
    .await
    .unwrap();

    assert_eq!(outcomes.len(), 1);
    assert!(!outcomes[0].used_chunked);
    assert_eq!(outcomes[0].chunk_count, 1);
    assert_eq!(std::fs::read(&dest).unwrap(), payload);

    std::fs::remove_dir_all(&tmp).ok();
}

#[tokio::test]
async fn test_partial_social_post_reports_missing_items() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.contains("/missing") {
                    let _ = sock
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                } else {
                    let _ = sock
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello")
                        .await;
                }
            });
        }
    });

    let tmp = std::env::temp_dir().join(format!("protube_social_p_{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&tmp).unwrap();
    let items = vec![
        SocialMediaItem {
            index: 1,
            kind: "photo".into(),
            url: format!("http://127.0.0.1:{port}/ok1"),
            filename: "slide_1.jpg".into(),
            thumbnail: None,
            estimated_bytes: None,
            http_headers: Vec::new(),
        },
        SocialMediaItem {
            index: 2,
            kind: "video".into(),
            url: format!("http://127.0.0.1:{port}/missing"),
            filename: "slide_2.mp4".into(),
            thumbnail: None,
            estimated_bytes: None,
            http_headers: Vec::new(),
        },
        SocialMediaItem {
            index: 3,
            kind: "photo".into(),
            url: format!("http://127.0.0.1:{port}/ok3"),
            filename: "slide_3.jpg".into(),
            thumbnail: None,
            estimated_bytes: None,
            http_headers: Vec::new(),
        },
    ];

    let (_c_tx, c_rx) = watch::channel(false);
    let (_s_tx, s_rx) = watch::channel(false);
    let out = download_direct_social_items_with_options(&items, &tmp, c_rx, s_rx, true, |_| {})
        .await
        .unwrap();

    assert_eq!(out.total_items, 3);
    assert_eq!(out.files.len(), 2);
    assert_eq!(out.failed_items.len(), 1);
    assert!(out.failed_items[0].contains("Item #2 (slide_2.mp4)"));

    std::fs::remove_dir_all(&tmp).ok();
}

async fn spawn_custom_chunk_server(mode: &'static str, payload: StdArc<Vec<u8>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let req_count = StdArc::new(AtomicUsize::new(0));

    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let data = payload.clone();
            let count = req_count.fetch_add(1, Ordering::Relaxed);
            tokio::spawn(async move {
                let mut buf = [0u8; 2048];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let range_hdr = req.lines().find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("range:")
                        .map(|_| l.split_once(':').unwrap().1.trim().to_string())
                });

                // Always reply validly to the 0-0 probe unless mode says otherwise
                if range_hdr.as_deref() == Some("bytes=0-0") {
                    let resp = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-0/{}\r\nETag: \"v1\"\r\nContent-Length: 1\r\nConnection: close\r\n\r\n",
                        data.len()
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                    let _ = socket.write_all(&data[..1]).await;
                    return;
                }

                let Some(r) = range_hdr else {
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        data.len()
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                    let _ = socket.write_all(&data).await;
                    return;
                };

                let (s_s, e_s) = r.strip_prefix("bytes=").unwrap().split_once('-').unwrap();
                let start: usize = s_s.parse().unwrap();
                let end: usize = e_s.parse().unwrap();
                let expected_slice = &data[start..=end];

                match mode {
                    "wrong_offset" => {
                        let resp = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {}-{}/{}\r\nETag: \"v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            start + 1, end + 1, data.len(), expected_slice.len()
                        );
                        let _ = socket.write_all(resp.as_bytes()).await;
                        let _ = socket.write_all(expected_slice).await;
                    }
                    "etag_changed" => {
                        let tag = if count <= 1 {
                            "\"v1\""
                        } else {
                            "\"v2-mutated\""
                        };
                        let resp = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{}\r\nETag: {tag}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            data.len(), expected_slice.len()
                        );
                        let _ = socket.write_all(resp.as_bytes()).await;
                        let _ = socket.write_all(expected_slice).await;
                    }
                    "malformed_cr" => {
                        let resp = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes bad-header\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            expected_slice.len()
                        );
                        let _ = socket.write_all(resp.as_bytes()).await;
                        let _ = socket.write_all(expected_slice).await;
                    }
                    "short_body" => {
                        let resp = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{}\r\nETag: \"v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            data.len(), expected_slice.len()
                        );
                        let _ = socket.write_all(resp.as_bytes()).await;
                        let _ = socket
                            .write_all(&expected_slice[..expected_slice.len() / 2])
                            .await;
                    }
                    "oversized_body" => {
                        // No Content-Length, sends extra trailing bytes beyond promised Content-Range!
                        let resp = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{}\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n",
                            data.len()
                        );
                        let _ = socket.write_all(resp.as_bytes()).await;
                        let _ = socket.write_all(expected_slice).await;
                        let _ = socket.write_all(b"EXTRA_CORRUPTION_BYTES").await;
                    }
                    "range_ignored_200" => {
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            data.len()
                        );
                        let _ = socket.write_all(resp.as_bytes()).await;
                        let _ = socket.write_all(&data).await;
                    }
                    _ => {}
                }
            });
        }
    });

    format!("http://127.0.0.1:{}/media.bin", addr.port())
}

#[tokio::test]
async fn test_chunked_rejects_corrupted_ranges_etags_and_lengths() {
    let payload = StdArc::new(vec![0x5Au8; 600 * 1024]);
    let threshold = 200 * 1024;

    for mode in [
        "wrong_offset",
        "etag_changed",
        "malformed_cr",
        "short_body",
        "oversized_body",
    ] {
        let url = spawn_custom_chunk_server(mode, payload.clone()).await;
        let tmp = std::env::temp_dir().join(format!(
            "protube_badchunk_{mode}_{}",
            Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&tmp).unwrap();
        let dest = tmp.join("out.bin");

        let spec = StreamTrackSpec {
            label: "Track".into(),
            url,
            headers: vec![],
            known_size: Some(payload.len() as u64),
            ext: "bin".into(),
            video_codec: None,
            audio_codec: None,
            dest_file: dest.clone(),
        };
        let (_ctx, c_rx) = watch::channel(false);
        let (_stx, s_rx) = watch::channel(false);

        let res = download_tracks_with_threshold_and_progress(
            vec![spec],
            &tmp,
            "Test".into(),
            c_rx,
            s_rx,
            threshold,
            true,
            |_| {},
        )
        .await;

        assert!(
            res.is_err(),
            "mode '{mode}' must reject corrupted chunk response"
        );
        assert!(
            !dest.exists(),
            "corrupted output must NEVER be published to final path for mode '{mode}'"
        );
        std::fs::remove_dir_all(&tmp).ok();
    }
}

#[tokio::test]
async fn test_chunked_falls_back_cleanly_when_server_ignores_range_with_200() {
    let payload: Vec<u8> = (0..600 * 1024).map(|i| (i % 199) as u8).collect();
    let url = spawn_custom_chunk_server("range_ignored_200", StdArc::new(payload.clone())).await;
    let tmp = std::env::temp_dir().join(format!("protube_200fallback_{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&tmp).unwrap();
    let dest = tmp.join("out.bin");

    let spec = StreamTrackSpec {
        label: "Track".into(),
        url,
        headers: vec![],
        known_size: Some(payload.len() as u64),
        ext: "bin".into(),
        video_codec: None,
        audio_codec: None,
        dest_file: dest.clone(),
    };
    let (_ctx, c_rx) = watch::channel(false);
    let (_stx, s_rx) = watch::channel(false);

    let outcomes = download_tracks_with_threshold_and_progress(
        vec![spec],
        &tmp,
        "Test".into(),
        c_rx,
        s_rx,
        200 * 1024,
        true,
        |_| {},
    )
    .await
    .unwrap();

    assert_eq!(outcomes.len(), 1);
    assert!(!outcomes[0].used_chunked);
    assert_eq!(std::fs::read(&dest).unwrap(), payload);
    std::fs::remove_dir_all(&tmp).ok();
}
