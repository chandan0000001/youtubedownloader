use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::{http::StatusCode, routing::get, Json, Router};
use protube::updater::*;
use protube_core::store::Store;
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;

struct TestDir(PathBuf);
impl TestDir {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "protube_updater_{}_{}",
            std::process::id(),
            protube::auth::generate_random_hex(6)
        ));
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn test_sha_prefix_matching_semver_and_sha256sum_parser() {
    assert!(sha_matches("fdc6841abcdef", "fdc6841"));
    assert!(sha_matches("FDC6841", "fdc684199999"));
    assert!(!sha_matches("unknown", "fdc6841"));
    assert!(!sha_matches("abc", "abc1234"));
    assert!(!sha_matches("1111111", "2222222"));

    assert_eq!(parse_semver("0.1.1"), Some((0, 1, 1)));
    assert_eq!(parse_semver("v0.1.1"), Some((0, 1, 1)));
    assert_eq!(parse_semver("v1.2.3-rc.1"), Some((1, 2, 3)));
    assert_eq!(parse_semver("latest"), None);

    let sums = "\
0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  protube-linux-x86_64
fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210 *protube-windows-x86_64.exe
";
    assert_eq!(
        parse_sha256_for_asset(sums, "protube-linux-x86_64").as_deref(),
        Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
    );
    assert_eq!(
        parse_sha256_for_asset(sums, "protube-windows-x86_64.exe").as_deref(),
        Some("fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210")
    );
    assert!(parse_sha256_for_asset(sums, "missing-bin").is_none());
}

#[test]
fn test_official_origin_and_checkout_safety_checks() {
    assert!(is_official_origin_url(
        "https://github.com/chandan0000001/youtubedownloader.git"
    ));
    assert!(is_official_origin_url(
        "git@github.com:chandan0000001/youtubedownloader.git"
    ));
    assert!(!is_official_origin_url(
        "https://github.com/attacker/youtubedownloader.git"
    ));

    let tmp = TestDir::new();
    std::process::Command::new("git")
        .args(["init"])
        .current_dir(tmp.path())
        .output()
        .unwrap();
    std::process::Command::new("git")
        .args([
            "remote",
            "add",
            "origin",
            "https://github.com/evil/fork.git",
        ])
        .current_dir(tmp.path())
        .output()
        .unwrap();
    assert!(validate_checkout_safe_for_replacement(tmp.path()).is_err());

    std::process::Command::new("git")
        .args(["remote", "set-url", "origin", REPO_HTTPS_URL])
        .current_dir(tmp.path())
        .output()
        .unwrap();
    assert!(validate_checkout_safe_for_replacement(tmp.path()).is_ok());

    std::fs::write(tmp.path().join("dirty.txt"), "uncommitted").unwrap();
    assert!(validate_checkout_safe_for_replacement(tmp.path()).is_err());
}

#[tokio::test]
async fn test_update_detection_drafts_downgrades_skip_and_offline() {
    let asset = "protube-linux-x86_64";
    let payload = b"#!/bin/sh\necho protube 0.1.1\n".to_vec();
    let digest = {
        let mut h = Sha256::new();
        h.update(&payload);
        h.finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    let sums = format!("{digest}  {asset}\n");

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://127.0.0.1:{}", addr.port());

    let manifest = serde_json::json!({
        "schema_version": 1,
        "version": "0.1.1",
        "tag": "v0.1.1",
        "channel": "latest",
        "commit_sha": "8acfc22323a70000000000000000000000000000",
        "short_sha": "8acfc22323a7",
        "release_notes": ["RGB gradient terminal interface"],
        "assets": {
            "protube-linux-x86_64": { "sha256": digest, "size_bytes": payload.len() }
        }
    });

    let base_dl = base.clone();
    let sums_body = sums.clone();
    let payload_len = payload.len();
    let app = Router::new()
        .route(
            "/ok/releases/tags/latest",
            get({
                let base_dl = base_dl.clone();
                move || async move {
                    Json(serde_json::json!({
                        "tag_name": "latest",
                        "name": "ProTube Latest (8acfc22323a7)",
                        "draft": false,
                        "prerelease": false,
                        "assets": [
                            { "name": "protube-linux-x86_64", "size": payload_len, "browser_download_url": format!("{base_dl}/dl/bin") },
                            { "name": "SHA256SUMS.txt", "size": sums_body.len(), "browser_download_url": format!("{base_dl}/dl/sums") },
                            { "name": "release-manifest.json", "size": 256, "browser_download_url": format!("{base_dl}/dl/manifest") }
                        ]
                    }))
                }
            }),
        )
        .route("/ok/releases", get(|| async { Json(serde_json::json!([])) }))
        .route(
            "/draft_only/releases/tags/latest",
            get({
                let base_dl = base_dl.clone();
                move || async move {
                    Json(serde_json::json!({
                        "tag_name": "latest",
                        "draft": true,
                        "assets": [
                            { "name": "protube-linux-x86_64", "size": 10, "browser_download_url": format!("{base_dl}/dl/bin") },
                            { "name": "SHA256SUMS.txt", "size": 10, "browser_download_url": format!("{base_dl}/dl/sums") }
                        ]
                    }))
                }
            }),
        )
        .route("/draft_only/releases", get(|| async { Json(serde_json::json!([])) }))
        .route(
            "/rate/releases/tags/latest",
            get(|| async { (StatusCode::TOO_MANY_REQUESTS, "rate limit") }),
        )
        .route(
            "/rate/releases",
            get(|| async { (StatusCode::TOO_MANY_REQUESTS, "rate limit") }),
        )
        .route("/dl/sums", get(move || async move { sums.clone() }))
        .route("/dl/manifest", get(move || async move { Json(manifest.clone()) }))
        .route("/dl/bin", get(move || async move { payload.clone() }));

    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let tmp = TestDir::new();
    let store = Store::open(&tmp.path().join("db.sqlite")).unwrap();

    // 1. Compatible v0.1.1 update detected for v0.1.0 client
    let ok_res = check_for_update_from_api_base(
        &format!("{base}/ok"),
        "0.1.0",
        "4e1baab17aae",
        asset,
        Some(&store),
        5,
        true,
    )
    .await
    .unwrap();
    assert!(ok_res.update_available);
    assert!(!ok_res.skipped);
    assert_eq!(ok_res.available_version.as_deref(), Some("0.1.1"));

    // 2. Skip memory persists across checks until a newer identity publishes
    store
        .set_skipped_update_id(ok_res.identity_key().as_deref())
        .unwrap();
    let skipped_res = check_for_update_from_api_base(
        &format!("{base}/ok"),
        "0.1.0",
        "4e1baab17aae",
        asset,
        Some(&store),
        5,
        true,
    )
    .await
    .unwrap();
    assert!(skipped_res.update_available);
    assert!(skipped_res.skipped);

    // 3. Downgrade prevention: installed 0.2.0 never offers 0.1.1
    let no_downgrade = check_for_update_from_api_base(
        &format!("{base}/ok"),
        "0.2.0",
        "999999999999",
        asset,
        Some(&store),
        5,
        true,
    )
    .await
    .unwrap();
    assert!(!no_downgrade.update_available);

    // 4. Draft releases are never advertised
    let draft_res = check_for_update_from_api_base(
        &format!("{base}/draft_only"),
        "0.1.0",
        "4e1baab17aae",
        asset,
        Some(&store),
        5,
        true,
    )
    .await
    .unwrap();
    assert!(!draft_res.update_available);

    // 5. Rate limit reported cleanly without crashing
    let rate_res = check_for_update_from_api_base(
        &format!("{base}/rate"),
        "0.1.0",
        "4e1baab17aae",
        asset,
        Some(&store),
        5,
        true,
    )
    .await
    .unwrap();
    assert!(!rate_res.update_available);
    assert!(rate_res.rate_limited);

    // 6. Failed checksum leaves existing executable intact
    let target_exe = tmp.path().join("protube");
    std::fs::write(&target_exe, b"#!/bin/sh\necho old-version\n").unwrap();
    let bad_sums_err = update_from_prebuilt_release(
        &format!("{base}/dl/bin"),
        &format!("{base}/dl/sums"),
        asset,
        &target_exe,
        ReleaseVerification {
            sha256: Some("ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"),
            ..ReleaseVerification::default()
        },
        true,
    )
    .await;
    assert!(bad_sums_err.is_err());
    assert_eq!(
        std::fs::read(&target_exe).unwrap(),
        b"#!/bin/sh\necho old-version\n"
    );

    // 7. Failed smoke verification rolls back to previous working executable
    let bad_bin = tmp.path().join("staged_bad");
    std::fs::write(&bad_bin, b"not-a-valid-binary").unwrap();
    let rollback_res = install_staged_binary_with_rollback(&bad_bin, &target_exe, true);
    assert!(rollback_res.is_err());
    assert_eq!(
        std::fs::read(&target_exe).unwrap(),
        b"#!/bin/sh\necho old-version\n"
    );

    server.abort();
}

#[tokio::test]
async fn test_offline_update_check_is_graceful() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let closed_port = listener.local_addr().unwrap().port();
    drop(listener);

    let res = check_for_update_from_api_base(
        &format!("http://127.0.0.1:{closed_port}"),
        "0.1.0",
        "4e1baab17aae",
        "protube-linux-x86_64",
        None,
        2,
        true,
    )
    .await
    .unwrap();
    assert!(!res.update_available);
    assert!(res.offline);
}

#[tokio::test]
async fn test_delayed_responses_500ms_2s_5s_10s_and_timeout_cancellation() {
    use axum::extract::Path as AxumPath;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    let asset = "protube-linux-x86_64";
    let payload = b"#!/bin/sh\necho protube 0.1.4\n".to_vec();
    let digest = {
        let mut h = Sha256::new();
        h.update(&payload);
        h.finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    let sums = format!("{digest}  {asset}\n");
    let manifest = serde_json::json!({
        "schema_version": 1,
        "version": "0.1.4",
        "tag": "v0.1.4",
        "channel": "tag",
        "commit_sha": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "short_sha": "aaaaaaaaaaaa",
        "release_notes": ["Background update checker", "Clickable contact URL"],
        "assets": {
            "protube-linux-x86_64": { "sha256": digest, "size_bytes": payload.len() }
        }
    });

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://127.0.0.1:{}", addr.port());
    let base_dl = base.clone();
    let sums_body = sums.clone();
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_c = hits.clone();

    let app = Router::new()
        .route(
            "/d/{ms}/releases/tags/latest",
            get({
                let base_dl = base_dl.clone();
                let hits_c = hits_c.clone();
                move |AxumPath(ms): AxumPath<u64>| async move {
                    hits_c.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(ms)).await;
                    Json(serde_json::json!({
                        "tag_name": "latest",
                        "name": "ProTube v0.1.4 Latest (aaaaaaaaaaaa)",
                        "draft": false,
                        "prerelease": false,
                        "assets": [
                            { "name": "protube-linux-x86_64", "size": 27, "browser_download_url": format!("{base_dl}/dl/bin") },
                            { "name": "SHA256SUMS.txt", "size": sums_body.len(), "browser_download_url": format!("{base_dl}/dl/sums") },
                            { "name": "release-manifest.json", "size": 256, "browser_download_url": format!("{base_dl}/dl/manifest") }
                        ]
                    }))
                }
            }),
        )
        .route(
            "/d/{ms}/releases",
            get(|AxumPath(ms): AxumPath<u64>| async move {
                tokio::time::sleep(Duration::from_millis(ms)).await;
                Json(serde_json::json!([]))
            }),
        )
        .route("/dl/sums", get(move || async move { sums.clone() }))
        .route("/dl/manifest", get(move || async move { Json(manifest.clone()) }))
        .route("/dl/bin", get(move || async move { payload.clone() }));

    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    // Verify 500ms, 2s, 5s, and 10s delayed responses concurrently so test runtime stays ~10s total
    let run_delay = |delay_ms: u64| {
        let api_base = format!("{base}/d/{delay_ms}");
        async move {
            let opts = UpdaterCheckOptions {
                api_base,
                current_version: "0.1.3".into(),
                current_sha: "80df7b280dd0".into(),
                asset_name: asset.into(),
                timeout: Duration::from_secs(15),
                connect_timeout: Duration::from_secs(5),
                max_retries: 0,
                retry_base_backoff: Duration::from_millis(50),
                cache_ttl: Duration::ZERO,
                bypass_cache: true,
                allow_http_loopback: true,
            };
            let res = check_for_update_with_options(&opts, None, None)
                .await
                .unwrap();
            assert!(
                res.update_available,
                "Expected upgrade for {delay_ms}ms delayed response: {res:?}"
            );
            assert_eq!(res.available_version.as_deref(), Some("0.1.4"));
        }
    };
    tokio::join!(
        run_delay(500),
        run_delay(2000),
        run_delay(5000),
        run_delay(10000),
    );

    // Request timeout case: 5s delay with 1s request timeout fails cleanly without panic
    let timeout_opts = UpdaterCheckOptions {
        api_base: format!("{base}/d/5000"),
        current_version: "0.1.3".into(),
        current_sha: "80df7b280dd0".into(),
        asset_name: asset.into(),
        timeout: Duration::from_secs(1),
        connect_timeout: Duration::from_secs(1),
        max_retries: 0,
        retry_base_backoff: Duration::from_millis(50),
        cache_ttl: Duration::ZERO,
        bypass_cache: true,
        allow_http_loopback: true,
    };
    let t_res = check_for_update_with_options(&timeout_opts, None, None)
        .await
        .unwrap();
    assert!(!t_res.update_available);
    assert!(t_res.offline);

    // App exit / shutdown cancellation interrupts a 10s stalled server promptly (< 400ms)
    let (stx, srx) = tokio::sync::watch::channel(false);
    let cancel_opts = UpdaterCheckOptions {
        api_base: format!("{base}/d/10000"),
        current_version: "0.1.3".into(),
        current_sha: "80df7b280dd0".into(),
        asset_name: asset.into(),
        timeout: Duration::from_secs(15),
        connect_timeout: Duration::from_secs(5),
        max_retries: 1,
        retry_base_backoff: Duration::from_millis(100),
        cache_ttl: Duration::ZERO,
        bypass_cache: true,
        allow_http_loopback: true,
    };
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(80)).await;
        let _ = stx.send(true);
    });
    let t0 = std::time::Instant::now();
    let cancel_res = check_for_update_with_options(&cancel_opts, None, Some(srx)).await;
    assert!(cancel_res.is_err());
    assert!(
        t0.elapsed() < Duration::from_millis(500),
        "Shutdown should cancel background check promptly: {:?}",
        t0.elapsed()
    );

    server.abort();
}

#[tokio::test]
async fn test_retry_5xx_invalid_manifest_cross_process_cache_and_v013_notes() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    let asset = "protube-linux-x86_64";
    let payload = b"#!/bin/sh\necho protube 0.1.3\n".to_vec();
    let digest = {
        let mut h = Sha256::new();
        h.update(&payload);
        h.finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    let sums = format!("{digest}  {asset}\n");
    let stale_v013_manifest = serde_json::json!({
        "schema_version": 1,
        "version": "0.1.3",
        "tag": "v0.1.3",
        "channel": "tag",
        "commit_sha": "80df7b280dd04a9b8dd218432c5685ff48ae4d0bc158304e221860770893acdb",
        "short_sha": "80df7b280dd0",
        "release_notes": [
            "Hardened filesystem containment and handle/reparse-point checks for playlist output paths"
        ],
        "assets": {
            "protube-linux-x86_64": { "sha256": digest, "size_bytes": payload.len() }
        }
    });

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://127.0.0.1:{}", addr.port());
    let base_dl = base.clone();
    let sums_body = sums.clone();
    let retry_counter = Arc::new(AtomicUsize::new(0));
    let retry_c = retry_counter.clone();
    let cache_hits = Arc::new(AtomicUsize::new(0));
    let cache_h = cache_hits.clone();

    let app = Router::new()
        .route(
            "/flaky/releases/tags/latest",
            get({
                let base_dl = base_dl.clone();
                let retry_c = retry_c.clone();
                move || async move {
                    let attempt = retry_c.fetch_add(1, Ordering::SeqCst);
                    if attempt < 2 {
                        (StatusCode::BAD_GATEWAY, Json(serde_json::json!({ "error": "502" })))
                    } else {
                        (
                            StatusCode::OK,
                            Json(serde_json::json!({
                                "tag_name": "v0.1.3",
                                "name": "ProTube v0.1.3 (80df7b280dd0)",
                                "draft": false,
                                "prerelease": false,
                                "assets": [
                                    { "name": "protube-linux-x86_64", "size": 27, "browser_download_url": format!("{base_dl}/dl/bin") },
                                    { "name": "SHA256SUMS.txt", "size": sums_body.len(), "browser_download_url": format!("{base_dl}/dl/sums") },
                                    { "name": "release-manifest.json", "size": 256, "browser_download_url": format!("{base_dl}/dl/manifest_v013") }
                                ]
                            })),
                        )
                    }
                }
            }),
        )
        .route(
            "/flaky/releases",
            get({
                let cache_h = cache_h.clone();
                move || async move {
                    cache_h.fetch_add(1, Ordering::SeqCst);
                    Json(serde_json::json!([]))
                }
            }),
        )
        .route(
            "/corrupt/releases/tags/latest",
            get({
                let base_dl = base_dl.clone();
                move || async move {
                    Json(serde_json::json!({
                        "tag_name": "v0.1.4",
                        "draft": false,
                        "assets": [
                            { "name": "protube-linux-x86_64", "size": 27, "browser_download_url": format!("{base_dl}/dl/bin") },
                            { "name": "SHA256SUMS.txt", "size": 80, "browser_download_url": format!("{base_dl}/dl/sums") },
                            { "name": "release-manifest.json", "size": 20, "browser_download_url": format!("{base_dl}/dl/bad_json") }
                        ]
                    }))
                }
            }),
        )
        .route("/corrupt/releases", get(|| async { Json(serde_json::json!([])) }))
        .route("/dl/sums", get(move || async move { sums.clone() }))
        .route("/dl/manifest_v013", get(move || async move { Json(stale_v013_manifest.clone()) }))
        .route("/dl/bad_json", get(|| async { "{corrupt_not_json" }))
        .route("/dl/bin", get(move || async move { payload.clone() }));

    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let tmp = TestDir::new();
    let db_path = tmp.path().join("shared.sqlite");
    let store1 = Store::open(&db_path).unwrap();
    let store2 = Store::open(&db_path).unwrap();

    // 1. Retries past transient 502s, resolves v0.1.3 notes accurately, and caches result in SQLite
    let opts_cached = UpdaterCheckOptions {
        api_base: format!("{base}/flaky"),
        current_version: "0.1.2".into(),
        current_sha: "ae665b488873".into(),
        asset_name: asset.into(),
        timeout: Duration::from_secs(5),
        connect_timeout: Duration::from_secs(2),
        max_retries: 2,
        retry_base_backoff: Duration::from_millis(50),
        cache_ttl: Duration::from_secs(300),
        bypass_cache: false,
        allow_http_loopback: true,
    };
    let res1 = check_for_update_with_options(&opts_cached, Some(&store1), None)
        .await
        .unwrap();
    assert!(res1.update_available);
    assert!(!res1.from_cache);
    assert_eq!(res1.available_version.as_deref(), Some("0.1.3"));
    let joined_notes = res1.release_notes.join(" ").to_lowercase();
    assert!(joined_notes.contains("cross-process"));
    assert!(joined_notes.contains("landlock"));
    assert!(!joined_notes.contains("hardened filesystem containment"));

    // 2. Second independent Store instance reuses fresh cache with zero extra HTTP requests
    let hits_before = cache_hits.load(Ordering::SeqCst);
    let res2 = check_for_update_with_options(&opts_cached, Some(&store2), None)
        .await
        .unwrap();
    assert!(res2.from_cache);
    assert_eq!(res2.available_version.as_deref(), Some("0.1.3"));
    assert_eq!(cache_hits.load(Ordering::SeqCst), hits_before);

    // 3. Expired cache when server is unreachable never masquerades as fresh verified update
    let raw = store1.get_setting_value(UPDATE_CACHE_KEY).unwrap().unwrap();
    let mut parsed_cache: CachedUpdateCheck = serde_json::from_str(&raw).unwrap();
    parsed_cache.checked_at_epoch = 1;
    store1
        .set_setting_value(
            UPDATE_CACHE_KEY,
            Some(&serde_json::to_string(&parsed_cache).unwrap()),
        )
        .unwrap();
    server.abort();
    let offline_after_expire = check_for_update_with_options(&opts_cached, Some(&store2), None)
        .await
        .unwrap();
    assert!(!offline_after_expire.update_available);
    assert!(offline_after_expire.offline);

    // 4. Corrupt release-manifest.json is rejected rather than falling back unsafely
    let listener2 = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr2 = listener2.local_addr().unwrap();
    let base2 = format!("http://127.0.0.1:{}", addr2.port());
    let bad_app = Router::new()
        .route(
            "/corrupt/releases/tags/latest",
            get({
                let b = base2.clone();
                move || async move {
                    Json(serde_json::json!({
                        "tag_name": "v0.1.4",
                        "draft": false,
                        "assets": [
                            { "name": "protube-linux-x86_64", "size": 10, "browser_download_url": format!("{b}/dl/bin") },
                            { "name": "SHA256SUMS.txt", "size": 80, "browser_download_url": format!("{b}/dl/sums") },
                            { "name": "release-manifest.json", "size": 20, "browser_download_url": format!("{b}/dl/bad_json") }
                        ]
                    }))
                }
            }),
        )
        .route("/corrupt/releases", get(|| async { Json(serde_json::json!([])) }))
        .route("/dl/sums", get(|| async { "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  protube-linux-x86_64\n" }))
        .route("/dl/bad_json", get(|| async { "{broken" }));
    let server2 = tokio::spawn(async move {
        axum::serve(listener2, bad_app).await.unwrap();
    });
    let corrupt_opts = UpdaterCheckOptions {
        api_base: format!("{base2}/corrupt"),
        current_version: "0.1.3".into(),
        current_sha: "80df7b280dd0".into(),
        asset_name: asset.into(),
        timeout: Duration::from_secs(3),
        connect_timeout: Duration::from_secs(2),
        max_retries: 0,
        retry_base_backoff: Duration::from_millis(50),
        cache_ttl: Duration::ZERO,
        bypass_cache: true,
        allow_http_loopback: true,
    };
    let corrupt_res = check_for_update_with_options(&corrupt_opts, None, None)
        .await
        .unwrap();
    assert!(!corrupt_res.update_available);
    server2.abort();
}

#[test]
fn release_manifest_dependencies_backward_compat_and_post_update_detection() {
    let legacy = r#"{
        "schema_version": 1,
        "version": "0.1.4",
        "commit_sha": "fcc69bea2ee4c85fa8616cfaa3f4b65b74c6fd238b6955c8a8d63635915ab944",
        "assets": {}
    }"#;
    let parsed_legacy: ReleaseManifest = serde_json::from_str(legacy).unwrap();
    assert!(parsed_legacy.dependencies.is_none());

    let with_deps = r#"{
        "schema_version": 1,
        "version": "0.1.5",
        "commit_sha": "1111111111111111111111111111111111111111",
        "dependencies": {
            "yt_dlp": "2025.11.12",
            "ffmpeg": "4.4",
            "ffprobe": "4.4",
            "deno": "2.3.0",
            "local_yt_dlp_ejs": true
        },
        "assets": {}
    }"#;
    let parsed_v015: ReleaseManifest = serde_json::from_str(with_deps).unwrap();
    let v015_deps = parsed_v015.dependencies.unwrap();
    assert_eq!(v015_deps.deno, "2.3.0");
    assert!(v015_deps.gallery_dl.is_none());

    let with_v016_deps = r#"{
        "schema_version": 1,
        "version": "0.1.6",
        "commit_sha": "2222222222222222222222222222222222222222",
        "dependencies": {
            "yt_dlp": "2025.11.12",
            "ffmpeg": "4.4",
            "ffprobe": "4.4",
            "deno": "2.3.0",
            "local_yt_dlp_ejs": true,
            "gallery_dl": "1.32.20"
        },
        "assets": {}
    }"#;
    let parsed_v016: ReleaseManifest = serde_json::from_str(with_v016_deps).unwrap();
    assert_eq!(
        parsed_v016.dependencies.unwrap().gallery_dl.as_deref(),
        Some("1.32.20")
    );

    let doctor_out = r#"[
        {"name":"yt-dlp","ready":true},
        {"name":"deno","ready":false},
        {"name":"gallery-dl","ready":false}
    ]"#;
    assert_eq!(
        parse_missing_deps_from_doctor_json(doctor_out),
        vec!["deno".to_string(), "gallery-dl".to_string()]
    );
}
