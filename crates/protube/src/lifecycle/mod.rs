//! Per-user application ownership, bounded installation and safe removal.
//! Metadata never grants deletion authority: every target is derived independently.
use anyhow::{bail, Context, Result};
use protube_core::path_guard::is_symlink_or_reparse;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{IsTerminal, Read, Write},
    path::{Component, Path, PathBuf},
    process::Stdio,
    sync::{
        atomic::{AtomicBool, Ordering},
        OnceLock,
    },
};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
mod windows_shortcut;

static EXECUTABLE: OnceLock<PathBuf> = OnceLock::new();
static RESTART: AtomicBool = AtomicBool::new(false);
static RESTART_ARGS: OnceLock<Vec<String>> = OnceLock::new();
#[doc(hidden)]
pub const MAX_METADATA: u64 = 64 * 1024;
const MAX_BINARY: u64 = 512 * 1024 * 1024;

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
fn nonce() -> String {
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
fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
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
fn remove_plain_file(p: &Path) -> Result<()> {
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
fn display(p: &Path) -> String {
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
fn is_package_path(p: &Path) -> bool {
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
fn reject_legacy_instances(layout: &Layout) -> Result<()> {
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
pub async fn launch_verified_process(
    exe: &Path,
    args: &[String],
    state: &RestartState,
) -> Result<std::process::Child> {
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
    launch_verified_process(&exe, &args, &state).await?;
    Ok(())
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
pub(crate) struct BinaryReplacement {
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
pub(crate) async fn commit_verified_update(staged: &Path, target: &Path) -> Result<()> {
    let replacement = BinaryReplacement::begin(staged, target)?;
    finish_update_publication(replacement, target).await
}
pub(crate) async fn finish_update_publication(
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
