use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::Result;
use dialoguer::console::{style, Style};
use dialoguer::{theme::ColorfulTheme, Confirm, Input, MultiSelect, Select};
use indicatif::{MultiProgress, ProgressBar, ProgressStyle};
use protube_core::detector::{has_playlist_param, parse_index_selection};
use protube_core::estimator::inspect_volume;
use protube_core::models::{
    AppSettings, DeliveryMode, DownloadMediaType, DownloadRequest, InputKind, InspectResult,
    InspectWithStorage, IsolationMode, JobRecord, JobStatus, SizeConfidence, StoragePreflight,
};
use protube_core::path_guard::{platform_subfolder_name, resolve_output_dir, RequestOrigin};
use protube_core::store::default_downloads_dir;
use protube_core::tty_prompt::{read_line_with_wake, supports_async_prompt_wake, TtyPromptOutcome};
use protube_core::ProTubeEngine;
use tokio::sync::{oneshot, watch};

use crate::ascii_art::{
    format_bytes_human, format_elapsed, print_contact_developer, print_info_card,
    print_protube_banner, BannerTheme, TAPE_FRAMES,
};
use crate::setup::{maybe_run_startup_setup, run_setup_cli, SetupMode, SetupOutcome};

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

enum PromptOutcome {
    Line(String),
    UpdateReady,
    Quit,
}

fn has_unshown_upgrade(
    info_opt: &Option<crate::updater::UpdateCheckInfo>,
    shown_identities: &HashSet<String>,
) -> bool {
    let Some(info) = info_opt.as_ref() else {
        return false;
    };
    if !info.update_available || info.skipped {
        return false;
    }
    match info.identity_key() {
        Some(key) => !shown_identities.contains(&key),
        None => true,
    }
}

async fn maybe_prompt_pending_update(
    engine: &ProTubeEngine,
    theme: &ColorfulTheme,
    update_rx: &mut watch::Receiver<Option<crate::updater::UpdateCheckInfo>>,
    shown_identities: &mut HashSet<String>,
) -> Result<()> {
    let info_opt = update_rx.borrow().clone();
    if !has_unshown_upgrade(&info_opt, shown_identities) {
        return Ok(());
    }
    let Some(info) = info_opt else {
        return Ok(());
    };
    if let Some(key) = info.identity_key() {
        shown_identities.insert(key);
    }
    // Mark current value seen cleanly before rendering
    let _ = update_rx.borrow_and_update();
    prompt_startup_update(engine, theme, &info).await
}

async fn prompt_media_url_with_update_watch(
    _theme: &ColorfulTheme,
    update_rx: &mut watch::Receiver<Option<crate::updater::UpdateCheckInfo>>,
    shown_identities: &HashSet<String>,
) -> Result<PromptOutcome> {
    if has_unshown_upgrade(&update_rx.borrow().clone(), shown_identities) {
        return Ok(PromptOutcome::UpdateReady);
    }

    if supports_async_prompt_wake()
        && std::io::IsTerminal::is_terminal(&std::io::stdin())
        && std::io::IsTerminal::is_terminal(&std::io::stderr())
    {
        let prompt_display = format!(
            "{} {} {} ",
            style("›").for_stderr().color256(216).bold(),
            style("Media URL  [u / s / h / d / c / setup / q]")
                .for_stderr()
                .color256(183)
                .bold(),
            style("·").for_stderr().color256(245)
        );
        let (wake_tx, wake_rx) = oneshot::channel();
        let mut watch_rx = update_rx.clone();
        let shown_clone = shown_identities.clone();
        let bridge = tokio::spawn(async move {
            loop {
                if has_unshown_upgrade(&watch_rx.borrow().clone(), &shown_clone) {
                    let _ = wake_tx.send(());
                    break;
                }
                if watch_rx.changed().await.is_err() {
                    break;
                }
            }
        });
        let outcome = read_line_with_wake(prompt_display, wake_rx).await?;
        bridge.abort();
        match outcome {
            TtyPromptOutcome::Line(s) => return Ok(PromptOutcome::Line(s)),
            TtyPromptOutcome::InterruptedByWake => return Ok(PromptOutcome::UpdateReady),
            TtyPromptOutcome::Quit => return Ok(PromptOutcome::Quit),
            TtyPromptOutcome::FallbackToStandardPrompt => {}
        }
    }

    let line = tokio::task::spawn_blocking(|| {
        let accent = Style::new().for_stderr().color256(183);
        let prompt_theme = ColorfulTheme {
            prompt_style: accent.clone().bold(),
            prompt_prefix: style("›".into()).for_stderr().color256(216).bold(),
            active_item_style: accent.clone(),
            values_style: accent,
            ..ColorfulTheme::default()
        };
        Input::<String>::with_theme(&prompt_theme)
            .with_prompt("Media URL  [u / s / h / d / c / setup / q]")
            .interact_text()
    })
    .await??;
    Ok(PromptOutcome::Line(line))
}

async fn run_settings_menu(engine: &ProTubeEngine, theme: &ColorfulTheme) -> Result<()> {
    loop {
        let mut s = engine.get_settings()?;
        let org_str = if s.organize_by_platform {
            "ON (YouTube / Music / Instagram / X)"
        } else {
            "OFF (Flat folder)"
        };
        let thumb_str = if s.embed_thumbnail { "ON" } else { "OFF" };

        let iso_str = match s.isolation_mode {
            IsolationMode::Auto => "Auto (OS sandbox when available)",
            IsolationMode::Strict => "Strict (fail closed without OS netns)",
            IsolationMode::BestEffort => "Best Effort (proxy + private staging)",
        };

        let ig_auth_label = match s.instagram_cookie_source.as_str() {
            "file" if !s.instagram_cookie_file_path.trim().is_empty() => {
                "Configured (private cookies.txt)"
            }
            "chrome" => "Browser: Chrome",
            "brave" => "Browser: Brave",
            "firefox" => "Browser: Firefox",
            "chromium" => "Browser: Chromium",
            _ => "None (public posts only)",
        };

        let items = vec![
            format!(
                "1. Download Root Folder   : {}",
                protube_core::paths::display_path(&s.output_dir)
            ),
            format!("2. Platform Subfolders    : {}", org_str),
            format!("3. Max Concurrent Jobs    : {}", s.max_concurrent_jobs),
            format!("4. Default Video Quality  : {}", s.default_video_quality),
            format!(
                "5. Default Audio          : {} {}k",
                s.default_audio_format.to_uppercase(),
                s.default_audio_bitrate
            ),
            format!("6. Embed Audio Cover Art  : {}", thumb_str),
            format!("7. Browser Cookies        : {}", s.cookie_source),
            format!("8. Instagram Auth         : {}", ig_auth_label),
            format!(
                "9. Banner Appearance      : {}",
                BannerTheme::from_setting(&s.banner_theme).display_name()
            ),
            format!(
                "10. Storage Reserve / Cap : {} MB min free · {} GB temp cap",
                s.min_free_reserve_mb, s.temp_max_gb
            ),
            format!("11. Sandbox Isolation     : {}", iso_str),
            "12. Reset to Defaults (Downloads/ProDownloader)".to_string(),
            "← Back".to_string(),
        ];

        println!();
        let choice = Select::with_theme(theme)
            .with_prompt("ProTube Terminal Settings")
            .items(&items)
            .default(0)
            .interact()?;

        match choice {
            0 => {
                let new_dir: String = Input::with_theme(theme)
                    .with_prompt("Enter download root folder path")
                    .default(protube_core::paths::display_path(&s.output_dir))
                    .interact_text()?;
                let default_root = default_downloads_dir();
                match resolve_output_dir(&default_root, Some(new_dir.trim()), RequestOrigin::Local)
                {
                    Ok(validated) => {
                        std::fs::create_dir_all(&validated).ok();
                        s.output_dir = validated.to_string_lossy().to_string();
                        engine.save_settings(s).await?;
                        println!("\x1b[32mSaved new folder:\x1b[0m {}", validated.display());
                    }
                    Err(e) => {
                        eprintln!("\x1b[31mInvalid folder:\x1b[0m {e}");
                    }
                }
            }
            1 => {
                s.organize_by_platform = !s.organize_by_platform;
                engine.save_settings(s).await?;
            }
            2 => {
                let opts = ["1", "2", "3", "4", "5", "6"];
                let def = s.max_concurrent_jobs.saturating_sub(1).min(5);
                let idx = Select::with_theme(theme)
                    .with_prompt("Select max concurrent downloads")
                    .items(&opts)
                    .default(def)
                    .interact()?;
                s.max_concurrent_jobs = idx + 1;
                engine.save_settings(s).await?;
            }
            3 => {
                let quals = ["2160p", "1440p", "1080p", "720p", "480p", "360p"];
                let def = quals
                    .iter()
                    .position(|q| *q == s.default_video_quality)
                    .unwrap_or(2);
                let idx = Select::with_theme(theme)
                    .with_prompt("Select default video quality")
                    .items(&quals)
                    .default(def)
                    .interact()?;
                s.default_video_quality = quals[idx].to_string();
                engine.save_settings(s).await?;
            }
            4 => {
                let fmts = ["mp3", "m4a", "wav"];
                let f_idx = Select::with_theme(theme)
                    .with_prompt("Select default audio format")
                    .items(&["MP3", "M4A", "WAV"])
                    .default(
                        fmts.iter()
                            .position(|f| *f == s.default_audio_format)
                            .unwrap_or(0),
                    )
                    .interact()?;
                s.default_audio_format = fmts[f_idx].to_string();
                if s.default_audio_format != "wav" {
                    let rates = ["320", "192", "128"];
                    let r_idx = Select::with_theme(theme)
                        .with_prompt("Select default audio bitrate")
                        .items(&["320 kbps", "192 kbps", "128 kbps"])
                        .default(
                            rates
                                .iter()
                                .position(|r| *r == s.default_audio_bitrate)
                                .unwrap_or(0),
                        )
                        .interact()?;
                    s.default_audio_bitrate = rates[r_idx].to_string();
                }
                engine.save_settings(s).await?;
            }
            5 => {
                s.embed_thumbnail = !s.embed_thumbnail;
                engine.save_settings(s).await?;
            }
            6 => {
                let sources = ["none", "chrome", "brave", "firefox", "chromium", "file"];
                let idx = Select::with_theme(theme)
                    .with_prompt("Select cookie source")
                    .items(&[
                        "None",
                        "Chrome",
                        "Brave",
                        "Firefox",
                        "Chromium",
                        "Custom cookies.txt file",
                    ])
                    .default(
                        sources
                            .iter()
                            .position(|c| *c == s.cookie_source)
                            .unwrap_or(0),
                    )
                    .interact()?;
                s.cookie_source = sources[idx].to_string();
                if s.cookie_source == "file" {
                    let path: String = Input::with_theme(theme)
                        .with_prompt("Path to cookies.txt")
                        .default(protube_core::paths::display_path(&s.cookie_file_path))
                        .interact_text()?;
                    s.cookie_file_path = path.trim().to_string();
                }
                engine.save_settings(s).await?;
            }
            7 => {
                run_instagram_auth_submenu(engine, theme, &mut s).await?;
            }
            8 => {
                let themes = [
                    ("rgb_fade", "RGB Fade (Default)"),
                    ("aurora", "Aurora"),
                    ("classic_purple", "Classic Purple"),
                    ("monochrome", "Monochrome (Plain)"),
                ];
                let labels: Vec<&str> = themes.iter().map(|(_, l)| *l).collect();
                let def = themes
                    .iter()
                    .position(|(k, _)| *k == s.banner_theme)
                    .unwrap_or(0);
                let idx = Select::with_theme(theme)
                    .with_prompt("Select terminal banner appearance")
                    .items(&labels)
                    .default(def)
                    .interact()?;
                s.banner_theme = themes[idx].0.to_string();
                engine.save_settings(s).await?;
            }
            9 => {
                let min_mb: u64 = Input::with_theme(theme)
                    .with_prompt("Minimum free disk reserve (MB)")
                    .default(s.min_free_reserve_mb)
                    .interact_text()?;
                let cap_gb: u32 = Input::with_theme(theme)
                    .with_prompt("Temp delivery storage cap (GB)")
                    .default(s.temp_max_gb)
                    .interact_text()?;
                s.min_free_reserve_mb = min_mb.clamp(64, 102_400);
                s.temp_max_gb = cap_gb.clamp(1, 512);
                engine.save_settings(s).await?;
            }
            10 => {
                let modes = [
                    IsolationMode::Auto,
                    IsolationMode::Strict,
                    IsolationMode::BestEffort,
                ];
                let idx = Select::with_theme(theme)
                    .with_prompt("Select subprocess OS isolation policy")
                    .items(&[
                        "Auto (Use CLONE_NEWUSER|NEWNET + Landlock when available)",
                        "Strict (Fail closed if OS network isolation is unavailable)",
                        "Best Effort (Host SSRF proxy + private staging dir)",
                    ])
                    .default(match s.isolation_mode {
                        IsolationMode::Auto => 0,
                        IsolationMode::Strict => 1,
                        IsolationMode::BestEffort => 2,
                    })
                    .interact()?;
                s.isolation_mode = modes[idx];
                engine.save_settings(s).await?;
            }
            11 => {
                let defaults = AppSettings::default();
                protube_core::gallerydl::remove_managed_instagram_cookie_file().ok();
                engine.save_settings(defaults).await?;
                println!("\x1b[32mSettings reset to defaults.\x1b[0m");
            }
            _ => break,
        }
    }
    Ok(())
}

async fn run_instagram_auth_submenu(
    engine: &ProTubeEngine,
    theme: &ColorfulTheme,
    s: &mut AppSettings,
) -> Result<()> {
    println!();
    println!("  \x1b[1mInstagram Authentication (Isolated from YouTube/X)\x1b[0m");
    println!("  Note: Cookies are used only when Instagram requires authentication, and are never logged.");
    let opts = [
        "Import & Validate Netscape cookies.txt file",
        "Use Chrome browser cookies (for Instagram only)",
        "Use Brave browser cookies (for Instagram only)",
        "Use Firefox browser cookies (for Instagram only)",
        "Use Chromium browser cookies (for Instagram only)",
        "Check active Instagram session status",
        "Remove / Clear Instagram session",
        "← Back",
    ];
    let idx = Select::with_theme(theme)
        .with_prompt("Configure Instagram Auth")
        .items(&opts)
        .default(0)
        .interact()?;

    match idx {
        0 => {
            let raw: String = Input::with_theme(theme)
                .with_prompt("Path to Netscape cookies.txt file containing instagram.com cookies")
                .interact_text()?;
            let trimmed = raw.trim().trim_matches('"').trim_matches('\'');
            if trimmed.is_empty() {
                return Ok(());
            }
            match protube_core::gallerydl::import_instagram_cookie_file(std::path::Path::new(
                trimmed,
            )) {
                Ok((dest, count)) => {
                    s.instagram_cookie_source = "file".to_string();
                    s.instagram_cookie_file_path = dest.to_string_lossy().to_string();
                    engine.save_settings(s.clone()).await?;
                    println!(
                        "  \x1b[32m✓ Verified {count} instagram.com cookie(s) and stored privately ({})\x1b[0m",
                        protube_core::paths::display_path(&s.instagram_cookie_file_path)
                    );
                }
                Err(e) => {
                    eprintln!("  \x1b[31m✗ Cookie import rejected:\x1b[0m {e}");
                }
            }
        }
        1..=4 => {
            let browser = match idx {
                1 => "chrome",
                2 => "brave",
                3 => "firefox",
                _ => "chromium",
            };
            s.instagram_cookie_source = browser.to_string();
            s.instagram_cookie_file_path.clear();
            engine.save_settings(s.clone()).await?;
            println!("  \x1b[32m✓ Instagram browser cookie source set to {browser}.\x1b[0m");
        }
        5 => {
            match s.instagram_cookie_source.as_str() {
                "file" => {
                    let p = s.instagram_cookie_file_path.trim();
                    match protube_core::gallerydl::validate_instagram_cookie_file(std::path::Path::new(p)) {
                        Ok(count) => println!(
                            "  \x1b[32m✓ Active cookie file valid ({count} instagram.com cookies)\x1b[0m"
                        ),
                        Err(e) => eprintln!("  \x1b[33m! Stored cookie file is invalid or expired:\x1b[0m {e}"),
                    }
                }
                "chrome" | "brave" | "firefox" | "chromium" => {
                    println!(
                        "  \x1b[32m✓ Configured browser source:\x1b[0m {}",
                        s.instagram_cookie_source
                    );
                }
                _ => {
                    println!("  Instagram authentication is disabled (public posts/reels work anonymously).");
                }
            }
        }
        6 => {
            protube_core::gallerydl::remove_managed_instagram_cookie_file().ok();
            s.instagram_cookie_source = "none".to_string();
            s.instagram_cookie_file_path.clear();
            engine.save_settings(s.clone()).await?;
            println!("  \x1b[32m✓ Instagram authentication cleared.\x1b[0m");
        }
        _ => {}
    }
    Ok(())
}

async fn prompt_startup_update(
    engine: &ProTubeEngine,
    theme: &ColorfulTheme,
    info: &crate::updater::UpdateCheckInfo,
) -> Result<()> {
    if engine
        .list_jobs()
        .await
        .iter()
        .any(|j| !j.status.is_terminal())
    {
        println!("Update deferred until active downloads finish.");
        return Ok(());
    }
    println!();
    println!(
        "  {} {}",
        style("★").color256(216),
        style("New ProTube update available!").bold()
    );
    println!(
        "  Installed: v{} ({})",
        info.current_version, info.current_sha
    );
    println!(
        "  Available: v{} ({})",
        info.available_version.as_deref().unwrap_or("latest"),
        info.remote_sha.as_deref().unwrap_or("latest")
    );
    if !info.release_notes.is_empty() {
        println!("\n  What's new:");
        for note in &info.release_notes {
            println!("  - {note}");
        }
    }
    println!();
    println!("  [U] Update now");
    println!("  [S] Skip for now");
    println!("  [M] Manual update\n");

    let choice: String = Input::with_theme(theme)
        .with_prompt("Choose [U / S / M]")
        .default("S".into())
        .interact_text()?;

    match choice.trim().to_ascii_lowercase().as_str() {
        "u" | "update" => {
            if let Err(err) = crate::updater::run_update_cli(false, false, false).await {
                eprintln!("\x1b[31mUpdate error:\x1b[0m {err}\n");
            }
        }
        "m" | "manual" => {
            if let Err(err) = crate::updater::run_update_cli(true, false, false).await {
                eprintln!("\x1b[31mManual update error:\x1b[0m {err}\n");
            }
        }
        _ => {
            let _ = engine
                .store
                .set_skipped_update_id(info.identity_key().as_deref());
            println!("  Skipped for now. Type `u` anytime or run `protube update`.\n");
        }
    }
    Ok(())
}

async fn run_history_menu(engine: &ProTubeEngine, theme: &ColorfulTheme) -> Result<()> {
    let list = engine.list_history(20)?;
    if list.is_empty() {
        println!("\nNo download history recorded yet.\n");
        return Ok(());
    }

    println!();
    print_info_card(
        &format!("RECENT HISTORY ({})", list.len()),
        &list
            .iter()
            .take(10)
            .enumerate()
            .map(|(i, h)| {
                let sz = format_bytes_human(h.total_size_bytes);
                let label = format!("#{:02} {}", i + 1, h.format.to_uppercase());
                let val = format!("{} ({sz})", h.title);
                (Box::leak(label.into_boxed_str()) as &str, val)
            })
            .collect::<Vec<_>>(),
    );

    let act = Select::with_theme(theme)
        .with_prompt("History action")
        .items(&["← Back", "Clear All History"])
        .default(0)
        .interact()?;
    if act == 1
        && Confirm::with_theme(theme)
            .with_prompt("Clear all download history?")
            .default(false)
            .interact()?
    {
        engine.clear_history()?;
        println!("History cleared.\n");
    }
    Ok(())
}

fn preview_destination(settings: &AppSettings, source: InputKind) -> String {
    let base = Path::new(&settings.output_dir);
    if settings.organize_by_platform {
        base.join(platform_subfolder_name(source))
            .to_string_lossy()
            .to_string()
    } else {
        base.to_string_lossy().to_string()
    }
}

fn build_request_from_prompt(
    theme: &ColorfulTheme,
    inspected: InspectResult,
    settings: &AppSettings,
) -> Result<Option<DownloadRequest>> {
    match inspected {
        InspectResult::Video {
            source,
            url,
            title,
            channel,
            duration_text,
            video_formats,
            audio_formats,
            ..
        } => {
            println!();
            print_info_card(
                "VIDEO DETECTED",
                &[
                    ("Title", title.clone()),
                    (
                        "Channel",
                        format!(
                            "{} · {duration_text}",
                            channel.as_deref().unwrap_or("YouTube")
                        ),
                    ),
                    (
                        "Save Folder",
                        format!(
                            "{}/[{}]",
                            settings.output_dir,
                            if settings.organize_by_platform {
                                "YouTube or Music"
                            } else {
                                "Flat"
                            }
                        ),
                    ),
                ],
            );

            let kind_choices = ["Video (MP4)", "Audio (MP3 / M4A / WAV)"];
            let default_kind = if source == InputKind::YoutubeMusic {
                1
            } else {
                0
            };
            let kind_idx = Select::with_theme(theme)
                .with_prompt("Choose download type")
                .items(&kind_choices)
                .default(default_kind)
                .interact()?;

            if kind_idx == 0 {
                let labels: Vec<String> = video_formats
                    .iter()
                    .map(|f| {
                        let fps = f
                            .fps
                            .filter(|&x| x > 30)
                            .map(|x| format!(" {x}fps"))
                            .unwrap_or_default();
                        let sz = f
                            .approx_size_bytes
                            .map(|b| format!(" · ~{}", format_bytes_human(b)))
                            .unwrap_or_default();
                        format!("{}{} ({}){}", f.resolution, fps, f.ext.to_uppercase(), sz)
                    })
                    .collect();
                let def_res = video_formats
                    .iter()
                    .position(|f| f.resolution == settings.default_video_quality)
                    .unwrap_or(0);
                let sel = Select::with_theme(theme)
                    .with_prompt("Select video resolution")
                    .items(&labels)
                    .default(def_res)
                    .interact()?;
                let chosen = &video_formats[sel];
                println!(
                    "Destination: {}",
                    protube_core::paths::display_path(&preview_destination(settings, source))
                );
                Ok(Some(DownloadRequest {
                    url,
                    title: Some(title),
                    source,
                    media_type: DownloadMediaType::Video,
                    format: chosen.resolution.clone(),
                    quality: None,
                    playlist_indices: vec![],
                    playlist_title: None,
                    playlist_items: vec![],
                    delivery: DeliveryMode::SaveToPc,
                    output_dir: None,
                    estimated_media_bytes: chosen.approx_size_bytes,
                    size_confidence: chosen.approx_size_bytes.map(|_| SizeConfidence::Estimated),
                }))
            } else {
                let labels: Vec<String> = audio_formats
                    .iter()
                    .map(|a| {
                        let sz = a
                            .approx_size_bytes
                            .map(|b| format!(" · ~{}", format_bytes_human(b)))
                            .unwrap_or_default();
                        format!("{}{}", a.label, sz)
                    })
                    .collect();
                let def_aud = audio_formats
                    .iter()
                    .position(|a| {
                        a.format == settings.default_audio_format
                            && a.bitrate == settings.default_audio_bitrate
                    })
                    .unwrap_or(0);
                let sel = Select::with_theme(theme)
                    .with_prompt("Select audio format")
                    .items(&labels)
                    .default(def_aud)
                    .interact()?;
                let chosen = &audio_formats[sel];
                println!(
                    "Destination: {}",
                    protube_core::paths::display_path(&preview_destination(settings, source))
                );
                Ok(Some(DownloadRequest {
                    url,
                    title: Some(title),
                    source,
                    media_type: DownloadMediaType::Audio,
                    format: chosen.format.clone(),
                    quality: Some(chosen.bitrate.clone()),
                    playlist_indices: vec![],
                    playlist_title: None,
                    playlist_items: vec![],
                    delivery: DeliveryMode::SaveToPc,
                    output_dir: None,
                    estimated_media_bytes: chosen.approx_size_bytes,
                    size_confidence: chosen.approx_size_bytes.map(|_| SizeConfidence::Estimated),
                }))
            }
        }

        InspectResult::Playlist {
            url,
            title,
            channel,
            items,
            default_video_qualities,
            audio_formats,
            ..
        } => {
            println!();
            print_info_card(
                "PLAYLIST DETECTED",
                &[
                    ("Playlist", title.clone()),
                    (
                        "Info",
                        format!(
                            "{} videos · {}",
                            items.len(),
                            channel.as_deref().unwrap_or("YouTube")
                        ),
                    ),
                    (
                        "Save Folder",
                        format!(
                            "{}/{}",
                            preview_destination(settings, InputKind::YoutubePlaylist),
                            title
                        ),
                    ),
                ],
            );

            for item in items.iter().take(12) {
                println!(
                    "  {:02}. {} [{}]",
                    item.index, item.title, item.duration_text
                );
            }
            if items.len() > 12 {
                println!("  ... and {} more", items.len() - 12);
            }

            let pick_mode = Select::with_theme(theme)
                .with_prompt("Which playlist items do you want?")
                .items(&[
                    "All videos",
                    "Enter range (e.g. 1-5,8)",
                    "Toggle interactively (Spacebar)",
                ])
                .default(0)
                .interact()?;

            let selected_indices = match pick_mode {
                0 => items.iter().map(|i| i.index).collect(),
                1 => {
                    let expr: String = Input::with_theme(theme)
                        .with_prompt("Enter indices/range (e.g. 1-10,12)")
                        .default("all".into())
                        .interact_text()?;
                    parse_index_selection(
                        &expr,
                        items.iter().map(|i| i.index).max().unwrap_or(items.len()),
                    )?
                }
                _ => {
                    let labels: Vec<String> = items
                        .iter()
                        .map(|i| format!("{:02}. {} [{}]", i.index, i.title, i.duration_text))
                        .collect();
                    let defaults = vec![true; labels.len()];
                    let chosen = MultiSelect::with_theme(theme)
                        .with_prompt("Space to toggle, Enter to confirm")
                        .items(&labels)
                        .defaults(&defaults)
                        .interact()?;
                    chosen.into_iter().map(|pos| items[pos].index).collect()
                }
            };

            if selected_indices.is_empty() {
                println!("No playlist items selected.");
                return Ok(None);
            }

            let kind_idx = Select::with_theme(theme)
                .with_prompt("Download playlist as")
                .items(&["Video (MP4)", "Audio (MP3 / M4A / WAV)"])
                .default(0)
                .interact()?;

            if kind_idx == 0 {
                let def_res = default_video_qualities
                    .iter()
                    .position(|q| *q == settings.default_video_quality)
                    .unwrap_or(2.min(default_video_qualities.len().saturating_sub(1)));
                let sel = Select::with_theme(theme)
                    .with_prompt("Select max resolution for all items")
                    .items(&default_video_qualities)
                    .default(def_res)
                    .interact()?;
                Ok(Some(DownloadRequest {
                    url,
                    title: Some(title.clone()),
                    source: InputKind::YoutubePlaylist,
                    media_type: DownloadMediaType::Video,
                    format: default_video_qualities[sel].clone(),
                    quality: None,
                    playlist_indices: selected_indices,
                    playlist_title: Some(title),
                    playlist_items: items,
                    delivery: DeliveryMode::SaveToPc,
                    output_dir: None,
                    estimated_media_bytes: None,
                    size_confidence: None,
                }))
            } else {
                let labels: Vec<String> = audio_formats.iter().map(|a| a.label.clone()).collect();
                let sel = Select::with_theme(theme)
                    .with_prompt("Select audio format for all items")
                    .items(&labels)
                    .default(0)
                    .interact()?;
                let chosen = &audio_formats[sel];
                Ok(Some(DownloadRequest {
                    url,
                    title: Some(title.clone()),
                    source: InputKind::YoutubePlaylist,
                    media_type: DownloadMediaType::Audio,
                    format: chosen.format.clone(),
                    quality: Some(chosen.bitrate.clone()),
                    playlist_indices: selected_indices,
                    playlist_title: Some(title),
                    playlist_items: items,
                    delivery: DeliveryMode::SaveToPc,
                    output_dir: None,
                    estimated_media_bytes: None,
                    size_confidence: None,
                }))
            }
        }

        InspectResult::Social {
            source,
            url,
            title,
            author,
            items,
            authentication,
            ..
        } => {
            let platform_name = match source {
                InputKind::Instagram => "Instagram",
                InputKind::Twitter => "X (Twitter)",
                _ => "Social Media",
            };
            let mut videos = 0usize;
            let mut photos = 0usize;
            let mut gifs = 0usize;
            let mut other = 0usize;
            for item in &items {
                match item.kind.as_str() {
                    "video" => videos += 1,
                    "photo" => photos += 1,
                    "gif" => gifs += 1,
                    _ => other += 1,
                }
            }
            let mut kind_parts = Vec::new();
            if videos > 0 {
                kind_parts.push(format!(
                    "{videos} Video{}",
                    if videos > 1 { "s" } else { "" }
                ));
            }
            if photos > 0 {
                kind_parts.push(format!(
                    "{photos} Photo{}",
                    if photos > 1 { "s" } else { "" }
                ));
            }
            if gifs > 0 {
                kind_parts.push(format!(
                    "{gifs} Animated MP4{}",
                    if gifs > 1 { "s" } else { "" }
                ));
            }
            if other > 0 {
                kind_parts.push(format!("{other} Media"));
            }
            let media_types_summary = if kind_parts.is_empty() {
                "Media".to_string()
            } else {
                kind_parts.join(", ")
            };
            let known_sum: u64 = items.iter().filter_map(|i| i.estimated_bytes).sum();
            let all_known = !items.is_empty() && items.iter().all(|i| i.estimated_bytes.is_some());
            let est_display = if known_sum > 0 && all_known {
                format!("~{}", format_bytes_human(known_sum))
            } else if known_sum > 0 {
                format!("~{}+ (partial)", format_bytes_human(known_sum))
            } else {
                "Unknown (determined during download)".to_string()
            };

            println!();
            if source == InputKind::Instagram {
                let heading = if items.len() > 1 {
                    "INSTAGRAM CAROUSEL DETECTED"
                } else {
                    "INSTAGRAM MEDIA DETECTED"
                };
                let content_label = match author.as_deref() {
                    Some(a) if !a.trim().is_empty() => format!("{title} ({a})"),
                    _ => title.clone(),
                };
                let auth_label = authentication
                    .clone()
                    .unwrap_or_else(|| "Not required".to_string());
                print_info_card(
                    heading,
                    &[
                        ("Platform", platform_name.into()),
                        ("Content", content_label),
                        ("Items", format!("{} media item(s)", items.len())),
                        ("Media Types", media_types_summary),
                        ("Quality", "Best available source".into()),
                        ("Authentication", auth_label),
                        ("Est. Size", est_display),
                        ("Destination", preview_destination(settings, source)),
                    ],
                );
            } else {
                print_info_card(
                    "SOCIAL MEDIA DETECTED",
                    &[
                        ("Platform", platform_name.into()),
                        ("Title / ID", title.clone()),
                        ("Author", author.unwrap_or_else(|| "Public".into())),
                        ("Items", format!("{} media item(s)", items.len())),
                        ("Media Types", media_types_summary),
                        ("Est. Size", est_display),
                        ("Quality", "Best available source".into()),
                        ("Destination", preview_destination(settings, source)),
                    ],
                );
            }
            let proceed = Confirm::with_theme(theme)
                .with_prompt("Download now?")
                .default(true)
                .interact()?;
            if !proceed {
                return Ok(None);
            }
            Ok(Some(DownloadRequest {
                url,
                title: Some(title),
                source,
                media_type: DownloadMediaType::Original,
                format: "original".into(),
                quality: None,
                playlist_indices: vec![],
                playlist_title: None,
                playlist_items: vec![],
                delivery: DeliveryMode::SaveToPc,
                output_dir: None,
                estimated_media_bytes: if known_sum > 0 { Some(known_sum) } else { None },
                size_confidence: Some(if all_known {
                    SizeConfidence::Estimated
                } else {
                    SizeConfidence::Unknown
                }),
            }))
        }
    }
}

async fn run_parallel_prepare(
    engine: &ProTubeEngine,
    input: &str,
    force_playlist: bool,
) -> Result<InspectWithStorage> {
    let interactive = std::io::IsTerminal::is_terminal(&std::io::stderr())
        && std::env::var_os("NO_COLOR").is_none();

    if !interactive {
        println!("  - Analyzing URL & fetching metadata in parallel with storage check...");
        return engine.inspect_with_storage(input, force_playlist).await;
    }

    let mp = MultiProgress::new();
    let spin_style = ProgressStyle::with_template("  {spinner:.cyan} {msg}")
        .unwrap()
        .tick_strings(&["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏", "✓"]);

    let pb_url = mp.add(ProgressBar::new_spinner());
    pb_url.set_style(spin_style.clone());
    pb_url.set_message("Analyzing media URL & fetching streams");
    pb_url.enable_steady_tick(Duration::from_millis(90));

    let pb_disk = mp.add(ProgressBar::new_spinner());
    pb_disk.set_style(spin_style.clone());
    pb_disk.set_message("Checking storage volumes & cross-process reservations");
    pb_disk.enable_steady_tick(Duration::from_millis(90));

    let res = engine.inspect_with_storage(input, force_playlist).await;

    pb_url.finish_and_clear();
    pb_disk.finish_and_clear();
    mp.clear().ok();

    match &res {
        Ok(prep) => {
            for st in &prep.steps {
                let mark = match st.status {
                    protube_core::models::PrepareStepStatus::Done => style("✓").green(),
                    protube_core::models::PrepareStepStatus::Failed => style("✗").red(),
                    _ => style("○").dim(),
                };
                let detail = st
                    .detail
                    .as_deref()
                    .map(|d| format!(" ({d})"))
                    .unwrap_or_default();
                println!("  {} {}{}", mark, st.label, style(detail).dim());
            }
        }
        Err(_) => {
            println!(
                "  {} URL analysis or metadata inspection failed",
                style("✗").red()
            );
        }
    }
    res
}

fn print_storage_preflight_card(p: &StoragePreflight) {
    let conf = match p.estimate.confidence {
        SizeConfidence::Exact => "Exact",
        SizeConfidence::Estimated => "Estimated",
        SizeConfidence::Unknown => "Unknown (conservative estimate)",
    };
    let status = if p.ready {
        "Ready"
    } else {
        "Insufficient Space / Quota"
    };
    let fs_label = if p.estimate.same_filesystem {
        "Same filesystem (zero-copy atomic publish)"
    } else {
        "Cross-filesystem (staged verified copy)"
    };
    println!();
    print_info_card(
        "STORAGE PREFLIGHT",
        &[
            (
                "Est. media",
                format!(
                    "{} ({conf})",
                    format_bytes_human(p.estimate.estimated_media_bytes)
                ),
            ),
            (
                "Est. peak",
                format!(
                    "{} · {fs_label}",
                    format_bytes_human(p.estimate.peak_staging_bytes)
                ),
            ),
            (
                "Available",
                format!(
                    "{} usable (of {} free, {} reserve)",
                    format_bytes_human(p.staging_volume.usable_bytes),
                    format_bytes_human(p.staging_volume.available_bytes),
                    format_bytes_human(p.staging_volume.min_free_reserve_bytes),
                ),
            ),
            (
                "Sibling Active",
                format_bytes_human(p.staging_volume.other_reserved_bytes),
            ),
            ("Storage Status", status.into()),
        ],
    );
}

fn print_diagnostics_card(engine: &ProTubeEngine) {
    match engine.diagnostics(true) {
        Ok(val) => {
            let caps = &val["sandbox"];
            let quota = &val["quota"];
            let dest = &val["destination_volume"];
            let active_len = val["active_reservations"]
                .as_array()
                .map(|a| a.len())
                .unwrap_or(0);
            let _ = inspect_volume(Path::new("."));
            println!();
            print_info_card(
                "ENGINE DIAGNOSTICS",
                &[
                    (
                        "Instance ID",
                        val["instance_id"].as_str().unwrap_or("--").into(),
                    ),
                    (
                        "Network Isolation",
                        caps["hard_os_net_isolation_for_downloads"]
                            .as_str()
                            .unwrap_or("unknown")
                            .into(),
                    ),
                    (
                        "Local Media Tool",
                        caps["hard_os_isolation_for_local_media_tools"]
                            .as_str()
                            .unwrap_or("unknown")
                            .into(),
                    ),
                    (
                        "Landlock ABI",
                        caps["landlock_abi"]
                            .as_i64()
                            .map(|v| format!("v{v}"))
                            .unwrap_or_else(|| "None".into()),
                    ),
                    (
                        "User+Net Namespaces",
                        if caps["user_netns_supported"].as_bool() == Some(true) {
                            "Supported (unprivileged)".into()
                        } else {
                            "Restricted / Proxy fallback".into()
                        },
                    ),
                    (
                        "Disk / Quota",
                        format!(
                            "{} · {}",
                            dest["fs_type"].as_str().unwrap_or("unknown"),
                            quota["enforcement_mode"].as_str().unwrap_or("--")
                        ),
                    ),
                    (
                        "Cross-Proc Ledger",
                        format!("{active_len} active reservation(s)"),
                    ),
                ],
            );
        }
        Err(err) => {
            eprintln!("\x1b[31mDiagnostics error:\x1b[0m {err}\n");
        }
    }
}

fn format_telemetry_lines(job: &JobRecord, elapsed_secs: u64) -> (String, String) {
    let dl = job
        .downloaded_bytes
        .map(format_bytes_human)
        .unwrap_or_else(|| "--".into());
    let total = job
        .total_bytes
        .map(format_bytes_human)
        .unwrap_or_else(|| "--".into());
    let left = job
        .remaining_bytes
        .map(format_bytes_human)
        .unwrap_or_else(|| "--".into());

    let line1 = format!("  Downloaded {dl}  ·  Remaining {left}  ·  Total {total}");

    let stage = job.stream_phase.as_deref().unwrap_or(match job.status {
        JobStatus::Preparing => "Preparing",
        JobStatus::Queued => "Queued",
        JobStatus::Muxing => "Muxing",
        JobStatus::Packaging => "Packaging",
        JobStatus::Publishing => "Publishing",
        _ => "Downloading",
    });
    let speed = job.speed.as_deref().unwrap_or("--");
    let eta = job.eta.as_deref().unwrap_or("--");
    let elapsed = format_elapsed(elapsed_secs);
    let playlist_part = match (job.item_current, job.item_total) {
        (Some(c), Some(t)) => format!("  ·  Item {c}/{t}"),
        _ => String::new(),
    };

    let line2 = format!("  {stage}{playlist_part}  ·  {speed}  ·  ETA {eta}  ·  Elapsed {elapsed}");
    (line1, line2)
}

async fn execute_and_watch(engine: &ProTubeEngine, req: DownloadRequest) -> Result<()> {
    let mut active_job = engine.enqueue(req).await?;

    loop {
        let mut rx = engine.subscribe();
        let job_id = active_job.id.clone();

        let mp = MultiProgress::new();
        let plain_style = ProgressStyle::with_template("{wide_msg}").unwrap();
        let pb = mp.add(ProgressBar::new(100));
        pb.set_style(
            ProgressStyle::with_template(
                "  {prefix:.magenta}  {bar:16.magenta/dim} {percent:>3}%  {wide_msg}",
            )?
            .progress_chars("━╸─"),
        );
        pb.set_prefix(TAPE_FRAMES[0]);

        let info_bar_1 = mp.add(ProgressBar::new_spinner());
        info_bar_1.set_style(plain_style.clone());
        let info_bar_2 = mp.add(ProgressBar::new_spinner());
        info_bar_2.set_style(plain_style);

        let mut latest = active_job;
        let start = Instant::now();
        let mut tick = tokio::time::interval(Duration::from_millis(250));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut frame = 0;
        let visible = !mp.is_hidden();

        if visible {
            let (bytes, timing) = format_telemetry_lines(&latest, 0);
            info_bar_1.set_message(bytes);
            info_bar_2.set_message(timing);
            pb.set_message(truncate_single_line(
                &latest
                    .message
                    .clone()
                    .unwrap_or_else(|| "Starting...".into()),
                48,
            ));
        }

        let mut retry_next_job: Option<protube_core::models::JobRecord> = None;

        loop {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {
                    engine.cancel_job(&job_id).await;
                    engine.trigger_shutdown();
                    mp.clear().ok();
                    println!("Cancelled and shutting down.\n");
                    return Ok(());
                }
                _ = tick.tick(), if visible => {
                    if matches!(latest.status, JobStatus::Downloading | JobStatus::Muxing | JobStatus::Packaging) {
                        frame = (frame + 1) % TAPE_FRAMES.len();
                        pb.set_prefix(TAPE_FRAMES[frame]);
                    }
                    let elapsed = start.elapsed().as_secs();
                    let (bytes, timing) = format_telemetry_lines(&latest, elapsed);
                    info_bar_1.set_message(bytes);
                    info_bar_2.set_message(timing);
                }
                msg = rx.recv() => {
                    latest = match msg {
                        Ok(event) if event.job.id == job_id => event.job,
                        Ok(_) => continue,
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                            engine.get_job(&job_id).await.ok_or_else(|| anyhow::anyhow!("Job disappeared from queue"))?
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                            anyhow::bail!("Job updates stopped before the transfer finished")
                        }
                    };
                    if visible
                        && !matches!(
                            latest.status,
                            JobStatus::Completed | JobStatus::Failed | JobStatus::Cancelled
                        )
                    {
                        let indeterminate = matches!(latest.status, JobStatus::Muxing | JobStatus::Packaging)
                            || latest.total_bytes.is_none();
                        pb.set_style(ProgressStyle::with_template(if indeterminate {
                            "  {prefix:.magenta}  {wide_msg}"
                        } else {
                            "  {prefix:.magenta}  {bar:16.magenta/dim} {percent:>3}%  {wide_msg}"
                        })?.progress_chars("━╸─"));
                        pb.set_position(latest.progress_percent.floor().clamp(0.0, 99.0) as u64);
                        pb.set_message(truncate_single_line(
                            &latest.message.clone().unwrap_or_default(),
                            48,
                        ));
                        let (bytes, timing) = format_telemetry_lines(&latest, start.elapsed().as_secs());
                        info_bar_1.set_message(bytes);
                        info_bar_2.set_message(timing);
                    }

                    match latest.status {
                        JobStatus::Completed => {
                            pb.finish_and_clear();
                            info_bar_1.finish_and_clear();
                            info_bar_2.finish_and_clear();
                            mp.clear().ok();
                            let total_sz: u64 = latest.files.iter().map(|f| f.size_bytes).sum();
                            let elapsed_s = format_elapsed(start.elapsed().as_secs());
                            if latest.source == InputKind::Instagram && !latest.failed_social_items.is_empty() {
                                let summary = latest
                                    .message
                                    .as_deref()
                                    .unwrap_or("Some media items failed.");
                                println!("\n  \x1b[33m!\x1b[0m {summary} ({elapsed_s} · {})", format_bytes_human(total_sz));
                            } else {
                                println!(
                                    "\n  ✓ Done in {} · {} saved ({} file(s))",
                                    elapsed_s,
                                    format_bytes_human(total_sz),
                                    latest.files.len()
                                );
                            }
                            for f in &latest.files {
                                println!("    → {} ({})", protube_core::paths::display_path(&f.path), format_bytes_human(f.size_bytes));
                            }
                            if !latest.failed_social_items.is_empty() {
                                println!("\n  \x1b[33mFailed items:\x1b[0m");
                                for item in &latest.failed_social_items {
                                    println!("    ✗ {} (#{} {})", item.filename, item.index, item.kind);
                                }
                                let theme = ColorfulTheme::default();
                                if Confirm::with_theme(&theme)
                                    .with_prompt(format!(
                                        "Retry the {} failed item(s) now?",
                                        latest.failed_social_items.len()
                                    ))
                                    .default(true)
                                    .interact()
                                    .unwrap_or(false)
                                {
                                    match engine
                                        .retry_failed_social(&job_id, protube_core::path_guard::RequestOrigin::Local)
                                        .await
                                    {
                                        Ok(next_job) => {
                                            retry_next_job = Some(next_job);
                                        }
                                        Err(e) => {
                                            eprintln!("\x1b[31mRetry failed:\x1b[0m {e}");
                                        }
                                    }
                                }
                            }
                            println!();
                            break;
                        }
                        JobStatus::Failed => {
                            pb.finish_and_clear();
                            info_bar_1.finish_and_clear();
                            info_bar_2.finish_and_clear();
                            mp.clear().ok();
                            eprintln!(
                                "\x1b[31mDownload failed:\x1b[0m {}\n",
                                protube_core::paths::display_path(&latest.error.unwrap_or_else(|| "Unknown error".into()))
                            );
                            break;
                        }
                        JobStatus::Cancelled => {
                            pb.finish_and_clear();
                            info_bar_1.finish_and_clear();
                            info_bar_2.finish_and_clear();
                            mp.clear().ok();
                            println!("Cancelled.\n");
                            break;
                        }
                        _ => {}
                    }
                }
            }
        }

        if let Some(next_job) = retry_next_job {
            active_job = next_job;
            continue;
        }
        break;
    }

    Ok(())
}

fn truncate_single_line(s: &str, max_chars: usize) -> String {
    let single: String = s
        .chars()
        .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
        .collect();
    if single.chars().count() <= max_chars {
        return single;
    }
    let keep = max_chars.saturating_sub(3);
    let prefix: String = single.chars().take(keep).collect();
    format!("{prefix}...")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_upgrade(
        update_available: bool,
        skipped: bool,
        version: &str,
        sha: &str,
    ) -> crate::updater::UpdateCheckInfo {
        crate::updater::UpdateCheckInfo {
            current_version: crate::updater::CURRENT_VERSION.to_string(),
            current_sha: "oldsha".to_string(),
            available_version: Some(version.to_string()),
            remote_sha: Some(sha.to_string()),
            commit_message: None,
            release_tag: Some("latest".to_string()),
            release_notes: vec![],
            update_available,
            skipped,
            offline: false,
            rate_limited: false,
            status_message: None,
            binary_url: None,
            sha256sums_url: None,
            manifest_url: None,
            expected_sha256: None,
            expected_size_bytes: None,
            can_self_update: false,
            manual_instructions: vec![],
            from_cache: false,
            last_checked_at: None,
            dependencies: None,
        }
    }

    #[test]
    fn test_has_unshown_upgrade_deduplicates_and_respects_skip() {
        let mut shown = HashSet::new();
        assert!(!has_unshown_upgrade(&None, &shown));

        let no_update = Some(sample_upgrade(false, false, "0.1.4", "abc123"));
        assert!(!has_unshown_upgrade(&no_update, &shown));

        let skipped = Some(sample_upgrade(true, true, "0.1.4", "abc123"));
        assert!(!has_unshown_upgrade(&skipped, &shown));

        let ready = Some(sample_upgrade(true, false, "0.1.4", "abc123"));
        assert!(has_unshown_upgrade(&ready, &shown));
        if let Some(key) = ready.as_ref().and_then(|u| u.identity_key()) {
            shown.insert(key);
        }
        assert!(!has_unshown_upgrade(&ready, &shown));
    }
}
