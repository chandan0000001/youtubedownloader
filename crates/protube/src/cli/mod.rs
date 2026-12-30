use std::collections::HashSet;

use anyhow::Result;
use dialoguer::console::{style, Style};
use dialoguer::{theme::ColorfulTheme, Confirm};
use protube_core::detector::has_playlist_param;
use protube_core::path_guard::RequestOrigin;
use protube_core::ProTubeEngine;
use tokio::sync::watch;

use crate::ascii_art::{print_contact_developer, print_protube_banner};
use crate::setup::{maybe_run_startup_setup, run_setup_cli, SetupMode, SetupOutcome};

use download_flow::{
    build_request_from_prompt, execute_and_watch, print_diagnostics_card,
    print_storage_preflight_card, run_parallel_prepare,
};
use prompts::{
    maybe_prompt_pending_update, prompt_media_url_with_update_watch, run_history_menu,
    run_instagram_auth_submenu, run_settings_menu, PromptOutcome,
};

pub mod download_flow;
pub mod prompts;

pub async fn run_interactive(
    engine: ProTubeEngine,
    initial_input: Option<String>,
    force_playlist_flag: bool,
    open_settings_first: bool,
) -> Result<()> {
    crate::updater::cleanup_stale_updater_leftovers();

    let accent = Style::new().for_stderr().color256(183);
    let theme = ColorfulTheme {
        prompt_style: accent.clone().bold(),
        prompt_prefix: style("›".into()).for_stderr().color256(216).bold(),
        active_item_style: accent.clone(),
        values_style: accent,
        ..ColorfulTheme::default()
    };
    let mut settings = engine.get_settings()?;

    print_protube_banner(&settings);

    let interactive_tty = std::io::IsTerminal::is_terminal(&std::io::stdin());
    if maybe_run_startup_setup(
        &engine.store,
        &settings,
        interactive_tty && initial_input.is_none(),
    )
    .await?
        == SetupOutcome::Quit
    {
        return Ok(());
    }

    let (bg_shutdown_tx, bg_shutdown_rx) = watch::channel(false);
    let (bg_update_tx, mut bg_update_rx) =
        watch::channel::<Option<crate::updater::UpdateCheckInfo>>(None);
    let mut bg_task: Option<tokio::task::JoinHandle<()>> = None;
    let mut shown_update_identities: HashSet<String> = HashSet::new();

    if open_settings_first {
        run_settings_menu(&engine, &theme).await?;
        settings = engine.get_settings()?;
        print_protube_banner(&settings);
    }

    if initial_input.is_none()
        && std::env::var_os("PROTUBE_NO_UPDATE_CHECK").is_none()
        && std::io::IsTerminal::is_terminal(&std::io::stdin())
    {
        let bg_store = engine.store.clone();
        let tx = bg_update_tx.clone();
        let rx = bg_shutdown_rx.clone();
        bg_task = Some(tokio::spawn(async move {
            if let Ok(info) = crate::updater::check_for_update_background_with_store(
                Some(&bg_store),
                false,
                Some(rx),
            )
            .await
            {
                let _ = tx.send(Some(info));
            }
        }));
    }

    let mut pending_input = initial_input;
    loop {
        if crate::lifecycle::restart_state()?.is_some() {
            break;
        }
        if pending_input.is_none() {
            maybe_prompt_pending_update(
                &engine,
                &theme,
                &mut bg_update_rx,
                &mut shown_update_identities,
            )
            .await?;
        }

        if crate::lifecycle::restart_state()?.is_some() {
            break;
        }
        let raw = match pending_input.take() {
            Some(v) if !v.trim().is_empty() => v,
            _ => match prompt_media_url_with_update_watch(
                &theme,
                &mut bg_update_rx,
                &shown_update_identities,
            )
            .await?
            {
                PromptOutcome::Line(line) => line,
                PromptOutcome::UpdateReady => {
                    maybe_prompt_pending_update(
                        &engine,
                        &theme,
                        &mut bg_update_rx,
                        &mut shown_update_identities,
                    )
                    .await?;
                    continue;
                }
                PromptOutcome::Quit => {
                    println!("Bye!");
                    break;
                }
            },
        };

        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }

        match trimmed.to_ascii_lowercase().as_str() {
            "q" | "quit" | "exit" => {
                println!("Bye!");
                break;
            }
            "u" | "update" => {
                if engine
                    .list_jobs()
                    .await
                    .iter()
                    .any(|j| !j.status.is_terminal())
                {
                    println!("Finish active downloads before updating/restarting ProTube.");
                    continue;
                }
                if let Err(err) = crate::updater::run_update_cli(false, false, false).await {
                    eprintln!("\x1b[31mUpdate error:\x1b[0m {err}\n");
                }
                continue;
            }
            "s" | "settings" => {
                run_settings_menu(&engine, &theme).await?;
                settings = engine.get_settings()?;
                print_protube_banner(&settings);
                continue;
            }
            "h" | "history" => {
                run_history_menu(&engine, &theme).await?;
                continue;
            }
            "d" | "diag" | "diagnostics" => {
                print_diagnostics_card(&engine);
                continue;
            }
            "c" | "contact" => {
                print_contact_developer();
                continue;
            }
            "setup" => {
                let _ = run_setup_cli(SetupMode::Interactive, false).await?;
                continue;
            }
            _ => {}
        }

        let mut force_playlist = force_playlist_flag;
        if !force_playlist && has_playlist_param(trimmed) && !trimmed.contains("/playlist") {
            force_playlist = Confirm::with_theme(&theme)
                .with_prompt("This link contains a playlist (?list=). Inspect full playlist?")
                .default(false)
                .interact()?;
        }

        let mut prep_res = run_parallel_prepare(&engine, trimmed, force_playlist).await;
        if let Err(err) = &prep_res {
            let msg = err.to_string();
            eprintln!(
                "\x1b[31mError:\x1b[0m {}\n",
                protube_core::paths::display_path(&msg).replace('\n', "\n  ")
            );
            if msg.contains("Settings -> Instagram Auth")
                && std::io::IsTerminal::is_terminal(&std::io::stdin())
                && Confirm::with_theme(&theme)
                    .with_prompt("Configure Instagram session cookies now and retry?")
                    .default(true)
                    .interact()?
            {
                let mut ig_s = engine.get_settings()?;
                run_instagram_auth_submenu(&engine, &theme, &mut ig_s).await?;
                if protube_core::gallerydl::has_instagram_auth_configured(&ig_s) {
                    prep_res = run_parallel_prepare(&engine, trimmed, force_playlist).await;
                    if let Err(retry_err) = &prep_res {
                        eprintln!(
                            "\x1b[31mError:\x1b[0m {}\n",
                            protube_core::paths::display_path(&retry_err.to_string())
                                .replace('\n', "\n  ")
                        );
                        continue;
                    }
                } else {
                    continue;
                }
            } else if msg.contains("Missing or incompatible requirements")
                && std::io::IsTerminal::is_terminal(&std::io::stdin())
                && Confirm::with_theme(&theme)
                    .with_prompt("Launch Dependency & Setup Assistant now?")
                    .default(true)
                    .interact()?
            {
                let _ = run_setup_cli(SetupMode::Interactive, false).await?;
                continue;
            } else {
                continue;
            }
        }
        let prep = match prep_res {
            Ok(res) => res,
            Err(_) => continue,
        };

        settings = engine.get_settings()?;
        if let Some(req) = build_request_from_prompt(&theme, prep.inspect.clone(), &settings)? {
            match engine.preflight_download(&req, Some(&prep.inspect), RequestOrigin::Local) {
                Ok(preflight) => {
                    print_storage_preflight_card(&preflight);
                    if !preflight.ready {
                        eprintln!(
                            "\x1b[31mBlocked:\x1b[0m {}\n",
                            preflight
                                .reason
                                .unwrap_or_else(|| "Insufficient storage headroom.".into())
                        );
                        continue;
                    }
                }
                Err(err) => {
                    eprintln!("\x1b[33mStorage check warning:\x1b[0m {err}");
                }
            }
            if let Err(err) = execute_and_watch(&engine, req).await {
                eprintln!(
                    "\x1b[31mError:\x1b[0m {}\n",
                    protube_core::paths::display_path(&err.to_string())
                );
            }
            maybe_prompt_pending_update(
                &engine,
                &theme,
                &mut bg_update_rx,
                &mut shown_update_identities,
            )
            .await?;
        } else {
            println!("  Cancelled — returning to URL entry.\n");
            continue;
        }

        let again = Confirm::with_theme(&theme)
            .with_prompt("Continue?")
            .default(true)
            .interact()?;
        if !again {
            break;
        }
    }

    let _ = bg_shutdown_tx.send(true);
    if let Some(handle) = bg_task {
        handle.abort();
    }

    Ok(())
}
