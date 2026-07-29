mod db;

use std::net::SocketAddr;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Initialise tracing/logging with the configured log level.
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    // Load configuration.
    let config = mariner_core::config::Config::load(None)
        .map_err(|e| format!("failed to load configuration: {e}"))?;

    // Initialise the database and apply pending migrations.
    let pool = db::init_pool(&config.database.path)
        .await
        .map_err(|e| format!("failed to initialise database: {e}"))?;

    tracing::info!(path = %config.database.path.display(), "database ready");

    // Build the API state and start the HTTP server.
    let addr = SocketAddr::new(config.server.bind_address, config.server.port);
    let state = api::AppState { db: pool };

    tracing::info!(%addr, "starting HTTP server");

    api::serve(state, addr).await?;

    Ok(())
}
