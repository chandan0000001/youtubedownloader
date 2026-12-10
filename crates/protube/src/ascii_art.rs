use dialoguer::console::{style, Term};
use protube_core::models::AppSettings;

const WORDMARK: [&str; 4] = [
    "██▀▀▄ ██▀▀▄ ▄█▀▀▄ ▀▀██▀ ██  █ ██▀▀▄ ██▀▀▀",
    "██▄▄▀ ██▄▄▀ ██  █   ██  ██  █ ██▄▄▀ ██▄▄ ",
    "██    ██▀▄  ██  █   ██  ██  █ ██  █ ██   ",
    "▀▀    ▀▀  ▀  ▀▀▀    ▀▀   ▀▀▀  ▀▀▀▀  ▀▀▀▀▀",
];
const STUDIO_CAT: [&str; 4] = [
    r"   /\_/\     ♪",
    r"  ( o.o )  )) ",
    r"  /|___|\     ",
    r" [ (o)=(o) ]  ",
];

pub fn print_studio_header(mode: &str) {
    let width = Term::stdout().size().1 as usize;
    println!();
    if width >= 62 {
        for (word, cat) in WORDMARK.iter().zip(STUDIO_CAT) {
            println!(
                "  {}    {}",
                style(word).color256(183),
                style(cat).color256(216)
            );
        }
    } else {
        println!(
            "  {}   {}",
            style("ProTube").color256(183).bold(),
            style(r"=^..^=").color256(216)
        );
        println!("  {}\n", style(mode).color256(183));
        return;
    }
    println!(
        "  {}  {}\n",
        style("ProTube").bold(),
        style(mode).color256(183)
    );
}

pub fn print_protube_banner(settings: &AppSettings) {
    print_studio_header("Download studio");
    println!("  YouTube & Music  /  Instagram  /  X");
    println!(
        "  {}  {}",
        style("Save to").color256(183),
        settings.output_dir
    );
    let layout = if settings.organize_by_platform {
        "platform folders"
    } else {
        "one folder"
    };
    println!(
        "  {}  {} MP4 · {} {}k · {} slots",
        style("Formats").color256(183),
        settings.default_video_quality,
        settings.default_audio_format.to_uppercase(),
        settings.default_audio_bitrate,
        settings.max_concurrent_jobs
    );
    println!(
        "  {}  {} · cookies {}",
        style("Storage").color256(183),
        layout,
        settings.cookie_source
    );
    println!(
        "  {}  protube --port 5050\n",
        style("Browser").color256(183)
    );
    println!(
        "  {} Settings   {} History   {} Quit",
        style("[s]").color256(216).bold(),
        style("[h]").color256(216).bold(),
        style("[q]").color256(216).bold()
    );
}

pub fn print_info_card(badge: &str, lines: &[(&str, String)]) {
    println!(
        "  {} {}",
        style("▌").color256(216),
        style(badge).color256(183).bold()
    );
    for (label, value) in lines {
        println!(
            "    {}  {value}",
            style(format!("{label:<11}")).color256(183)
        );
    }
    println!();
}

pub const TAPE_FRAMES: [&str; 4] = [
    r"[ (|)═══(|) ]",
    r"[ (/)═══(/) ]",
    r"[ (─)═══(─) ]",
    r"[ (\)═══(\) ]",
];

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
