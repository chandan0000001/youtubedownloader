use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ETAG, LAST_MODIFIED};
use reqwest::{redirect::Policy, Client};
use tokio::sync::{watch, Mutex};
use url::Url;

use crate::ytdlp::YtDlpProgress;

/// Videos/files larger than 24 MiB use parallel chunked range download with zero-copy offset writes.
pub const CHUNKED_THRESHOLD_BYTES: u64 = 24 * 1024 * 1024;
pub(super) const DEFAULT_CHUNK_SIZE_BYTES: u64 = 4 * 1024 * 1024;
#[doc(hidden)]
pub const MAX_CHUNKS_PER_FILE: u64 = 96;
pub(super) const CHUNK_WORKERS: usize = 8;
pub(super) const MAX_CHUNK_RETRIES: usize = 3;
pub(super) const MAX_REDIRECTS: usize = 5;
pub(super) const STREAM_CHUNK_TIMEOUT: Duration = Duration::from_secs(45);
pub(super) const PROBE_TIMEOUT: Duration = Duration::from_secs(20);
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
pub(super) struct RangeIgnoredError;

impl std::fmt::Display for RangeIgnoredError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Upstream server ignored Range header and returned 200 OK")
    }
}

impl std::error::Error for RangeIgnoredError {}

#[derive(Debug, Clone, Default)]
pub(super) struct RepresentationValidator {
    strong_etag: Option<String>,
    pub(super) last_modified: Option<String>,
}

impl RepresentationValidator {
    pub(super) fn from_headers(headers: &HeaderMap) -> Self {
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

    pub(super) fn verify_and_update(&mut self, headers: &HeaderMap) -> Result<()> {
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
pub(super) struct ProbeInfo {
    pub(super) final_url: Url,
    pub(super) final_host: String,
    pub(super) addrs: Vec<std::net::SocketAddr>,
    pub(super) final_headers: HeaderMap,
    pub(super) total_bytes: Option<u64>,
    pub(super) supports_ranges: bool,
    pub(super) validator: RepresentationValidator,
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

pub(super) fn build_sanitized_headers(raw_headers: &[(String, String)]) -> HeaderMap {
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

pub(super) fn build_pinned_client(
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

pub(super) fn check_cancelled(
    cancel_rx: &watch::Receiver<bool>,
    shutdown_rx: &watch::Receiver<bool>,
) -> Result<()> {
    if *cancel_rx.borrow() || *shutdown_rx.borrow() {
        bail!("Cancelled by user");
    }
    Ok(())
}
