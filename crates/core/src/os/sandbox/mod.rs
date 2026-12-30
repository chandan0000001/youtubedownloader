use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{bail, Result};
use serde::Serialize;
use tokio::process::Command;

use crate::models::{IsolationMode, IsolationTier};

#[derive(Debug, Clone, Serialize)]
pub struct SandboxCapabilities {
    pub platform: &'static str,
    pub landlock_abi: Option<i32>,
    pub user_netns_supported: bool,
    pub windows_job_objects_supported: bool,
    pub hard_os_net_isolation_for_downloads: IsolationTier,
    pub hard_os_isolation_for_local_media_tools: IsolationTier,
    pub limitations: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct SubprocessSandboxSpec {
    pub profile: SandboxProfile,
    pub stage_dir: PathBuf,
    pub readonly_paths: Vec<PathBuf>,
    pub mode: IsolationMode,
}

#[derive(Debug, Clone)]
pub enum SandboxProfile {
    /// Completely offline Linux network namespace (when user_netns supported) + Landlock write confinement
    AirgappedMediaTool,
    /// Isolated network namespace bridging exclusively to host SSRF proxy via AF_UNIX + Landlock write confinement
    NetworkProxyOnly { unix_bridge_path: PathBuf },
}

static CACHED_CAPS: OnceLock<SandboxCapabilities> = OnceLock::new();

pub fn probe_sandbox_capabilities() -> &'static SandboxCapabilities {
    CACHED_CAPS.get_or_init(detect_capabilities_uncached)
}

pub fn resolve_isolation_tier(caps: &SandboxCapabilities, is_network_tool: bool) -> IsolationTier {
    if is_network_tool {
        caps.hard_os_net_isolation_for_downloads
    } else {
        caps.hard_os_isolation_for_local_media_tools
    }
}

pub fn enforce_policy_preflight(
    mode: IsolationMode,
    is_network_tool: bool,
) -> Result<IsolationTier> {
    let caps = probe_sandbox_capabilities();
    let tier = resolve_isolation_tier(caps, is_network_tool);
    if mode == IsolationMode::Strict && tier != IsolationTier::StrictOs {
        bail!(
            "Strict OS sandbox mode is enabled, but this host environment only supports {:?}. Limitations: {}",
            tier,
            caps.limitations.join(" ")
        );
    }
    Ok(tier)
}

#[cfg(target_os = "linux")]
fn detect_capabilities_uncached() -> SandboxCapabilities {
    let landlock_abi = linux::probe_landlock_abi();
    let user_netns_supported = linux::probe_user_netns_support();

    let tier = match (user_netns_supported, landlock_abi.is_some()) {
        (true, true) => IsolationTier::StrictOs,
        (true, false) => IsolationTier::StrictOs,
        (false, true) => IsolationTier::FilesystemAndProxy,
        (false, false) => IsolationTier::ProxyCompatibility,
    };

    let mut limitations = Vec::new();
    if !user_netns_supported {
        limitations.push(
            "Unprivileged CLONE_NEWUSER/CLONE_NEWNET unavailable in current runtime/container; falling back to host SSRF proxy enforcement."
                .into(),
        );
    }
    if landlock_abi.is_none() {
        limitations.push(
            "Linux Landlock LSM unavailable on this kernel; subprocess writes constrained by private staging env/args only."
                .into(),
        );
    }

    SandboxCapabilities {
        platform: "linux",
        landlock_abi,
        user_netns_supported,
        windows_job_objects_supported: false,
        hard_os_net_isolation_for_downloads: tier,
        hard_os_isolation_for_local_media_tools: tier,
        limitations,
    }
}

#[cfg(all(unix, not(target_os = "linux")))]
fn detect_capabilities_uncached() -> SandboxCapabilities {
    SandboxCapabilities {
        platform: std::env::consts::OS,
        landlock_abi: None,
        user_netns_supported: false,
        windows_job_objects_supported: false,
        hard_os_net_isolation_for_downloads: IsolationTier::ProxyCompatibility,
        hard_os_isolation_for_local_media_tools: IsolationTier::ProxyCompatibility,
        limitations: vec![
            "Non-Linux Unix uses host SSRF proxy env flags and process-group teardown without Linux namespaces/Landlock."
                .into(),
        ],
    }
}

#[cfg(windows)]
fn detect_capabilities_uncached() -> SandboxCapabilities {
    SandboxCapabilities {
        platform: "windows",
        landlock_abi: None,
        user_netns_supported: false,
        windows_job_objects_supported: true,
        hard_os_net_isolation_for_downloads: IsolationTier::ProxyCompatibility,
        hard_os_isolation_for_local_media_tools: IsolationTier::ProxyCompatibility,
        limitations: vec![
            "Windows unprivileged child processes use Job Objects (KILL_ON_JOB_CLOSE), restricted staging dirs, and host SSRF proxy flags; kernel-level per-child outbound IP blocking requires elevated firewall/WFP or AppContainer firewall rules not assumed unprivileged."
                .into(),
        ],
    }
}

/// Apply subprocess sandboxing (`env` isolation to private `stage_dir`, plus Linux
/// `CLONE_NEWUSER | CLONE_NEWNET` + `AF_UNIX` bridge + Landlock write confinement when supported).
/// Returns the active `IsolationTier` for this command.
pub fn configure_sandboxed_command(
    cmd: &mut Command,
    spec: &SubprocessSandboxSpec,
    program_path: Option<&Path>,
) -> Result<IsolationTier> {
    let caps = probe_sandbox_capabilities();
    let is_network = matches!(spec.profile, SandboxProfile::NetworkProxyOnly { .. });
    let tier = enforce_policy_preflight(spec.mode, is_network)?;

    // Confine subprocess temp/cache locations to private job staging dir
    cmd.env("TMPDIR", &spec.stage_dir)
        .env("TMP", &spec.stage_dir)
        .env("TEMP", &spec.stage_dir);

    #[cfg(target_os = "linux")]
    {
        linux::attach_linux_pre_exec(cmd, spec, program_path, caps)?;
    }

    #[cfg(all(unix, not(target_os = "linux")))]
    {
        let _ = (spec, program_path, caps);
        unsafe {
            cmd.pre_exec(|| {
                libc::setpgid(0, 0);
                Ok(())
            });
        }
    }

    #[cfg(windows)]
    {
        let _ = (program_path, caps);
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    Ok(tier)
}

#[cfg(target_os = "linux")]
mod linux;
