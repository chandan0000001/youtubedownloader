use std::collections::BTreeSet;

use super::types::{
    Dependency, DependencyState, PackageManager, PlatformProfile, SetupCommand, SetupPlan,
};

pub fn format_shell_display(program: &str, args: &[String]) -> String {
    let mut parts = Vec::with_capacity(args.len() + 1);
    parts.push(program.to_string());
    for arg in args {
        if arg.is_empty()
            || arg.contains(|c: char| {
                c.is_whitespace() || matches!(c, '\'' | '"' | '$' | '&' | '|' | ';')
            })
        {
            parts.push(format!("'{}'", arg.replace('\'', "'\\''")));
        } else {
            parts.push(arg.clone());
        }
    }
    parts.join(" ")
}

pub fn compute_dependencies_fingerprint(deps: &[Dependency]) -> String {
    let mut parts: Vec<String> = deps
        .iter()
        .filter(|d| !d.ready)
        .map(|d| format!("{}:{:?}", d.name, d.state))
        .collect();
    parts.sort();
    parts.join("|")
}

pub fn build_setup_plan(
    platform: &PlatformProfile,
    deps: &[Dependency],
    is_elevated: bool,
) -> SetupPlan {
    let missing_or_incompatible: Vec<String> = deps
        .iter()
        .filter(|d| !d.ready)
        .map(|d| d.name.clone())
        .collect();

    if missing_or_incompatible.is_empty() {
        return SetupPlan {
            platform: platform.clone(),
            missing_or_incompatible,
            commands: vec![],
            manual_steps: vec![],
            warnings: vec![],
            can_auto_install: false,
        };
    }

    let need_ytdlp = missing_or_incompatible.iter().any(|n| n == "yt-dlp");
    let need_ejs = missing_or_incompatible.iter().any(|n| n == "yt-dlp-ejs");
    let need_ffmpeg = missing_or_incompatible
        .iter()
        .any(|n| n == "ffmpeg" || n == "ffprobe");
    let need_deno = missing_or_incompatible.iter().any(|n| n == "deno");
    let gdl_dep = deps.iter().find(|d| d.name == "gallery-dl");
    let need_gdl = missing_or_incompatible.iter().any(|n| n == "gallery-dl");
    let gdl_incompatible = gdl_dep.is_some_and(|d| d.state == DependencyState::Incompatible);

    let mut commands = Vec::new();
    let mut manual_steps = Vec::new();
    let mut warnings = Vec::new();

    match platform.package_manager {
        Some(PackageManager::Winget) => {
            let mut ids: BTreeSet<&'static str> = BTreeSet::new();
            if need_ytdlp || need_ejs {
                ids.insert("yt-dlp.yt-dlp");
            }
            if need_ffmpeg {
                ids.insert("Gyan.FFmpeg");
            }
            if need_deno {
                ids.insert("DenoLand.Deno");
            }
            if need_gdl {
                ids.insert("mikf.gallery-dl");
            }
            for id in ids {
                let args = vec![
                    "install".into(),
                    "--id".into(),
                    id.into(),
                    "--exact".into(),
                    "--accept-source-agreements".into(),
                    "--accept-package-agreements".into(),
                ];
                let display = format_shell_display("winget", &args);
                manual_steps.push(display.clone());
                commands.push(SetupCommand {
                    program: "winget".into(),
                    args,
                    display,
                    requires_privilege: false,
                    description: format!("Install/upgrade {id} via WinGet"),
                });
            }
            if need_ejs && !need_ytdlp {
                warnings.push(
                    "yt-dlp-ejs requires an official bundled yt-dlp build (yt-dlp.yt-dlp >= 2025.11.12)."
                        .into(),
                );
            }
            if need_gdl {
                warnings.push(
                    "WinGet mikf.gallery-dl provides gallery-dl without requiring a separate Python installation; Codeberg releases also provide standalone assets: https://codeberg.org/mikf/gallery-dl/releases"
                        .into(),
                );
            }
        }
        Some(PackageManager::Pacman) => {
            let mut pkgs: BTreeSet<&'static str> = BTreeSet::new();
            if need_ytdlp {
                pkgs.insert("yt-dlp");
            }
            if need_ejs {
                pkgs.insert("yt-dlp-ejs");
            }
            if need_ffmpeg {
                pkgs.insert("ffmpeg");
            }
            if need_deno {
                pkgs.insert("deno");
            }
            if need_gdl {
                pkgs.insert("gallery-dl");
            }
            let (program, args) = privileged_cmd(
                is_elevated,
                "pacman",
                std::iter::once("-S")
                    .chain(std::iter::once("--needed"))
                    .chain(std::iter::once("--"))
                    .chain(pkgs.iter().copied())
                    .map(String::from)
                    .collect(),
            );
            let display = format_shell_display(&program, &args);
            manual_steps.push(display.clone());
            commands.push(SetupCommand {
                program,
                args,
                display,
                requires_privilege: !is_elevated,
                description: "Install missing dependencies via Pacman".into(),
            });
        }
        Some(PackageManager::Dnf) => {
            let mut pkgs: BTreeSet<&'static str> = BTreeSet::new();
            if need_ytdlp {
                pkgs.insert("yt-dlp");
            }
            if need_ffmpeg {
                pkgs.insert("ffmpeg");
            }
            if need_gdl && !platform.pipx_available {
                pkgs.insert("pipx");
            }
            if !pkgs.is_empty() {
                let (program, args) = privileged_cmd(
                    is_elevated,
                    "dnf",
                    std::iter::once("install")
                        .chain(std::iter::once("-y"))
                        .chain(std::iter::once("--"))
                        .chain(pkgs.iter().copied())
                        .map(String::from)
                        .collect(),
                );
                let display = format_shell_display(&program, &args);
                manual_steps.push(display.clone());
                commands.push(SetupCommand {
                    program,
                    args,
                    display,
                    requires_privilege: !is_elevated,
                    description: "Install available Fedora packages via DNF".into(),
                });
            }
            if need_gdl {
                let args = vec![
                    if gdl_incompatible {
                        "upgrade"
                    } else {
                        "install"
                    }
                    .into(),
                    "gallery-dl".into(),
                ];
                let disp = format_shell_display("pipx", &args);
                manual_steps.push(disp.clone());
                commands.push(SetupCommand {
                    program: "pipx".into(),
                    args,
                    display: disp,
                    requires_privilege: false,
                    description: "Install/upgrade gallery-dl in an isolated pipx environment"
                        .into(),
                });
                warnings.push(
                    "Fedora base repos omit gallery-dl; ProTube uses isolated pipx (never system-wide pip --break-system-packages). Official upstream releases: https://codeberg.org/mikf/gallery-dl/releases"
                        .into(),
                );
            }
            if need_ffmpeg {
                warnings.push(
                    "If Fedora's default repositories omit full codecs, enable RPM Fusion (free) for FFmpeg."
                        .into(),
                );
            }
            if need_deno {
                warnings.push(
                    "Fedora standard repos may lack Deno >= 2.3.0; verify official Deno releases: https://github.com/denoland/deno/releases"
                        .into(),
                );
                manual_steps.push(
                    "Install Deno >= 2.3.0 from https://github.com/denoland/deno/releases into ~/.deno/bin or ~/.local/bin".into(),
                );
            }
            if need_ejs {
                warnings.push(
                    "Verify official bundled yt-dlp or yt-dlp-ejs: https://github.com/yt-dlp/yt-dlp/wiki/EJS"
                        .into(),
                );
                manual_steps.push(
                    "Install official bundled yt-dlp (>= 2025.11.12) from https://github.com/yt-dlp/yt-dlp/releases into ~/.local/bin/yt-dlp".into(),
                );
            }
        }
        Some(PackageManager::Apt) => {
            let mut pkgs: BTreeSet<&'static str> = BTreeSet::new();
            if need_ffmpeg {
                pkgs.insert("ffmpeg");
            }
            if need_ytdlp {
                pkgs.insert("yt-dlp");
            }
            if need_gdl && !gdl_incompatible && !platform.pipx_available {
                pkgs.insert("pipx");
            }
            if !pkgs.is_empty() {
                let (upd_prog, upd_args) =
                    privileged_cmd(is_elevated, "apt-get", vec!["update".into()]);
                let upd_disp = format_shell_display(&upd_prog, &upd_args);
                commands.push(SetupCommand {
                    program: upd_prog,
                    args: upd_args,
                    display: upd_disp,
                    requires_privilege: !is_elevated,
                    description: "Refresh APT package index".into(),
                });
                let (prog, args) = privileged_cmd(
                    is_elevated,
                    "apt-get",
                    std::iter::once("install")
                        .chain(std::iter::once("-y"))
                        .chain(std::iter::once("--"))
                        .chain(pkgs.iter().copied())
                        .map(String::from)
                        .collect(),
                );
                let disp = format_shell_display(&prog, &args);
                manual_steps.push(format!("sudo apt-get update && {disp}"));
                commands.push(SetupCommand {
                    program: prog,
                    args,
                    display: disp,
                    requires_privilege: !is_elevated,
                    description: "Install available Debian/Ubuntu packages via APT".into(),
                });
            }
            if need_gdl {
                if !gdl_incompatible && !platform.pipx_available {
                    let pipx_args = vec!["install".into(), "gallery-dl".into()];
                    let pipx_disp = format_shell_display("pipx", &pipx_args);
                    manual_steps.push(pipx_disp.clone());
                    commands.push(SetupCommand {
                        program: "pipx".into(),
                        args: pipx_args,
                        display: pipx_disp,
                        requires_privilege: false,
                        description: "Install current gallery-dl via isolated pipx".into(),
                    });
                } else {
                    let sub = if gdl_incompatible && !platform.pipx_available {
                        manual_steps.push(
                            "sudo apt-get install -y -- pipx && pipx install --force gallery-dl"
                                .into(),
                        );
                        None
                    } else {
                        Some(if gdl_incompatible {
                            "upgrade"
                        } else {
                            "install"
                        })
                    };
                    if let Some(subcmd) = sub {
                        let pipx_args = vec![subcmd.into(), "gallery-dl".into()];
                        let pipx_disp = format_shell_display("pipx", &pipx_args);
                        manual_steps.push(pipx_disp.clone());
                        commands.push(SetupCommand {
                            program: "pipx".into(),
                            args: pipx_args,
                            display: pipx_disp,
                            requires_privilege: false,
                            description: "Install/upgrade gallery-dl via isolated pipx".into(),
                        });
                    }
                }
                warnings.push(
                    "Debian/Ubuntu APT packages may lag behind gallery-dl >= 1.32.20 needed for Instagram carousels & /share/ links; isolated pipx or official Codeberg releases are recommended."
                        .into(),
                );
            }
            if need_ytdlp || need_ejs {
                warnings.push(
                    "Ubuntu/Debian distro yt-dlp packages are frequently older than 2025.11.12 or omit local yt-dlp-ejs; use an official bundled release if outdated."
                        .into(),
                );
                manual_steps.push(
                    "Official yt-dlp binary (with bundled EJS): https://github.com/yt-dlp/yt-dlp/releases/latest -> ~/.local/bin/yt-dlp"
                        .into(),
                );
            }
            if need_deno {
                warnings.push(
                    "Debian/Ubuntu APT does not ship Deno >= 2.3.0; download official Deno binary into ~/.deno/bin or ~/.local/bin."
                        .into(),
                );
                manual_steps.push(
                    "Official Deno >= 2.3.0 releases: https://github.com/denoland/deno/releases"
                        .into(),
                );
            }
        }
        Some(PackageManager::Zypper) => {
            let mut pkgs: BTreeSet<&'static str> = BTreeSet::new();
            if need_ytdlp {
                pkgs.insert("yt-dlp");
            }
            if need_ffmpeg {
                pkgs.insert("ffmpeg");
            }
            if need_deno {
                pkgs.insert("deno");
            }
            if need_gdl {
                if gdl_incompatible {
                    if !platform.pipx_available {
                        pkgs.insert("python3-pipx");
                    }
                } else {
                    pkgs.insert("gallery-dl");
                }
            }
            if !pkgs.is_empty() {
                let (prog, args) = privileged_cmd(
                    is_elevated,
                    "zypper",
                    std::iter::once("install")
                        .chain(std::iter::once("-y"))
                        .chain(std::iter::once("--"))
                        .chain(pkgs.iter().copied())
                        .map(String::from)
                        .collect(),
                );
                let disp = format_shell_display(&prog, &args);
                manual_steps.push(disp.clone());
                commands.push(SetupCommand {
                    program: prog,
                    args,
                    display: disp,
                    requires_privilege: !is_elevated,
                    description: "Install available openSUSE packages via Zypper".into(),
                });
            }
            if need_gdl && gdl_incompatible {
                let pipx_args = vec!["install".into(), "--force".into(), "gallery-dl".into()];
                let pipx_disp = format_shell_display("pipx", &pipx_args);
                manual_steps.push(pipx_disp.clone());
                commands.push(SetupCommand {
                    program: "pipx".into(),
                    args: pipx_args,
                    display: pipx_disp,
                    requires_privilege: false,
                    description: "Install current gallery-dl via isolated pipx".into(),
                });
            }
            if need_ejs {
                warnings.push(
                    "If openSUSE's yt-dlp package lacks local yt-dlp-ejs, use an official bundled yt-dlp release (https://github.com/yt-dlp/yt-dlp/wiki/EJS)."
                        .into(),
                );
                manual_steps.push(
                    "Official yt-dlp release: https://github.com/yt-dlp/yt-dlp/releases -> ~/.local/bin/yt-dlp".into(),
                );
            }
        }
        Some(PackageManager::Homebrew) => {
            let mut pkgs: BTreeSet<&'static str> = BTreeSet::new();
            if need_ytdlp {
                pkgs.insert("yt-dlp");
            }
            if need_ffmpeg {
                pkgs.insert("ffmpeg");
            }
            if need_deno {
                pkgs.insert("deno");
            }
            if need_gdl {
                pkgs.insert("gallery-dl");
            }
            if !pkgs.is_empty() {
                let args: Vec<String> = std::iter::once("install")
                    .chain(pkgs.iter().copied())
                    .map(String::from)
                    .collect();
                let disp = format_shell_display("brew", &args);
                manual_steps.push(disp.clone());
                commands.push(SetupCommand {
                    program: "brew".into(),
                    args,
                    display: disp,
                    requires_privilege: false,
                    description: "Install missing dependencies via Homebrew".into(),
                });
            }
            if need_ejs && !need_ytdlp {
                manual_steps
                    .push("brew upgrade yt-dlp  # ensure bundled/local EJS is current".into());
            }
            warnings.push(
                "Homebrew compatibility is provided for source builds; precompiled macOS ProTube binaries are not yet published."
                    .into(),
            );
        }
        None => {
            warnings.push(
                "No supported system package manager detected; install required tools manually from verified upstream sources."
                    .into(),
            );
            if platform.os == "windows" {
                manual_steps.push("winget install --id yt-dlp.yt-dlp --exact".into());
                manual_steps.push("winget install --id Gyan.FFmpeg --exact".into());
                manual_steps.push("winget install --id DenoLand.Deno --exact".into());
                manual_steps.push("winget install --id mikf.gallery-dl --exact".into());
            } else {
                manual_steps.push("yt-dlp (>= 2025.11.12, bundled EJS): https://github.com/yt-dlp/yt-dlp/releases".into());
                manual_steps
                    .push("ffmpeg / ffprobe (>= 4.4): https://ffmpeg.org/download.html".into());
                manual_steps
                    .push("deno (>= 2.3.0): https://github.com/denoland/deno/releases".into());
                manual_steps
                    .push("gallery-dl (>= 1.32.20): pipx install gallery-dl  OR  https://codeberg.org/mikf/gallery-dl/releases".into());
            }
        }
    }

    manual_steps
        .push("EJS troubleshooting guide: https://github.com/yt-dlp/yt-dlp/wiki/EJS".into());
    let can_auto_install = !commands.is_empty();

    SetupPlan {
        platform: platform.clone(),
        missing_or_incompatible,
        commands,
        manual_steps,
        warnings,
        can_auto_install,
    }
}

fn privileged_cmd(
    is_elevated: bool,
    program: &str,
    mut args: Vec<String>,
) -> (String, Vec<String>) {
    if is_elevated || cfg!(windows) {
        (program.to_string(), args)
    } else {
        let mut full = Vec::with_capacity(args.len() + 1);
        full.push(program.to_string());
        full.append(&mut args);
        ("sudo".to_string(), full)
    }
}
