pub mod cli;
pub mod lifecycle;
pub mod server;
pub mod setup;
pub mod updater;
pub mod web;

pub use server::{auth, ports, tls};
pub use setup::ascii_art;
pub use web::range;

use std::path::PathBuf;

use clap::Parser;
use ports::parse_port_spec;
use protube_core::ProTubeEngine;
use tracing_subscriber::EnvFilter;
use web::ServerOptions;

#[derive(Parser, Debug)]
#[command(
    name = "protube",
    version,
    about = "ProTube — Secure Local & LAN YouTube, Playlist, YT Music, Instagram & X Downloader (Terminal + Browser/Mobile)"
)]
#[doc(hidden)]
pub struct CliArgs {
    /// Install this executable into the managed per-user application location
    #[arg(long, conflicts_with_all=["uninstall", "install_info", "doctor", "update", "check_update", "setup", "port"])]
    install: bool,
    /// Show installation detection and validated ownership metadata
    #[arg(long, conflicts_with_all=["install", "uninstall"])]
    install_info: bool,
    /// Remove only verified ProTube-owned installation resources
    #[arg(long, conflicts_with_all=["install", "install_info", "update", "doctor", "setup", "port"])]
    uninstall: bool,
    /// Also purge explicitly listed managed application data (never media)
    #[arg(long, requires = "uninstall")]
    purge: bool,
    /// List uninstall targets without changing files
    #[arg(long, requires = "uninstall")]
    dry_run: bool,
    /// Create a per-user Start Menu shortcut (Windows only)
    #[arg(long, requires = "install")]
    start_menu: bool,
    #[arg(long, hide = true, requires = "install")]
    install_method: Option<String>,
    #[arg(long, hide = true)]
    lifecycle_helper: Option<String>,

    /// Start the local website UI on a port or `auto` (e.g. --port 5050, --5050, --port auto)
    #[arg(short, long, value_name = "PORT|auto")]
    #[doc(hidden)]
    pub port: Option<String>,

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
    #[doc(hidden)]
    pub check_update: bool,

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
    #[doc(hidden)]
    pub doctor: bool,

    /// Output dependency diagnostics as JSON
    #[arg(long, requires = "doctor")]
    #[doc(hidden)]
    pub json: bool,

    /// Launch interactive dependency Installation & Repair Assistant (or pass `protube setup`)
    #[arg(long, default_value_t = false)]
    #[doc(hidden)]
    pub setup: bool,

    /// Automatically install missing runtime dependencies during `protube setup`
    #[arg(long, default_value_t = false)]
    #[doc(hidden)]
    pub auto: bool,
}

pub async fn run_from_cli() -> anyhow::Result<()> {
    let preprocessed = ports::preprocess_cli_args(std::env::args())?;
    let args = match CliArgs::try_parse_from(preprocessed) {
        Ok(args) => args,
        Err(err) => err.exit(),
    };

    lifecycle::initialize_executable()?;
    #[cfg(windows)]
    if let Some(token) = args.lifecycle_helper.as_deref() {
        return lifecycle::run_helper(token).await;
    }
    #[cfg(not(windows))]
    if args.lifecycle_helper.is_some() {
        anyhow::bail!("Windows lifecycle helper is unavailable on this platform")
    }
    if args.install || args.install_info || args.uninstall {
        let method = match args.install_method.as_deref() {
            None => None,
            Some("shell_script") => Some(lifecycle::InstallMethod::ShellScript),
            Some("power_shell_script") => Some(lifecycle::InstallMethod::PowerShellScript),
            Some("developer_source") => Some(lifecycle::InstallMethod::DeveloperSource),
            Some(_) => anyhow::bail!("Unknown installation method"),
        };
        let outcome = lifecycle::run_cli(
            args.install,
            args.install_info,
            args.purge,
            args.dry_run,
            method,
            if args.auto {
                setup::SetupMode::Auto
            } else if args.manual {
                setup::SetupMode::Manual
            } else {
                setup::SetupMode::Interactive
            },
            args.start_menu,
        )
        .await?;
        if !args.install_info {
            println!("{}", serde_json::to_string(&outcome)?);
        }
        return Ok(());
    }
    let port_spec = args.port.as_deref().map(parse_port_spec).transpose()?;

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
        updater::run_update_cli(
            args.from_source || args.manual,
            args.init_git,
            args.check_update,
        )
        .await?;
        if lifecycle::restart_requested() {
            lifecycle::launch_restart().await?;
        }
        return Ok(());
    }

    // Only write tracing logs to the console in web-server mode or when RUST_LOG is explicitly set,
    // so terminal progress bars (indicatif on stderr) are never corrupted by interleaved log lines.
    if port_spec.is_some() || std::env::var_os("RUST_LOG").is_some() {
        tracing_subscriber::fmt()
            .with_writer(std::io::stderr)
            .with_env_filter(
                EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn")),
            )
            .init();
    }

    let runtime_guard = lifecycle::runtime_guard()?;
    let engine = ProTubeEngine::init()?;

    if let Some(port) = port_spec {
        let insecure_env = std::env::var("PROTUBE_INSECURE_HTTP")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        web::run_server(
            engine.clone(),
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
        cli::run_interactive(engine.clone(), args.input, args.playlist, args.settings).await?;
    }

    engine.trigger_shutdown();
    drop(engine);
    drop(runtime_guard);
    if lifecycle::restart_requested() {
        lifecycle::launch_restart().await?;
    }
    Ok(())
}
