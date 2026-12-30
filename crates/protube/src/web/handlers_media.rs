use std::path::PathBuf;
use std::time::UNIX_EPOCH;

use axum::body::Body;
use axum::extract::{Extension, Path as AxumPath, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{DateTime, Utc};
use protube_core::models::DownloadRequest;
use protube_core::queue::QueueFullError;
use serde::Deserialize;
use tokio::io::AsyncSeekExt;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;

use crate::auth::PeerAddr;
use crate::range::{evaluate_range_headers, GuardedFileStream, RangeDecision};

use super::handlers_system::{err_resp, lifecycle_enqueue_gate};
use super::server::{InspectBody, WebState};

pub(super) async fn api_inspect(
    State(state): State<WebState>,
    Json(body): Json<InspectBody>,
) -> Response {
    match state.engine.inspect(&body.input, body.force_playlist).await {
        Ok(res) => Json(res).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

#[derive(Deserialize)]
pub(super) struct EstimateBody {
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

pub(super) async fn api_inspect_prepare(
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

pub(super) async fn api_storage_estimate(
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

pub(super) async fn api_diagnostics(
    State(state): State<WebState>,
    Extension(PeerAddr(peer_addr)): Extension<PeerAddr>,
) -> Response {
    let is_local_host = peer_addr.ip().to_canonical().is_loopback() && !state.lan_mode;
    match state.engine.diagnostics(is_local_host) {
        Ok(diag) => Json(diag).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

pub(super) async fn api_list_jobs(State(state): State<WebState>) -> Response {
    Json(state.engine.list_jobs().await).into_response()
}

pub(super) async fn api_enqueue_job(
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

pub(super) async fn api_cancel_job(
    State(state): State<WebState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let cancelled = state.engine.cancel_job(&id).await;
    Json(serde_json::json!({ "cancelled": cancelled })).into_response()
}

pub(super) async fn api_retry_job(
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
pub(super) struct SetInstagramAuthPayload {
    source: String,
    file_path: Option<String>,
    cookie_content: Option<String>,
}

pub(super) async fn api_get_instagram_auth(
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

pub(super) async fn api_set_instagram_auth(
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

pub(super) async fn api_clear_instagram_auth(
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

pub(super) async fn api_events(State(state): State<WebState>) -> Response {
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

pub(super) async fn api_head_job_file(
    State(state): State<WebState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> Response {
    serve_job_file_inner(state, headers, id, Method::HEAD).await
}

pub(super) async fn api_download_job_file(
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
