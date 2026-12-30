use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::estimator::{inspect_volume, VolumeInfo};
use crate::models::{DeliveryMode, StorageEstimate};
use crate::path_guard::is_symlink_or_reparse;

#[derive(Debug, Clone)]
pub struct ProcessIdentity {
    pub pid: u32,
    pub start_ticks: u64,
    pub boot_id: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct QuotaCapabilityReport {
    pub fs_type: String,
    pub native_project_quota_detected: bool,
    pub enforcement_mode: String,
    pub note: String,
}

#[derive(Debug, Clone, Default)]
pub struct ReconcileReport {
    pub cleaned_instances: usize,
    pub released_reservations: usize,
    pub removed_staging_bytes: u64,
    pub preserved_active_siblings: usize,
}

#[derive(Debug, Clone)]
pub struct AdmitJobParams {
    pub job_id: String,
    pub delivery: DeliveryMode,
    pub staging_dir: PathBuf,
    pub estimate: StorageEstimate,
    pub staging_vol: VolumeInfo,
    pub dest_vol: VolumeInfo,
    pub min_free_reserve_bytes: u64,
    pub temp_quota_max_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct LedgerReservationSummary {
    pub job_id: String,
    pub instance_id: String,
    pub pid: u32,
    pub volume_id: String,
    pub delivery_mode: String,
    pub state: String,
    pub size_confidence: String,
    pub reserved_peak_bytes: u64,
    pub materialized_bytes: u64,
    pub cleanup_pending: bool,
}

pub fn epoch_secs_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(target_os = "linux")]
fn read_linux_boot_id() -> String {
    std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "linux-boot".to_string())
}

#[cfg(target_os = "linux")]
fn read_linux_start_ticks(pid: u32) -> Option<u64> {
    let raw = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rparen = raw.rfind(')')?;
    let after = raw.get(rparen + 1..)?.trim();
    // After ')': index 0 = state (field 3), so field 22 (starttime) is index 19.
    after.split_whitespace().nth(19)?.parse::<u64>().ok()
}

#[cfg(all(unix, not(target_os = "linux")))]
fn read_linux_boot_id() -> String {
    "unix-boot".to_string()
}

#[cfg(all(unix, not(target_os = "linux")))]
fn read_linux_start_ticks(_pid: u32) -> Option<u64> {
    Some(0)
}

#[cfg(windows)]
fn read_windows_process_creation_time(pid: u32) -> Option<u64> {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut create: FILETIME = std::mem::zeroed();
        let mut exit: FILETIME = std::mem::zeroed();
        let mut kernel: FILETIME = std::mem::zeroed();
        let mut user: FILETIME = std::mem::zeroed();
        let ok = GetProcessTimes(handle, &mut create, &mut exit, &mut kernel, &mut user);
        CloseHandle(handle);
        if ok == 0 {
            return None;
        }
        Some(((create.dwHighDateTime as u64) << 32) | (create.dwLowDateTime as u64))
    }
}

pub fn current_process_identity() -> ProcessIdentity {
    let pid = std::process::id();
    #[cfg(unix)]
    {
        ProcessIdentity {
            pid,
            start_ticks: read_linux_start_ticks(pid).unwrap_or(0),
            boot_id: read_linux_boot_id(),
        }
    }
    #[cfg(windows)]
    {
        ProcessIdentity {
            pid,
            start_ticks: read_windows_process_creation_time(pid).unwrap_or(0),
            boot_id: "windows-host".to_string(),
        }
    }
}

pub fn is_process_instance_alive(
    pid: u32,
    expected_start_ticks: u64,
    expected_boot_id: &str,
    lock_path: Option<&Path>,
    current_boot_id: &str,
) -> bool {
    if let Some(lp) = lock_path {
        if lp.exists() {
            if let Ok(meta) = std::fs::symlink_metadata(lp) {
                if is_symlink_or_reparse(&meta) {
                    return true; // conservative when lock is tampered
                }
            }
            if let Ok(file) = OpenOptions::new().read(true).write(true).open(lp) {
                if file.try_lock().is_err() {
                    // Exclusive OS lock is actively held by a live or SIGSTOP-paused sibling!
                    return true;
                }
            }
        }
    }

    if expected_boot_id != current_boot_id {
        return false;
    }

    if pid == std::process::id() {
        return true;
    }

    #[cfg(target_os = "linux")]
    {
        let Some(actual_ticks) = read_linux_start_ticks(pid) else {
            return false;
        };
        if expected_start_ticks > 0 && actual_ticks != expected_start_ticks {
            // PID reused by an unrelated process!
            return false;
        }
        unsafe {
            libc::kill(pid as libc::pid_t, 0) == 0 || *libc::__errno_location() == libc::EPERM
        }
    }

    #[cfg(all(unix, not(target_os = "linux")))]
    {
        let _ = expected_start_ticks;
        unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
    }

    #[cfg(windows)]
    {
        let Some(actual_time) = read_windows_process_creation_time(pid) else {
            return false;
        };
        expected_start_ticks == 0 || actual_time == expected_start_ticks
    }
}

/// Detect OS-level disk-full and filesystem-quota errors via structured OS error codes
/// as well as bounded stderr text patterns from yt-dlp / FFmpeg.
pub fn is_disk_full_io_error(err: &std::io::Error) -> bool {
    if err.kind() == std::io::ErrorKind::StorageFull {
        return true;
    }
    match err.raw_os_error() {
        #[cfg(unix)]
        Some(code) if code == libc::ENOSPC || code == libc::EDQUOT || code == libc::EFBIG => true,
        #[cfg(windows)]
        Some(code) if code == 112 || code == 39 || code == 1816 => true,
        _ => false,
    }
}

pub fn is_disk_full_message(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("no space left on device")
        || lower.contains("disk quota exceeded")
        || lower.contains("not enough space")
        || lower.contains("insufficient disk space")
        || lower.contains("there is not enough space on the disk")
        || lower.contains("enospc")
        || lower.contains("edquot")
        || lower.contains("storagefull")
        || lower.contains("temporary storage limit exceeded")
        || lower.contains("host free disk space dropped")
        || lower.contains("quota exceeded")
}

pub fn is_disk_full_anyhow(err: &anyhow::Error) -> bool {
    for cause in err.chain() {
        if let Some(io_err) = cause.downcast_ref::<std::io::Error>() {
            if is_disk_full_io_error(io_err) {
                return true;
            }
        }
    }
    is_disk_full_message(&err.to_string())
}

pub fn format_disk_full_user_error(
    cleanup_verified: bool,
    removed_bytes: u64,
    detail: Option<&str>,
) -> String {
    let reclaimed = crate::detector::format_bytes_compact(removed_bytes);
    if cleanup_verified {
        if let Some(d) = detail.filter(|s| !s.trim().is_empty()) {
            format!(
                "Download stopped: insufficient disk space.\nRemoved incomplete staging artifacts ({reclaimed} reclaimed) safely without affecting completed downloads.\nDetail: {d}"
            )
        } else {
            format!(
                "Download stopped: insufficient disk space.\nRemoved incomplete staging artifacts ({reclaimed} reclaimed) safely without affecting completed downloads."
            )
        }
    } else {
        "Download stopped: insufficient disk space.\nSome staging files remain locked and are queued for deferred cleanup without affecting completed downloads.".to_string()
    }
}

/// Non-invasive read-only probe of OS hard-quota capabilities for diagnostics.
pub fn probe_os_quota_support(path: &Path) -> QuotaCapabilityReport {
    let vol = inspect_volume(path);
    #[cfg(target_os = "linux")]
    {
        let mount_opts = read_linux_mount_options(&PathBuf::from(&vol.path)).unwrap_or_default();
        let has_prj = mount_opts.iter().any(|o| o == "prjquota" || o == "pquota");
        let has_usr = mount_opts.iter().any(|o| o == "usrquota" || o == "uquota");
        if has_prj {
            QuotaCapabilityReport {
                fs_type: vol.fs_type,
                native_project_quota_detected: true,
                enforcement_mode: "SQLite cross-process admission + adaptive watchdog + mount prjquota detected".into(),
                note: "Project quota mount option is enabled on filesystem; ProTube adds cross-process reservation & adaptive watchdog without requiring root.".into(),
            }
        } else if has_usr {
            QuotaCapabilityReport {
                fs_type: vol.fs_type,
                native_project_quota_detected: false,
                enforcement_mode: "SQLite cross-process admission + adaptive watchdog (usrquota present)".into(),
                note: "Only user-level quota is mounted; per-job project quota is unavailable unprivileged, so ProTube enforces cross-process admission & fast cleanup.".into(),
            }
        } else {
            QuotaCapabilityReport {
                fs_type: vol.fs_type,
                native_project_quota_detected: false,
                enforcement_mode: "SQLite cross-process admission + adaptive watchdog (unprivileged soft quota)".into(),
                note: "Host filesystem has no unprivileged per-directory hard quota mounted; temporary storage caps use cross-process reservations and watchdog termination (bounded overshoot applies under fast bursts).".into(),
            }
        }
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        QuotaCapabilityReport {
            fs_type: vol.fs_type,
            native_project_quota_detected: false,
            enforcement_mode: "SQLite cross-process admission + adaptive watchdog".into(),
            note: "Per-directory hard quotas require OS/admin support; ProTube coordinates reservations across instances via SQLite.".into(),
        }
    }
    #[cfg(windows)]
    {
        QuotaCapabilityReport {
            fs_type: vol.fs_type,
            native_project_quota_detected: false,
            enforcement_mode: "SQLite cross-process admission + adaptive watchdog + Job Object termination".into(),
            note: "NTFS per-directory hard FSRM quotas require Windows Server/admin configuration; ProTube enforces cooperative cross-process limits and cleans up ERROR_DISK_FULL failures safely.".into(),
        }
    }
}

#[cfg(target_os = "linux")]
fn read_linux_mount_options(path: &Path) -> Option<Vec<String>> {
    let content = std::fs::read_to_string("/proc/mounts").ok()?;
    let target = path.to_string_lossy();
    let mut best_len = 0usize;
    let mut best_opts = None;
    for line in content.lines() {
        let mut parts = line.split_whitespace();
        let _dev = parts.next()?;
        let mount = parts.next()?.replace("\\040", " ");
        let _fs = parts.next()?;
        let opts = parts.next()?;
        if target.starts_with(&mount) && mount.len() >= best_len {
            best_len = mount.len();
            best_opts = Some(opts.split(',').map(ToString::to_string).collect());
        }
    }
    best_opts
}
