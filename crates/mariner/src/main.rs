mod db;

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

use mariner_core::config::{Config, LogFormat};
use mariner_core::events::EventBus;
use mariner_core::services::EnrichmentService;
use tracing::Subscriber;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Load configuration first — the log level/format/file come from it.
    let config = Config::load(None).map_err(|e| format!("failed to load configuration: {e}"))?;

    // Initialise tracing/logging: `RUST_LOG` (if set) wins, otherwise the
    // configured `log_level`. Logs always go to stderr; when `logging.file`
    // is set they are also written there with daily rotation. The returned
    // guard keeps the file writer alive and flushes it on drop.
    let _log_guard = init_tracing(&config);
    tracing::info!(
        log_level = %config.log_level,
        format = %config.logging.format,
        "logging initialised"
    );

    // Initialise the database and apply pending migrations.
    let pool = db::init_pool(&config.database.path)
        .await
        .map_err(|e| format!("failed to initialise database: {e}"))?;

    tracing::info!(path = %config.database.path.display(), "database ready");

    // Ensure the single default owner account exists (MAR-025) — playback
    // state attaches to this user until MAR-033/034 introduce real accounts.
    // Idempotent; creates the row only on first run.
    //
    // MAR-032/033 NOTE: This placeholder owner account continues to exist for
    // backward compatibility with installations created before the auth system.
    // New installs should use POST /api/v1/auth/register instead (first-run
    // registration creates a real admin account with a proper password hash).
    let playback = mariner_core::services::PlaybackService::new(pool.clone());
    let owner = playback
        .ensure_default_owner()
        .await
        .map_err(|e| format!("failed to ensure default owner account: {e}"))?;
    tracing::info!(user = %owner.username, "default owner account ensured");

    // Spawn the session cleanup background task. Runs every hour, deleting
    // sessions that have expired (MAR-032).
    {
        let auth = mariner_core::services::AuthService::with_expiry(
            pool.clone(),
            (config.auth.session_expiry_hours * 3600) as i64,
        );
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(3600));
            // Wait for the first tick so we don't run at startup before
            // the server is listening.
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            loop {
                interval.tick().await;
                match auth.cleanup_expired().await {
                    Ok(0) => { /* nothing to clean up */ }
                    Ok(n) => tracing::info!(count = n, "session cleanup: removed expired sessions"),
                    Err(e) => tracing::warn!(error = %e, "session cleanup error"),
                }
            }
        });
    }

    // Build the API state and start the HTTP server.
    let addr = SocketAddr::new(config.server.bind_address, config.server.port);

    // Detect NVENC hardware encoding at startup (MAR-029). The result is
    // threaded to both the transcode service and the HLS service.
    let nvenc_available = mariner_core::services::transcode::detect_nvenc().await;
    if nvenc_available {
        tracing::info!("NVENC detected — hardware transcoding enabled");
    }

    let session_expiry = (config.auth.session_expiry_hours * 3600) as i64;
    let mut state = api::AppState::new(pool.clone(), Some(session_expiry));

    if nvenc_available {
        state = api::AppState::with_nvenc_if(state, true);
    }

    // Subtitle cache directory comes from config (MAR-030) — extracted and
    // converted subtitle files live under `subtitles.cache_dir`.
    state = state.with_subtitles(mariner_core::services::SubtitleService::with_cache_dir(
        pool.clone(),
        config.subtitles.cache_dir.clone(),
    ));
    tracing::info!(
        cache_dir = %config.subtitles.cache_dir.display(),
        "subtitle cache configured"
    );

    // HLS cache directory comes from config (MAR-031) — segment files and
    // playlists live under `hls.cache_dir`. NVENC availability is threaded
    // through from the startup detection above.
    {
        let hls_cache = &config.hls.cache_dir;
        std::fs::create_dir_all(hls_cache).map_err(|e| {
            format!(
                "failed to create HLS cache dir {}: {e}",
                hls_cache.display()
            )
        })?;

        let mut hls_service = mariner_core::services::HlsService::new(
            hls_cache.clone(),
            config.hls.segment_ttl_seconds,
        );

        if nvenc_available {
            hls_service = hls_service.with_nvenc();
        }

        state = state.with_hls(hls_service);
        tracing::info!(
            cache_dir = %hls_cache.display(),
            ttl_seconds = config.hls.segment_ttl_seconds,
            "HLS cache configured"
        );
    }

    // Initialise the OIDC service if the provider is configured.
    // Discovery of the provider's /.well-known/openid-configuration happens
    // here at startup — if the provider is unreachable, startup fails.
    match mariner_core::services::OidcService::from_config(pool.clone(), &config.oidc).await {
        Ok(Some(oidc)) => {
            state = state.with_oidc(oidc);
            tracing::info!(
                issuer = config.oidc.issuer_url.as_deref().unwrap_or("?"),
                "OIDC service configured"
            );
        }
        Ok(None) => {
            tracing::info!("OIDC not configured — SSO disabled");
        }
        Err(e) => {
            tracing::warn!(error = %e, "OIDC initialisation failed — SSO disabled");
        }
    }

    // Wire the enrichment service if at least one provider is configured.
    // Providers are optional — a server without any API keys can still serve
    // already-enriched metadata; it just can't enrich new items.
    if let Some(enrichment) = build_enrichment_service(pool, &config, &state.events) {
        state = state.with_enrichment(enrichment);
        tracing::info!("enrichment service configured");
    } else {
        tracing::info!("no metadata providers configured — enrichment disabled");
    }

    // MAR-035: Thread the public URL through to AppState.
    state = state.with_public_url(config.server.public_url.clone());

    // Spawn the HLS segment cleanup background task. Runs every `segment_ttl/2`
    // seconds, deleting session directories that have been idle longer than TTL.
    {
        let hls = state.hls_service.clone();
        let interval_secs = (config.hls.segment_ttl_seconds / 2).max(60);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(interval_secs));
            loop {
                interval.tick().await;
                match hls.cleanup_expired().await {
                    Ok(0) => { /* nothing to clean up */ }
                    Ok(n) => tracing::info!(count = n, "HLS cleanup: removed expired sessions"),
                    Err(e) => tracing::warn!(error = %e, "HLS cleanup error"),
                }
            }
        });
    }

    // Build the router and bind — with TLS if configured (MAR-035).
    let router = api::create_router(state, config.server.trusted_proxies.clone());
    let service = router.into_make_service_with_connect_info::<SocketAddr>();

    match (&config.server.tls_cert_path, &config.server.tls_key_path) {
        (Some(cert), Some(key)) => {
            let tls_config =
                axum_server::tls_rustls::RustlsConfig::from_pem_file(cert, key).await?;
            tracing::info!(%addr, cert = %cert.display(), "starting HTTPS server");
            axum_server::bind_rustls(addr, tls_config)
                .serve(service)
                .await?;
        }
        _ => {
            let listener = tokio::net::TcpListener::bind(addr).await?;
            tracing::info!(%addr, "starting HTTP server");
            axum::serve(listener, service).await?;
        }
    }

    Ok(())
}

/// Initialise the tracing subscriber from the resolved configuration.
///
/// - The effective filter is `RUST_LOG` if set, else [`Config::log_level`].
/// - Logs always go to stderr; when `logging.file` is set they are **also**
///   written there with daily rotation (`mariner.log.<date>`).
/// - Returns the file-writer guard when file logging is enabled — the caller
///   must keep it alive for the process lifetime (dropping it flushes).
fn init_tracing(config: &Config) -> Option<WorkerGuard> {
    // RUST_LOG (if set) takes precedence over the configured level — the
    // standard escape hatch for runtime verbosity changes.
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(config.log_level.as_str()));

    let Some(file) = &config.logging.file else {
        init_stderr_only(filter, config.logging.format);
        return None;
    };

    // rolling::Builder requires the directory to exist — create it first.
    let dir = file
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if let Err(e) = std::fs::create_dir_all(dir) {
        // Tracing is not yet installed — eprintln is the only channel.
        eprintln!(
            "warning: failed to create log directory {}: {e} — continuing without file logging",
            dir.display()
        );
        init_stderr_only(filter, config.logging.format);
        return None;
    }

    // Rotate daily, keeping the configured file name as prefix + suffix:
    // `logs/mariner.log` → `logs/mariner.<date>.log`.
    let stem = file
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("mariner")
        .to_owned();
    let mut builder = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix(&stem);
    if let Some(suffix) = file.extension().and_then(|s| s.to_str()) {
        builder = builder.filename_suffix(suffix);
    }
    let appender = match builder.build(dir) {
        Ok(appender) => appender,
        Err(e) => {
            eprintln!(
                "warning: failed to open log file {}: {e} — continuing without file logging",
                file.display()
            );
            init_stderr_only(filter, config.logging.format);
            return None;
        }
    };

    // Logs always go to stderr (ANSI for human-readable text output) and,
    // when configured, are ALSO written to the file with daily rotation.
    let (non_blocking, guard) = tracing_appender::non_blocking(appender);
    tracing_subscriber::registry()
        .with(filter)
        .with(make_layer(config.logging.format, std::io::stderr, true))
        .with(make_layer(config.logging.format, non_blocking, false))
        .init();
    Some(guard)
}

/// Install a stderr-only subscriber. Used as the graceful fallback whenever
/// file logging is configured but cannot be opened.
fn init_stderr_only(filter: EnvFilter, format: LogFormat) {
    tracing_subscriber::registry()
        .with(filter)
        .with(make_layer(format, std::io::stderr, true))
        .init();
}

/// Build an output layer for the given format and writer.
///
/// Returns a boxed `Layer` because the JSON and text builders produce
/// `fmt::Layer` values with different field-format generic parameters.
/// `S` is the subscriber the layer is eventually stacked onto — it is
/// inferred from the `with(...)` call site.
fn make_layer<S, W>(format: LogFormat, writer: W, ansi: bool) -> Box<dyn Layer<S> + Send + Sync>
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    W: for<'a> tracing_subscriber::fmt::MakeWriter<'a> + Send + Sync + 'static,
{
    match format {
        LogFormat::Json => Box::new(
            tracing_subscriber::fmt::layer()
                .json()
                .with_writer(writer)
                .with_ansi(false),
        ),
        LogFormat::Text => Box::new(
            tracing_subscriber::fmt::layer()
                .with_writer(writer)
                .with_ansi(ansi),
        ),
    }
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
        MetadataProvider, MusicBrainzProvider, NotFoundProvider, TmdbProvider, TvdbProvider,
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
