use std::time::Duration;

use protube_core::net_guard::*;
use reqwest::header::{HeaderMap, AUTHORIZATION, COOKIE, REFERER};
use reqwest::StatusCode;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio::sync::watch;
use url::Url;

#[test]
fn test_restricted_ips_v4_and_v6() {
    assert!(is_restricted_ip(&"127.0.0.1".parse().unwrap()));
    assert!(is_restricted_ip(&"10.0.0.5".parse().unwrap()));
    assert!(is_restricted_ip(&"172.16.12.1".parse().unwrap()));
    assert!(is_restricted_ip(&"192.168.1.42".parse().unwrap()));
    assert!(is_restricted_ip(&"169.254.169.254".parse().unwrap()));
    assert!(is_restricted_ip(&"100.64.0.1".parse().unwrap()));
    assert!(is_restricted_ip(&"224.0.0.1".parse().unwrap()));
    assert!(is_restricted_ip(&"0.0.0.0".parse().unwrap()));

    assert!(is_restricted_ip(&"::1".parse().unwrap()));
    assert!(is_restricted_ip(&"::".parse().unwrap()));
    assert!(is_restricted_ip(&"fe80::1".parse().unwrap()));
    assert!(is_restricted_ip(&"fc00::1".parse().unwrap()));
    assert!(is_restricted_ip(&"ff02::1".parse().unwrap()));
    assert!(is_restricted_ip(&"::ffff:127.0.0.1".parse().unwrap()));
    assert!(is_restricted_ip(&"::ffff:169.254.169.254".parse().unwrap()));

    assert!(!is_restricted_ip(&"8.8.8.8".parse().unwrap()));
    assert!(!is_restricted_ip(&"142.250.190.78".parse().unwrap()));
    assert!(!is_restricted_ip(&"2606:4700:4700::1111".parse().unwrap()));
}

#[test]
fn test_url_syntax_validation() {
    assert!(validate_http_url_syntax("https://www.youtube.com/watch?v=dQw4w9WgXcQ").is_ok());
    assert!(validate_http_url_syntax("file:///etc/passwd").is_err());
    assert!(validate_http_url_syntax("javascript:alert(1)").is_err());
    assert!(validate_http_url_syntax("ftp://example.com/a.mp4").is_err());
    assert!(validate_http_url_syntax("https://user:pass@www.youtube.com/").is_err());
    assert!(validate_http_url_syntax("https://youtube.com@evil.com/").is_err());
    assert!(validate_http_url_syntax("http://127.0.0.1:5050/api/settings").is_err());
    assert!(validate_http_url_syntax("http://169.254.169.254/latest/meta-data").is_err());
    assert!(validate_http_url_syntax("http://localhost:8080").is_err());
    assert!(validate_http_url_syntax("http://[::1]:5050").is_err());
    assert!(validate_http_url_syntax("http://[::ffff:127.0.0.1]/").is_err());
}

#[tokio::test]
async fn test_media_transfer_outlasts_per_chunk_timeout_and_fails_on_stall() {
    use tokio::io::AsyncReadExt;
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    tokio::spawn(async move {
        for _ in 0..3 {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut req = [0u8; 1024];
                let n = sock.read(&mut req).await.unwrap_or(0);
                let text = String::from_utf8_lossy(&req[..n]);
                if text.contains("/slow") {
                    // Send 10 chunks every 80ms = 800ms total (> 250ms read timeout!), verifying
                    // no total request timeout cuts off healthy streaming transfers.
                    let _ = sock
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 50\r\nConnection: close\r\n\r\n",
                        )
                        .await;
                    for _ in 0..10 {
                        let _ = sock.write_all(b"12345").await;
                        tokio::time::sleep(Duration::from_millis(80)).await;
                    }
                } else if text.contains("/stall") {
                    let _ = sock
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\n",
                        )
                        .await;
                    let _ = sock.write_all(b"abc").await;
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            });
        }
    });

    let tmp = std::env::temp_dir().join(format!("protube_ng_t_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    let (_c_tx, c_rx) = watch::channel(false);
    let (_s_tx, s_rx) = watch::channel(false);

    // Slow healthy stream lasts 800ms (> 250ms read_timeout) and must succeed
    let slow_dest = tmp.join("slow.bin");
    stream_media_with_options(
        &format!("http://127.0.0.1:{port}/slow"),
        &slow_dest,
        c_rx.clone(),
        s_rx.clone(),
        Duration::from_millis(250),
        true,
    )
    .await
    .unwrap();
    assert_eq!(std::fs::read(&slow_dest).unwrap().len(), 50);

    // Stalled stream must fail cleanly after read timeout
    let stall_dest = tmp.join("stall.bin");
    let stall_res = stream_media_with_options(
        &format!("http://127.0.0.1:{port}/stall"),
        &stall_dest,
        c_rx.clone(),
        s_rx.clone(),
        Duration::from_millis(200),
        true,
    )
    .await;
    assert!(stall_res.is_err());

    // Cancel stops active download inside chunk loop
    let (c_tx2, c_rx2) = watch::channel(false);
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(60)).await;
        let _ = c_tx2.send(true);
    });
    let cancel_res = stream_media_with_options(
        &format!("http://127.0.0.1:{port}/stall"),
        &tmp.join("cancel.bin"),
        c_rx2,
        s_rx,
        Duration::from_secs(5),
        true,
    )
    .await;
    assert!(cancel_res
        .unwrap_err()
        .to_string()
        .to_lowercase()
        .contains("cancelled"));

    std::fs::remove_dir_all(&tmp).ok();
}

#[tokio::test]
async fn test_cross_origin_and_downgrade_redirect_strips_sensitive_headers() {
    use tokio::io::AsyncReadExt;
    use tokio::net::TcpListener;

    let target_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target_port = target_listener.local_addr().unwrap().port();
    let captured_headers = std::sync::Arc::new(tokio::sync::Mutex::new(String::new()));
    let captured_clone = captured_headers.clone();

    tokio::spawn(async move {
        if let Ok((mut sock, _)) = target_listener.accept().await {
            let mut buf = [0u8; 2048];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            *captured_clone.lock().await = String::from_utf8_lossy(&buf[..n]).to_string();
            let _ = sock
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .await;
        }
    });

    let redirector = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let redir_port = redirector.local_addr().unwrap().port();
    tokio::spawn(async move {
        if let Ok((mut sock, _)) = redirector.accept().await {
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf).await;
            let msg = format!(
                "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{target_port}/cdn\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            let _ = sock.write_all(msg.as_bytes()).await;
        }
    });

    let mut hdrs = HeaderMap::new();
    hdrs.insert(AUTHORIZATION, "Bearer super-secret-token".parse().unwrap());
    hdrs.insert(COOKIE, "session=secret-cookie".parse().unwrap());
    hdrs.insert("x-custom-safe", "public-val".parse().unwrap());

    let resp = fetch_validated_with_headers(
        &format!("http://127.0.0.1:{redir_port}/start"),
        &hdrs,
        ClientKind::Metadata,
        true,
    )
    .await
    .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let seen = captured_headers.lock().await.to_ascii_lowercase();
    assert!(
        !seen.contains("authorization:") && !seen.contains("super-secret-token"),
        "Authorization header must be stripped on cross-origin redirect, saw: {seen}"
    );
    assert!(
        !seen.contains("cookie:") && !seen.contains("secret-cookie"),
        "Cookie header must be stripped on cross-origin redirect, saw: {seen}"
    );
    assert!(
        seen.contains("x-custom-safe: public-val"),
        "Non-credential custom headers should be preserved"
    );

    // HTTPS -> HTTP downgrade strips Referer as well
    let mut downgrade_hdrs = HeaderMap::new();
    downgrade_hdrs.insert(AUTHORIZATION, "Bearer tok".parse().unwrap());
    downgrade_hdrs.insert(REFERER, "https://example.com/private".parse().unwrap());
    strip_sensitive_headers_for_redirect(
        &mut downgrade_hdrs,
        &Url::parse("https://example.com/a").unwrap(),
        &Url::parse("http://example.com/b").unwrap(),
    );
    assert!(!downgrade_hdrs.contains_key(AUTHORIZATION));
    assert!(!downgrade_hdrs.contains_key(REFERER));
}

#[tokio::test]
async fn test_bounded_metadata_response_rejects_oversized_payloads() {
    use tokio::io::AsyncReadExt;
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        for _ in 0..2 {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.contains("/declared-big") {
                    let _ = sock
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 50000000\r\nConnection: close\r\n\r\nhi")
                        .await;
                } else {
                    // Missing Content-Length (chunked / streamed close) sending 2000 bytes
                    let _ = sock
                        .write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n")
                        .await;
                    let big = vec![b'a'; 2000];
                    let _ = sock.write_all(&big).await;
                }
            });
        }
    });

    let resp1 = fetch_validated_with_kind(
        &format!("http://127.0.0.1:{port}/declared-big"),
        ClientKind::Metadata,
        true,
    )
    .await
    .unwrap();
    let err1 = read_bounded_response_bytes(resp1, 1024).await.unwrap_err();
    assert!(err1.to_string().contains("exceeds maximum allowed"));

    let resp2 = fetch_validated_with_kind(
        &format!("http://127.0.0.1:{port}/streamed-big"),
        ClientKind::Metadata,
        true,
    )
    .await
    .unwrap();
    let err2 = read_bounded_response_bytes(resp2, 1024).await.unwrap_err();
    assert!(err2.to_string().contains("exceeded maximum allowed"));
}

#[tokio::test]
async fn test_ssrf_connect_proxy_blocks_loopback_and_metadata_targets() {
    use tokio::io::AsyncReadExt;

    let proxy = SsrfConnectProxy::start().await.unwrap();
    let proxy_addr = format!("127.0.0.1:{}", proxy.port);

    for target in ["127.0.0.1:80", "169.254.169.254:80", "localhost:5050"] {
        let mut stream = TcpStream::connect(&proxy_addr).await.unwrap();
        let req = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n\r\n");
        stream.write_all(req.as_bytes()).await.unwrap();
        let mut resp = [0u8; 512];
        let n = stream.read(&mut resp).await.unwrap();
        let txt = String::from_utf8_lossy(&resp[..n]);
        assert!(
            txt.starts_with("HTTP/1.1 403"),
            "proxy must reject {target} with 403, got: {txt}"
        );
    }
}
