use agentguac_core::agent::runner::AGENT_RUNNER;
use agentguac_core::guac::session_manager::SESSION_MANAGER;
use agentguac_core::server::start_server;
use std::path::PathBuf;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let mut host = std::env::var("HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
    let mut port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(4680);
    let mut web_dist: Option<PathBuf> = std::env::var("VERSYXDESK_WEB_DIST")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            std::env::var("AGENTGUAC_WEB_DIST")
                .ok()
                .filter(|s| !s.trim().is_empty())
        })
        .map(PathBuf::from);

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--host" => {
                if let Some(v) = args.next() {
                    host = v;
                }
            }
            "--port" => {
                if let Some(v) = args.next()
                    && let Ok(p) = v.parse()
                {
                    port = p;
                }
            }
            "--web-dist" => {
                if let Some(v) = args.next() {
                    web_dist = Some(PathBuf::from(v));
                }
            }
            _ => {}
        }
    }

    let handle = start_server(&host, port, web_dist).await?;
    tracing::info!(
        "VersyxDesk headless server listening on http://{} (MCP: /mcp)",
        handle.local_addr
    );

    tokio::signal::ctrl_c().await?;
    tracing::info!("Shutting down VersyxDesk server and disposing active sessions...");
    AGENT_RUNNER.stop_run();
    SESSION_MANAGER.dispose_all();
    handle.shutdown();
    Ok(())
}
