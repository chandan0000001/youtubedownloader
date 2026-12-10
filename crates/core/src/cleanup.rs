use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{bail, Result};
use uuid::Uuid;

use crate::path_guard::canonicalize_with_ancestors;
use crate::store::default_temp_dir;

pub fn default_retention_ttl() -> Duration {
    let secs = std::env::var("PROTUBE_TEMP_TTL_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(30 * 60)
        .clamp(60, 86_400);
    Duration::from_secs(secs)
}

pub fn default_temp_max_bytes() -> u64 {
    std::env::var("PROTUBE_TEMP_MAX_BYTES")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(4 * 1024 * 1024 * 1024) // 4 GiB
}

#[derive(Debug, Clone)]
struct TempEntry {
    dir: PathBuf,
    total_bytes: u64,
    active_transfers: usize,
    last_accessed: Instant,
    expires_at: Instant,
    is_downloading: bool,
    has_been_downloaded: bool,
}

#[derive(Clone)]
pub struct CleanupManager {
    temp_root: PathBuf,
    temp_root_canon: PathBuf,
    instance_root_canon: PathBuf,
    _instance_lock: Arc<Option<File>>,
    entries: Arc<Mutex<HashMap<String, TempEntry>>>,
    active_dirs: Arc<Mutex<HashSet<PathBuf>>>,
    retention_ttl: Duration,
    max_bytes: u64,
}

pub struct TransferGuard {
    job_id: String,
    manager: CleanupManager,
}

impl Drop for TransferGuard {
    fn drop(&mut self) {
        self.manager.release_transfer(&self.job_id);
    }
}

impl CleanupManager {
    pub fn new(temp_root: Option<PathBuf>) -> Self {
        Self::with_limits(temp_root, default_retention_ttl(), default_temp_max_bytes())
    }

    pub fn with_limits(
        temp_root: Option<PathBuf>,
        retention_ttl: Duration,
        max_bytes: u64,
    ) -> Self {
        let root = temp_root.unwrap_or_else(default_temp_dir);
        std::fs::create_dir_all(&root).ok();
        let root_canon = canonicalize_with_ancestors(&root).unwrap_or_else(|_| root.clone());

        let instance_dir = root_canon.join(format!(
            "proc_{}_{}",
            std::process::id(),
            &Uuid::new_v4().simple().to_string()[..8]
        ));
        std::fs::create_dir_all(&instance_dir).ok();
        let instance_root_canon =
            canonicalize_with_ancestors(&instance_dir).unwrap_or(instance_dir);

        let lock_file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(instance_root_canon.join(".lock"))
            .ok()
            .and_then(|f| match f.try_lock() {
                Ok(()) => Some(f),
                Err(_) => None,
            });

        Self {
            temp_root: root,
            temp_root_canon: root_canon,
            instance_root_canon,
            _instance_lock: Arc::new(lock_file),
            entries: Arc::new(Mutex::new(HashMap::new())),
            active_dirs: Arc::new(Mutex::new(HashSet::new())),
            retention_ttl,
            max_bytes,
        }
    }

    pub fn temp_root(&self) -> &Path {
        &self.temp_root
    }

    pub fn instance_root(&self) -> &Path {
        &self.instance_root_canon
    }

    pub fn ensure_capacity_for_new_job(&self) -> Result<()> {
        if self.max_bytes == 0 {
            return Ok(());
        }
        let used: u64 = self
            .entries
            .lock()
            .map(|g| g.values().map(|e| e.total_bytes).sum())
            .unwrap_or(0);
        if used >= self.max_bytes {
            bail!(
                "Phone-delivery temp storage cap reached ({used} / {} bytes in use). Wait for existing results to be downloaded or expire before starting another Send-to-Phone job.",
                self.max_bytes
            );
        }
        Ok(())
    }

    pub fn create_job_dir(&self, job_id: &str) -> Result<PathBuf> {
        let safe_id: String = job_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        if safe_id.is_empty() {
            bail!("Invalid job id");
        }
        let dir = self.instance_root_canon.join(format!("job_{safe_id}"));
        std::fs::create_dir_all(&dir)?;
        let canon = canonicalize_with_ancestors(&dir)?;
        if !canon.starts_with(&self.instance_root_canon) {
            bail!("Temp dir escaped configured instance temp root");
        }

        let now = Instant::now();
        if let Ok(mut guard) = self.active_dirs.lock() {
            guard.insert(canon.clone());
        }
        if let Ok(mut entries) = self.entries.lock() {
            entries.insert(
                job_id.to_string(),
                TempEntry {
                    dir: canon.clone(),
                    total_bytes: 0,
                    active_transfers: 0,
                    last_accessed: now,
                    expires_at: now + self.retention_ttl,
                    is_downloading: true,
                    has_been_downloaded: false,
                },
            );
        }
        Ok(canon)
    }

    pub fn mark_download_ready(&self, job_id: &str, total_bytes: u64) {
        let now = Instant::now();
        if let Ok(mut entries) = self.entries.lock() {
            if let Some(entry) = entries.get_mut(job_id) {
                entry.is_downloading = false;
                entry.has_been_downloaded = false;
                entry.total_bytes = total_bytes;
                entry.last_accessed = now;
                entry.expires_at = now + self.retention_ttl;
                if let Ok(mut active) = self.active_dirs.lock() {
                    active.remove(&entry.dir);
                }
            }
        }
    }

    /// Atomically acquire a transfer reference for `job_id` so the temp file cannot be
    /// reaped while a client is downloading or resuming it.
    pub fn acquire_transfer(&self, job_id: &str, expected_file: &Path) -> Result<TransferGuard> {
        let file_canon = canonicalize_with_ancestors(expected_file)?;
        if !file_canon.starts_with(&self.temp_root_canon) {
            bail!("Refusing to serve file outside ProTube temporary root");
        }

        let mut entries = self.entries.lock().map_err(|e| anyhow::anyhow!("{e}"))?;
        let now = Instant::now();
        if let Some(entry) = entries.get_mut(job_id) {
            if !file_canon.exists() {
                bail!("Temporary file no longer exists");
            }
            entry.active_transfers += 1;
            entry.last_accessed = now;
            entry.expires_at = now + self.retention_ttl;
        } else {
            // Re-register if file exists safely within temp_root
            if !file_canon.exists() {
                bail!("Temporary file no longer exists");
            }
            let dir = file_canon
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| self.temp_root_canon.clone());
            let size = file_canon.metadata().map(|m| m.len()).unwrap_or(0);
            entries.insert(
                job_id.to_string(),
                TempEntry {
                    dir,
                    total_bytes: size,
                    active_transfers: 1,
                    last_accessed: now,
                    expires_at: now + self.retention_ttl,
                    is_downloading: false,
                    has_been_downloaded: false,
                },
            );
        }

        Ok(TransferGuard {
            job_id: job_id.to_string(),
            manager: self.clone(),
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

    fn release_transfer(&self, job_id: &str) {
        let now = Instant::now();
        if let Ok(mut entries) = self.entries.lock() {
            if let Some(entry) = entries.get_mut(job_id) {
                entry.active_transfers = entry.active_transfers.saturating_sub(1);
                entry.has_been_downloaded = true;
                entry.last_accessed = now;
                entry.expires_at = now + self.retention_ttl;
            }
        }
    }

    pub fn remove_job_now(&self, job_id: &str) {
        let removed_dir = if let Ok(mut entries) = self.entries.lock() {
            if let Some(entry) = entries.get(job_id) {
                if entry.active_transfers > 0 {
                    return;
                }
            }
            entries.remove(job_id).map(|e| e.dir)
        } else {
            None
        };

        if let Some(dir) = removed_dir {
            self.safe_remove_dir(&dir);
        }
    }

    pub fn remove_dir_now(&self, dir: &Path) {
        if let Ok(mut entries) = self.entries.lock() {
            entries.retain(|_, v| v.dir != dir || v.active_transfers > 0);
        }
        self.safe_remove_dir(dir);
    }

    fn safe_remove_dir(&self, dir: &Path) {
        let Ok(canon) = canonicalize_with_ancestors(dir) else {
            return;
        };
        if !canon.starts_with(&self.temp_root_canon)
            || canon == self.temp_root_canon
            || canon == self.instance_root_canon
        {
            tracing::warn!("Blocked unsafe temp cleanup outside root: {:?}", dir);
            return;
        }
        if let Ok(mut active) = self.active_dirs.lock() {
            active.remove(&canon);
        }
        if canon.exists() {
            if let Err(err) = std::fs::remove_dir_all(&canon) {
                tracing::warn!("Failed to clean temp dir {:?}: {}", canon, err);
            }
        }
    }

    fn is_lock_held(dir: &Path) -> bool {
        let lock_path = dir.join(".lock");
        if !lock_path.exists() {
            return false;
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

    /// Startup sweep for abandoned temp folders on disk whose exclusive process `.lock` is free.
    /// Live sibling ProTube instances holding their own `.lock` are left completely untouched.
    pub fn sweep_abandoned_on_startup(&self) {
        let Ok(entries) = std::fs::read_dir(&self.temp_root_canon) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Ok(canon) = canonicalize_with_ancestors(&path) else {
                continue;
            };
            if canon == self.instance_root_canon || Self::is_lock_held(&canon) {
                continue;
            }
            self.safe_remove_dir(&canon);
        }
    }

    /// Run lifecycle-aware cleanup for this process's isolated temp subfolder:
    /// 1. Never deletes entries with active transfers or active downloads.
    /// 2. Purges expired inactive entries.
    /// 3. Enforces `max_bytes` storage cap across already-downloaded inactive entries (never evicts
    ///    finished, not-yet-downloaded results before `expires_at`).
    /// 4. Purges orphaned directories inside this process's own subfolder older than `retention_ttl`.
    pub fn sweep_lifecycle(&self) {
        let now = Instant::now();
        let mut to_delete: Vec<PathBuf> = Vec::new();

        if let Ok(mut entries) = self.entries.lock() {
            let expired_ids: Vec<String> = entries
                .iter()
                .filter(|(_, e)| {
                    !e.is_downloading && e.active_transfers == 0 && now >= e.expires_at
                })
                .map(|(k, _)| k.clone())
                .collect();
            for id in expired_ids {
                if let Some(e) = entries.remove(&id) {
                    to_delete.push(e.dir);
                }
            }

            // Enforce total temp storage budget across inactive entries that were already fetched.
            let mut total_bytes: u64 = entries.values().map(|e| e.total_bytes).sum();
            if total_bytes > self.max_bytes {
                let mut evictable: Vec<(String, Instant, u64)> = entries
                    .iter()
                    .filter(|(_, e)| {
                        !e.is_downloading && e.active_transfers == 0 && e.has_been_downloaded
                    })
                    .map(|(k, e)| (k.clone(), e.last_accessed, e.total_bytes))
                    .collect();
                evictable.sort_by_key(|(_, ts, _)| *ts);

                for (id, _, sz) in evictable {
                    if total_bytes <= self.max_bytes {
                        break;
                    }
                    if let Some(e) = entries.remove(&id) {
                        total_bytes = total_bytes.saturating_sub(sz);
                        to_delete.push(e.dir);
                    }
                }
            }
        }

        for dir in to_delete {
            self.safe_remove_dir(&dir);
        }

        // Sweep untracked disk directories strictly within this process's own instance folder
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
            if !path.is_dir() {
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
                            self.safe_remove_dir(&canon);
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

        std::thread::sleep(Duration::from_millis(90));
        mgr.sweep_lifecycle();
        assert!(
            file.exists(),
            "file must not be deleted while transfer is active"
        );

        drop(guard);
        assert_eq!(mgr.active_transfer_count("job1"), 0);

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
        drop(g1);
        assert_eq!(mgr.active_transfer_count("j1"), 1);
        drop(g2);

        std::thread::sleep(Duration::from_millis(10));
        let d2 = mgr.create_job_dir("j2").unwrap();
        let f2 = d2.join("b.mp4");
        std::fs::write(&f2, vec![2u8; 80]).unwrap();
        mgr.mark_download_ready("j2", 80);

        mgr.sweep_lifecycle();
        assert!(
            !d1.exists(),
            "oldest inactive entry should be evicted when storage exceeds cap"
        );
        assert!(d2.exists(), "newest entry within cap should remain");

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn test_process_temp_isolation_keeps_live_sibling_and_cleans_crashed_run() {
        let root = std::env::temp_dir().join(format!("protube_iso_{}", uuid::Uuid::new_v4()));

        // Process 1 active web download
        let mgr1 =
            CleanupManager::with_limits(Some(root.clone()), Duration::from_millis(20), 1024 * 1024);
        let d1 = mgr1.create_job_dir("web_dl").unwrap();
        let f1 = d1.join("partial.part");
        std::fs::write(&f1, b"downloading").unwrap();

        // Simulate a crashed prior run whose lock is now free
        let crashed_dir = root.join("proc_999999_deadbeef");
        std::fs::create_dir_all(crashed_dir.join("job_old")).unwrap();
        std::fs::write(crashed_dir.join("job_old/stale.mp4"), b"stale").unwrap();
        std::fs::write(crashed_dir.join(".lock"), b"").unwrap();

        // Process 2 starts up -> runs startup sweep and periodic lifecycle sweep
        let mgr2 =
            CleanupManager::with_limits(Some(root.clone()), Duration::from_millis(20), 1024 * 1024);
        mgr2.sweep_abandoned_on_startup();
        std::thread::sleep(Duration::from_millis(30));
        mgr2.sweep_lifecycle();

        assert!(
            f1.exists(),
            "active download in process 1 must survive process 2 startup & periodic sweep"
        );
        assert!(
            !crashed_dir.exists(),
            "crashed run folder with free lock must be cleaned on startup"
        );

        drop(mgr1);
        drop(mgr2);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn test_oversized_undownloaded_result_survives_sweep_and_blocks_new_phone_jobs() {
        let root = std::env::temp_dir().join(format!("protube_oversize_{}", uuid::Uuid::new_v4()));
        // Small 100-byte cap
        let mgr = CleanupManager::with_limits(Some(root.clone()), Duration::from_secs(60), 100);

        let d1 = mgr.create_job_dir("big_job").unwrap();
        let f1 = d1.join("4k_bundle.zip");
        std::fs::write(&f1, vec![7u8; 500]).unwrap();
        mgr.mark_download_ready("big_job", 500);

        // Even though 500 > 100 byte cap, client has NOT downloaded it yet and TTL hasn't elapsed
        mgr.sweep_lifecycle();
        assert!(
            f1.exists(),
            "finished undownloaded oversized result must remain downloadable until retention expires"
        );

        // Storage is over cap -> new Send-to-Phone jobs must be rejected
        assert!(mgr.ensure_capacity_for_new_job().is_err());

        // Once client fetches it and drops guard, it becomes eligible for cap eviction on sweep
        let guard = mgr.acquire_transfer("big_job", &f1).unwrap();
        drop(guard);
        mgr.sweep_lifecycle();
        assert!(!f1.exists());
        assert!(mgr.ensure_capacity_for_new_job().is_ok());

        std::fs::remove_dir_all(&root).ok();
    }
}
