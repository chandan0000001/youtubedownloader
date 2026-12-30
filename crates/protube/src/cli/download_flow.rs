use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::Result;
use dialoguer::console::style;
use dialoguer::{theme::ColorfulTheme, Confirm, Input, MultiSelect, Select};
use indicatif::{MultiProgress, ProgressBar, ProgressStyle};
use protube_core::detector::parse_index_selection;
use protube_core::estimator::inspect_volume;
use protube_core::models::{
    AppSettings, DeliveryMode, DownloadMediaType, DownloadRequest, InputKind, InspectResult,
    InspectWithStorage, JobRecord, JobStatus, SizeConfidence, StoragePreflight,
};
use protube_core::ProTubeEngine;

use crate::ascii_art::{format_bytes_human, format_elapsed, print_info_card, TAPE_FRAMES};

use super::prompts::preview_destination;

#[doc(hidden)]
pub fn build_request_from_prompt(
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
                InputKind::Reddit => "Reddit",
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

#[doc(hidden)]
pub async fn run_parallel_prepare(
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

pub(super) fn print_storage_preflight_card(p: &StoragePreflight) {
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

#[doc(hidden)]
pub fn print_diagnostics_card(engine: &ProTubeEngine) {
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

#[doc(hidden)]
pub fn format_telemetry_lines(job: &JobRecord, elapsed_secs: u64) -> (String, String) {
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

#[doc(hidden)]
pub async fn execute_and_watch(engine: &ProTubeEngine, req: DownloadRequest) -> Result<()> {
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

#[doc(hidden)]
pub fn truncate_single_line(s: &str, max_chars: usize) -> String {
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
