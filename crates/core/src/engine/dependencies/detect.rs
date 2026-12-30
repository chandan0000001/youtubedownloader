use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::process::Command;

use crate::paths::display_path;

use super::types::{
    Dependency, DependencyState, PackageManager, PlatformProfile, ProbeFuture, ProbeOutcome,
    MIN_DENO_VERSION, MIN_FFMPEG_VERSION, MIN_FFPROBE_VERSION, MIN_GALLERY_DL_VERSION,
    MIN_YTDLP_VERSION,
};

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

#[doc(hidden)]
pub fn extract_ytdlp_ejs_version(inventory: &str) -> Option<String> {
    inventory.split_whitespace().find_map(|tok| {
        let trimmed = tok
            .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-' && c != '.');
        trimmed.contains("yt_dlp_ejs-").then(|| trimmed.to_string())
    })
}

pub async fn check() -> Vec<Dependency> {
    evaluate_dependencies(|cmd, args| Box::pin(real_probe(cmd, args))).await
}
