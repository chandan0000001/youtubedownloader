use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

use axum::body::Body;
use axum::extract::{Extension, Path as AxumPath, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder as HyperBuilder;
use hyper_util::service::TowerToHyperService;
use protube_core::models::{AppSettings, DownloadRequest};
use protube_core::queue::QueueFullError;
use protube_core::ProTubeEngine;
use rust_embed::RustEmbed;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncSeekExt;
use tokio_rustls::TlsAcceptor;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;
use tower::ServiceExt;

use crate::auth::{
    auth_middleware, AuthManager, AuthMiddlewareState, PeerAddr, MIN_PAIRING_CODE_LEN,
};
use crate::ports::{resolve_and_bind_listener, BoundWebListener, PortSpec};
use crate::range::{evaluate_range_headers, GuardedFileStream, RangeDecision};
use crate::tls::{load_or_generate_tls_config, TlsMaterial};

#[derive(RustEmbed)]
#[folder = "../../ui/dist"]
struct EmbeddedUi;

#[derive(Clone)]
pub struct WebState {
    pub engine: ProTubeEngine,
    pub auth: AuthManager,
    pub lan_mode: bool,
    pub allow_remote_settings: bool,
}

#[derive(Deserialize)]
struct InspectBody {
    input: String,
    #[serde(default)]
    force_playlist: bool,
}

#[derive(Deserialize)]
struct PairBody {
    pairing_code: String,
}

#[derive(Serialize)]
struct HealthResp {
    ok: bool,
    app: &'static str,
    version: &'static str,
    git_sha: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    port: Option<u16>,
    restart_required: bool,
    installed_version: Option<String>,
    dependencies: Vec<protube_core::dependencies::Dependency>,
    ytdlp_ok: bool,
    ffmpeg_ok: bool,
    auth_required: bool,
    tls_enabled: bool,
    lan_mode: bool,
}

#[derive(Deserialize)]
struct SkipUpdateBody {
    identity: Option<String>,
}

#[derive(Serialize)]
struct AuthStatusResp {
    auth_required: bool,
    authenticated: bool,
    csrf_token: Option<String>,
    tls_enabled: bool,
    lan_mode: bool,
}

pub struct ServerOptions {
    pub port: PortSpec,
    pub lan_mode: bool,
    pub pairing_code: Option<String>,
    pub auto_open: bool,
    pub allow_insecure_http: bool,
    pub tls_cert: Option<PathBuf>,
    pub tls_key: Option<PathBuf>,
    pub allow_remote_settings: bool,
}

pub fn build_app_router(state: WebState) -> Router {
    let mw_state = AuthMiddlewareState {
        auth: state.auth.clone(),
    };

    let api_router = Router::new()
        .route("/health", get(api_health))
        .route("/update", get(api_check_update))
        .route("/update/skip", post(api_skip_update))
        .route("/update/apply", post(api_apply_update))
        .route("/lifecycle/restart", post(api_request_restart))
        .route("/lifecycle/status", get(api_lifecycle_status))
        .route("/auth/status", get(api_auth_status))
        .route("/auth/pair", post(api_auth_pair))
        .route("/auth/logout", post(api_auth_logout))
        .route("/auth/revoke-all", post(api_auth_revoke_all))
        .route("/auth/pairing-code", post(api_rotate_pairing_code))
        .route("/inspect", post(api_inspect))
        .route("/inspect/prepare", post(api_inspect_prepare))
        .route("/storage/estimate", post(api_storage_estimate))
        .route("/diagnostics", get(api_diagnostics))
        .route("/dependencies", get(api_get_dependencies))
        .route("/dependencies/recheck", post(api_recheck_dependencies))
        .route("/dependencies/setup", post(api_setup_dependencies_guard))
        .route("/jobs", get(api_list_jobs).post(api_enqueue_job))
        .route("/jobs/{id}", delete(api_cancel_job))
        .route("/jobs/{id}/retry", post(api_retry_job))
        .route(
            "/jobs/{id}/file",
            get(api_download_job_file).head(api_head_job_file),
        )
        .route(
            "/instagram/auth",
            get(api_get_instagram_auth)
                .post(api_set_instagram_auth)
                .delete(api_clear_instagram_auth),
        )
        .route("/events", get(api_events))
        .route("/settings", get(api_get_settings).put(api_save_settings))
        .route("/history", get(api_get_history).delete(api_clear_history))
        .layer(middleware::from_fn_with_state(mw_state, auth_middleware));

    Router::new()
        .nest("/api", api_router)
        .fallback(serve_ui)
        .with_state(state)
}

pub async fn run_server(engine: ProTubeEngine, opts: ServerOptions) -> anyhow::Result<()> {
    if let Some(code) = opts
        .pairing_code
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if code.chars().count() < MIN_PAIRING_CODE_LEN {
            anyhow::bail!("--pairing-code must be at least {MIN_PAIRING_CODE_LEN} characters long");
        }
    }

    let bind_ip: IpAddr = if opts.lan_mode {
        IpAddr::V4(Ipv4Addr::UNSPECIFIED)
    } else {
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    };
    let interactive = std::io::IsTerminal::is_terminal(&std::io::stdin())
        && std::io::IsTerminal::is_terminal(&std::io::stdout());
    let bound = resolve_and_bind_listener(bind_ip, opts.port, interactive).await?;

    let lan_ip: Option<IpAddr> = if opts.lan_mode {
        local_ip_address::local_ip().ok()
    } else {
        None
    };

    let use_tls = opts.lan_mode && !opts.allow_insecure_http;
    let tls_material = if use_tls || (opts.tls_cert.is_some() && opts.tls_key.is_some()) {
        Some(load_or_generate_tls_config(
            opts.tls_cert.as_deref(),
            opts.tls_key.as_deref(),
            lan_ip,
        )?)
    } else {
        None
    };

    let tls_enabled = tls_material.is_some();
    let auth_required = opts.lan_mode || opts.pairing_code.is_some();
    let auth = AuthManager::try_new_for_port(
        auth_required,
        tls_enabled,
        opts.pairing_code.clone(),
        Some(bound.actual_port),
    )?;

    crate::updater::cleanup_stale_updater_leftovers();
    serve_bound_until(engine, opts, bound, auth, tls_material, lan_ip, None).await
}

pub async fn serve_bound_until(
    engine: ProTubeEngine,
    opts: ServerOptions,
    bound: BoundWebListener,
    auth: AuthManager,
    tls_material: Option<TlsMaterial>,
    lan_ip: Option<IpAddr>,
    mut external_shutdown: Option<tokio::sync::watch::Receiver<bool>>,
) -> anyhow::Result<()> {
    let tls_enabled = tls_material.is_some();
    let auth_required = auth.is_auth_required();
    let actual_port = bound.actual_port;
    let requested_label = bound
        .requested_port
        .map(|p| p.to_string())
        .unwrap_or_else(|| opts.port.to_string());
    let listener = bound.listener;
    let mut restart_args = vec!["--port".into(), actual_port.to_string(), "--no-open".into()];
    if opts.lan_mode {
        restart_args.push("--lan".into());
    }
    if opts.allow_insecure_http {
        restart_args.push("--allow-insecure-http".into());
    }
    if opts.allow_remote_settings {
        restart_args.push("--allow-remote-settings".into());
    }
    for (flag, path) in [
        ("--tls-cert", opts.tls_cert.as_ref()),
        ("--tls-key", opts.tls_key.as_ref()),
    ] {
        if let Some(p) = path {
            restart_args.extend([flag.into(), p.to_string_lossy().to_string()]);
        }
    }
    crate::lifecycle::set_restart_arguments(restart_args);

    let state = WebState {
        engine: engine.clone(),
        auth: auth.clone(),
        lan_mode: opts.lan_mode,
        allow_remote_settings: opts.allow_remote_settings,
    };

    let app = build_app_router(state);

    let scheme = if tls_enabled { "https" } else { "http" };
    let local_url = format!("{scheme}://127.0.0.1:{actual_port}");
    let osc8 = crate::ascii_art::supports_osc8_links();
    let local_link = crate::ascii_art::format_terminal_link(&local_url, &local_url, osc8);

    let status_label = if opts.lan_mode {
        if tls_enabled {
            "Listening (LAN HTTPS + pairing auth)"
        } else {
            "Listening (LAN HTTP — unencrypted)"
        }
    } else {
        "Listening (localhost only)"
    };

    let banner_theme = engine
        .get_settings()
        .map(|s| crate::ascii_art::BannerTheme::from_setting(&s.banner_theme))
        .unwrap_or(crate::ascii_art::BannerTheme::RgbFade);
    crate::ascii_art::print_studio_header_with_theme("Browser studio", banner_theme);
    println!("Status:         {status_label}");
    println!("Requested port: {requested_label}");
    println!("Bound port:     {actual_port}");
    println!("Local URL:      {local_link}");

    if opts.lan_mode {
        if let Some(ip) = lan_ip {
            let lan_url = format!("{scheme}://{ip}:{actual_port}");
            let lan_link = crate::ascii_art::format_terminal_link(&lan_url, &lan_url, osc8);
            println!("Phone/LAN URL:  {lan_link}");
            println!("\nScan with your phone camera:");
            qr2term::print_qr(&lan_url).ok();
        }
        if opts.allow_insecure_http {
            eprintln!(
                "SECURITY WARNING: Running LAN mode over unencrypted HTTP (--allow-insecure-http). Credentials and media transfers are not encrypted on your Wi-Fi!"
            );
        } else if let Some(mat) = &tls_material {
            println!("LAN HTTPS Certificate: {:?}", mat.cert_path);
            println!("SHA-256 Fingerprint:   {}", mat.sha256_fingerprint);
        }
        let (code, ttl) = auth.current_pairing_code_for_terminal();
        println!("Device Pairing Code:   {code}  (expires in {ttl}s, single-use)");
    } else if auth_required {
        let (code, ttl) = auth.current_pairing_code_for_terminal();
        println!("Pairing Code:          {code}  (expires in {ttl}s)");
    }
    if auth_required {
        println!("Press Enter anytime for a fresh pairing code. Press Ctrl+C to stop.\n");
    } else {
        println!("Press Ctrl+C to stop.\n");
    }
    use std::io::Write;
    let _ = std::io::stdout().flush();

    if opts.auto_open {
        let open_url = local_url.clone();
        std::thread::spawn(move || {
            let _ = open::that(open_url);
        });
    }

    let acceptor = tls_material.map(|m| TlsAcceptor::from(m.server_config));
    let shutdown_engine = engine.clone();
    // Use a cancellable OS Enter watcher only in interactive terminal mode instead of
    // `tokio::io::stdin()`, so runtime teardown never stalls waiting for stdin EOF and
    // repeated launches cannot leak or stack orphaned reader threads.
    let (_enter_guard, mut enter_rx) = if auth_required
        && external_shutdown.is_none()
        && std::io::IsTerminal::is_terminal(&std::io::stdin())
    {
        let (guard, rx) = protube_core::tty_prompt::spawn_enter_watcher();
        (guard, Some(rx))
    } else {
        (None, None)
    };

    let mut restart_tick = tokio::time::interval(std::time::Duration::from_millis(150));
    loop {
        tokio::select! {
            _ = restart_tick.tick() => {
                if crate::lifecycle::restart_requested() {
                    shutdown_engine.trigger_shutdown();
                    break;
                }
            }
            _ = tokio::signal::ctrl_c() => {
                println!("\nShutting down ProTube cleanly...");
                shutdown_engine.trigger_shutdown();
                break;
            }
            _ = async {
                match external_shutdown.as_mut() {
                    Some(rx) => {
                        if *rx.borrow() {
                            return;
                        }
                        let _ = rx.changed().await;
                    }
                    None => std::future::pending().await,
                }
            }, if external_shutdown.is_some() => {
                shutdown_engine.trigger_shutdown();
                break;
            }
            enter_msg = async {
                match enter_rx.as_mut() {
                    Some(rx) => rx.recv().await,
                    None => std::future::pending().await,
                }
            }, if enter_rx.is_some() => {
                match enter_msg {
                    Some(()) => {
                        let (new_code, ttl) = auth.rotate_pairing_code();
                        println!("\nNew Pairing Code:      {new_code}  (expires in {ttl}s, single-use)");
                        let _ = std::io::stdout().flush();
                    }
                    None => {
                        enter_rx = None;
                    }
                }
            }
            accepted = listener.accept() => {
                let (stream, peer_addr) = match accepted {
                    Ok(conn) => conn,
                    Err(err) => {
                        tracing::warn!("TCP accept error: {err}");
                        continue;
                    }
                };
                let app_clone = app.clone();
                let acceptor_clone = acceptor.clone();
                tokio::spawn(async move {
                    let svc = app_clone.map_request(move |mut req: axum::http::Request<hyper::body::Incoming>| {
                        req.extensions_mut().insert(PeerAddr(peer_addr));
                        req
                    });
                    let hyper_svc = TowerToHyperService::new(svc);
                    let builder = HyperBuilder::new(TokioExecutor::new());

                    if let Some(tls) = acceptor_clone {
                        match tls.accept(stream).await {
                            Ok(tls_stream) => {
                                let io = TokioIo::new(tls_stream);
                                if let Err(e) = builder.serve_connection_with_upgrades(io, hyper_svc).await {
                                    tracing::debug!("HTTPS connection closed: {e}");
                                }
                            }
                            Err(e) => {
                                tracing::debug!("TLS handshake failed from {}: {e}", peer_addr.ip());
                            }
                        }
                    } else {
                        let io = TokioIo::new(stream);
                        if let Err(e) = builder.serve_connection_with_upgrades(io, hyper_svc).await {
                            tracing::debug!("HTTP connection closed: {e}");
                        }
                    }
                });
            }
        }
    }

    Ok(())
}

fn err_resp(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(serde_json::json!({ "error": msg.into() }))).into_response()
}

async fn api_get_dependencies() -> Json<protube_core::dependencies::DependencyReport> {
    Json(protube_core::dependencies::build_report().await)
}

async fn api_recheck_dependencies() -> Json<protube_core::dependencies::DependencyReport> {
    let _ = protube_core::dependencies::refresh_process_path().await;
    Json(protube_core::dependencies::build_report().await)
}

async fn api_setup_dependencies_guard(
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

async fn api_health(State(state): State<WebState>) -> Json<HealthResp> {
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
struct UpdateQuery {
    force: Option<bool>,
}

async fn api_check_update(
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

async fn api_skip_update(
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

async fn api_apply_update(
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

async fn api_lifecycle_status(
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
fn lifecycle_enqueue_gate() -> &'static tokio::sync::Mutex<()> {
    static GATE: std::sync::OnceLock<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();
    GATE.get_or_init(|| tokio::sync::Mutex::new(()))
}
async fn api_request_restart(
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

async fn api_auth_status(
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

async fn api_auth_pair(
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

async fn api_auth_logout(State(state): State<WebState>, headers: HeaderMap) -> Response {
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

async fn api_auth_revoke_all(State(state): State<WebState>) -> Response {
    let revoked = state.auth.revoke_all_sessions();
    let clear_cookie = state.auth.session_cookie_header("", true);
    let mut resp = Json(serde_json::json!({ "revoked": revoked })).into_response();
    if let Ok(val) = HeaderValue::from_str(&clear_cookie) {
        resp.headers_mut().insert(header::SET_COOKIE, val);
    }
    resp
}

async fn api_rotate_pairing_code(State(state): State<WebState>) -> Response {
    let (code, ttl) = state.auth.rotate_pairing_code();
    println!("Rotated device pairing code: {code} (expires in {ttl}s)");
    Json(serde_json::json!({
        "rotated": true,
        "expires_in_secs": ttl,
    }))
    .into_response()
}

async fn api_inspect(State(state): State<WebState>, Json(body): Json<InspectBody>) -> Response {
    match state.engine.inspect(&body.input, body.force_playlist).await {
        Ok(res) => Json(res).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

#[derive(Deserialize)]
struct EstimateBody {
    request: DownloadRequest,
    inspect: Option<protube_core::models::InspectResult>,
}

fn sanitize_preflight_for_peer(
    mut p: protube_core::models::StoragePreflight,
    peer_is_local_host: bool,
) -> protube_core::models::StoragePreflight {
    if !peer_is_local_host {
        p.staging_volume.path = "staging volume".into();
        if let Some(ref mut d) = p.dest_volume {
            d.path = "destination volume".into();
        }
    }
    p
}

async fn api_inspect_prepare(
    State(state): State<WebState>,
    Extension(PeerAddr(peer_addr)): Extension<PeerAddr>,
    Json(body): Json<InspectBody>,
) -> Response {
    let is_local_host = peer_addr.ip().to_canonical().is_loopback() && !state.lan_mode;
    match state
        .engine
        .inspect_with_storage(&body.input, body.force_playlist)
        .await
    {
        Ok(mut res) => {
            res.preflight = sanitize_preflight_for_peer(res.preflight, is_local_host);
            Json(res).into_response()
        }
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn api_storage_estimate(
    State(state): State<WebState>,
    Extension(PeerAddr(peer_addr)): Extension<PeerAddr>,
    Json(body): Json<EstimateBody>,
) -> Response {
    let is_local_host = peer_addr.ip().to_canonical().is_loopback() && !state.lan_mode;
    let origin = if is_local_host {
        protube_core::path_guard::RequestOrigin::Local
    } else {
        protube_core::path_guard::RequestOrigin::Remote
    };
    match state
        .engine
        .preflight_download(&body.request, body.inspect.as_ref(), origin)
    {
        Ok(preflight) => {
            Json(sanitize_preflight_for_peer(preflight, is_local_host)).into_response()
        }
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn api_diagnostics(
    State(state): State<WebState>,
    Extension(PeerAddr(peer_addr)): Extension<PeerAddr>,
) -> Response {
    let is_local_host = peer_addr.ip().to_canonical().is_loopback() && !state.lan_mode;
    match state.engine.diagnostics(is_local_host) {
        Ok(diag) => Json(diag).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn api_list_jobs(State(state): State<WebState>) -> Response {
    Json(state.engine.list_jobs().await).into_response()
}

async fn api_enqueue_job(
    State(state): State<WebState>,
    Extension(PeerAddr(peer_addr)): Extension<PeerAddr>,
    Json(req): Json<DownloadRequest>,
) -> Response {
    let _gate = lifecycle_enqueue_gate().lock().await;
    if crate::lifecycle::restart_requested() {
        return err_resp(
            StatusCode::CONFLICT,
            "ProTube is restarting; retry after reconnecting",
        );
    }

    let peer_loopback = peer_addr.ip().to_canonical().is_loopback();
    if !peer_loopback && !state.auth.check_job_submission_rate(peer_addr.ip()) {
        return err_resp(
            StatusCode::TOO_MANY_REQUESTS,
            "Job submission rate limit exceeded. Wait a moment before queuing more downloads.",
        );
    }

    let enqueue_res = if peer_loopback && !state.lan_mode {
        state.engine.enqueue(req).await
    } else {
        state.engine.enqueue_remote(req).await
    };

    match enqueue_res {
        Ok(job) => Json(job).into_response(),
        Err(e) => {
            if e.downcast_ref::<QueueFullError>().is_some() {
                err_resp(StatusCode::TOO_MANY_REQUESTS, e.to_string())
            } else {
                err_resp(StatusCode::BAD_REQUEST, e.to_string())
            }
        }
    }
}

async fn api_cancel_job(State(state): State<WebState>, AxumPath(id): AxumPath<String>) -> Response {
    let cancelled = state.engine.cancel_job(&id).await;
    Json(serde_json::json!({ "cancelled": cancelled })).into_response()
}

async fn api_retry_job(
    State(state): State<WebState>,
    Extension(PeerAddr(peer_addr)): Extension<PeerAddr>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let peer_loopback = peer_addr.ip().to_canonical().is_loopback();
    if !peer_loopback && !state.auth.check_job_submission_rate(peer_addr.ip()) {
        return err_resp(
            StatusCode::TOO_MANY_REQUESTS,
            "Job submission rate limit exceeded. Wait a moment before retrying.",
        );
    }

    let origin = if peer_loopback && !state.lan_mode {
        protube_core::path_guard::RequestOrigin::Local
    } else {
        protube_core::path_guard::RequestOrigin::Remote
    };

    match state.engine.retry_failed_social(&id, origin).await {
        Ok(job) => Json(job).into_response(),
        Err(e) => {
            if e.downcast_ref::<QueueFullError>().is_some() {
                err_resp(StatusCode::TOO_MANY_REQUESTS, e.to_string())
            } else {
                err_resp(StatusCode::BAD_REQUEST, e.to_string())
            }
        }
    }
}

#[derive(Deserialize)]
struct SetInstagramAuthPayload {
    source: String,
    file_path: Option<String>,
    cookie_content: Option<String>,
}

async fn api_get_instagram_auth(
    State(state): State<WebState>,
    Extension(PeerAddr(peer_addr)): Extension<PeerAddr>,
) -> Response {
    let peer_loopback = peer_addr.ip().to_canonical().is_loopback();
    let lan_restricted = (!peer_loopback || state.lan_mode) && !state.allow_remote_settings;
    match state.engine.get_settings() {
        Ok(s) => {
            let configured = protube_core::gallerydl::has_instagram_auth_configured(&s);
            let cookie_count = if s.instagram_cookie_source == "file"
                && !s.instagram_cookie_file_path.trim().is_empty()
            {
                protube_core::gallerydl::validate_instagram_cookie_file(std::path::Path::new(
                    s.instagram_cookie_file_path.trim(),
                ))
                .ok()
            } else {
                None
            };
            Json(serde_json::json!({
                "configured": configured,
                "source": s.instagram_cookie_source,
                "cookie_count": cookie_count,
                "lan_restricted": lan_restricted,
            }))
            .into_response()
        }
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn api_set_instagram_auth(
    State(state): State<WebState>,
    Extension(PeerAddr(peer_addr)): Extension<PeerAddr>,
    Json(payload): Json<SetInstagramAuthPayload>,
) -> Response {
    let peer_loopback = peer_addr.ip().to_canonical().is_loopback();
    if (!peer_loopback || state.lan_mode) && !state.allow_remote_settings {
        return err_resp(
            StatusCode::FORBIDDEN,
            "Instagram authentication settings can only be changed locally on the host.",
        );
    }

    let mut s = match state.engine.get_settings() {
        Ok(s) => s,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };

    let src = payload.source.trim().to_ascii_lowercase();
    let mut cookie_count: Option<usize> = None;

    match src.as_str() {
        "none" | "" => {
            protube_core::gallerydl::remove_managed_instagram_cookie_file().ok();
            s.instagram_cookie_source = "none".to_string();
            s.instagram_cookie_file_path.clear();
        }
        "chrome" | "brave" | "firefox" | "chromium" => {
            s.instagram_cookie_source = src.clone();
            s.instagram_cookie_file_path.clear();
        }
        "file" => {
            let imported = if let Some(raw) = payload
                .cookie_content
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
            {
                protube_core::gallerydl::import_instagram_cookie_content(raw)
            } else if let Some(fp) = payload
                .file_path
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
            {
                protube_core::gallerydl::import_instagram_cookie_file(std::path::Path::new(fp))
            } else {
                return err_resp(
                    StatusCode::BAD_REQUEST,
                    "Provide either cookie_content or file_path in Netscape cookies.txt format",
                );
            };
            match imported {
                Ok((dest, count)) => {
                    s.instagram_cookie_source = "file".to_string();
                    s.instagram_cookie_file_path = dest.to_string_lossy().to_string();
                    cookie_count = Some(count);
                }
                Err(e) => return err_resp(StatusCode::BAD_REQUEST, e.to_string()),
            }
        }
        other => {
            return err_resp(
                StatusCode::BAD_REQUEST,
                format!("Unsupported Instagram auth source '{other}'"),
            );
        }
    }

    match state.engine.save_settings(s).await {
        Ok(saved) => Json(serde_json::json!({
            "ok": true,
            "configured": protube_core::gallerydl::has_instagram_auth_configured(&saved),
            "source": saved.instagram_cookie_source,
            "cookie_count": cookie_count,
            "lan_restricted": false,
        }))
        .into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn api_clear_instagram_auth(
    State(state): State<WebState>,
    Extension(PeerAddr(peer_addr)): Extension<PeerAddr>,
) -> Response {
    let peer_loopback = peer_addr.ip().to_canonical().is_loopback();
    if (!peer_loopback || state.lan_mode) && !state.allow_remote_settings {
        return err_resp(
            StatusCode::FORBIDDEN,
            "Instagram authentication settings can only be cleared locally on the host.",
        );
    }

    protube_core::gallerydl::remove_managed_instagram_cookie_file().ok();
    match state.engine.get_settings() {
        Ok(mut s) => {
            s.instagram_cookie_source = "none".to_string();
            s.instagram_cookie_file_path.clear();
            match state.engine.save_settings(s).await {
                Ok(_) => Json(serde_json::json!({
                    "ok": true,
                    "configured": false,
                    "source": "none",
                }))
                .into_response(),
                Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
            }
        }
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn api_events(State(state): State<WebState>) -> Response {
    let rx = state.engine.subscribe();
    let stream = BroadcastStream::new(rx).filter_map(|item| match item {
        Ok(ev) => match serde_json::to_string(&ev) {
            Ok(json) => Some(Ok::<Event, std::convert::Infallible>(
                Event::default().data(json),
            )),
            Err(_) => None,
        },
        Err(_) => None,
    });

    Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response()
}

async fn api_head_job_file(
    State(state): State<WebState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> Response {
    serve_job_file_inner(state, headers, id, Method::HEAD).await
}

async fn api_download_job_file(
    State(state): State<WebState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> Response {
    serve_job_file_inner(state, headers, id, Method::GET).await
}

async fn serve_job_file_inner(
    state: WebState,
    headers: HeaderMap,
    id: String,
    method: Method,
) -> Response {
    let Some(job) = state.engine.get_job(&id).await else {
        return err_resp(StatusCode::NOT_FOUND, "Job not found");
    };
    if job.delivery != protube_core::models::DeliveryMode::SendToDevice {
        return err_resp(
            StatusCode::NOT_FOUND,
            "This job is not available for device delivery",
        );
    }
    let Some(first) = job.files.first() else {
        return err_resp(StatusCode::NOT_FOUND, "No file available for this job");
    };

    let file_path = PathBuf::from(&first.path);
    if !file_path.exists() {
        return err_resp(StatusCode::GONE, "Temporary file expired or removed");
    }

    let Ok(mut file) = tokio::fs::File::open(&file_path).await else {
        return err_resp(StatusCode::INTERNAL_SERVER_ERROR, "Failed to open file");
    };
    let Ok(meta) = file.metadata().await else {
        return err_resp(StatusCode::INTERNAL_SERVER_ERROR, "Failed to stat file");
    };
    let total_len = meta.len();
    let mtime_secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let etag = format!("\"{}-{total_len}-{mtime_secs}\"", job.id);
    let last_modified = DateTime::<Utc>::from_timestamp(mtime_secs as i64, 0)
        .unwrap_or_else(Utc::now)
        .format("%a, %d %b %Y %H:%M:%S GMT")
        .to_string();

    let mime = mime_guess::from_path(&file_path)
        .first_or_octet_stream()
        .to_string();
    let safe_name = first.name.replace(['"', '\r', '\n'], "");

    let range_hdr = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    let if_range_hdr = headers.get(header::IF_RANGE).and_then(|v| v.to_str().ok());
    let decision =
        evaluate_range_headers(range_hdr, if_range_hdr, &etag, &last_modified, total_len);

    // Helper only acquires TransferGuard for actual body-streaming responses (never HEAD or 416).
    let acquire_stream_guard = || {
        if job.delivery == protube_core::models::DeliveryMode::SendToDevice {
            Some(state.engine.acquire_transfer(&id, &file_path))
        } else {
            None
        }
    };

    match decision {
        RangeDecision::Unsatisfiable => Response::builder()
            .status(StatusCode::RANGE_NOT_SATISFIABLE)
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::CONTENT_RANGE, format!("bytes */{total_len}"))
            .header(header::ETAG, etag)
            .header(header::LAST_MODIFIED, last_modified)
            .body(Body::empty())
            .unwrap_or_else(|_| StatusCode::RANGE_NOT_SATISFIABLE.into_response()),

        RangeDecision::Full => {
            let builder = Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, mime)
                .header(header::ACCEPT_RANGES, "bytes")
                .header(header::CONTENT_LENGTH, total_len.to_string())
                .header(header::ETAG, etag)
                .header(header::LAST_MODIFIED, last_modified)
                .header(
                    header::CONTENT_DISPOSITION,
                    format!("attachment; filename=\"{safe_name}\""),
                );

            if method == Method::HEAD {
                return builder
                    .body(Body::empty())
                    .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
            }

            let guard = match acquire_stream_guard() {
                Some(Ok(g)) => Some(g),
                Some(Err(e)) => return err_resp(StatusCode::GONE, e.to_string()),
                None => None,
            };

            let body = if let Some(guard) = guard {
                let stream =
                    GuardedFileStream::new(file, guard, state.engine.clone(), id, total_len, true);
                Body::from_stream(stream)
            } else {
                let stream = tokio_util::io::ReaderStream::with_capacity(file, 64 * 1024);
                Body::from_stream(stream)
            };
            builder
                .body(body)
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }

        RangeDecision::Single { start, end } => {
            let content_len = end - start + 1;
            let builder = Response::builder()
                .status(StatusCode::PARTIAL_CONTENT)
                .header(header::CONTENT_TYPE, mime)
                .header(header::ACCEPT_RANGES, "bytes")
                .header(header::CONTENT_LENGTH, content_len.to_string())
                .header(
                    header::CONTENT_RANGE,
                    format!("bytes {start}-{end}/{total_len}"),
                )
                .header(header::ETAG, etag)
                .header(header::LAST_MODIFIED, last_modified)
                .header(
                    header::CONTENT_DISPOSITION,
                    format!("attachment; filename=\"{safe_name}\""),
                );

            if method == Method::HEAD {
                return builder
                    .body(Body::empty())
                    .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
            }

            if start > 0 && file.seek(std::io::SeekFrom::Start(start)).await.is_err() {
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }

            let guard = match acquire_stream_guard() {
                Some(Ok(g)) => Some(g),
                Some(Err(e)) => return err_resp(StatusCode::GONE, e.to_string()),
                None => None,
            };

            let is_full_entity = start == 0 && end.saturating_add(1) == total_len;
            let limited = tokio::io::AsyncReadExt::take(file, content_len);
            let body = if let Some(guard) = guard {
                let stream = GuardedFileStream::new(
                    limited,
                    guard,
                    state.engine.clone(),
                    id,
                    content_len,
                    is_full_entity,
                );
                Body::from_stream(stream)
            } else {
                let stream = tokio_util::io::ReaderStream::with_capacity(limited, 64 * 1024);
                Body::from_stream(stream)
            };
            builder
                .body(body)
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
    }
}

async fn api_get_settings(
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

async fn api_save_settings(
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

async fn api_get_history(State(state): State<WebState>) -> Response {
    match state.engine.list_history(100) {
        Ok(h) => Json(h).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn api_clear_history(State(state): State<WebState>) -> Response {
    match state.engine.clear_history() {
        Ok(()) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn serve_ui(uri: axum::http::Uri) -> Response {
    let raw_path = uri.path().trim_start_matches('/');
    let path = if raw_path.is_empty() {
        "index.html"
    } else {
        raw_path
    };

    if let Some(file) = EmbeddedUi::get(path) {
        let mime = mime_guess::from_path(path).first_or_octet_stream();
        return (
            [(
                header::CONTENT_TYPE,
                HeaderValue::from_str(mime.as_ref()).unwrap(),
            )],
            file.data,
        )
            .into_response();
    }

    if let Some(index) = EmbeddedUi::get("index.html") {
        return (
            [(
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/html; charset=utf-8"),
            )],
            index.data,
        )
            .into_response();
    }

    (StatusCode::NOT_FOUND, "UI assets not built yet").into_response()
}
