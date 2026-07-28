mod db;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("Mariner starting...");

    // Load configuration.
    let config = mariner_core::config::Config::load(None)
        .map_err(|e| format!("failed to load configuration: {e}"))?;

    // Initialize the database and apply pending migrations.
    let pool = db::init_pool(&config.database.path)
        .await
        .map_err(|e| format!("failed to initialise database: {e}"))?;

    println!("Database ready at: {}", config.database.path.display());

    // Drop the pool before exiting so that WAL checkpoint runs cleanly.
    drop(pool);

    Ok(())
}
