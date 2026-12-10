#[tokio::main]
async fn main() -> anyhow::Result<()> {
    eprintln!("Warning: `hermes` is deprecated and has been renamed to `protube`. Please switch to `protube`.");
    protube::run_from_cli().await
}
