pub mod ascii_art;
pub mod auth;
pub mod cli;
pub mod range;
pub mod setup;
pub mod tls;
pub mod updater;
pub mod web;

use std::path::PathBuf;

use clap::Parser;
use protube_core::ProTubeEngine;
use tracing_subscriber::EnvFilter;
use web::ServerOptions;

#[derive(Parser, Debug)]
#[command(
    name = "protube",
    version,
    about = "ProTube — Secure Local & LAN YouTube, Playlist, YT Music, Instagram & X Downloader (Terminal + Browser/Mobile)"
)]
struct CliArgs {
    /// Start the local website UI on this port (e.g. --port 5050)
    #[arg(short, long)]
    port: Option<u16>,

    /// Expose the website on your local Wi-Fi/LAN IP (enables mandatory pairing auth and HTTPS by default)
    #[arg(long, default_value_t = false)]
    lan: bool,

    /// Optional pairing code override (otherwise a random 8-char code is generated)
    #[arg(long = "pairing-code", alias = "pin")]
    pairing_code: Option<String>,

    /// Explicit opt-in to run LAN mode over plain HTTP instead of HTTPS (insecure on shared Wi-Fi)
    #[arg(long, default_value_t = false)]
    allow_insecure_http: bool,

    /// Custom TLS certificate PEM path for HTTPS mode
    #[arg(long)]
    tls_cert: Option<PathBuf>,

    /// Custom TLS private key PEM path for HTTPS mode
    #[arg(long)]
    tls_key: Option<PathBuf>,

    /// Allow remote LAN clients to change host output directory / cookie paths
    #[arg(long, default_value_t = false)]
    allow_remote_settings: bool,

    /// Do not auto-open the browser when --port is specified
    #[arg(long, default_value_t = false)]
    no_open: bool,

    /// Optional supported platform URL to process directly in terminal mode
    input: Option<String>,

    /// Treat a URL with ?list= as a full playlist in terminal mode
    #[arg(long, default_value_t = false)]
    playlist: bool,

    /// Open interactive terminal settings menu directly
    #[arg(long, default_value_t = false)]
    settings: bool,

    /// Check GitHub and install the latest ProTube update (or pass `protube update`)
    #[arg(long, default_value_t = false)]
    update: bool,

    /// Only check whether an update is available without installing
    #[arg(long, default_value_t = false)]
    check_update: bool,

    /// Pull git source and rebuild instead of downloading a prebuilt GitHub Release binary
    #[arg(long, default_value_t = false)]
    from_source: bool,

    /// Initialize a git repo checkout from GitHub (`git init` + `fetch main`) during `protube update`
    #[arg(long, default_value_t = false)]
    init_git: bool,

    /// Build from source during manual `protube update`
    #[arg(long, default_value_t = false)]
    manual: bool,

    /// Print application version, embedded build commit SHA, and platform release target
    #[arg(long, default_value_t = false)]
    build_info: bool,

    /// Diagnose local runtime dependencies without network access
    #[arg(long)]
    doctor: bool,

    /// Output dependency diagnostics as JSON
    #[arg(long, requires = "doctor")]
    json: bool,

    /// Launch interactive dependency Installation & Repair Assistant (or pass `protube setup`)
    #[arg(long, default_value_t = false)]
    setup: bool,

    /// Automatically install missing runtime dependencies during `protube setup`
    #[arg(long, default_value_t = false)]
    auto: bool,
}

pub async fn run_from_cli() -> anyhow::Result<()> {
    let args = CliArgs::parse();

    if args.doctor
        || args
            .input
            .as_deref()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("doctor"))
    {
        return setup::run_doctor_cli(args.json).await;
    }

    if args.setup
        || args
            .input
            .as_deref()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("setup"))
    {
        let mode = if args.auto {
            setup::SetupMode::Auto
        } else if args.manual {
            setup::SetupMode::Manual
        } else {
            setup::SetupMode::Interactive
        };
        let outcome = setup::run_setup_cli(mode, true).await?;
        if matches!(outcome, setup::SetupOutcome::Incomplete) {
            std::process::exit(1);
        }
        return Ok(());
    }
    if args.build_info {
        println!(
            "ProTube v{} ({})",
            updater::CURRENT_VERSION,
            updater::current_git_sha()
        );
        println!("Platform asset: {}", updater::release_asset_name());
        println!("Repository:     https://github.com/{}", updater::REPO_SLUG);
        return Ok(());
    }

    if args.update
        || args.check_update
        || args.manual
        || args
            .input
            .as_deref()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("update"))
    {
        return updater::run_update_cli(
            args.from_source || args.manual,
            args.init_git,
            args.check_update,
        )
        .await;
    }

    // Only write tracing logs to the console in web-server mode or when RUST_LOG is explicitly set,
    // so terminal progress bars (indicatif on stderr) are never corrupted by interleaved log lines.
    if args.port.is_some() || std::env::var_os("RUST_LOG").is_some() {
        tracing_subscriber::fmt()
            .with_writer(std::io::stderr)
            .with_env_filter(
                EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn")),
            )
            .init();
    }

    let engine = ProTubeEngine::init()?;

    if let Some(port) = args.port {
        let insecure_env = std::env::var("PROTUBE_INSECURE_HTTP")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        web::run_server(
            engine,
            ServerOptions {
                port,
                lan_mode: args.lan,
                pairing_code: args.pairing_code,
                auto_open: !args.no_open,
                allow_insecure_http: args.allow_insecure_http || insecure_env,
                tls_cert: args.tls_cert,
                tls_key: args.tls_key,
                allow_remote_settings: args.allow_remote_settings,
            },
        )
        .await?;
    } else {
        cli::run_interactive(engine, args.input, args.playlist, args.settings).await?;
    }

    Ok(())
}
