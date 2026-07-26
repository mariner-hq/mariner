mod db;

#[tokio::main]
async fn main() {
    println!("Mariner starting...");

    // Load configuration.
    let config = mariner_core::config::Config::load(None).expect("configuration should load");

    // Initialize the database and apply pending migrations.
    let _pool = db::init_pool(&config.database.path)
        .await
        .expect("database should initialise");

    println!("Database ready at: {}", config.database.path.display());
}
