use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use dialoguer::{theme::ColorfulTheme, Confirm, Input, MultiSelect, Select};
use indicatif::{MultiProgress, ProgressBar, ProgressStyle};
use protube_core::detector::{has_playlist_param, parse_index_selection};
use protube_core::ffmpeg::check_ffmpeg_available;
use protube_core::models::{
    DeliveryMode, DownloadMediaType, DownloadRequest, InputKind, InspectResult, JobRecord,
    JobStatus,
};
use protube_core::ytdlp::check_ytdlp_available;
use protube_core::ProTubeEngine;

use crate::ascii_art::{
    format_bytes_human, format_elapsed, print_protube_banner, render_binary_frame,
};

pub async fn run_interactive(
    engine: ProTubeEngine,
    initial_input: Option<String>,
    force_playlist_flag: bool,
) -> Result<()> {
    let theme = ColorfulTheme::default();
    let ytdlp_ok = check_ytdlp_available().await;
    let ffmpeg_ok = check_ffmpeg_available().await;
    let settings = engine.get_settings()?;

    print_protube_banner(&settings.output_dir);

    if !ytdlp_ok {
        eprintln!("Warning: `yt-dlp` not found in PATH.");
    }
    if !ffmpeg_ok {
        eprintln!("Warning: `ffmpeg` not found in PATH.");
    }

    let mut pending_input = initial_input;
    loop {
        let raw = match pending_input.take() {
            Some(v) if !v.trim().is_empty() => v,
            _ => Input::<String>::with_theme(&theme)
                .with_prompt(
                    "Paste URL (YouTube / Playlist / YT Music / IG / X) or song search (q to quit)",
                )
                .interact_text()?,
        };

        let trimmed = raw.trim();
        if trimmed.eq_ignore_ascii_case("q") || trimmed.eq_ignore_ascii_case("quit") {
            println!("Bye!");
            break;
        }
        if trimmed.is_empty() {
            continue;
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
                .template("{spinner:.white} \x1b[40;97m {msg} \x1b[0m")
                .unwrap(),
        );
        spinner.enable_steady_tick(Duration::from_millis(80));
        spinner.set_message("01 INSPECTING MEDIA STREAM...");

        let inspect_res = engine.inspect(trimmed, force_playlist).await;
        spinner.finish_and_clear();

        let inspected = match inspect_res {
            Ok(res) => res,
            Err(err) => {
                eprintln!("Error: {err}\n");
                continue;
            }
        };

        if let Some(req) = build_request_from_prompt(&theme, inspected)? {
            execute_and_watch(&engine, req).await?;
        }

        let again = Confirm::with_theme(&theme)
            .with_prompt("Download another?")
            .default(true)
            .interact()?;
        if !again {
            break;
        }
    }

    Ok(())
}

fn build_request_from_prompt(
    theme: &ColorfulTheme,
    inspected: InspectResult,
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
            println!("\nTitle: {title}");
            if let Some(ch) = channel {
                println!("Channel: {ch} · {duration_text}");
            } else {
                println!("Duration: {duration_text}");
            }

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
                let sel = Select::with_theme(theme)
                    .with_prompt("Select video resolution")
                    .items(&labels)
                    .default(0)
                    .interact()?;
                let chosen = &video_formats[sel];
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
                let sel = Select::with_theme(theme)
                    .with_prompt("Select audio format")
                    .items(&labels)
                    .default(0)
                    .interact()?;
                let chosen = &audio_formats[sel];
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
            items,
            default_video_qualities,
            audio_formats,
            ..
        } => {
            println!("\nPlaylist: {title} ({} videos)", items.len());
            for item in items.iter().take(15) {
                println!(
                    "  {:02}. {} [{}]",
                    item.index, item.title, item.duration_text
                );
            }
            if items.len() > 15 {
                println!("  ... and {} more", items.len() - 15);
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
                let sel = Select::with_theme(theme)
                    .with_prompt("Select max resolution for all items")
                    .items(&default_video_qualities)
                    .default(2.min(default_video_qualities.len().saturating_sub(1)))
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
            println!("\n{title}");
            if let Some(a) = author {
                println!("Author: @{a}");
            }
            println!("Detected {} media item(s).", items.len());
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
            mode_labels.push("Video (1080p MP4)".into());
            let fmt_sel = Select::with_theme(theme)
                .with_prompt("Select format")
                .items(&mode_labels)
                .default(0)
                .interact()?;

            if fmt_sel == mode_labels.len() - 1 {
                Ok(Some(DownloadRequest {
                    url: track.url.clone(),
                    title: Some(track.title.clone()),
                    source: InputKind::YoutubeVideo,
                    media_type: DownloadMediaType::Video,
                    format: "1080p".into(),
                    quality: None,
                    playlist_indices: vec![],
                    playlist_title: None,
                    playlist_items: vec![],
                    delivery: DeliveryMode::SaveToPc,
                    output_dir: None,
                }))
            } else {
                let af = &audio_formats[fmt_sel];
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
                            "\x1b[40;97m  ✓ Done in {} · {} saved ({} file(s)):  \x1b[0m",
                            format_elapsed(start.elapsed().as_secs()),
                            format_bytes_human(total_sz),
                            ev.job.files.len()
                        );
                        for f in &ev.job.files {
                            println!("    -> {} ({})", f.path, format_bytes_human(f.size_bytes));
                        }
                        println!();
                        break;
                    }
                    JobStatus::Failed => {
                        anim_stop.store(true, std::sync::atomic::Ordering::Relaxed);
                        anim_task.await.ok();
                        mp.clear().ok();
                        eprintln!(
                            "Download failed: {}\n",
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
