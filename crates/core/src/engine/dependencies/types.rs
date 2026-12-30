//! Unified cross-platform runtime dependency discovery, diagnosis, and setup planning.
//! Local diagnostics never invoke package managers or make network requests.

use std::fs::{File, OpenOptions};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use tokio::process::Command;
use tokio::sync::watch;

use crate::paths::{display_path, protube_data_dir};

pub const MIN_YTDLP_VERSION: &[u32] = &[2025, 11, 12];
pub const MIN_FFMPEG_VERSION: &[u32] = &[4, 4];
pub const MIN_FFPROBE_VERSION: &[u32] = &[4, 4];
pub const MIN_DENO_VERSION: &[u32] = &[2, 3, 0];
pub const MIN_GALLERY_DL_VERSION: &[u32] = &[1, 32, 20];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DependencyState {
    Installed,
    Missing,
    Incompatible,
    Inaccessible,
    Unverified,
}

impl DependencyState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Installed => "OK",
            Self::Missing => "MISSING",
            Self::Incompatible => "INCOMPATIBLE",
            Self::Inaccessible => "INACCESSIBLE",
            Self::Unverified => "UNVERIFIED",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageManager {
    Winget,
    Pacman,
    Dnf,
    Apt,
    Zypper,
    Homebrew,
}

impl PackageManager {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Winget => "WinGet",
            Self::Pacman => "Pacman",
            Self::Dnf => "DNF",
            Self::Apt => "APT",
            Self::Zypper => "Zypper",
            Self::Homebrew => "Homebrew",
        }
    }

    pub fn binary_name(self) -> &'static str {
        match self {
            Self::Winget => "winget",
            Self::Pacman => "pacman",
            Self::Dnf => "dnf",
            Self::Apt => "apt-get",
            Self::Zypper => "zypper",
            Self::Homebrew => "brew",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlatformProfile {
    pub os: String,
    pub arch: String,
    pub distro_id: Option<String>,
    pub distro_pretty: Option<String>,
    pub package_manager: Option<PackageManager>,
    pub prebuilt_binary_supported: bool,
    pub platform_note: Option<String>,
    #[serde(default)]
    pub pipx_available: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Dependency {
    pub name: String,
    pub ready: bool,
    pub state: DependencyState,
    pub required: bool,
    pub minimum_version: String,
    pub installed_version: Option<String>,
    pub executable_path: Option<String>,
    pub detail: String,
    pub feature: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SetupCommand {
    pub program: String,
    pub args: Vec<String>,
    pub display: String,
    pub requires_privilege: bool,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetupPlan {
    pub platform: PlatformProfile,
    pub missing_or_incompatible: Vec<String>,
    pub commands: Vec<SetupCommand>,
    pub manual_steps: Vec<String>,
    pub warnings: Vec<String>,
    pub can_auto_install: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DependencyReport {
    pub platform: PlatformProfile,
    pub dependencies: Vec<Dependency>,
    pub all_ready: bool,
    pub setup_plan: SetupPlan,
    pub setup_lock_active: bool,
    pub fingerprint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DependencyRequirementsMeta {
    pub yt_dlp: String,
    pub ffmpeg: String,
    pub ffprobe: String,
    pub deno: String,
    pub local_yt_dlp_ejs: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gallery_dl: Option<String>,
}

impl Default for DependencyRequirementsMeta {
    fn default() -> Self {
        Self {
            yt_dlp: "2025.11.12".to_string(),
            ffmpeg: "4.4".to_string(),
            ffprobe: "4.4".to_string(),
            deno: "2.3.0".to_string(),
            local_yt_dlp_ejs: true,
            gallery_dl: Some("1.32.20".to_string()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeOutcome {
    Executed {
        success: bool,
        output: String,
        executable_path: Option<String>,
    },
    Missing,
    Inaccessible {
        executable_path: Option<String>,
        reason: String,
    },
}

pub type ProbeFuture = Pin<Box<dyn Future<Output = ProbeOutcome> + Send>>;

pub type CommandFuture<'a> = Pin<Box<dyn Future<Output = Result<(i32, String)>> + Send + 'a>>;

pub struct SetupExecutionContext<'a> {
    pub interactive_tty: bool,
    pub lock_path: Option<&'a Path>,
    pub cancel_rx: Option<watch::Receiver<bool>>,
}

pub trait CommandRunner: Send + Sync {
    fn run_command<'a>(
        &'a self,
        program: &'a str,
        args: &'a [String],
        timeout: Duration,
    ) -> CommandFuture<'a>;
}

pub struct SystemCommandRunner;

impl CommandRunner for SystemCommandRunner {
    fn run_command<'a>(
        &'a self,
        program: &'a str,
        args: &'a [String],
        timeout: Duration,
    ) -> CommandFuture<'a> {
        Box::pin(async move {
            let mut cmd = Command::new(program);
            cmd.args(args).kill_on_drop(true);
            let output = tokio::time::timeout(timeout, cmd.output())
                .await
                .map_err(|_| anyhow::anyhow!("Command `{program}` timed out"))?
                .with_context(|| format!("Failed to execute `{program}`"))?;
            let combined = format!(
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            Ok((output.status.code().unwrap_or(-1), combined))
        })
    }
}

#[derive(Debug)]
pub struct SetupProcessLock {
    _file: File,
    lock_path: PathBuf,
}

impl SetupProcessLock {
    pub fn lock_path(&self) -> &Path {
        &self.lock_path
    }
}

pub fn default_setup_lock_path() -> PathBuf {
    protube_data_dir().join("setup.lock")
}

pub fn acquire_setup_lock(lock_path: Option<&Path>) -> Result<SetupProcessLock> {
    let path = lock_path
        .map(Path::to_path_buf)
        .unwrap_or_else(default_setup_lock_path);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create setup lock dir {:?}", parent))?;
    }
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&path)
        .with_context(|| format!("open setup lock {:?}", path))?;
    if file.try_lock().is_err() {
        bail!(
            "Another ProTube dependency setup operation is already running ({}).",
            display_path(&path.to_string_lossy())
        );
    }
    Ok(SetupProcessLock {
        _file: file,
        lock_path: path,
    })
}

pub fn is_setup_lock_active(lock_path: Option<&Path>) -> bool {
    let path = lock_path
        .map(Path::to_path_buf)
        .unwrap_or_else(default_setup_lock_path);
    let Ok(file) = OpenOptions::new().read(true).write(true).open(&path) else {
        return false;
    };
    file.try_lock().is_err()
}
