use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const REPO_SLUG: &str = "chandan0000001/youtubedownloader";
pub const REPO_HTTPS_URL: &str = "https://github.com/chandan0000001/youtubedownloader.git";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn current_git_sha() -> &'static str {
    option_env!("PROTUBE_GIT_SHA").unwrap_or("unknown")
}

pub fn release_asset_name() -> &'static str {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "protube-windows-x86_64.exe"
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        "protube-linux-x86_64"
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        "protube-linux-aarch64"
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "protube-macos-arm64"
    }
    #[cfg(not(any(
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "aarch64"),
    )))]
    {
        "protube"
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCheckInfo {
    pub current_version: String,
    pub current_sha: String,
    pub remote_sha: Option<String>,
    pub commit_message: Option<String>,
    pub release_tag: Option<String>,
    pub update_available: bool,
    pub binary_url: Option<String>,
    pub sha256sums_url: Option<String>,
}

fn updater_client(timeout_secs: u64) -> Result<Client> {
    Ok(Client::builder()
        .user_agent("ProTube-Updater/0.1")
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(timeout_secs))
        .build()?)
}

pub fn sha_matches(local: &str, remote: &str) -> bool {
    let a = local.trim().to_ascii_lowercase();
    let b = remote.trim().to_ascii_lowercase();
    if a.is_empty() || b.is_empty() || a == "unknown" || b == "unknown" {
        return false;
    }
    let prefix_len = a.len().min(b.len()).min(12);
    prefix_len >= 7 && a[..prefix_len] == b[..prefix_len]
}

pub fn parse_sha256_for_asset(sums_text: &str, asset_name: &str) -> Option<String> {
    for line in sums_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(name_raw) = parts.next() else {
            continue;
        };
        let clean_name = name_raw.trim_start_matches('*');
        if (clean_name == asset_name || clean_name.ends_with(&format!("/{asset_name}")))
            && hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

pub async fn check_for_update_with_timeout(timeout_secs: u64) -> Result<UpdateCheckInfo> {
    let client = updater_client(timeout_secs)?;
    let commit_url = format!("https://api.github.com/repos/{REPO_SLUG}/commits/main");

    let commit_json: serde_json::Value = client
        .get(&commit_url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    let full_sha = commit_json["sha"].as_str().unwrap_or("");
    let remote_sha = if full_sha.is_empty() {
        None
    } else {
        Some(full_sha.chars().take(12).collect::<String>())
    };
    let commit_message = commit_json["commit"]["message"]
        .as_str()
        .and_then(|s| s.lines().next())
        .map(ToString::to_string);

    let asset_name = release_asset_name();
    let mut release_tag = None;
    let mut binary_url = None;
    let mut sha256sums_url = None;

    for endpoint in [
        format!("https://api.github.com/repos/{REPO_SLUG}/releases/tags/latest"),
        format!("https://api.github.com/repos/{REPO_SLUG}/releases/latest"),
    ] {
        if let Ok(resp) = client
            .get(&endpoint)
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
        {
            if let Ok(rel) = resp.error_for_status() {
                if let Ok(json) = rel.json::<serde_json::Value>().await {
                    release_tag = json["tag_name"].as_str().map(ToString::to_string);
                    if let Some(assets) = json["assets"].as_array() {
                        for a in assets {
                            let name = a["name"].as_str().unwrap_or("");
                            let dl = a["browser_download_url"].as_str().map(ToString::to_string);
                            if name == asset_name {
                                binary_url = dl;
                            } else if name == "SHA256SUMS.txt" {
                                sha256sums_url = dl;
                            }
                        }
                    }
                    if binary_url.is_some() {
                        break;
                    }
                }
            }
        }
    }

    let cur_sha = current_git_sha().to_string();
    let update_available = match remote_sha.as_deref() {
        Some(rem) => !sha_matches(&cur_sha, rem),
        None => false,
    };

    Ok(UpdateCheckInfo {
        current_version: CURRENT_VERSION.to_string(),
        current_sha: cur_sha,
        remote_sha,
        commit_message,
        release_tag,
        update_available,
        binary_url,
        sha256sums_url,
    })
}

pub async fn run_update_cli(source_mode: bool, init_git: bool, check_only: bool) -> Result<()> {
    println!(
        "\nChecking for ProTube updates (current v{} @ {})...",
        CURRENT_VERSION,
        current_git_sha()
    );

    let info = check_for_update_with_timeout(15)
        .await
        .context("Failed to contact GitHub Releases/API. Check your internet connection.")?;

    if let Some(ref rem) = info.remote_sha {
        println!(
            "Latest GitHub main: {rem}{}",
            info.commit_message
                .as_deref()
                .map(|m| format!(" — {m}"))
                .unwrap_or_default()
        );
    }

    if !info.update_available && !source_mode && !init_git {
        println!("ProTube is already up to date.\n");
        return Ok(());
    }

    if check_only {
        if info.update_available {
            println!("Update available! Run `protube update` to install it.\n");
        }
        return Ok(());
    }

    if init_git || source_mode {
        update_from_git_source(init_git).await?;
        println!("\nProTube source & binary updated successfully.\n");
        return Ok(());
    }

    if let (Some(bin_url), Some(sums_url)) = (&info.binary_url, &info.sha256sums_url) {
        match update_from_prebuilt_release(bin_url, sums_url, release_asset_name()).await {
            Ok(()) => {
                println!(
                    "\nProTube binary updated to latest ({})! Restart protube to use the new version.\n",
                    info.remote_sha.as_deref().unwrap_or("latest")
                );
                return Ok(());
            }
            Err(e) => {
                println!("Prebuilt binary update failed ({e}); checking source/git fallback...");
            }
        }
    } else {
        println!("No prebuilt GitHub Release binary matched this platform yet; updating via git source...");
    }

    update_from_git_source(false).await?;
    println!("\nProTube updated successfully from GitHub.\n");
    Ok(())
}

async fn update_from_prebuilt_release(
    binary_url: &str,
    sums_url: &str,
    asset_name: &str,
) -> Result<()> {
    if !binary_url.starts_with("https://") || !sums_url.starts_with("https://") {
        bail!("Refusing non-HTTPS update URL");
    }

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

    println!("Downloading {asset_name}...");
    let bytes = client
        .get(binary_url)
        .send()
        .await?
        .error_for_status()?
        .bytes()
        .await?;

    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let actual_sha: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if actual_sha != expected_sha {
        bail!("SHA-256 verification failed (expected {expected_sha}, got {actual_sha})");
    }
    println!("SHA-256 verified ({actual_sha}).");

    let exe_path = std::env::current_exe().context("Cannot determine current executable path")?;
    let parent = exe_path.parent().context("Executable has no parent dir")?;
    let staged = parent.join(format!(".protube_update_{}.tmp", std::process::id()));
    std::fs::write(&staged, &bytes)?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))?;
        std::fs::rename(&staged, &exe_path)?;
    }

    #[cfg(windows)]
    {
        let backup = exe_path.with_extension("exe.old");
        std::fs::remove_file(&backup).ok();
        std::fs::rename(&exe_path, &backup)?;
        if let Err(e) = std::fs::rename(&staged, &exe_path) {
            std::fs::rename(&backup, &exe_path).ok();
            return Err(e.into());
        }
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

async fn update_from_git_source(init_if_missing: bool) -> Result<()> {
    let cwd = std::env::current_dir()?;
    let managed_src = protube_core::paths::protube_data_dir().join("src");

    let (repo_dir, needs_init) = if let Some(found) = find_git_repo_dir(&cwd) {
        (found, false)
    } else if cwd.join(".git").exists() && cwd.join("Cargo.toml").exists() {
        (cwd.clone(), false)
    } else if init_if_missing {
        let target_dir = cwd.join("youtubedownloader");
        (target_dir.clone(), !target_dir.join(".git").exists())
    } else if find_git_repo_dir(&managed_src).is_some() {
        (managed_src, false)
    } else {
        (managed_src, true)
    };

    if needs_init {
        println!(
            "Initializing git source checkout via `git init` in {:?}...",
            repo_dir
        );
        std::fs::create_dir_all(&repo_dir)?;
        run_cmd_inherit("git", &["init"], &repo_dir).await?;
        let _ = run_cmd_inherit(
            "git",
            &["remote", "add", "origin", REPO_HTTPS_URL],
            &repo_dir,
        )
        .await;
        run_cmd_inherit("git", &["fetch", "origin", "main"], &repo_dir).await?;
        run_cmd_inherit(
            "git",
            &["checkout", "-f", "-B", "main", "origin/main"],
            &repo_dir,
        )
        .await?;
    } else {
        println!("Pulling latest source code in {:?}...", repo_dir);
        run_cmd_inherit("git", &["fetch", "origin", "main"], &repo_dir).await?;
        run_cmd_inherit(
            "git",
            &["checkout", "-f", "-B", "main", "origin/main"],
            &repo_dir,
        )
        .await?;
    }

    let ui_dir = repo_dir.join("ui");
    if ui_dir.join("package.json").exists() {
        println!("Rebuilding Web UI...");
        let npm_bin = if cfg!(windows) { "npm.cmd" } else { "npm" };
        run_cmd_inherit(npm_bin, &["install"], &ui_dir).await?;
        run_cmd_inherit(npm_bin, &["run", "build"], &ui_dir).await?;
    }

    println!("Building optimized ProTube binary...");
    run_cmd_inherit("cargo", &["build", "--release", "--workspace"], &repo_dir).await?;

    let exe_name = if cfg!(windows) {
        "protube.exe"
    } else {
        "protube"
    };
    let built_bin = repo_dir.join("target").join("release").join(exe_name);
    if !built_bin.exists() {
        bail!("Build succeeded but {:?} was not found", built_bin);
    }

    let current_exe = std::env::current_exe()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let tmp_copy = current_exe.with_extension("new");
        std::fs::copy(&built_bin, &tmp_copy)?;
        std::fs::set_permissions(&tmp_copy, std::fs::Permissions::from_mode(0o755))?;
        std::fs::rename(&tmp_copy, &current_exe)?;
    }
    #[cfg(windows)]
    {
        let backup = current_exe.with_extension("exe.old");
        std::fs::remove_file(&backup).ok();
        std::fs::rename(&current_exe, &backup)?;
        std::fs::copy(&built_bin, &current_exe)?;
    }

    Ok(())
}

async fn run_cmd_inherit(bin: &str, args: &[&str], dir: &Path) -> Result<()> {
    let status = tokio::process::Command::new(bin)
        .args(args)
        .current_dir(dir)
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .await
        .with_context(|| format!("Failed to execute `{bin}`"))?;
    if !status.success() {
        bail!("Command `{bin} {}` exited with {}", args.join(" "), status);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sha_prefix_matching_and_sha256sum_parser() {
        assert!(sha_matches("fdc6841abcdef", "fdc6841"));
        assert!(sha_matches("FDC6841", "fdc684199999"));
        assert!(!sha_matches("unknown", "fdc6841"));
        assert!(!sha_matches("abc", "abc1234"));
        assert!(!sha_matches("1111111", "2222222"));

        let sums = "\
0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  protube-linux-x86_64
fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210 *protube-windows-x86_64.exe
";
        assert_eq!(
            parse_sha256_for_asset(sums, "protube-linux-x86_64").as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        assert_eq!(
            parse_sha256_for_asset(sums, "protube-windows-x86_64.exe").as_deref(),
            Some("fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210")
        );
        assert!(parse_sha256_for_asset(sums, "missing-bin").is_none());
    }
}
