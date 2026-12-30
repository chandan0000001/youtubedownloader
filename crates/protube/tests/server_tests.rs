use std::net::{IpAddr, Ipv4Addr};

use axum::http::{header, HeaderMap, StatusCode};
use protube::auth::*;
use protube::ports::*;
use protube::range::*;
use protube::tls::*;
use tokio::net::TcpListener;

// ─── Auth tests ───────────────────────────────────────────────────────────────

#[test]
fn test_pairing_exchange_expiration_and_revocation() {
    let mgr = AuthManager::new(true, true, Some("TESTCODE".into()));
    let ip: IpAddr = "192.168.1.50".parse().unwrap();

    // Wrong code fails
    assert!(mgr.attempt_pair(ip, "WRONGCODE").is_err());

    // Correct code succeeds and rotates pairing code (one-time)
    let session = mgr.attempt_pair(ip, "TESTCODE").unwrap();
    assert!(mgr.validate_session(&session.token).is_some());
    assert!(
        mgr.attempt_pair(ip, "TESTCODE").is_err(),
        "pairing code must rotate after use"
    );

    // Logout revokes session
    assert!(mgr.revoke_session(&session.token));
    assert!(mgr.validate_session(&session.token).is_none());
}

#[test]
fn test_bruteforce_lockout() {
    let mgr = AuthManager::new(true, true, Some("SECRET99".into()));
    let ip: IpAddr = "10.0.0.25".parse().unwrap();

    for _ in 0..MAX_FAILS_PER_IP_WINDOW {
        let err = mgr.attempt_pair(ip, "BADCODE").unwrap_err();
        assert_eq!(err.0, StatusCode::UNAUTHORIZED);
    }

    // Next attempt even with correct code is rate-limited
    let err = mgr.attempt_pair(ip, "SECRET99").unwrap_err();
    assert_eq!(err.0, StatusCode::TOO_MANY_REQUESTS);
}

#[test]
fn test_origin_and_query_credential_checks() {
    assert!(has_query_credentials(Some("pin=1234")));
    assert!(has_query_credentials(Some("foo=1&token=abc")));
    assert!(!has_query_credentials(Some("view=queue")));

    let mut hdrs = HeaderMap::new();
    hdrs.insert(header::HOST, "192.168.1.10:5050".parse().unwrap());
    hdrs.insert(header::ORIGIN, "https://192.168.1.10:5050".parse().unwrap());
    assert!(validate_origin_same_site(&hdrs, true));

    hdrs.insert(header::ORIGIN, "https://evil.example".parse().unwrap());
    assert!(!validate_origin_same_site(&hdrs, true));
}

#[test]
fn test_global_bruteforce_rejects_even_correct_code_with_429() {
    let mgr = AuthManager::try_new(true, true, Some("VALIDKEY8".into())).unwrap();

    // Short pairing codes must be rejected cleanly
    assert!(AuthManager::try_new(true, true, Some("1234567".into())).is_err());

    // Burn through 20 global failures across distinct IPs (4 each from 5 IPs so none hit per-IP lockout first)
    for subnet in 1..=5 {
        let ip: IpAddr = format!("192.168.1.{subnet}").parse().unwrap();
        for _ in 0..4 {
            let err = mgr.attempt_pair(ip, "WRONGKEY").unwrap_err();
            assert_eq!(err.0, StatusCode::UNAUTHORIZED);
        }
    }

    // Now even a fresh IP submitting the CORRECT pairing code receives HTTP 429
    let fresh_ip: IpAddr = "192.168.1.250".parse().unwrap();
    let blocked = mgr.attempt_pair(fresh_ip, "VALIDKEY8").unwrap_err();
    assert_eq!(blocked.0, StatusCode::TOO_MANY_REQUESTS);
}

#[test]
fn test_expired_pairing_recovers_after_host_rotation() {
    let mgr = AuthManager::try_new(true, true, Some("INITCODE8".into())).unwrap();
    mgr.expire_pairing_for_test();

    let ip: IpAddr = "192.168.1.77".parse().unwrap();
    let exp_err = mgr.attempt_pair(ip, "INITCODE8").unwrap_err();
    assert_eq!(exp_err.0, StatusCode::UNAUTHORIZED);

    // Simulate host pressing Enter -> rotates code with fresh TTL without restarting server
    let (new_code, ttl) = mgr.rotate_pairing_code();
    assert!(ttl > 0);
    let session = mgr.attempt_pair(ip, &new_code).unwrap();
    assert!(mgr.validate_session(&session.token).is_some());
}

#[test]
fn test_dynamic_port_host_origin_and_session_cookie_isolation() {
    let mut hdrs = HeaderMap::new();
    hdrs.insert(header::HOST, "127.0.0.1:5173".parse().unwrap());
    hdrs.insert(header::ORIGIN, "http://127.0.0.1:5173".parse().unwrap());
    assert!(validate_local_host_for_port(&hdrs, Some(5173), false));
    assert!(validate_origin_same_site_for_port(&hdrs, false, Some(5173)));

    // Wrong bound port must be rejected on BOTH Host and Origin checks
    assert!(!validate_local_host_for_port(&hdrs, Some(5050), false));
    assert!(!validate_origin_same_site_for_port(
        &hdrs,
        false,
        Some(5050)
    ));

    // DNS rebinding domain must always be rejected even on matching port
    let mut dns_hdrs = HeaderMap::new();
    dns_hdrs.insert(header::HOST, "evil.example:5173".parse().unwrap());
    dns_hdrs.insert(header::ORIGIN, "http://evil.example:5173".parse().unwrap());
    assert!(!validate_local_host_for_port(&dns_hdrs, Some(5173), false));

    // Two server instances on different ports produce isolated cookie names & tokens
    let auth_a = AuthManager::new_for_port(true, false, Some("CODEAAA1".into()), 5173);
    let auth_b = AuthManager::new_for_port(true, false, Some("CODEBBB2".into()), 8080);
    assert_eq!(auth_a.cookie_name(), "protube_session_5173");
    assert_eq!(auth_b.cookie_name(), "protube_session_8080");

    let ip: IpAddr = "127.0.0.1".parse().unwrap();
    let sess_a = auth_a.attempt_pair(ip, "CODEAAA1").unwrap();
    assert!(auth_a.validate_session(&sess_a.token).is_some());
    assert!(auth_b.validate_session(&sess_a.token).is_none());

    let hdr_from_a = auth_a.session_cookie_header(&sess_a.token, false);
    assert!(hdr_from_a.starts_with("protube_session_5173="));
    let mut cookie_hdrs = HeaderMap::new();
    cookie_hdrs.insert(
        header::COOKIE,
        hdr_from_a.split(';').next().unwrap().parse().unwrap(),
    );
    assert_eq!(
        auth_a.extract_cookie(&cookie_hdrs).as_deref(),
        Some(sess_a.token.as_str())
    );
    assert!(auth_b.extract_cookie(&cookie_hdrs).is_none());
}

// ─── Ports tests ──────────────────────────────────────────────────────────────

#[test]
fn test_shorthand_and_port_arg_parsing_and_conflicts() {
    // Normal CLI mode
    let cli_only = preprocess_cli_args(["protube"]).unwrap();
    assert_eq!(cli_only, vec!["protube"]);

    // Numeric shorthands normalize cleanly
    for p in ["5050", "5173", "8080", "9000"] {
        let res = preprocess_cli_args(["protube", &format!("--{p}")]).unwrap();
        assert_eq!(res, vec!["protube", "--port", p]);
    }

    // Auto allocation
    assert_eq!(
        preprocess_cli_args(["protube", "--port", "auto"]).unwrap(),
        vec!["protube", "--port", "auto"]
    );
    assert_eq!(
        preprocess_cli_args(["protube", "--port=auto"]).unwrap(),
        vec!["protube", "--port", "auto"]
    );

    // Unrelated flags and --doctor / --setup / --auto remain untouched
    assert_eq!(
        preprocess_cli_args(["protube", "--setup", "--auto"]).unwrap(),
        vec!["protube", "--setup", "--auto"]
    );
    assert_eq!(
        preprocess_cli_args(["protube", "--doctor", "--json"]).unwrap(),
        vec!["protube", "--doctor", "--json"]
    );

    // Reject invalid, zero, negative, out-of-range, browser-restricted, and conflicting flags
    for bad in [
        vec!["protube", "--0"],
        vec!["protube", "--65536"],
        vec!["protube", "---5"],
        vec!["protube", "--5050abc"],
        vec!["protube", "--6000"],
        vec!["protube", "--port", "0"],
        vec!["protube", "--port", "-5"],
        vec!["protube", "--port", "70000"],
        vec!["protube", "--port", "6000"],
        vec!["protube", "--port", "abc"],
        vec!["protube", "--5050", "--port", "8080"],
        vec!["protube", "--5050", "--8080"],
        vec!["protube", "--port", "5050", "--port", "5173"],
        vec!["protube", "--port"],
    ] {
        assert!(
            preprocess_cli_args(bad.clone()).is_err(),
            "expected error for {:?}",
            bad
        );
    }
}

#[test]
fn test_whatwg_browser_restricted_ports() {
    assert!(is_browser_restricted_port(6000).is_some());
    assert!(is_browser_restricted_port(22).is_some());
    assert!(is_browser_restricted_port(5060).is_some());
    assert!(is_browser_restricted_port(10080).is_some());
    assert!(is_browser_restricted_port(5050).is_none());
    assert!(is_browser_restricted_port(5173).is_none());
    assert!(is_browser_restricted_port(8080).is_none());
    assert!(is_browser_restricted_port(9000).is_none());

    assert!(validate_requested_port(6000).is_err());
    assert!(validate_requested_port(0).is_err());
    assert!(validate_requested_port(5050).is_ok());
}

#[tokio::test]
async fn test_auto_port_bind_and_occupied_port_non_interactive_rejection() {
    let loop_ip = IpAddr::V4(Ipv4Addr::LOCALHOST);

    // Auto allocation returns an unbound-before unrestricted listener on a valid port
    let bound_a = resolve_and_bind_listener(loop_ip, PortSpec::Auto, false)
        .await
        .unwrap();
    let bound_b = resolve_and_bind_listener(loop_ip, PortSpec::Auto, false)
        .await
        .unwrap();
    assert_ne!(bound_a.actual_port, bound_b.actual_port);
    assert!(is_browser_restricted_port(bound_a.actual_port).is_none());
    assert!(is_browser_restricted_port(bound_b.actual_port).is_none());

    // Attempting to bind bound_a's occupied port in non-interactive mode must fail cleanly with suggestion
    let err = resolve_and_bind_listener(loop_ip, PortSpec::Fixed(bound_a.actual_port), false)
        .await
        .unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("already in use"));
    assert!(msg.contains(&bound_a.actual_port.to_string()));

    // Concurrent attempts to bind the exact same fixed port: at most one wins, others get Err
    drop(bound_b);
    for attempt in 0..8 {
        let probe = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target_port = probe.local_addr().unwrap().port();
        drop(probe);

        let (r1, r2) = tokio::join!(
            resolve_and_bind_listener(loop_ip, PortSpec::Fixed(target_port), false),
            resolve_and_bind_listener(loop_ip, PortSpec::Fixed(target_port), false),
        );
        // A released probe is not a reservation: another test/process may
        // claim it before either contender binds. Retry only that conflict.
        let both_conflicted = [&r1, &r2].iter().all(|r| {
            r.as_ref()
                .err()
                .is_some_and(|e| e.downcast_ref::<PortConflictError>().is_some())
        });
        if both_conflicted && attempt < 7 {
            continue;
        }
        let ok_count = usize::from(r1.is_ok()) + usize::from(r2.is_ok());
        assert_eq!(
            ok_count, 1,
            "exactly one concurrent binder must succeed: {r1:?}; {r2:?}"
        );

        // Releasing listener frees the port for subsequent bind
        drop(r1);
        drop(r2);
        let rebound = resolve_and_bind_listener(loop_ip, PortSpec::Fixed(target_port), false)
            .await
            .unwrap();
        assert_eq!(rebound.actual_port, target_port);
        break;
    }
}

// ─── TLS tests ────────────────────────────────────────────────────────────────

#[test]
fn test_generate_and_build_tls_config() {
    let dir = std::env::temp_dir().join(format!("protube_tls_{}", generate_random_hex(8)));
    let ip1: IpAddr = "192.168.1.42".parse().unwrap();
    let mat1 = generate_and_load_in_dir(&dir, Some(ip1)).unwrap();
    assert!(mat1.cert_path.exists());
    assert!(!mat1.sha256_fingerprint.is_empty());

    // Same LAN IP on restart reuses existing cert with identical fingerprint
    let mat2 = generate_and_load_in_dir(&dir, Some(ip1)).unwrap();
    assert_eq!(mat1.sha256_fingerprint, mat2.sha256_fingerprint);

    // Changed LAN IP regenerates cert for the new address
    let ip2: IpAddr = "192.168.1.99".parse().unwrap();
    let mat3 = generate_and_load_in_dir(&dir, Some(ip2)).unwrap();
    assert_ne!(mat1.sha256_fingerprint, mat3.sha256_fingerprint);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.join("protube-lan-key.pem"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    std::fs::remove_dir_all(&dir).ok();
}

// ─── Range tests ──────────────────────────────────────────────────────────────

#[test]
fn test_standard_open_suffix_and_large_files() {
    let len_5gb: u64 = 5 * 1024 * 1024 * 1024;
    assert_eq!(
        parse_byte_range_rfc9110("bytes=0-1023", len_5gb),
        RangeDecision::Single {
            start: 0,
            end: 1023
        }
    );
    assert_eq!(
        parse_byte_range_rfc9110("bytes=4294967296-", len_5gb),
        RangeDecision::Single {
            start: 4_294_967_296,
            end: len_5gb - 1
        }
    );
    assert_eq!(
        parse_byte_range_rfc9110("bytes=-512", len_5gb),
        RangeDecision::Single {
            start: len_5gb - 512,
            end: len_5gb - 1
        }
    );
    assert_eq!(
        parse_byte_range_rfc9110("bytes=-9999999999999", 1000),
        RangeDecision::Single { start: 0, end: 999 }
    );
    // Clamp end past EOF
    assert_eq!(
        parse_byte_range_rfc9110("bytes=500-99999", 1000),
        RangeDecision::Single {
            start: 500,
            end: 999
        }
    );
}

#[test]
fn test_unsatisfiable_empty_and_multi_range() {
    assert_eq!(
        parse_byte_range_rfc9110("bytes=1000-2000", 1000),
        RangeDecision::Unsatisfiable
    );
    assert_eq!(
        parse_byte_range_rfc9110("bytes=500-100", 1000),
        RangeDecision::Unsatisfiable
    );
    assert_eq!(
        parse_byte_range_rfc9110("bytes=-0", 1000),
        RangeDecision::Unsatisfiable
    );
    assert_eq!(
        parse_byte_range_rfc9110("bytes=0-0", 0),
        RangeDecision::Unsatisfiable
    );
    assert_eq!(
        parse_byte_range_rfc9110("bytes=0-10, 20-30", 1000),
        RangeDecision::Full
    );
}

#[test]
fn test_if_range_conditional() {
    assert_eq!(
        evaluate_range_headers(
            Some("bytes=0-99"),
            Some("\"abc\""),
            "\"abc\"",
            "Thu, 01 Jan 1970 00:00:00 GMT",
            1000
        ),
        RangeDecision::Single { start: 0, end: 99 }
    );
    assert_eq!(
        evaluate_range_headers(
            Some("bytes=0-99"),
            Some("\"old\""),
            "\"abc\"",
            "Thu, 01 Jan 1970 00:00:00 GMT",
            1000
        ),
        RangeDecision::Full
    );
}
