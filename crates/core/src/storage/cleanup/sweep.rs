use std::collections::HashSet;
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Instant, SystemTime};

use anyhow::{bail, Result};

use crate::path_guard::{canonicalize_with_ancestors, is_symlink_or_reparse};

use super::manager::{
    CleanupManager, InstanceMarker, TempEntry, TempJobState, INSTANCE_MARKER_FILE,
};

impl CleanupManager {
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

    pub(super) fn execute_coordinated_delete(&self, targets: Vec<(String, PathBuf)>) {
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

pub(super) fn sanitize_job_id(job_id: &str) -> Result<String> {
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

pub(super) fn is_path_symlink_or_reparse(path: &Path) -> bool {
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
