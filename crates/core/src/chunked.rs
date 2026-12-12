use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use reqwest::header::{
    HeaderMap, HeaderName, HeaderValue, ACCEPT_RANGES, CONTENT_LENGTH, CONTENT_RANGE, ETAG,
    LAST_MODIFIED, LOCATION, RANGE,
};
use reqwest::{redirect::Policy, Client, StatusCode};
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufWriter};
use tokio::sync::{watch, Mutex};
use tokio::task::JoinSet;
use url::Url;
use uuid::Uuid;

use crate::detector::sanitize_filename;
use crate::models::{BatchDownloadOutcome, SocialMediaItem};
use crate::net_guard::{resolve_and_validate_url, strip_sensitive_headers_for_redirect};
use crate::ytdlp::YtDlpProgress;

/// Videos/files larger than 50 MiB use parallel chunked range download + sequential merge.
pub const CHUNKED_THRESHOLD_BYTES: u64 = 50 * 1024 * 1024;
const DEFAULT_CHUNK_SIZE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_CHUNKS_PER_FILE: u64 = 96;
const CHUNK_WORKERS: usize = 6;
const MAX_CHUNK_RETRIES: usize = 3;
const MAX_REDIRECTS: usize = 5;
const STREAM_CHUNK_TIMEOUT: Duration = Duration::from_secs(45);
const PROBE_TIMEOUT: Duration = Duration::from_secs(20);
const DEFAULT_USER_AGENT: &str =
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Debug, Clone)]
pub struct StreamTrackSpec {
    pub label: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub known_size: Option<u64>,
    pub ext: String,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub dest_file: PathBuf,
}

#[derive(Debug)]
struct RangeIgnoredError;

impl std::fmt::Display for RangeIgnoredError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Upstream server ignored Range header and returned 200 OK")
    }
}

impl std::error::Error for RangeIgnoredError {}

#[derive(Debug, Clone, Default)]
struct RepresentationValidator {
    strong_etag: Option<String>,
    last_modified: Option<String>,
}

impl RepresentationValidator {
    fn from_headers(headers: &HeaderMap) -> Self {
        let strong_etag = headers
            .get(ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.starts_with("W/"))
            .map(ToString::to_string);
        let last_modified = headers
            .get(LAST_MODIFIED)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        Self {
            strong_etag,
            last_modified,
        }
    }

    fn verify_and_update(&mut self, headers: &HeaderMap) -> Result<()> {
        let obs = Self::from_headers(headers);
        if let (Some(expected), Some(actual)) = (&self.strong_etag, &obs.strong_etag) {
            if expected != actual {
                bail!("Remote representation changed mid-download (ETag {expected} != {actual})");
            }
        } else if self.strong_etag.is_none() && obs.strong_etag.is_some() {
            self.strong_etag = obs.strong_etag;
        }

        if let (Some(expected), Some(actual)) = (&self.last_modified, &obs.last_modified) {
            if expected != actual {
                bail!(
                    "Remote representation changed mid-download (Last-Modified {expected} != {actual})"
                );
            }
        } else if self.last_modified.is_none() && obs.last_modified.is_some() {
            self.last_modified = obs.last_modified;
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
struct ProbeInfo {
    final_url: Url,
    final_host: String,
    addrs: Vec<std::net::SocketAddr>,
    final_headers: HeaderMap,
    total_bytes: Option<u64>,
    supports_ranges: bool,
    validator: RepresentationValidator,
}

#[derive(Debug, Clone)]
pub struct TrackOutcome {
    pub bytes_written: u64,
    pub used_chunked: bool,
    pub chunk_count: usize,
}

pub struct SharedProgressTracker {
    downloaded: AtomicU64,
    total: AtomicU64,
    phase: Mutex<String>,
    stage: Mutex<String>,
    samples: Mutex<Vec<(Instant, u64)>>,
}

impl SharedProgressTracker {
    pub fn new(initial_total: u64, initial_phase: impl Into<String>) -> Arc<Self> {
        let now = Instant::now();
        Arc::new(Self {
            downloaded: AtomicU64::new(0),
            total: AtomicU64::new(initial_total),
            phase: Mutex::new(initial_phase.into()),
            stage: Mutex::new("downloading".into()),
            samples: Mutex::new(vec![(now, 0)]),
        })
    }

    fn update_atomic(atom: &AtomicU64, f: impl Fn(u64) -> u64) {
        let mut cur = atom.load(Ordering::Relaxed);
        loop {
            let next = f(cur);
            match atom.compare_exchange_weak(cur, next, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => break,
                Err(actual) => cur = actual,
            }
        }
    }

    pub fn add_downloaded(&self, n: u64) {
        self.downloaded.fetch_add(n, Ordering::Relaxed);
    }

    pub fn sub_downloaded(&self, n: u64) {
        Self::update_atomic(&self.downloaded, |cur| cur.saturating_sub(n));
    }

    pub fn adjust_total(&self, old_est: Option<u64>, actual: Option<u64>) {
        let prev = old_est.unwrap_or(0);
        let next = actual.unwrap_or(prev);
        if prev != next {
            Self::update_atomic(&self.total, |cur| {
                cur.saturating_sub(prev).saturating_add(next)
            });
        }
    }

    pub async fn set_stage_phase(&self, stage: impl Into<String>, phase: impl Into<String>) {
        *self.stage.lock().await = stage.into();
        *self.phase.lock().await = phase.into();
    }

    pub async fn snapshot(&self) -> YtDlpProgress {
        let dl = self.downloaded.load(Ordering::Relaxed);
        let tot = self.total.load(Ordering::Relaxed);
        let phase = self.phase.lock().await.clone();
        let stage = self.stage.lock().await.clone();

        let (total_bytes, remaining_bytes, percent) = if tot > 0 {
            let capped_dl = dl.min(tot);
            let raw_pct = ((capped_dl as f32) / (tot as f32)) * 98.0;
            let pct = if stage == "merging_chunks" {
                raw_pct.max(98.5)
            } else if stage == "muxing" {
                99.0
            } else {
                raw_pct.clamp(0.0, 98.0)
            };
            (Some(tot), Some(tot.saturating_sub(capped_dl)), pct)
        } else {
            (None, None, 0.0)
        };

        let (speed, eta) = if stage == "downloading" {
            let now = Instant::now();
            let mut guard = self.samples.lock().await;
            guard.push((now, dl));
            let cutoff = now.checked_sub(Duration::from_secs(3)).unwrap_or(now);
            while guard.len() > 2 && guard.first().is_some_and(|(t, _)| *t < cutoff) {
                guard.remove(0);
            }
            if let Some((oldest_t, oldest_bytes)) = guard.first().copied() {
                let dt = now.duration_since(oldest_t).as_secs_f64();
                let db = dl.saturating_sub(oldest_bytes) as f64;
                if dt > 0.25 && db > 0.0 {
                    let bps = db / dt;
                    let sp_str = Some(format_speed_human(bps));
                    let eta_str = remaining_bytes.and_then(|rem| {
                        if bps > 1.0 {
                            Some(format_eta_human((rem as f64 / bps).round() as u64))
                        } else {
                            None
                        }
                    });
                    (sp_str, eta_str)
                } else {
                    (None, None)
                }
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };

        YtDlpProgress {
            percent,
            downloaded_bytes: Some(dl),
            total_bytes,
            remaining_bytes,
            speed,
            eta,
            stage,
            stream_phase: phase,
        }
    }
}

/// Split `total_bytes` into contiguous `[start, end]` inclusive HTTP byte-range slices.
pub fn compute_chunk_ranges(total_bytes: u64) -> Vec<(u64, u64)> {
    compute_chunk_ranges_with_threshold(total_bytes, CHUNKED_THRESHOLD_BYTES)
}

pub(crate) fn compute_chunk_ranges_with_threshold(
    total_bytes: u64,
    threshold_bytes: u64,
) -> Vec<(u64, u64)> {
    if total_bytes == 0 {
        return Vec::new();
    }
    if total_bytes <= threshold_bytes {
        return vec![(0, total_bytes - 1)];
    }

    let min_for_cap = total_bytes.div_ceil(MAX_CHUNKS_PER_FILE);
    let default_chunk = if threshold_bytes < DEFAULT_CHUNK_SIZE_BYTES {
        (threshold_bytes / 4).max(64 * 1024)
    } else {
        DEFAULT_CHUNK_SIZE_BYTES
    };
    let chunk_size = default_chunk.max(min_for_cap).max(1);

    let mut ranges = Vec::new();
    let mut start = 0u64;
    while start < total_bytes {
        let end = start
            .saturating_add(chunk_size)
            .saturating_sub(1)
            .min(total_bytes - 1);
        ranges.push((start, end));
        start = end.saturating_add(1);
    }
    ranges
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParsedContentRange {
    pub start: u64,
    pub end: u64,
    pub total: u64,
}

/// Strictly parse an RFC 9110 concrete `bytes start-end/total` Content-Range header.
pub fn parse_content_range_strict(header: &str) -> Option<ParsedContentRange> {
    let trimmed = header.trim();
    let (unit, rest) = trimmed.split_once(' ')?;
    if !unit.eq_ignore_ascii_case("bytes") {
        return None;
    }
    let rest = rest.trim_start();
    let (range_part, total_part) = rest.split_once('/')?;
    if range_part.contains(' ') || total_part.contains(' ') {
        return None;
    }
    let total_str = total_part.trim();
    if total_str == "*" {
        return None;
    }
    let total = total_str.parse::<u64>().ok().filter(|&v| v > 0)?;
    let (start_str, end_str) = range_part.split_once('-')?;
    let start = start_str.parse::<u64>().ok()?;
    let end = end_str.parse::<u64>().ok()?;
    if start > end || end >= total {
        return None;
    }
    Some(ParsedContentRange { start, end, total })
}

pub fn parse_content_range_total(header: &str) -> Option<u64> {
    parse_content_range_strict(header).map(|r| r.total)
}

fn format_speed_human(bytes_per_sec: f64) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    const KIB: f64 = 1024.0;
    if bytes_per_sec >= MIB {
        format!("{:.2}MiB/s", bytes_per_sec / MIB)
    } else if bytes_per_sec >= KIB {
        format!("{:.1}KiB/s", bytes_per_sec / KIB)
    } else {
        format!("{:.0}B/s", bytes_per_sec)
    }
}

fn format_eta_human(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

fn build_sanitized_headers(raw_headers: &[(String, String)]) -> HeaderMap {
    let mut map = HeaderMap::new();
    let mut has_ua = false;

    for (k, v) in raw_headers {
        let lower = k.trim().to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "host" | "content-length" | "range" | "connection" | "transfer-encoding"
        ) {
            continue;
        }
        if lower == "user-agent" {
            has_ua = true;
        }
        if let (Ok(name), Ok(val)) = (
            HeaderName::from_bytes(lower.as_bytes()),
            HeaderValue::from_str(v.trim()),
        ) {
            map.insert(name, val);
        }
    }

    if !has_ua {
        map.insert(
            reqwest::header::USER_AGENT,
            HeaderValue::from_static(DEFAULT_USER_AGENT),
        );
    }
    map
}

fn build_pinned_client(
    host: &str,
    addrs: &[std::net::SocketAddr],
    connect_timeout: Duration,
) -> Result<Client> {
    Ok(Client::builder()
        .connect_timeout(connect_timeout)
        .read_timeout(STREAM_CHUNK_TIMEOUT)
        .redirect(Policy::none())
        .resolve_to_addrs(host, addrs)
        .build()?)
}

fn check_cancelled(
    cancel_rx: &watch::Receiver<bool>,
    shutdown_rx: &watch::Receiver<bool>,
) -> Result<()> {
    if *cancel_rx.borrow() || *shutdown_rx.borrow() {
        bail!("Cancelled by user");
    }
    Ok(())
}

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

struct StreamTransfer<'a> {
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

async fn publish_staged_file(staged: &Path, dest_file: &Path) -> Result<()> {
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

async fn download_unsplit_stream(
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

/// Download a slice of extracted direct social media items (`Instagram` / `X`) into `dest_dir`,
/// automatically engaging > 50 MiB parallel chunked download + merge for large videos and recording
/// any per-item failures cleanly instead of silently skipping them.
pub async fn download_direct_social_items<F>(
    items: &[SocialMediaItem],
    dest_dir: &Path,
    cancel_rx: watch::Receiver<bool>,
    shutdown_rx: watch::Receiver<bool>,
    on_progress: F,
) -> Result<BatchDownloadOutcome>
where
    F: FnMut(YtDlpProgress),
{
    download_direct_social_items_in_stage(
        items,
        dest_dir,
        None,
        cancel_rx,
        shutdown_rx,
        on_progress,
    )
    .await
}

pub async fn download_direct_social_items_in_stage<F>(
    items: &[SocialMediaItem],
    dest_dir: &Path,
    stage_root: Option<&Path>,
    cancel_rx: watch::Receiver<bool>,
    shutdown_rx: watch::Receiver<bool>,
    on_progress: F,
) -> Result<BatchDownloadOutcome>
where
    F: FnMut(YtDlpProgress),
{
    download_direct_social_items_inner(
        items,
        dest_dir,
        stage_root,
        cancel_rx,
        shutdown_rx,
        false,
        on_progress,
    )
    .await
}

#[cfg(test)]
pub(crate) async fn download_direct_social_items_with_options<F>(
    items: &[SocialMediaItem],
    dest_dir: &Path,
    cancel_rx: watch::Receiver<bool>,
    shutdown_rx: watch::Receiver<bool>,
    allow_loopback_for_test: bool,
    on_progress: F,
) -> Result<BatchDownloadOutcome>
where
    F: FnMut(YtDlpProgress),
{
    download_direct_social_items_inner(
        items,
        dest_dir,
        None,
        cancel_rx,
        shutdown_rx,
        allow_loopback_for_test,
        on_progress,
    )
    .await
}

async fn download_direct_social_items_inner<F>(
    items: &[SocialMediaItem],
    dest_dir: &Path,
    stage_root: Option<&Path>,
    cancel_rx: watch::Receiver<bool>,
    shutdown_rx: watch::Receiver<bool>,
    allow_loopback_for_test: bool,
    mut on_progress: F,
) -> Result<BatchDownloadOutcome>
where
    F: FnMut(YtDlpProgress),
{
    let base = stage_root.unwrap_or(dest_dir);
    let raw_stage_dir = base.join(format!("social_{}", Uuid::new_v4().simple()));
    let stage_dir = crate::path_guard::ensure_private_staging_dir(&raw_stage_dir)?;
    let mut saved = Vec::new();
    let mut failed_items = Vec::new();
    let mut failed_media_items = Vec::new();
    let total = items.len();

    for (idx, item) in items.iter().enumerate() {
        if *cancel_rx.borrow() || *shutdown_rx.borrow() {
            std::fs::remove_dir_all(&stage_dir).ok();
            bail!("Cancelled by user");
        }
        let p = Path::new(&item.filename);
        let stem = p
            .file_stem()
            .map(|s| sanitize_filename(&s.to_string_lossy()))
            .unwrap_or_else(|| "media".into());
        let ext = p
            .extension()
            .map(|s| s.to_string_lossy().to_string())
            .filter(|e| !e.is_empty())
            .unwrap_or_else(|| "mp4".into());

        let staged_file = stage_dir.join(format!("item_{idx}.{ext}"));
        let spec = StreamTrackSpec {
            label: format!("Item {}/{total}", idx + 1),
            url: item.url.clone(),
            headers: item.http_headers.clone(),
            known_size: item.estimated_bytes,
            ext: ext.clone(),
            video_codec: None,
            audio_codec: None,
            dest_file: staged_file.clone(),
        };

        let phase = if total > 1 {
            format!("Item {}/{total}", idx + 1)
        } else {
            "Downloading".to_string()
        };

        let res = download_tracks_with_threshold_and_progress(
            vec![spec],
            &stage_dir,
            phase,
            cancel_rx.clone(),
            shutdown_rx.clone(),
            CHUNKED_THRESHOLD_BYTES,
            allow_loopback_for_test,
            |mut prog| {
                if total > 1 {
                    let base = (idx as f32 / total as f32) * 100.0;
                    prog.percent = (base + prog.percent / (total as f32)).clamp(0.0, 99.5);
                }
                on_progress(prog);
            },
        )
        .await;

        match res {
            Ok(_) if staged_file.exists() => {
                match crate::path_guard::publish_staged_file(&staged_file, dest_dir, &stem, &ext) {
                    Ok(out_path) => saved.push(out_path),
                    Err(pub_err) => {
                        std::fs::remove_file(&staged_file).ok();
                        if crate::storage_coord::is_disk_full_anyhow(&pub_err) {
                            failed_items.push(format!(
                                "Item #{} ({}): disk full during publish: {pub_err}",
                                idx + 1,
                                item.filename
                            ));
                            failed_media_items.push(item.clone());
                            for (rem_idx, rem_item) in items.iter().enumerate().skip(idx + 1) {
                                failed_items.push(format!(
                                    "Item #{} ({}): skipped after filesystem full",
                                    rem_idx + 1,
                                    rem_item.filename
                                ));
                                failed_media_items.push(rem_item.clone());
                            }
                            std::fs::remove_dir_all(&stage_dir).ok();
                            if saved.is_empty() {
                                return Err(pub_err);
                            }
                            break;
                        }
                        failed_items.push(format!(
                            "Item #{} ({}): publish error: {pub_err}",
                            idx + 1,
                            item.filename
                        ));
                        failed_media_items.push(item.clone());
                    }
                }
            }
            Ok(_) => {
                std::fs::remove_file(&staged_file).ok();
                failed_items.push(format!(
                    "Item #{} ({}): empty file produced",
                    idx + 1,
                    item.filename
                ));
                failed_media_items.push(item.clone());
            }
            Err(e) => {
                std::fs::remove_file(&staged_file).ok();
                if *cancel_rx.borrow() || *shutdown_rx.borrow() {
                    std::fs::remove_dir_all(&stage_dir).ok();
                    return Err(e);
                }
                if crate::storage_coord::is_disk_full_anyhow(&e) {
                    failed_items.push(format!(
                        "Item #{} ({}): disk full: {e}",
                        idx + 1,
                        item.filename
                    ));
                    failed_media_items.push(item.clone());
                    for (rem_idx, rem_item) in items.iter().enumerate().skip(idx + 1) {
                        failed_items.push(format!(
                            "Item #{} ({}): skipped after filesystem full",
                            rem_idx + 1,
                            rem_item.filename
                        ));
                        failed_media_items.push(rem_item.clone());
                    }
                    std::fs::remove_dir_all(&stage_dir).ok();
                    if saved.is_empty() {
                        return Err(e);
                    }
                    break;
                }
                failed_items.push(format!("Item #{} ({}): {e}", idx + 1, item.filename));
                failed_media_items.push(item.clone());
            }
        }
    }

    std::fs::remove_dir_all(&stage_dir).ok();
    Ok(BatchDownloadOutcome {
        files: saved,
        total_items: total,
        failed_items,
        failed_media_items,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc as StdArc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn test_compute_chunk_ranges_threshold_and_coverage() {
        // <= 50 MB stays single unsplit range
        let r_small = compute_chunk_ranges(CHUNKED_THRESHOLD_BYTES);
        assert_eq!(r_small, vec![(0, CHUNKED_THRESHOLD_BYTES - 1)]);

        // > 50 MB splits into multiple chunks covering every byte cleanly
        let size_60m = 60 * 1024 * 1024;
        let r_60 = compute_chunk_ranges(size_60m);
        assert!(r_60.len() >= 7);
        assert_eq!(r_60.first().unwrap().0, 0);
        assert_eq!(r_60.last().unwrap().1, size_60m - 1);
        for w in r_60.windows(2) {
            assert_eq!(w[0].1 + 1, w[1].0);
        }

        // Large 2.5 GB video caps chunk count cleanly without explosion
        let size_2_5g = 2_560 * 1024 * 1024;
        let r_big = compute_chunk_ranges(size_2_5g);
        assert!(r_big.len() <= (MAX_CHUNKS_PER_FILE as usize) + 1);
        assert_eq!(r_big.first().unwrap().0, 0);
        assert_eq!(r_big.last().unwrap().1, size_2_5g - 1);
    }

    #[test]
    fn test_parse_content_range_strict_and_total() {
        let cr = parse_content_range_strict("bytes 0-0/104857600").unwrap();
        assert_eq!((cr.start, cr.end, cr.total), (0, 0, 104_857_600));
        assert_eq!(parse_content_range_total("bytes 100-199/500"), Some(500));
        assert_eq!(parse_content_range_total("bytes 0-0/*"), None);
        assert!(parse_content_range_strict("bytes 200-100/500").is_none()); // inverted
        assert!(parse_content_range_strict("bytes 0-500/500").is_none()); // end >= total
        assert!(parse_content_range_strict("items 0-1/10").is_none()); // wrong unit
        assert!(parse_content_range_strict("invalid").is_none());
    }

    async fn spawn_range_test_server(payload: StdArc<Vec<u8>>, honor_ranges: bool) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let data = payload.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let Ok(n) = socket.read(&mut buf).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let range_hdr = req.lines().find_map(|line| {
                        let lower = line.to_ascii_lowercase();
                        lower
                            .strip_prefix("range:")
                            .map(|_| line.split_once(':').unwrap().1.trim().to_string())
                    });

                    if honor_ranges {
                        if let Some(r) = range_hdr {
                            if let Some(spec) = r.strip_prefix("bytes=") {
                                if let Some((s, e)) = spec.split_once('-') {
                                    let start: usize = s.parse().unwrap_or(0);
                                    let end: usize = e
                                        .parse::<usize>()
                                        .unwrap_or(data.len() - 1)
                                        .min(data.len() - 1);
                                    if start <= end && start < data.len() {
                                        let slice = &data[start..=end];
                                        let hdr = format!(
                                            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n",
                                            start,
                                            end,
                                            data.len(),
                                            slice.len()
                                        );
                                        let _ = socket.write_all(hdr.as_bytes()).await;
                                        let _ = socket.write_all(slice).await;
                                        return;
                                    }
                                }
                            }
                        }
                    }

                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        data.len()
                    );
                    let _ = socket.write_all(hdr.as_bytes()).await;
                    let _ = socket.write_all(&data).await;
                });
            }
        });

        format!("http://127.0.0.1:{}/media.mp4", addr.port())
    }

    #[tokio::test]
    async fn test_chunked_download_and_merge_integrity() {
        // Deterministic ~2.1 MB payload with a threshold of 512 KB -> exercises multi-chunk parallel workers + sequential merge!
        let payload_len = 2 * 1024 * 1024 + 13_579;
        let payload: Vec<u8> = (0..payload_len)
            .map(|i| ((i * 31 + 7) % 251) as u8)
            .collect();
        let payload_arc = StdArc::new(payload.clone());
        let url = spawn_range_test_server(payload_arc, true).await;

        let tmp =
            std::env::temp_dir().join(format!("protube_chunk_test_{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&tmp).unwrap();
        let dest = tmp.join("video.mp4");

        let spec = StreamTrackSpec {
            label: "Video Track".into(),
            url,
            headers: vec![],
            known_size: Some(payload_len as u64),
            ext: "mp4".into(),
            video_codec: Some("avc1".into()),
            audio_codec: None,
            dest_file: dest.clone(),
        };

        let (_ctx, cancel_rx) = watch::channel(false);
        let (_stx, shutdown_rx) = watch::channel(false);

        let outcomes = download_tracks_with_threshold_and_progress(
            vec![spec],
            &tmp,
            "Video Chunked".into(),
            cancel_rx,
            shutdown_rx,
            512 * 1024,
            true,
            |_| {},
        )
        .await
        .unwrap();

        assert_eq!(outcomes.len(), 1);
        assert!(outcomes[0].used_chunked);
        assert!(outcomes[0].chunk_count > 1);
        assert_eq!(outcomes[0].bytes_written, payload_len as u64);

        let on_disk = std::fs::read(&dest).unwrap();
        assert_eq!(on_disk, payload);

        std::fs::remove_dir_all(&tmp).ok();
    }

    #[tokio::test]
    async fn test_parallel_split_video_and_audio_chunked_download() {
        let video_len = 2 * 1024 * 1024 + 4_096;
        let audio_len = 384 * 1024 + 512;
        let video_payload: Vec<u8> = (0..video_len).map(|i| ((i * 17 + 3) % 251) as u8).collect();
        let audio_payload: Vec<u8> = (0..audio_len).map(|i| ((i * 13 + 9) % 241) as u8).collect();

        let video_url = spawn_range_test_server(StdArc::new(video_payload.clone()), true).await;
        let audio_url = spawn_range_test_server(StdArc::new(audio_payload.clone()), true).await;

        let tmp =
            std::env::temp_dir().join(format!("protube_split_test_{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&tmp).unwrap();
        let v_dest = tmp.join("video_track.mp4");
        let a_dest = tmp.join("audio_track.m4a");

        let specs = vec![
            StreamTrackSpec {
                label: "Video Track".into(),
                url: video_url,
                headers: vec![],
                known_size: Some(video_len as u64),
                ext: "mp4".into(),
                video_codec: Some("avc1".into()),
                audio_codec: None,
                dest_file: v_dest.clone(),
            },
            StreamTrackSpec {
                label: "Audio Track".into(),
                url: audio_url,
                headers: vec![],
                known_size: Some(audio_len as u64),
                ext: "m4a".into(),
                video_codec: None,
                audio_codec: Some("mp4a.40.2".into()),
                dest_file: a_dest.clone(),
            },
        ];

        let (_ctx, cancel_rx) = watch::channel(false);
        let (_stx, shutdown_rx) = watch::channel(false);

        let outcomes = download_tracks_with_threshold_and_progress(
            specs,
            &tmp,
            "Video+Audio Chunked".into(),
            cancel_rx,
            shutdown_rx,
            512 * 1024,
            true,
            |_| {},
        )
        .await
        .unwrap();

        assert_eq!(outcomes.len(), 2);
        // Video (> 512 KB threshold) used chunked format + merge; Audio (< 512 KB) used single stream
        assert!(outcomes[0].used_chunked);
        assert!(outcomes[0].chunk_count > 1);
        assert!(!outcomes[1].used_chunked);
        assert_eq!(std::fs::read(&v_dest).unwrap(), video_payload);
        assert_eq!(std::fs::read(&a_dest).unwrap(), audio_payload);

        std::fs::remove_dir_all(&tmp).ok();
    }

    #[tokio::test]
    async fn test_non_range_server_falls_back_to_single_stream() {
        let payload: Vec<u8> = (0..1_200_000).map(|i| (i % 239) as u8).collect();
        let url = spawn_range_test_server(StdArc::new(payload.clone()), false).await;

        let tmp =
            std::env::temp_dir().join(format!("protube_stream_test_{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&tmp).unwrap();
        let dest = tmp.join("video.mp4");

        let spec = StreamTrackSpec {
            label: "Video Track".into(),
            url,
            headers: vec![],
            known_size: Some(payload.len() as u64),
            ext: "mp4".into(),
            video_codec: None,
            audio_codec: None,
            dest_file: dest.clone(),
        };

        let (_ctx, cancel_rx) = watch::channel(false);
        let (_stx, shutdown_rx) = watch::channel(false);

        let outcomes = download_tracks_with_threshold_and_progress(
            vec![spec],
            &tmp,
            "Direct Stream".into(),
            cancel_rx,
            shutdown_rx,
            256 * 1024,
            true,
            |_| {},
        )
        .await
        .unwrap();

        assert_eq!(outcomes.len(), 1);
        assert!(!outcomes[0].used_chunked);
        assert_eq!(outcomes[0].chunk_count, 1);
        assert_eq!(std::fs::read(&dest).unwrap(), payload);

        std::fs::remove_dir_all(&tmp).ok();
    }

    #[tokio::test]
    async fn test_partial_social_post_reports_missing_items() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    if req.contains("/missing") {
                        let _ = sock
                            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .await;
                    } else {
                        let _ = sock
                            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello")
                            .await;
                    }
                });
            }
        });

        let tmp =
            std::env::temp_dir().join(format!("protube_social_p_{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&tmp).unwrap();
        let items = vec![
            SocialMediaItem {
                index: 1,
                kind: "photo".into(),
                url: format!("http://127.0.0.1:{port}/ok1"),
                filename: "slide_1.jpg".into(),
                thumbnail: None,
                estimated_bytes: None,
                http_headers: Vec::new(),
            },
            SocialMediaItem {
                index: 2,
                kind: "video".into(),
                url: format!("http://127.0.0.1:{port}/missing"),
                filename: "slide_2.mp4".into(),
                thumbnail: None,
                estimated_bytes: None,
                http_headers: Vec::new(),
            },
            SocialMediaItem {
                index: 3,
                kind: "photo".into(),
                url: format!("http://127.0.0.1:{port}/ok3"),
                filename: "slide_3.jpg".into(),
                thumbnail: None,
                estimated_bytes: None,
                http_headers: Vec::new(),
            },
        ];

        let (_c_tx, c_rx) = watch::channel(false);
        let (_s_tx, s_rx) = watch::channel(false);
        let out = download_direct_social_items_with_options(&items, &tmp, c_rx, s_rx, true, |_| {})
            .await
            .unwrap();

        assert_eq!(out.total_items, 3);
        assert_eq!(out.files.len(), 2);
        assert_eq!(out.failed_items.len(), 1);
        assert!(out.failed_items[0].contains("Item #2 (slide_2.mp4)"));

        std::fs::remove_dir_all(&tmp).ok();
    }

    async fn spawn_custom_chunk_server(mode: &'static str, payload: StdArc<Vec<u8>>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let req_count = StdArc::new(AtomicUsize::new(0));

        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let data = payload.clone();
                let count = req_count.fetch_add(1, Ordering::Relaxed);
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let range_hdr = req.lines().find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("range:")
                            .map(|_| l.split_once(':').unwrap().1.trim().to_string())
                    });

                    // Always reply validly to the 0-0 probe unless mode says otherwise
                    if range_hdr.as_deref() == Some("bytes=0-0") {
                        let resp = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-0/{}\r\nETag: \"v1\"\r\nContent-Length: 1\r\nConnection: close\r\n\r\n",
                            data.len()
                        );
                        let _ = socket.write_all(resp.as_bytes()).await;
                        let _ = socket.write_all(&data[..1]).await;
                        return;
                    }

                    let Some(r) = range_hdr else {
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            data.len()
                        );
                        let _ = socket.write_all(resp.as_bytes()).await;
                        let _ = socket.write_all(&data).await;
                        return;
                    };

                    let (s_s, e_s) = r.strip_prefix("bytes=").unwrap().split_once('-').unwrap();
                    let start: usize = s_s.parse().unwrap();
                    let end: usize = e_s.parse().unwrap();
                    let expected_slice = &data[start..=end];

                    match mode {
                        "wrong_offset" => {
                            let resp = format!(
                                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {}-{}/{}\r\nETag: \"v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                start + 1, end + 1, data.len(), expected_slice.len()
                            );
                            let _ = socket.write_all(resp.as_bytes()).await;
                            let _ = socket.write_all(expected_slice).await;
                        }
                        "etag_changed" => {
                            let tag = if count <= 1 {
                                "\"v1\""
                            } else {
                                "\"v2-mutated\""
                            };
                            let resp = format!(
                                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{}\r\nETag: {tag}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                data.len(), expected_slice.len()
                            );
                            let _ = socket.write_all(resp.as_bytes()).await;
                            let _ = socket.write_all(expected_slice).await;
                        }
                        "malformed_cr" => {
                            let resp = format!(
                                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes bad-header\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                expected_slice.len()
                            );
                            let _ = socket.write_all(resp.as_bytes()).await;
                            let _ = socket.write_all(expected_slice).await;
                        }
                        "short_body" => {
                            let resp = format!(
                                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{}\r\nETag: \"v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                data.len(), expected_slice.len()
                            );
                            let _ = socket.write_all(resp.as_bytes()).await;
                            let _ = socket
                                .write_all(&expected_slice[..expected_slice.len() / 2])
                                .await;
                        }
                        "oversized_body" => {
                            // No Content-Length, sends extra trailing bytes beyond promised Content-Range!
                            let resp = format!(
                                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{}\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n",
                                data.len()
                            );
                            let _ = socket.write_all(resp.as_bytes()).await;
                            let _ = socket.write_all(expected_slice).await;
                            let _ = socket.write_all(b"EXTRA_CORRUPTION_BYTES").await;
                        }
                        "range_ignored_200" => {
                            let resp = format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                data.len()
                            );
                            let _ = socket.write_all(resp.as_bytes()).await;
                            let _ = socket.write_all(&data).await;
                        }
                        _ => {}
                    }
                });
            }
        });

        format!("http://127.0.0.1:{}/media.bin", addr.port())
    }

    #[tokio::test]
    async fn test_chunked_rejects_corrupted_ranges_etags_and_lengths() {
        let payload = StdArc::new(vec![0x5Au8; 600 * 1024]);
        let threshold = 200 * 1024;

        for mode in [
            "wrong_offset",
            "etag_changed",
            "malformed_cr",
            "short_body",
            "oversized_body",
        ] {
            let url = spawn_custom_chunk_server(mode, payload.clone()).await;
            let tmp = std::env::temp_dir().join(format!(
                "protube_badchunk_{mode}_{}",
                Uuid::new_v4().simple()
            ));
            std::fs::create_dir_all(&tmp).unwrap();
            let dest = tmp.join("out.bin");

            let spec = StreamTrackSpec {
                label: "Track".into(),
                url,
                headers: vec![],
                known_size: Some(payload.len() as u64),
                ext: "bin".into(),
                video_codec: None,
                audio_codec: None,
                dest_file: dest.clone(),
            };
            let (_ctx, c_rx) = watch::channel(false);
            let (_stx, s_rx) = watch::channel(false);

            let res = download_tracks_with_threshold_and_progress(
                vec![spec],
                &tmp,
                "Test".into(),
                c_rx,
                s_rx,
                threshold,
                true,
                |_| {},
            )
            .await;

            assert!(
                res.is_err(),
                "mode '{mode}' must reject corrupted chunk response"
            );
            assert!(
                !dest.exists(),
                "corrupted output must NEVER be published to final path for mode '{mode}'"
            );
            std::fs::remove_dir_all(&tmp).ok();
        }
    }

    #[tokio::test]
    async fn test_chunked_falls_back_cleanly_when_server_ignores_range_with_200() {
        let payload: Vec<u8> = (0..600 * 1024).map(|i| (i % 199) as u8).collect();
        let url =
            spawn_custom_chunk_server("range_ignored_200", StdArc::new(payload.clone())).await;
        let tmp =
            std::env::temp_dir().join(format!("protube_200fallback_{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&tmp).unwrap();
        let dest = tmp.join("out.bin");

        let spec = StreamTrackSpec {
            label: "Track".into(),
            url,
            headers: vec![],
            known_size: Some(payload.len() as u64),
            ext: "bin".into(),
            video_codec: None,
            audio_codec: None,
            dest_file: dest.clone(),
        };
        let (_ctx, c_rx) = watch::channel(false);
        let (_stx, s_rx) = watch::channel(false);

        let outcomes = download_tracks_with_threshold_and_progress(
            vec![spec],
            &tmp,
            "Test".into(),
            c_rx,
            s_rx,
            200 * 1024,
            true,
            |_| {},
        )
        .await
        .unwrap();

        assert_eq!(outcomes.len(), 1);
        assert!(!outcomes[0].used_chunked);
        assert_eq!(std::fs::read(&dest).unwrap(), payload);
        std::fs::remove_dir_all(&tmp).ok();
    }
}
