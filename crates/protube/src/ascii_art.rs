use std::f32::consts::PI;

use protube_core::models::AppSettings;

pub fn print_protube_banner(settings: &AppSettings) {
    let org_label = if settings.organize_by_platform {
        "ON (YouTube / Music / Instagram / X)"
    } else {
        "OFF (Flat Folder)"
    };
    let folder_short: String = settings.output_dir.chars().take(46).collect();
    let w = 74usize;
    let border_top = format!("╭{}╮", "─".repeat(w));
    let border_mid = format!("├{}┤", "─".repeat(w));
    let border_bot = format!("╰{}╯", "─".repeat(w));

    println!();
    println!("\x1b[40;36m  {border_top}\x1b[0m");
    println!(
        "\x1b[40;97m  │  \x1b[36m▄███▄ \x1b[33m▄█▄ \x1b[35m▄███▄   \x1b[97mProTube\x1b[90m // Media & Playlist Studio{:>17}\x1b[36m│\x1b[0m",
        ""
    );
    println!(
        "\x1b[40;97m  │   \x1b[36m▀███\x1b[97m▄███▄\x1b[35m███▀    \x1b[37mYouTube · Playlists · YT Music · Instagram · X{:>6}\x1b[36m│\x1b[0m",
        ""
    );
    println!("\x1b[40;36m  {border_mid}\x1b[0m");
    println!(
        "\x1b[40;37m  │  Save Root   : \x1b[97m{:<55}\x1b[36m │\x1b[0m",
        folder_short
    );
    println!(
        "\x1b[40;37m  │  Subfolders  : \x1b[36m{:<55}\x1b[36m │\x1b[0m",
        org_label
    );
    println!(
        "\x1b[40;37m  │  Defaults    : \x1b[97m{} MP4 · {} {}k · {} slots · Cookies: {:<11}\x1b[36m │\x1b[0m",
        settings.default_video_quality,
        settings.default_audio_format.to_uppercase(),
        settings.default_audio_bitrate,
        settings.max_concurrent_jobs,
        settings.cookie_source
    );
    println!("\x1b[40;36m  {border_mid}\x1b[0m");
    println!(
        "\x1b[40;90m  │  \x1b[97m[s]\x1b[90m Settings   \x1b[97m[h]\x1b[90m History   \x1b[97m[q]\x1b[90m Quit   \x1b[36m`protube --port 5050`\x1b[90m Web/LAN \x1b[36m│\x1b[0m"
    );
    println!("\x1b[40;36m  {border_bot}\x1b[0m\n");
}

pub fn print_info_card(badge: &str, lines: &[(&str, String)]) {
    let w = 74usize;
    let top_label = format!("─ {badge} ");
    let fill = w.saturating_sub(top_label.chars().count());
    println!("\x1b[40;36m  ╭{}{}╮\x1b[0m", top_label, "─".repeat(fill));
    for (k, v) in lines {
        let val: String = v.chars().take(55).collect();
        println!(
            "\x1b[40;90m  │  {:<11}: \x1b[97m{:<57}\x1b[36m │\x1b[0m",
            k, val
        );
    }
    println!("\x1b[40;36m  ╰{}╯\x1b[0m", "─".repeat(w));
}

/// Render a 7-row pure-black (`\x1b[40m`) animated `01` binary glyph-field frame.
pub fn render_binary_frame(tick: u64, progress_pct: f32, active_label: &str) -> Vec<String> {
    let cols = 58usize;
    let rows = 7usize;
    let t = (tick as f32) * 0.22;
    let mut out = Vec::with_capacity(rows);

    for r in 0..rows {
        let mut line = String::with_capacity(cols * 10);
        line.push_str("\x1b[40m ");
        let y = (r as f32) / (rows as f32 - 1.0);

        for c in 0..cols {
            let x = ((c as f32) / (cols as f32 - 1.0)) * 2.0 - 1.0;
            let bell = (-((x * 2.1).powi(2) + ((y - 0.35) * 2.8).powi(2))).exp();
            let wing = ((-(x.abs() - 0.52).powi(2) * 14.0) - (y - 0.35).powi(2) * 5.0).exp() * 0.85;
            let wave = ((x * 5.5 - t + (y * 3.0).sin()).sin() * 0.5 + 0.5)
                * (0.35 + 0.65 * (1.0 - y * 0.5));
            let intensity =
                (bell * 0.9 + wing * 0.8 + wave * 0.45) * (0.75 + 0.25 * (t * 0.8 + y * PI).sin());

            let bit = if (c as u64 + r as u64 * 3 + tick / 2).is_multiple_of(2) {
                '0'
            } else {
                '1'
            };

            if intensity > 0.98 {
                line.push_str("\x1b[97m");
                line.push(bit);
            } else if intensity > 0.68 {
                line.push_str("\x1b[37m");
                line.push(bit);
            } else if intensity > 0.40 {
                line.push_str("\x1b[90m");
                line.push(bit);
            } else {
                line.push(' ');
            }
        }

        if r == 0 {
            line.push_str(&format!("  \x1b[97m[{active_label}]\x1b[0m"));
        } else if r == 1 {
            line.push_str(&format!(
                "  \x1b[90mPROTUBE 01 · {:>5.1}%\x1b[0m",
                progress_pct
            ));
        } else {
            line.push_str("\x1b[0m");
        }
        out.push(line);
    }

    out
}

pub fn format_bytes_human(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut val = bytes as f64;
    let mut idx = 0usize;
    while val >= 1024.0 && idx < UNITS.len() - 1 {
        val /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{bytes} B")
    } else if idx >= 3 {
        format!("{val:.2} {}", UNITS[idx])
    } else {
        format!("{val:.1} {}", UNITS[idx])
    }
}

pub fn format_elapsed(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}
