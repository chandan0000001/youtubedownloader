#[tokio::main]
async fn main() -> anyhow::Result<()> {
    protube::run_from_cli().await
}
