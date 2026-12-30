use std::fs;
use std::path::{Path, PathBuf};

use protube::lifecycle::*;
#[test]
fn staged_copy_never_overwrites_or_removes_an_existing_file() {
    let t = tempfile::tempdir().unwrap();
    let source = t.path().join("source");
    let target = t.path().join("target");
    fs::write(&source, "new").unwrap();
    fs::write(&target, "preserve").unwrap();
    assert!(copy_new(&source, &target).is_err());
    assert_eq!(fs::read_to_string(target).unwrap(), "preserve");
}
#[cfg(unix)]
#[test]
fn failed_staged_copy_removes_only_its_partial_output() {
    let t = tempfile::tempdir().unwrap();
    let target = t.path().join("partial");
    // Opening a directory succeeds on Unix, but reading it as a file fails.
    assert!(copy_new(t.path(), &target).is_err());
    assert!(!target.exists());
    assert!(t.path().is_dir());
}
fn layout() -> (tempfile::TempDir, Layout) {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().to_path_buf();
    let l = Layout {
        executable: home.join("bin/protube"),
        control: home.join("data/lifecycle"),
        data: home.join("data"),
        config: home.join("config"),
        cache: home.join("cache"),
        home,
    };
    (t, l)
}
#[test]
fn command_conflicts_are_reported_without_executing_or_modifying_them() {
    let (_t, l) = layout();
    let directory = l.home.join("other-bin");
    fs::create_dir(&directory).unwrap();
    let other = directory.join(if cfg!(windows) {
        "protube.exe"
    } else {
        "protube"
    });
    fs::write(&other, "unrelated command; never execute").unwrap();
    let path = std::env::join_paths([&directory, &directory]).unwrap();
    assert_eq!(
        conflicting_commands(&path, &l.executable, &l.executable),
        vec![other.clone()]
    );
    assert_eq!(
        fs::read_to_string(&other).unwrap(),
        "unrelated command; never execute"
    );
}
fn manifest(l: &Layout) -> InstallManifest {
    InstallManifest {
        schema_version: 1,
        application: "ProTube".into(),
        method: InstallMethod::DirectExecutable,
        scope: "user".into(),
        executable: l.executable.clone(),
        version: "0.1.7".into(),
        commit: "a".repeat(12),
        sha256: "b".repeat(64),
        integrations: vec![],
    }
}
#[test]
fn validates_manifest_and_rejects_each_untrusted_field() {
    let (_t, l) = layout();
    let original = manifest(&l);
    l.validate_manifest(&original).unwrap();
    for field in [
        "schema",
        "application",
        "scope",
        "path",
        "version",
        "hash",
        "integration",
        "commit",
    ] {
        let mut m = original.clone();
        match field {
            "schema" => m.schema_version = 9,
            "application" => m.application = "Other".into(),
            "scope" => m.scope = "system".into(),
            "path" => m.executable = PathBuf::from("/tmp/unrelated"),
            "version" => m.version = "invalid".into(),
            "hash" => m.sha256 = "z".repeat(64),
            "integration" => m.integrations.push("remove-all".into()),
            _ => m.commit.clear(),
        };
        assert!(l.validate_manifest(&m).is_err(), "{field}");
    }
}
#[test]
fn manifest_refuses_unknown_deletion_fields() {
    let (_t, l) = layout();
    let mut v = serde_json::to_value(manifest(&l)).unwrap();
    v["delete_paths"] = serde_json::json!(["/"]);
    assert!(serde_json::from_value::<InstallManifest>(v).is_err());
}
#[test]
fn metadata_size_is_bounded() {
    let (_t, l) = layout();
    private_dir(&l.control).unwrap();
    fs::write(l.manifest_path(), vec![b' '; MAX_METADATA as usize + 1]).unwrap();
    assert!(l.read_manifest().is_err());
}
#[test]
fn refuses_relative_traversal_and_filesystem_root() {
    assert!(ensure_plain_path(Path::new("relative")).is_err());
    let (_t, mut l) = layout();
    l.home = PathBuf::from(std::path::MAIN_SEPARATOR.to_string());
    assert!(l.validate().is_err());
}
#[test]
fn lifecycle_locks_serialize_operations() {
    let (_t, l) = layout();
    let g = l.lock("operation.lock", false).unwrap();
    assert!(l.lock("operation.lock", false).is_err());
    drop(g);
    assert!(l.lock("operation.lock", false).is_ok());
}
#[test]
fn dropping_guard_releases_lock_with_a_duplicated_handle() {
    let (_t, l) = layout();
    let guard = l.lock("operation.lock", false).unwrap();
    let inherited = guard.0.try_clone().unwrap();
    assert!(l.lock("operation.lock", false).is_err());
    drop(guard);
    let next = l.lock("operation.lock", false).unwrap();
    drop(inherited);
    assert!(l.lock("operation.lock", false).is_err());
    drop(next);
    assert!(l.lock("operation.lock", false).is_ok());
}
#[test]
fn runtime_readers_prevent_exclusive_removal() {
    let (_t, l) = layout();
    let a = l.lock("runtime.lock", true).unwrap();
    let b = l.lock("runtime.lock", true).unwrap();
    assert!(l.lock("runtime.lock", false).is_err());
    drop(a);
    drop(b);
    assert!(l.lock("runtime.lock", false).is_ok());
}
#[test]
fn purge_targets_never_include_downloads_sources_or_supplied_cookies() {
    let (_t, l) = layout();
    let paths = l.purge_files().unwrap();
    assert_eq!(paths.len(), 4);
    assert!(paths.contains(&l.config.join("instagram_cookies.txt")));
    for p in paths {
        assert!(!p.starts_with(l.home.join("Downloads")));
        assert!(!p.starts_with(l.home.join("projects")));
    }
}
#[test]
fn missing_manifest_is_read_only() {
    let (_t, l) = layout();
    assert!(l.read_manifest().unwrap().is_none());
    assert!(!l.control.exists());
}
#[test]
fn removal_does_not_remove_shared_parent() {
    let (_t, l) = layout();
    fs::create_dir_all(l.executable.parent().unwrap()).unwrap();
    fs::write(l.executable.parent().unwrap().join("ffmpeg"), "shared").unwrap();
    private_dir(&l.control).unwrap();
    l.remove_owned(&[], None).unwrap();
    assert!(l.executable.parent().unwrap().join("ffmpeg").exists());
}
#[cfg(unix)]
#[test]
fn rejects_symlinked_metadata_executable_and_parent() {
    use std::os::unix::fs::symlink;
    let (_t, l) = layout();
    let real = l.home.join("real");
    fs::create_dir_all(&real).unwrap();
    symlink(&real, l.home.join("alias")).unwrap();
    assert!(ensure_plain_path(&l.home.join("alias/file")).is_err());
    private_dir(&l.control).unwrap();
    fs::write(real.join("manifest"), "{}").unwrap();
    symlink(real.join("manifest"), l.manifest_path()).unwrap();
    assert!(l.read_manifest().is_err());
}
#[cfg(not(windows))]
#[test]
fn shell_activation_is_idempotent_and_preserves_other_profile_lines() {
    let (_t, l) = layout();
    private_dir(&l.control).unwrap();
    fs::write(l.home.join(".profile"), "# user content\n").unwrap();
    write_shell_path(&l).unwrap();
    write_shell_path(&l).unwrap();
    let s = fs::read_to_string(l.home.join(".profile")).unwrap();
    assert_eq!(s.matches("# ProTube lifecycle").count(), 1);
    remove_shell_activation(&l).unwrap();
    assert_eq!(
        fs::read_to_string(l.home.join(".profile")).unwrap(),
        "# user content\n"
    );
}
#[cfg(not(windows))]
#[test]
fn path_activation_quotes_shell_metacharacters() {
    let (_t, mut l) = layout();
    l.control = l.home.join("data/life'$()cycle");
    private_dir(&l.control).unwrap();
    write_shell_path(&l).unwrap();
    let status = std::process::Command::new("bash")
        .args(["-n"])
        .arg(l.control.join("path.sh"))
        .status()
        .unwrap();
    assert!(status.success());
}
#[test]
fn deferred_cleanup_ignores_forged_paths_and_wrong_hashes() {
    let (_t, l) = layout();
    fs::create_dir_all(l.executable.parent().unwrap()).unwrap();
    private_dir(&l.control).unwrap();
    fs::write(&l.executable, "active").unwrap();
    let outside = l.home.join("media.mp4");
    fs::write(&outside, "preserve").unwrap();
    write_json(
        &l.control.join("cleanup-forged.json"),
        &DeferredArtifact {
            path: outside.clone(),
            sha256: hash_file(&outside).unwrap(),
        },
    )
    .unwrap();
    let artifact = l
        .executable
        .parent()
        .unwrap()
        .join(format!(".protube-backup-{}.old", "a".repeat(32)));
    fs::write(&artifact, "application artifact").unwrap();
    record_deferred_artifact(&l, &artifact, &"0".repeat(64)).unwrap();
    cleanup_recorded_in(&l, &l.executable).unwrap();
    assert!(outside.exists());
    assert!(artifact.exists());
    assert!(l.executable.exists());
    record_deferred_artifact(&l, &artifact, &hash_file(&artifact).unwrap()).unwrap();
    cleanup_recorded_in(&l, &l.executable).unwrap();
    assert!(!artifact.exists());
    assert!(outside.exists());
}
#[test]
fn externally_managed_update_locations_are_rejected() {
    for path in ["/usr/bin/protube", "/nix/store/abc/bin/protube"] {
        assert!(validate_update_target(Path::new(path)).is_err());
    }
}
