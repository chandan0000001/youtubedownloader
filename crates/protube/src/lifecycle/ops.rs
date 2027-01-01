use std::{
    fs::{self, File, OpenOptions},
    io::{IsTerminal, Read},
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};

use anyhow::{bail, Context, Result};

#[cfg(windows)]
use super::windows;
use super::{
    conflicting_commands, display, ensure_plain_path, hash_file, inspect_binary, is_package_path,
    private_dir, read_json, write_json, InstallMethod, Layout, LifecycleLock, LifecycleOutcome,
    RestartState, EXECUTABLE, MAX_METADATA, RESTART, RESTART_ARGS,
};

pub fn initialize_executable() -> Result<()> {
    let p = std::env::current_exe()?;
    let _ = EXECUTABLE.set(p);
    Ok(())
}
pub fn executable() -> Result<PathBuf> {
    EXECUTABLE
        .get()
        .cloned()
        .map(Ok)
        .unwrap_or_else(|| std::env::current_exe().map_err(Into::into))
}
pub fn runtime_guard() -> Result<LifecycleLock> {
    Layout::for_user()?.lock("runtime.lock", true)
}
pub fn validate_update_target(path: &Path) -> Result<()> {
    ensure_plain_path(path)?;
    if is_package_path(path) {
        bail!("This executable is externally package-managed. Use its owning package manager to update ProTube")
    }
    Ok(())
}
pub fn operation_guard_for(target: &Path) -> Result<LifecycleLock> {
    let layout = Layout::for_user()?;
    if target == layout.executable {
        return layout.lock("operation.lock", false);
    }
    let p = target
        .parent()
        .context("No executable directory")?
        .join(".protube-lifecycle.lock");
    ensure_plain_path(&p)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(p)?;
    file.try_lock().context("Concurrent lifecycle operation")?;
    Ok(LifecycleLock(file))
}
pub fn restart_state() -> Result<Option<RestartState>> {
    let l = Layout::for_user()?;
    let p = l.control.join("restart-required.json");
    if !p.exists() {
        return Ok(None);
    }
    let s: RestartState = read_json(&p)?;
    if crate::updater::parse_semver(&s.installed_version).is_none() || s.sha256.len() != 64 {
        bail!("Invalid restart state")
    }
    let exe = executable()?;
    if hash_file(&exe)? != s.sha256 {
        return Ok(None);
    }
    if s.installed_version == crate::updater::CURRENT_VERSION
        && s.installed_commit == crate::updater::current_git_sha()
    {
        return Ok(None);
    }
    Ok(Some(s))
}
pub async fn record_updated_binary(target: &Path) -> Result<RestartState> {
    let l = Layout::for_user()?;
    let i = inspect_binary(target).await?;
    let s = RestartState {
        previous_version: crate::updater::CURRENT_VERSION.into(),
        installed_version: i.version.clone(),
        installed_commit: i.commit.clone(),
        sha256: hash_file(target)?,
    };
    private_dir(&l.control)?;
    if let Some(mut m) = l.read_manifest()? {
        if m.executable == target && (m.version != i.version || m.sha256 != s.sha256) {
            m.version = i.version;
            m.commit = i.commit;
            m.sha256 = s.sha256.clone();
            #[cfg(windows)]
            windows::register(&l, &m)?;
            write_json(&l.manifest_path(), &m)?;
        }
    }
    write_json(&l.control.join("restart-required.json"), &s)?;
    Ok(s)
}
pub fn request_restart() {
    RESTART.store(true, Ordering::SeqCst)
}
pub fn restart_requested() -> bool {
    RESTART.load(Ordering::SeqCst)
}
pub fn set_restart_arguments(args: Vec<String>) {
    let _ = RESTART_ARGS.set(args);
}
async fn verify_restart_target(exe: &Path, args: &[String], state: &RestartState) -> Result<()> {
    let identity = inspect_binary(exe).await?;
    if identity.version != state.installed_version
        || (!state.installed_commit.is_empty() && identity.commit != state.installed_commit)
        || hash_file(exe)? != state.sha256
    {
        bail!("Restart executable identity or checksum changed")
    }
    if args.iter().any(|a| {
        matches!(
            a.as_str(),
            "update"
                | "--update"
                | "--check-update"
                | "--install"
                | "--uninstall"
                | "--lifecycle-helper"
        )
    }) {
        bail!("Refusing lifecycle flags in restart arguments")
    }
    Ok(())
}

pub async fn launch_verified_process(
    exe: &Path,
    args: &[String],
    state: &RestartState,
) -> Result<std::process::Child> {
    verify_restart_target(exe, args, state).await?;
    std::process::Command::new(exe)
        .args(args)
        .spawn()
        .context("Restart failed; run protube manually. The verified update is preserved")
}

pub async fn launch_restart() -> Result<()> {
    let exe = executable()?;
    let state = restart_state()?.context("No verified restart is pending")?;
    let identity = inspect_binary(&exe).await?;
    if identity.version != state.installed_version {
        bail!("Restart binary version changed")
    }
    let args = RESTART_ARGS.get().cloned().unwrap_or_default();
    verify_restart_target(&exe, &args, &state).await?;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        let err = std::process::Command::new(&exe).args(&args).exec();
        Err(err).context("Restart failed; run protube manually. The verified update is preserved")
    }
    #[cfg(not(unix))]
    {
        launch_verified_process(&exe, &args, &state).await?;
        Ok(())
    }
}
pub async fn run_cli(
    install: bool,
    info: bool,
    purge: bool,
    dry_run: bool,
    method: Option<InstallMethod>,
    setup_mode: crate::setup::SetupMode,
    start_menu: bool,
) -> Result<LifecycleOutcome> {
    let l = Layout::for_user()?;
    let exe = executable()?;
    if info {
        println!(
            "{}",
            serde_json::to_string_pretty(
                &serde_json::json!({"method":l.detect(&exe)?,"executable":display(&exe),"managed_executable":display(&l.executable),"manifest":l.read_manifest()?,"os":std::env::consts::OS,"architecture":std::env::consts::ARCH})
            )?
        );
        return Ok(LifecycleOutcome::DryRun);
    }
    if install {
        println!(
            "Install ProTube v{} ({}/{})\nDestination: {}",
            crate::updater::CURRENT_VERSION,
            std::env::consts::OS,
            std::env::consts::ARCH,
            display(&l.executable)
        );
        if let Some(path) = std::env::var_os("PATH") {
            for conflict in conflicting_commands(&path, &exe, &l.executable) {
                println!("Existing command preserved: {}. Check PATH order if `protube --version` selects that copy.", display(&conflict));
            }
        }
        let detected = l.detect(&exe)?;
        verify_release_integrity(&exe, detected).await?;
        let report = protube_core::dependencies::build_report().await;
        let mut runtime_ready = report.all_ready;
        if !report.all_ready
            && (std::io::stdin().is_terminal()
                || setup_mode != crate::setup::SetupMode::Interactive)
        {
            let outcome = crate::setup::run_setup_cli(setup_mode, true).await?;
            runtime_ready = outcome == crate::setup::SetupOutcome::Ready;
            if outcome == crate::setup::SetupOutcome::Quit {
                return Ok(LifecycleOutcome::Cancelled);
            }
        }
        if !runtime_ready {
            println!("Runtime readiness is not guaranteed. Run `protube --doctor` after installation; `protube setup` can repair missing tools.")
        }
        let out = l
            .install_with_options(&exe, method.unwrap_or(detected), start_menu)
            .await?;
        println!("Installed. Command: {}", display(&l.executable));
        #[cfg(not(windows))]
        println!(
            "If protube is not on PATH: source '{}'",
            display(&l.control.join("path.sh"))
        );
        return Ok(out);
    }
    // A dry run must never create lifecycle files or probe dependencies.
    let preview = l.uninstall(&exe, purge, true, false).await?;
    if dry_run || matches!(preview, LifecycleOutcome::ManualRemoval { .. }) {
        return Ok(preview);
    }
    let confirmed = if std::io::stdin().is_terminal() {
        dialoguer::Confirm::new()
            .with_prompt(if purge {
                "Permanently remove ProTube and its explicitly listed managed data?"
            } else {
                "Uninstall ProTube (preserve settings and media)?"
            })
            .default(false)
            .interact()?
    } else {
        bail!("Interactive confirmation is required. Run --uninstall in a terminal, or inspect --uninstall --dry-run")
    };
    l.uninstall(&exe, purge, dry_run, confirmed).await
}
async fn bounded_release_text(client: &reqwest::Client, url: &str) -> Result<String> {
    use tokio_stream::StreamExt;
    let response = client.get(url).send().await?.error_for_status()?;
    let mut bytes = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        if bytes.len() + chunk.len() > MAX_METADATA as usize {
            bail!("Release metadata exceeds size limit")
        };
        bytes.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8(bytes)?)
}
async fn verify_release_integrity(source: &Path, method: InstallMethod) -> Result<()> {
    if method != InstallMethod::DirectExecutable {
        return Ok(());
    }
    let parent = source.parent().context("Missing executable parent")?;
    let local_manifest = parent.join("release-manifest.json");
    let local_sums = parent.join("SHA256SUMS.txt");
    let (m, sums): (crate::updater::ReleaseManifest, String) = if local_manifest.exists()
        && local_sums.exists()
    {
        ensure_plain_path(&local_sums)?;
        let mut text = String::new();
        File::open(local_sums)?
            .take(MAX_METADATA + 1)
            .read_to_string(&mut text)?;
        if text.len() > MAX_METADATA as usize {
            bail!("Checksums exceed size limit")
        }
        (read_json(&local_manifest)?, text)
    } else {
        let base = format!(
            "https://github.com/{}/releases/download/v{}",
            crate::updater::REPO_SLUG,
            crate::updater::CURRENT_VERSION
        );
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(25))
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.url().scheme() != "https" {
                    attempt.error("Insecure release redirect")
                } else if attempt.previous().len() > 5 {
                    attempt.error("Too many release redirects")
                } else {
                    attempt.follow()
                }
            }))
            .build()?;
        let text = bounded_release_text(&client, &format!("{base}/release-manifest.json")).await?;
        (
            serde_json::from_str(&text)?,
            bounded_release_text(&client, &format!("{base}/SHA256SUMS.txt")).await?,
        )
    };
    let asset = crate::updater::release_asset_name();
    let expected = m.assets.get(asset).context("Release asset missing")?;
    if m.schema_version != 1
        || m.version != crate::updater::CURRENT_VERSION
        || !m.commit_sha.starts_with(crate::updater::current_git_sha())
        || expected.sha256 != hash_file(source)?
        || expected.size_bytes != fs::metadata(source)?.len()
    {
        bail!("Official release integrity or embedded commit mismatch")
    }
    if crate::updater::parse_sha256_for_asset(&sums, asset).as_deref()
        != Some(expected.sha256.as_str())
    {
        bail!("Release checksums disagree with manifest")
    }
    Ok(())
}
