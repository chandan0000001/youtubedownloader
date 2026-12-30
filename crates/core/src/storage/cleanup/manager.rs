use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::path_guard::canonicalize_with_ancestors;
use crate::store::default_temp_dir;

use super::sweep::{available_disk_bytes, is_path_symlink_or_reparse, sanitize_job_id};

pub const INSTANCE_MARKER_FILE: &str = ".protube-instance.json";

pub fn default_retention_ttl() -> Duration {
    let secs = std::env::var("PROTUBE_TEMP_TTL_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(30 * 60)
        .clamp(60, 86_400);
    Duration::from_secs(secs)
}

pub fn default_post_delivery_ttl() -> Duration {
    let secs = std::env::var("PROTUBE_SERVED_TTL_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(5 * 60)
        .clamp(10, 86_400);
    Duration::from_secs(secs)
}

pub fn default_temp_max_bytes() -> u64 {
    std::env::var("PROTUBE_TEMP_MAX_BYTES")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(4 * 1024 * 1024 * 1024) // 4 GiB
}

pub fn default_min_free_disk_bytes() -> u64 {
    std::env::var("PROTUBE_MIN_FREE_DISK_BYTES")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(256 * 1024 * 1024) // 256 MiB reserve
}

pub fn default_unknown_size_reservation_bytes() -> u64 {
    std::env::var("PROTUBE_UNKNOWN_SIZE_RESERVATION_BYTES")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(256 * 1024 * 1024) // 256 MiB conservative estimate
}

/// Lifecycle state for a temporary download job and its staged deliverables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TempJobState {
    Queued,
    Downloading,
    Ready,
    Transferring,
    SuccessfullyServed,
    Failed,
    Cancelled,
    Expired,
    EligibleForEviction,
}

#[doc(hidden)]
#[derive(Debug, Serialize, Deserialize)]
pub struct InstanceMarker {
    pub app: String,
    pub schema: u32,
    pub instance_id: String,
    pub pid: u32,
}

#[derive(Debug, Clone)]
pub(super) struct TempEntry {
    pub(super) dir: PathBuf,
    pub(super) reserved_bytes: u64,
    pub(super) actual_bytes: u64,
    pub(super) total_bytes: u64,
    pub(super) active_transfers: usize,
    pub(super) last_accessed: Instant,
    pub(super) expires_at: Instant,
    pub(super) is_downloading: bool,
    pub(super) has_been_downloaded: bool,
    pub(super) state: TempJobState,
    pub(super) deferred_delete: bool,
    pub(super) deleting: bool,
    pub(super) last_delete_error: Option<String>,
}

impl TempEntry {
    pub(super) fn accounted_bytes(&self) -> u64 {
        if self.deleting {
            return 0;
        }
        self.reserved_bytes
            .max(self.actual_bytes)
            .max(self.total_bytes)
    }

    fn unwritten_reserved_bytes(&self) -> u64 {
        if self.deleting {
            return 0;
        }
        self.reserved_bytes
            .saturating_sub(self.actual_bytes.max(self.total_bytes))
    }
}

#[derive(Clone)]
pub struct CleanupManager {
    pub(super) instance_id: String,
    pub(super) temp_root: PathBuf,
    pub(super) temp_root_canon: PathBuf,
    pub(super) instances_root_canon: PathBuf,
    pub(super) instance_root_canon: PathBuf,
    pub(super) lock_path: PathBuf,
    pub(super) _instance_lock: Arc<Option<File>>,
    pub(super) entries: Arc<Mutex<HashMap<String, TempEntry>>>,
    pub(super) active_dirs: Arc<Mutex<HashSet<PathBuf>>>,
    pub(super) retention_ttl: Duration,
    pub(super) post_delivery_ttl: Duration,
    pub(super) max_bytes: u64,
    pub(super) min_free_disk_bytes: u64,
    pub(super) failed_deletes: Arc<AtomicUsize>,
    pub(super) deferred_deletes: Arc<AtomicUsize>,
}

/// Active client transfer guard tied to an HTTP response body stream.
pub struct TransferGuard {
    job_id: String,
    manager: CleanupManager,
    fully_served: Arc<AtomicBool>,
}

impl TransferGuard {
    /// Mark this transfer as having cleanly delivered a complete representation to EOF.
    /// HEAD requests, 416 responses, partial 206 slices, and interrupted streams must NOT call this.
    pub fn mark_fully_served(&self) {
        self.fully_served.store(true, Ordering::Release);
    }
}

impl Drop for TransferGuard {
    fn drop(&mut self) {
        let completed = self.fully_served.load(Ordering::Acquire);
        self.manager.release_transfer(&self.job_id, completed);
    }
}

impl CleanupManager {
    pub fn new(temp_root: Option<PathBuf>) -> Self {
        Self::with_storage_policy(
            temp_root,
            default_retention_ttl(),
            default_post_delivery_ttl(),
            default_temp_max_bytes(),
            default_min_free_disk_bytes(),
        )
    }

    pub fn with_limits(
        temp_root: Option<PathBuf>,
        retention_ttl: Duration,
        max_bytes: u64,
    ) -> Self {
        Self::with_storage_policy(temp_root, retention_ttl, retention_ttl, max_bytes, 0)
    }

    pub fn with_storage_policy(
        temp_root: Option<PathBuf>,
        retention_ttl: Duration,
        post_delivery_ttl: Duration,
        max_bytes: u64,
        min_free_disk_bytes: u64,
    ) -> Self {
        let root = temp_root.unwrap_or_else(default_temp_dir);
        std::fs::create_dir_all(&root).ok();
        let root_canon = canonicalize_with_ancestors(&root).unwrap_or_else(|_| root.clone());

        let instances_dir = root_canon.join("instances");
        if !is_path_symlink_or_reparse(&instances_dir) {
            std::fs::create_dir_all(&instances_dir).ok();
        }
        let instances_root_canon =
            canonicalize_with_ancestors(&instances_dir).unwrap_or(instances_dir);

        let instance_id = format!(
            "protube_inst_{}_{}",
            std::process::id(),
            &Uuid::new_v4().simple().to_string()[..8]
        );
        let instance_dir = instances_root_canon.join(&instance_id);
        std::fs::create_dir_all(&instance_dir).ok();
        let instance_root_canon =
            canonicalize_with_ancestors(&instance_dir).unwrap_or(instance_dir);

        let marker = InstanceMarker {
            app: "protube".to_string(),
            schema: 1,
            instance_id: instance_id.clone(),
            pid: std::process::id(),
        };
        if let Ok(json) = serde_json::to_vec(&marker) {
            let _ = std::fs::write(instance_root_canon.join(INSTANCE_MARKER_FILE), json);
        }

        let lock_path = instance_root_canon.join(".lock");
        let lock_file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&lock_path)
            .ok()
            .and_then(|f| match f.try_lock() {
                Ok(()) => Some(f),
                Err(_) => None,
            });

        Self {
            instance_id,
            temp_root: root,
            temp_root_canon: root_canon,
            instances_root_canon,
            instance_root_canon,
            lock_path,
            _instance_lock: Arc::new(lock_file),
            entries: Arc::new(Mutex::new(HashMap::new())),
            active_dirs: Arc::new(Mutex::new(HashSet::new())),
            retention_ttl,
            post_delivery_ttl,
            max_bytes,
            min_free_disk_bytes,
            failed_deletes: Arc::new(AtomicUsize::new(0)),
            deferred_deletes: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub fn instance_id(&self) -> &str {
        &self.instance_id
    }

    pub fn lock_path(&self) -> &Path {
        &self.lock_path
    }

    pub fn temp_root(&self) -> &Path {
        &self.temp_root
    }

    pub fn temp_root_canon(&self) -> &Path {
        &self.temp_root_canon
    }

    pub fn instance_root(&self) -> &Path {
        &self.instance_root_canon
    }

    /// Create an isolated owner-only staging directory for a `SaveToPc` download,
    /// placing it under `<approved_root>/.protube_tmp/instances/<instance_id>/job_<id>` when
    /// same-volume staging is enabled & writable (zero-copy rename + avoids small /tmp tmpfs),
    /// falling back to this instance's managed temp root otherwise.
    pub fn allocate_save_staging_dir(
        &self,
        approved_root: &Path,
        job_id: &str,
        prefer_dest_volume: bool,
    ) -> Result<PathBuf> {
        let safe_id = sanitize_job_id(job_id)?;
        if prefer_dest_volume {
            let staging_root = approved_root.join(".protube_tmp");
            crate::path_guard::ensure_private_staging_dir(&staging_root)?;
            if !is_path_symlink_or_reparse(&staging_root) {
                let candidate = staging_root
                    .join("instances")
                    .join(&self.instance_id)
                    .join(format!("job_{safe_id}"));
                if let Ok(canon) = crate::path_guard::ensure_private_staging_dir(&candidate) {
                    return Ok(canon);
                }
            }
        }
        let fallback = self.instance_root_canon.join(format!("save_job_{safe_id}"));
        crate::path_guard::ensure_private_staging_dir(&fallback)
    }

    pub fn max_bytes(&self) -> u64 {
        self.max_bytes
    }

    pub fn min_free_disk_bytes(&self) -> u64 {
        self.min_free_disk_bytes
    }

    pub fn failed_delete_count(&self) -> usize {
        self.failed_deletes.load(Ordering::Relaxed)
    }

    pub fn deferred_delete_count(&self) -> usize {
        self.deferred_deletes.load(Ordering::Relaxed)
    }

    pub fn job_state(&self, job_id: &str) -> Option<TempJobState> {
        self.entries
            .lock()
            .ok()
            .and_then(|g| g.get(job_id).map(|e| e.state))
    }

    /// Check headroom without inserting a reservation (backwards-compatible preflight check).
    pub fn ensure_capacity_for_new_job(&self) -> Result<()> {
        let entries = self.entries.lock().map_err(|e| anyhow::anyhow!("{e}"))?;
        self.check_budget_locked(&entries, 0, true)
    }

    /// Atomically reserve temporary storage capacity for `job_id` before job execution starts.
    /// Accounts for active, queued, completed, and intermediate reserved bytes plus free disk reserve.
    pub fn reserve_storage(&self, job_id: &str, estimated_bytes: u64) -> Result<()> {
        let safe_id = sanitize_job_id(job_id)?;
        let mut entries = self.entries.lock().map_err(|e| anyhow::anyhow!("{e}"))?;
        let previous = entries
            .get(job_id)
            .map(|e| e.accounted_bytes())
            .unwrap_or(0);
        let delta = estimated_bytes.saturating_sub(previous);
        self.check_budget_locked(&entries, delta, false)?;

        let now = Instant::now();
        if let Some(existing) = entries.get_mut(job_id) {
            existing.reserved_bytes = existing.reserved_bytes.max(estimated_bytes);
            existing.last_accessed = now;
            existing.expires_at = now + self.retention_ttl;
        } else {
            entries.insert(
                job_id.to_string(),
                TempEntry {
                    dir: self.instance_root_canon.join(format!("job_{safe_id}")),
                    reserved_bytes: estimated_bytes,
                    actual_bytes: 0,
                    total_bytes: 0,
                    active_transfers: 0,
                    last_accessed: now,
                    expires_at: now + self.retention_ttl,
                    is_downloading: false,
                    has_been_downloaded: false,
                    state: TempJobState::Queued,
                    deferred_delete: false,
                    deleting: false,
                    last_delete_error: None,
                },
            );
        }
        Ok(())
    }

    /// Update observed intermediate/final temporary bytes for an active job and enforce quota + free-space reserve.
    pub fn report_active_usage(&self, job_id: &str, observed_bytes: u64) -> Result<()> {
        let mut entries = self.entries.lock().map_err(|e| anyhow::anyhow!("{e}"))?;
        let previous_accounted = entries
            .get(job_id)
            .map(|e| e.accounted_bytes())
            .unwrap_or(0);
        if let Some(entry) = entries.get_mut(job_id) {
            entry.actual_bytes = observed_bytes;
            entry.total_bytes = entry.total_bytes.max(observed_bytes);
            entry.last_accessed = Instant::now();
        }
        let current_total: u64 = entries.values().map(TempEntry::accounted_bytes).sum();
        if self.max_bytes > 0 && current_total > self.max_bytes {
            // Roll back observation increment only in metadata isn't strictly needed; caller will abort job.
            bail!(
                "Temporary storage limit exceeded ({current_total} / {} bytes in use; active job grew past {} reserved bytes). Download stopped to protect host storage.",
                self.max_bytes,
                previous_accounted
            );
        }

        if self.min_free_disk_bytes > 0 {
            if let Some(avail) = available_disk_bytes(&self.instance_root_canon) {
                let unwritten_others: u64 = entries
                    .iter()
                    .filter(|(k, _)| k.as_str() != job_id)
                    .map(|(_, e)| e.unwritten_reserved_bytes())
                    .sum();
                if avail.saturating_sub(unwritten_others) < self.min_free_disk_bytes {
                    bail!(
                        "Host free disk space dropped below configured reserve ({} bytes available < {} bytes reserve). Aborting active temp download.",
                        avail,
                        self.min_free_disk_bytes
                    );
                }
            }
        }
        Ok(())
    }

    /// Release reserved temporary budget when a job is cancelled or fails before completion.
    pub fn release_reservation(&self, job_id: &str) {
        if let Ok(mut entries) = self.entries.lock() {
            if let Some(entry) = entries.get_mut(job_id) {
                entry.reserved_bytes = 0;
                entry.is_downloading = false;
                if matches!(
                    entry.state,
                    TempJobState::Queued | TempJobState::Downloading
                ) {
                    entry.state = TempJobState::Cancelled;
                }
                if entry.state == TempJobState::Cancelled && entry.actual_bytes == 0 {
                    entry.total_bytes = 0;
                }
            }
        }
    }

    pub fn mark_failed(&self, job_id: &str) {
        if let Ok(mut entries) = self.entries.lock() {
            if let Some(entry) = entries.get_mut(job_id) {
                entry.is_downloading = false;
                entry.reserved_bytes = 0;
                if entry.active_transfers == 0 && !entry.deleting {
                    entry.state = TempJobState::Failed;
                }
                if let Ok(mut active) = self.active_dirs.lock() {
                    active.remove(&entry.dir);
                }
            }
        }
    }

    pub fn mark_cancelled(&self, job_id: &str) {
        if let Ok(mut entries) = self.entries.lock() {
            if let Some(entry) = entries.get_mut(job_id) {
                entry.is_downloading = false;
                entry.reserved_bytes = 0;
                if entry.active_transfers == 0 && !entry.deleting {
                    entry.state = TempJobState::Cancelled;
                }
                if let Ok(mut active) = self.active_dirs.lock() {
                    active.remove(&entry.dir);
                }
            }
        }
    }

    pub(super) fn check_budget_locked(
        &self,
        entries: &HashMap<String, TempEntry>,
        additional_bytes: u64,
        inclusive_cap_check: bool,
    ) -> Result<()> {
        let used_and_reserved: u64 = entries.values().map(TempEntry::accounted_bytes).sum();
        if self.max_bytes > 0 {
            let projected = used_and_reserved.saturating_add(additional_bytes);
            let exceeded = if inclusive_cap_check && additional_bytes == 0 {
                projected >= self.max_bytes
            } else {
                projected > self.max_bytes
            };
            if exceeded {
                bail!(
                    "Phone-delivery temp storage cap reached ({used_and_reserved} bytes reserved/in use + {additional_bytes} requested > {} limit). Wait for existing results to finish downloading or expire before starting another Send-to-Phone job.",
                    self.max_bytes
                );
            }
        }

        if self.min_free_disk_bytes > 0 {
            if let Some(avail) = available_disk_bytes(&self.instance_root_canon) {
                let unwritten_reserved: u64 = entries
                    .values()
                    .map(TempEntry::unwritten_reserved_bytes)
                    .sum();
                let remaining_after = avail
                    .saturating_sub(unwritten_reserved)
                    .saturating_sub(additional_bytes);
                if remaining_after < self.min_free_disk_bytes {
                    bail!(
                        "Insufficient free disk space for temporary staging ({avail} bytes free, {unwritten_reserved} reserved by concurrent jobs, {additional_bytes} requested; minimum free reserve is {} bytes).",
                        self.min_free_disk_bytes
                    );
                }
            }
        }
        Ok(())
    }

    pub fn create_job_dir(&self, job_id: &str) -> Result<PathBuf> {
        let safe_id = sanitize_job_id(job_id)?;
        let dir = self.instance_root_canon.join(format!("job_{safe_id}"));
        if is_path_symlink_or_reparse(&dir) {
            bail!("Refusing symlinked job temporary directory");
        }
        std::fs::create_dir_all(&dir)?;
        if is_path_symlink_or_reparse(&dir) {
            bail!("Job temporary directory replaced with symlink");
        }
        let canon = canonicalize_with_ancestors(&dir)?;
        if !canon.starts_with(&self.instance_root_canon) {
            bail!("Temp dir escaped configured instance temp root");
        }

        let now = Instant::now();
        if let Ok(mut guard) = self.active_dirs.lock() {
            guard.insert(canon.clone());
        }
        if let Ok(mut entries) = self.entries.lock() {
            if let Some(existing) = entries.get_mut(job_id) {
                existing.dir = canon.clone();
                existing.is_downloading = true;
                existing.state = TempJobState::Downloading;
                existing.last_accessed = now;
                existing.expires_at = now + self.retention_ttl;
                existing.deleting = false;
                existing.deferred_delete = false;
            } else {
                entries.insert(
                    job_id.to_string(),
                    TempEntry {
                        dir: canon.clone(),
                        reserved_bytes: 0,
                        actual_bytes: 0,
                        total_bytes: 0,
                        active_transfers: 0,
                        last_accessed: now,
                        expires_at: now + self.retention_ttl,
                        is_downloading: true,
                        has_been_downloaded: false,
                        state: TempJobState::Downloading,
                        deferred_delete: false,
                        deleting: false,
                        last_delete_error: None,
                    },
                );
            }
        }
        Ok(canon)
    }

    pub fn mark_download_ready(&self, job_id: &str, total_bytes: u64) {
        let now = Instant::now();
        if let Ok(mut entries) = self.entries.lock() {
            if let Some(entry) = entries.get_mut(job_id) {
                entry.is_downloading = false;
                entry.has_been_downloaded = false;
                entry.reserved_bytes = 0;
                entry.actual_bytes = total_bytes;
                entry.total_bytes = total_bytes;
                entry.last_accessed = now;
                entry.expires_at = now + self.retention_ttl;
                if entry.active_transfers == 0 && !entry.deleting {
                    entry.state = TempJobState::Ready;
                }
                if let Ok(mut active) = self.active_dirs.lock() {
                    active.remove(&entry.dir);
                }
            }
        }
    }

    /// Atomically acquire a transfer reference for `job_id` so cleanup cannot remove the directory
    /// while a client is actively streaming or resuming it.
    pub fn acquire_transfer(&self, job_id: &str, expected_file: &Path) -> Result<TransferGuard> {
        if is_path_symlink_or_reparse(expected_file) {
            bail!("Refusing to serve symlinked temporary file");
        }
        let file_canon = canonicalize_with_ancestors(expected_file)?;
        if !file_canon.starts_with(&self.temp_root_canon) {
            bail!("Refusing to serve file outside ProTube temporary root");
        }

        let mut entries = self.entries.lock().map_err(|e| anyhow::anyhow!("{e}"))?;
        let now = Instant::now();
        if let Some(entry) = entries.get_mut(job_id) {
            if entry.deleting || entry.deferred_delete {
                bail!("Temporary file is being cleaned up");
            }
            if !file_canon.exists() {
                bail!("Temporary file no longer exists");
            }
            entry.active_transfers += 1;
            entry.state = TempJobState::Transferring;
            entry.last_accessed = now;
            entry.expires_at = now + self.retention_ttl;
        } else {
            if !file_canon.exists() {
                bail!("Temporary file no longer exists");
            }
            let dir = file_canon
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| self.instance_root_canon.clone());
            let size = file_canon.metadata().map(|m| m.len()).unwrap_or(0);
            entries.insert(
                job_id.to_string(),
                TempEntry {
                    dir,
                    reserved_bytes: 0,
                    actual_bytes: size,
                    total_bytes: size,
                    active_transfers: 1,
                    last_accessed: now,
                    expires_at: now + self.retention_ttl,
                    is_downloading: false,
                    has_been_downloaded: false,
                    state: TempJobState::Transferring,
                    deferred_delete: false,
                    deleting: false,
                    last_delete_error: None,
                },
            );
        }

        Ok(TransferGuard {
            job_id: job_id.to_string(),
            manager: self.clone(),
            fully_served: Arc::new(AtomicBool::new(false)),
        })
    }

    pub fn refresh_transfer_activity(&self, job_id: &str) {
        let now = Instant::now();
        if let Ok(mut entries) = self.entries.lock() {
            if let Some(entry) = entries.get_mut(job_id) {
                entry.last_accessed = now;
                entry.expires_at = now + self.retention_ttl;
            }
        }
    }

    fn release_transfer(&self, job_id: &str, completed_fully: bool) {
        let now = Instant::now();
        let deferred_target: Option<PathBuf> = {
            let Ok(mut entries) = self.entries.lock() else {
                return;
            };
            let Some(entry) = entries.get_mut(job_id) else {
                return;
            };

            entry.active_transfers = entry.active_transfers.saturating_sub(1);
            entry.last_accessed = now;

            if completed_fully {
                entry.has_been_downloaded = true;
            }

            if entry.active_transfers == 0 && entry.deferred_delete && !entry.deleting {
                entry.deleting = true;
                entry.deferred_delete = false;
                Some(entry.dir.clone())
            } else if entry.active_transfers == 0 {
                if entry.has_been_downloaded {
                    entry.state = TempJobState::SuccessfullyServed;
                    entry.expires_at = now + self.post_delivery_ttl.min(self.retention_ttl);
                } else if !entry.is_downloading {
                    // Partial or interrupted transfer retains Ready status and full resume TTL.
                    entry.state = TempJobState::Ready;
                    entry.expires_at = now + self.retention_ttl;
                }
                None
            } else {
                entry.expires_at = now + self.retention_ttl;
                None
            }
        };

        if let Some(dir) = deferred_target {
            self.execute_coordinated_delete(vec![(job_id.to_string(), dir)]);
        }
    }
}
