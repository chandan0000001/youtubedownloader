use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use protube::auth::{AuthManager, PeerAddr};
use protube::web::{build_app_router, WebState};
use protube_core::cleanup::CleanupManager;
use protube_core::models::{
    DeliveryMode, DownloadMediaType, InputKind, JobFile, JobRecord, JobStatus,
};
use protube_core::store::Store;
use protube_core::ProTubeEngine;
use tower::ServiceExt;

fn test_engine(tmp: &std::path::Path) -> ProTubeEngine {
    let store = Store::open(&tmp.join("db.sqlite")).unwrap();
    let mut cfg = store.get_settings().unwrap();
    cfg.output_dir = tmp.join("downloads").to_string_lossy().to_string();
    store.save_settings(cfg).unwrap();

    let cleanup =
        CleanupManager::with_limits(Some(tmp.join("tmp")), Duration::from_secs(60), 1024 * 1024);
    ProTubeEngine::with_parts(store, cleanup)
}

#[tokio::test]
async fn test_lan_auth_pairing_csrf_origin_logout_and_path_guards() {
    let tmp = std::env::temp_dir().join(format!(
        "protube_http_{}",
        protube::auth::generate_random_hex(8)
    ));
    let engine = test_engine(&tmp);
    let auth = AuthManager::new(true, true, Some("PAIRCODE1".into()));

    let app = build_app_router(WebState {
        engine: engine.clone(),
        auth: auth.clone(),
        lan_mode: true,
        allow_remote_settings: false,
    });

    let remote_peer = PeerAddr(SocketAddr::new(IpAddr::from([192, 168, 1, 55]), 51234));

    // 1. Unauthorized LAN access must fail with 401
    let mut req = Request::builder()
        .uri("/api/jobs")
        .header(header::HOST, "192.168.1.10:5050")
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(remote_peer);
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    // 2. Query credentials must be rejected (400)
    let mut req = Request::builder()
        .uri("/api/jobs?pin=PAIRCODE1")
        .header(header::HOST, "192.168.1.10:5050")
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(remote_peer);
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

    // 3. Cross-origin request must be rejected (403)
    let mut req = Request::builder()
        .uri("/api/jobs")
        .header(header::HOST, "192.168.1.10:5050")
        .header(header::ORIGIN, "https://evil.attacker")
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(remote_peer);
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // 4. Pair with valid code -> receives HttpOnly session cookie + csrf_token
    let mut pair_req = Request::builder()
        .method("POST")
        .uri("/api/auth/pair")
        .header(header::HOST, "192.168.1.10:5050")
        .header(header::ORIGIN, "https://192.168.1.10:5050")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"pairing_code":"PAIRCODE1"}"#))
        .unwrap();
    pair_req.extensions_mut().insert(remote_peer);
    let pair_resp = app.clone().oneshot(pair_req).await.unwrap();
    assert_eq!(pair_resp.status(), StatusCode::OK);

    let set_cookie = pair_resp
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(set_cookie.contains("HttpOnly"));
    assert!(set_cookie.contains("SameSite=Strict"));
    assert!(set_cookie.contains("Secure"));
    let cookie_kv = set_cookie.split(';').next().unwrap().to_string();

    let body_bytes = axum::body::to_bytes(pair_resp.into_body(), 16 * 1024)
        .await
        .unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&body_bytes).unwrap();
    let csrf = parsed["csrf_token"].as_str().unwrap().to_string();

    // 5. Authenticated GET succeeds
    let mut req = Request::builder()
        .uri("/api/jobs")
        .header(header::HOST, "192.168.1.10:5050")
        .header(header::COOKIE, &cookie_kv)
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(remote_peer);
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    // 6. Mutating POST without CSRF token is rejected (403)
    let mut req = Request::builder()
        .method("POST")
        .uri("/api/jobs")
        .header(header::HOST, "192.168.1.10:5050")
        .header(header::ORIGIN, "https://192.168.1.10:5050")
        .header(header::COOKIE, &cookie_kv)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            r#"{"url":"https://www.youtube.com/watch?v=dQw4w9WgXcQ","source":"youtube_video","media_type":"video","format":"720p","delivery":"save_to_pc","output_dir":"/etc"}"#,
        ))
        .unwrap();
    req.extensions_mut().insert(remote_peer);
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // 7. Mutating POST WITH CSRF attempting remote output_dir escape is rejected (400)
    let mut req = Request::builder()
        .method("POST")
        .uri("/api/jobs")
        .header(header::HOST, "192.168.1.10:5050")
        .header(header::ORIGIN, "https://192.168.1.10:5050")
        .header(header::COOKIE, &cookie_kv)
        .header("x-protube-csrf", &csrf)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            r#"{"url":"https://www.youtube.com/watch?v=dQw4w9WgXcQ","source":"youtube_video","media_type":"video","format":"720p","delivery":"save_to_pc","output_dir":"/etc"}"#,
        ))
        .unwrap();
    req.extensions_mut().insert(remote_peer);
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

    // 7b. Authenticated remote LAN peer cannot invoke host self-update or update skip
    let mut req = Request::builder()
        .method("POST")
        .uri("/api/update/apply")
        .header(header::HOST, "192.168.1.10:5050")
        .header(header::ORIGIN, "https://192.168.1.10:5050")
        .header(header::COOKIE, &cookie_kv)
        .header("x-protube-csrf", &csrf)
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(remote_peer);
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    let mut req = Request::builder()
        .method("POST")
        .uri("/api/update/skip")
        .header(header::HOST, "192.168.1.10:5050")
        .header(header::ORIGIN, "https://192.168.1.10:5050")
        .header(header::COOKIE, &cookie_kv)
        .header("x-protube-csrf", &csrf)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"identity":"0.1.2@abcdef123456"}"#))
        .unwrap();
    req.extensions_mut().insert(remote_peer);
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // 8. Logout revokes session -> subsequent GET returns 401
    let mut req = Request::builder()
        .method("POST")
        .uri("/api/auth/logout")
        .header(header::HOST, "192.168.1.10:5050")
        .header(header::ORIGIN, "https://192.168.1.10:5050")
        .header(header::COOKIE, &cookie_kv)
        .header("x-protube-csrf", &csrf)
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(remote_peer);
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let mut req = Request::builder()
        .uri("/api/jobs")
        .header(header::HOST, "192.168.1.10:5050")
        .header(header::COOKIE, &cookie_kv)
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(remote_peer);
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    engine.trigger_shutdown();
    std::fs::remove_dir_all(&tmp).ok();
}

#[tokio::test]
async fn test_http_range_delivery_head_suffix_invalid_and_localhost_access() {
    let tmp = std::env::temp_dir().join(format!(
        "protube_range_{}",
        protube::auth::generate_random_hex(8)
    ));
    let engine = test_engine(&tmp);
    let auth = AuthManager::new(false, false, None);

    let jdir = engine.cleanup.create_job_dir("rjob1").unwrap();
    let fpath = jdir.join("sample.bin");
    let payload = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ"; // 36 bytes
    std::fs::write(&fpath, payload).unwrap();
    engine
        .cleanup
        .mark_download_ready("rjob1", payload.len() as u64);

    engine
        .queue
        .insert_job_for_test(JobRecord {
            id: "rjob1".into(),
            title: "sample".into(),
            url: "https://youtu.be/abc".into(),
            source: InputKind::YoutubeVideo,
            media_type: DownloadMediaType::Video,
            format: "720p".into(),
            delivery: DeliveryMode::SendToDevice,
            status: JobStatus::Completed,
            progress_percent: 100.0,
            downloaded_bytes: Some(36),
            total_bytes: Some(36),
            remaining_bytes: Some(0),
            stream_phase: None,
            speed: None,
            eta: None,
            item_current: None,
            item_total: None,
            queue_position: None,
            message: None,
            output_dir: jdir.to_string_lossy().to_string(),
            files: vec![JobFile {
                name: "sample.bin".into(),
                path: fpath.to_string_lossy().to_string(),
                size_bytes: 36,
            }],
            download_file_name: Some("sample.bin".into()),
            error: None,
            estimated_peak_bytes: None,
            size_confidence: None,
            isolation_tier: None,
            cleanup_verified: None,
            failed_social_items: Vec::new(),
            created_at: "".into(),
            updated_at: "".into(),
        })
        .await;

    let app = build_app_router(WebState {
        engine: engine.clone(),
        auth,
        lan_mode: false,
        allow_remote_settings: false,
    });
    let local_peer = PeerAddr(SocketAddr::new(IpAddr::from([127, 0, 0, 1]), 50001));

    // 1. HEAD request returns 200 OK with Accept-Ranges and Content-Length: 36
    let mut req = Request::builder()
        .method(Method::HEAD)
        .uri("/api/jobs/rjob1/file")
        .header(header::HOST, "127.0.0.1")
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(local_peer);
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers().get(header::ACCEPT_RANGES).unwrap(), "bytes");
    assert_eq!(resp.headers().get(header::CONTENT_LENGTH).unwrap(), "36");
    let etag = resp
        .headers()
        .get(header::ETAG)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();

    // 2. Partial byte range bytes=0-9
    let mut req = Request::builder()
        .uri("/api/jobs/rjob1/file")
        .header(header::HOST, "127.0.0.1")
        .header(header::RANGE, "bytes=0-9")
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(local_peer);
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        resp.headers().get(header::CONTENT_RANGE).unwrap(),
        "bytes 0-9/36"
    );
    let body = axum::body::to_bytes(resp.into_body(), 1024).await.unwrap();
    assert_eq!(&body[..], b"0123456789");

    // 3. Suffix range bytes=-6
    let mut req = Request::builder()
        .uri("/api/jobs/rjob1/file")
        .header(header::HOST, "127.0.0.1")
        .header(header::RANGE, "bytes=-6")
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(local_peer);
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        resp.headers().get(header::CONTENT_RANGE).unwrap(),
        "bytes 30-35/36"
    );
    let body = axum::body::to_bytes(resp.into_body(), 1024).await.unwrap();
    assert_eq!(&body[..], b"UVWXYZ");

    // 4. Unsatisfiable range -> 416 Range Not Satisfiable
    let mut req = Request::builder()
        .uri("/api/jobs/rjob1/file")
        .header(header::HOST, "127.0.0.1")
        .header(header::RANGE, "bytes=999-")
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(local_peer);
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(
        resp.headers().get(header::CONTENT_RANGE).unwrap(),
        "bytes */36"
    );

    // 5. If-Range mismatch -> returns full 200 OK; matching -> 206 Partial Content
    let mut req = Request::builder()
        .uri("/api/jobs/rjob1/file")
        .header(header::HOST, "127.0.0.1")
        .header(header::RANGE, "bytes=0-4")
        .header(header::IF_RANGE, "\"stale-etag\"")
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(local_peer);
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    drop(resp);

    let mut req = Request::builder()
        .uri("/api/jobs/rjob1/file")
        .header(header::HOST, "127.0.0.1")
        .header(header::RANGE, "bytes=0-4")
        .header(header::IF_RANGE, &etag)
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(local_peer);
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
    let _partial_body = axum::body::to_bytes(resp.into_body(), 1024).await.unwrap();

    // Verify HEAD, 416, and partial 206 requests did NOT prematurely mark rjob1 as delivered
    assert_eq!(
        engine.cleanup.job_state("rjob1"),
        Some(protube_core::cleanup::TempJobState::Ready),
        "HEAD, 416, and partial 206 slices must leave file Ready for resumption"
    );

    // 6. Dropped response body before EOF must NOT mark delivered either
    let mut req = Request::builder()
        .uri("/api/jobs/rjob1/file")
        .header(header::HOST, "127.0.0.1")
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(local_peer);
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    drop(resp);
    tokio::task::yield_now().await;
    assert_eq!(
        engine.cleanup.job_state("rjob1"),
        Some(protube_core::cleanup::TempJobState::Ready),
        "Aborted response stream dropped before EOF must keep file Ready"
    );

    // 7. Complete full-body GET reaching EOF transitions state -> SuccessfullyServed
    let mut req = Request::builder()
        .uri("/api/jobs/rjob1/file")
        .header(header::HOST, "127.0.0.1")
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(local_peer);
    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let full_body = axum::body::to_bytes(resp.into_body(), 1024).await.unwrap();
    assert_eq!(&full_body[..], payload);
    assert_eq!(
        engine.cleanup.job_state("rjob1"),
        Some(protube_core::cleanup::TempJobState::SuccessfullyServed),
        "Complete full-entity stream to EOF must transition job to SuccessfullyServed"
    );

    // 8. Diagnostics & Storage Estimate endpoints hide host paths from LAN peers & block unauthenticated calls
    let diag_unauth = app
        .clone()
        .oneshot({
            let mut r = Request::builder()
                .uri("/api/diagnostics")
                .header(header::HOST, "192.168.1.10:5050")
                .body(Body::empty())
                .unwrap();
            r.extensions_mut().insert(PeerAddr(SocketAddr::new(
                IpAddr::V4(std::net::Ipv4Addr::new(192, 168, 1, 88)),
                55555,
            )));
            r
        })
        .await
        .unwrap();
    assert_eq!(diag_unauth.status(), StatusCode::UNAUTHORIZED);

    let mut diag_local = Request::builder()
        .uri("/api/diagnostics")
        .header(header::HOST, "127.0.0.1")
        .body(Body::empty())
        .unwrap();
    diag_local.extensions_mut().insert(local_peer);
    let diag_resp = app.clone().oneshot(diag_local).await.unwrap();
    assert_eq!(diag_resp.status(), StatusCode::OK);
    let diag_bytes = axum::body::to_bytes(diag_resp.into_body(), 16 * 1024)
        .await
        .unwrap();
    let diag_json: serde_json::Value = serde_json::from_slice(&diag_bytes).unwrap();
    assert!(diag_json["sandbox"]["platform"].is_string());
    assert!(diag_json["quota"]["enforcement_mode"].is_string());

    engine.trigger_shutdown();
    std::fs::remove_dir_all(&tmp).ok();
}

#[tokio::test]
async fn test_dependencies_api_blocks_remote_setup_and_serves_local_report() {
    let tmp = std::env::temp_dir().join(format!(
        "protube_dep_http_{}",
        protube::auth::generate_random_hex(8)
    ));
    let engine = test_engine(&tmp);
    let auth = AuthManager::new(true, true, Some("PAIRCODE9".into()));
    let app = build_app_router(WebState {
        engine: engine.clone(),
        auth,
        lan_mode: true,
        allow_remote_settings: false,
    });

    let remote_peer = PeerAddr(SocketAddr::new(IpAddr::from([192, 168, 1, 77]), 51235));
    let local_peer = PeerAddr(SocketAddr::new(IpAddr::from([127, 0, 0, 1]), 51236));

    // Unauthenticated LAN call to /api/dependencies must fail with 401
    let mut unauth_dep = Request::builder()
        .uri("/api/dependencies")
        .header(header::HOST, "192.168.1.10:5050")
        .body(Body::empty())
        .unwrap();
    unauth_dep.extensions_mut().insert(remote_peer);
    assert_eq!(
        app.clone().oneshot(unauth_dep).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );

    // Pair remote LAN client and verify /api/dependencies/setup is strictly forbidden even with auth+CSRF
    let mut pair_req = Request::builder()
        .method("POST")
        .uri("/api/auth/pair")
        .header(header::HOST, "192.168.1.10:5050")
        .header(header::ORIGIN, "https://192.168.1.10:5050")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"pairing_code":"PAIRCODE9"}"#))
        .unwrap();
    pair_req.extensions_mut().insert(remote_peer);
    let pair_resp = app.clone().oneshot(pair_req).await.unwrap();
    assert_eq!(pair_resp.status(), StatusCode::OK);
    let cookie = pair_resp
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let pair_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(pair_resp.into_body(), 4096)
            .await
            .unwrap(),
    )
    .unwrap();
    let csrf = pair_json["csrf_token"].as_str().unwrap();

    let mut setup_remote = Request::builder()
        .method("POST")
        .uri("/api/dependencies/setup")
        .header(header::HOST, "192.168.1.10:5050")
        .header(header::ORIGIN, "https://192.168.1.10:5050")
        .header(header::COOKIE, &cookie)
        .header("X-ProTube-Csrf", csrf)
        .body(Body::empty())
        .unwrap();
    setup_remote.extensions_mut().insert(remote_peer);
    let setup_resp = app.clone().oneshot(setup_remote).await.unwrap();
    assert_eq!(setup_resp.status(), StatusCode::FORBIDDEN);
    for (method, path) in [
        ("POST", "/api/lifecycle/restart"),
        ("GET", "/api/lifecycle/status"),
    ] {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, "192.168.1.10:5050")
            .header(header::ORIGIN, "https://192.168.1.10:5050")
            .header(header::COOKIE, &cookie)
            .header("X-ProTube-Csrf", csrf)
            .body(Body::empty())
            .unwrap();
        request.extensions_mut().insert(remote_peer);
        assert_eq!(
            app.clone().oneshot(request).await.unwrap().status(),
            StatusCode::FORBIDDEN
        );
    }

    // Authenticated LAN recheck works read-only without executing setup installers
    let mut recheck_remote = Request::builder()
        .method("POST")
        .uri("/api/dependencies/recheck")
        .header(header::HOST, "192.168.1.10:5050")
        .header(header::ORIGIN, "https://192.168.1.10:5050")
        .header(header::COOKIE, &cookie)
        .header("X-ProTube-Csrf", csrf)
        .body(Body::empty())
        .unwrap();
    recheck_remote.extensions_mut().insert(remote_peer);
    let recheck_resp = app.clone().oneshot(recheck_remote).await.unwrap();
    assert_eq!(recheck_resp.status(), StatusCode::OK);

    // Localhost convenience mode (non-LAN) serves GET /api/dependencies cleanly without pairing
    let app_local = build_app_router(WebState {
        engine: engine.clone(),
        auth: AuthManager::new(false, false, None),
        lan_mode: false,
        allow_remote_settings: false,
    });
    let mut local_dep = Request::builder()
        .uri("/api/dependencies")
        .header(header::HOST, "127.0.0.1")
        .body(Body::empty())
        .unwrap();
    local_dep.extensions_mut().insert(local_peer);
    let local_resp = app_local.clone().oneshot(local_dep).await.unwrap();
    assert_eq!(local_resp.status(), StatusCode::OK);
    let dep_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(local_resp.into_body(), 16 * 1024)
            .await
            .unwrap(),
    )
    .unwrap();
    let deps = dep_json["dependencies"].as_array().unwrap();
    assert_eq!(deps.len(), 6);
    assert!(deps.iter().any(|d| d["name"] == "gallery-dl"));

    engine.trigger_shutdown();
    std::fs::remove_dir_all(&tmp).ok();
}

#[tokio::test]
async fn instagram_auth_endpoint_enforces_local_only_redacts_secrets_and_validates_cookies() {
    let tmp = std::env::temp_dir().join(format!(
        "protube_ig_auth_http_{}",
        protube::auth::generate_random_hex(8)
    ));
    let engine = test_engine(&tmp);
    engine
        .save_settings(protube_core::models::AppSettings {
            output_dir: tmp.to_string_lossy().to_string(),
            instagram_cookie_source: "file".into(),
            instagram_cookie_file_path: "/tmp/secret_instagram_cookies.txt".into(),
            ..protube_core::models::AppSettings::default()
        })
        .await
        .unwrap();

    let auth = AuthManager::new(true, true, Some("PAIRCODE9".into()));
    let app_lan = build_app_router(WebState {
        engine: engine.clone(),
        auth,
        lan_mode: true,
        allow_remote_settings: false,
    });
    let remote_peer = PeerAddr(SocketAddr::new(IpAddr::from([192, 168, 1, 55]), 44556));

    // Pair LAN peer
    let mut pair_req = Request::builder()
        .method("POST")
        .uri("/api/auth/pair")
        .header(header::HOST, "192.168.1.10:5050")
        .header(header::ORIGIN, "https://192.168.1.10:5050")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"pairing_code":"PAIRCODE9"}"#))
        .unwrap();
    pair_req.extensions_mut().insert(remote_peer);
    let pair_resp = app_lan.clone().oneshot(pair_req).await.unwrap();
    assert_eq!(pair_resp.status(), StatusCode::OK);
    let cookie = pair_resp
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let pair_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(pair_resp.into_body(), 4096)
            .await
            .unwrap(),
    )
    .unwrap();
    let csrf = pair_json["csrf_token"].as_str().unwrap();

    // 1. Remote GET /api/settings redacts host cookie file path
    let mut get_set = Request::builder()
        .uri("/api/settings")
        .header(header::HOST, "192.168.1.10:5050")
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .unwrap();
    get_set.extensions_mut().insert(remote_peer);
    let set_resp = app_lan.clone().oneshot(get_set).await.unwrap();
    assert_eq!(set_resp.status(), StatusCode::OK);
    let set_txt = String::from_utf8(
        axum::body::to_bytes(set_resp.into_body(), 8192)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(!set_txt.contains("secret_instagram_cookies.txt"));
    assert!(set_txt.contains("[configured on host]"));

    // 2. Remote POST/DELETE /api/instagram/auth MUST be rejected with 403 Forbidden
    let mut post_remote = Request::builder()
        .method("POST")
        .uri("/api/instagram/auth")
        .header(header::HOST, "192.168.1.10:5050")
        .header(header::ORIGIN, "https://192.168.1.10:5050")
        .header(header::COOKIE, &cookie)
        .header("X-ProTube-Csrf", csrf)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"source":"chrome"}"#))
        .unwrap();
    post_remote.extensions_mut().insert(remote_peer);
    assert_eq!(
        app_lan.clone().oneshot(post_remote).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    let mut del_remote = Request::builder()
        .method("DELETE")
        .uri("/api/instagram/auth")
        .header(header::HOST, "192.168.1.10:5050")
        .header(header::ORIGIN, "https://192.168.1.10:5050")
        .header(header::COOKIE, &cookie)
        .header("X-ProTube-Csrf", csrf)
        .body(Body::empty())
        .unwrap();
    del_remote.extensions_mut().insert(remote_peer);
    assert_eq!(
        app_lan.clone().oneshot(del_remote).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    // 3. Localhost can reject malformed Netscape cookies and update non-file auth cleanly
    let app_local = build_app_router(WebState {
        engine: engine.clone(),
        auth: AuthManager::new(false, false, None),
        lan_mode: false,
        allow_remote_settings: false,
    });
    let local_peer = PeerAddr(SocketAddr::new(IpAddr::from([127, 0, 0, 1]), 51234));

    let mut bad_cookie = Request::builder()
        .method("POST")
        .uri("/api/instagram/auth")
        .header(header::HOST, "127.0.0.1")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            r#"{"source":"file","cookie_content":"not a netscape file"}"#,
        ))
        .unwrap();
    bad_cookie.extensions_mut().insert(local_peer);
    assert_eq!(
        app_local
            .clone()
            .oneshot(bad_cookie)
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );

    let mut set_browser = Request::builder()
        .method("POST")
        .uri("/api/instagram/auth")
        .header(header::HOST, "127.0.0.1")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"source":"chrome"}"#))
        .unwrap();
    set_browser.extensions_mut().insert(local_peer);
    let ok_resp = app_local.clone().oneshot(set_browser).await.unwrap();
    assert_eq!(ok_resp.status(), StatusCode::OK);
    let ok_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(ok_resp.into_body(), 4096)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(ok_json["configured"], true);
    assert_eq!(ok_json["source"], "chrome");

    engine.trigger_shutdown();
    std::fs::remove_dir_all(&tmp).ok();
}

async fn send_raw_http_get(
    port: u16,
    host_hdr: &str,
    origin_hdr: Option<&str>,
    path: &str,
) -> (u16, String) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    let origin_line = origin_hdr
        .map(|o| format!("Origin: {o}\r\n"))
        .unwrap_or_default();
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: {host_hdr}\r\n{origin_line}Connection: close\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.unwrap();
    let raw = String::from_utf8_lossy(&buf).to_string();
    let status = raw
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    (status, raw)
}

#[tokio::test]
async fn test_two_live_servers_on_dynamic_ports_isolate_sessions_host_origin_csrf_and_release_ports(
) {
    let tmp_a = std::env::temp_dir().join(format!(
        "protube_srv_a_{}",
        protube::auth::generate_random_hex(8)
    ));
    let tmp_b = std::env::temp_dir().join(format!(
        "protube_srv_b_{}",
        protube::auth::generate_random_hex(8)
    ));
    let eng_a = test_engine(&tmp_a);
    let eng_b = test_engine(&tmp_b);

    let loop_ip: IpAddr = "127.0.0.1".parse().unwrap();
    let bound_a =
        protube::ports::resolve_and_bind_listener(loop_ip, protube::ports::PortSpec::Auto, false)
            .await
            .unwrap();
    let bound_b =
        protube::ports::resolve_and_bind_listener(loop_ip, protube::ports::PortSpec::Auto, false)
            .await
            .unwrap();
    let port_a = bound_a.actual_port;
    let port_b = bound_b.actual_port;
    assert_ne!(port_a, port_b);

    let auth_a = AuthManager::new_for_port(true, false, Some("PAIRAAAA".into()), port_a);
    let auth_b = AuthManager::new_for_port(true, false, Some("PAIRBBBB".into()), port_b);

    let (shut_a_tx, shut_a_rx) = tokio::sync::watch::channel(false);
    let (shut_b_tx, shut_b_rx) = tokio::sync::watch::channel(false);

    let h_a = tokio::spawn(protube::web::serve_bound_until(
        eng_a.clone(),
        protube::web::ServerOptions {
            port: protube::ports::PortSpec::Fixed(port_a),
            lan_mode: false,
            pairing_code: Some("PAIRAAAA".into()),
            auto_open: false,
            allow_insecure_http: true,
            tls_cert: None,
            tls_key: None,
            allow_remote_settings: false,
        },
        bound_a,
        auth_a,
        None,
        None,
        Some(shut_a_rx),
    ));

    let h_b = tokio::spawn(protube::web::serve_bound_until(
        eng_b.clone(),
        protube::web::ServerOptions {
            port: protube::ports::PortSpec::Fixed(port_b),
            lan_mode: false,
            pairing_code: Some("PAIRBBBB".into()),
            auto_open: false,
            allow_insecure_http: true,
            tls_cert: None,
            tls_key: None,
            allow_remote_settings: false,
        },
        bound_b,
        auth_b,
        None,
        None,
        Some(shut_b_rx),
    ));

    let client = reqwest::Client::builder().no_proxy().build().unwrap();

    // 1. Both live custom-port servers report their own actual port in /api/health and serve UI "/"
    let h_a_json: serde_json::Value = client
        .get(format!("http://127.0.0.1:{port_a}/api/health"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let h_b_json: serde_json::Value = client
        .get(format!("http://127.0.0.1:{port_b}/api/health"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(h_a_json["port"], port_a);
    assert_eq!(h_b_json["port"], port_b);

    let ui_resp = client
        .get(format!("http://127.0.0.1:{port_a}/"))
        .send()
        .await
        .unwrap();
    assert_eq!(ui_resp.status(), StatusCode::OK);

    // 2. Host & Origin validation enforces the actual bound server port over real TCP
    let (st_ok, _) = send_raw_http_get(
        port_a,
        &format!("127.0.0.1:{port_a}"),
        Some(&format!("http://127.0.0.1:{port_a}")),
        "/api/health",
    )
    .await;
    assert_eq!(st_ok, 200);

    let (st_wrong_host_port, _) =
        send_raw_http_get(port_a, &format!("127.0.0.1:{port_b}"), None, "/api/health").await;
    assert_eq!(st_wrong_host_port, 403);

    let (st_wrong_origin_port, _) = send_raw_http_get(
        port_a,
        &format!("127.0.0.1:{port_a}"),
        Some(&format!("http://127.0.0.1:{port_b}")),
        "/api/health",
    )
    .await;
    assert_eq!(st_wrong_origin_port, 403);

    let (st_evil_host, _) = send_raw_http_get(
        port_a,
        &format!("evil.example:{port_a}"),
        None,
        "/api/health",
    )
    .await;
    assert_eq!(st_evil_host, 403);

    // 3. Pair on Server A; verify cookie is port-scoped and CANNOT authenticate against Server B
    let pair_a = client
        .post(format!("http://127.0.0.1:{port_a}/api/auth/pair"))
        .header(header::ORIGIN, format!("http://127.0.0.1:{port_a}"))
        .json(&serde_json::json!({ "pairing_code": "PAIRAAAA" }))
        .send()
        .await
        .unwrap();
    assert_eq!(pair_a.status(), StatusCode::OK);
    let raw_set_cookie_a = pair_a
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(
        raw_set_cookie_a.starts_with(&format!("protube_session_{port_a}=")),
        "expected port-scoped session cookie name, got {raw_set_cookie_a}"
    );
    let cookie_kv_a = raw_set_cookie_a.split(';').next().unwrap().to_string();
    let token_val_a = cookie_kv_a.split_once('=').unwrap().1.to_string();
    let pair_a_body: serde_json::Value = pair_a.json().await.unwrap();
    let csrf_a = pair_a_body["csrf_token"].as_str().unwrap().to_string();

    // Server A accepts authenticated API calls + CSRF
    let jobs_a = client
        .get(format!("http://127.0.0.1:{port_a}/api/jobs"))
        .header(header::COOKIE, &cookie_kv_a)
        .send()
        .await
        .unwrap();
    assert_eq!(jobs_a.status(), StatusCode::OK);

    // Server A rejects mutating API request without matching CSRF token
    let no_csrf_a = client
        .delete(format!("http://127.0.0.1:{port_a}/api/history"))
        .header(header::ORIGIN, format!("http://127.0.0.1:{port_a}"))
        .header(header::COOKIE, &cookie_kv_a)
        .send()
        .await
        .unwrap();
    assert_eq!(no_csrf_a.status(), StatusCode::FORBIDDEN);

    // Server A accepts mutating API request with matching CSRF token
    let csrf_ok_a = client
        .delete(format!("http://127.0.0.1:{port_a}/api/history"))
        .header(header::ORIGIN, format!("http://127.0.0.1:{port_a}"))
        .header(header::COOKIE, &cookie_kv_a)
        .header("X-ProTube-Csrf", &csrf_a)
        .send()
        .await
        .unwrap();
    assert_eq!(csrf_ok_a.status(), StatusCode::OK);

    // Server B rejects Server A's cookie (both under A's name and forged under B's cookie name)
    let cross_b1 = client
        .get(format!("http://127.0.0.1:{port_b}/api/jobs"))
        .header(header::COOKIE, &cookie_kv_a)
        .send()
        .await
        .unwrap();
    assert_eq!(cross_b1.status(), StatusCode::UNAUTHORIZED);

    let cross_b2 = client
        .get(format!("http://127.0.0.1:{port_b}/api/jobs"))
        .header(
            header::COOKIE,
            format!("protube_session_{port_b}={token_val_a}"),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(cross_b2.status(), StatusCode::UNAUTHORIZED);

    // 4. Clean shutdown releases TCP ports immediately for rebinding
    let _ = shut_a_tx.send(true);
    let _ = shut_b_tx.send(true);
    let _ = tokio::time::timeout(Duration::from_secs(5), h_a)
        .await
        .unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(5), h_b)
        .await
        .unwrap();

    let rebound = tokio::net::TcpListener::bind(("127.0.0.1", port_a)).await;
    assert!(
        rebound.is_ok(),
        "port {port_a} must be freed cleanly after shutdown"
    );

    std::fs::remove_dir_all(&tmp_a).ok();
    std::fs::remove_dir_all(&tmp_b).ok();
}

#[test]
fn test_serve_bound_until_auth_shutdown_does_not_hang_runtime_drop() {
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let tmp = std::env::temp_dir().join(format!(
            "protube_srv_shutdown_{}",
            protube::auth::generate_random_hex(8)
        ));
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let eng = test_engine(&tmp);
            let loop_ip: IpAddr = "127.0.0.1".parse().unwrap();
            let bound = protube::ports::resolve_and_bind_listener(
                loop_ip,
                protube::ports::PortSpec::Auto,
                false,
            )
            .await
            .unwrap();
            let port = bound.actual_port;
            let auth = AuthManager::new_for_port(true, false, Some("PAIRSHUT".into()), port);
            let (shut_tx, shut_rx) = tokio::sync::watch::channel(false);

            let srv = tokio::spawn(protube::web::serve_bound_until(
                eng,
                protube::web::ServerOptions {
                    port: protube::ports::PortSpec::Fixed(port),
                    lan_mode: false,
                    pairing_code: Some("PAIRSHUT".into()),
                    auto_open: false,
                    allow_insecure_http: true,
                    tls_cert: None,
                    tls_key: None,
                    allow_remote_settings: false,
                },
                bound,
                auth,
                None,
                None,
                Some(shut_rx),
            ));

            let client = reqwest::Client::builder().no_proxy().build().unwrap();
            let resp = client
                .get(format!("http://127.0.0.1:{port}/api/health"))
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK);

            let _ = shut_tx.send(true);
            tokio::time::timeout(Duration::from_secs(2), srv)
                .await
                .expect("serve_bound_until must exit promptly after shutdown signal")
                .unwrap()
                .unwrap();
        });
        drop(rt);
        std::fs::remove_dir_all(&tmp).ok();
        let _ = done_tx.send(());
    });

    done_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("Tokio runtime teardown must not block on stdin after serve_bound_until shutdown");
}
