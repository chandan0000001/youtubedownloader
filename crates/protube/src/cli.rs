use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use dialoguer::{theme::ColorfulTheme, Confirm, Input, MultiSelect, Select};
use indicatif::{MultiProgress, ProgressBar, ProgressStyle};
use protube_core::detector::{has_playlist_param, parse_index_selection};
use protube_core::ffmpeg::check_ffmpeg_available;
use protube_core::models::{
    AppSettings, DeliveryMode, DownloadMediaType, DownloadRequest, InputKind, InspectResult,
    JobRecord, JobStatus,
};
use protube_core::path_guard::{platform_subfolder_name, resolve_output_dir, RequestOrigin};
use protube_core::store::default_downloads_dir;
use protube_core::ytdlp::check_ytdlp_available;
use protube_core::ProTubeEngine;

use crate::ascii_art::{
    format_bytes_human, format_elapsed, print_info_card, print_protube_banner, render_binary_frame,
};

pub async fn run_interactive(
    engine: ProTubeEngine,
    initial_input: Option<String>,
    force_playlist_flag: bool,
    open_settings_first: bool,
) -> Result<()> {
    let theme = ColorfulTheme::default();
    let ytdlp_ok = check_ytdlp_available().await;
    let ffmpeg_ok = check_ffmpeg_available().await;
    let mut settings = engine.get_settings()?;

    print_protube_banner(&settings);

    if !ytdlp_ok {
        eprintln!("Warning: `yt-dlp` not found in PATH.");
    }
    if !ffmpeg_ok {
        eprintln!("Warning: `ffmpeg` not found in PATH.");
    }

    if open_settings_first {
        run_settings_menu(&engine, &theme).await?;
        settings = engine.get_settings()?;
        print_protube_banner(&settings);
    }

    let mut pending_input = initial_input;
    loop {
        let raw = match pending_input.take() {
            Some(v) if !v.trim().is_empty() => v,
            _ => Input::<String>::with_theme(&theme)
                .with_prompt("URL / Song Search  ([s] Settings · [h] History · [q] Quit)")
                .interact_text()?,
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
            _ => {}
        }

        let mut force_playlist = force_playlist_flag;
        if !force_playlist && has_playlist_param(trimmed) && !trimmed.contains("/playlist") {
            force_playlist = Confirm::with_theme(&theme)
                .with_prompt("This link contains a playlist (?list=). Inspect full playlist?")
                .default(false)
                .interact()?;
        }

        let spinner = ProgressBar::new_spinner();
        spinner.set_style(
            ProgressStyle::default_spinner()
                .template("{spinner:.cyan} \x1b[40;97m {msg} \x1b[0m")
                .unwrap(),
        );
        spinner.enable_steady_tick(Duration::from_millis(80));
        spinner.set_message("01 INSPECTING MEDIA STREAM...");

        let inspect_res = engine.inspect(trimmed, force_playlist).await;
        spinner.finish_and_clear();

        let inspected = match inspect_res {
            Ok(res) => res,
            Err(err) => {
                eprintln!("\x1b[31mError:\x1b[0m {err}\n");
                continue;
            }
        };

        settings = engine.get_settings()?;
        if let Some(req) = build_request_from_prompt(&theme, inspected, &settings)? {
            execute_and_watch(&engine, req).await?;
        }

        let again = Confirm::with_theme(&theme)
            .with_prompt("Continue?")
            .default(true)
            .interact()?;
        if !again {
            break;
        }
    }

    Ok(())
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

        let items = vec![
            format!("1. Download Root Folder   : {}", s.output_dir),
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
            "8. Reset to Defaults (Downloads/ProDownloader)".to_string(),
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
                    .default(s.output_dir.clone())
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
                        .default(s.cookie_file_path.clone())
                        .interact_text()?;
                    s.cookie_file_path = path.trim().to_string();
                }
                engine.save_settings(s).await?;
            }
            7 => {
                let defaults = AppSettings::default();
                engine.save_settings(defaults).await?;
                println!("\x1b[32mSettings reset to defaults.\x1b[0m");
            }
            _ => break,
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

fn preview_destination(
    settings: &AppSettings,
    source: InputKind,
    media_type: DownloadMediaType,
) -> String {
    let base = Path::new(&settings.output_dir);
    if settings.organize_by_platform {
        base.join(platform_subfolder_name(source, media_type))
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
                    preview_destination(settings, source, DownloadMediaType::Video)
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
                    preview_destination(settings, source, DownloadMediaType::Audio)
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
                            preview_destination(
                                settings,
                                InputKind::YoutubePlaylist,
                                DownloadMediaType::Video
                            ),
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
                }))
            }
        }

        InspectResult::Social {
            source,
            url,
            title,
            author,
            items,
            ..
        } => {
            println!();
            print_info_card(
                "SOCIAL MEDIA DETECTED",
                &[
                    ("Title", title.clone()),
                    ("Author", author.unwrap_or_else(|| "Public".into())),
                    ("Items", format!("{} media item(s)", items.len())),
                    (
                        "Save Folder",
                        preview_destination(settings, source, DownloadMediaType::Original),
                    ),
                ],
            );
            let proceed = Confirm::with_theme(theme)
                .with_prompt("Download original quality now?")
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
            }))
        }

        InspectResult::Search {
            results,
            audio_formats,
            ..
        } => {
            let labels: Vec<String> = results
                .iter()
                .map(|r| {
                    format!(
                        "{} — {} [{}]",
                        r.title,
                        r.channel.as_deref().unwrap_or("YouTube"),
                        r.duration_text
                    )
                })
                .collect();
            let sel = Select::with_theme(theme)
                .with_prompt("Select a track")
                .items(&labels)
                .default(0)
                .interact()?;
            let track = &results[sel];

            let mut mode_labels: Vec<String> =
                audio_formats.iter().map(|a| a.label.clone()).collect();
            mode_labels.push(format!("Video ({} MP4)", settings.default_video_quality));
            let fmt_sel = Select::with_theme(theme)
                .with_prompt("Select format")
                .items(&mode_labels)
                .default(0)
                .interact()?;

            if fmt_sel == mode_labels.len() - 1 {
                println!(
                    "Destination: {}",
                    preview_destination(
                        settings,
                        InputKind::YoutubeVideo,
                        DownloadMediaType::Video
                    )
                );
                Ok(Some(DownloadRequest {
                    url: track.url.clone(),
                    title: Some(track.title.clone()),
                    source: InputKind::YoutubeVideo,
                    media_type: DownloadMediaType::Video,
                    format: settings.default_video_quality.clone(),
                    quality: None,
                    playlist_indices: vec![],
                    playlist_title: None,
                    playlist_items: vec![],
                    delivery: DeliveryMode::SaveToPc,
                    output_dir: None,
                }))
            } else {
                let af = &audio_formats[fmt_sel];
                println!(
                    "Destination: {}",
                    preview_destination(
                        settings,
                        InputKind::YoutubeMusic,
                        DownloadMediaType::Audio
                    )
                );
                Ok(Some(DownloadRequest {
                    url: track.url.clone(),
                    title: Some(track.title.clone()),
                    source: InputKind::YoutubeMusic,
                    media_type: DownloadMediaType::Audio,
                    format: af.format.clone(),
                    quality: Some(af.bitrate.clone()),
                    playlist_indices: vec![],
                    playlist_title: None,
                    playlist_items: vec![],
                    delivery: DeliveryMode::SaveToPc,
                    output_dir: None,
                }))
            }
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

    let line1 =
        format!("\x1b[40;97m  Downloaded: {dl}  |  Remaining: {left}  |  Total: {total}  \x1b[0m");

    let stage = job.stream_phase.as_deref().unwrap_or("Downloading");
    let speed = job.speed.as_deref().unwrap_or("--");
    let eta = job.eta.as_deref().unwrap_or("--");
    let elapsed = format_elapsed(elapsed_secs);
    let playlist_part = match (job.item_current, job.item_total) {
        (Some(c), Some(t)) => format!("  |  Item: {c}/{t}"),
        _ => String::new(),
    };

    let line2 = format!(
        "\x1b[40;90m  Stage: {stage}{playlist_part}  |  Speed: {speed}  |  ETA: {eta}  |  Elapsed: {elapsed}  \x1b[0m"
    );
    (line1, line2)
}

async fn execute_and_watch(engine: &ProTubeEngine, req: DownloadRequest) -> Result<()> {
    let mut rx = engine.subscribe();
    let job = engine.enqueue(req).await?;
    let job_id = job.id.clone();

    let mp = MultiProgress::new();
    let plain_style = ProgressStyle::with_template("{msg}").unwrap();
    let mut ascii_bars = Vec::with_capacity(7);
    for _ in 0..7 {
        let b = mp.add(ProgressBar::new(1));
        b.set_style(plain_style.clone());
        ascii_bars.push(b);
    }

    let pb = mp.add(ProgressBar::new(100));
    pb.set_style(
        ProgressStyle::default_bar()
            .template("\x1b[40;97m [{bar:38.white/black}] {percent:>3}% \x1b[0m {msg}")
            .unwrap()
            .progress_chars("█▓░"),
    );

    let info_bar_1 = mp.add(ProgressBar::new(1));
    info_bar_1.set_style(plain_style.clone());
    let info_bar_2 = mp.add(ProgressBar::new(1));
    info_bar_2.set_style(plain_style);

    let latest_job = Arc::new(Mutex::new(job));
    let start = Instant::now();

    let anim_stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let anim_flag = anim_stop.clone();
    let latest_for_anim = latest_job.clone();
    let ascii_bars_anim = ascii_bars.clone();
    let info_1_anim = info_bar_1.clone();
    let info_2_anim = info_bar_2.clone();

    let anim_task = tokio::spawn(async move {
        let mut tick: u64 = 0;
        let mut interval = tokio::time::interval(Duration::from_millis(90));
        while !anim_flag.load(std::sync::atomic::Ordering::Relaxed) {
            interval.tick().await;
            let snapshot = latest_for_anim.lock().ok().map(|g| g.clone());
            if let Some(j) = snapshot {
                let stage = j.stream_phase.as_deref().unwrap_or("PROTUBE 01");
                let frame = render_binary_frame(tick, j.progress_percent, stage);
                for (bar, line) in ascii_bars_anim.iter().zip(frame) {
                    bar.set_message(line);
                }
                let (l1, l2) = format_telemetry_lines(&j, start.elapsed().as_secs());
                info_1_anim.set_message(l1);
                info_2_anim.set_message(l2);
            }
            tick = tick.wrapping_add(1);
        }
    });

    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                engine.cancel_job(&job_id).await;
                engine.trigger_shutdown();
                anim_stop.store(true, std::sync::atomic::Ordering::Relaxed);
                anim_task.await.ok();
                mp.clear().ok();
                println!("Cancelled and shutting down.\n");
                break;
            }
            msg = rx.recv() => {
                let Ok(ev) = msg else { break };
                if ev.job.id != job_id {
                    continue;
                }
                if let Ok(mut guard) = latest_job.lock() {
                    *guard = ev.job.clone();
                }
                pb.set_position(ev.job.progress_percent.round().clamp(0.0, 100.0) as u64);
                pb.set_message(ev.job.message.clone().unwrap_or_default());

                match ev.job.status {
                    JobStatus::Completed => {
                        anim_stop.store(true, std::sync::atomic::Ordering::Relaxed);
                        anim_task.await.ok();
                        mp.clear().ok();
                        let total_sz: u64 = ev.job.files.iter().map(|f| f.size_bytes).sum();
                        println!(
                            "\n\x1b[40;97m  ✓ Done in {} · {} saved ({} file(s))  \x1b[0m",
                            format_elapsed(start.elapsed().as_secs()),
                            format_bytes_human(total_sz),
                            ev.job.files.len()
                        );
                        for f in &ev.job.files {
                            println!("    \x1b[36m->\x1b[0m {} \x1b[90m({})\x1b[0m", f.path, format_bytes_human(f.size_bytes));
                        }
                        println!();
                        break;
                    }
                    JobStatus::Failed => {
                        anim_stop.store(true, std::sync::atomic::Ordering::Relaxed);
                        anim_task.await.ok();
                        mp.clear().ok();
                        eprintln!(
                            "\x1b[31mDownload failed:\x1b[0m {}\n",
                            ev.job.error.unwrap_or_else(|| "Unknown error".into())
                        );
                        break;
                    }
                    JobStatus::Cancelled => {
                        anim_stop.store(true, std::sync::atomic::Ordering::Relaxed);
                        anim_task.await.ok();
                        mp.clear().ok();
                        println!("Cancelled.\n");
                        break;
                    }
                    _ => {}
                }
            }
        }
    }

    Ok(())
}
