use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{Extension, Request, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use rand::{Rng, RngExt};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

const SESSION_COOKIE_NAME: &str = "protube_session";
const PAIRING_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
pub const MIN_PAIRING_CODE_LEN: usize = 8;
const PAIRING_CODE_LEN: usize = 8;
const PAIRING_TTL: Duration = Duration::from_secs(5 * 60);
const SESSION_TTL: Duration = Duration::from_secs(12 * 60 * 60);
const MAX_ACTIVE_SESSIONS: usize = 64;

// Brute-force protection limits
const MAX_FAILS_PER_IP_WINDOW: usize = 5;
const FAIL_WINDOW: Duration = Duration::from_secs(60);
const LOCKOUT_DURATION: Duration = Duration::from_secs(5 * 60);
const MAX_GLOBAL_FAILS_WINDOW: usize = 20;

// Remote job submission rate limit
const MAX_REMOTE_JOBS_PER_MINUTE: usize = 20;

#[derive(Debug, Clone, Copy)]
pub struct PeerAddr(pub SocketAddr);

#[derive(Debug, Clone)]
pub struct SessionRecord {
    pub token: String,
    pub csrf_token: String,
    pub client_ip: IpAddr,
    pub created_at: Instant,
    pub expires_at: Instant,
}

#[derive(Debug, Clone)]
struct PairingCodeState {
    code: String,
    expires_at: Instant,
}

#[derive(Debug, Default)]
struct IpRateRecord {
    failed_times: VecDeque<Instant>,
    locked_until: Option<Instant>,
}

struct AuthInner {
    auth_required: bool,
    tls_enabled: bool,
    pairing: PairingCodeState,
    sessions: HashMap<String, SessionRecord>,
    ip_failures: HashMap<IpAddr, IpRateRecord>,
    global_failures: VecDeque<Instant>,
    job_submissions: HashMap<IpAddr, VecDeque<Instant>>,
}

#[derive(Clone)]
pub struct AuthManager {
    inner: Arc<Mutex<AuthInner>>,
}

impl AuthManager {
    pub fn try_new(
        auth_required: bool,
        tls_enabled: bool,
        custom_pairing_code: Option<String>,
    ) -> anyhow::Result<Self> {
        let code = match custom_pairing_code
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            Some(c) => {
                if c.chars().count() < MIN_PAIRING_CODE_LEN {
                    anyhow::bail!(
                        "--pairing-code must be at least {MIN_PAIRING_CODE_LEN} characters long"
                    );
                }
                c
            }
            None => generate_pairing_code(),
        };
        let now = Instant::now();
        Ok(Self {
            inner: Arc::new(Mutex::new(AuthInner {
                auth_required,
                tls_enabled,
                pairing: PairingCodeState {
                    code,
                    expires_at: now + PAIRING_TTL,
                },
                sessions: HashMap::new(),
                ip_failures: HashMap::new(),
                global_failures: VecDeque::new(),
                job_submissions: HashMap::new(),
            })),
        })
    }

    pub fn new(
        auth_required: bool,
        tls_enabled: bool,
        custom_pairing_code: Option<String>,
    ) -> Self {
        Self::try_new(auth_required, tls_enabled, custom_pairing_code)
            .expect("invalid pairing code configuration")
    }

    pub fn is_auth_required(&self) -> bool {
        self.inner.lock().map(|g| g.auth_required).unwrap_or(true)
    }

    pub fn is_tls_enabled(&self) -> bool {
        self.inner.lock().map(|g| g.tls_enabled).unwrap_or(false)
    }

    pub fn current_pairing_code_for_terminal(&self) -> (String, u64) {
        let mut g = self.inner.lock().expect("auth lock");
        let now = Instant::now();
        if now >= g.pairing.expires_at {
            g.pairing.code = generate_pairing_code();
            g.pairing.expires_at = now + PAIRING_TTL;
        }
        let rem = g
            .pairing
            .expires_at
            .saturating_duration_since(now)
            .as_secs();
        (g.pairing.code.clone(), rem)
    }

    pub fn rotate_pairing_code(&self) -> (String, u64) {
        let mut g = self.inner.lock().expect("auth lock");
        let now = Instant::now();
        g.pairing.code = generate_pairing_code();
        g.pairing.expires_at = now + PAIRING_TTL;
        (g.pairing.code.clone(), PAIRING_TTL.as_secs())
    }

    pub fn attempt_pair(
        &self,
        client_ip: IpAddr,
        submitted_code: &str,
    ) -> Result<SessionRecord, (StatusCode, String, Option<u64>)> {
        let mut g = self.inner.lock().expect("auth lock");
        let now = Instant::now();
        let ip = client_ip.to_canonical();

        while let Some(&front) = g.global_failures.front() {
            if now.duration_since(front) > FAIL_WINDOW {
                g.global_failures.pop_front();
            } else {
                break;
            }
        }
        g.ip_failures.retain(|_, rec| {
            rec.locked_until.is_some_and(|until| now < until)
                || rec
                    .failed_times
                    .iter()
                    .any(|failed_at| now.duration_since(*failed_at) <= FAIL_WINDOW)
        });

        // Reject every pairing attempt when global brute-force window is saturated,
        // before checking expiry or comparing the pairing code.
        if g.global_failures.len() >= MAX_GLOBAL_FAILS_WINDOW {
            let wait = g
                .global_failures
                .front()
                .map(|oldest| {
                    FAIL_WINDOW
                        .saturating_sub(now.duration_since(*oldest))
                        .as_secs()
                        .max(1)
                })
                .unwrap_or(60);
            return Err((
                StatusCode::TOO_MANY_REQUESTS,
                "Too many invalid pairing attempts globally. Wait before retrying.".into(),
                Some(wait),
            ));
        }

        // Check per-IP lockout
        if let Some(rec) = g.ip_failures.get_mut(&ip) {
            if let Some(until) = rec.locked_until {
                if now < until {
                    let wait = until.saturating_duration_since(now).as_secs().max(1);
                    return Err((
                        StatusCode::TOO_MANY_REQUESTS,
                        format!("Too many invalid pairing attempts. Locked out for {wait}s."),
                        Some(wait),
                    ));
                }
                rec.locked_until = None;
            }
            while let Some(&front) = rec.failed_times.front() {
                if now.duration_since(front) > FAIL_WINDOW {
                    rec.failed_times.pop_front();
                } else {
                    break;
                }
            }
        }

        if now >= g.pairing.expires_at {
            return Err((
                StatusCode::UNAUTHORIZED,
                "Pairing code has expired. Generate a new pairing code on the host.".into(),
                None,
            ));
        }

        if !constant_time_eq_hashed(&g.pairing.code, submitted_code.trim()) {
            g.global_failures.push_back(now);
            let rec = g.ip_failures.entry(ip).or_default();
            rec.failed_times.push_back(now);
            if rec.failed_times.len() >= MAX_FAILS_PER_IP_WINDOW {
                rec.locked_until = Some(now + LOCKOUT_DURATION);
                rec.failed_times.clear();
            }
            return Err((
                StatusCode::UNAUTHORIZED,
                "Invalid pairing code.".into(),
                None,
            ));
        }

        // Valid code: clear failure tracking for IP and rotate pairing code (one-time exchange)
        g.ip_failures.remove(&ip);
        g.pairing.code = generate_pairing_code();
        g.pairing.expires_at = now + PAIRING_TTL;

        // Prune expired sessions and cap active sessions
        g.sessions.retain(|_, s| now < s.expires_at);
        if g.sessions.len() >= MAX_ACTIVE_SESSIONS {
            if let Some(oldest_key) = g
                .sessions
                .iter()
                .min_by_key(|(_, s)| s.created_at)
                .map(|(k, _)| k.clone())
            {
                g.sessions.remove(&oldest_key);
            }
        }

        let session = SessionRecord {
            token: generate_random_hex(32),
            csrf_token: generate_random_hex(32),
            client_ip: ip,
            created_at: now,
            expires_at: now + SESSION_TTL,
        };
        g.sessions.insert(session.token.clone(), session.clone());
        Ok(session)
    }

    pub fn validate_session(&self, token: &str) -> Option<SessionRecord> {
        let mut g = self.inner.lock().ok()?;
        let now = Instant::now();
        g.sessions.retain(|_, s| now < s.expires_at);

        // Constant-time lookup across active sessions
        let mut matched: Option<SessionRecord> = None;
        for (k, v) in &g.sessions {
            if constant_time_eq_hashed(k, token) {
                matched = Some(v.clone());
            }
        }
        matched
    }

    pub fn revoke_session(&self, token: &str) -> bool {
        let mut g = self.inner.lock().expect("auth lock");
        let target = g
            .sessions
            .keys()
            .find(|k| constant_time_eq_hashed(k, token))
            .cloned();
        if let Some(key) = target {
            g.sessions.remove(&key);
            true
        } else {
            false
        }
    }

    pub fn revoke_all_sessions(&self) -> usize {
        let mut g = self.inner.lock().expect("auth lock");
        let count = g.sessions.len();
        g.sessions.clear();
        count
    }

    pub fn check_job_submission_rate(&self, client_ip: IpAddr) -> bool {
        let mut g = self.inner.lock().expect("auth lock");
        let now = Instant::now();
        let ip = client_ip.to_canonical();
        let q = g.job_submissions.entry(ip).or_default();
        while let Some(&front) = q.front() {
            if now.duration_since(front) > Duration::from_secs(60) {
                q.pop_front();
            } else {
                break;
            }
        }
        if q.len() >= MAX_REMOTE_JOBS_PER_MINUTE {
            false
        } else {
            q.push_back(now);
            true
        }
    }

    pub fn session_cookie_header(&self, token: &str, clear: bool) -> String {
        let tls = self.is_tls_enabled();
        let secure_attr = if tls { "; Secure" } else { "" };
        if clear {
            format!(
                "{SESSION_COOKIE_NAME}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0{secure_attr}"
            )
        } else {
            let max_age = SESSION_TTL.as_secs();
            format!(
                "{SESSION_COOKIE_NAME}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}{secure_attr}"
            )
        }
    }
}

pub fn generate_pairing_code() -> String {
    let mut rng = rand::rng();
    (0..PAIRING_CODE_LEN)
        .map(|_| {
            let idx = rng.random_range(0..PAIRING_ALPHABET.len());
            PAIRING_ALPHABET[idx] as char
        })
        .collect()
}

pub fn generate_random_hex(num_bytes: usize) -> String {
    let mut rng = rand::rng();
    let mut bytes = vec![0u8; num_bytes];
    rng.fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Constant-time string comparison by hashing both inputs with SHA-256 first
/// so input length differences never leak via comparison timing.
pub fn constant_time_eq_hashed(a: &str, b: &str) -> bool {
    let da = Sha256::digest(a.as_bytes());
    let db = Sha256::digest(b.as_bytes());
    bool::from(da.ct_eq(&db))
}

pub fn extract_session_cookie(headers: &HeaderMap) -> Option<String> {
    let cookie_hdr = headers.get(header::COOKIE)?.to_str().ok()?;
    for part in cookie_hdr.split(';') {
        let trimmed = part.trim();
        if let Some((k, v)) = trimmed.split_once('=') {
            if k.trim() == SESSION_COOKIE_NAME {
                let val = v.trim();
                if !val.is_empty() {
                    return Some(val.to_string());
                }
            }
        }
    }
    None
}

pub fn has_query_credentials(query: Option<&str>) -> bool {
    let Some(q) = query else {
        return false;
    };
    for pair in q.split('&') {
        let key = pair
            .split('=')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if matches!(
            key.as_str(),
            "pin" | "token" | "session" | "auth" | "pairing_code" | "code"
        ) {
            return true;
        }
    }
    false
}

/// Validate `Origin` header (and `Sec-Fetch-Site`) against the server's `Host` header to block CSRF/cross-origin abuse.
pub fn validate_origin_same_site(headers: &HeaderMap, tls_enabled: bool) -> bool {
    if let Some(sfs) = headers.get("sec-fetch-site").and_then(|v| v.to_str().ok()) {
        if sfs.eq_ignore_ascii_case("cross-site") {
            return false;
        }
    }

    let Some(origin_raw) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
        return true; // Non-browser CLI / same-origin navigation without Origin
    };
    let origin = origin_raw.trim();
    if origin == "null" {
        return false;
    }

    let Some(host_hdr) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let expected_scheme = if tls_enabled { "https" } else { "http" };
    let expected = format!("{expected_scheme}://{}", host_hdr.trim());
    origin.eq_ignore_ascii_case(&expected)
}

/// Reject arbitrary DNS Host values on this loopback/LAN service. In particular,
/// Origin-vs-Host matching alone is not sufficient against browser DNS rebinding.
pub fn validate_local_host(headers: &HeaderMap) -> bool {
    let Some(raw) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let Ok(authority) = raw.parse::<axum::http::uri::Authority>() else {
        return false;
    };
    let host = authority
        .host()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.');
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    host.parse::<IpAddr>().is_ok()
}

#[derive(Clone)]
pub struct AuthMiddlewareState {
    pub auth: AuthManager,
}

/// Centralized Axum middleware protecting all `/api/*` routes.
pub async fn auth_middleware(
    State(state): State<AuthMiddlewareState>,
    Extension(PeerAddr(peer_addr)): Extension<PeerAddr>,
    req: Request<Body>,
    next: Next,
) -> Response {
    let path = req.uri().path().to_string();
    let method = req.method().clone();
    let headers = req.headers().clone();

    // Never allow credentials in URL query parameters
    if has_query_credentials(req.uri().query()) {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "error": "Passing credentials in URL query parameters is not permitted."
            })),
        )
            .into_response();
    }

    if !validate_local_host(&headers) {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": "Unrecognized Host header." })),
        )
            .into_response();
    }

    // Strict same-origin validation on every API request
    if !validate_origin_same_site(&headers, state.auth.is_tls_enabled()) {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({
                "error": "Cross-origin request rejected."
            })),
        )
            .into_response();
    }

    // Inside `.nest("/api", api_router)`, Axum strips `/api` from `req.uri().path()`.
    let normalized_path = path.strip_prefix("/api").unwrap_or(&path);
    if matches!(normalized_path, "/health" | "/auth/status" | "/auth/pair") {
        return next.run(req).await;
    }

    let peer_is_loopback = peer_addr.ip().to_canonical().is_loopback();
    let auth_enforced = state.auth.is_auth_required() || !peer_is_loopback;

    if !auth_enforced {
        return next.run(req).await;
    }

    let Some(token) = extract_session_cookie(&headers) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(
                serde_json::json!({ "error": "Authentication required. Pair this device first." }),
            ),
        )
            .into_response();
    };

    let Some(session) = state.auth.validate_session(&token) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "error": "Session expired or revoked. Please pair again." })),
        )
            .into_response();
    };

    // Enforce CSRF token on all state-changing requests
    let is_mutating = matches!(
        method,
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    );
    if is_mutating {
        let csrf_hdr = headers
            .get("x-protube-csrf")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if csrf_hdr.is_empty() || !constant_time_eq_hashed(&session.csrf_token, csrf_hdr) {
            return (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({ "error": "Missing or invalid CSRF token." })),
            )
                .into_response();
        }
    }

    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;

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
        {
            let mut g = mgr.inner.lock().unwrap();
            g.pairing.expires_at = Instant::now() - Duration::from_secs(600);
        }

        let ip: IpAddr = "192.168.1.77".parse().unwrap();
        let exp_err = mgr.attempt_pair(ip, "INITCODE8").unwrap_err();
        assert_eq!(exp_err.0, StatusCode::UNAUTHORIZED);

        // Simulate host pressing Enter -> rotates code with fresh TTL without restarting server
        let (new_code, ttl) = mgr.rotate_pairing_code();
        assert!(ttl > 0);
        let session = mgr.attempt_pair(ip, &new_code).unwrap();
        assert!(mgr.validate_session(&session.token).is_some());
    }
}
