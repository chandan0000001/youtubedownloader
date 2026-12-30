use axum::extract::{Extension, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use protube_core::models::AppSettings;
use serde::Deserialize;

use crate::auth::PeerAddr;

use super::server::{AuthStatusResp, HealthResp, PairBody, SkipUpdateBody, WebState};

pub(super) fn err_resp(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(serde_json::json!({ "error": msg.into() }))).into_response()
}

pub(super) async fn api_get_dependencies() -> Json<protube_core::dependencies::DependencyReport> {
    Json(protube_core::dependencies::build_report().await)
}

pub(super) async fn api_recheck_dependencies() -> Json<protube_core::dependencies::DependencyReport>
{
    let _ = protube_core::dependencies::refresh_process_path().await;
    Json(protube_core::dependencies::build_report().await)
}

pub(super) async fn api_setup_dependencies_guard(
    Extension(PeerAddr(peer_addr)): Extension<PeerAddr>,
    State(state): State<WebState>,
) -> Response {
    let peer_loopback = peer_addr.ip().to_canonical().is_loopback();
    if !peer_loopback || state.lan_mode {
        return err_resp(
            StatusCode::FORBIDDEN,
            "Host dependency installation cannot be initiated from remote or LAN clients. Run `protube setup` in the host terminal.",
        );
    }
    let report = protube_core::dependencies::build_report().await;
    if report.all_ready {
        return Json(serde_json::json!({
            "ok": true,
            "message": "All runtime dependencies are already installed and compatible.",
            "report": report,
        }))
        .into_response();
    }
    if report.setup_lock_active {
        return err_resp(
            StatusCode::CONFLICT,
            "Another ProTube dependency setup process is currently active on the host.",
        );
    }
    (
        StatusCode::BAD_REQUEST,
        Json(serde_json::json!({
            "ok": false,
            "requires_host_terminal": true,
            "message": "Interactive package-manager setup requires explicit consent in your host terminal. Run `protube setup` locally.",
            "report": report,
        })),
    )
        .into_response()
}

pub(super) async fn api_health(State(state): State<WebState>) -> Json<HealthResp> {
    let dependencies = protube_core::dependencies::check().await;
    let ytdlp_ok = dependencies.iter().any(|d| d.name == "yt-dlp" && d.ready);
    let ffmpeg_ok = dependencies.iter().any(|d| d.name == "ffmpeg" && d.ready);
    let restart = crate::lifecycle::restart_state().ok().flatten();
    Json(HealthResp {
        ok: true,
        app: "ProTube",
        version: crate::updater::CURRENT_VERSION,
        git_sha: crate::updater::current_git_sha(),
        port: state.auth.bound_port(),
        restart_required: restart.is_some(),
        installed_version: restart.map(|s| s.installed_version),
        dependencies,
        ytdlp_ok,
        ffmpeg_ok,
        auth_required: state.auth.is_auth_required(),
        tls_enabled: state.auth.is_tls_enabled(),
        lan_mode: state.lan_mode,
    })
}

#[derive(Deserialize)]
pub(super) struct UpdateQuery {
    force: Option<bool>,
}

pub(super) async fn api_check_update(
    State(state): State<WebState>,
    Extension(PeerAddr(peer_addr)): Extension<PeerAddr>,
    Query(q): Query<UpdateQuery>,
) -> Response {
    let peer_loopback = peer_addr.ip().to_canonical().is_loopback();
    let bypass_cache = q.force.unwrap_or(false);
    match crate::updater::check_for_update_background_with_store(
        Some(&state.engine.store),
        bypass_cache,
        None,
    )
    .await
    {
        Ok(mut info) => {
            info.can_self_update = peer_loopback && !state.lan_mode;
            Json(info).into_response()
        }
        Err(e) => err_resp(StatusCode::BAD_GATEWAY, format!("Update check failed: {e}")),
    }
}

pub(super) async fn api_skip_update(
    State(state): State<WebState>,
    Extension(PeerAddr(peer_addr)): Extension<PeerAddr>,
    Json(body): Json<SkipUpdateBody>,
) -> Response {
    let peer_loopback = peer_addr.ip().to_canonical().is_loopback();
    if !peer_loopback || state.lan_mode {
        return err_resp(
            StatusCode::FORBIDDEN,
            "Host update preferences can only be changed from local loopback access.",
        );
    }
    match state
        .engine
        .store
        .set_skipped_update_id(body.identity.as_deref())
    {
        Ok(()) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

pub(super) async fn api_apply_update(
    State(state): State<WebState>,
    Extension(PeerAddr(peer_addr)): Extension<PeerAddr>,
) -> Response {
    let peer_loopback = peer_addr.ip().to_canonical().is_loopback();
    if !peer_loopback || state.lan_mode {
        return err_resp(
            StatusCode::FORBIDDEN,
            "Self-update is restricted to local loopback access on the host machine. Run `protube update` in your host terminal.",
        );
    }

    let active_count = state
        .engine
        .list_jobs()
        .await
        .into_iter()
        .filter(|j| !j.status.is_terminal())
        .count();
    if active_count > 0 {
        return err_resp(
            StatusCode::CONFLICT,
            format!(
                "Wait for {active_count} active download(s) to finish before updating ProTube."
            ),
        );
    }

    let info = match crate::updater::check_for_update_with_store(&state.engine.store, 15).await {
        Ok(i) => i,
        Err(e) => return err_resp(StatusCode::BAD_GATEWAY, format!("Update check failed: {e}")),
    };

    if info.offline {
        return err_resp(
            StatusCode::BAD_GATEWAY,
            "Offline or unreachable GitHub endpoint. Check your internet connection.",
        );
    }
    if info.rate_limited {
        return err_resp(
            StatusCode::TOO_MANY_REQUESTS,
            "GitHub API rate limit reached. Try again later or run `protube update --manual`.",
        );
    }
    if !info.update_available {
        return Json(serde_json::json!({
            "ok": true,
            "already_current": true,
            "message": "ProTube is already up to date."
        }))
        .into_response();
    }

    let (Some(bin_url), Some(sums_url)) = (&info.binary_url, &info.sha256sums_url) else {
        return err_resp(
            StatusCode::BAD_GATEWAY,
            "No compatible prebuilt binary assets found for this platform. Use manual source update.",
        );
    };

    let exe_path = match crate::lifecycle::executable() {
        Ok(p) => p,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };

    match crate::updater::update_from_prebuilt_release(
        bin_url,
        sums_url,
        crate::updater::release_asset_name(),
        &exe_path,
        crate::updater::ReleaseVerification {
            sha256: info.expected_sha256.as_deref(),
            size_bytes: info.expected_size_bytes,
            identity: info
                .available_version
                .as_deref()
                .zip(info.remote_sha.as_deref()),
        },
        false,
    )
    .await
    {
        Ok(()) => {
            let _ = state.engine.store.set_skipped_update_id(None);
            Json(serde_json::json!({
                "ok": true,
                "restart_required": true,
                "version": info.available_version,
                "remote_sha": info.remote_sha,
                "message": "ProTube updated and SHA-256 verified! Restart ProTube to use the new version."
            }))
            .into_response()
        }
        Err(e) => err_resp(
            StatusCode::BAD_GATEWAY,
            format!("Update failed (previous binary preserved): {e}"),
        ),
    }
}

pub(super) async fn api_lifecycle_status(
    State(state): State<WebState>,
    Extension(PeerAddr(peer)): Extension<PeerAddr>,
) -> Response {
    if state.lan_mode || !peer.ip().to_canonical().is_loopback() {
        return err_resp(
            StatusCode::FORBIDDEN,
            "Lifecycle status is restricted to local host access",
        );
    }
    match crate::lifecycle::restart_state(){Ok(pending)=>Json(serde_json::json!({"version":crate::updater::CURRENT_VERSION,"restart_required":pending.is_some(),"installed_version":pending.map(|p|p.installed_version)})).into_response(),Err(e)=>err_resp(StatusCode::INTERNAL_SERVER_ERROR,e.to_string())}
}
pub(super) fn lifecycle_enqueue_gate() -> &'static tokio::sync::Mutex<()> {
    static GATE: std::sync::OnceLock<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();
    GATE.get_or_init(|| tokio::sync::Mutex::new(()))
}
pub(super) async fn api_request_restart(
    State(state): State<WebState>,
    Extension(PeerAddr(peer)): Extension<PeerAddr>,
) -> Response {
    let _gate = lifecycle_enqueue_gate().lock().await;
    if state.lan_mode || !peer.ip().to_canonical().is_loopback() {
        return err_resp(
            StatusCode::FORBIDDEN,
            "Restart is restricted to local host access",
        );
    }
    if state
        .engine
        .list_jobs()
        .await
        .iter()
        .any(|j| !j.status.is_terminal())
    {
        return err_resp(
            StatusCode::CONFLICT,
            "Downloads are active. Wait for completion before restarting",
        );
    }
    match crate::lifecycle::restart_state() {
        Ok(Some(_)) => {
            crate::lifecycle::request_restart();
            Json(serde_json::json!({"ok":true,"message":"Restart requested; browser will reconnect"})).into_response()
        }
        Ok(None) => err_resp(
            StatusCode::CONFLICT,
            "No verified update is awaiting restart",
        ),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

pub(super) async fn api_auth_status(
    State(state): State<WebState>,
    Extension(PeerAddr(peer_addr)): Extension<PeerAddr>,
    headers: HeaderMap,
) -> Json<AuthStatusResp> {
    let peer_loopback = peer_addr.ip().to_canonical().is_loopback();
    let required = state.auth.is_auth_required() || !peer_loopback;

    let session = state
        .auth
        .extract_cookie(&headers)
        .and_then(|t| state.auth.validate_session(&t));

    Json(AuthStatusResp {
        auth_required: required,
        authenticated: !required || session.is_some(),
        csrf_token: session.map(|s| s.csrf_token),
        tls_enabled: state.auth.is_tls_enabled(),
        lan_mode: state.lan_mode,
    })
}

pub(super) async fn api_auth_pair(
    State(state): State<WebState>,
    Extension(PeerAddr(peer_addr)): Extension<PeerAddr>,
    Json(body): Json<PairBody>,
) -> Response {
    match state.auth.attempt_pair(peer_addr.ip(), &body.pairing_code) {
        Ok(session) => {
            if state.lan_mode {
                let (next_code, ttl) = state.auth.current_pairing_code_for_terminal();
                println!(
                    "Device paired from {}. Next pairing code: {next_code} ({ttl}s)",
                    peer_addr.ip()
                );
            }
            let cookie = state.auth.session_cookie_header(&session.token, false);
            let mut resp = Json(serde_json::json!({
                "authenticated": true,
                "csrf_token": session.csrf_token,
            }))
            .into_response();
            if let Ok(val) = HeaderValue::from_str(&cookie) {
                resp.headers_mut().insert(header::SET_COOKIE, val);
            }
            resp
        }
        Err((status, msg, retry_after)) => {
            let mut resp = err_resp(status, msg);
            if let Some(secs) = retry_after {
                if let Ok(val) = HeaderValue::from_str(&secs.to_string()) {
                    resp.headers_mut().insert(header::RETRY_AFTER, val);
                }
            }
            resp
        }
    }
}

pub(super) async fn api_auth_logout(State(state): State<WebState>, headers: HeaderMap) -> Response {
    if let Some(token) = state.auth.extract_cookie(&headers) {
        state.auth.revoke_session(&token);
    }
    let clear_cookie = state.auth.session_cookie_header("", true);
    let mut resp = Json(serde_json::json!({ "ok": true })).into_response();
    if let Ok(val) = HeaderValue::from_str(&clear_cookie) {
        resp.headers_mut().insert(header::SET_COOKIE, val);
    }
    resp
}

pub(super) async fn api_auth_revoke_all(State(state): State<WebState>) -> Response {
    let revoked = state.auth.revoke_all_sessions();
    let clear_cookie = state.auth.session_cookie_header("", true);
    let mut resp = Json(serde_json::json!({ "revoked": revoked })).into_response();
    if let Ok(val) = HeaderValue::from_str(&clear_cookie) {
        resp.headers_mut().insert(header::SET_COOKIE, val);
    }
    resp
}

pub(super) async fn api_rotate_pairing_code(State(state): State<WebState>) -> Response {
    let (code, ttl) = state.auth.rotate_pairing_code();
    println!("Rotated device pairing code: {code} (expires in {ttl}s)");
    Json(serde_json::json!({
        "rotated": true,
        "expires_in_secs": ttl,
    }))
    .into_response()
}

pub(super) async fn api_get_settings(
    State(state): State<WebState>,
    Extension(PeerAddr(peer_addr)): Extension<PeerAddr>,
) -> Response {
    let peer_loopback = peer_addr.ip().to_canonical().is_loopback();
    let lan_restricted = (!peer_loopback || state.lan_mode) && !state.allow_remote_settings;
    match state.engine.get_settings() {
        Ok(mut s) => {
            if lan_restricted {
                if !s.cookie_file_path.trim().is_empty() {
                    s.cookie_file_path = "[configured on host]".into();
                }
                if !s.instagram_cookie_file_path.trim().is_empty() {
                    s.instagram_cookie_file_path = "[configured on host]".into();
                }
            }
            Json(s).into_response()
        }
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

pub(super) async fn api_save_settings(
    State(state): State<WebState>,
    Extension(PeerAddr(peer_addr)): Extension<PeerAddr>,
    Json(mut settings): Json<AppSettings>,
) -> Response {
    let peer_loopback = peer_addr.ip().to_canonical().is_loopback();
    if (!peer_loopback || state.lan_mode) && !state.allow_remote_settings {
        // Preserve host-controlled filesystem paths & host security policies when settings are updated remotely
        if let Ok(existing) = state.engine.get_settings() {
            settings.output_dir = existing.output_dir;
            settings.cookie_file_path = existing.cookie_file_path;
            settings.cookie_source = existing.cookie_source;
            settings.instagram_cookie_source = existing.instagram_cookie_source;
            settings.instagram_cookie_file_path = existing.instagram_cookie_file_path;
            settings.isolation_mode = existing.isolation_mode;
            settings.staging_on_dest_volume = existing.staging_on_dest_volume;
        }
    }

    match state.engine.save_settings(settings).await {
        Ok(mut s) => {
            if (!peer_loopback || state.lan_mode) && !state.allow_remote_settings {
                if !s.cookie_file_path.trim().is_empty() {
                    s.cookie_file_path = "[configured on host]".into();
                }
                if !s.instagram_cookie_file_path.trim().is_empty() {
                    s.instagram_cookie_file_path = "[configured on host]".into();
                }
            }
            Json(s).into_response()
        }
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

pub(super) async fn api_get_history(State(state): State<WebState>) -> Response {
    match state.engine.list_history(100) {
        Ok(h) => Json(h).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

pub(super) async fn api_clear_history(State(state): State<WebState>) -> Response {
    match state.engine.clear_history() {
        Ok(()) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}
