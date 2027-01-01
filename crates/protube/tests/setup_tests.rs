use clap::Parser;
use protube::ascii_art::*;
use protube::setup::*;
use protube::CliArgs;
use protube_core::dependencies::*;

// ─── Setup tests ──────────────────────────────────────────────────────────────

use protube_core::dependencies::{
    build_setup_plan, platform_from_parts, Dependency, DependencyState,
};

fn ready_dep(name: &str, ver: &str) -> Dependency {
    Dependency {
        name: name.into(),
        ready: true,
        state: DependencyState::Installed,
        required: true,
        minimum_version: ver.into(),
        installed_version: Some(ver.into()),
        executable_path: Some(format!("/usr/bin/{name}")),
        detail: format!("{name} {ver}"),
        feature: "test".into(),
    }
}

#[test]
fn doctor_summary_distinguishes_all_ready_from_missing_repair_prompt() {
    let plat = platform_from_parts("linux", "x86_64", Some("ID=arch\n"), |c| c == "pacman");
    let all_ok = vec![
        ready_dep("yt-dlp", "2025.12.01"),
        ready_dep("ffmpeg", "7.1"),
        ready_dep("ffprobe", "7.1"),
        ready_dep("deno", "2.3.5"),
        ready_dep("yt-dlp-ejs", "0.3.2"),
        ready_dep("gallery-dl", "1.32.22"),
    ];
    let plan_ok = build_setup_plan(&plat, &all_ok, false);
    let ok_report = DependencyReport {
        platform: plat.clone(),
        dependencies: all_ok.clone(),
        all_ready: true,
        setup_plan: plan_ok,
        setup_lock_active: false,
        fingerprint: String::new(),
    };
    let ok_txt = format_doctor_summary(&ok_report);
    assert!(ok_txt.contains("All required runtime dependencies are installed and compatible."));
    assert!(!ok_txt.contains("repair missing"));

    let mut with_missing = all_ok;
    with_missing[3] = Dependency {
        name: "deno".into(),
        ready: false,
        state: DependencyState::Missing,
        required: true,
        minimum_version: "2.3.0".into(),
        installed_version: None,
        executable_path: None,
        detail: "Not found on PATH.".into(),
        feature: "YouTube JavaScript".into(),
    };
    let plan_bad = build_setup_plan(&plat, &with_missing, false);
    let bad_report = DependencyReport {
        platform: plat,
        dependencies: with_missing,
        all_ready: false,
        setup_plan: plan_bad,
        setup_lock_active: false,
        fingerprint: "deno:Missing".into(),
    };
    let bad_txt = format_doctor_summary(&bad_report);
    assert!(bad_txt.contains("[MISSING] deno"));
    assert!(bad_txt.contains("protube setup"));
    assert!(!bad_txt.contains("All required runtime dependencies are installed and compatible."));
}

#[test]
fn startup_setup_prompt_respects_skip_until_version_upgrade() {
    // Skipped on 0.1.4 -> stays silent on 0.1.4
    let skip = make_setup_skip_key("0.1.4", "deno:Missing");
    assert!(!should_prompt_startup_setup(
        false,
        "0.1.4",
        Some("0.1.4"),
        Some(&skip),
        "deno:Missing"
    ));
    // Updated from 0.1.3 -> 0.1.5 prompts immediately for newly required deno!
    assert!(should_prompt_startup_setup(
        false,
        "0.1.5",
        Some("0.1.3"),
        Some(&skip),
        "deno:Missing"
    ));
    // If all ready, never prompts
    assert!(!should_prompt_startup_setup(
        true,
        "0.1.5",
        Some("0.1.3"),
        None,
        ""
    ));
}

// ─── ASCII art tests ──────────────────────────────────────────────────────────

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
        BannerTheme::WinterSnow,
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

// ─── CLI arg tests ────────────────────────────────────────────────────────────

use protube::ports::{parse_port_spec, preprocess_cli_args, PortSpec};

#[test]
fn test_cli_dynamic_port_matrix_preserves_other_commands() {
    let base = CliArgs::try_parse_from(preprocess_cli_args(["protube"]).unwrap()).unwrap();
    assert!(base.port.is_none());
    assert!(!base.doctor);

    for flag in ["--5050", "--5173", "--8080", "--9000"] {
        let parsed =
            CliArgs::try_parse_from(preprocess_cli_args(["protube", flag]).unwrap()).unwrap();
        let exp: u16 = flag.trim_start_matches('-').parse().unwrap();
        assert_eq!(
            parse_port_spec(parsed.port.as_deref().unwrap()).unwrap(),
            PortSpec::Fixed(exp)
        );
    }

    let explicit =
        CliArgs::try_parse_from(preprocess_cli_args(["protube", "--port", "5173"]).unwrap())
            .unwrap();
    assert_eq!(
        parse_port_spec(explicit.port.as_deref().unwrap()).unwrap(),
        PortSpec::Fixed(5173)
    );

    let auto_p =
        CliArgs::try_parse_from(preprocess_cli_args(["protube", "--port", "auto"]).unwrap())
            .unwrap();
    assert_eq!(
        parse_port_spec(auto_p.port.as_deref().unwrap()).unwrap(),
        PortSpec::Auto
    );

    let doc =
        CliArgs::try_parse_from(preprocess_cli_args(["protube", "--doctor", "--json"]).unwrap())
            .unwrap();
    assert!(doc.doctor && doc.json && doc.port.is_none());

    let setup_auto =
        CliArgs::try_parse_from(preprocess_cli_args(["protube", "--setup", "--auto"]).unwrap())
            .unwrap();
    assert!(setup_auto.setup && setup_auto.auto && setup_auto.port.is_none());

    let upd = CliArgs::try_parse_from(preprocess_cli_args(["protube", "--check-update"]).unwrap())
        .unwrap();
    assert!(upd.check_update && upd.port.is_none());
}
