//! CLMM Liquidity Provider API Server.
//!
//! This binary starts the REST API server with WebSocket support.

use anyhow::{Context, Result};
use clmm_lp_api::server::{ApiServer, ServerConfig, shutdown_signal};
use tracing::info;

#[tokio::main]
async fn main() -> Result<()> {
    // Load .env, if present, before anything reads the environment
    dotenv::dotenv().ok();

    // Initialize logging
    tracing_subscriber::fmt::init();

    info!("Starting CLMM Liquidity Provider API Server");

    let config = ServerConfig::from_env().context("Invalid server configuration")?;

    info!(
        host = %config.host,
        port = config.port,
        dry_run = config.api_config.dry_run,
        "Server configuration loaded"
    );

    // Create and run server
    let server = ApiServer::new(config)?;
    server.run_with_shutdown(shutdown_signal()).await?;

    Ok(())
}
