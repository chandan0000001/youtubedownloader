//! Per-user application ownership, bounded installation and safe removal.
//! Metadata never grants deletion authority: every target is derived independently.
use anyhow::{bail, Context, Result};
use protube_core::path_guard::is_symlink_or_reparse;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    process::Stdio,
    sync::{atomic::AtomicBool, OnceLock},
};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
mod windows_shortcut;

pub(super) static EXECUTABLE: OnceLock<PathBuf> = OnceLock::new();
pub(super) static RESTART: AtomicBool = AtomicBool::new(false);
pub(super) static RESTART_ARGS: OnceLock<Vec<String>> = OnceLock::new();
#[doc(hidden)]
pub const MAX_METADATA: u64 = 64 * 1024;
pub(super) const MAX_BINARY: u64 = 512 * 1024 * 1024;

/// Explicit unlock also releases the lock if a concurrently spawned child briefly
/// inherited the open file description before exec closed its descriptors.
pub struct LifecycleLock(#[doc(hidden)] pub File);
impl Drop for LifecycleLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InstallMethod {
    ShellScript,
    PowerShellScript,
    DirectExecutable,
    Portable,
    DeveloperSource,
    Legacy,
    Custom,
    PackageManaged,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstallManifest {
    pub schema_version: u32,
    pub application: String,
    pub method: InstallMethod,
    pub scope: String,
    pub executable: PathBuf,
    pub version: String,
    pub commit: String,
    pub sha256: String,
    pub integrations: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestartState {
    pub previous_version: String,
    pub installed_version: String,
    #[serde(default)]
    pub installed_commit: String,
    pub sha256: String,
}
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum LifecycleOutcome {
    Installed { executable: PathBuf },
    Removed,
    RemovalPending { helper: PathBuf },
    DryRun,
    Cancelled,
    ManualRemoval { executable: PathBuf, reason: String },
}
#[derive(Clone, Debug)]
pub struct Layout {
    pub home: PathBuf,
    pub executable: PathBuf,
    pub control: PathBuf,
    pub data: PathBuf,
    pub config: PathBuf,
    pub cache: PathBuf,
}
impl Layout {
    pub fn for_user() -> Result<Self> {
        let home = dirs::home_dir().context("Cannot determine user home")?;
        let data = dirs::data_local_dir()
            .context("Cannot determine local application data")?
            .join("protube");
        let config = dirs::config_dir()
            .context("Cannot determine configuration directory")?
            .join("protube");
        let cache = dirs::cache_dir()
            .context("Cannot determine cache directory")?
            .join("protube");
        #[cfg(windows)]
        let executable = dirs::data_local_dir()
            .context("Missing LOCALAPPDATA")?
            .join("ProTube/bin/protube.exe");
        #[cfg(not(windows))]
        let executable = home.join(".local/bin/protube");
        // Lifecycle ownership is independent of application data/XDG overrides.
        let control = home.join(".protube/lifecycle");
        let x = Self {
            home,
            executable,
            control,
            data,
            config,
            cache,
        };
        ensure_plain_path(&x.home)?;
        Ok(x)
    }
    pub fn validate(&self) -> Result<()> {
        ensure_plain_path(&self.home)?;
        if self.home.parent().is_none() {
            bail!("Refusing filesystem root as home")
        }
        for p in [&self.executable, &self.control] {
            if !p.starts_with(&self.home) || p == &self.home {
                bail!("Lifecycle paths must be within the user home")
            }
            ensure_plain_path(p)?;
        }
        Ok(())
    }
    pub fn manifest_path(&self) -> PathBuf {
        self.control.join("installation.json")
    }
    pub fn lock(&self, name: &str, shared: bool) -> Result<LifecycleLock> {
        ensure_plain_path(&self.home)?;
        ensure_plain_path(&self.control)?;
        if !self.control.starts_with(&self.home) || self.control == self.home {
            bail!("Lifecycle locks must be within the user profile")
        }
        private_dir(&self.control)?;
        let p = self.control.join(name);
        ensure_plain_path(&p)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(p)?;
        if shared {
            file.try_lock_shared()
                .context("Another lifecycle operation is in progress")?
        } else {
            file.try_lock()
                .context("Another ProTube process holds this lifecycle lock; close it and retry")?
        }
        Ok(LifecycleLock(file))
    }
    pub fn read_manifest(&self) -> Result<Option<InstallManifest>> {
        let p = self.manifest_path();
        if !p.exists() {
            return Ok(None);
        }
        let m: InstallManifest = read_json(&p)?;
        self.validate_manifest(&m)?;
        Ok(Some(m))
    }
    pub fn validate_manifest(&self, m: &InstallManifest) -> Result<()> {
        self.validate()?;
        if m.schema_version != 1
            || m.application != "ProTube"
            || m.scope != "user"
            || m.executable != self.executable
            || crate::updater::parse_semver(&m.version).is_none()
            || m.sha256.len() != 64
            || !m.sha256.bytes().all(|b| b.is_ascii_hexdigit())
            || m.commit.is_empty()
            || m.integrations.iter().any(|x| {
                !matches!(
                    x.as_str(),
                    "windows_apps" | "dedicated_path" | "shell_path" | "start_menu"
                )
            })
        {
            bail!("Invalid or unsafe installation manifest; inspect it manually")
        }
        ensure_plain_path(&m.executable)?;
        Ok(())
    }
    pub fn detect(&self, current: &Path) -> Result<InstallMethod> {
        ensure_plain_path(current)?;
        if is_package_path(current) {
            return Ok(InstallMethod::PackageManaged);
        }
        if current == self.executable {
            return Ok(self
                .read_manifest()?
                .map(|m| m.method)
                .unwrap_or(InstallMethod::Legacy));
        }
        if current
            .ancestors()
            .take(5)
            .any(|p| p.join("Cargo.toml").is_file() && p.join("crates/protube").is_dir())
        {
            return Ok(InstallMethod::DeveloperSource);
        }
        let n = current.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if n == crate::updater::release_asset_name() {
            return Ok(InstallMethod::DirectExecutable);
        }
        if matches!(n, "protube" | "protube.exe") {
            return Ok(InstallMethod::Portable);
        }
        Ok(InstallMethod::Custom)
    }
    pub fn purge_files(&self) -> Result<Vec<PathBuf>> {
        // Never interpret arbitrary overrides or settings.output_dir as deletion authority.
        for key in [
            "PROTUBE_DATA_DIR",
            "PROTUBE_CONFIG_DIR",
            "PROTUBE_CACHE_DIR",
        ] {
            if std::env::var_os(key).is_some() {
                bail!("Purge refuses {key}; unset overrides and inspect custom data manually")
            }
        }
        self.validate()?;
        for p in [&self.data, &self.config, &self.cache] {
            ensure_plain_path(p)?;
            if !p.starts_with(&self.home) || p == &self.home {
                bail!("Purge refuses application data outside the user profile")
            }
        }
        let files = vec![
            self.data.join("db.sqlite"),
            self.data.join("db.sqlite-wal"),
            self.data.join("db.sqlite-shm"),
            self.config.join("instagram_cookies.txt"),
        ];
        for p in &files {
            ensure_plain_path(p)?;
        }
        Ok(files)
    }
    pub async fn install(&self, source: &Path, method: InstallMethod) -> Result<LifecycleOutcome> {
        self.install_with_options(source, method, false).await
    }
    pub async fn install_with_options(
        &self,
        source: &Path,
        method: InstallMethod,
        start_menu: bool,
    ) -> Result<LifecycleOutcome> {
        #[cfg(not(windows))]
        if start_menu {
            bail!("--start-menu is supported only on Windows")
        }

        self.validate()?;
        ensure_plain_path(source)?;
        if is_package_path(source) {
            bail!("Use the owning package manager for this installation")
        }
        let _lock = self.lock("operation.lock", false)?;
        let identity = inspect_binary(source).await?;
        let source_hash = hash_file(source)?;
        let old_manifest = self.read_manifest()?;
        if self.executable.exists() {
            if let Some(m) = &old_manifest {
                if hash_file(&self.executable)? != m.sha256 {
                    bail!("Installed executable does not match ownership metadata")
                }
            }
            let old = inspect_binary(&self.executable)
                .await
                .context("Refusing to overwrite an unrelated executable")?;
            if crate::updater::parse_semver(&old.version)
                > crate::updater::parse_semver(&identity.version)
            {
                bail!(
                    "Refusing to downgrade v{} to v{}",
                    old.version,
                    identity.version
                )
            }
        }
        let parent = self
            .executable
            .parent()
            .context("Invalid managed location")?;
        let size = fs::metadata(source)?.len();
        let required = size.saturating_mul(3).saturating_add(1024 * 1024);
        // GetDiskFreeSpaceExW requires a directory, including on repeated installs
        // where the destination executable already exists.
        let available = protube_core::estimator::inspect_volume(parent).available_bytes;
        if available < required {
            bail!("Insufficient storage for staging and rollback: need {required} bytes, available {available} bytes at {}", display(parent))
        }
        fs::create_dir_all(parent)?;
        ensure_plain_path(parent)?;
        let stage = parent.join(format!(".protube-install-{}.tmp", nonce()));
        let mut transaction: Option<BinaryReplacement> = None;
        #[cfg(windows)]
        let registration_snapshot = windows::snapshot(
            self,
            start_menu
                || old_manifest
                    .as_ref()
                    .is_some_and(|m| m.integrations.iter().any(|i| i == "start_menu")),
        )?;
        copy_new(source, &stage)?;
        let result: Result<()> = async {
            if hash_file(&stage)? != source_hash {
                bail!("Staged binary hash mismatch")
            }
            let staged = inspect_binary(&stage).await?;
            if staged.version != identity.version || staged.commit != identity.commit {
                bail!("Staged identity mismatch")
            }
            transaction = Some(BinaryReplacement::begin(&stage, &self.executable)?);
            let installed = inspect_binary(&self.executable).await?;
            if installed.version != identity.version || hash_file(&self.executable)? != source_hash
            {
                bail!("Post-installation verification failed")
            }
            let mut m = InstallManifest {
                schema_version: 1,
                application: "ProTube".into(),
                method,
                scope: "user".into(),
                executable: self.executable.clone(),
                version: identity.version,
                commit: identity.commit,
                sha256: source_hash,
                integrations: vec![],
            };
            #[cfg(windows)]
            {
                windows::register(self, &m)?;
                m.integrations = vec!["windows_apps".into(), "dedicated_path".into()];
                if start_menu
                    || old_manifest
                        .as_ref()
                        .is_some_and(|m| m.integrations.iter().any(|i| i == "start_menu"))
                {
                    windows_shortcut::create(self)?;
                    m.integrations.push("start_menu".into());
                }
            }
            #[cfg(not(windows))]
            {
                m.integrations = vec!["shell_path".into()];
                write_shell_path(self)?;
            }
            write_json(&self.manifest_path(), &m)?;
            Ok(())
        }
        .await;
        if let Err(e) = result {
            if let Some(mut transaction) = transaction.take() {
                transaction.rollback()?;
            }
            #[cfg(not(windows))]
            if old_manifest.is_none() {
                let _ = remove_shell_activation(self);
                let _ = remove_plain_file(&self.control.join("path.sh"));
            }
            #[cfg(windows)]
            windows::restore_registration(self, registration_snapshot)?;
            let _ = fs::remove_file(&stage);
            return Err(e);
        }
        if let Some(transaction) = transaction.take() {
            transaction.commit(Some(self))?;
        }
        Ok(LifecycleOutcome::Installed {
            executable: self.executable.clone(),
        })
    }
    pub async fn uninstall(
        &self,
        current: &Path,
        purge: bool,
        dry_run: bool,
        confirmed: bool,
    ) -> Result<LifecycleOutcome> {
        self.validate()?;
        let method = self.detect(current)?;
        if current != self.executable || method == InstallMethod::PackageManaged {
            return Ok(LifecycleOutcome::ManualRemoval{executable:current.into(),reason:"This executable is not a managed installation. Delete only this file after closing ProTube; keep its source/extraction directory. Package installations must use their package manager.".into()});
        }
        let m = self.read_manifest()?;
        if self.executable.exists() {
            if let Some(m) = &m {
                if hash_file(&self.executable)? != m.sha256 {
                    bail!("Ownership hash mismatch; refusing removal")
                }
            }
            inspect_binary(&self.executable)
                .await
                .context("Refusing to delete an unverified legacy executable")?;
        }
        let extra = if purge { self.purge_files()? } else { vec![] };
        println!(
            "Installation method: {method:?}\nExecutable: {}",
            display(&self.executable)
        );
        println!("Remove: {}", display(&self.manifest_path()));
        for p in &extra {
            println!("Purge: {}", display(p));
        }
        println!("Preserve: downloaded media, user-supplied cookies, source repositories and ALL shared dependencies. {}",if purge{"Only the listed ProTube data files are purged. Inactive caches may be removed manually."}else{"Settings, history and managed cookies are preserved."});
        let runtime_path = self.control.join("runtime.lock");
        let runtime_active = if runtime_path.exists() {
            ensure_plain_path(&runtime_path)?;
            let f = OpenOptions::new()
                .read(true)
                .write(true)
                .open(runtime_path)?;
            f.try_lock().is_err()
        } else {
            false
        };
        let legacy_active = reject_legacy_instances(self).is_err();
        println!(
            "Other instances: {}",
            if runtime_active || legacy_active {
                "active or not safely verifiable; close/inspect them before removal"
            } else {
                "no active instance detected"
            }
        );
        if dry_run {
            return Ok(LifecycleOutcome::DryRun);
        }
        if !confirmed {
            return Ok(LifecycleOutcome::Cancelled);
        }
        let _operation = self.lock("operation.lock", false)?;
        let _runtime = self.lock("runtime.lock", false)?;
        reject_legacy_instances(self)?;
        #[cfg(windows)]
        {
            if self.executable.exists() && std::env::current_exe()? == self.executable {
                return windows::schedule_uninstall(self, extra);
            }
        }
        self.remove_owned(&extra, m.as_ref())?;
        Ok(LifecycleOutcome::Removed)
    }
    #[doc(hidden)]
    pub fn remove_owned(&self, extra: &[PathBuf], m: Option<&InstallManifest>) -> Result<()> {
        self.validate()?;

        #[cfg(not(windows))]
        if m.is_some_and(|m| m.integrations.iter().any(|i| i == "shell_path")) {
            remove_shell_activation(self)?;
        }
        remove_plain_file(&self.executable)?;
        #[cfg(windows)]
        windows::unregister(self, m)?;
        for p in extra {
            remove_plain_file(p)?;
        }
        remove_plain_file(&self.manifest_path())?;
        remove_plain_file(&self.control.join("restart-required.json"))?;
        #[cfg(not(windows))]
        remove_plain_file(&self.control.join("path.sh"))?;
        if self.executable.exists() {
            bail!("Executable still exists; removal incomplete")
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct BinaryIdentity {
    pub version: String,
    pub commit: String,
}
pub async fn inspect_binary(path: &Path) -> Result<BinaryIdentity> {
    ensure_plain_path(path)?;
    let mut command = tokio::process::Command::new(path);
    command.arg("--build-info").stdin(Stdio::null());
    let (raw, _) = protube_core::process::run_bounded_output(
        command,
        std::time::Duration::from_secs(10),
        None,
        None,
    )
    .await?;
    if raw.len() > 8192 {
        bail!("Executable identity response too large")
    }
    let first = raw.lines().next().context("Missing build identity")?;
    let Some(v) = first.strip_prefix("ProTube v") else {
        bail!("Not a ProTube executable")
    };
    let (version, commit) = v.split_once(" (").context("Invalid build identity")?;
    let commit = commit.trim_end_matches(')');
    if crate::updater::parse_semver(version).is_none()
        || commit.is_empty()
        || !raw.contains("Repository:     https://github.com/chandan0000001/youtubedownloader")
    {
        bail!("Invalid ProTube identity")
    }
    Ok(BinaryIdentity {
        version: version.into(),
        commit: commit.into(),
    })
}
pub fn ensure_plain_path(path: &Path) -> Result<()> {
    if !path.is_absolute()
        || path
            .components()
            .any(|x| matches!(x, Component::ParentDir | Component::CurDir))
    {
        bail!("Refusing relative or traversing lifecycle path")
    }
    for p in path.ancestors() {
        if let Ok(m) = fs::symlink_metadata(p) {
            if is_symlink_or_reparse(&m) {
                bail!("Refusing symlink/reparse lifecycle path: {}", display(p))
            }
        }
    }
    Ok(())
}
#[doc(hidden)]
pub fn private_dir(path: &Path) -> Result<()> {
    ensure_plain_path(path)?;
    fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(windows)]
    windows::restrict_directory(path)?;
    ensure_plain_path(path)
}
pub(super) fn nonce() -> String {
    format!(
        "{:016x}{:016x}",
        rand::random::<u64>(),
        rand::random::<u64>()
    )
}
pub fn hash_file(path: &Path) -> Result<String> {
    ensure_plain_path(path)?;
    let mut f = File::open(path)?;
    if f.metadata()?.len() > MAX_BINARY {
        bail!("File exceeds lifecycle size limit")
    }
    let mut sha = Sha256::new();
    let mut b = [0u8; 65536];
    loop {
        let n = f.read(&mut b)?;
        if n == 0 {
            break;
        }
        sha.update(&b[..n]);
    }
    Ok(sha.finalize().iter().map(|b| format!("{b:02x}")).collect())
}
pub(super) fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    ensure_plain_path(path)?;
    let f = File::open(path)?;
    if f.metadata()?.len() > MAX_METADATA {
        bail!("Lifecycle metadata exceeds size limit")
    };
    Ok(serde_json::from_reader(f)?)
}
#[doc(hidden)]
pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    ensure_plain_path(path)?;
    let stage = path.with_extension(format!("{}.tmp", nonce()));
    let result = (|| -> Result<()> {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&stage)?;
        f.write_all(&serde_json::to_vec_pretty(value)?)?;
        f.sync_all()?;
        #[cfg(windows)]
        if path.exists() {
            let backup = path.with_extension("previous.json");
            ensure_plain_path(&backup)?;
            if backup.exists() {
                bail!("Metadata recovery file exists; inspect before retry")
            };
            fs::rename(path, &backup)?;
            if let Err(e) = fs::rename(&stage, path) {
                let _ = fs::rename(&backup, path);
                return Err(e.into());
            }
            let _ = fs::remove_file(backup);
            return Ok(());
        }
        fs::rename(&stage, path)?;
        Ok(())
    })();
    let _ = fs::remove_file(stage);
    result
}
#[doc(hidden)]
pub fn copy_new(from: &Path, to: &Path) -> Result<()> {
    let mut input = File::open(from)?;
    let mut output = OpenOptions::new().write(true).create_new(true).open(to)?;
    let result = (|| -> Result<()> {
        std::io::copy(&mut input, &mut output)?;
        output.sync_all()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(to, fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    })();
    drop(output);
    if result.is_err() {
        // Only this successful create_new grants ownership of the partial file.
        let _ = remove_plain_file(to);
    }
    result
}
pub(super) fn remove_plain_file(p: &Path) -> Result<()> {
    ensure_plain_path(p)?;
    match fs::symlink_metadata(p) {
        Ok(m) if m.is_file() => {
            fs::remove_file(p)?;
            Ok(())
        }
        Ok(_) => bail!("Refusing non-file deletion: {}", display(p)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}
pub(super) fn display(p: &Path) -> String {
    protube_core::paths::display_path(&p.to_string_lossy())
}
#[doc(hidden)]
pub fn conflicting_commands(path: &std::ffi::OsStr, source: &Path, target: &Path) -> Vec<PathBuf> {
    #[cfg(windows)]
    let names = ["protube.exe", "protube.cmd", "protube.bat", "protube.com"];
    #[cfg(not(windows))]
    let names = ["protube"];
    let mut found = Vec::new();
    for directory in std::env::split_paths(path).take(256) {
        for name in names {
            let candidate = directory.join(name);
            if candidate != source
                && candidate != target
                && candidate.is_file()
                && !found.contains(&candidate)
            {
                found.push(candidate);
                if found.len() == 8 {
                    return found;
                }
            }
        }
    }
    found
}
pub(super) fn is_package_path(p: &Path) -> bool {
    let normalized = p.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
    if [
        "/microsoft/winget/packages/",
        "/programdata/chocolatey/",
        "/scoop/apps/",
        "/opt/homebrew/bin/",
    ]
    .iter()
    .any(|s| normalized.contains(s))
    {
        return true;
    }

    [
        "/usr/bin",
        "/usr/local/Cellar",
        "/opt/homebrew/Cellar",
        "/nix/store",
        "/snap",
        "/bin",
    ]
    .iter()
    .any(|x| p.starts_with(x))
}
pub(super) fn reject_legacy_instances(layout: &Layout) -> Result<()> {
    let instances = layout.cache.join("tmp/instances");
    ensure_plain_path(&instances)?;
    if !instances.exists() {
        return Ok(());
    }
    for (index, entry) in fs::read_dir(instances)?.enumerate() {
        if index >= 512 {
            bail!("Too many legacy instances to verify safely; inspect the known instance directory before removal")
        }
        let p = entry?.path().join(".lock");
        ensure_plain_path(&p)?;
        if p.exists() {
            let f = OpenOptions::new().read(true).write(true).open(p)?;
            f.try_lock()
                .context("An active legacy ProTube instance is using storage; close it first")?;
        }
    }
    Ok(())
}
#[cfg(not(windows))]
#[doc(hidden)]
pub fn write_shell_path(layout: &Layout) -> Result<()> {
    // Never edit a user shell profile. Emit an inspectable fixed-directory activation file.
    let bin = layout
        .executable
        .parent()
        .context("Missing executable parent")?
        .to_string_lossy();
    let escaped = bin.replace('\'', "'\\''");
    let path = layout.control.join("path.sh");
    let text=format!("# ProTube PATH activation; shared directories are never deleted.\ncase \":$PATH:\" in *:'{escaped}':*) ;; *) export PATH='{escaped}':\"$PATH\" ;; esac\n");
    ensure_plain_path(&path)?;
    fs::write(path, text)?;
    let line = shell_profile_line(layout);
    for p in [
        layout.home.join(".profile"),
        layout.home.join(".bashrc"),
        layout.home.join(".zshrc"),
    ] {
        if p.file_name() != Some(std::ffi::OsStr::new(".profile")) && !p.exists() {
            continue;
        }
        ensure_plain_path(&p)?;
        let mut content = if p.exists() {
            read_profile(&p)?
        } else {
            String::new()
        };
        if !content.lines().any(|l| l == line) {
            if !content.ends_with('\n') {
                content.push('\n')
            }
            content.push_str(&line);
            content.push('\n');
            fs::write(&p, content)?;
        }
    }
    Ok(())
}
#[cfg(not(windows))]
fn shell_profile_line(layout: &Layout) -> String {
    format!(
        ". '{}' # ProTube lifecycle",
        display(&layout.control.join("path.sh")).replace('\'', "'\\''")
    )
}
#[cfg(not(windows))]
fn read_profile(path: &Path) -> Result<String> {
    let f = File::open(path)?;
    if f.metadata()?.len() > 2 * 1024 * 1024 {
        bail!("Shell profile is too large for safe modification")
    };
    let mut out = String::new();
    f.take(2 * 1024 * 1024 + 1).read_to_string(&mut out)?;
    Ok(out)
}
#[cfg(not(windows))]
#[doc(hidden)]
pub fn remove_shell_activation(layout: &Layout) -> Result<()> {
    let line = shell_profile_line(layout);
    for p in [
        layout.home.join(".profile"),
        layout.home.join(".bashrc"),
        layout.home.join(".zshrc"),
    ] {
        ensure_plain_path(&p)?;
        if p.exists() {
            let content = read_profile(&p)?;
            let clean = content
                .split_inclusive('\n')
                .filter(|l| l.trim_end_matches('\n') != line)
                .collect::<String>();
            if clean != content {
                fs::write(p, clean)?;
            }
        }
    }
    Ok(())
}

pub mod ops;
pub mod replace;

pub use ops::{
    executable, initialize_executable, launch_restart, launch_verified_process,
    operation_guard_for, record_updated_binary, request_restart, restart_requested, restart_state,
    run_cli, runtime_guard, set_restart_arguments, validate_update_target,
};
#[cfg(windows)]
pub use replace::run_helper;
pub use replace::{
    cleanup_recorded_artifacts, cleanup_recorded_in, commit_verified_update,
    finish_update_publication, record_deferred_artifact, BinaryReplacement, DeferredArtifact,
};
