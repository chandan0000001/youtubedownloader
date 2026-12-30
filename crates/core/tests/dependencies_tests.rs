use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use protube_core::dependencies::*;
use protube_core::models::InputKind;
use tokio::sync::watch;

fn ok_probe(out: &str, path: &str) -> ProbeOutcome {
    ProbeOutcome::Executed {
        success: true,
        output: out.into(),
        executable_path: Some(path.into()),
    }
}

#[tokio::test]
async fn all_installed_verifies_all_six_dependencies() {
    let deps = evaluate_dependencies(|cmd, args| {
        let res = match (cmd, args.first().copied()) {
            ("yt-dlp", Some("--version")) => ok_probe("2025.12.01\n", "/usr/bin/yt-dlp"),
            ("ffmpeg", Some("-version")) => ok_probe("ffmpeg version 7.1\n", "/usr/bin/ffmpeg"),
            ("ffprobe", Some("-version")) => ok_probe("ffprobe version 7.1\n", "/usr/bin/ffprobe"),
            ("deno", Some("--version")) => ok_probe("deno 2.3.5 (stable)\n", "/usr/bin/deno"),
            ("yt-dlp", Some("--ignore-config")) => {
                ok_probe("[debug] yt_dlp_ejs-0.3.2 present\n", "/usr/bin/yt-dlp")
            }
            ("gallery-dl", Some("--version")) => ok_probe("1.32.22\n", "/usr/bin/gallery-dl"),
            _ => ProbeOutcome::Missing,
        };
        Box::pin(async move { res })
    })
    .await;

    assert_eq!(deps.len(), 6);
    assert!(deps
        .iter()
        .all(|d| d.ready && d.state == DependencyState::Installed));
}

#[tokio::test]
async fn gallery_dl_missing_or_old_does_not_block_youtube_or_x() {
    let deps = evaluate_dependencies(|cmd, args| {
        let res = match (cmd, args.first().copied()) {
            ("yt-dlp", Some("--version")) => ok_probe("2025.12.01\n", "/usr/bin/yt-dlp"),
            ("ffmpeg", Some("-version")) => ok_probe("ffmpeg version 7.1\n", "/usr/bin/ffmpeg"),
            ("ffprobe", Some("-version")) => ok_probe("ffprobe version 7.1\n", "/usr/bin/ffprobe"),
            ("deno", Some("--version")) => ok_probe("deno 2.3.5\n", "/usr/bin/deno"),
            ("yt-dlp", Some("--ignore-config")) => {
                ok_probe("[debug] yt_dlp_ejs-0.9.0\n", "/usr/bin/yt-dlp")
            }
            ("gallery-dl", Some("--version")) => ok_probe("1.29.7\n", "/usr/bin/gallery-dl"),
            _ => ProbeOutcome::Missing,
        };
        Box::pin(async move { res })
    })
    .await;
    let gdl = deps.iter().find(|d| d.name == "gallery-dl").unwrap();
    assert_eq!(gdl.state, DependencyState::Incompatible);
    assert!(!gdl.ready);
    assert!(missing_for_source_from(InputKind::YoutubeVideo, &deps).is_empty());
    assert!(missing_for_source_from(InputKind::Twitter, &deps).is_empty());
}

#[tokio::test]
async fn missing_deno_and_old_version_and_unverified_ejs_are_distinguished() {
    let deps = evaluate_dependencies(|cmd, args| {
        let res = match (cmd, args.first().copied()) {
            ("yt-dlp", Some("--version")) => ok_probe("2024.01.01\n", "C:\\yt-dlp.exe"),
            ("ffmpeg", Some("-version")) => ok_probe("ffmpeg version 6.1\n", "C:\\ffmpeg.exe"),
            ("ffprobe", Some("-version")) => ok_probe("ffprobe version 6.1\n", "C:\\ffprobe.exe"),
            ("deno", Some("--version")) => ProbeOutcome::Missing,
            _ => ProbeOutcome::Missing,
        };
        Box::pin(async move { res })
    })
    .await;

    let by_name: HashMap<&str, &Dependency> = deps.iter().map(|d| (d.name.as_str(), d)).collect();
    assert_eq!(by_name["yt-dlp"].state, DependencyState::Incompatible);
    assert_eq!(by_name["ffmpeg"].state, DependencyState::Installed);
    assert_eq!(by_name["ffprobe"].state, DependencyState::Installed);
    assert_eq!(by_name["deno"].state, DependencyState::Missing);
    assert_eq!(by_name["yt-dlp-ejs"].state, DependencyState::Unverified);
}

#[tokio::test]
async fn missing_ejs_in_non_empty_inventory_is_not_marked_installed() {
    let deps = evaluate_dependencies(|cmd, args| {
        let res = match (cmd, args.first().copied()) {
            ("yt-dlp", Some("--version")) => ok_probe("2025.12.01\n", "/usr/bin/yt-dlp"),
            ("ffmpeg", Some("-version")) => ok_probe("ffmpeg version 7.0\n", "/usr/bin/ffmpeg"),
            ("ffprobe", Some("-version")) => ok_probe("ffprobe version 7.0\n", "/usr/bin/ffprobe"),
            ("deno", Some("--version")) => ok_probe("deno 2.3.1\n", "/usr/bin/deno"),
            ("yt-dlp", Some("--ignore-config")) => ok_probe(
                "[debug] yt-dlp config loaded\nUsage: yt-dlp [OPTIONS]\n",
                "/usr/bin/yt-dlp",
            ),
            _ => ProbeOutcome::Missing,
        };
        Box::pin(async move { res })
    })
    .await;

    let ejs = deps.iter().find(|d| d.name == "yt-dlp-ejs").unwrap();
    assert!(!ejs.ready);
    assert_eq!(ejs.state, DependencyState::Missing);
}

#[tokio::test]
async fn inaccessible_executable_is_reported() {
    let deps = evaluate_dependencies(|cmd, _| {
        let res = if cmd == "ffmpeg" {
            ProbeOutcome::Inaccessible {
                executable_path: Some("/bad/ffmpeg".into()),
                reason: "File exists on PATH without execute permissions".into(),
            }
        } else {
            ProbeOutcome::Missing
        };
        Box::pin(async move { res })
    })
    .await;
    let ff = deps.iter().find(|d| d.name == "ffmpeg").unwrap();
    assert_eq!(ff.state, DependencyState::Inaccessible);
    assert!(!ff.ready);
}

#[test]
fn platform_detection_and_manual_commands_cover_all_supported_systems() {
    let win = platform_from_parts("windows", "x86_64", None, |c| c == "winget");
    assert_eq!(win.package_manager, Some(PackageManager::Winget));
    assert!(win.prebuilt_binary_supported);

    let arch = platform_from_parts(
        "linux",
        "x86_64",
        Some("ID=cachyos\nID_LIKE=arch\nPRETTY_NAME=\"CachyOS\"\n"),
        |c| c == "pacman",
    );
    assert_eq!(arch.package_manager, Some(PackageManager::Pacman));

    let fed = platform_from_parts("linux", "x86_64", Some("ID=fedora\n"), |c| c == "dnf");
    assert_eq!(fed.package_manager, Some(PackageManager::Dnf));

    let deb = platform_from_parts(
        "linux",
        "x86_64",
        Some("ID=ubuntu\nID_LIKE=debian\n"),
        |c| c == "apt-get",
    );
    assert_eq!(deb.package_manager, Some(PackageManager::Apt));

    let suse = platform_from_parts(
        "linux",
        "x86_64",
        Some("ID=\"opensuse-tumbleweed\"\n"),
        |c| c == "zypper",
    );
    assert_eq!(suse.package_manager, Some(PackageManager::Zypper));

    let mac = platform_from_parts("macos", "aarch64", None, |c| c == "brew");
    assert_eq!(mac.package_manager, Some(PackageManager::Homebrew));
    assert!(!mac.prebuilt_binary_supported);

    // Missing only Deno on Windows after upgrade from v0.1.3 must NOT add Rust/Node/CMake or duplicate FFmpeg
    let missing_deno = vec![
        Dependency {
            name: "yt-dlp".into(),
            ready: true,
            state: DependencyState::Installed,
            required: true,
            minimum_version: "2025.11.12".into(),
            installed_version: Some("2025.12.01".into()),
            executable_path: Some("C:\\yt-dlp.exe".into()),
            detail: "2025.12.01".into(),
            feature: "downloads".into(),
        },
        Dependency {
            name: "deno".into(),
            ready: false,
            state: DependencyState::Missing,
            required: true,
            minimum_version: "2.3.0".into(),
            installed_version: None,
            executable_path: None,
            detail: "Missing".into(),
            feature: "YouTube JavaScript".into(),
        },
    ];
    let plan = build_setup_plan(&win, &missing_deno, false);
    assert_eq!(plan.commands.len(), 1);
    assert!(plan.commands[0].display.contains("DenoLand.Deno"));
    assert!(!plan.commands[0].display.contains("Rust"));
    assert!(!plan.commands[0].display.contains("Node"));

    // Missing only gallery-dl across Windows, Arch, Fedora (pipx), Debian/Ubuntu, openSUSE, macOS
    let missing_gdl = vec![Dependency {
        name: "gallery-dl".into(),
        ready: false,
        state: DependencyState::Missing,
        required: true,
        minimum_version: "1.32.20".into(),
        installed_version: None,
        executable_path: None,
        detail: "Not found on PATH.".into(),
        feature: "Instagram extraction".into(),
    }];
    let win_gdl = build_setup_plan(&win, &missing_gdl, false);
    assert!(win_gdl
        .commands
        .iter()
        .any(|c| c.display.contains("mikf.gallery-dl")));
    let arch_gdl = build_setup_plan(&arch, &missing_gdl, false);
    assert!(arch_gdl.commands[0].display.contains("gallery-dl"));
    let fed_with_pipx = platform_from_parts("linux", "x86_64", Some("ID=fedora\n"), |c| {
        c == "dnf" || c == "pipx"
    });
    let fed_gdl = build_setup_plan(&fed_with_pipx, &missing_gdl, false);
    assert!(fed_gdl
        .commands
        .iter()
        .any(|c| c.display.contains("pipx install gallery-dl")));
    let mac_gdl = build_setup_plan(&mac, &missing_gdl, false);
    assert!(mac_gdl.commands[0]
        .display
        .contains("brew install gallery-dl"));
}

struct MockRunner {
    calls: Mutex<Vec<(String, Vec<String>)>>,
    exit_code: i32,
}

impl CommandRunner for MockRunner {
    fn run_command<'a>(
        &'a self,
        program: &'a str,
        args: &'a [String],
        _timeout: Duration,
    ) -> CommandFuture<'a> {
        self.calls
            .lock()
            .unwrap()
            .push((program.to_string(), args.to_vec()));
        let code = self.exit_code;
        Box::pin(async move {
            Ok((
                code,
                if code == 0 {
                    "ok".to_string()
                } else {
                    "permission denied".to_string()
                },
            ))
        })
    }
}

#[tokio::test]
async fn auto_setup_execution_cancellation_failure_and_concurrent_lock() {
    let tmp = std::env::temp_dir().join(format!("protube_setup_test_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    let lock_file = tmp.join("setup.lock");

    let arch = platform_from_parts("linux", "x86_64", Some("ID=arch\n"), |c| c == "pacman");
    let missing = vec![Dependency {
        name: "deno".into(),
        ready: false,
        state: DependencyState::Missing,
        required: true,
        minimum_version: "2.3.0".into(),
        installed_version: None,
        executable_path: None,
        detail: "Missing".into(),
        feature: "YouTube JavaScript".into(),
    }];
    let plan = build_setup_plan(&arch, &missing, false);

    // Non-interactive TTY refuses sudo Auto Setup safely
    let runner = MockRunner {
        calls: Mutex::new(vec![]),
        exit_code: 0,
    };
    let err = execute_auto_setup_with(
        &plan,
        SetupExecutionContext {
            interactive_tty: false,
            lock_path: Some(&lock_file),
            cancel_rx: None,
        },
        &runner,
        |_| {},
        || Box::pin(async { false }),
        || Box::pin(async { vec![] }),
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("non-interactive"));
    assert!(runner.calls.lock().unwrap().is_empty());

    // Concurrent lock rejection
    let held = acquire_setup_lock(Some(&lock_file)).unwrap();
    assert!(is_setup_lock_active(Some(&lock_file)));
    assert!(acquire_setup_lock(Some(&lock_file)).is_err());
    drop(held);

    // Successful Auto Setup with interactive TTY + recheck
    let win = platform_from_parts("windows", "x86_64", None, |c| c == "winget");
    let win_plan = build_setup_plan(&win, &missing, false);
    let ok_runner = MockRunner {
        calls: Mutex::new(vec![]),
        exit_code: 0,
    };
    let report = execute_auto_setup_with(
        &win_plan,
        SetupExecutionContext {
            interactive_tty: false, // winget needs no sudo!
            lock_path: Some(&lock_file),
            cancel_rx: None,
        },
        &ok_runner,
        |_| {},
        || Box::pin(async { true }),
        || {
            Box::pin(async {
                vec![Dependency {
                    name: "deno".into(),
                    ready: true,
                    state: DependencyState::Installed,
                    required: true,
                    minimum_version: "2.3.0".into(),
                    installed_version: Some("2.3.5".into()),
                    executable_path: Some("C:\\deno.exe".into()),
                    detail: "deno 2.3.5".into(),
                    feature: "YouTube JavaScript".into(),
                }]
            })
        },
    )
    .await
    .unwrap();
    assert!(report.all_ready);
    assert_eq!(ok_runner.calls.lock().unwrap().len(), 1);

    // Cancelled Auto Setup
    let (tx, rx) = watch::channel(true);
    let cancel_err = execute_auto_setup_with(
        &win_plan,
        SetupExecutionContext {
            interactive_tty: true,
            lock_path: Some(&lock_file),
            cancel_rx: Some(rx),
        },
        &ok_runner,
        |_| {},
        || Box::pin(async { false }),
        || Box::pin(async { vec![] }),
    )
    .await
    .unwrap_err();
    drop(tx);
    assert!(cancel_err.to_string().contains("cancelled"));

    // Failed Auto Setup returns clean error
    let fail_runner = MockRunner {
        calls: Mutex::new(vec![]),
        exit_code: 1,
    };
    let fail_err = execute_auto_setup_with(
        &win_plan,
        SetupExecutionContext {
            interactive_tty: true,
            lock_path: Some(&lock_file),
            cancel_rx: None,
        },
        &fail_runner,
        |_| {},
        || Box::pin(async { false }),
        || Box::pin(async { vec![] }),
    )
    .await
    .unwrap_err();
    assert!(fail_err.to_string().contains("status 1"));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn path_resolution_detects_missing_and_invalid_executable() {
    let tmp = std::env::temp_dir().join(format!("protube_path_test_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    let file = tmp.join("dummytool");
    std::fs::write(&file, "echo hi").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(matches!(
            resolve_executable_in_path("dummytool", Some(tmp.as_os_str())),
            PathResolution::Inaccessible(_, _)
        ));
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(
            resolve_executable_in_path("dummytool", Some(tmp.as_os_str())),
            PathResolution::Found(_)
        ));
    }
    assert_eq!(
        resolve_executable_in_path("definitely_absent_tool_xyz", Some(tmp.as_os_str())),
        PathResolution::Missing
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn version_boundaries() {
    assert!(version_at_least("deno 2.3.0 (stable)", &[2, 3, 0]));
    assert!(!version_at_least("deno 2.2.9", &[2, 3, 0]));
    assert!(version_at_least("ffmpeg version n9.1", &[4, 4]));
    assert!(!version_at_least("not an executable", &[4, 4]));
}
