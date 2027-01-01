use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;

use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::Router;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder as HyperBuilder;
use hyper_util::service::TowerToHyperService;
use protube_core::ProTubeEngine;
use rust_embed::RustEmbed;
use serde::{Deserialize, Serialize};
use tokio_rustls::TlsAcceptor;
use tower::ServiceExt;

use crate::auth::{
    auth_middleware, AuthManager, AuthMiddlewareState, PeerAddr, MIN_PAIRING_CODE_LEN,
};
use crate::ports::{resolve_and_bind_listener, BoundWebListener, PortSpec};
use crate::tls::{load_or_generate_tls_config, TlsMaterial};

#[derive(RustEmbed)]
#[folder = "../../ui/dist"]
pub(super) struct EmbeddedUi;

#[derive(Clone)]
pub struct WebState {
    pub engine: ProTubeEngine,
    pub auth: AuthManager,
    pub lan_mode: bool,
    pub allow_remote_settings: bool,
}

#[derive(Deserialize)]
pub(super) struct InspectBody {
    pub(super) input: String,
    #[serde(default)]
    pub(super) force_playlist: bool,
}

#[derive(Deserialize)]
pub(super) struct PairBody {
    pub(super) pairing_code: String,
}

#[derive(Serialize)]
pub(super) struct HealthResp {
    pub(super) ok: bool,
    pub(super) app: &'static str,
    pub(super) version: &'static str,
    pub(super) git_sha: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) port: Option<u16>,
    pub(super) restart_required: bool,
    pub(super) installed_version: Option<String>,
    pub(super) dependencies: Vec<protube_core::dependencies::Dependency>,
    pub(super) ytdlp_ok: bool,
    pub(super) ffmpeg_ok: bool,
    pub(super) auth_required: bool,
    pub(super) tls_enabled: bool,
    pub(super) lan_mode: bool,
}

#[derive(Deserialize)]
pub(super) struct SkipUpdateBody {
    pub(super) identity: Option<String>,
}

#[derive(Serialize)]
pub(super) struct AuthStatusResp {
    pub(super) auth_required: bool,
    pub(super) authenticated: bool,
    pub(super) csrf_token: Option<String>,
    pub(super) tls_enabled: bool,
    pub(super) lan_mode: bool,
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

use super::handlers_media::{
    api_cancel_job, api_clear_instagram_auth, api_diagnostics, api_download_job_file,
    api_enqueue_job, api_events, api_get_instagram_auth, api_head_job_file, api_inspect,
    api_inspect_prepare, api_list_jobs, api_retry_job, api_set_instagram_auth,
    api_storage_estimate,
};
use super::handlers_system::{
    api_apply_update, api_auth_logout, api_auth_pair, api_auth_revoke_all, api_auth_status,
    api_check_update, api_clear_history, api_get_dependencies, api_get_history, api_get_settings,
    api_health, api_lifecycle_status, api_recheck_dependencies, api_request_restart,
    api_rotate_pairing_code, api_save_settings, api_setup_dependencies_guard, api_skip_update,
};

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
        .unwrap_or(crate::ascii_art::BannerTheme::WinterSnow);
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
