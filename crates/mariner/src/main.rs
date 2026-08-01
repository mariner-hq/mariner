mod db;

use std::net::SocketAddr;
use std::sync::Arc;

use mariner_core::events::EventBus;
use mariner_core::services::EnrichmentService;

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
    let mut state = api::AppState::new(pool.clone());

    // Wire the enrichment service if at least one provider is configured.
    // Providers are optional — a server without any API keys can still serve
    // already-enriched metadata; it just can't enrich new items.
    if let Some(enrichment) = build_enrichment_service(pool, &config, &state.events) {
        state = state.with_enrichment(enrichment);
        tracing::info!("enrichment service configured");
    } else {
        tracing::info!("no metadata providers configured — enrichment disabled");
    }

    tracing::info!(%addr, "starting HTTP server");

    api::serve(state, addr).await?;

    Ok(())
}

/// Build the enrichment service from the given config. MusicBrainz is always
/// available (no API key needed). TMDb and TVDb are optional — libraries of
/// those types will fail enrichment gracefully if their provider is missing.
fn build_enrichment_service(
    pool: sqlx::SqlitePool,
    config: &mariner_core::config::Config,
    events: &EventBus,
) -> Option<EnrichmentService> {
    use mariner_core::metadata::{
        MetadataProvider, MusicBrainzProvider, TmdbProvider, TvdbProvider,
    };

    // TMDb provider (movies + TV fallback).
    let tmdb: Arc<dyn MetadataProvider> = match &config.tmdb_access_token {
        Some(token) => match TmdbProvider::new(token.clone()) {
            Ok(p) => {
                tracing::info!("TMDb provider configured");
                Arc::new(p)
            }
            Err(e) => {
                tracing::warn!("TMDb provider init failed: {e}");
                return None;
            }
        },
        None => {
            tracing::info!("no TMDb access token — movie/TV enrichment disabled");
            Arc::new(NotFoundProvider)
        }
    };

    // TVDb provider (TV primary).
    let tvdb: Arc<dyn MetadataProvider> = match &config.tvdb_api_key {
        Some(key) => match TvdbProvider::new(key.clone()) {
            Ok(p) => {
                tracing::info!("TVDb provider configured");
                Arc::new(p)
            }
            Err(e) => {
                tracing::warn!("TVDb provider init failed: {e}");
                return None;
            }
        },
        None => {
            tracing::info!("no TVDb API key — TV enrichment will fall back to TMDb");
            Arc::new(NotFoundProvider)
        }
    };

    // MusicBrainz (always available, no API key required).
    let musicbrainz: Arc<dyn MetadataProvider> = match MusicBrainzProvider::new() {
        Ok(p) => {
            tracing::info!("MusicBrainz provider configured");
            Arc::new(p)
        }
        Err(e) => {
            tracing::warn!("MusicBrainz provider init failed: {e}");
            return None;
        }
    };

    Some(EnrichmentService::new(
        pool,
        tmdb.clone(), // movie
        tvdb,         // TV primary
        tmdb,         // TV fallback (same TMDb instance)
        musicbrainz,  // music
        events.clone(),
    ))
}

/// A metadata provider that always returns NotFound — used as a placeholder
/// when a provider is not configured.
struct NotFoundProvider;

#[async_trait::async_trait]
impl mariner_core::metadata::MetadataProvider for NotFoundProvider {
    async fn search(
        &self,
        _query: &str,
        _media_type: &mariner_core::models::LibraryType,
    ) -> Result<
        Vec<mariner_core::metadata::ProviderSearchResult>,
        mariner_core::metadata::ProviderError,
    > {
        Err(mariner_core::metadata::ProviderError::NotFound(
            "provider not configured".into(),
        ))
    }

    async fn fetch_details(
        &self,
        _provider_id: &str,
    ) -> Result<mariner_core::metadata::ProviderMetadata, mariner_core::metadata::ProviderError>
    {
        Err(mariner_core::metadata::ProviderError::NotFound(
            "provider not configured".into(),
        ))
    }
}
