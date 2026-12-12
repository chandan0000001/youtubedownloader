//! Unified cross-platform runtime dependency discovery, diagnosis, and setup planning.
//! Local diagnostics never invoke package managers or make network requests.

use std::collections::{BTreeSet, HashSet};
use std::ffi::OsStr;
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

pub fn supports_prebuilt_binary(os: &str, arch: &str) -> bool {
    matches!((os, arch), ("windows", "x86_64") | ("linux", "x86_64"))
}

pub fn parse_os_release(content: &str) -> (Option<String>, Vec<String>, Option<String>) {
    let mut id = None;
    let mut id_like = Vec::new();
    let mut pretty = None;
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let cleaned = v
            .trim()
            .trim_matches('"')
            .trim_matches('\'')
            .trim()
            .to_string();
        match k.trim() {
            "ID" if !cleaned.is_empty() => id = Some(cleaned.to_ascii_lowercase()),
            "ID_LIKE" if !cleaned.is_empty() => {
                id_like = cleaned
                    .split_whitespace()
                    .map(|s| s.to_ascii_lowercase())
                    .collect();
            }
            "PRETTY_NAME" if !cleaned.is_empty() => pretty = Some(cleaned),
            _ => {}
        }
    }
    (id, id_like, pretty)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathResolution {
    Found(PathBuf),
    Inaccessible(PathBuf, String),
    Missing,
}

pub fn resolve_executable_in_path(cmd: &str, path_override: Option<&OsStr>) -> PathResolution {
    let path_env = match path_override {
        Some(p) => p.to_os_string(),
        None => std::env::var_os("PATH").unwrap_or_default(),
    };

    let candidate = Path::new(cmd);
    if candidate.components().count() > 1 {
        return check_candidate_executable(candidate);
    }

    let mut exts = vec![String::new()];
    if cfg!(windows) && candidate.extension().is_none() {
        let pathext = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
        for ext in pathext.split(';').filter(|s| !s.trim().is_empty()) {
            exts.push(ext.trim().to_string());
        }
    }

    let mut first_inaccessible: Option<(PathBuf, String)> = None;
    for dir in std::env::split_paths(&path_env) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        for ext in &exts {
            let file_name = if ext.is_empty() {
                cmd.to_string()
            } else {
                format!("{cmd}{ext}")
            };
            let full = dir.join(file_name);
            match check_candidate_executable(&full) {
                PathResolution::Found(p) => return PathResolution::Found(p),
                PathResolution::Inaccessible(p, reason) => {
                    if first_inaccessible.is_none() {
                        first_inaccessible = Some((p, reason));
                    }
                }
                PathResolution::Missing => {}
            }
        }
    }

    if let Some((p, reason)) = first_inaccessible {
        PathResolution::Inaccessible(p, reason)
    } else {
        PathResolution::Missing
    }
}

fn check_candidate_executable(path: &Path) -> PathResolution {
    let Ok(meta) = std::fs::metadata(path) else {
        return PathResolution::Missing;
    };
    if meta.is_dir() {
        return PathResolution::Missing;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if (meta.permissions().mode() & 0o111) == 0 {
            return PathResolution::Inaccessible(
                path.to_path_buf(),
                "File exists on PATH without execute permissions".to_string(),
            );
        }
    }
    PathResolution::Found(path.to_path_buf())
}

pub fn platform_from_parts<F>(
    os: &str,
    arch: &str,
    os_release_text: Option<&str>,
    has_cmd: F,
) -> PlatformProfile
where
    F: Fn(&str) -> bool,
{
    let prebuilt_binary_supported = supports_prebuilt_binary(os, arch);
    let pipx_available = has_cmd("pipx");
    match os {
        "windows" => PlatformProfile {
            os: "windows".into(),
            arch: arch.into(),
            distro_id: None,
            distro_pretty: Some("Windows".into()),
            package_manager: has_cmd("winget").then_some(PackageManager::Winget),
            prebuilt_binary_supported,
            platform_note: (!prebuilt_binary_supported).then(|| {
                format!("No precompiled binary is published for Windows {arch}; build from source with build.ps1.")
            }),
            pipx_available,
        },
        "linux" => {
            let (distro_id, id_like, distro_pretty) = os_release_text
                .map(parse_os_release)
                .unwrap_or((None, Vec::new(), None));
            let id_str = distro_id.as_deref().unwrap_or("");
            let matches_family = |family: &str| {
                id_str == family || id_like.iter().any(|item| item == family)
            };

            let preferred_pm = if matches_family("arch")
                || matches!(
                    id_str,
                    "archarm" | "endeavouros" | "manjaro" | "cachyos" | "garuda" | "artix"
                ) {
                has_cmd("pacman").then_some(PackageManager::Pacman)
            } else if matches_family("fedora") || matches!(id_str, "rhel" | "centos" | "rocky" | "almalinux") {
                has_cmd("dnf").then_some(PackageManager::Dnf)
            } else if matches_family("ubuntu") || matches_family("debian") {
                has_cmd("apt-get").then_some(PackageManager::Apt)
            } else if matches_family("suse")
                || matches_family("opensuse")
                || id_str.starts_with("opensuse")
                || id_str == "sles"
            {
                has_cmd("zypper").then_some(PackageManager::Zypper)
            } else {
                None
            };

            let fallback_pm = preferred_pm.or_else(|| {
                [
                    ("pacman", PackageManager::Pacman),
                    ("dnf", PackageManager::Dnf),
                    ("apt-get", PackageManager::Apt),
                    ("zypper", PackageManager::Zypper),
                ]
                .into_iter()
                .find_map(|(cmd, pm)| has_cmd(cmd).then_some(pm))
            });

            let note = if !prebuilt_binary_supported {
                Some(format!(
                    "No precompiled Linux binary is published for {arch}. Use build.sh from source where supported."
                ))
            } else if fallback_pm.is_none() {
                Some("No supported package manager (pacman, dnf, apt-get, zypper) was detected; use Manual Setup.".into())
            } else {
                None
            };

            PlatformProfile {
                os: "linux".into(),
                arch: arch.into(),
                distro_id,
                distro_pretty,
                package_manager: fallback_pm,
                prebuilt_binary_supported,
                platform_note: note,
                pipx_available,
            }
        }
        "macos" => PlatformProfile {
            os: "macos".into(),
            arch: arch.into(),
            distro_id: Some("macos".into()),
            distro_pretty: Some("macOS".into()),
            package_manager: has_cmd("brew").then_some(PackageManager::Homebrew),
            prebuilt_binary_supported: false,
            platform_note: Some(
                "Precompiled macOS binaries are unavailable and native macOS execution has not been validated; build from source with build.sh and install tools via Homebrew."
                    .into(),
            ),
            pipx_available,
        },
        other => PlatformProfile {
            os: other.into(),
            arch: arch.into(),
            distro_id: None,
            distro_pretty: None,
            package_manager: None,
            prebuilt_binary_supported: false,
            platform_note: Some(format!(
                "Platform {other}/{arch} does not ship a precompiled binary; build from source if supported."
            )),
            pipx_available,
        },
    }
}

pub fn detect_platform_profile() -> PlatformProfile {
    let os_release = std::fs::read_to_string("/etc/os-release").ok();
    platform_from_parts(
        std::env::consts::OS,
        std::env::consts::ARCH,
        os_release.as_deref(),
        |cmd| {
            matches!(
                resolve_executable_in_path(cmd, None),
                PathResolution::Found(_)
            )
        },
    )
}

pub fn current_process_is_elevated() -> bool {
    #[cfg(unix)]
    {
        unsafe { libc::geteuid() == 0 }
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// Refreshes the current process `PATH` so newly installed tools (especially via WinGet) are discovered without restarting.
pub async fn refresh_process_path() -> bool {
    #[cfg(windows)]
    {
        let mut collected: Vec<String> = Vec::new();
        for key in [
            r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
            r"HKCU\Environment",
        ] {
            let mut cmd = Command::new("reg");
            cmd.args(["query", key, "/v", "Path"]).kill_on_drop(true);
            if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(5), cmd.output()).await {
                if out.status.success() {
                    let stdout = String::from_utf8_lossy(&out.stdout);
                    for line in stdout.lines() {
                        if let Some(idx) =
                            line.find("REG_EXPAND_SZ").or_else(|| line.find("REG_SZ"))
                        {
                            let value = line[idx..]
                                .split_whitespace()
                                .skip(1)
                                .collect::<Vec<_>>()
                                .join(" ");
                            if !value.trim().is_empty() {
                                collected.push(expand_windows_env_vars(&value));
                            }
                        }
                    }
                }
            }
        }
        // Also ensure common per-user shims (WinGet Links, Deno bin, ProTube bin) are checked
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let winget_links = PathBuf::from(&local)
                .join("Microsoft")
                .join("WinGet")
                .join("Links");
            if winget_links.is_dir() {
                collected.push(winget_links.to_string_lossy().to_string());
            }
        }
        if let Some(home) = dirs::home_dir() {
            for candidate in [
                home.join(".deno").join("bin"),
                home.join(".local").join("bin"),
            ] {
                if candidate.is_dir() {
                    collected.push(candidate.to_string_lossy().to_string());
                }
            }
        }

        if collected.is_empty() {
            return false;
        }

        let current = std::env::var_os("PATH").unwrap_or_default();
        let mut merged: Vec<PathBuf> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for chunk in collected {
            for part in std::env::split_paths(OsStr::new(&chunk)) {
                let norm = part.to_string_lossy().to_ascii_lowercase();
                if !norm.is_empty() && seen.insert(norm) {
                    merged.push(part);
                }
            }
        }
        for part in std::env::split_paths(&current) {
            let norm = part.to_string_lossy().to_ascii_lowercase();
            if !norm.is_empty() && seen.insert(norm) {
                merged.push(part);
            }
        }
        if let Ok(joined) = std::env::join_paths(merged) {
            std::env::set_var("PATH", joined);
            return true;
        }
        false
    }
    #[cfg(not(windows))]
    {
        let current = std::env::var_os("PATH").unwrap_or_default();
        let mut merged: Vec<PathBuf> = std::env::split_paths(&current).collect();
        let mut seen: HashSet<PathBuf> = merged.iter().cloned().collect();
        let mut added = false;
        if let Some(home) = dirs::home_dir() {
            for candidate in [home.join(".local/bin"), home.join(".deno/bin")] {
                if candidate.is_dir() && seen.insert(candidate.clone()) {
                    merged.push(candidate);
                    added = true;
                }
            }
        }
        if added {
            if let Ok(joined) = std::env::join_paths(merged) {
                std::env::set_var("PATH", joined);
            }
        }
        added
    }
}

#[cfg(windows)]
fn expand_windows_env_vars(raw: &str) -> String {
    let mut out = raw.to_string();
    for (token, env_key) in [
        ("%SystemRoot%", "SystemRoot"),
        ("%SYSTEMROOT%", "SystemRoot"),
        ("%USERPROFILE%", "USERPROFILE"),
        ("%LOCALAPPDATA%", "LOCALAPPDATA"),
        ("%APPDATA%", "APPDATA"),
        ("%ProgramFiles%", "ProgramFiles"),
        ("%ProgramFiles(x86)%", "ProgramFiles(x86)"),
    ] {
        if out.contains(token) {
            if let Ok(val) = std::env::var(env_key) {
                out = out.replace(token, &val);
            }
        }
    }
    out
}

async fn real_probe(command: &'static str, args: &'static [&'static str]) -> ProbeOutcome {
    let resolved = match resolve_executable_in_path(command, None) {
        PathResolution::Missing => return ProbeOutcome::Missing,
        PathResolution::Inaccessible(p, reason) => {
            return ProbeOutcome::Inaccessible {
                executable_path: Some(display_path(&p.to_string_lossy())),
                reason,
            };
        }
        PathResolution::Found(p) => p,
    };
    let display_exe = Some(display_path(&resolved.to_string_lossy()));
    let mut cmd = Command::new(&resolved);
    cmd.args(args).kill_on_drop(true);
    let out = match tokio::time::timeout(Duration::from_secs(8), cmd.output()).await {
        Ok(Ok(o)) => o,
        Ok(Err(e)) => {
            return ProbeOutcome::Inaccessible {
                executable_path: display_exe,
                reason: format!("Failed to launch binary: {e}"),
            };
        }
        Err(_) => {
            return ProbeOutcome::Inaccessible {
                executable_path: display_exe,
                reason: "Executable timed out after 8s".to_string(),
            };
        }
    };
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    ProbeOutcome::Executed {
        success: out.status.success(),
        output: text,
        executable_path: display_exe,
    }
}

pub fn extract_version_token(text: &str) -> Option<String> {
    text.split_whitespace().find_map(|part| {
        let cleaned = part.trim_start_matches(['v', 'V', 'n']);
        let values: Vec<u32> = cleaned
            .split(['.', '-'])
            .take(3)
            .map(str::parse)
            .collect::<std::result::Result<_, _>>()
            .ok()?;
        (values.len() >= 2).then(|| cleaned.to_string())
    })
}

pub fn version_at_least(text: &str, minimum: &[u32]) -> bool {
    text.split_whitespace()
        .filter_map(|part| {
            let part = part.trim_start_matches(['v', 'V', 'n']);
            let values: Vec<u32> = part
                .split(['.', '-'])
                .take(3)
                .map(str::parse)
                .collect::<std::result::Result<_, _>>()
                .ok()?;
            (values.len() >= 2).then_some(values)
        })
        .any(|values| values.as_slice() >= minimum)
}

fn evaluate_tool_probe(
    name: &str,
    feature: &str,
    minimum: &[u32],
    minimum_display: &str,
    outcome: ProbeOutcome,
) -> Dependency {
    match outcome {
        ProbeOutcome::Missing => Dependency {
            name: name.to_string(),
            ready: false,
            state: DependencyState::Missing,
            required: true,
            minimum_version: minimum_display.to_string(),
            installed_version: None,
            executable_path: None,
            detail: "Not found on PATH.".to_string(),
            feature: feature.to_string(),
        },
        ProbeOutcome::Inaccessible {
            executable_path,
            reason,
        } => Dependency {
            name: name.to_string(),
            ready: false,
            state: DependencyState::Inaccessible,
            required: true,
            minimum_version: minimum_display.to_string(),
            installed_version: None,
            executable_path,
            detail: reason,
            feature: feature.to_string(),
        },
        ProbeOutcome::Executed {
            success,
            output,
            executable_path,
        } => {
            let first_line = output.lines().next().unwrap_or("").trim().to_string();
            let installed = extract_version_token(&output);
            if !success {
                return Dependency {
                    name: name.to_string(),
                    ready: false,
                    state: DependencyState::Inaccessible,
                    required: true,
                    minimum_version: minimum_display.to_string(),
                    installed_version: installed,
                    executable_path,
                    detail: if first_line.is_empty() {
                        "Executable exited with non-zero status during version check.".to_string()
                    } else {
                        first_line
                    },
                    feature: feature.to_string(),
                };
            }
            if version_at_least(&output, minimum) {
                Dependency {
                    name: name.to_string(),
                    ready: true,
                    state: DependencyState::Installed,
                    required: true,
                    minimum_version: minimum_display.to_string(),
                    installed_version: installed,
                    executable_path,
                    detail: first_line,
                    feature: feature.to_string(),
                }
            } else {
                Dependency {
                    name: name.to_string(),
                    ready: false,
                    state: DependencyState::Incompatible,
                    required: true,
                    minimum_version: minimum_display.to_string(),
                    installed_version: installed.clone(),
                    executable_path,
                    detail: format!(
                        "Found {}, requires >= {} ({})",
                        installed.as_deref().unwrap_or("unknown version"),
                        minimum_display,
                        first_line
                    ),
                    feature: feature.to_string(),
                }
            }
        }
    }
}

pub async fn evaluate_dependencies<F>(probe_fn: F) -> Vec<Dependency>
where
    F: Fn(&'static str, &'static [&'static str]) -> ProbeFuture,
{
    let (yt, ff, probe, deno, gdl) = tokio::join!(
        probe_fn("yt-dlp", &["--version"]),
        probe_fn("ffmpeg", &["-version"]),
        probe_fn("ffprobe", &["-version"]),
        probe_fn("deno", &["--version"]),
        probe_fn("gallery-dl", &["--version"]),
    );

    let yt_dep = evaluate_tool_probe("yt-dlp", "downloads", MIN_YTDLP_VERSION, "2025.11.12", yt);
    let ff_dep = evaluate_tool_probe("ffmpeg", "media processing", MIN_FFMPEG_VERSION, "4.4", ff);
    let probe_dep = evaluate_tool_probe(
        "ffprobe",
        "media verification",
        MIN_FFPROBE_VERSION,
        "4.4",
        probe,
    );
    let deno_dep = evaluate_tool_probe(
        "deno",
        "YouTube JavaScript",
        MIN_DENO_VERSION,
        "2.3.0",
        deno,
    );
    let gdl_dep = evaluate_tool_probe(
        "gallery-dl",
        "Instagram extraction",
        MIN_GALLERY_DL_VERSION,
        "1.32.20",
        gdl,
    );

    // Inspect local yt-dlp component inventory without network access (--no-remote-components).
    let ejs_dep = if yt_dep.state != DependencyState::Installed {
        Dependency {
            name: "yt-dlp-ejs".to_string(),
            ready: false,
            state: DependencyState::Unverified,
            required: true,
            minimum_version: "local bundled/package".to_string(),
            installed_version: None,
            executable_path: yt_dep.executable_path.clone(),
            detail: "Cannot verify local yt-dlp-ejs until a compatible yt-dlp is installed."
                .to_string(),
            feature: "YouTube JavaScript".to_string(),
        }
    } else {
        match probe_fn(
            "yt-dlp",
            &[
                "--ignore-config",
                "--no-remote-components",
                "--verbose",
                "--simulate",
            ],
        )
        .await
        {
            ProbeOutcome::Executed {
                output,
                executable_path,
                ..
            } => {
                if let Some(ejs_ver) = extract_ytdlp_ejs_version(&output) {
                    Dependency {
                        name: "yt-dlp-ejs".to_string(),
                        ready: true,
                        state: DependencyState::Installed,
                        required: true,
                        minimum_version: "local bundled/package".to_string(),
                        installed_version: Some(ejs_ver.clone()),
                        executable_path: executable_path.or_else(|| yt_dep.executable_path.clone()),
                        detail: format!("Verified local {ejs_ver} (--no-remote-components)"),
                        feature: "YouTube JavaScript".to_string(),
                    }
                } else if output.trim().is_empty() {
                    Dependency {
                        name: "yt-dlp-ejs".to_string(),
                        ready: false,
                        state: DependencyState::Unverified,
                        required: true,
                        minimum_version: "local bundled/package".to_string(),
                        installed_version: None,
                        executable_path: yt_dep.executable_path.clone(),
                        detail: "yt-dlp inventory produced no output; local yt-dlp-ejs could not be verified."
                            .to_string(),
                        feature: "YouTube JavaScript".to_string(),
                    }
                } else {
                    Dependency {
                        name: "yt-dlp-ejs".to_string(),
                        ready: false,
                        state: DependencyState::Missing,
                        required: true,
                        minimum_version: "local bundled/package".to_string(),
                        installed_version: None,
                        executable_path: yt_dep.executable_path.clone(),
                        detail: "yt_dlp_ejs was not found in yt-dlp's local inventory. Install bundled official yt-dlp or yt-dlp-ejs; remote components stay disabled."
                            .to_string(),
                        feature: "YouTube JavaScript".to_string(),
                    }
                }
            }
            ProbeOutcome::Missing => Dependency {
                name: "yt-dlp-ejs".to_string(),
                ready: false,
                state: DependencyState::Unverified,
                required: true,
                minimum_version: "local bundled/package".to_string(),
                installed_version: None,
                executable_path: None,
                detail: "yt-dlp disappeared before yt-dlp-ejs inventory check.".to_string(),
                feature: "YouTube JavaScript".to_string(),
            },
            ProbeOutcome::Inaccessible {
                executable_path,
                reason,
            } => Dependency {
                name: "yt-dlp-ejs".to_string(),
                ready: false,
                state: DependencyState::Unverified,
                required: true,
                minimum_version: "local bundled/package".to_string(),
                installed_version: None,
                executable_path,
                detail: format!("Local inventory check could not execute ({reason})."),
                feature: "YouTube JavaScript".to_string(),
            },
        }
    };

    vec![yt_dep, ff_dep, probe_dep, deno_dep, ejs_dep, gdl_dep]
}

fn extract_ytdlp_ejs_version(inventory: &str) -> Option<String> {
    inventory.split_whitespace().find_map(|tok| {
        let trimmed = tok
            .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-' && c != '.');
        trimmed.contains("yt_dlp_ejs-").then(|| trimmed.to_string())
    })
}

pub async fn check() -> Vec<Dependency> {
    evaluate_dependencies(|cmd, args| Box::pin(real_probe(cmd, args))).await
}

pub fn format_shell_display(program: &str, args: &[String]) -> String {
    let mut parts = Vec::with_capacity(args.len() + 1);
    parts.push(program.to_string());
    for arg in args {
        if arg.is_empty()
            || arg.contains(|c: char| {
                c.is_whitespace() || matches!(c, '\'' | '"' | '$' | '&' | '|' | ';')
            })
        {
            parts.push(format!("'{}'", arg.replace('\'', "'\\''")));
        } else {
            parts.push(arg.clone());
        }
    }
    parts.join(" ")
}

pub fn compute_dependencies_fingerprint(deps: &[Dependency]) -> String {
    let mut parts: Vec<String> = deps
        .iter()
        .filter(|d| !d.ready)
        .map(|d| format!("{}:{:?}", d.name, d.state))
        .collect();
    parts.sort();
    parts.join("|")
}

pub fn build_setup_plan(
    platform: &PlatformProfile,
    deps: &[Dependency],
    is_elevated: bool,
) -> SetupPlan {
    let missing_or_incompatible: Vec<String> = deps
        .iter()
        .filter(|d| !d.ready)
        .map(|d| d.name.clone())
        .collect();

    if missing_or_incompatible.is_empty() {
        return SetupPlan {
            platform: platform.clone(),
            missing_or_incompatible,
            commands: vec![],
            manual_steps: vec![],
            warnings: vec![],
            can_auto_install: false,
        };
    }

    let need_ytdlp = missing_or_incompatible.iter().any(|n| n == "yt-dlp");
    let need_ejs = missing_or_incompatible.iter().any(|n| n == "yt-dlp-ejs");
    let need_ffmpeg = missing_or_incompatible
        .iter()
        .any(|n| n == "ffmpeg" || n == "ffprobe");
    let need_deno = missing_or_incompatible.iter().any(|n| n == "deno");
    let gdl_dep = deps.iter().find(|d| d.name == "gallery-dl");
    let need_gdl = missing_or_incompatible.iter().any(|n| n == "gallery-dl");
    let gdl_incompatible = gdl_dep.is_some_and(|d| d.state == DependencyState::Incompatible);

    let mut commands = Vec::new();
    let mut manual_steps = Vec::new();
    let mut warnings = Vec::new();

    match platform.package_manager {
        Some(PackageManager::Winget) => {
            let mut ids: BTreeSet<&'static str> = BTreeSet::new();
            if need_ytdlp || need_ejs {
                ids.insert("yt-dlp.yt-dlp");
            }
            if need_ffmpeg {
                ids.insert("Gyan.FFmpeg");
            }
            if need_deno {
                ids.insert("DenoLand.Deno");
            }
            if need_gdl {
                ids.insert("mikf.gallery-dl");
            }
            for id in ids {
                let args = vec![
                    "install".into(),
                    "--id".into(),
                    id.into(),
                    "--exact".into(),
                    "--accept-source-agreements".into(),
                    "--accept-package-agreements".into(),
                ];
                let display = format_shell_display("winget", &args);
                manual_steps.push(display.clone());
                commands.push(SetupCommand {
                    program: "winget".into(),
                    args,
                    display,
                    requires_privilege: false,
                    description: format!("Install/upgrade {id} via WinGet"),
                });
            }
            if need_ejs && !need_ytdlp {
                warnings.push(
                    "yt-dlp-ejs requires an official bundled yt-dlp build (yt-dlp.yt-dlp >= 2025.11.12)."
                        .into(),
                );
            }
            if need_gdl {
                warnings.push(
                    "WinGet mikf.gallery-dl provides gallery-dl without requiring a separate Python installation; Codeberg releases also provide standalone assets: https://codeberg.org/mikf/gallery-dl/releases"
                        .into(),
                );
            }
        }
        Some(PackageManager::Pacman) => {
            let mut pkgs: BTreeSet<&'static str> = BTreeSet::new();
            if need_ytdlp {
                pkgs.insert("yt-dlp");
            }
            if need_ejs {
                pkgs.insert("yt-dlp-ejs");
            }
            if need_ffmpeg {
                pkgs.insert("ffmpeg");
            }
            if need_deno {
                pkgs.insert("deno");
            }
            if need_gdl {
                pkgs.insert("gallery-dl");
            }
            let (program, args) = privileged_cmd(
                is_elevated,
                "pacman",
                std::iter::once("-S")
                    .chain(std::iter::once("--needed"))
                    .chain(std::iter::once("--"))
                    .chain(pkgs.iter().copied())
                    .map(String::from)
                    .collect(),
            );
            let display = format_shell_display(&program, &args);
            manual_steps.push(display.clone());
            commands.push(SetupCommand {
                program,
                args,
                display,
                requires_privilege: !is_elevated,
                description: "Install missing dependencies via Pacman".into(),
            });
        }
        Some(PackageManager::Dnf) => {
            let mut pkgs: BTreeSet<&'static str> = BTreeSet::new();
            if need_ytdlp {
                pkgs.insert("yt-dlp");
            }
            if need_ffmpeg {
                pkgs.insert("ffmpeg");
            }
            if need_gdl && !platform.pipx_available {
                pkgs.insert("pipx");
            }
            if !pkgs.is_empty() {
                let (program, args) = privileged_cmd(
                    is_elevated,
                    "dnf",
                    std::iter::once("install")
                        .chain(std::iter::once("-y"))
                        .chain(std::iter::once("--"))
                        .chain(pkgs.iter().copied())
                        .map(String::from)
                        .collect(),
                );
                let display = format_shell_display(&program, &args);
                manual_steps.push(display.clone());
                commands.push(SetupCommand {
                    program,
                    args,
                    display,
                    requires_privilege: !is_elevated,
                    description: "Install available Fedora packages via DNF".into(),
                });
            }
            if need_gdl {
                let args = vec![
                    if gdl_incompatible {
                        "upgrade"
                    } else {
                        "install"
                    }
                    .into(),
                    "gallery-dl".into(),
                ];
                let disp = format_shell_display("pipx", &args);
                manual_steps.push(disp.clone());
                commands.push(SetupCommand {
                    program: "pipx".into(),
                    args,
                    display: disp,
                    requires_privilege: false,
                    description: "Install/upgrade gallery-dl in an isolated pipx environment"
                        .into(),
                });
                warnings.push(
                    "Fedora base repos omit gallery-dl; ProTube uses isolated pipx (never system-wide pip --break-system-packages). Official upstream releases: https://codeberg.org/mikf/gallery-dl/releases"
                        .into(),
                );
            }
            if need_ffmpeg {
                warnings.push(
                    "If Fedora's default repositories omit full codecs, enable RPM Fusion (free) for FFmpeg."
                        .into(),
                );
            }
            if need_deno {
                warnings.push(
                    "Fedora standard repos may lack Deno >= 2.3.0; verify official Deno releases: https://github.com/denoland/deno/releases"
                        .into(),
                );
                manual_steps.push(
                    "Install Deno >= 2.3.0 from https://github.com/denoland/deno/releases into ~/.deno/bin or ~/.local/bin".into(),
                );
            }
            if need_ejs {
                warnings.push(
                    "Verify official bundled yt-dlp or yt-dlp-ejs: https://github.com/yt-dlp/yt-dlp/wiki/EJS"
                        .into(),
                );
                manual_steps.push(
                    "Install official bundled yt-dlp (>= 2025.11.12) from https://github.com/yt-dlp/yt-dlp/releases into ~/.local/bin/yt-dlp".into(),
                );
            }
        }
        Some(PackageManager::Apt) => {
            let mut pkgs: BTreeSet<&'static str> = BTreeSet::new();
            if need_ffmpeg {
                pkgs.insert("ffmpeg");
            }
            if need_ytdlp {
                pkgs.insert("yt-dlp");
            }
            if need_gdl && !gdl_incompatible && !platform.pipx_available {
                pkgs.insert("pipx");
            }
            if !pkgs.is_empty() {
                let (upd_prog, upd_args) =
                    privileged_cmd(is_elevated, "apt-get", vec!["update".into()]);
                let upd_disp = format_shell_display(&upd_prog, &upd_args);
                commands.push(SetupCommand {
                    program: upd_prog,
                    args: upd_args,
                    display: upd_disp,
                    requires_privilege: !is_elevated,
                    description: "Refresh APT package index".into(),
                });
                let (prog, args) = privileged_cmd(
                    is_elevated,
                    "apt-get",
                    std::iter::once("install")
                        .chain(std::iter::once("-y"))
                        .chain(std::iter::once("--"))
                        .chain(pkgs.iter().copied())
                        .map(String::from)
                        .collect(),
                );
                let disp = format_shell_display(&prog, &args);
                manual_steps.push(format!("sudo apt-get update && {disp}"));
                commands.push(SetupCommand {
                    program: prog,
                    args,
                    display: disp,
                    requires_privilege: !is_elevated,
                    description: "Install available Debian/Ubuntu packages via APT".into(),
                });
            }
            if need_gdl {
                if !gdl_incompatible && !platform.pipx_available {
                    let pipx_args = vec!["install".into(), "gallery-dl".into()];
                    let pipx_disp = format_shell_display("pipx", &pipx_args);
                    manual_steps.push(pipx_disp.clone());
                    commands.push(SetupCommand {
                        program: "pipx".into(),
                        args: pipx_args,
                        display: pipx_disp,
                        requires_privilege: false,
                        description: "Install current gallery-dl via isolated pipx".into(),
                    });
                } else {
                    let sub = if gdl_incompatible && !platform.pipx_available {
                        manual_steps.push(
                            "sudo apt-get install -y -- pipx && pipx install --force gallery-dl"
                                .into(),
                        );
                        None
                    } else {
                        Some(if gdl_incompatible {
                            "upgrade"
                        } else {
                            "install"
                        })
                    };
                    if let Some(subcmd) = sub {
                        let pipx_args = vec![subcmd.into(), "gallery-dl".into()];
                        let pipx_disp = format_shell_display("pipx", &pipx_args);
                        manual_steps.push(pipx_disp.clone());
                        commands.push(SetupCommand {
                            program: "pipx".into(),
                            args: pipx_args,
                            display: pipx_disp,
                            requires_privilege: false,
                            description: "Install/upgrade gallery-dl via isolated pipx".into(),
                        });
                    }
                }
                warnings.push(
                    "Debian/Ubuntu APT packages may lag behind gallery-dl >= 1.32.20 needed for Instagram carousels & /share/ links; isolated pipx or official Codeberg releases are recommended."
                        .into(),
                );
            }
            if need_ytdlp || need_ejs {
                warnings.push(
                    "Ubuntu/Debian distro yt-dlp packages are frequently older than 2025.11.12 or omit local yt-dlp-ejs; use an official bundled release if outdated."
                        .into(),
                );
                manual_steps.push(
                    "Official yt-dlp binary (with bundled EJS): https://github.com/yt-dlp/yt-dlp/releases/latest -> ~/.local/bin/yt-dlp"
                        .into(),
                );
            }
            if need_deno {
                warnings.push(
                    "Debian/Ubuntu APT does not ship Deno >= 2.3.0; download official Deno binary into ~/.deno/bin or ~/.local/bin."
                        .into(),
                );
                manual_steps.push(
                    "Official Deno >= 2.3.0 releases: https://github.com/denoland/deno/releases"
                        .into(),
                );
            }
        }
        Some(PackageManager::Zypper) => {
            let mut pkgs: BTreeSet<&'static str> = BTreeSet::new();
            if need_ytdlp {
                pkgs.insert("yt-dlp");
            }
            if need_ffmpeg {
                pkgs.insert("ffmpeg");
            }
            if need_deno {
                pkgs.insert("deno");
            }
            if need_gdl {
                if gdl_incompatible {
                    if !platform.pipx_available {
                        pkgs.insert("python3-pipx");
                    }
                } else {
                    pkgs.insert("gallery-dl");
                }
            }
            if !pkgs.is_empty() {
                let (prog, args) = privileged_cmd(
                    is_elevated,
                    "zypper",
                    std::iter::once("install")
                        .chain(std::iter::once("-y"))
                        .chain(std::iter::once("--"))
                        .chain(pkgs.iter().copied())
                        .map(String::from)
                        .collect(),
                );
                let disp = format_shell_display(&prog, &args);
                manual_steps.push(disp.clone());
                commands.push(SetupCommand {
                    program: prog,
                    args,
                    display: disp,
                    requires_privilege: !is_elevated,
                    description: "Install available openSUSE packages via Zypper".into(),
                });
            }
            if need_gdl && gdl_incompatible {
                let pipx_args = vec!["install".into(), "--force".into(), "gallery-dl".into()];
                let pipx_disp = format_shell_display("pipx", &pipx_args);
                manual_steps.push(pipx_disp.clone());
                commands.push(SetupCommand {
                    program: "pipx".into(),
                    args: pipx_args,
                    display: pipx_disp,
                    requires_privilege: false,
                    description: "Install current gallery-dl via isolated pipx".into(),
                });
            }
            if need_ejs {
                warnings.push(
                    "If openSUSE's yt-dlp package lacks local yt-dlp-ejs, use an official bundled yt-dlp release (https://github.com/yt-dlp/yt-dlp/wiki/EJS)."
                        .into(),
                );
                manual_steps.push(
                    "Official yt-dlp release: https://github.com/yt-dlp/yt-dlp/releases -> ~/.local/bin/yt-dlp".into(),
                );
            }
        }
        Some(PackageManager::Homebrew) => {
            let mut pkgs: BTreeSet<&'static str> = BTreeSet::new();
            if need_ytdlp {
                pkgs.insert("yt-dlp");
            }
            if need_ffmpeg {
                pkgs.insert("ffmpeg");
            }
            if need_deno {
                pkgs.insert("deno");
            }
            if need_gdl {
                pkgs.insert("gallery-dl");
            }
            if !pkgs.is_empty() {
                let args: Vec<String> = std::iter::once("install")
                    .chain(pkgs.iter().copied())
                    .map(String::from)
                    .collect();
                let disp = format_shell_display("brew", &args);
                manual_steps.push(disp.clone());
                commands.push(SetupCommand {
                    program: "brew".into(),
                    args,
                    display: disp,
                    requires_privilege: false,
                    description: "Install missing dependencies via Homebrew".into(),
                });
            }
            if need_ejs && !need_ytdlp {
                manual_steps
                    .push("brew upgrade yt-dlp  # ensure bundled/local EJS is current".into());
            }
            warnings.push(
                "Homebrew compatibility is provided for source builds; precompiled macOS ProTube binaries are not yet published."
                    .into(),
            );
        }
        None => {
            warnings.push(
                "No supported system package manager detected; install required tools manually from verified upstream sources."
                    .into(),
            );
            if platform.os == "windows" {
                manual_steps.push("winget install --id yt-dlp.yt-dlp --exact".into());
                manual_steps.push("winget install --id Gyan.FFmpeg --exact".into());
                manual_steps.push("winget install --id DenoLand.Deno --exact".into());
                manual_steps.push("winget install --id mikf.gallery-dl --exact".into());
            } else {
                manual_steps.push("yt-dlp (>= 2025.11.12, bundled EJS): https://github.com/yt-dlp/yt-dlp/releases".into());
                manual_steps
                    .push("ffmpeg / ffprobe (>= 4.4): https://ffmpeg.org/download.html".into());
                manual_steps
                    .push("deno (>= 2.3.0): https://github.com/denoland/deno/releases".into());
                manual_steps
                    .push("gallery-dl (>= 1.32.20): pipx install gallery-dl  OR  https://codeberg.org/mikf/gallery-dl/releases".into());
            }
        }
    }

    manual_steps
        .push("EJS troubleshooting guide: https://github.com/yt-dlp/yt-dlp/wiki/EJS".into());
    let can_auto_install = !commands.is_empty();

    SetupPlan {
        platform: platform.clone(),
        missing_or_incompatible,
        commands,
        manual_steps,
        warnings,
        can_auto_install,
    }
}

fn privileged_cmd(
    is_elevated: bool,
    program: &str,
    mut args: Vec<String>,
) -> (String, Vec<String>) {
    if is_elevated || cfg!(windows) {
        (program.to_string(), args)
    } else {
        let mut full = Vec::with_capacity(args.len() + 1);
        full.push(program.to_string());
        full.append(&mut args);
        ("sudo".to_string(), full)
    }
}

pub async fn build_report() -> DependencyReport {
    let platform = detect_platform_profile();
    let dependencies = check().await;
    let all_ready = dependencies.iter().all(|d| d.ready);
    let fingerprint = compute_dependencies_fingerprint(&dependencies);
    let setup_plan = build_setup_plan(&platform, &dependencies, current_process_is_elevated());
    let setup_lock_active = is_setup_lock_active(None);
    DependencyReport {
        platform,
        dependencies,
        all_ready,
        setup_plan,
        setup_lock_active,
        fingerprint,
    }
}

pub async fn execute_auto_setup_with<F, P, C>(
    plan: &SetupPlan,
    ctx: SetupExecutionContext<'_>,
    runner: &dyn CommandRunner,
    mut on_step: C,
    refresh_path_fn: P,
    recheck_fn: F,
) -> Result<DependencyReport>
where
    P: Fn() -> Pin<Box<dyn Future<Output = bool> + Send>>,
    F: Fn() -> Pin<Box<dyn Future<Output = Vec<Dependency>> + Send>>,
    C: FnMut(&str),
{
    if !plan.can_auto_install || plan.commands.is_empty() {
        bail!("Auto Setup has no executable package-manager commands for this environment. Use Manual Setup.");
    }

    let _lock = acquire_setup_lock(ctx.lock_path)?;

    for cmd in &plan.commands {
        if ctx.cancel_rx.as_ref().is_some_and(|rx| *rx.borrow()) {
            bail!("Setup cancelled.");
        }
        if cmd.requires_privilege && !ctx.interactive_tty {
            bail!(
                "Refusing privileged command `{}` in a non-interactive terminal. Run `{}` directly in an interactive terminal or install manually.",
                cmd.display,
                cmd.display
            );
        }
        on_step(&format!("Running: {}", cmd.display));
        let (code, output) = runner
            .run_command(&cmd.program, &cmd.args, Duration::from_secs(600))
            .await?;
        if code != 0 {
            let tail = output
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("unknown error");
            bail!(
                "Command `{}` exited with status {code}: {tail}",
                cmd.display
            );
        }
    }

    on_step("Refreshing executable PATH discovery");
    let _ = refresh_path_fn().await;

    on_step("Verifying installed dependencies");
    let dependencies = recheck_fn().await;
    let all_ready = dependencies.iter().all(|d| d.ready);
    let fingerprint = compute_dependencies_fingerprint(&dependencies);
    let updated_plan =
        build_setup_plan(&plan.platform, &dependencies, current_process_is_elevated());

    Ok(DependencyReport {
        platform: plan.platform.clone(),
        dependencies,
        all_ready,
        setup_plan: updated_plan,
        setup_lock_active: false,
        fingerprint,
    })
}

pub fn missing_for_source_from(
    source: crate::models::InputKind,
    deps: &[Dependency],
) -> Vec<String> {
    let youtube = matches!(
        source,
        crate::models::InputKind::YoutubeVideo
            | crate::models::InputKind::YoutubeMusic
            | crate::models::InputKind::YoutubePlaylist
    );
    deps.iter()
        .filter(|d| {
            !d.ready
                && match d.name.as_str() {
                    "deno" | "yt-dlp-ejs" => youtube,
                    // Do not unnecessarily block YouTube, X, or single-media native Instagram paths solely for missing gallery-dl.
                    "gallery-dl" => false,
                    _ => true,
                }
        })
        .map(|d| format!("{} ({})", d.name, d.state.label()))
        .collect()
}

pub async fn require_for_source(source: crate::models::InputKind) -> Result<()> {
    let deps = check().await;
    let missing = missing_for_source_from(source, &deps);
    if !missing.is_empty() {
        bail!(
            "Missing or incompatible requirements: {}. Run `protube setup` or `protube --doctor`.",
            missing.join(", ")
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    fn ok_probe(out: &str, path: &str) -> ProbeOutcome {
        ProbeOutcome::Executed {
            success: true,
            output: out.into(),
            executable_path: Some(path.into()),
        }
    }

    #[tokio::test]
    async fn all_installed_verifies_all_six_dependencies() {
        let deps = evaluate_dependencies(|cmd, args| {
            let res = match (cmd, args.first().copied()) {
                ("yt-dlp", Some("--version")) => ok_probe("2025.12.01\n", "/usr/bin/yt-dlp"),
                ("ffmpeg", Some("-version")) => ok_probe("ffmpeg version 7.1\n", "/usr/bin/ffmpeg"),
                ("ffprobe", Some("-version")) => {
                    ok_probe("ffprobe version 7.1\n", "/usr/bin/ffprobe")
                }
                ("deno", Some("--version")) => ok_probe("deno 2.3.5 (stable)\n", "/usr/bin/deno"),
                ("yt-dlp", Some("--ignore-config")) => {
                    ok_probe("[debug] yt_dlp_ejs-0.3.2 present\n", "/usr/bin/yt-dlp")
                }
                ("gallery-dl", Some("--version")) => ok_probe("1.32.22\n", "/usr/bin/gallery-dl"),
                _ => ProbeOutcome::Missing,
            };
            Box::pin(async move { res })
        })
        .await;

        assert_eq!(deps.len(), 6);
        assert!(deps
            .iter()
            .all(|d| d.ready && d.state == DependencyState::Installed));
    }

    #[tokio::test]
    async fn gallery_dl_missing_or_old_does_not_block_youtube_or_x() {
        let deps = evaluate_dependencies(|cmd, args| {
            let res = match (cmd, args.first().copied()) {
                ("yt-dlp", Some("--version")) => ok_probe("2025.12.01\n", "/usr/bin/yt-dlp"),
                ("ffmpeg", Some("-version")) => ok_probe("ffmpeg version 7.1\n", "/usr/bin/ffmpeg"),
                ("ffprobe", Some("-version")) => {
                    ok_probe("ffprobe version 7.1\n", "/usr/bin/ffprobe")
                }
                ("deno", Some("--version")) => ok_probe("deno 2.3.5\n", "/usr/bin/deno"),
                ("yt-dlp", Some("--ignore-config")) => {
                    ok_probe("[debug] yt_dlp_ejs-0.9.0\n", "/usr/bin/yt-dlp")
                }
                ("gallery-dl", Some("--version")) => ok_probe("1.29.7\n", "/usr/bin/gallery-dl"),
                _ => ProbeOutcome::Missing,
            };
            Box::pin(async move { res })
        })
        .await;
        let gdl = deps.iter().find(|d| d.name == "gallery-dl").unwrap();
        assert_eq!(gdl.state, DependencyState::Incompatible);
        assert!(!gdl.ready);
        assert!(missing_for_source_from(crate::models::InputKind::YoutubeVideo, &deps).is_empty());
        assert!(missing_for_source_from(crate::models::InputKind::Twitter, &deps).is_empty());
    }

    #[tokio::test]
    async fn missing_deno_and_old_version_and_unverified_ejs_are_distinguished() {
        let deps = evaluate_dependencies(|cmd, args| {
            let res = match (cmd, args.first().copied()) {
                ("yt-dlp", Some("--version")) => ok_probe("2024.01.01\n", "C:\\yt-dlp.exe"),
                ("ffmpeg", Some("-version")) => ok_probe("ffmpeg version 6.1\n", "C:\\ffmpeg.exe"),
                ("ffprobe", Some("-version")) => {
                    ok_probe("ffprobe version 6.1\n", "C:\\ffprobe.exe")
                }
                ("deno", Some("--version")) => ProbeOutcome::Missing,
                _ => ProbeOutcome::Missing,
            };
            Box::pin(async move { res })
        })
        .await;

        let by_name: HashMap<&str, &Dependency> =
            deps.iter().map(|d| (d.name.as_str(), d)).collect();
        assert_eq!(by_name["yt-dlp"].state, DependencyState::Incompatible);
        assert_eq!(by_name["ffmpeg"].state, DependencyState::Installed);
        assert_eq!(by_name["ffprobe"].state, DependencyState::Installed);
        assert_eq!(by_name["deno"].state, DependencyState::Missing);
        assert_eq!(by_name["yt-dlp-ejs"].state, DependencyState::Unverified);
    }

    #[tokio::test]
    async fn missing_ejs_in_non_empty_inventory_is_not_marked_installed() {
        let deps = evaluate_dependencies(|cmd, args| {
            let res = match (cmd, args.first().copied()) {
                ("yt-dlp", Some("--version")) => ok_probe("2025.12.01\n", "/usr/bin/yt-dlp"),
                ("ffmpeg", Some("-version")) => ok_probe("ffmpeg version 7.0\n", "/usr/bin/ffmpeg"),
                ("ffprobe", Some("-version")) => {
                    ok_probe("ffprobe version 7.0\n", "/usr/bin/ffprobe")
                }
                ("deno", Some("--version")) => ok_probe("deno 2.3.1\n", "/usr/bin/deno"),
                ("yt-dlp", Some("--ignore-config")) => ok_probe(
                    "[debug] yt-dlp config loaded\nUsage: yt-dlp [OPTIONS]\n",
                    "/usr/bin/yt-dlp",
                ),
                _ => ProbeOutcome::Missing,
            };
            Box::pin(async move { res })
        })
        .await;

        let ejs = deps.iter().find(|d| d.name == "yt-dlp-ejs").unwrap();
        assert!(!ejs.ready);
        assert_eq!(ejs.state, DependencyState::Missing);
    }

    #[tokio::test]
    async fn inaccessible_executable_is_reported() {
        let deps = evaluate_dependencies(|cmd, _| {
            let res = if cmd == "ffmpeg" {
                ProbeOutcome::Inaccessible {
                    executable_path: Some("/bad/ffmpeg".into()),
                    reason: "File exists on PATH without execute permissions".into(),
                }
            } else {
                ProbeOutcome::Missing
            };
            Box::pin(async move { res })
        })
        .await;
        let ff = deps.iter().find(|d| d.name == "ffmpeg").unwrap();
        assert_eq!(ff.state, DependencyState::Inaccessible);
        assert!(!ff.ready);
    }

    #[test]
    fn platform_detection_and_manual_commands_cover_all_supported_systems() {
        let win = platform_from_parts("windows", "x86_64", None, |c| c == "winget");
        assert_eq!(win.package_manager, Some(PackageManager::Winget));
        assert!(win.prebuilt_binary_supported);

        let arch = platform_from_parts(
            "linux",
            "x86_64",
            Some("ID=cachyos\nID_LIKE=arch\nPRETTY_NAME=\"CachyOS\"\n"),
            |c| c == "pacman",
        );
        assert_eq!(arch.package_manager, Some(PackageManager::Pacman));

        let fed = platform_from_parts("linux", "x86_64", Some("ID=fedora\n"), |c| c == "dnf");
        assert_eq!(fed.package_manager, Some(PackageManager::Dnf));

        let deb = platform_from_parts(
            "linux",
            "x86_64",
            Some("ID=ubuntu\nID_LIKE=debian\n"),
            |c| c == "apt-get",
        );
        assert_eq!(deb.package_manager, Some(PackageManager::Apt));

        let suse = platform_from_parts(
            "linux",
            "x86_64",
            Some("ID=\"opensuse-tumbleweed\"\n"),
            |c| c == "zypper",
        );
        assert_eq!(suse.package_manager, Some(PackageManager::Zypper));

        let mac = platform_from_parts("macos", "aarch64", None, |c| c == "brew");
        assert_eq!(mac.package_manager, Some(PackageManager::Homebrew));
        assert!(!mac.prebuilt_binary_supported);

        // Missing only Deno on Windows after upgrade from v0.1.3 must NOT add Rust/Node/CMake or duplicate FFmpeg
        let missing_deno = vec![
            Dependency {
                name: "yt-dlp".into(),
                ready: true,
                state: DependencyState::Installed,
                required: true,
                minimum_version: "2025.11.12".into(),
                installed_version: Some("2025.12.01".into()),
                executable_path: Some("C:\\yt-dlp.exe".into()),
                detail: "2025.12.01".into(),
                feature: "downloads".into(),
            },
            Dependency {
                name: "deno".into(),
                ready: false,
                state: DependencyState::Missing,
                required: true,
                minimum_version: "2.3.0".into(),
                installed_version: None,
                executable_path: None,
                detail: "Missing".into(),
                feature: "YouTube JavaScript".into(),
            },
        ];
        let plan = build_setup_plan(&win, &missing_deno, false);
        assert_eq!(plan.commands.len(), 1);
        assert!(plan.commands[0].display.contains("DenoLand.Deno"));
        assert!(!plan.commands[0].display.contains("Rust"));
        assert!(!plan.commands[0].display.contains("Node"));

        // Missing only gallery-dl across Windows, Arch, Fedora (pipx), Debian/Ubuntu, openSUSE, macOS
        let missing_gdl = vec![Dependency {
            name: "gallery-dl".into(),
            ready: false,
            state: DependencyState::Missing,
            required: true,
            minimum_version: "1.32.20".into(),
            installed_version: None,
            executable_path: None,
            detail: "Not found on PATH.".into(),
            feature: "Instagram extraction".into(),
        }];
        let win_gdl = build_setup_plan(&win, &missing_gdl, false);
        assert!(win_gdl
            .commands
            .iter()
            .any(|c| c.display.contains("mikf.gallery-dl")));
        let arch_gdl = build_setup_plan(&arch, &missing_gdl, false);
        assert!(arch_gdl.commands[0].display.contains("gallery-dl"));
        let fed_with_pipx = platform_from_parts("linux", "x86_64", Some("ID=fedora\n"), |c| {
            c == "dnf" || c == "pipx"
        });
        let fed_gdl = build_setup_plan(&fed_with_pipx, &missing_gdl, false);
        assert!(fed_gdl
            .commands
            .iter()
            .any(|c| c.display.contains("pipx install gallery-dl")));
        let mac_gdl = build_setup_plan(&mac, &missing_gdl, false);
        assert!(mac_gdl.commands[0]
            .display
            .contains("brew install gallery-dl"));
    }

    struct MockRunner {
        calls: Mutex<Vec<(String, Vec<String>)>>,
        exit_code: i32,
    }

    impl CommandRunner for MockRunner {
        fn run_command<'a>(
            &'a self,
            program: &'a str,
            args: &'a [String],
            _timeout: Duration,
        ) -> CommandFuture<'a> {
            self.calls
                .lock()
                .unwrap()
                .push((program.to_string(), args.to_vec()));
            let code = self.exit_code;
            Box::pin(async move {
                Ok((
                    code,
                    if code == 0 {
                        "ok".to_string()
                    } else {
                        "permission denied".to_string()
                    },
                ))
            })
        }
    }

    #[tokio::test]
    async fn auto_setup_execution_cancellation_failure_and_concurrent_lock() {
        let tmp = std::env::temp_dir().join(format!("protube_setup_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let lock_file = tmp.join("setup.lock");

        let arch = platform_from_parts("linux", "x86_64", Some("ID=arch\n"), |c| c == "pacman");
        let missing = vec![Dependency {
            name: "deno".into(),
            ready: false,
            state: DependencyState::Missing,
            required: true,
            minimum_version: "2.3.0".into(),
            installed_version: None,
            executable_path: None,
            detail: "Missing".into(),
            feature: "YouTube JavaScript".into(),
        }];
        let plan = build_setup_plan(&arch, &missing, false);

        // Non-interactive TTY refuses sudo Auto Setup safely
        let runner = MockRunner {
            calls: Mutex::new(vec![]),
            exit_code: 0,
        };
        let err = execute_auto_setup_with(
            &plan,
            SetupExecutionContext {
                interactive_tty: false,
                lock_path: Some(&lock_file),
                cancel_rx: None,
            },
            &runner,
            |_| {},
            || Box::pin(async { false }),
            || Box::pin(async { vec![] }),
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("non-interactive"));
        assert!(runner.calls.lock().unwrap().is_empty());

        // Concurrent lock rejection
        let held = acquire_setup_lock(Some(&lock_file)).unwrap();
        assert!(is_setup_lock_active(Some(&lock_file)));
        assert!(acquire_setup_lock(Some(&lock_file)).is_err());
        drop(held);

        // Successful Auto Setup with interactive TTY + recheck
        let win = platform_from_parts("windows", "x86_64", None, |c| c == "winget");
        let win_plan = build_setup_plan(&win, &missing, false);
        let ok_runner = MockRunner {
            calls: Mutex::new(vec![]),
            exit_code: 0,
        };
        let report = execute_auto_setup_with(
            &win_plan,
            SetupExecutionContext {
                interactive_tty: false, // winget needs no sudo!
                lock_path: Some(&lock_file),
                cancel_rx: None,
            },
            &ok_runner,
            |_| {},
            || Box::pin(async { true }),
            || {
                Box::pin(async {
                    vec![Dependency {
                        name: "deno".into(),
                        ready: true,
                        state: DependencyState::Installed,
                        required: true,
                        minimum_version: "2.3.0".into(),
                        installed_version: Some("2.3.5".into()),
                        executable_path: Some("C:\\deno.exe".into()),
                        detail: "deno 2.3.5".into(),
                        feature: "YouTube JavaScript".into(),
                    }]
                })
            },
        )
        .await
        .unwrap();
        assert!(report.all_ready);
        assert_eq!(ok_runner.calls.lock().unwrap().len(), 1);

        // Cancelled Auto Setup
        let (tx, rx) = watch::channel(true);
        let cancel_err = execute_auto_setup_with(
            &win_plan,
            SetupExecutionContext {
                interactive_tty: true,
                lock_path: Some(&lock_file),
                cancel_rx: Some(rx),
            },
            &ok_runner,
            |_| {},
            || Box::pin(async { false }),
            || Box::pin(async { vec![] }),
        )
        .await
        .unwrap_err();
        drop(tx);
        assert!(cancel_err.to_string().contains("cancelled"));

        // Failed Auto Setup returns clean error
        let fail_runner = MockRunner {
            calls: Mutex::new(vec![]),
            exit_code: 1,
        };
        let fail_err = execute_auto_setup_with(
            &win_plan,
            SetupExecutionContext {
                interactive_tty: true,
                lock_path: Some(&lock_file),
                cancel_rx: None,
            },
            &fail_runner,
            |_| {},
            || Box::pin(async { false }),
            || Box::pin(async { vec![] }),
        )
        .await
        .unwrap_err();
        assert!(fail_err.to_string().contains("status 1"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn path_resolution_detects_missing_and_invalid_executable() {
        let tmp = std::env::temp_dir().join(format!("protube_path_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let file = tmp.join("dummytool");
        std::fs::write(&file, "echo hi").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
            assert!(matches!(
                resolve_executable_in_path("dummytool", Some(tmp.as_os_str())),
                PathResolution::Inaccessible(_, _)
            ));
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert!(matches!(
                resolve_executable_in_path("dummytool", Some(tmp.as_os_str())),
                PathResolution::Found(_)
            ));
        }
        assert_eq!(
            resolve_executable_in_path("definitely_absent_tool_xyz", Some(tmp.as_os_str())),
            PathResolution::Missing
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn version_boundaries() {
        assert!(super::version_at_least("deno 2.3.0 (stable)", &[2, 3, 0]));
        assert!(!super::version_at_least("deno 2.2.9", &[2, 3, 0]));
        assert!(super::version_at_least("ffmpeg version n9.1", &[4, 4]));
        assert!(!super::version_at_least("not an executable", &[4, 4]));
    }
}
