use std::collections::HashSet;
use std::path::Path;

use anyhow::Result;
use dialoguer::console::{style, Style};
use dialoguer::{theme::ColorfulTheme, Confirm, Input, Select};
use protube_core::models::{AppSettings, InputKind, IsolationMode};
use protube_core::path_guard::{platform_subfolder_name, resolve_output_dir, RequestOrigin};
use protube_core::store::default_downloads_dir;
use protube_core::tty_prompt::{read_line_with_wake, supports_async_prompt_wake, TtyPromptOutcome};
use protube_core::ProTubeEngine;
use tokio::sync::{oneshot, watch};

use crate::ascii_art::{format_bytes_human, print_info_card, BannerTheme};

#[doc(hidden)]
pub enum PromptOutcome {
    Line(String),
    UpdateReady,
    Quit,
}

#[doc(hidden)]
pub fn has_unshown_upgrade(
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

#[doc(hidden)]
pub async fn maybe_prompt_pending_update(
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

#[doc(hidden)]
pub async fn prompt_media_url_with_update_watch(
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

#[doc(hidden)]
pub async fn run_settings_menu(engine: &ProTubeEngine, theme: &ColorfulTheme) -> Result<()> {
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
                    ("winter_snow", "Winter Snow (Default)"),
                    ("aurora", "Aurora"),
                    ("classic_purple", "Classic Purple"),
                    ("rgb_fade", "RGB Fade"),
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

pub(super) async fn run_instagram_auth_submenu(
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

#[doc(hidden)]
pub async fn prompt_startup_update(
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

#[doc(hidden)]
pub async fn run_history_menu(engine: &ProTubeEngine, theme: &ColorfulTheme) -> Result<()> {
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

pub(super) fn preview_destination(settings: &AppSettings, source: InputKind) -> String {
    let base = Path::new(&settings.output_dir);
    if settings.organize_by_platform {
        base.join(platform_subfolder_name(source))
            .to_string_lossy()
            .to_string()
    } else {
        base.to_string_lossy().to_string()
    }
}
