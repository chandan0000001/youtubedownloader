use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use anyhow::{bail, Result};

use super::detect::{check, current_process_is_elevated, detect_platform_profile};
use super::plan::{build_setup_plan, compute_dependencies_fingerprint};
use super::types::{
    acquire_setup_lock, is_setup_lock_active, CommandRunner, Dependency, DependencyReport,
    SetupExecutionContext, SetupPlan,
};

pub async fn build_report() -> DependencyReport {
    let platform = detect_platform_profile();
    let dependencies = check().await;
    let all_ready = dependencies.iter().all(|d| d.ready);
    let fingerprint = compute_dependencies_fingerprint(&dependencies);
    let setup_plan = build_setup_plan(&platform, &dependencies, current_process_is_elevated());
    let setup_lock_active = is_setup_lock_active(None);
    DependencyReport {
        platform,
        dependencies,
        all_ready,
        setup_plan,
        setup_lock_active,
        fingerprint,
    }
}

pub async fn execute_auto_setup_with<F, P, C>(
    plan: &SetupPlan,
    ctx: SetupExecutionContext<'_>,
    runner: &dyn CommandRunner,
    mut on_step: C,
    refresh_path_fn: P,
    recheck_fn: F,
) -> Result<DependencyReport>
where
    P: Fn() -> Pin<Box<dyn Future<Output = bool> + Send>>,
    F: Fn() -> Pin<Box<dyn Future<Output = Vec<Dependency>> + Send>>,
    C: FnMut(&str),
{
    if !plan.can_auto_install || plan.commands.is_empty() {
        bail!("Auto Setup has no executable package-manager commands for this environment. Use Manual Setup.");
    }

    let _lock = acquire_setup_lock(ctx.lock_path)?;

    for cmd in &plan.commands {
        if ctx.cancel_rx.as_ref().is_some_and(|rx| *rx.borrow()) {
            bail!("Setup cancelled.");
        }
        if cmd.requires_privilege && !ctx.interactive_tty {
            bail!(
                "Refusing privileged command `{}` in a non-interactive terminal. Run `{}` directly in an interactive terminal or install manually.",
                cmd.display,
                cmd.display
            );
        }
        on_step(&format!("Running: {}", cmd.display));
        let (code, output) = runner
            .run_command(&cmd.program, &cmd.args, Duration::from_secs(600))
            .await?;
        if code != 0 {
            let tail = output
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("unknown error");
            bail!(
                "Command `{}` exited with status {code}: {tail}",
                cmd.display
            );
        }
    }

    on_step("Refreshing executable PATH discovery");
    let _ = refresh_path_fn().await;

    on_step("Verifying installed dependencies");
    let dependencies = recheck_fn().await;
    let all_ready = dependencies.iter().all(|d| d.ready);
    let fingerprint = compute_dependencies_fingerprint(&dependencies);
    let updated_plan =
        build_setup_plan(&plan.platform, &dependencies, current_process_is_elevated());

    Ok(DependencyReport {
        platform: plan.platform.clone(),
        dependencies,
        all_ready,
        setup_plan: updated_plan,
        setup_lock_active: false,
        fingerprint,
    })
}

pub fn missing_for_source_from(
    source: crate::models::InputKind,
    deps: &[Dependency],
) -> Vec<String> {
    let youtube = matches!(
        source,
        crate::models::InputKind::YoutubeVideo
            | crate::models::InputKind::YoutubeMusic
            | crate::models::InputKind::YoutubePlaylist
    );
    deps.iter()
        .filter(|d| {
            !d.ready
                && match d.name.as_str() {
                    "deno" | "yt-dlp-ejs" => youtube,
                    // Do not unnecessarily block YouTube, X, or single-media native Instagram paths solely for missing gallery-dl.
                    "gallery-dl" => false,
                    _ => true,
                }
        })
        .map(|d| format!("{} ({})", d.name, d.state.label()))
        .collect()
}

pub async fn require_for_source(source: crate::models::InputKind) -> Result<()> {
    let deps = check().await;
    let missing = missing_for_source_from(source, &deps);
    if !missing.is_empty() {
        bail!(
            "Missing or incompatible requirements: {}. Run `protube setup` or `protube --doctor`.",
            missing.join(", ")
        );
    }
    Ok(())
}
