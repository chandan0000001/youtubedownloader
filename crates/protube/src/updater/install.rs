use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use indicatif::{ProgressBar, ProgressStyle};
use protube_core::store::Store;
use sha2::{Digest, Sha256};
use tokio_stream::StreamExt;

use super::check::check_for_update_with_timeout;
use super::manifest::{
    cleanup_stale_updater_leftovers, current_git_sha, is_allowed_update_url, parse_semver,
    parse_sha256_for_asset, release_asset_name, updater_client, CURRENT_VERSION, REPO_HTTPS_URL,
};

#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum UpdateOutcome {
    NoUpdateAvailable,
    UpdateSkipped,
    UpdatedRestartRequired {
        previous_version: String,
        installed_version: String,
    },
    UpdateStagedAwaitingRestart,
    UpdateFailed {
        message: String,
    },
    RestartFailed {
        message: String,
    },
}

fn prompt_restart(state: &crate::lifecycle::RestartState) -> Result<()> {
    use std::io::IsTerminal;
    println!("\nProTube successfully updated.\n\nPrevious version : v{}\nInstalled version: v{}\n\nRestart required to activate the new version.",state.previous_version,state.installed_version);
    if std::io::stdin().is_terminal() {
        let choice = dialoguer::Select::new()
            .with_prompt("Activate the verified update")
            .items(&["Restart ProTube now", "Exit and restart manually"])
            .default(0)
            .interact()?;
        if choice == 0 {
            crate::lifecycle::request_restart();
        }
    }
    Ok(())
}

pub async fn run_update_cli(
    source_mode: bool,
    init_git: bool,
    check_only: bool,
) -> Result<UpdateOutcome> {
    cleanup_stale_updater_leftovers();
    if let Some(state) = crate::lifecycle::restart_state()? {
        if check_only {
            println!(
                "Running v{}; installed v{}; restart required.",
                CURRENT_VERSION, state.installed_version
            );
        } else {
            prompt_restart(&state)?;
        }
        return Ok(UpdateOutcome::UpdatedRestartRequired {
            previous_version: state.previous_version,
            installed_version: state.installed_version,
        });
    }

    println!(
        "\nChecking for ProTube updates (current v{} @ {})...",
        CURRENT_VERSION,
        current_git_sha()
    );

    let store = Store::open_default().ok();
    let info = check_for_update_with_timeout(15)
        .await
        .context("Failed to contact GitHub Releases. Check your internet connection.")?;

    if info.offline {
        println!("Offline: could not reach GitHub Releases.");
        print_manual_update_instructions();
        return Ok(UpdateOutcome::UpdateSkipped);
    }
    if info.rate_limited {
        println!("GitHub API rate limit reached; try again shortly or update manually.");
        print_manual_update_instructions();
        return Ok(UpdateOutcome::UpdateSkipped);
    }

    if let Some(ref av) = info.available_version {
        println!(
            "Latest compatible release: v{av}{} [{}]",
            info.remote_sha
                .as_deref()
                .map(|s| format!(" ({s})"))
                .unwrap_or_default(),
            info.release_tag.as_deref().unwrap_or("latest")
        );
    }

    if !info.update_available && !source_mode && !init_git {
        println!("ProTube is already up to date.\n");
        return Ok(UpdateOutcome::NoUpdateAvailable);
    }

    if check_only {
        if info.update_available {
            if !info.release_notes.is_empty() {
                println!("\nWhat's new:");
                for note in &info.release_notes {
                    println!("  - {note}");
                }
            }
            println!("\nRun `protube update` to install, or `protube update --manual` for source fallback.\n");
        }
        return Ok(UpdateOutcome::UpdateSkipped);
    }

    if init_git || source_mode {
        if !run_manual_source_update(true, false).await? {
            return Ok(UpdateOutcome::UpdateSkipped);
        }
        if let Some(ref st) = store {
            let _ = st.set_skipped_update_id(None);
        }
        let state = crate::lifecycle::restart_state()?
            .context("Updated source build awaits a manual restart")?;
        prompt_restart(&state)?;
        return Ok(UpdateOutcome::UpdatedRestartRequired {
            previous_version: state.previous_version,
            installed_version: state.installed_version,
        });
    }

    if let (Some(bin_url), Some(sums_url)) = (&info.binary_url, &info.sha256sums_url) {
        let exe_path =
            crate::lifecycle::executable().context("Cannot determine executable path")?;
        match update_from_prebuilt_release(
            bin_url,
            sums_url,
            release_asset_name(),
            &exe_path,
            ReleaseVerification {
                sha256: info.expected_sha256.as_deref(),
                size_bytes: info.expected_size_bytes,
                identity: info
                    .available_version
                    .as_deref()
                    .zip(info.remote_sha.as_deref()),
            },
            false,
        )
        .await
        {
            Ok(()) => {
                if let Some(ref st) = store {
                    let _ = st.set_skipped_update_id(None);
                    let _ = st.set_skipped_setup_fingerprint(None);
                }
                let state = crate::lifecycle::restart_state()?
                    .context("Verified update installed; run protube manually to activate it")?;
                inspect_post_update_dependencies(&exe_path).await;
                prompt_restart(&state)?;
                return Ok(UpdateOutcome::UpdatedRestartRequired {
                    previous_version: state.previous_version,
                    installed_version: state.installed_version,
                });
            }
            Err(e) => {
                println!("\nPrebuilt binary update failed ({e}).");
                println!("Your existing installation was preserved without changes.\n");
                print_manual_update_instructions();
                return Err(e);
            }
        }
    }

    println!(
        "No compatible prebuilt binary was found for {}.",
        release_asset_name()
    );
    print_manual_update_instructions();
    Ok(UpdateOutcome::UpdateSkipped)
}

pub fn parse_missing_deps_from_doctor_json(raw: &str) -> Vec<String> {
    serde_json::from_str::<Vec<serde_json::Value>>(raw)
        .unwrap_or_default()
        .into_iter()
        .filter(|item| item.get("ready").and_then(|v| v.as_bool()) == Some(false))
        .filter_map(|item| {
            item.get("name")
                .and_then(|v| v.as_str())
                .map(ToString::to_string)
        })
        .collect()
}

async fn inspect_post_update_dependencies(updated_exe: &Path) {
    let mut cmd = tokio::process::Command::new(updated_exe);
    cmd.args(["--doctor", "--json"]).kill_on_drop(true);
    let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(10), cmd.output()).await else {
        return;
    };
    let stdout = String::from_utf8_lossy(&out.stdout);
    let missing = parse_missing_deps_from_doctor_json(&stdout);
    if missing.is_empty() {
        return;
    }
    println!(
        "\nNotice: The updated ProTube release requires additional or newer runtime dependencies: {}",
        missing.join(", ")
    );
    if std::io::IsTerminal::is_terminal(&std::io::stdin())
        && std::io::IsTerminal::is_terminal(&std::io::stdout())
    {
        let run_now = dialoguer::Confirm::new()
            .with_prompt("Launch the updated ProTube setup assistant now?")
            .default(true)
            .interact()
            .unwrap_or(false);
        if run_now {
            let _ = tokio::process::Command::new(updated_exe)
                .arg("setup")
                .status()
                .await;
            return;
        }
    }
    println!("Run `protube setup` before downloading to install or repair them.");
}

pub fn print_manual_update_instructions() {
    println!("Manual update instructions:");
    println!("  Option 1 (Managed safe rebuild): protube update --manual");
    println!("  Option 2 (Fresh git clone & install):");
    println!("    git clone {REPO_HTTPS_URL}");
    println!("    cd youtubedownloader");
    if cfg!(windows) {
        println!("    .\\build.ps1\n");
    } else {
        println!("    ./build.sh\n");
    }
}

#[derive(Clone, Copy, Default)]
pub struct ReleaseVerification<'a> {
    pub sha256: Option<&'a str>,
    pub size_bytes: Option<u64>,
    pub identity: Option<(&'a str, &'a str)>,
}

pub async fn update_from_prebuilt_release(
    binary_url: &str,
    sums_url: &str,
    asset_name: &str,
    target_exe: &Path,
    verification: ReleaseVerification<'_>,
    allow_http_loopback: bool,
) -> Result<()> {
    let expected_manifest_sha = verification.sha256;
    let expected_size_bytes = verification.size_bytes;
    let expected_identity = verification.identity;
    if !is_allowed_update_url(binary_url, allow_http_loopback)
        || !is_allowed_update_url(sums_url, allow_http_loopback)
    {
        bail!("Refusing non-HTTPS update URL");
    }

    crate::lifecycle::validate_update_target(target_exe)?;
    let _operation = crate::lifecycle::operation_guard_for(target_exe)?;
    crate::lifecycle::ensure_plain_path(target_exe)?;
    let client = updater_client(180)?;
    let sums_text = client
        .get(sums_url)
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    let expected_sha = parse_sha256_for_asset(&sums_text, asset_name)
        .context("Missing SHA-256 entry for this platform binary in SHA256SUMS.txt")?;

    if let Some(m_sha) = expected_manifest_sha {
        if !m_sha.eq_ignore_ascii_case(&expected_sha) {
            bail!("Manifest SHA-256 mismatch against SHA256SUMS.txt");
        }
    }

    let parent = target_exe
        .parent()
        .context("Target executable has no parent directory")?;
    let staged = parent.join(format!(
        ".protube_update_{:016x}.tmp",
        rand::random::<u64>()
    ));

    let resp = client.get(binary_url).send().await?.error_for_status()?;
    let total_len = resp.content_length().or(expected_size_bytes).unwrap_or(0);
    let pb = if total_len > 0 {
        let bar = ProgressBar::new(total_len);
        bar.set_style(
            ProgressStyle::default_bar()
                .template("{spinner:.cyan} Downloading {msg} [{bar:28.cyan/blue}] {bytes}/{total_bytes} ({bytes_per_sec})")
                .unwrap()
                .progress_chars("━╸─"),
        );
        bar.set_message(asset_name.to_string());
        bar
    } else {
        let bar = ProgressBar::new_spinner();
        bar.set_message(format!("Downloading {asset_name}..."));
        bar
    };

    let mut stage_owned = false;
    let dl_result: Result<(String, u64)> = async {
        use tokio::io::AsyncWriteExt;
        let mut file = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged)
            .await
            .with_context(|| format!("Create staged binary {:?}", staged))?;
        stage_owned = true;
        let mut stream = resp.bytes_stream();
        let mut hasher = Sha256::new();
        let mut written: u64 = 0;
        while let Some(chunk) = stream.next().await {
            let data = chunk?;
            hasher.update(&data);
            file.write_all(&data).await?;
            written += data.len() as u64;
            pb.set_position(written);
        }
        file.flush().await?;
        let digest: String = hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Ok((digest, written))
    }
    .await;

    pb.finish_and_clear();

    let (actual_sha, actual_size) = match dl_result {
        Ok(res) => res,
        Err(e) => {
            if stage_owned {
                let _ = std::fs::remove_file(&staged);
            }
            return Err(e);
        }
    };

    if let Some(exp_sz) = expected_size_bytes {
        if exp_sz > 0 && actual_size != exp_sz {
            let _ = std::fs::remove_file(&staged);
            bail!(
                "Downloaded file size mismatch (expected {exp_sz} bytes, got {actual_size} bytes)"
            );
        }
    }

    if actual_sha != expected_sha {
        let _ = std::fs::remove_file(&staged);
        bail!("SHA-256 verification failed (expected {expected_sha}, got {actual_sha})");
    }
    println!("SHA-256 verified ({actual_sha}).");

    if let Some((version, commit)) = expected_identity {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o700))?;
        }
        let identity = crate::lifecycle::inspect_binary(&staged).await;
        if !identity.as_ref().is_ok_and(|i| {
            i.version == version && (i.commit.starts_with(commit) || commit.starts_with(&i.commit))
        }) {
            let _ = std::fs::remove_file(&staged);
            bail!("Downloaded executable build identity disagrees with release metadata")
        }
    }
    let publication = if expected_identity.is_some() {
        crate::lifecycle::commit_verified_update(&staged, target_exe).await
    } else {
        install_staged_binary_with_rollback(&staged, target_exe, true)
    };
    if publication.is_err() {
        let _ = std::fs::remove_file(&staged);
    }
    publication
}

pub fn install_staged_binary_with_rollback(
    staged: &Path,
    target_exe: &Path,
    run_smoke_check: bool,
) -> Result<()> {
    let mut transaction = crate::lifecycle::BinaryReplacement::begin(staged, target_exe)?;
    if run_smoke_check {
        if let Err(e) = transaction.verify_version() {
            transaction.rollback()?;
            return Err(e);
        }
    }
    let layout = crate::lifecycle::Layout::for_user().ok();
    transaction.commit(layout.as_ref())
}

pub fn is_official_origin_url(raw: &str) -> bool {
    let trimmed = raw.trim().trim_end_matches('/').trim_end_matches(".git");
    trimmed.eq_ignore_ascii_case("https://github.com/chandan0000001/youtubedownloader")
        || trimmed.eq_ignore_ascii_case("git@github.com:chandan0000001/youtubedownloader")
        || trimmed.eq_ignore_ascii_case("ssh://git@github.com/chandan0000001/youtubedownloader")
}

pub fn validate_checkout_safe_for_replacement(checkout_dir: &Path) -> Result<()> {
    if !checkout_dir.exists() {
        return Ok(());
    }
    crate::lifecycle::ensure_plain_path(checkout_dir)?;
    if !checkout_dir.join(".git").is_dir() {
        bail!("Refusing to replace an unverified source directory")
    }
    let origin_out = std::process::Command::new("git")
        .args(["remote", "get-url", "origin"])
        .current_dir(checkout_dir)
        .output()
        .context("Inspect git origin remote")?;
    if !origin_out.status.success() {
        bail!(
            "Managed checkout {:?} has no valid `origin` remote",
            checkout_dir
        );
    }
    let origin_url = String::from_utf8_lossy(&origin_out.stdout);
    if !is_official_origin_url(&origin_url) {
        bail!(
            "Refusing to modify checkout {:?}: origin {:?} does not match official repo",
            checkout_dir,
            origin_url.trim()
        );
    }

    let status_out = std::process::Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(checkout_dir)
        .output()
        .context("Check git working tree cleanliness")?;
    if !status_out.status.success() {
        bail!("Could not inspect git status in {:?}", checkout_dir);
    }
    if !String::from_utf8_lossy(&status_out.stdout)
        .trim()
        .is_empty()
    {
        bail!(
            "Uncommitted modifications detected in {:?}; refusing to remove checkout",
            checkout_dir
        );
    }

    let ahead_out = std::process::Command::new("git")
        .args(["log", "--branches", "--not", "--remotes", "--oneline"])
        .current_dir(checkout_dir)
        .output()
        .context("Check for local unpushed commits")?;
    if ahead_out.status.success() && !String::from_utf8_lossy(&ahead_out.stdout).trim().is_empty() {
        bail!(
            "Local unpushed commits exist in {:?}; refusing to remove checkout",
            checkout_dir
        );
    }

    Ok(())
}

fn find_git_repo_dir(start_dir: &Path) -> Option<PathBuf> {
    let mut cur = Some(start_dir);
    while let Some(dir) = cur {
        if dir.join(".git").exists() && dir.join("Cargo.toml").exists() {
            return Some(dir.to_path_buf());
        }
        cur = dir.parent();
    }
    None
}

async fn check_tool_available(bin: &str) -> bool {
    tokio::process::Command::new(bin)
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .is_ok_and(|s| s.success())
}

pub async fn run_manual_source_update(
    interactive: bool,
    auto_confirm_for_test: bool,
) -> Result<bool> {
    let managed_src = crate::lifecycle::Layout::for_user()?.data.join("src");
    let cwd = std::env::current_dir()?;

    if let Some(dev_repo) = find_git_repo_dir(&cwd) {
        if dev_repo != managed_src {
            println!("\nDetected local git repository at: {}", dev_repo.display());
            println!("ProTube will NEVER delete or overwrite your development checkout.");
            println!("Update manually in that directory using:");
            println!("  git pull --ff-only origin main");
            if cfg!(windows) {
                println!("  .\\build.ps1\n");
            } else {
                println!("  ./build.sh\n");
            }
            return Ok(false);
        }
    }

    let npm_bin = if cfg!(windows) { "npm.cmd" } else { "npm" };
    if !check_tool_available("git").await
        || !check_tool_available("cargo").await
        || !check_tool_available(npm_bin).await
    {
        println!("\nSource rebuild requires `git`, `cargo` (Rust), and `npm` (Node.js) in PATH.");
        print_manual_update_instructions();
        return Ok(false);
    }

    println!("\nManual Source Reinstall Plan:");
    println!("  1. Verify official origin ({REPO_HTTPS_URL}).");
    println!(
        "  2. Clone a fresh copy into a temporary staging folder next to {}",
        managed_src.display()
    );
    println!("  3. Build Web UI + ProTube release binary and verify `--version` BEFORE replacing anything.");
    println!("  4. Preserve all settings, history DB, cookies, and downloaded media.\n");

    if managed_src.exists() {
        validate_checkout_safe_for_replacement(&managed_src)?;
        println!(
            "Existing clean managed checkout found at: {}",
            managed_src.display()
        );
    }

    if interactive && !auto_confirm_for_test {
        let ok = dialoguer::Confirm::new()
            .with_prompt("Proceed with safe staged clone, build, and binary replacement?")
            .default(false)
            .interact()?;
        if !ok {
            println!("Manual source update cancelled.\n");
            print_manual_update_instructions();
            return Ok(false);
        }
    }

    let parent = managed_src
        .parent()
        .context("Invalid ProTube data directory")?;
    std::fs::create_dir_all(parent)?;
    let current_exe = crate::lifecycle::executable()?;
    crate::lifecycle::validate_update_target(&current_exe)?;
    let _operation = crate::lifecycle::operation_guard_for(&current_exe)?;
    crate::lifecycle::ensure_plain_path(parent)?;
    let staging_src = parent.join(format!("src-staging-{:016x}", rand::random::<u64>()));
    std::fs::create_dir(&staging_src)?;

    let result: Result<()> = async {
        println!("Cloning fresh copy from {REPO_HTTPS_URL}...");
        run_cmd_inherit(
            "git",
            &[
                "clone",
                "--depth",
                "1",
                "--branch",
                "main",
                REPO_HTTPS_URL,
                &staging_src.to_string_lossy(),
            ],
            parent,
        )
        .await?;

        let ui_dir = staging_src.join("ui");
        if ui_dir.join("package.json").exists() {
            println!("Building Web UI...");
            run_cmd_inherit(npm_bin, &["ci"], &ui_dir).await?;
            run_cmd_inherit(npm_bin, &["run", "build"], &ui_dir).await?;
        }

        println!("Building ProTube release binary...");
        run_cmd_inherit(
            "cargo",
            &["build", "--release", "--bin", "protube"],
            &staging_src,
        )
        .await?;

        let exe_name = if cfg!(windows) {
            "protube.exe"
        } else {
            "protube"
        };
        let built_bin = staging_src.join("target").join("release").join(exe_name);
        if !built_bin.exists() {
            bail!("Build completed but {:?} was not found", built_bin);
        }

        let identity = crate::lifecycle::inspect_binary(&built_bin).await?;
        if parse_semver(&identity.version) < parse_semver(CURRENT_VERSION) {
            bail!("Source build would downgrade the running application")
        }
        let current_exe = crate::lifecycle::executable()?;
        let staged_copy = current_exe
            .parent()
            .context("Executable has no parent directory")?
            .join(format!(".protube_update_src_{}.tmp", std::process::id()));
        std::fs::copy(&built_bin, &staged_copy)?;
        let transaction = crate::lifecycle::BinaryReplacement::begin(&staged_copy, &current_exe)?;
        transaction.verify_version()?;

        // Only replace old managed checkout after new binary is built, verified, and installed
        let backup_src = parent.join(format!("src-old-{:016x}", rand::random::<u64>()));
        let had_old_src = managed_src.exists();
        if had_old_src {
            validate_checkout_safe_for_replacement(&managed_src)?;
            std::fs::rename(&managed_src, &backup_src)?;
        }
        if let Err(e) = std::fs::rename(&staging_src, &managed_src) {
            if had_old_src && backup_src.exists() {
                let _ = std::fs::rename(&backup_src, &managed_src);
            }
            return Err(e.into());
        }
        if had_old_src && backup_src.exists() {
            println!(
                "Previous source cache retained for manual inspection: {}",
                backup_src.display()
            );
        }
        crate::lifecycle::finish_update_publication(transaction, &current_exe).await?;
        Ok(())
    }
    .await;

    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging_src);
    }
    result?;

    println!(
        "\nProTube source & binary updated safely! Restart protube to launch the new build.\n"
    );
    Ok(true)
}

async fn run_cmd_inherit(bin: &str, args: &[&str], dir: &Path) -> Result<()> {
    let mut command = tokio::process::Command::new(bin);
    command
        .args(args)
        .current_dir(dir)
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    protube_core::process::configure_isolated_command(&mut command);
    let mut child = command
        .spawn()
        .with_context(|| format!("Failed to execute {bin}"))?;
    #[cfg(windows)]
    let _job = protube_core::process::WindowsJobGuard::attach_child(&child);
    let pid = child.id();
    let status = match tokio::time::timeout(Duration::from_secs(1800), child.wait()).await {
        Ok(result) => result?,
        Err(_) => {
            protube_core::process::terminate_process_tree(&mut child).await;
            bail!("{bin} (PID {pid:?}) exceeded the 30-minute source-build command limit")
        }
    };
    if !status.success() {
        bail!("Command {bin} exited with {status}")
    };
    Ok(())
}
