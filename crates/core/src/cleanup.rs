use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::path_guard::{canonicalize_with_ancestors, is_symlink_or_reparse};
use crate::store::default_temp_dir;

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

#[derive(Debug, Serialize, Deserialize)]
struct InstanceMarker {
    app: String,
    schema: u32,
    instance_id: String,
    pid: u32,
}

#[derive(Debug, Clone)]
struct TempEntry {
    dir: PathBuf,
    reserved_bytes: u64,
    actual_bytes: u64,
    total_bytes: u64,
    active_transfers: usize,
    last_accessed: Instant,
    expires_at: Instant,
    is_downloading: bool,
    has_been_downloaded: bool,
    state: TempJobState,
    deferred_delete: bool,
    deleting: bool,
    last_delete_error: Option<String>,
}

impl TempEntry {
    fn accounted_bytes(&self) -> u64 {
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
    instance_id: String,
    temp_root: PathBuf,
    temp_root_canon: PathBuf,
    instances_root_canon: PathBuf,
    instance_root_canon: PathBuf,
    lock_path: PathBuf,
    _instance_lock: Arc<Option<File>>,
    entries: Arc<Mutex<HashMap<String, TempEntry>>>,
    active_dirs: Arc<Mutex<HashSet<PathBuf>>>,
    retention_ttl: Duration,
    post_delivery_ttl: Duration,
    max_bytes: u64,
    min_free_disk_bytes: u64,
    failed_deletes: Arc<AtomicUsize>,
    deferred_deletes: Arc<AtomicUsize>,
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

    fn check_budget_locked(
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

    /// Delete (or defer deletion of) all temporary state associated with `job_id`.
    /// Never removes a directory while an active transfer holds a guard on it.
    pub fn remove_job_now(&self, job_id: &str) {
        let to_delete: Option<(String, PathBuf)> = {
            let Ok(mut entries) = self.entries.lock() else {
                return;
            };
            let Some(entry) = entries.get_mut(job_id) else {
                return;
            };
            if entry.active_transfers > 0 {
                entry.deferred_delete = true;
                entry.is_downloading = false;
                self.deferred_deletes.fetch_add(1, Ordering::Relaxed);
                return;
            }
            if entry.deleting {
                return;
            }
            entry.deleting = true;
            entry.is_downloading = false;
            Some((job_id.to_string(), entry.dir.clone()))
        };

        if let Some(item) = to_delete {
            self.execute_coordinated_delete(vec![item]);
        }
    }

    pub fn remove_dir_now(&self, dir: &Path) {
        let mut to_delete: Vec<(String, PathBuf)> = Vec::new();
        let mut tracked_match = false;
        let dir_canon = canonicalize_with_ancestors(dir).unwrap_or_else(|_| dir.to_path_buf());

        if let Ok(mut entries) = self.entries.lock() {
            for (job_id, entry) in entries.iter_mut() {
                if entry.dir == dir || entry.dir == dir_canon {
                    tracked_match = true;
                    if entry.active_transfers > 0 {
                        entry.deferred_delete = true;
                        entry.is_downloading = false;
                        self.deferred_deletes.fetch_add(1, Ordering::Relaxed);
                    } else if !entry.deleting {
                        entry.deleting = true;
                        entry.is_downloading = false;
                        to_delete.push((job_id.clone(), entry.dir.clone()));
                    }
                }
            }
        }

        if !to_delete.is_empty() {
            self.execute_coordinated_delete(to_delete);
        } else if !tracked_match {
            if let Err(err) = self.safe_remove_dir(&dir_canon) {
                tracing::warn!(
                    "Failed un-tracked temp dir removal {:?}: {}",
                    dir_canon,
                    err
                );
                self.failed_deletes.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    fn execute_coordinated_delete(&self, targets: Vec<(String, PathBuf)>) {
        for (job_id, dir) in targets {
            let res = self.safe_remove_dir(&dir);
            if let Ok(mut entries) = self.entries.lock() {
                match res {
                    Ok(()) => {
                        entries.remove(&job_id);
                    }
                    Err(err) => {
                        self.failed_deletes.fetch_add(1, Ordering::Relaxed);
                        if let Some(entry) = entries.get_mut(&job_id) {
                            entry.deleting = false;
                            entry.last_delete_error = Some(err.to_string());
                        }
                    }
                }
            }
        }
    }

    fn safe_remove_dir(&self, dir: &Path) -> Result<()> {
        if is_path_symlink_or_reparse(dir) {
            tracing::warn!("Blocked symlink/junction temp cleanup target: {:?}", dir);
            bail!("Refusing to remove symlink or reparse directory");
        }
        let canon = canonicalize_with_ancestors(dir)?;
        if !canon.starts_with(&self.temp_root_canon)
            || canon == self.temp_root_canon
            || canon == self.instances_root_canon
            || canon == self.instance_root_canon
        {
            tracing::warn!("Blocked unsafe temp cleanup outside root: {:?}", dir);
            bail!("Refusing unsafe temp cleanup outside managed instance root");
        }
        if let Ok(mut active) = self.active_dirs.lock() {
            active.remove(&canon);
        }
        if canon.exists() {
            std::fs::remove_dir_all(&canon)?;
        }
        Ok(())
    }

    fn is_lock_held(dir: &Path) -> bool {
        let lock_path = dir.join(".lock");
        if !lock_path.exists() || is_path_symlink_or_reparse(&lock_path) {
            return true; // conservatively treat absent or symlinked lock as not safely cleanable
        }
        let Ok(file) = OpenOptions::new().read(true).write(true).open(&lock_path) else {
            return true; // treat unreadable lock conservatively as in-use
        };
        match file.try_lock() {
            Ok(()) => {
                drop(file);
                false
            }
            Err(_) => true,
        }
    }

    fn is_verified_managed_instance(&self, dir: &Path) -> bool {
        let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
            return false;
        };
        if !is_valid_instance_dir_name(name) {
            return false;
        }
        let marker_path = dir.join(INSTANCE_MARKER_FILE);
        if !marker_path.is_file() || is_path_symlink_or_reparse(&marker_path) {
            return false;
        }
        let Ok(raw) = std::fs::read(&marker_path) else {
            return false;
        };
        if raw.len() > 4096 {
            return false;
        }
        let Ok(marker) = serde_json::from_slice::<InstanceMarker>(&raw) else {
            return false;
        };
        marker.app == "protube" && marker.schema == 1 && marker.instance_id == name
    }

    /// Startup sweep strictly limited to verified ProTube managed instance directories (and legacy
    /// `proc_<pid>_<hex>` directories carrying a free `.lock`). Unknown, un-marked, symlinked, or
    /// marker-corrupted directories are always preserved conservatively.
    pub fn sweep_abandoned_on_startup(&self) {
        if !is_path_symlink_or_reparse(&self.instances_root_canon) {
            if let Ok(entries) = std::fs::read_dir(&self.instances_root_canon) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if is_path_symlink_or_reparse(&path) || !path.is_dir() {
                        continue;
                    }
                    let Ok(canon) = canonicalize_with_ancestors(&path) else {
                        continue;
                    };
                    if canon == self.instance_root_canon {
                        continue;
                    }
                    if !self.is_verified_managed_instance(&canon) {
                        tracing::debug!(
                            "Preserving unverified directory in instances root: {:?}",
                            canon
                        );
                        continue;
                    }
                    if Self::is_lock_held(&canon) {
                        continue;
                    }
                    if let Err(err) = self.safe_remove_dir(&canon) {
                        tracing::warn!("Failed cleaning abandoned instance {:?}: {}", canon, err);
                    }
                }
            }
        }

        // Legacy `proc_<pid>_<8hex>` cleanup directly inside `temp_root_canon`, only with free `.lock`.
        if let Ok(entries) = std::fs::read_dir(&self.temp_root_canon) {
            for entry in entries.flatten() {
                let path = entry.path();
                if is_path_symlink_or_reparse(&path) || !path.is_dir() {
                    continue;
                }
                let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if !is_legacy_instance_dir_name(name) {
                    continue;
                }
                let Ok(canon) = canonicalize_with_ancestors(&path) else {
                    continue;
                };
                if canon == self.instances_root_canon || canon == self.instance_root_canon {
                    continue;
                }
                if Self::is_lock_held(&canon) {
                    continue;
                }
                if let Err(err) = self.safe_remove_dir(&canon) {
                    tracing::warn!("Failed cleaning legacy instance {:?}: {}", canon, err);
                }
            }
        }
    }

    /// Run lifecycle-aware cleanup for this process's isolated temp subfolder:
    /// 1. Never deletes entries with active transfers or active downloads.
    /// 2. Purges expired inactive entries and deferred deletes that finished releasing.
    /// 3. Enforces `max_bytes` storage cap across already-delivered (`SuccessfullyServed`)
    ///    inactive entries only (never evicts finished undownloaded or partial-resume entries).
    /// 4. Purges orphaned directories strictly within this process's own `job_*` subfolder space.
    pub fn sweep_lifecycle(&self) {
        let now = Instant::now();
        let mut to_delete: Vec<(String, PathBuf)> = Vec::new();

        if let Ok(mut entries) = self.entries.lock() {
            let expired_ids: Vec<String> = entries
                .iter()
                .filter(|(_, e)| {
                    !e.deleting
                        && !e.is_downloading
                        && e.active_transfers == 0
                        && (e.deferred_delete
                            || now >= e.expires_at
                            || matches!(
                                e.state,
                                TempJobState::Expired | TempJobState::EligibleForEviction
                            ))
                })
                .map(|(k, _)| k.clone())
                .collect();

            for id in expired_ids {
                if let Some(e) = entries.get_mut(&id) {
                    e.state = TempJobState::Expired;
                    e.deleting = true;
                    to_delete.push((id, e.dir.clone()));
                }
            }

            // Enforce total temp storage budget across entries that have been completely served.
            let mut total_bytes: u64 = entries.values().map(TempEntry::accounted_bytes).sum();
            if self.max_bytes > 0 && total_bytes > self.max_bytes {
                let mut evictable: Vec<(String, Instant, u64)> = entries
                    .iter()
                    .filter(|(_, e)| {
                        !e.deleting
                            && !e.is_downloading
                            && e.active_transfers == 0
                            && e.has_been_downloaded
                            && e.state == TempJobState::SuccessfullyServed
                    })
                    .map(|(k, e)| (k.clone(), e.last_accessed, e.accounted_bytes()))
                    .collect();
                evictable.sort_by_key(|(_, ts, _)| *ts);

                for (id, _, sz) in evictable {
                    if total_bytes <= self.max_bytes {
                        break;
                    }
                    if let Some(e) = entries.get_mut(&id) {
                        e.state = TempJobState::EligibleForEviction;
                        e.deleting = true;
                        total_bytes = total_bytes.saturating_sub(sz);
                        to_delete.push((id, e.dir.clone()));
                    }
                }
            }
        }

        if !to_delete.is_empty() {
            self.execute_coordinated_delete(to_delete);
        }

        self.sweep_untracked_disk_dirs();
    }

    fn sweep_untracked_disk_dirs(&self) {
        let Ok(disk_entries) = std::fs::read_dir(&self.instance_root_canon) else {
            return;
        };
        let tracked_dirs: HashSet<PathBuf> = self
            .entries
            .lock()
            .map(|g| g.values().map(|e| e.dir.clone()).collect())
            .unwrap_or_default();
        let active_dirs: HashSet<PathBuf> = self
            .active_dirs
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        let sys_now = SystemTime::now();

        for entry in disk_entries.flatten() {
            let path = entry.path();
            if is_path_symlink_or_reparse(&path) || !path.is_dir() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !name.starts_with("job_") {
                continue;
            }
            let Ok(canon) = canonicalize_with_ancestors(&path) else {
                continue;
            };
            if tracked_dirs.contains(&canon) || active_dirs.contains(&canon) {
                continue;
            }
            if let Ok(meta) = entry.metadata() {
                if let Ok(modified) = meta.modified() {
                    if let Ok(age) = sys_now.duration_since(modified) {
                        if age >= self.retention_ttl {
                            let _ = self.safe_remove_dir(&canon);
                        }
                    }
                }
            }
        }
    }

    pub fn active_transfer_count(&self, job_id: &str) -> usize {
        self.entries
            .lock()
            .ok()
            .and_then(|g| g.get(job_id).map(|e| e.active_transfers))
            .unwrap_or(0)
    }
}

fn sanitize_job_id(job_id: &str) -> Result<String> {
    let safe_id: String = job_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if safe_id.is_empty() {
        bail!("Invalid job id");
    }
    Ok(safe_id)
}

fn is_valid_instance_dir_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("protube_inst_") else {
        return false;
    };
    let Some((pid_str, hex_str)) = rest.split_once('_') else {
        return false;
    };
    !pid_str.is_empty()
        && pid_str.bytes().all(|b| b.is_ascii_digit())
        && hex_str.len() == 8
        && hex_str.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_legacy_instance_dir_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("proc_") else {
        return false;
    };
    let Some((pid_str, hex_str)) = rest.split_once('_') else {
        return false;
    };
    !pid_str.is_empty()
        && pid_str.bytes().all(|b| b.is_ascii_digit())
        && hex_str.len() == 8
        && hex_str.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Recursively calculate regular-file bytes inside `dir` without following symlinks.
pub fn directory_disk_usage(dir: &Path) -> u64 {
    if !dir.exists() || is_path_symlink_or_reparse(dir) {
        return 0;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let p = entry.path();
        if is_path_symlink_or_reparse(&p) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_file() {
            total = total.saturating_add(meta.len());
        } else if meta.is_dir() {
            total = total.saturating_add(directory_disk_usage(&p));
        }
    }
    total
}

fn is_path_symlink_or_reparse(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|m| is_symlink_or_reparse(&m))
        .unwrap_or(false)
}

/// Query host filesystem bytes available to unprivileged users at `path`.
pub fn available_disk_bytes(path: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let c_path = CString::new(path.as_os_str().as_bytes()).ok()?;
        let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) };
        if rc == 0 {
            Some((stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64))
        } else {
            None
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        extern "system" {
            fn GetDiskFreeSpaceExW(
                lp_directory_name: *const u16,
                lp_free_bytes_available_to_caller: *mut u64,
                lp_total_number_of_bytes: *mut u64,
                lp_total_number_of_free_bytes: *mut u64,
            ) -> i32;
        }
        let wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut avail: u64 = 0;
        let mut total: u64 = 0;
        let mut free: u64 = 0;
        let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, &mut total, &mut free) };
        if ok != 0 {
            Some(avail)
        } else {
            None
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_active_transfer_prevents_premature_cleanup_and_expires_after_release() {
        let root = std::env::temp_dir().join(format!("protube_clean_{}", uuid::Uuid::new_v4()));
        let mgr =
            CleanupManager::with_limits(Some(root.clone()), Duration::from_millis(60), 1024 * 1024);

        let dir = mgr.create_job_dir("job1").unwrap();
        let file = dir.join("movie.mp4");
        std::fs::write(&file, b"video-data").unwrap();
        mgr.mark_download_ready("job1", 10);

        let guard = mgr.acquire_transfer("job1", &file).unwrap();
        assert_eq!(mgr.active_transfer_count("job1"), 1);
        assert_eq!(mgr.job_state("job1"), Some(TempJobState::Transferring));

        std::thread::sleep(Duration::from_millis(90));
        mgr.sweep_lifecycle();
        assert!(
            file.exists(),
            "file must not be deleted while transfer is active"
        );

        guard.mark_fully_served();
        drop(guard);
        assert_eq!(mgr.active_transfer_count("job1"), 0);
        assert_eq!(
            mgr.job_state("job1"),
            Some(TempJobState::SuccessfullyServed)
        );

        // Immediately after drop, retention window protects resume
        mgr.sweep_lifecycle();
        assert!(
            file.exists(),
            "file should stay available during resume retention window"
        );

        std::thread::sleep(Duration::from_millis(90));
        mgr.sweep_lifecycle();
        assert!(
            !dir.exists(),
            "expired inactive temp directory should be removed"
        );

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn test_simultaneous_transfers_and_storage_cap_eviction() {
        let root = std::env::temp_dir().join(format!("protube_cap_{}", uuid::Uuid::new_v4()));
        let mgr = CleanupManager::with_limits(
            Some(root.clone()),
            Duration::from_secs(60),
            100, // 100 byte budget
        );

        let d1 = mgr.create_job_dir("j1").unwrap();
        let f1 = d1.join("a.mp4");
        std::fs::write(&f1, vec![1u8; 80]).unwrap();
        mgr.mark_download_ready("j1", 80);

        let g1 = mgr.acquire_transfer("j1", &f1).unwrap();
        let g2 = mgr.acquire_transfer("j1", &f1).unwrap();
        assert_eq!(mgr.active_transfer_count("j1"), 2);
        g1.mark_fully_served();
        drop(g1);
        assert_eq!(mgr.active_transfer_count("j1"), 1);
        g2.mark_fully_served();
        drop(g2);

        std::thread::sleep(Duration::from_millis(10));
        let d2 = mgr.create_job_dir("j2").unwrap();
        let f2 = d2.join("b.mp4");
        std::fs::write(&f2, vec![2u8; 80]).unwrap();
        mgr.mark_download_ready("j2", 80);

        mgr.sweep_lifecycle();
        assert!(
            !d1.exists(),
            "oldest served entry should be evicted when storage exceeds cap"
        );
        assert!(d2.exists(), "newest entry within cap should remain");

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn test_interrupted_or_partial_transfer_is_not_marked_served_or_evicted() {
        let root = std::env::temp_dir().join(format!("protube_partial_{}", uuid::Uuid::new_v4()));
        let mgr = CleanupManager::with_limits(Some(root.clone()), Duration::from_secs(60), 100);

        let d1 = mgr.create_job_dir("j1").unwrap();
        let f1 = d1.join("movie.mp4");
        std::fs::write(&f1, vec![1u8; 90]).unwrap();
        mgr.mark_download_ready("j1", 90);

        // Simulated partial 206 or interrupted connection: drop WITHOUT mark_fully_served()
        let g1 = mgr.acquire_transfer("j1", &f1).unwrap();
        drop(g1);

        assert_eq!(mgr.job_state("j1"), Some(TempJobState::Ready));

        // Second item pushes total over cap, but j1 was NOT fully delivered so must remain Ready
        let d2 = mgr.create_job_dir("j2").unwrap();
        let f2 = d2.join("b.mp4");
        std::fs::write(&f2, vec![2u8; 40]).unwrap();
        mgr.mark_download_ready("j2", 40);

        mgr.sweep_lifecycle();
        assert!(
            f1.exists(),
            "interrupted or partial transfer must remain resumable and never be prematurely evicted"
        );

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn test_process_temp_isolation_keeps_live_sibling_and_preserves_unknown_dirs() {
        let root = std::env::temp_dir().join(format!("protube_iso_{}", uuid::Uuid::new_v4()));

        let mgr1 =
            CleanupManager::with_limits(Some(root.clone()), Duration::from_millis(20), 1024 * 1024);
        let d1 = mgr1.create_job_dir("web_dl").unwrap();
        let f1 = d1.join("partial.part");
        std::fs::write(&f1, b"downloading").unwrap();

        // Simulate a crashed prior run whose lock is now free (legacy proc_ folder)
        let crashed_dir = root.join("proc_999999_deadbeef");
        std::fs::create_dir_all(crashed_dir.join("job_old")).unwrap();
        std::fs::write(crashed_dir.join("job_old/stale.mp4"), b"stale").unwrap();
        std::fs::write(crashed_dir.join(".lock"), b"").unwrap();

        // Simulate a verified managed crashed instance with valid marker and free lock
        let crashed_inst = root.join("instances/protube_inst_888888_cafebabe");
        std::fs::create_dir_all(&crashed_inst).unwrap();
        let marker = InstanceMarker {
            app: "protube".to_string(),
            schema: 1,
            instance_id: "protube_inst_888888_cafebabe".to_string(),
            pid: 888888,
        };
        std::fs::write(
            crashed_inst.join(INSTANCE_MARKER_FILE),
            serde_json::to_vec(&marker).unwrap(),
        )
        .unwrap();
        std::fs::write(crashed_inst.join(".lock"), b"").unwrap();

        // Simulate an unrelated directory & a corrupted-marker directory -> MUST be preserved!
        let unrelated_dir = root.join("user_custom_folder");
        std::fs::create_dir_all(&unrelated_dir).unwrap();
        std::fs::write(unrelated_dir.join("important.txt"), b"keep me").unwrap();

        let corrupt_inst = root.join("instances/protube_inst_777777_00112233");
        std::fs::create_dir_all(&corrupt_inst).unwrap();
        std::fs::write(corrupt_inst.join(INSTANCE_MARKER_FILE), b"{bad json").unwrap();
        std::fs::write(corrupt_inst.join(".lock"), b"").unwrap();

        // Directory without `.lock` -> conservatively preserved!
        let lockless_inst = root.join("instances/protube_inst_666666_aabbccdd");
        std::fs::create_dir_all(&lockless_inst).unwrap();
        let marker2 = InstanceMarker {
            app: "protube".to_string(),
            schema: 1,
            instance_id: "protube_inst_666666_aabbccdd".to_string(),
            pid: 666666,
        };
        std::fs::write(
            lockless_inst.join(INSTANCE_MARKER_FILE),
            serde_json::to_vec(&marker2).unwrap(),
        )
        .unwrap();

        let mgr2 =
            CleanupManager::with_limits(Some(root.clone()), Duration::from_millis(20), 1024 * 1024);
        mgr2.sweep_abandoned_on_startup();
        std::thread::sleep(Duration::from_millis(30));
        mgr2.sweep_lifecycle();

        assert!(f1.exists(), "live sibling download must survive");
        assert!(
            !crashed_dir.exists(),
            "legacy crashed dir with free lock must be cleaned"
        );
        assert!(
            !crashed_inst.exists(),
            "verified crashed managed instance with free lock must be cleaned"
        );
        assert!(
            unrelated_dir.join("important.txt").exists(),
            "unrelated directories must never be deleted on startup"
        );
        assert!(
            corrupt_inst.exists(),
            "corrupted marker directories must be preserved conservatively"
        );
        assert!(
            lockless_inst.exists(),
            "directories lacking .lock must not be deleted solely due to missing lock"
        );

        drop(mgr1);
        drop(mgr2);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn test_oversized_undownloaded_result_survives_sweep_and_blocks_new_phone_jobs() {
        let root = std::env::temp_dir().join(format!("protube_oversize_{}", uuid::Uuid::new_v4()));
        let mgr = CleanupManager::with_limits(Some(root.clone()), Duration::from_secs(60), 100);

        let d1 = mgr.create_job_dir("big_job").unwrap();
        let f1 = d1.join("4k_bundle.zip");
        std::fs::write(&f1, vec![7u8; 500]).unwrap();
        mgr.mark_download_ready("big_job", 500);

        mgr.sweep_lifecycle();
        assert!(
            f1.exists(),
            "finished undownloaded oversized result must remain downloadable until retention expires"
        );
        assert!(mgr.ensure_capacity_for_new_job().is_err());

        let guard = mgr.acquire_transfer("big_job", &f1).unwrap();
        guard.mark_fully_served();
        drop(guard);
        mgr.sweep_lifecycle();
        assert!(!f1.exists());
        assert!(mgr.ensure_capacity_for_new_job().is_ok());

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn test_atomic_storage_reservation_and_active_overflow_detection() {
        let root = std::env::temp_dir().join(format!("protube_res_{}", uuid::Uuid::new_v4()));
        let mgr = CleanupManager::with_storage_policy(
            Some(root.clone()),
            Duration::from_secs(60),
            Duration::from_secs(30),
            1000,
            0,
        );

        mgr.reserve_storage("j1", 600).unwrap();
        assert!(
            mgr.reserve_storage("j2", 500).is_err(),
            "two concurrent jobs must not claim overlapping 1000-byte capacity"
        );
        mgr.reserve_storage("j2", 300).unwrap();

        let _ = mgr.create_job_dir("j1").unwrap();
        // Active growth beyond budget (600 + 300 = 900; growing j1 to 750 => 750 + 300 = 1050 > 1000)
        assert!(
            mgr.report_active_usage("j1", 750).is_err(),
            "active temp overflow must trigger error"
        );
        mgr.remove_job_now("j1");
        mgr.reserve_storage("j3", 700).unwrap();

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn test_remove_job_defers_while_transfer_active_and_executes_on_release() {
        let root = std::env::temp_dir().join(format!("protube_def_{}", uuid::Uuid::new_v4()));
        let mgr = CleanupManager::with_limits(Some(root.clone()), Duration::from_secs(60), 10_000);

        let d1 = mgr.create_job_dir("j_defer").unwrap();
        let f1 = d1.join("video.mp4");
        std::fs::write(&f1, b"active-stream-bytes").unwrap();
        mgr.mark_download_ready("j_defer", 19);

        let guard = mgr.acquire_transfer("j_defer", &f1).unwrap();
        // Explicit removal during active transfer MUST defer deletion, NOT delete immediately!
        mgr.remove_job_now("j_defer");
        assert!(
            f1.exists(),
            "directory must survive while TransferGuard is alive"
        );
        assert_eq!(mgr.deferred_delete_count(), 1);
        assert!(
            mgr.acquire_transfer("j_defer", &f1).is_err(),
            "new transfer must not attach to a directory marked for deferred deletion"
        );

        drop(guard);
        assert!(
            !d1.exists(),
            "deferred deletion must execute automatically as soon as active transfer drops to 0"
        );

        std::fs::remove_dir_all(&root).ok();
    }
}
