use std::fmt::Write as _;
use std::io::IsTerminal;

use dialoguer::console::{style, Term};
use protube_core::models::AppSettings;

pub const WORDMARK: [&str; 4] = [
    "██▀▀▄ ██▀▀▄ ▄█▀▀▄ ▀▀██▀ ██  █ ██▀▀▄ ██▀▀▀",
    "██▄▄▀ ██▄▄▀ ██  █   ██  ██  █ ██▄▄▀ ██▄▄ ",
    "██    ██▀▄  ██  █   ██  ██  █ ██  █ ██   ",
    "▀▀    ▀▀  ▀  ▀▀▀    ▀▀   ▀▀▀  ▀▀▀▀  ▀▀▀▀▀",
];

pub const STUDIO_CAT: [&str; 4] = [
    r"   /\_/\     ♪",
    r"  ( o.o )  )) ",
    r"  /|___|\     ",
    r" [ (o)=(o) ]  ",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BannerTheme {
    RgbFade,
    Aurora,
    ClassicPurple,
    Monochrome,
}

impl BannerTheme {
    pub fn from_setting(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "aurora" => Self::Aurora,
            "classic_purple" | "classic" | "purple" => Self::ClassicPurple,
            "monochrome" | "mono" | "plain" => Self::Monochrome,
            _ => Self::RgbFade,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::RgbFade => "rgb_fade",
            Self::Aurora => "aurora",
            Self::ClassicPurple => "classic_purple",
            Self::Monochrome => "monochrome",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::RgbFade => "RGB Fade",
            Self::Aurora => "Aurora",
            Self::ClassicPurple => "Classic Purple",
            Self::Monochrome => "Monochrome",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorCapability {
    TrueColor,
    Ansi256,
    Plain,
}

const RGB_FADE_STOPS: [(u8, u8, u8); 7] = [
    (255, 118, 138), // Coral pink
    (255, 168, 122), // Peach
    (255, 224, 140), // Pastel yellow
    (134, 239, 172), // Mint green
    (94, 234, 212),  // Cyan
    (125, 211, 252), // Sky blue
    (192, 132, 252), // Violet
];

const AURORA_STOPS: [(u8, u8, u8); 5] = [
    (74, 222, 128),  // Spring emerald
    (45, 212, 191),  // Glacial teal
    (56, 189, 248),  // Sky cyan
    (129, 140, 248), // Northern indigo
    (192, 132, 252), // Violet
];

pub fn detect_color_capability() -> ColorCapability {
    let is_tty = std::io::stdout().is_terminal();
    let no_color = std::env::var("NO_COLOR").ok();
    let clicolor = std::env::var("CLICOLOR").ok();
    let colorterm = std::env::var("COLORTERM").ok();
    let term = std::env::var("TERM").ok();
    let term_program = std::env::var("TERM_PROGRAM").ok();
    let wt_session = std::env::var_os("WT_SESSION").is_some();

    detect_color_capability_from(
        is_tty,
        no_color.as_deref(),
        clicolor.as_deref(),
        colorterm.as_deref(),
        term.as_deref(),
        term_program.as_deref(),
        wt_session,
    )
}

pub fn detect_color_capability_from(
    is_tty: bool,
    no_color: Option<&str>,
    clicolor: Option<&str>,
    colorterm: Option<&str>,
    term: Option<&str>,
    term_program: Option<&str>,
    wt_session: bool,
) -> ColorCapability {
    if !is_tty {
        return ColorCapability::Plain;
    }
    if no_color.is_some_and(|v| !v.is_empty()) {
        return ColorCapability::Plain;
    }
    if clicolor.is_some_and(|v| v.trim() == "0") {
        return ColorCapability::Plain;
    }
    let term_lower = term.unwrap_or("").trim().to_ascii_lowercase();
    if term_lower == "dumb" {
        return ColorCapability::Plain;
    }

    let ct_lower = colorterm.unwrap_or("").trim().to_ascii_lowercase();
    if ct_lower.contains("truecolor") || ct_lower.contains("24bit") {
        return ColorCapability::TrueColor;
    }
    if wt_session {
        return ColorCapability::TrueColor;
    }
    if let Some(tp) = term_program {
        let tp_lower = tp.trim().to_ascii_lowercase();
        if [
            "wezterm",
            "iterm.app",
            "vscode",
            "alacritty",
            "ghostty",
            "kitty",
        ]
        .iter()
        .any(|p| tp_lower.contains(p))
        {
            return ColorCapability::TrueColor;
        }
    }
    if [
        "truecolor",
        "24bit",
        "kitty",
        "wezterm",
        "alacritty",
        "ghostty",
    ]
    .iter()
    .any(|t| term_lower.contains(t))
    {
        return ColorCapability::TrueColor;
    }

    ColorCapability::Ansi256
}

fn interpolate_stops(stops: &[(u8, u8, u8)], t: f64) -> (u8, u8, u8) {
    if stops.len() == 1 {
        return stops[0];
    }
    let clamped = t.clamp(0.0, 1.0);
    let scaled = clamped * (stops.len() - 1) as f64;
    let idx = (scaled.floor() as usize).min(stops.len() - 2);
    let local_t = scaled - idx as f64;
    let (r0, g0, b0) = stops[idx];
    let (r1, g1, b1) = stops[idx + 1];
    let lerp = |a: u8, b: u8| -> u8 { (a as f64 + (b as f64 - a as f64) * local_t).round() as u8 };
    (lerp(r0, r1), lerp(g0, g1), lerp(b0, b1))
}

pub fn theme_rgb_at(theme: BannerTheme, t: f64) -> Option<(u8, u8, u8)> {
    match theme {
        BannerTheme::RgbFade => Some(interpolate_stops(&RGB_FADE_STOPS, t)),
        BannerTheme::Aurora => Some(interpolate_stops(&AURORA_STOPS, t)),
        BannerTheme::ClassicPurple => Some((215, 175, 255)),
        BannerTheme::Monochrome => None,
    }
}

pub fn rgb_to_ansi256(r: u8, g: u8, b: u8) -> u8 {
    let to_cube = |c: u8| -> u8 { ((c as u16 * 5 + 127) / 255) as u8 };
    16 + 36 * to_cube(r) + 6 * to_cube(g) + to_cube(b)
}

fn format_fg_prefix(rgb: (u8, u8, u8), cap: ColorCapability) -> String {
    match cap {
        ColorCapability::TrueColor => format!("\x1b[38;2;{};{};{}m", rgb.0, rgb.1, rgb.2),
        ColorCapability::Ansi256 => format!("\x1b[38;5;{}m", rgb_to_ansi256(rgb.0, rgb.1, rgb.2)),
        ColorCapability::Plain => String::new(),
    }
}

pub fn render_gradient_text(
    text: &str,
    total_cols: usize,
    theme: BannerTheme,
    cap: ColorCapability,
) -> String {
    if cap == ColorCapability::Plain || theme == BannerTheme::Monochrome {
        return text.to_string();
    }
    if theme == BannerTheme::ClassicPurple {
        if cap == ColorCapability::Ansi256 {
            return format!("\x1b[38;5;183m{text}\x1b[0m");
        }
        return format!("\x1b[38;2;215;175;255m{text}\x1b[0m");
    }

    let denom = total_cols.max(2) - 1;
    let mut out = String::with_capacity(text.len() * 16);
    let mut styled_any = false;
    let mut last_prefix = String::new();

    for (col, ch) in text.chars().enumerate() {
        if ch == ' ' {
            if styled_any {
                out.push_str("\x1b[0m");
                styled_any = false;
                last_prefix.clear();
            }
            out.push(' ');
            continue;
        }
        let t = (col as f64 / denom as f64).clamp(0.0, 1.0);
        if let Some(rgb) = theme_rgb_at(theme, t) {
            let prefix = format_fg_prefix(rgb, cap);
            if prefix != last_prefix {
                out.push_str(&prefix);
                last_prefix = prefix;
            }
            out.push(ch);
            styled_any = true;
        } else {
            out.push(ch);
        }
    }

    if styled_any {
        out.push_str("\x1b[0m");
    }
    out
}

pub fn render_studio_cat_line(line: &str, theme: BannerTheme, cap: ColorCapability) -> String {
    if cap == ColorCapability::Plain || theme == BannerTheme::Monochrome {
        return line.to_string();
    }
    match cap {
        ColorCapability::TrueColor => match theme {
            BannerTheme::Aurora => format!("\x1b[38;2;148;210;255m{line}\x1b[0m"),
            BannerTheme::ClassicPurple => format!("\x1b[38;5;216m{line}\x1b[0m"),
            BannerTheme::RgbFade => format!("\x1b[38;2;255;194;158m{line}\x1b[0m"),
            BannerTheme::Monochrome => line.to_string(),
        },
        ColorCapability::Ansi256 => match theme {
            BannerTheme::Aurora => format!("\x1b[38;5;153m{line}\x1b[0m"),
            _ => format!("\x1b[38;5;216m{line}\x1b[0m"),
        },
        ColorCapability::Plain => line.to_string(),
    }
}

pub fn render_banner_block(
    mode: &str,
    width: usize,
    theme: BannerTheme,
    cap: ColorCapability,
) -> String {
    let mut out = String::new();
    let _ = writeln!(out);
    if width >= 62 {
        let max_cols = WORDMARK
            .iter()
            .map(|l| l.chars().count())
            .max()
            .unwrap_or(41);
        for (word, cat) in WORDMARK.iter().zip(STUDIO_CAT) {
            let styled_word = render_gradient_text(word, max_cols, theme, cap);
            let styled_cat = render_studio_cat_line(cat, theme, cap);
            let _ = writeln!(out, "  {styled_word}    {styled_cat}");
        }
        let ver = format!("ProTube v{}", env!("CARGO_PKG_VERSION"));
        if cap == ColorCapability::Plain || theme == BannerTheme::Monochrome {
            let _ = writeln!(out, "  {ver}  {mode}");
        } else {
            let styled_ver = render_gradient_text(&ver, ver.chars().count(), theme, cap);
            let _ = writeln!(out, "  {styled_ver}  {}\n", style(mode).color256(183));
        }
    } else {
        let title = format!("ProTube v{}", env!("CARGO_PKG_VERSION"));
        if cap == ColorCapability::Plain || theme == BannerTheme::Monochrome {
            let _ = writeln!(out, "  {title}   =^..^=");
            let _ = writeln!(out, "  {mode}\n");
        } else {
            let styled_title = render_gradient_text(&title, title.chars().count(), theme, cap);
            let styled_cat = render_studio_cat_line("=^..^=", theme, cap);
            let _ = writeln!(out, "  {styled_title}   {styled_cat}");
            let _ = writeln!(out, "  {}\n", style(mode).color256(183));
        }
    }
    out
}

pub fn print_studio_header(mode: &str) {
    let theme_name = std::env::var("PROTUBE_BANNER_THEME").unwrap_or_default();
    let theme = if theme_name.is_empty() {
        BannerTheme::RgbFade
    } else {
        BannerTheme::from_setting(&theme_name)
    };
    print_studio_header_with_theme(mode, theme);
}

pub fn print_studio_header_with_theme(mode: &str, theme: BannerTheme) {
    let effective_theme = match std::env::var("PROTUBE_BANNER_THEME") {
        Ok(env_val) if !env_val.trim().is_empty() => BannerTheme::from_setting(&env_val),
        _ => theme,
    };
    let cap = detect_color_capability();
    let width = Term::stdout().size().1 as usize;
    print!("{}", render_banner_block(mode, width, effective_theme, cap));
}

pub fn print_protube_banner(settings: &AppSettings) {
    let theme = BannerTheme::from_setting(&settings.banner_theme);
    print_studio_header_with_theme("Download studio", theme);
    println!("  YouTube & Music  /  Instagram  /  X");
    println!(
        "  {}  {}",
        style("Save to").color256(183),
        protube_core::paths::display_path(&settings.output_dir)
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
        "  {}  {} · cookies {} · theme {}",
        style("Storage").color256(183),
        layout,
        settings.cookie_source,
        theme.display_name()
    );
    println!(
        "  {}  protube --5050  (or --port auto)\n",
        style("Browser").color256(183)
    );
    println!(
        "  {} Settings   {} History   {} Contact   {} Quit",
        style("[s]").color256(216).bold(),
        style("[h]").color256(216).bold(),
        style("[c]").color256(216).bold(),
        style("[q]").color256(216).bold()
    );
}

pub fn supports_osc8_links_for(is_tty: bool, no_color: Option<&str>, term: Option<&str>) -> bool {
    if !is_tty || no_color.is_some() {
        return false;
    }
    !term.is_some_and(|t| t.trim().eq_ignore_ascii_case("dumb"))
}

pub fn supports_osc8_links() -> bool {
    let no_color = std::env::var("NO_COLOR").ok();
    let term = std::env::var("TERM").ok();
    supports_osc8_links_for(
        std::io::stdout().is_terminal(),
        no_color.as_deref(),
        term.as_deref(),
    )
}

pub fn format_terminal_link(url: &str, label: &str, osc8_enabled: bool) -> String {
    if osc8_enabled {
        format!("\x1b]8;;{url}\x1b\\{label}\x1b]8;;\x1b\\")
    } else {
        label.to_string()
    }
}

pub fn contact_developer_entries(osc8_enabled: bool) -> Vec<(&'static str, String)> {
    const TELEGRAM_URL: &str = "https://t.me/coder_chandan";
    vec![
        (
            "Telegram",
            format_terminal_link(TELEGRAM_URL, "@coder_chandan", osc8_enabled),
        ),
        (
            "Contact URL",
            format_terminal_link(TELEGRAM_URL, TELEGRAM_URL, osc8_enabled),
        ),
        ("App", format!("ProTube v{}", env!("CARGO_PKG_VERSION"))),
    ]
}

pub fn print_contact_developer() {
    let osc8 = supports_osc8_links();
    println!();
    print_info_card("Contact Developer", &contact_developer_entries(osc8));
}

pub fn print_info_card(badge: &str, lines: &[(&str, String)]) {
    println!(
        "  {} {}",
        style("▌").color256(216),
        style(badge).color256(183).bold()
    );
    for (label, value) in lines {
        let value = protube_core::paths::display_path(value);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn strip_ansi(s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        let mut chars = s.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\x1b' && chars.peek() == Some(&'[') {
                chars.next();
                for esc_c in chars.by_ref() {
                    if esc_c == 'm' {
                        break;
                    }
                }
            } else {
                out.push(c);
            }
        }
        out
    }

    #[test]
    fn test_rgb_gradient_preserves_wordmark_characters_and_alignment() {
        let max_cols = WORDMARK.iter().map(|l| l.chars().count()).max().unwrap();
        for theme in [
            BannerTheme::RgbFade,
            BannerTheme::Aurora,
            BannerTheme::ClassicPurple,
            BannerTheme::Monochrome,
        ] {
            for cap in [
                ColorCapability::TrueColor,
                ColorCapability::Ansi256,
                ColorCapability::Plain,
            ] {
                for line in WORDMARK {
                    let rendered = render_gradient_text(line, max_cols, theme, cap);
                    assert_eq!(strip_ansi(&rendered), line);
                }
            }
        }
    }

    #[test]
    fn test_rgb_fade_truecolor_and_256_fallback_and_no_color() {
        let max_cols = WORDMARK[0].chars().count();
        let tc = render_gradient_text(
            WORDMARK[0],
            max_cols,
            BannerTheme::RgbFade,
            ColorCapability::TrueColor,
        );
        assert!(
            tc.contains("\x1b[38;2;255;118;138m"),
            "starts with coral pink"
        );
        assert!(tc.contains("\x1b[38;2;192;132;252m"), "ends with violet");
        assert!(!tc.contains("\x1b[48;"), "must preserve native background");

        let c256 = render_gradient_text(
            WORDMARK[0],
            max_cols,
            BannerTheme::RgbFade,
            ColorCapability::Ansi256,
        );
        assert!(c256.contains("\x1b[38;5;"));
        assert!(!c256.contains("\x1b[38;2;"));

        let plain = render_gradient_text(
            WORDMARK[0],
            max_cols,
            BannerTheme::RgbFade,
            ColorCapability::Plain,
        );
        assert_eq!(plain, WORDMARK[0]);
        assert!(!plain.contains('\x1b'));
    }

    #[test]
    fn test_color_capability_respects_no_color_and_non_tty() {
        assert_eq!(
            detect_color_capability_from(
                false,
                None,
                None,
                Some("truecolor"),
                Some("xterm-256color"),
                None,
                true
            ),
            ColorCapability::Plain
        );
        assert_eq!(
            detect_color_capability_from(
                true,
                Some("1"),
                None,
                Some("truecolor"),
                Some("xterm-256color"),
                None,
                true
            ),
            ColorCapability::Plain
        );
        assert_eq!(
            detect_color_capability_from(
                true,
                None,
                None,
                Some("truecolor"),
                Some("xterm-256color"),
                None,
                false
            ),
            ColorCapability::TrueColor
        );
        assert_eq!(
            detect_color_capability_from(
                true,
                None,
                None,
                None,
                Some("xterm-256color"),
                Some("Apple_Terminal"),
                false
            ),
            ColorCapability::Ansi256
        );
        assert_eq!(
            detect_color_capability_from(true, None, None, None, Some("dumb"), None, false),
            ColorCapability::Plain
        );
    }

    #[test]
    fn test_narrow_and_wide_banner_preserve_cat_and_version() {
        let wide = render_banner_block(
            "Download studio",
            80,
            BannerTheme::RgbFade,
            ColorCapability::Plain,
        );
        assert!(wide.contains(WORDMARK[0]));
        assert!(wide.contains(STUDIO_CAT[0]));
        assert!(wide.contains(env!("CARGO_PKG_VERSION")));

        let narrow = render_banner_block(
            "Download studio",
            45,
            BannerTheme::RgbFade,
            ColorCapability::Plain,
        );
        assert!(!narrow.contains(WORDMARK[0]));
        assert!(narrow.contains("ProTube"));
        assert!(narrow.contains("=^..^="));
        assert!(narrow.contains(env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn test_contact_developer_osc8_and_plain_fallback() {
        assert!(supports_osc8_links_for(true, None, Some("xterm-256color")));
        assert!(!supports_osc8_links_for(
            false,
            None,
            Some("xterm-256color")
        ));
        assert!(!supports_osc8_links_for(
            true,
            Some("1"),
            Some("xterm-256color")
        ));
        assert!(!supports_osc8_links_for(true, None, Some("dumb")));
        assert!(supports_osc8_links_for(true, None, None));

        let interactive = contact_developer_entries(true);
        let plain = contact_developer_entries(false);

        let i_url = &interactive[1].1;
        assert!(i_url.contains("https://t.me/coder_chandan"));
        assert!(i_url.starts_with("\x1b]8;;https://t.me/coder_chandan\x1b\\"));
        assert!(i_url.ends_with("\x1b]8;;\x1b\\"));

        let p_url = &plain[1].1;
        assert_eq!(p_url, "https://t.me/coder_chandan");
        assert!(!p_url.contains('\x1b'));
        assert!(!plain[0].1.contains('\x1b'));
    }
}
