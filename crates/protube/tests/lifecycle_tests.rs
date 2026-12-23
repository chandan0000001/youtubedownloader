//! Native executable tests. All writable filesystem/registry scopes are disposable.
use protube::lifecycle::{hash_file, InstallMethod, Layout, LifecycleOutcome};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
fn source() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_protube"))
}
fn fixture() -> (tempfile::TempDir, Layout) {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().to_path_buf();
    let l = Layout {
        home: home.clone(),
        executable: home.join(if cfg!(windows) {
            "bin/protube.exe"
        } else {
            "bin/protube"
        }),
        control: home.join("data/lifecycle"),
        data: home.join("data"),
        config: home.join("config"),
        cache: home.join("cache"),
    };
    (t, l)
}
#[tokio::test]
async fn fresh_repeat_install_and_normal_uninstall_preserve_data() {
    let (_t, l) = fixture();
    l.install(&source(), InstallMethod::DirectExecutable)
        .await
        .unwrap();
    let first = hash_file(&l.executable).unwrap();
    l.install(&source(), InstallMethod::DirectExecutable)
        .await
        .unwrap();
    assert_eq!(hash_file(&l.executable).unwrap(), first);
    let media = l.home.join("Downloads/video.mp4");
    fs::create_dir_all(media.parent().unwrap()).unwrap();
    fs::write(&media, "preserve").unwrap();
    fs::create_dir_all(&l.config).unwrap();
    fs::write(l.config.join("instagram_cookies.txt"), "private fixture").unwrap();
    fs::write(l.data.join("db.sqlite"), "history").unwrap();
    fs::write(l.executable.parent().unwrap().join("ffmpeg"), "shared").unwrap();
    let o = l
        .uninstall(&l.executable, false, false, true)
        .await
        .unwrap();
    assert!(matches!(o, LifecycleOutcome::Removed));
    assert!(media.exists());
    assert!(l.config.join("instagram_cookies.txt").exists());
    assert!(l.data.join("db.sqlite").exists());
    assert!(l.executable.parent().unwrap().join("ffmpeg").exists());
    l.uninstall(&l.executable, false, false, true)
        .await
        .unwrap();
}
#[tokio::test]
async fn legacy_unregistered_migration_preserves_history() {
    let (_t, l) = fixture();
    fs::create_dir_all(l.executable.parent().unwrap()).unwrap();
    fs::copy(source(), &l.executable).unwrap();
    fs::create_dir_all(&l.data).unwrap();
    fs::write(l.data.join("db.sqlite"), "legacy data").unwrap();
    assert_eq!(l.detect(&l.executable).unwrap(), InstallMethod::Legacy);
    l.install(&source(), InstallMethod::ShellScript)
        .await
        .unwrap();
    assert_eq!(
        l.read_manifest().unwrap().unwrap().method,
        InstallMethod::ShellScript
    );
    assert_eq!(
        fs::read_to_string(l.data.join("db.sqlite")).unwrap(),
        "legacy data"
    );
}
#[tokio::test]
async fn dry_run_and_declined_confirmation_do_not_delete() {
    let (_t, l) = fixture();
    l.install(&source(), InstallMethod::DirectExecutable)
        .await
        .unwrap();
    let before = hash_file(&l.executable).unwrap();
    assert!(matches!(
        l.uninstall(&l.executable, true, true, false).await.unwrap(),
        LifecycleOutcome::DryRun
    ));
    assert!(matches!(
        l.uninstall(&l.executable, true, false, false)
            .await
            .unwrap(),
        LifecycleOutcome::Cancelled
    ));
    assert_eq!(hash_file(&l.executable).unwrap(), before);
}
#[cfg(not(windows))]
#[tokio::test]
async fn explicit_purge_only_removes_named_managed_files() {
    let (_t, l) = fixture();
    l.install(&source(), InstallMethod::DirectExecutable)
        .await
        .unwrap();
    fs::create_dir_all(&l.config).unwrap();
    for p in l.purge_files().unwrap() {
        fs::write(p, "disposable").unwrap();
    }
    let other = l.config.join("supplied.txt");
    fs::write(&other, "keep").unwrap();
    l.uninstall(&l.executable, true, false, true).await.unwrap();
    assert!(other.exists());
    assert!(!l.data.join("db.sqlite").exists());
}
#[cfg(not(windows))]
#[tokio::test]
async fn failed_integration_rolls_back_existing_executable() {
    let (_t, l) = fixture();
    l.install(&source(), InstallMethod::DeveloperSource)
        .await
        .unwrap();
    let previous = hash_file(&l.executable).unwrap();
    fs::remove_file(l.home.join(".profile")).unwrap();
    fs::create_dir(l.home.join(".profile")).unwrap();
    assert!(l
        .install(&source(), InstallMethod::DirectExecutable)
        .await
        .is_err());
    assert_eq!(hash_file(&l.executable).unwrap(), previous);
}
#[tokio::test]
async fn tampered_owned_binary_cannot_be_uninstalled() {
    let (_t, l) = fixture();
    l.install(&source(), InstallMethod::DirectExecutable)
        .await
        .unwrap();
    fs::write(&l.executable, "unrelated replacement").unwrap();
    assert!(l
        .uninstall(&l.executable, false, false, true)
        .await
        .is_err());
    assert_eq!(
        fs::read_to_string(&l.executable).unwrap(),
        "unrelated replacement"
    );
}
#[tokio::test]
async fn active_runtime_blocks_uninstall() {
    let (_t, l) = fixture();
    l.install(&source(), InstallMethod::DirectExecutable)
        .await
        .unwrap();
    let _active = l.lock("runtime.lock", true).unwrap();
    assert!(l
        .uninstall(&l.executable, false, false, true)
        .await
        .is_err());
    assert!(l.executable.exists());
}
#[tokio::test]
async fn source_and_portable_files_are_never_automatically_deleted() {
    let (_t, l) = fixture();
    let portable = l.home.join(if cfg!(windows) {
        "portable.exe"
    } else {
        "portable"
    });
    fs::copy(source(), &portable).unwrap();
    let o = l.uninstall(&portable, true, false, true).await.unwrap();
    assert!(matches!(o, LifecycleOutcome::ManualRemoval { .. }));
    assert!(portable.exists());
    assert!(!l.control.exists());
}
#[tokio::test]
async fn installation_lock_blocks_competing_update_or_install() {
    let (_t, l) = fixture();
    let _guard = l.lock("operation.lock", false).unwrap();
    assert!(l
        .install(&source(), InstallMethod::DirectExecutable)
        .await
        .is_err());
    assert!(!l.executable.exists());
}
#[test]
fn lifecycle_help_and_info_do_not_require_download_dependencies() {
    let (_t, l) = fixture();
    let output = Command::new(source())
        .args(["--install-info"])
        .env("HOME", &l.home)
        .env("XDG_DATA_HOME", l.home.join("share"))
        .env("XDG_CONFIG_HOME", l.home.join("cfg"))
        .env("XDG_CACHE_HOME", l.home.join("cache"))
        .env("PATH", "")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).unwrap();
    let info: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert!(info["managed_executable"].is_string());
    assert!(text.contains("managed_executable"));
    assert!(!l.data.join("db.sqlite").exists());
}
#[test]
fn incomplete_lifecycle_flags_are_rejected() {
    for args in [
        vec!["--purge"],
        vec!["--dry-run"],
        vec!["--install", "--uninstall"],
        vec!["--install", "--doctor"],
    ] {
        let status = Command::new(source())
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(!status.success());
    }
}
#[test]
fn source_directory_is_preserved_by_detection() {
    let (_t, l) = fixture();
    let repo = l.home.join("project");
    fs::create_dir_all(repo.join("crates/protube")).unwrap();
    fs::create_dir_all(repo.join("target/release")).unwrap();
    fs::write(repo.join("Cargo.toml"), "[workspace]").unwrap();
    let exe = repo.join("target/release/protube");
    fs::write(&exe, "source build fixture").unwrap();
    assert_eq!(l.detect(&exe).unwrap(), InstallMethod::DeveloperSource);
    assert!(Path::new(&repo).exists());
}

#[cfg(windows)]
#[tokio::test]
async fn windows_registry_registration_uses_isolated_scope_and_safe_quoting() {
    use sha2::{Digest, Sha256};
    use winreg::{enums::*, RegKey};
    let (_t, l) = fixture();
    l.install(&source(), InstallMethod::PowerShellScript)
        .await
        .unwrap();
    let hash = Sha256::digest(l.control.to_string_lossy().as_bytes());
    let id = hash
        .iter()
        .take(12)
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let scope = format!(r"Software\ProTubeLifecycleTests\{id}");
    let root = RegKey::predef(HKEY_CURRENT_USER);
    let key = root.open_subkey(format!(r"{scope}\Uninstall")).unwrap();
    assert_eq!(
        key.get_value::<String, _>("DisplayName").unwrap(),
        "ProTube"
    );
    assert_eq!(
        key.get_value::<String, _>("DisplayVersion").unwrap(),
        env!("CARGO_PKG_VERSION")
    );
    assert_eq!(
        key.get_value::<String, _>("UninstallString").unwrap(),
        format!("\"{}\" --uninstall", l.executable.display())
    );
    drop(key);
    l.uninstall(&l.executable, false, false, true)
        .await
        .unwrap();
    assert!(root.open_subkey(format!(r"{scope}\Uninstall")).is_err());
    root.delete_subkey_all(scope).unwrap();
}
#[cfg(windows)]
#[tokio::test]
async fn locked_windows_executable_preserves_registration_and_files() {
    use std::os::windows::fs::OpenOptionsExt;
    let (_t, l) = fixture();
    l.install(&source(), InstallMethod::DirectExecutable)
        .await
        .unwrap();
    let _locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&l.executable)
        .unwrap();
    assert!(l
        .uninstall(&l.executable, false, false, true)
        .await
        .is_err());
    assert!(l
        .install(&source(), InstallMethod::DirectExecutable)
        .await
        .is_err());
    assert!(l.executable.exists());
    assert!(l.read_manifest().unwrap().is_some());
}
#[cfg(windows)]
#[test]
fn rejects_windows_reparse_parent() {
    let (_t, l) = fixture();
    let target = l.home.join("real");
    fs::create_dir_all(&target).unwrap();
    let link = l.home.join("link");
    std::os::windows::fs::symlink_dir(&target, &link)
        .expect("Windows runner requires symlink creation rights for reparse QA");
    assert!(protube::lifecycle::ensure_plain_path(&link.join("file")).is_err());
}
#[tokio::test]
async fn verified_process_handoff_and_restart_failure_recovery() {
    use protube::lifecycle::{inspect_binary, launch_verified_process, RestartState};
    let identity = inspect_binary(&source()).await.unwrap();
    let state = RestartState {
        previous_version: "0.1.6".into(),
        installed_version: identity.version,
        installed_commit: identity.commit,
        sha256: hash_file(&source()).unwrap(),
    };
    let mut process = launch_verified_process(&source(), &["--build-info".into()], &state)
        .await
        .unwrap();
    assert!(process.wait().unwrap().success());
    assert!(
        launch_verified_process(&source(), &["--update".into()], &state)
            .await
            .is_err()
    );
    let bad = RestartState {
        sha256: "0".repeat(64),
        ..state
    };
    assert!(launch_verified_process(&source(), &[], &bad).await.is_err());
    assert!(source().exists());
}
#[cfg(unix)]
#[tokio::test]
async fn newer_existing_version_is_preserved() {
    use std::os::unix::fs::PermissionsExt;
    let (_t, l) = fixture();
    fs::create_dir_all(l.executable.parent().unwrap()).unwrap();
    fs::write(&l.executable,"#!/bin/sh\necho 'ProTube v9.0.0 (aaaaaaaaaaaa)'\necho 'Repository:     https://github.com/chandan0000001/youtubedownloader'\n").unwrap();
    fs::set_permissions(&l.executable, fs::Permissions::from_mode(0o700)).unwrap();
    let before = hash_file(&l.executable).unwrap();
    assert!(l
        .install(&source(), InstallMethod::DirectExecutable)
        .await
        .is_err());
    assert_eq!(hash_file(&l.executable).unwrap(), before);
}
