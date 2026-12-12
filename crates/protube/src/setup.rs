//! Cross-platform interactive Installation & Dependency Assistant for ProTube.

use std::io::IsTerminal;
use std::time::Duration;

use anyhow::Result;
use dialoguer::console::style;
use dialoguer::{theme::ColorfulTheme, Confirm, Select};
use indicatif::{ProgressBar, ProgressStyle};
use protube_core::dependencies::{
    build_report, check, execute_auto_setup_with, refresh_process_path, DependencyReport,
    DependencyState, SetupExecutionContext, SystemCommandRunner,
};
use protube_core::models::AppSettings;
use protube_core::paths::display_path;
use protube_core::store::Store;

use crate::ascii_art::print_protube_banner;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupMode {
    Interactive,
    Auto,
    Manual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupOutcome {
    Ready,
    Skipped,
    Quit,
    Incomplete,
}

pub fn format_doctor_summary(report: &DependencyReport) -> String {
    let mut lines = Vec::new();
    let os_label = report
        .platform
        .distro_pretty
        .as_deref()
        .unwrap_or(&report.platform.os);
    lines.push(format!(
        "Platform: {} ({}){}",
        os_label,
        report.platform.arch,
        report
            .platform
            .package_manager
            .map(|pm| format!(" · Package manager: {}", pm.display_name()))
            .unwrap_or_else(|| " · Package manager: none detected".to_string())
    ));
    if let Some(note) = &report.platform.platform_note {
        lines.push(format!("Note: {note}"));
    }
    for d in &report.dependencies {
        let ver = d
            .installed_version
            .as_deref()
            .map(|v| format!(" v{v}"))
            .unwrap_or_default();
        let path_info = d
            .executable_path
            .as_deref()
            .map(|p| format!(" @ {}", display_path(p)))
            .unwrap_or_default();
        lines.push(format!(
            "[{}] {} ({} >= {}{}){path_info}  {}",
            d.state.label(),
            d.name,
            d.feature,
            d.minimum_version,
            ver,
            d.detail
        ));
    }
    if report.all_ready {
        lines.push("All required runtime dependencies are installed and compatible.".to_string());
    } else {
        lines.push(
            "Run `protube setup` (or `protube setup --auto` / `protube setup --manual`) to install or repair missing requirements."
                .to_string(),
        );
    }
    lines.join("\n")
}

pub async fn run_doctor_cli(json_output: bool) -> Result<()> {
    let report = build_report().await;
    if json_output {
        // Keep top-level JSON array compatibility for install.sh / install.ps1 consumers.
        println!("{}", serde_json::to_string(&report.dependencies)?);
    } else {
        println!("{}", format_doctor_summary(&report));
    }
    if !report.all_ready {
        std::process::exit(1);
    }
    Ok(())
}

fn new_spinner(msg: &str) -> ProgressBar {
    if std::io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none() {
        let pb = ProgressBar::new_spinner();
        pb.set_style(
            ProgressStyle::default_spinner()
                .tick_strings(&["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏", "✓"])
                .template("  {spinner:.cyan} {msg}")
                .unwrap_or_else(|_| ProgressStyle::default_spinner()),
        );
        pb.set_message(msg.to_string());
        pb.enable_steady_tick(Duration::from_millis(85));
        pb
    } else {
        ProgressBar::hidden()
    }
}

async fn run_animated_dependency_probe(is_recheck: bool) -> DependencyReport {
    let steps = [
        "Detecting operating system",
        "Detecting package manager",
        "Checking installed dependencies",
        "Checking compatible versions",
    ];
    let sp = new_spinner(if is_recheck {
        "Verifying installation..."
    } else {
        steps[0]
    });
    if sp.is_hidden() {
        for s in steps {
            eprintln!("  * {s}");
        }
    } else {
        sp.set_message(format!("{} · {}", steps[0], steps[1]));
    }
    if is_recheck {
        let _ = refresh_process_path().await;
    }
    if !sp.is_hidden() {
        sp.set_message(format!("{} · {}", steps[2], steps[3]));
    }
    let report = build_report().await;
    let verdict = if report.all_ready {
        "✓ Verifying installation: all dependencies ready"
    } else {
        "✗ Verifying installation: missing or incompatible requirements found"
    };
    if sp.is_hidden() {
        eprintln!("  {verdict}");
    } else {
        sp.finish_with_message(verdict.to_string());
    }
    report
}

fn print_report_card(report: &DependencyReport) {
    let os_label = report
        .platform
        .distro_pretty
        .as_deref()
        .unwrap_or(&report.platform.os);
    let pm_label = report
        .platform
        .package_manager
        .map(|pm| pm.display_name().to_string())
        .unwrap_or_else(|| "None detected".to_string());

    println!();
    println!(
        "  {} {}",
        style("▌").color256(216),
        style(format!(
            "ProTube {} — Dependency & Setup Assistant",
            env!("CARGO_PKG_VERSION")
        ))
        .color256(183)
        .bold()
    );
    println!(
        "    Operating system : {os_label} ({})",
        report.platform.arch
    );
    println!("    Package manager  : {pm_label}");
    if let Some(note) = &report.platform.platform_note {
        println!("    Note             : {note}");
    }
    println!();

    for d in &report.dependencies {
        let badge = match d.state {
            DependencyState::Installed => style("[OK]").green().bold(),
            DependencyState::Missing => style("[MISSING]").red().bold(),
            DependencyState::Incompatible => style("[INCOMPATIBLE]").yellow().bold(),
            DependencyState::Inaccessible => style("[INACCESSIBLE]").red().bold(),
            DependencyState::Unverified => style("[UNVERIFIED]").yellow().bold(),
        };
        let ver = d
            .installed_version
            .as_deref()
            .map(|v| format!("v{v} "))
            .unwrap_or_default();
        println!(
            "    {badge:<16} {:<11} {ver}(min >= {}) — {}",
            d.name, d.minimum_version, d.detail
        );
        if let Some(exe) = &d.executable_path {
            println!("                     path: {}", display_path(exe));
        }
    }
    println!();
}

fn print_manual_setup_instructions(report: &DependencyReport) {
    println!(
        "  {} {}",
        style("▌").color256(216),
        style("Manual Setup Instructions").color256(183).bold()
    );
    for w in &report.setup_plan.warnings {
        println!("    ! {w}");
    }
    for cmd in &report.setup_plan.manual_steps {
        println!("    $ {cmd}");
    }
    if report.platform.os == "windows" {
        println!(
            "    Note: After running WinGet, ProTube refreshes session PATH automatically during Recheck."
        );
    }
    println!();
}

pub fn make_setup_skip_key(version: &str, fingerprint: &str) -> String {
    format!("{version}:{fingerprint}")
}

pub fn should_prompt_startup_setup(
    all_ready: bool,
    current_version: &str,
    last_seen_version: Option<&str>,
    skipped_key: Option<&str>,
    fingerprint: &str,
) -> bool {
    if all_ready {
        return false;
    }
    // Always re-evaluate when running a newly updated version for the first time.
    if last_seen_version != Some(current_version) {
        return true;
    }
    let expected_key = make_setup_skip_key(current_version, fingerprint);
    skipped_key != Some(expected_key.as_str())
}

pub async fn maybe_run_startup_setup(
    store: &Store,
    _settings: &AppSettings,
    interactive: bool,
) -> Result<SetupOutcome> {
    let report = build_report().await;
    let last_seen = store.get_last_seen_version().ok().flatten();
    let skipped = store.get_skipped_setup_fingerprint().ok().flatten();
    let current_ver = env!("CARGO_PKG_VERSION");

    let should_prompt = should_prompt_startup_setup(
        report.all_ready,
        current_ver,
        last_seen.as_deref(),
        skipped.as_deref(),
        &report.fingerprint,
    );
    let _ = store.set_last_seen_version(Some(current_ver));

    if report.all_ready {
        let _ = store.set_skipped_setup_fingerprint(None);
        return Ok(SetupOutcome::Ready);
    }

    if !should_prompt {
        return Ok(SetupOutcome::Skipped);
    }

    if !interactive || !std::io::stdin().is_terminal() {
        eprintln!(
            "Notice: Missing or incompatible runtime dependencies ({}). Run `protube setup` to install or repair them.",
            report.setup_plan.missing_or_incompatible.join(", ")
        );
        return Ok(SetupOutcome::Incomplete);
    }

    run_setup_assistant_with_report(Some(store), SetupMode::Interactive, false, report).await
}

pub async fn run_setup_cli(mode: SetupMode, show_banner: bool) -> Result<SetupOutcome> {
    let store = Store::open_default().ok();
    if show_banner {
        let settings = store
            .as_ref()
            .and_then(|s| s.get_settings().ok())
            .unwrap_or_default();
        print_protube_banner(&settings);
    }
    let report = run_animated_dependency_probe(false).await;
    run_setup_assistant_with_report(store.as_ref(), mode, true, report).await
}

pub async fn run_setup_assistant_with_report(
    store: Option<&Store>,
    mode: SetupMode,
    standalone: bool,
    mut report: DependencyReport,
) -> Result<SetupOutcome> {
    let current_ver = env!("CARGO_PKG_VERSION");
    let interactive_tty = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();

    print_report_card(&report);
    if report.all_ready {
        if let Some(st) = store {
            let _ = st.set_skipped_setup_fingerprint(None);
        }
        println!("  ✓ All required runtime dependencies are ready.\n");
        return Ok(SetupOutcome::Ready);
    }

    match mode {
        SetupMode::Auto => {
            if !report.setup_plan.can_auto_install {
                print_manual_setup_instructions(&report);
                anyhow::bail!(
                    "Automatic setup is unavailable for this platform/package manager. Complete Manual Setup above."
                );
            }
            if !interactive_tty {
                // Allow unprivileged WinGet/Homebrew/root runs; execute_auto_setup_with enforces privilege safety.
                eprintln!(
                    "  Preparing installation ({} command(s))...",
                    report.setup_plan.commands.len()
                );
            } else {
                println!("  Proposed package-manager operations:");
                for cmd in &report.setup_plan.commands {
                    println!("    $ {}", cmd.display);
                }
                let proceed = Confirm::new()
                    .with_prompt("Run these installation commands now?")
                    .default(false)
                    .interact()?;
                if !proceed {
                    println!("  Cancelled Auto Setup.\n");
                    return Ok(SetupOutcome::Quit);
                }
            }

            let runner = SystemCommandRunner;
            let sp = new_spinner("Preparing installation...");
            let updated = execute_auto_setup_with(
                &report.setup_plan,
                SetupExecutionContext {
                    interactive_tty,
                    lock_path: None,
                    cancel_rx: None,
                },
                &runner,
                |msg| {
                    if sp.is_hidden() {
                        eprintln!("  * {msg}");
                    } else {
                        sp.set_message(msg.to_string());
                    }
                },
                || Box::pin(refresh_process_path()),
                || Box::pin(check()),
            )
            .await;

            match updated {
                Ok(new_report) => {
                    if !sp.is_hidden() {
                        sp.finish_and_clear();
                    }
                    print_report_card(&new_report);
                    if new_report.all_ready {
                        if let Some(st) = store {
                            let _ = st.set_skipped_setup_fingerprint(None);
                        }
                        println!("  ✓ Auto Setup verified all required dependencies.\n");
                        return Ok(SetupOutcome::Ready);
                    }
                    print_manual_setup_instructions(&new_report);
                    anyhow::bail!(
                        "Dependencies remain missing or incompatible after Auto Setup: {}. Follow the Manual Setup steps above.",
                        new_report.setup_plan.missing_or_incompatible.join(", ")
                    );
                }
                Err(e) => {
                    if !sp.is_hidden() {
                        sp.finish_and_clear();
                    }
                    return Err(e);
                }
            }
        }
        SetupMode::Manual => {
            print_manual_setup_instructions(&report);
            if standalone {
                std::process::exit(1);
            }
            return Ok(SetupOutcome::Incomplete);
        }
        SetupMode::Interactive => {
            if !interactive_tty {
                print_manual_setup_instructions(&report);
                return Ok(SetupOutcome::Incomplete);
            }
        }
    }

    let theme = ColorfulTheme::default();
    loop {
        if report.all_ready {
            if let Some(st) = store {
                let _ = st.set_skipped_setup_fingerprint(None);
            }
            println!("  ✓ All required runtime dependencies are installed and compatible.\n");
            return Ok(SetupOutcome::Ready);
        }

        let choices = [
            "Auto Setup (install missing dependencies)",
            "Manual Setup (show copyable commands)",
            "Recheck Dependencies",
            "Skip for Now",
            "Quit",
        ];
        let selection = Select::with_theme(&theme)
            .with_prompt("Choose setup action")
            .items(&choices)
            .default(0)
            .interact()?;

        match selection {
            0 => {
                if !report.setup_plan.can_auto_install {
                    println!(
                        "\n  ! Auto Setup is unavailable without a supported package manager on this OS."
                    );
                    print_manual_setup_instructions(&report);
                    continue;
                }
                println!("\n  Proposed operations:");
                for w in &report.setup_plan.warnings {
                    println!("    ! {w}");
                }
                for cmd in &report.setup_plan.commands {
                    println!("    $ {}  ({})", cmd.display, cmd.description);
                }
                println!();

                let consent = Confirm::with_theme(&theme)
                    .with_prompt("Proceed with installing only missing/incompatible packages?")
                    .default(false)
                    .interact()?;
                if !consent {
                    println!("  Auto Setup skipped.\n");
                    continue;
                }

                let runner = SystemCommandRunner;
                let sp = new_spinner("Preparing installation...");
                match execute_auto_setup_with(
                    &report.setup_plan,
                    SetupExecutionContext {
                        interactive_tty: true,
                        lock_path: None,
                        cancel_rx: None,
                    },
                    &runner,
                    |msg| {
                        if !sp.is_hidden() {
                            sp.set_message(msg.to_string());
                        }
                    },
                    || Box::pin(refresh_process_path()),
                    || Box::pin(check()),
                )
                .await
                {
                    Ok(new_report) => {
                        if !sp.is_hidden() {
                            sp.finish_and_clear();
                        }
                        report = new_report;
                        print_report_card(&report);
                        if !report.all_ready {
                            println!(
                                "  ! Some requirements still need attention (see Manual Setup).\n"
                            );
                        }
                    }
                    Err(err) => {
                        if !sp.is_hidden() {
                            sp.finish_and_clear();
                        }
                        eprintln!("  \x1b[31mAuto Setup did not complete:\x1b[0m {err}\n");
                    }
                }
            }
            1 => {
                print_manual_setup_instructions(&report);
                if Confirm::with_theme(&theme)
                    .with_prompt(
                        "Have you finished running the Manual Setup commands and want to recheck?",
                    )
                    .default(true)
                    .interact()?
                {
                    report = run_animated_dependency_probe(true).await;
                    print_report_card(&report);
                }
            }
            2 => {
                report = run_animated_dependency_probe(true).await;
                print_report_card(&report);
            }
            3 => {
                if let Some(st) = store {
                    let key = make_setup_skip_key(current_ver, &report.fingerprint);
                    let _ = st.set_skipped_setup_fingerprint(Some(&key));
                }
                println!(
                    "  Setup skipped for now. Run `protube setup` or `protube --doctor` anytime.\n"
                );
                return Ok(SetupOutcome::Skipped);
            }
            _ => {
                println!("  Exiting setup without changes.\n");
                return Ok(SetupOutcome::Quit);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protube_core::dependencies::{
        build_setup_plan, platform_from_parts, Dependency, DependencyState,
    };

    fn ready_dep(name: &str, ver: &str) -> Dependency {
        Dependency {
            name: name.into(),
            ready: true,
            state: DependencyState::Installed,
            required: true,
            minimum_version: ver.into(),
            installed_version: Some(ver.into()),
            executable_path: Some(format!("/usr/bin/{name}")),
            detail: format!("{name} {ver}"),
            feature: "test".into(),
        }
    }

    #[test]
    fn doctor_summary_distinguishes_all_ready_from_missing_repair_prompt() {
        let plat = platform_from_parts("linux", "x86_64", Some("ID=arch\n"), |c| c == "pacman");
        let all_ok = vec![
            ready_dep("yt-dlp", "2025.12.01"),
            ready_dep("ffmpeg", "7.1"),
            ready_dep("ffprobe", "7.1"),
            ready_dep("deno", "2.3.5"),
            ready_dep("yt-dlp-ejs", "0.3.2"),
            ready_dep("gallery-dl", "1.32.22"),
        ];
        let plan_ok = build_setup_plan(&plat, &all_ok, false);
        let ok_report = DependencyReport {
            platform: plat.clone(),
            dependencies: all_ok.clone(),
            all_ready: true,
            setup_plan: plan_ok,
            setup_lock_active: false,
            fingerprint: String::new(),
        };
        let ok_txt = format_doctor_summary(&ok_report);
        assert!(ok_txt.contains("All required runtime dependencies are installed and compatible."));
        assert!(!ok_txt.contains("repair missing"));

        let mut with_missing = all_ok;
        with_missing[3] = Dependency {
            name: "deno".into(),
            ready: false,
            state: DependencyState::Missing,
            required: true,
            minimum_version: "2.3.0".into(),
            installed_version: None,
            executable_path: None,
            detail: "Not found on PATH.".into(),
            feature: "YouTube JavaScript".into(),
        };
        let plan_bad = build_setup_plan(&plat, &with_missing, false);
        let bad_report = DependencyReport {
            platform: plat,
            dependencies: with_missing,
            all_ready: false,
            setup_plan: plan_bad,
            setup_lock_active: false,
            fingerprint: "deno:Missing".into(),
        };
        let bad_txt = format_doctor_summary(&bad_report);
        assert!(bad_txt.contains("[MISSING] deno"));
        assert!(bad_txt.contains("protube setup"));
        assert!(
            !bad_txt.contains("All required runtime dependencies are installed and compatible.")
        );
    }

    #[test]
    fn startup_setup_prompt_respects_skip_until_version_upgrade() {
        // Skipped on 0.1.4 -> stays silent on 0.1.4
        let skip = make_setup_skip_key("0.1.4", "deno:Missing");
        assert!(!should_prompt_startup_setup(
            false,
            "0.1.4",
            Some("0.1.4"),
            Some(&skip),
            "deno:Missing"
        ));
        // Updated from 0.1.3 -> 0.1.5 prompts immediately for newly required deno!
        assert!(should_prompt_startup_setup(
            false,
            "0.1.5",
            Some("0.1.3"),
            Some(&skip),
            "deno:Missing"
        ));
        // If all ready, never prompts
        assert!(!should_prompt_startup_setup(
            true,
            "0.1.5",
            Some("0.1.3"),
            None,
            ""
        ));
    }
}
