mod ascii_art;
mod cli;
mod web;

use clap::Parser;
use mediahub_core::MediaHub;
use tracing_subscriber::EnvFilter;

#[derive(Parser, Debug)]
#[command(
    name = "ytDownloader",
    version,
    about = "Local YouTube, Playlist, YT Music, Instagram & X Downloader (Terminal + Local Website)"
)]
struct CliArgs {
    /// Start the local website UI on this port (e.g. --port 5050)
    #[arg(short, long)]
    port: Option<u16>,

    /// Expose the website on your local Wi-Fi/LAN IP so your phone can control/download too
    #[arg(long, default_value_t = false)]
    lan: bool,

    /// Optional PIN required when accessing the website (recommended with --lan)
    #[arg(long)]
    pin: Option<String>,

    /// Do not auto-open the browser when --port is specified
    #[arg(long, default_value_t = false)]
    no_open: bool,

    /// Optional URL or search query to process directly in terminal mode
    input: Option<String>,

    /// Treat a URL with ?list= as a full playlist in terminal mode
    #[arg(long, default_value_t = false)]
    playlist: bool,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn")),
        )
        .init();

    let args = CliArgs::parse();
    let hub = MediaHub::init()?;

    if let Some(port) = args.port {
        web::run_server(hub, port, args.lan, args.pin, !args.no_open).await?;
    } else {
        cli::run_interactive(hub, args.input, args.playlist).await?;
    }

    Ok(())
}
