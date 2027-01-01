use std::{
    fs,
    path::{Path, PathBuf},
    process::Stdio,
};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::ops::{executable, operation_guard_for, record_updated_binary, validate_update_target};
#[cfg(windows)]
use super::windows;
use super::{
    display, ensure_plain_path, hash_file, inspect_binary, nonce, private_dir, read_json,
    remove_plain_file, write_json, Layout, RestartState,
};

#[cfg(windows)]
pub async fn run_helper(token: &str) -> Result<()> {
    windows::run_helper(token).await
}

#[doc(hidden)]
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeferredArtifact {
    pub path: PathBuf,
    pub sha256: String,
}
/// Only deletion failures for known application-created artifacts enter this ledger.
/// The ledger itself is not deletion authority: location, name and content are rechecked.
pub fn record_deferred_artifact(layout: &Layout, path: &Path, digest: &str) -> Result<()> {
    layout.validate()?;
    ensure_plain_path(path)?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .context("Invalid artifact name")?;
    if !owned_artifact_name(name) {
        bail!("Not an application artifact")
    }
    private_dir(&layout.control)?;
    let key = Sha256::digest(path.to_string_lossy().as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    write_json(
        &layout.control.join(format!("cleanup-{key}.json")),
        &DeferredArtifact {
            path: path.into(),
            sha256: digest.into(),
        },
    )
}
fn owned_artifact_name(name: &str) -> bool {
    if let Some(token) = name
        .strip_prefix(".protube-backup-")
        .and_then(|s| s.strip_suffix(".old"))
    {
        return token.len() == 32 && token.bytes().all(|c| c.is_ascii_hexdigit());
    }
    if let Some(token) = name
        .strip_prefix("uninstall-")
        .and_then(|s| s.strip_suffix(".exe"))
    {
        return token.len() == 32 && token.bytes().all(|c| c.is_ascii_hexdigit());
    }
    for prefix in ["protube.bak.", "protube.exe.old."] {
        if let Some(pid) = name.strip_prefix(prefix) {
            return pid.parse::<u32>().is_ok();
        }
    }
    false
}
pub fn cleanup_recorded_artifacts() -> Result<()> {
    let layout = Layout::for_user()?;
    let current = executable()?;
    cleanup_recorded_in(&layout, &current)
}
#[doc(hidden)]
pub fn cleanup_recorded_in(layout: &Layout, current: &Path) -> Result<()> {
    validate_update_target(current)?;
    if !layout.control.exists() {
        return Ok(());
    }
    let _operation = operation_guard_for(current)?;
    for entry in fs::read_dir(&layout.control)?.take(128) {
        let path = entry?.path();
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if !name.starts_with("cleanup-") || !name.ends_with(".json") {
            continue;
        }
        let artifact: DeferredArtifact = match read_json(&path) {
            Ok(a) => a,
            Err(_) => continue,
        };
        let allowed = [
            current.parent(),
            layout.executable.parent(),
            Some(layout.control.as_path()),
        ];
        if artifact.path == current.to_path_buf()
            || !allowed.contains(&artifact.path.parent())
            || !owned_artifact_name(
                artifact
                    .path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(""),
            )
        {
            continue;
        }
        if !artifact.path.exists() {
            remove_plain_file(&path)?;
            continue;
        }
        if hash_file(&artifact.path).is_ok_and(|h| h == artifact.sha256)
            && remove_plain_file(&artifact.path).is_ok()
        {
            remove_plain_file(&path)?;
        }
    }
    Ok(())
}

/// Shared binary transaction for installation and both updater paths.
/// The previous executable remains recoverable until metadata/integrations commit.
#[doc(hidden)]
pub struct BinaryReplacement {
    target: PathBuf,
    backup: Option<PathBuf>,
    previous_hash: Option<String>,
    committed: bool,
}
impl BinaryReplacement {
    pub(crate) fn begin(staged: &Path, target: &Path) -> Result<Self> {
        ensure_plain_path(staged)?;
        ensure_plain_path(target)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(staged, fs::Permissions::from_mode(0o700))?;
        }
        let previous_hash = if target.exists() {
            Some(hash_file(target)?)
        } else {
            None
        };
        let backup = if target.exists() {
            let p = target
                .parent()
                .context("No target directory")?
                .join(format!(".protube-backup-{}.old", nonce()));
            fs::rename(target, &p)
                .context("Close running instances before replacing a locked executable")?;
            Some(p)
        } else {
            None
        };
        let mut transaction = Self {
            target: target.into(),
            backup,
            previous_hash,
            committed: false,
        };
        if let Err(e) = fs::rename(staged, target) {
            transaction.rollback()?;
            return Err(e.into());
        }
        Ok(transaction)
    }
    pub(crate) fn rollback(&mut self) -> Result<()> {
        if self.committed {
            return Ok(());
        }
        if let Some(backup) = &self.backup {
            if backup.exists() {
                remove_plain_file(&self.target)?;
                fs::rename(backup, &self.target).with_context(|| {
                    format!("Rollback failed. Recover {} manually", display(backup))
                })?;
            }
        } else {
            remove_plain_file(&self.target)?;
        }
        self.committed = true;
        Ok(())
    }
    pub(crate) fn verify_version(&self) -> Result<()> {
        let mut child = std::process::Command::new(&self.target)
            .arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            if let Some(status) = child.try_wait()? {
                if !status.success() {
                    bail!("New executable version check failed")
                };
                return Ok(());
            }
            if std::time::Instant::now() >= limit {
                let _ = child.kill();
                let _ = child.wait();
                bail!("New executable version check timed out")
            };
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    pub(crate) fn commit(mut self, layout: Option<&Layout>) -> Result<()> {
        self.committed = true;
        if let Some(backup) = &self.backup {
            if fs::remove_file(backup).is_err() {
                if let (Some(l), Some(hash)) = (layout, self.previous_hash.as_deref()) {
                    if let Err(e) = record_deferred_artifact(l, backup, hash) {
                        eprintln!("Cleanup recording deferred: {e}");
                    }
                }
                println!("Previous binary cleanup deferred: {}", display(backup));
            }
        }
        Ok(())
    }
}
impl Drop for BinaryReplacement {
    fn drop(&mut self) {
        if !self.committed {
            let _ = self.rollback();
        }
    }
}

/// Coordinate binary publication, installation metadata and restart state under the updater's lock.
#[doc(hidden)]
pub async fn commit_verified_update(staged: &Path, target: &Path) -> Result<()> {
    let replacement = BinaryReplacement::begin(staged, target)?;
    finish_update_publication(replacement, target).await
}
#[doc(hidden)]
pub async fn finish_update_publication(
    mut replacement: BinaryReplacement,
    target: &Path,
) -> Result<()> {
    let layout = Layout::for_user()?;
    let old_manifest = layout.read_manifest()?;
    let restart_path = layout.control.join("restart-required.json");
    let old_restart: Option<RestartState> = if restart_path.exists() {
        Some(read_json(&restart_path)?)
    } else {
        None
    };
    #[cfg(windows)]
    let registration = if target == layout.executable && old_manifest.is_some() {
        Some(windows::snapshot(
            &layout,
            old_manifest
                .as_ref()
                .is_some_and(|m| m.integrations.iter().any(|i| i == "start_menu")),
        )?)
    } else {
        None
    };
    let result: Result<()> = async {
        inspect_binary(target).await?;
        record_updated_binary(target).await?;
        Ok(())
    }
    .await;
    if let Err(error) = result {
        replacement.rollback()?;
        if let Some(m) = old_manifest {
            write_json(&layout.manifest_path(), &m)?;
        }
        match old_restart {
            Some(state) => write_json(&restart_path, &state)?,
            None => remove_plain_file(&restart_path)?,
        }
        #[cfg(windows)]
        if let Some(before) = registration {
            windows::restore_registration(&layout, before)?;
        }
        return Err(error)
            .context("Update registration failed; restored previous executable and metadata");
    }
    replacement.commit(Some(&layout))
}
