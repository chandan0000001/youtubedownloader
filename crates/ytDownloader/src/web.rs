use std::convert::Infallible;
use std::net::SocketAddr;
use std::path::PathBuf;

use axum::body::Body;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use mediahub_core::ffmpeg::check_ffmpeg_available;
use mediahub_core::models::{AppSettings, DeliveryMode, DownloadRequest};
use mediahub_core::ytdlp::check_ytdlp_available;
use mediahub_core::MediaHub;
use rust_embed::RustEmbed;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;
use tokio_util::io::ReaderStream;

#[derive(RustEmbed)]
#[folder = "../../ui/dist"]
struct EmbeddedUi;

#[derive(Clone)]
struct WebState {
    hub: MediaHub,
    pin: Option<String>,
    lan_mode: bool,
}

#[derive(Deserialize)]
struct InspectBody {
    input: String,
    #[serde(default)]
    force_playlist: bool,
}

#[derive(Deserialize)]
struct PinQuery {
    pin: Option<String>,
}

#[derive(Serialize)]
struct HealthResp {
    ok: bool,
    ytdlp_ok: bool,
    ffmpeg_ok: bool,
    pin_required: bool,
    lan_mode: bool,
}

pub async fn run_server(
    hub: MediaHub,
    port: u16,
    lan_mode: bool,
    pin: Option<String>,
    auto_open: bool,
) -> anyhow::Result<()> {
    let bind_ip = if lan_mode { "0.0.0.0" } else { "127.0.0.1" };
    let addr: SocketAddr = format!("{bind_ip}:{port}").parse()?;

    let state = WebState {
        hub,
        pin: pin.filter(|p| !p.trim().is_empty()),
        lan_mode,
    };

    let app = Router::new()
        .route("/api/health", get(api_health))
        .route("/api/inspect", post(api_inspect))
        .route("/api/jobs", get(api_list_jobs).post(api_enqueue_job))
        .route("/api/jobs/{id}", delete(api_cancel_job))
        .route("/api/jobs/{id}/file", get(api_download_job_file))
        .route("/api/events", get(api_events))
        .route("/api/settings", get(api_get_settings).put(api_save_settings))
        .route("/api/history", get(api_get_history).delete(api_clear_history))
        .fallback(serve_ui)
        .with_state(state.clone());

    let listener = tokio::net::TcpListener::bind(addr).await?;
    let local_url = format!("http://127.0.0.1:{port}");

    println!("\n\x1b[40;97m  ▄███▄   ▄█▄   ▄███▄    HERMES // ytDownloader Website Mode  \x1b[0m");
    println!("\x1b[40;90m   ▀█████▄███▄█████▀     Browser & Mobile Ready               \x1b[0m\n");
    println!("Local URL: {local_url}");

    if lan_mode {
        if let Ok(ip) = local_ip_address::local_ip() {
            let lan_url = format!("http://{ip}:{port}");
            println!("Phone/LAN URL: {lan_url}");
            println!("\nScan with your phone camera:");
            qr2term::print_qr(&lan_url).ok();
        }
    }
    if let Some(p) = &state.pin {
        println!("Access PIN: {p}");
    }
    println!("Press Ctrl+C to stop.\n");

    if auto_open {
        let open_url = local_url.clone();
        std::thread::spawn(move || {
            let _ = open::that(open_url);
        });
    }

    axum::serve(listener, app).await?;
    Ok(())
}

fn check_pin(state: &WebState, headers: &HeaderMap, query_pin: Option<&str>) -> Result<(), Response> {
    let Some(expected) = &state.pin else {
        return Ok(());
    };
    let header_pin = headers
        .get("X-MediaHub-Pin")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let provided = if !header_pin.is_empty() {
        header_pin
    } else {
        query_pin.unwrap_or("")
    };
    if provided == expected {
        Ok(())
    } else {
        Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "error": "Invalid or missing PIN" })),
        )
            .into_response())
    }
}

fn err_resp(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(serde_json::json!({ "error": msg.into() }))).into_response()
}

async fn api_health(State(state): State<WebState>) -> Json<HealthResp> {
    let (ytdlp_ok, ffmpeg_ok) = tokio::join!(check_ytdlp_available(), check_ffmpeg_available());
    Json(HealthResp {
        ok: true,
        ytdlp_ok,
        ffmpeg_ok,
        pin_required: state.pin.is_some(),
        lan_mode: state.lan_mode,
    })
}

async fn api_inspect(
    State(state): State<WebState>,
    headers: HeaderMap,
    Json(body): Json<InspectBody>,
) -> Response {
    if let Err(r) = check_pin(&state, &headers, None) {
        return r;
    }
    match state.hub.inspect(&body.input, body.force_playlist).await {
        Ok(res) => Json(res).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn api_list_jobs(State(state): State<WebState>, headers: HeaderMap) -> Response {
    if let Err(r) = check_pin(&state, &headers, None) {
        return r;
    }
    Json(state.hub.list_jobs().await).into_response()
}

async fn api_enqueue_job(
    State(state): State<WebState>,
    headers: HeaderMap,
    Json(req): Json<DownloadRequest>,
) -> Response {
    if let Err(r) = check_pin(&state, &headers, None) {
        return r;
    }
    match state.hub.enqueue(req).await {
        Ok(job) => Json(job).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn api_cancel_job(
    State(state): State<WebState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if let Err(r) = check_pin(&state, &headers, None) {
        return r;
    }
    let cancelled = state.hub.cancel_job(&id).await;
    Json(serde_json::json!({ "cancelled": cancelled })).into_response()
}

async fn api_events(
    State(state): State<WebState>,
    headers: HeaderMap,
    Query(q): Query<PinQuery>,
) -> Response {
    if let Err(r) = check_pin(&state, &headers, q.pin.as_deref()) {
        return r;
    }
    let rx = state.hub.subscribe();
    let stream = BroadcastStream::new(rx).filter_map(|item| match item {
        Ok(ev) => match serde_json::to_string(&ev) {
            Ok(json) => Some(Ok::<Event, Infallible>(Event::default().data(json))),
            Err(_) => None,
        },
        Err(_) => None,
    });

    Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response()
}

async fn api_download_job_file(
    State(state): State<WebState>,
    headers: HeaderMap,
    Query(q): Query<PinQuery>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if let Err(r) = check_pin(&state, &headers, q.pin.as_deref()) {
        return r;
    }
    let Some(job) = state.hub.get_job(&id).await else {
        return err_resp(StatusCode::NOT_FOUND, "Job not found");
    };
    let Some(first) = job.files.first() else {
        return err_resp(StatusCode::NOT_FOUND, "No file available for this job");
    };

    let file_path = PathBuf::from(&first.path);
    if !file_path.exists() {
        return err_resp(StatusCode::GONE, "Temporary file already cleaned up");
    }

    let Ok(mut file) = tokio::fs::File::open(&file_path).await else {
        return err_resp(StatusCode::INTERNAL_SERVER_ERROR, "Failed to open file");
    };
    let total_len = file.metadata().await.map(|m| m.len()).unwrap_or(0);
    let mime = mime_guess::from_path(&file_path)
        .first_or_octet_stream()
        .to_string();
    let safe_name = first.name.replace('"', "");

    let range_hdr = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| parse_byte_range(s, total_len));

    let (status, start, end) = if let Some((s, e)) = range_hdr {
        (StatusCode::PARTIAL_CONTENT, s, e)
    } else {
        (StatusCode::OK, 0, total_len.saturating_sub(1))
    };

    if total_len > 0 && start > end {
        return StatusCode::RANGE_NOT_SATISFIABLE.into_response();
    }

    let content_len = if total_len == 0 { 0 } else { end - start + 1 };
    if start > 0 && file.seek(std::io::SeekFrom::Start(start)).await.is_err() {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }

    let stream = ReaderStream::new(file.take(content_len));
    let body = Body::from_stream(stream);

    // For single non-range full downloads in SendToDevice mode, schedule temp cleanup shortly after transfer starts/finishes
    if job.delivery == DeliveryMode::SendToDevice && range_hdr.is_none() {
        let hub_clone = state.hub.clone();
        let id_clone = id.clone();
        tokio::spawn(async move {
            // Delay 120s so slow mobile browser downloads finish cleanly before temp dir removal
            tokio::time::sleep(std::time::Duration::from_secs(120)).await;
            hub_clone.mark_file_delivered(&id_clone).await;
        });
    }

    let mut resp_builder = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, mime)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, content_len.to_string())
        .header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{safe_name}\""),
        );

    if status == StatusCode::PARTIAL_CONTENT {
        resp_builder = resp_builder.header(
            header::CONTENT_RANGE,
            format!("bytes {start}-{end}/{total_len}"),
        );
    }

    resp_builder.body(body).unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

fn parse_byte_range(raw: &str, total_len: u64) -> Option<(u64, u64)> {
    if total_len == 0 {
        return None;
    }
    let spec = raw.strip_prefix("bytes=")?;
    let (s_str, e_str) = spec.split_once('-')?;
    let start: u64 = s_str.trim().parse().ok()?;
    let end: u64 = if e_str.trim().is_empty() {
        total_len - 1
    } else {
        e_str.trim().parse::<u64>().ok()?.min(total_len - 1)
    };
    Some((start, end))
}

async fn api_get_settings(State(state): State<WebState>, headers: HeaderMap) -> Response {
    if let Err(r) = check_pin(&state, &headers, None) {
        return r;
    }
    match state.hub.get_settings() {
        Ok(s) => Json(s).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn api_save_settings(
    State(state): State<WebState>,
    headers: HeaderMap,
    Json(settings): Json<AppSettings>,
) -> Response {
    if let Err(r) = check_pin(&state, &headers, None) {
        return r;
    }
    match state.hub.save_settings(settings) {
        Ok(s) => Json(s).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn api_get_history(State(state): State<WebState>, headers: HeaderMap) -> Response {
    if let Err(r) = check_pin(&state, &headers, None) {
        return r;
    }
    match state.hub.list_history(100) {
        Ok(h) => Json(h).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn api_clear_history(State(state): State<WebState>, headers: HeaderMap) -> Response {
    if let Err(r) = check_pin(&state, &headers, None) {
        return r;
    }
    match state.hub.clear_history() {
        Ok(()) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn serve_ui(uri: axum::http::Uri) -> Response {
    let raw_path = uri.path().trim_start_matches('/');
    let path = if raw_path.is_empty() { "index.html" } else { raw_path };

    if let Some(file) = EmbeddedUi::get(path) {
        let mime = mime_guess::from_path(path).first_or_octet_stream();
        return (
            [(header::CONTENT_TYPE, HeaderValue::from_str(mime.as_ref()).unwrap())],
            file.data,
        )
            .into_response();
    }

    // SPA fallback to index.html
    if let Some(index) = EmbeddedUi::get("index.html") {
        return (
            [(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"))],
            index.data,
        )
            .into_response();
    }

    (StatusCode::NOT_FOUND, "UI assets not built yet").into_response()
}
