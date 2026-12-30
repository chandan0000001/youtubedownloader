use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use reqwest::header::{HeaderMap, ACCEPT_RANGES, CONTENT_LENGTH, CONTENT_RANGE, LOCATION, RANGE};
use reqwest::{Client, StatusCode};
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufWriter};
use tokio::sync::{watch, Mutex};
use tokio::task::JoinSet;
use url::Url;
use uuid::Uuid;

use crate::net_guard::{resolve_and_validate_url, strip_sensitive_headers_for_redirect};
use crate::ytdlp::YtDlpProgress;

use super::range::{
    build_pinned_client, build_sanitized_headers, check_cancelled,
    compute_chunk_ranges_with_threshold, parse_content_range_strict, ProbeInfo, RangeIgnoredError,
    RepresentationValidator, SharedProgressTracker, StreamTrackSpec, TrackOutcome,
    CHUNKED_THRESHOLD_BYTES, CHUNK_WORKERS, MAX_CHUNK_RETRIES, MAX_REDIRECTS, PROBE_TIMEOUT,
    STREAM_CHUNK_TIMEOUT,
};

/// Probe stream URL for final SSRF-validated destination, exact length, and HTTP Range support.
async fn probe_stream(
    raw_url: &str,
    headers: &HeaderMap,
    cancel_rx: &watch::Receiver<bool>,
    shutdown_rx: &watch::Receiver<bool>,
    allow_loopback_for_test: bool,
) -> Result<ProbeInfo> {
    let mut current = raw_url.to_string();
    let mut active_headers = headers.clone();

    for _hop in 0..=MAX_REDIRECTS {
        check_cancelled(cancel_rx, shutdown_rx)?;

        let (parsed, host, addrs) = if allow_loopback_for_test {
            let u = Url::parse(current.trim())?;
            let h = u.host_str().unwrap_or("127.0.0.1").to_string();
            let port = u.port_or_known_default().unwrap_or(80);
            let resolved: Vec<std::net::SocketAddr> =
                tokio::net::lookup_host(format!("{h}:{port}"))
                    .await?
                    .collect();
            (u, h, resolved)
        } else {
            resolve_and_validate_url(&current).await?
        };

        let client = build_pinned_client(&host, &addrs, PROBE_TIMEOUT)?;
        let resp = tokio::time::timeout(
            PROBE_TIMEOUT,
            client
                .get(parsed.as_str())
                .headers(active_headers.clone())
                .header(RANGE, "bytes=0-0")
                .send(),
        )
        .await
        .context("stream probe timed out")??;

        let status = resp.status();
        if matches!(
            status,
            StatusCode::MOVED_PERMANENTLY
                | StatusCode::FOUND
                | StatusCode::SEE_OTHER
                | StatusCode::TEMPORARY_REDIRECT
                | StatusCode::PERMANENT_REDIRECT
        ) {
            let loc = resp
                .headers()
                .get(LOCATION)
                .and_then(|v| v.to_str().ok())
                .context("redirect missing Location")?;
            let next_url = parsed.join(loc)?;
            strip_sensitive_headers_for_redirect(&mut active_headers, &parsed, &next_url);
            current = next_url.to_string();
            continue;
        }

        if status == StatusCode::PARTIAL_CONTENT {
            let parsed_cr = resp
                .headers()
                .get(CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                .and_then(parse_content_range_strict);
            let valid_probe_cr = parsed_cr.filter(|cr| cr.start == 0 && cr.end == 0);
            let validator = RepresentationValidator::from_headers(resp.headers());
            return Ok(ProbeInfo {
                final_url: parsed,
                final_host: host,
                addrs,
                final_headers: active_headers,
                total_bytes: valid_probe_cr.map(|cr| cr.total),
                supports_ranges: valid_probe_cr.is_some(),
                validator,
            });
        }

        if status.is_success() {
            let supports_ranges = resp
                .headers()
                .get(ACCEPT_RANGES)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.to_ascii_lowercase().contains("bytes"));
            let total_bytes = resp
                .headers()
                .get(CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.trim().parse::<u64>().ok())
                .filter(|&v| v > 0);
            let validator = RepresentationValidator::from_headers(resp.headers());
            return Ok(ProbeInfo {
                final_url: parsed,
                final_host: host,
                addrs,
                final_headers: active_headers,
                total_bytes,
                supports_ranges,
                validator,
            });
        }

        if status == StatusCode::RANGE_NOT_SATISFIABLE {
            bail!("HTTP 416 during range probe");
        }

        bail!("stream probe returned HTTP {status}");
    }

    bail!("exceeded max redirects ({MAX_REDIRECTS}) while probing stream")
}

pub(super) struct StreamTransfer<'a> {
    client: &'a Client,
    url: &'a Url,
    headers: &'a HeaderMap,
    tracker: &'a SharedProgressTracker,
    cancel_rx: &'a mut watch::Receiver<bool>,
    shutdown_rx: &'a mut watch::Receiver<bool>,
}

async fn pipe_response_to_file(
    mut resp: reqwest::Response,
    dest_file: &Path,
    expected_max: Option<u64>,
    tracker: &SharedProgressTracker,
    cancel_rx: &mut watch::Receiver<bool>,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> Result<u64> {
    let file = tokio::fs::File::create(dest_file).await?;
    let mut writer = BufWriter::with_capacity(64 * 1024, file);
    let mut written = 0u64;

    loop {
        tokio::select! {
            _ = cancel_rx.changed() => {
                if *cancel_rx.borrow() {
                    tracker.sub_downloaded(written);
                    bail!("Cancelled by user");
                }
            }
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    tracker.sub_downloaded(written);
                    bail!("Cancelled by shutdown");
                }
            }
            next = tokio::time::timeout(STREAM_CHUNK_TIMEOUT, resp.chunk()) => {
                match next {
                    Ok(Ok(Some(bytes))) => {
                        if let Some(max_len) = expected_max {
                            if written.saturating_add(bytes.len() as u64) > max_len {
                                tracker.sub_downloaded(written);
                                bail!(
                                    "Upstream chunk exceeded expected length ({} + {} > {max_len})",
                                    written,
                                    bytes.len()
                                );
                            }
                        }
                        if !bytes.is_empty() {
                            writer.write_all(&bytes).await?;
                            written += bytes.len() as u64;
                            tracker.add_downloaded(bytes.len() as u64);
                        }
                    }
                    Ok(Ok(None)) => break,
                    Ok(Err(e)) => {
                        tracker.sub_downloaded(written);
                        return Err(e.into());
                    }
                    Err(_) => {
                        tracker.sub_downloaded(written);
                        bail!("stream inactivity timeout");
                    }
                }
            }
        }
    }

    writer.flush().await?;
    Ok(written)
}

async fn download_single_range_to_file(
    tx: &mut StreamTransfer<'_>,
    start: u64,
    end: u64,
    expected_total: u64,
    validator: &Mutex<RepresentationValidator>,
    chunk_path: &Path,
) -> Result<u64> {
    let expected_len = end.saturating_sub(start).saturating_add(1);
    let range_hdr = format!("bytes={start}-{end}");

    let resp = tokio::time::timeout(
        PROBE_TIMEOUT,
        tx.client
            .get(tx.url.as_str())
            .headers(tx.headers.clone())
            .header(RANGE, range_hdr)
            .send(),
    )
    .await
    .context("chunk request timed out")??;

    if resp.status() == StatusCode::OK {
        return Err(RangeIgnoredError.into());
    }
    if resp.status() != StatusCode::PARTIAL_CONTENT {
        bail!(
            "expected 206 Partial Content for chunk, got {}",
            resp.status()
        );
    }

    let cr_header = resp
        .headers()
        .get(CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .context("Missing Content-Range header on 206 Partial Content chunk")?;
    let parsed_cr = parse_content_range_strict(cr_header)
        .with_context(|| format!("Malformed Content-Range header '{cr_header}'"))?;
    if parsed_cr.start != start || parsed_cr.end != end || parsed_cr.total != expected_total {
        bail!(
            "Content-Range mismatch: expected bytes {start}-{end}/{expected_total}, got {}-{}/{}",
            parsed_cr.start,
            parsed_cr.end,
            parsed_cr.total
        );
    }

    if let Some(cl_hdr) = resp
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
    {
        let cl = cl_hdr
            .trim()
            .parse::<u64>()
            .with_context(|| format!("Invalid Content-Length header '{cl_hdr}'"))?;
        if cl != expected_len {
            bail!("Chunk Content-Length mismatch: header {cl} != expected {expected_len}");
        }
    }

    {
        let mut val_guard = validator.lock().await;
        val_guard.verify_and_update(resp.headers())?;
    }

    let written = pipe_response_to_file(
        resp,
        chunk_path,
        Some(expected_len),
        tx.tracker,
        tx.cancel_rx,
        tx.shutdown_rx,
    )
    .await?;

    if written != expected_len {
        tx.tracker.sub_downloaded(written);
        bail!("short chunk read: wrote {written} bytes, expected {expected_len}");
    }
    Ok(written)
}

pub(super) async fn publish_staged_file(staged: &Path, dest_file: &Path) -> Result<()> {
    if let Err(rename_err) = tokio::fs::rename(staged, dest_file).await {
        // Fallback only if staging directory is on another mount; copy into sibling hidden temp then atomic rename
        let parent = dest_file.parent().unwrap_or_else(|| Path::new("."));
        let sibling_tmp = parent.join(format!(".stage_{}.tmp", Uuid::new_v4().simple()));
        if let Err(copy_err) = tokio::fs::copy(staged, &sibling_tmp).await {
            let _ = tokio::fs::remove_file(&sibling_tmp).await;
            bail!("Failed staging publish (rename={rename_err}, copy={copy_err})");
        }
        if let Err(err) = tokio::fs::rename(&sibling_tmp, dest_file).await {
            let _ = tokio::fs::remove_file(&sibling_tmp).await;
            return Err(err.into());
        }
        let _ = tokio::fs::remove_file(staged).await;
    }
    Ok(())
}

pub(super) async fn download_unsplit_stream(
    tx: &mut StreamTransfer<'_>,
    dest_file: &Path,
    expected_total: Option<u64>,
) -> Result<u64> {
    let resp = tokio::time::timeout(
        PROBE_TIMEOUT,
        tx.client
            .get(tx.url.as_str())
            .headers(tx.headers.clone())
            .send(),
    )
    .await
    .context("stream GET timed out")??;

    if !resp.status().is_success() {
        bail!("stream GET returned HTTP {}", resp.status());
    }

    let header_len = resp
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
        .or(expected_total);

    let stage_parent = dest_file.parent().unwrap_or_else(|| Path::new("."));
    let staged_file = stage_parent.join(format!(".part_{}.tmp", Uuid::new_v4().simple()));
    let written_res = pipe_response_to_file(
        resp,
        &staged_file,
        header_len,
        tx.tracker,
        tx.cancel_rx,
        tx.shutdown_rx,
    )
    .await;

    let written = match written_res {
        Ok(w) => w,
        Err(err) => {
            let _ = tokio::fs::remove_file(&staged_file).await;
            return Err(err);
        }
    };

    if let Some(exp) = header_len {
        if exp > 0 && written != exp {
            let _ = tokio::fs::remove_file(&staged_file).await;
            bail!("incomplete stream transfer: wrote {written} bytes, expected {exp}");
        }
    }

    publish_staged_file(&staged_file, dest_file).await?;
    Ok(written)
}

async fn merge_chunk_files(
    ranges: &[(u64, u64)],
    chunk_paths: &[PathBuf],
    expected_total: u64,
    dest_file: &Path,
    chunk_dir: &Path,
    cancel_rx: &watch::Receiver<bool>,
    shutdown_rx: &watch::Receiver<bool>,
) -> Result<u64> {
    if ranges.len() != chunk_paths.len() || ranges.is_empty() {
        bail!("Invalid chunk set during merge");
    }
    let mut cursor = 0u64;
    for (&(start, end), path) in ranges.iter().zip(chunk_paths.iter()) {
        if start != cursor || end < start {
            bail!("Contiguity violation at range ({start}-{end}), expected start {cursor}");
        }
        let expected_len = end - start + 1;
        let meta = tokio::fs::metadata(path)
            .await
            .with_context(|| format!("Missing verified chunk file {:?}", path))?;
        if meta.len() != expected_len {
            bail!(
                "Chunk file size mismatch {:?}: disk={} != expected={}",
                path,
                meta.len(),
                expected_len
            );
        }
        cursor = end + 1;
    }
    if cursor != expected_total {
        bail!("Merged byte coverage {cursor} != expected total {expected_total}");
    }

    let staged_out = chunk_dir.join("merged.stage.tmp");
    let out = tokio::fs::File::create(&staged_out).await?;
    let mut writer = BufWriter::with_capacity(128 * 1024, out);
    let mut buf = vec![0u8; 128 * 1024];
    let mut total_written = 0u64;

    for chunk_path in chunk_paths {
        check_cancelled(cancel_rx, shutdown_rx)?;
        let mut reader = tokio::fs::File::open(chunk_path).await?;
        loop {
            let n = reader.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            writer.write_all(&buf[..n]).await?;
            total_written += n as u64;
        }
        drop(reader);
        tokio::fs::remove_file(chunk_path).await.ok();
    }

    writer.flush().await?;
    drop(writer);

    if total_written != expected_total {
        let _ = tokio::fs::remove_file(&staged_out).await;
        bail!("chunk merge size mismatch: got {total_written} bytes, expected {expected_total}");
    }

    publish_staged_file(&staged_out, dest_file).await?;
    tokio::fs::remove_dir_all(chunk_dir).await.ok();
    Ok(total_written)
}

pub async fn download_track_with_threshold(
    spec: &StreamTrackSpec,
    stage_dir: &Path,
    tracker: Arc<SharedProgressTracker>,
    cancel_rx: watch::Receiver<bool>,
    shutdown_rx: watch::Receiver<bool>,
    chunk_threshold_bytes: u64,
    allow_loopback_for_test: bool,
) -> Result<TrackOutcome> {
    check_cancelled(&cancel_rx, &shutdown_rx)?;
    let headers = build_sanitized_headers(&spec.headers);
    let probe = probe_stream(
        &spec.url,
        &headers,
        &cancel_rx,
        &shutdown_rx,
        allow_loopback_for_test,
    )
    .await?;

    if let Some(actual_len) = probe.total_bytes {
        tracker.adjust_total(spec.known_size, Some(actual_len));
    }

    let client = build_pinned_client(&probe.final_host, &probe.addrs, PROBE_TIMEOUT)?;
    let total_opt = probe.total_bytes.or(spec.known_size);
    let use_chunked =
        probe.supports_ranges && total_opt.is_some_and(|total| total > chunk_threshold_bytes);

    if !use_chunked {
        let mut c_rx = cancel_rx.clone();
        let mut s_rx = shutdown_rx.clone();
        let mut tx = StreamTransfer {
            client: &client,
            url: &probe.final_url,
            headers: &probe.final_headers,
            tracker: &tracker,
            cancel_rx: &mut c_rx,
            shutdown_rx: &mut s_rx,
        };
        let bytes_written = download_unsplit_stream(&mut tx, &spec.dest_file, total_opt).await?;
        return Ok(TrackOutcome {
            bytes_written,
            used_chunked: false,
            chunk_count: 1,
        });
    }

    let total_bytes = total_opt.context("total_bytes missing for chunked download")?;
    let ranges = compute_chunk_ranges_with_threshold(total_bytes, chunk_threshold_bytes);
    let chunk_count = ranges.len();
    let chunk_dir = stage_dir.join(format!(
        "chunks_{}",
        &Uuid::new_v4().simple().to_string()[..8]
    ));
    tokio::fs::create_dir_all(&chunk_dir).await?;

    let chunk_paths: Vec<PathBuf> = (0..chunk_count)
        .map(|i| chunk_dir.join(format!("chunk_{i:05}.part")))
        .collect();

    let next_idx = Arc::new(AtomicUsize::new(0));
    let ranges_arc = Arc::new(ranges.clone());
    let paths_arc = Arc::new(chunk_paths.clone());
    let validator_arc = Arc::new(Mutex::new(probe.validator.clone()));
    let worker_count = CHUNK_WORKERS.min(chunk_count);

    let mut workers = JoinSet::new();
    for _ in 0..worker_count {
        let client_w = client.clone();
        let url_w = probe.final_url.clone();
        let hdrs_w = probe.final_headers.clone();
        let tracker_w = tracker.clone();
        let ranges_w = ranges_arc.clone();
        let paths_w = paths_arc.clone();
        let validator_w = validator_arc.clone();
        let cursor = next_idx.clone();
        let mut c_rx = cancel_rx.clone();
        let mut s_rx = shutdown_rx.clone();

        workers.spawn(async move {
            loop {
                check_cancelled(&c_rx, &s_rx)?;
                let idx = cursor.fetch_add(1, Ordering::Relaxed);
                if idx >= ranges_w.len() {
                    break;
                }
                let (start, end) = ranges_w[idx];
                let chunk_path = &paths_w[idx];

                let mut last_err = None;
                let mut succeeded = false;
                for attempt in 0..=MAX_CHUNK_RETRIES {
                    check_cancelled(&c_rx, &s_rx)?;
                    let mut tx = StreamTransfer {
                        client: &client_w,
                        url: &url_w,
                        headers: &hdrs_w,
                        tracker: &tracker_w,
                        cancel_rx: &mut c_rx,
                        shutdown_rx: &mut s_rx,
                    };
                    match download_single_range_to_file(
                        &mut tx,
                        start,
                        end,
                        total_bytes,
                        &validator_w,
                        chunk_path,
                    )
                    .await
                    {
                        Ok(_) => {
                            succeeded = true;
                            break;
                        }
                        Err(e) => {
                            if e.downcast_ref::<RangeIgnoredError>().is_some()
                                || *c_rx.borrow()
                                || *s_rx.borrow()
                            {
                                return Err(e);
                            }
                            last_err = Some(e);
                            if attempt < MAX_CHUNK_RETRIES {
                                tokio::time::sleep(Duration::from_millis(
                                    250 * (attempt as u64 + 1),
                                ))
                                .await;
                            }
                        }
                    }
                }
                if !succeeded {
                    return Err(last_err.unwrap_or_else(|| anyhow::anyhow!("chunk {idx} failed")));
                }
            }
            Ok::<(), anyhow::Error>(())
        });
    }

    let mut fallback_unsplit = false;
    while let Some(res) = workers.join_next().await {
        match res {
            Ok(Ok(())) => {}
            Ok(Err(e)) if e.downcast_ref::<RangeIgnoredError>().is_some() => {
                workers.abort_all();
                fallback_unsplit = true;
                break;
            }
            Ok(Err(e)) => {
                workers.abort_all();
                tokio::fs::remove_dir_all(&chunk_dir).await.ok();
                return Err(e);
            }
            Err(e) => {
                workers.abort_all();
                tokio::fs::remove_dir_all(&chunk_dir).await.ok();
                bail!("chunk worker panicked: {e}");
            }
        }
    }

    if fallback_unsplit {
        tokio::fs::remove_dir_all(&chunk_dir).await.ok();
        let mut c_rx = cancel_rx.clone();
        let mut s_rx = shutdown_rx.clone();
        let mut tx = StreamTransfer {
            client: &client,
            url: &probe.final_url,
            headers: &probe.final_headers,
            tracker: &tracker,
            cancel_rx: &mut c_rx,
            shutdown_rx: &mut s_rx,
        };
        let bytes_written = download_unsplit_stream(&mut tx, &spec.dest_file, total_opt).await?;
        return Ok(TrackOutcome {
            bytes_written,
            used_chunked: false,
            chunk_count: 1,
        });
    }

    tracker
        .set_stage_phase(
            "merging_chunks",
            format!("Merging {chunk_count} Chunks ({})", spec.label),
        )
        .await;

    let merged_len = merge_chunk_files(
        &ranges,
        &chunk_paths,
        total_bytes,
        &spec.dest_file,
        &chunk_dir,
        &cancel_rx,
        &shutdown_rx,
    )
    .await?;

    Ok(TrackOutcome {
        bytes_written: merged_len,
        used_chunked: true,
        chunk_count,
    })
}

/// Download 1 or more tracks in parallel while emitting periodic `YtDlpProgress` telemetry.
pub async fn download_tracks_with_progress<F>(
    specs: Vec<StreamTrackSpec>,
    stage_dir: &Path,
    initial_phase: String,
    cancel_rx: watch::Receiver<bool>,
    shutdown_rx: watch::Receiver<bool>,
    on_progress: F,
) -> Result<Vec<TrackOutcome>>
where
    F: FnMut(YtDlpProgress),
{
    download_tracks_with_threshold_and_progress(
        specs,
        stage_dir,
        initial_phase,
        cancel_rx,
        shutdown_rx,
        CHUNKED_THRESHOLD_BYTES,
        false,
        on_progress,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn download_tracks_with_threshold_and_progress<F>(
    specs: Vec<StreamTrackSpec>,
    stage_dir: &Path,
    initial_phase: String,
    cancel_rx: watch::Receiver<bool>,
    shutdown_rx: watch::Receiver<bool>,
    chunk_threshold_bytes: u64,
    allow_loopback_for_test: bool,
    mut on_progress: F,
) -> Result<Vec<TrackOutcome>>
where
    F: FnMut(YtDlpProgress),
{
    let total_specs = specs.len();
    let initial_total: u64 = specs.iter().filter_map(|s| s.known_size).sum();
    let tracker = SharedProgressTracker::new(initial_total, initial_phase);

    let mut track_set = JoinSet::new();
    for (idx, spec) in specs.into_iter().enumerate() {
        let stage = stage_dir.to_path_buf();
        let tr = tracker.clone();
        let c_rx = cancel_rx.clone();
        let s_rx = shutdown_rx.clone();
        track_set.spawn(async move {
            let outcome = download_track_with_threshold(
                &spec,
                &stage,
                tr,
                c_rx,
                s_rx,
                chunk_threshold_bytes,
                allow_loopback_for_test,
            )
            .await?;
            Ok::<(usize, TrackOutcome), anyhow::Error>((idx, outcome))
        });
    }

    let mut tick = tokio::time::interval(Duration::from_millis(250));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    let mut ordered: Vec<Option<TrackOutcome>> = vec![None; total_specs];
    loop {
        tokio::select! {
            joined = track_set.join_next() => {
                match joined {
                    Some(Ok(Ok((idx, outcome)))) => {
                        ordered[idx] = Some(outcome);
                    }
                    Some(Ok(Err(e))) => {
                        track_set.abort_all();
                        return Err(e);
                    }
                    Some(Err(e)) => {
                        track_set.abort_all();
                        bail!("track download task failed: {e}");
                    }
                    None => break,
                }
            }
            _ = tick.tick() => {
                on_progress(tracker.snapshot().await);
            }
        }
    }

    on_progress(tracker.snapshot().await);

    ordered
        .into_iter()
        .map(|opt| opt.context("missing track outcome"))
        .collect()
}
