//! Mariner binary entry point.
//!
//! Wires core + api into one executable: parses config, opens the database,
//! runs migrations, builds the Axum router, and starts the server.

use api::events::LoggingSubscriber;
use api::{create_router, AppState};
use mariner_core::config::Config;
use mariner_core::event_subscribers::{
    ActivityFeedSubscriber, SseSubscriber, WebhookSubscriber, SSE_CHANNEL_CAPACITY,
};
use mariner_core::events::EventBus;
use mariner_core::services::{
    ActivityFeedService, DownloadService, EnrichmentService, OidcService, ServiceError,
    TrickplayService, TrickplayWorkerPool, WebhookService,
};
use mariner_core::write_actor::WriteActor;
use std::net::SocketAddr;
use std::sync::Arc;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

mod db;

// ── Main ────────────────────────────────────────────────────────────────────

#[tokio::main]
async fn main() {
    // MAR-074: dump the compile-time OpenAPI spec and exit. No config load,
    // no database, no external-tools check — the spec is a compile-time
    // constant, so this works on any machine that can build the binary.
    if std::env::args().any(|a| a == "--dump-openapi") {
        match api::openapi_json() {
            Ok(json) => {
                println!("{json}");
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("failed to serialize OpenAPI spec: {e}");
                std::process::exit(1);
            }
        }
    }

    let config_path = std::env::args().nth(1).filter(|a| !a.starts_with("--"));

    let config =
        Config::load(config_path.as_deref().map(std::path::Path::new)).unwrap_or_else(|e| {
            eprintln!("config error: {e}");
            std::process::exit(1);
        });

    // Initialise tracing.
    init_tracing(&config);

    // MAR-074: warn (not fail) when the built SPA is missing — a dev workflow
    // runs the Vite dev server instead and never builds web/dist.
    let spa_index = std::path::Path::new(api::SPA_STATIC_DIR).join("index.html");
    if !spa_index.is_file() {
        tracing::warn!(
            "web UI not built ({} missing) — / will return 404. Build it with `cd web && pnpm install && pnpm run build`",
            spa_index.display()
        );
    }

    // MAR-040: ffmpeg/ffprobe are a required separate install for the
    // single-binary distribution — deliberately NOT vendored (a GPL ffmpeg
    // build would be incompatible with the MIT/Apache-2.0 dual license; see
    // docs/deployment.md). Fail fast with a plain-language message instead
    // of a panic or a cryptic subprocess error on the first transcode/probe.
    if let Err(e) = mariner_core::external::check_external_tools() {
        print_external_tools_error(&e);
        std::process::exit(1);
    }

    tracing::info!("Mariner starting");

    // Open database pool and run migrations.
    let pool = db::init_pool(&config.database.path)
        .await
        .unwrap_or_else(|e| {
            tracing::error!("database error: {e}");
            std::process::exit(1);
        });

    // Open the events DB (activity_feed on separate file — write-actor plan §7).
    let events_pool = db::init_event_pool(&config.database.events_path)
        .await
        .unwrap_or_else(|e| {
            tracing::error!("events database error: {e}");
            std::process::exit(1);
        });

    // Create and spawn the WriteActor — single serial writer for SQLite.
    let (write_actor, write_actor_handle) = WriteActor::new(&config.database.path)
        .await
        .unwrap_or_else(|e| {
            tracing::error!("write actor creation failed: {e}");
            std::process::exit(1);
        });
    write_actor.spawn();
    tracing::info!("write actor started");

    // Build the event bus and register every subscriber (MAR-048). The bus
    // must be fully populated BEFORE the enrichment service is constructed —
    // enrichment clones the bus, and clones taken earlier would miss
    // subscribers registered later.
    let (event_tx, _) = tokio::sync::broadcast::channel(SSE_CHANNEL_CAPACITY);
    let webhook_service =
        WebhookService::new(pool.clone()).with_write_actor(write_actor_handle.clone());
    let activity_feed_service = ActivityFeedService::new(events_pool.clone());
    let mut events = EventBus::new();
    events.subscribe(LoggingSubscriber);
    events.subscribe(SseSubscriber::new(event_tx.clone()));
    events.subscribe(WebhookSubscriber::new(webhook_service.clone()));
    events.subscribe(ActivityFeedSubscriber::new(activity_feed_service.clone()));

    // Build optional enrichment service.
    let enrichment =
        build_enrichment_service(pool.clone(), &config, &events, write_actor_handle.clone());
    if enrichment.is_some() {
        tracing::info!(
            max_concurrent = config.enrichment.max_concurrent,
            per_item_timeout_s = config.enrichment.per_item_timeout_seconds,
            probe_max_concurrent = config.enrichment.probe_max_concurrent,
            probe_timeout_s = config.enrichment.probe_timeout_seconds,
            probe_enabled = config.enrichment.probe_enabled,
            metadata_language = %config.enrichment.metadata_language,
            "enrichment service configured"
        );
    }

    // Build trickplay service and background worker pool (MAR-044).
    // The pool lives for the lifetime of the server — workers pull from an
    // unbounded channel and exit when the pool is dropped.
    let (trickplay_svc, trickplay_pool) =
        match build_trickplay_service(pool.clone(), &config, &events).await {
            Some((svc, pool)) => (Some(svc), Some(pool)),
            None => (None, None),
        };

    // Build app state.
    let mut state = AppState::new(
        pool.clone(),
        Some(config.auth.session_expiry_hours as i64 * 3600),
    );
    // Inject the WriteActor handle into services after AppState construction
    // so AppState::new can keep its original signature (builder pattern).
    state.webhook_service = state
        .webhook_service
        .with_write_actor(write_actor_handle.clone());
    state.user_service = state
        .user_service
        .with_write_actor(write_actor_handle.clone());
    if let Some(svc) = enrichment {
        state = state.with_enrichment(svc);
    }

    // Build probe service independently — probe is a first-class service,
    // not a child of enrichment. Must use the fully-populated bus (events)
    // not state.events — state.events only has LoggingSubscriber at this
    // point; the SseSubscriber is registered on the `events` bus above.
    {
        use mariner_core::services::ProbeService;
        let probe_svc = ProbeService::new(
            pool.clone(),
            config.enrichment.probe_max_concurrent,
            write_actor_handle.clone(),
        )
        .with_events(events.clone())
        .with_per_probe_timeout(std::time::Duration::from_secs(
            config.enrichment.probe_timeout_seconds,
        ));
        tracing::info!(
            max_concurrent = config.enrichment.probe_max_concurrent,
            timeout_s = config.enrichment.probe_timeout_seconds,
            "probe service configured"
        );
        state = state.with_probe(probe_svc);
    }

    if let Some(svc) = trickplay_svc {
        state = state.with_trickplay(svc);
    }

    // Wire OIDC single sign-on (MAR-037) when configured. from_config returns
    // None when issuer_url is unset, so existing installs are unaffected.
    // Permanent misconfiguration (invalid issuer URL, missing client_id) fails
    // fast here; a transient discovery failure (IdP unreachable at boot) only
    // disables SSO — it must not take down local media serving.
    match OidcService::from_config(pool.clone(), &config.oidc).await {
        Ok(Some(svc)) => {
            tracing::info!(issuer = ?config.oidc.issuer_url, "OIDC SSO enabled");
            state = state.with_oidc(svc);
        }
        Ok(None) => {}
        Err(ServiceError::OidcDiscovery(msg)) => {
            tracing::warn!("OIDC disabled — provider discovery failed: {msg}");
        }
        Err(e) => {
            tracing::error!("OIDC setup failed: {e}");
            std::process::exit(1);
        }
    }

    // Wire download service with configured cache dir + TTL (MAR-046).
    state = state.with_downloads(wire_download_service(pool.clone(), &config));

    // Wire the shared webhook + activity-feed services into app state so the
    // route handlers and the subscribers operate on the same instances.
    state.webhook_service = webhook_service;
    state.activity_feed_service = activity_feed_service;

    // Start background download cleanup task.
    let dl_service = state.download_service.clone();
    tokio::spawn(async move {
        let interval_secs = config.downloads.ttl_seconds.max(60) / 2;
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(interval_secs)).await;
            match dl_service.cleanup_expired().await {
                Ok(0) => {}
                Ok(n) => tracing::info!("cleaned up {n} expired download(s)"),
                Err(e) => tracing::warn!("download cleanup error: {e}"),
            }
        }
    });

    // Start background activity-feed cleanup task (MAR-048): hourly prune of
    // entries past the retention window or the row cap.
    let feed_service = state.activity_feed_service.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
            match feed_service
                .prune_expired(mariner_core::util::now_secs().unwrap_or(0))
                .await
            {
                Ok(0) => {}
                Ok(n) => tracing::debug!("pruned {n} expired activity-feed entr(ies)"),
                Err(e) => tracing::warn!("activity-feed cleanup error: {e}"),
            }
        }
    });

    state.events = events;
    state.event_broadcast = event_tx;

    // Wire the trickplay worker pool into the API state so the status
    // endpoint can report it.
    let trickplay_pool_for_state = trickplay_pool.clone();
    if let Some(pool) = trickplay_pool_for_state {
        state = state.with_trickplay_pool(pool);
    }

    // MAR-101: build the scan orchestrator on the fully-populated bus (all
    // subscribers registered above). Spawn independent background worker
    // pools for enrichment, probing, and trickplay — each pool has its own
    // concurrency and processes items from the shared queue populated by the
    // walk phase. Pools are plug-and-play: omit a pool and that stage is
    // skipped with zero code changes elsewhere.
    let mut orch = mariner_core::scanner::ScanOrchestratorService::new(
        pool.clone(),
        mariner_core::scanner::ScannerService::with_event_bus(pool.clone(), state.events.clone()),
        state.events.clone(),
        Some(write_actor_handle.clone()),
    );

    // Enrichment pool: metadata (provider search + fetch + DB write).
    if let Some(ref svc) = state.enrichment_service {
        let pool = svc.spawn_pool();
        tracing::info!(
            workers = svc.max_concurrent,
            "enrichment worker pool spawned"
        );
        orch = orch.with_enrichment_pool(pool);
    }

    // Probe pool: ffprobe technical info. Gated by probe_enabled config.
    // The pool is shared between the scan orchestrator (batch enqueue)
    // and AppState (on-demand probe from the API). When trickplay is
    // configured, successfully probed items are automatically enqueued
    // for sprite generation — probe feeds trickplay.
    if config.enrichment.probe_enabled {
        if let Some(ref svc) = state.probe_service {
            let svc = if let Some(ref tp) = trickplay_pool {
                svc.clone().with_trickplay_pool(tp.clone())
            } else {
                svc.clone()
            };
            let pool = svc.spawn_pool();
            tracing::info!("probe worker pool spawned");
            state = state.with_probe_pool(pool.clone());
            orch = orch.with_probe_pool(pool);
        }
    } else {
        tracing::info!("probe disabled by config — pool not spawned");
    }

    state.scan_orchestrator = orch;

    // MAR-101: register config-declared library paths at first boot and scan
    // each newly-created library once. Existing rows (matched by path) are
    // skipped — no re-scan on every boot. This closes the long-standing hole
    // where `config.libraries` was loaded but never acted on.
    if !config.libraries.is_empty() {
        match state
            .scan_orchestrator
            .import_config_paths(&config.libraries)
            .await
        {
            Ok(report) => {
                if report.created > 0 {
                    tracing::info!(
                        created = report.created,
                        skipped = report.skipped,
                        "registered configured libraries and started first scan"
                    );
                }
            }
            Err(e) => tracing::warn!(error = %e, "config library import failed"),
        }
    }

    // Build router.
    let router = create_router(state, vec![]);

    // Start listening.
    let addr: SocketAddr = format!("{}:{}", config.server.bind_address, config.server.port)
        .parse()
        .unwrap();
    tracing::info!("listening on {}", addr);
    let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
    axum::serve(listener, router).await.unwrap();
}

fn init_tracing(config: &Config) {
    let env_filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(config.log_level.as_str()));

    let fmt_layer = tracing_subscriber::fmt::layer()
        .with_target(false)
        .with_writer(std::io::stderr);

    tracing_subscriber::registry()
        .with(env_filter)
        .with(fmt_layer)
        .init();
}

// ── Missing external tools (MAR-040) ─────────────────────────────────────────

/// Print the missing-tools startup error as a plain-language banner.
///
/// Written directly to stderr (not via tracing) so the message is identical
/// regardless of the configured log format and greppable for "ffmpeg".
fn print_external_tools_error(err: &mariner_core::external::ExternalToolsError) {
    eprintln!();
    eprintln!(
        "Mariner cannot start: {} not found on PATH.",
        err.missing.join(", ")
    );
    eprintln!();
    eprintln!("Mariner requires ffmpeg and ffprobe to probe media files, transcode,");
    eprintln!("extract subtitles, and produce HLS streams.");
    eprintln!();
    eprintln!("They are deliberately NOT bundled with the single-binary release:");
    eprintln!("a GPL ffmpeg build would be incompatible with Mariner's MIT/Apache-2.0");
    eprintln!("dual license (see docs/deployment.md for the full rationale).");
    eprintln!();
    eprintln!("Install them with your system package manager (e.g. `sudo apt install");
    eprintln!("ffmpeg` on Debian/Ubuntu), or see https://ffmpeg.org/download.html");
    eprintln!("for prebuilt binaries for every platform.");
    eprintln!();
    eprintln!("Full install guide: docs/deployment.md");
    eprintln!();
}

// ── Enrichment service builder ──────────────────────────────────────────────

fn build_enrichment_service(
    pool: sqlx::SqlitePool,
    config: &Config,
    events: &EventBus,
    write_actor: mariner_core::write_actor::WriteActorHandle,
) -> Option<EnrichmentService> {
    use mariner_core::metadata::gateway::Gateway;
    use mariner_core::metadata::providers::{
        ItunesProvider, MusicBrainzProvider, NotFoundProvider, TmdbProvider, TvdbProvider,
        WikipediaEnricher,
    };
    use mariner_core::metadata::traits::{FieldEnricher, MatchProvider};
    use mariner_core::models::LibraryType;

    fn into_match<T: MatchProvider + 'static>(p: T) -> Arc<dyn MatchProvider> {
        Arc::new(p)
    }

    // Resolve provider keys from the new config system.
    // This picks up keys from env vars (MARINER_PROVIDERS__*), TOML file,
    // and legacy fields (auto-mapped in Config::load).
    fn resolve_key(config: &Config, provider_name: &str) -> Option<String> {
        // Check all library types' match_providers and field_enrichers.
        for lt in &[LibraryType::Movie, LibraryType::Tv, LibraryType::Music] {
            let cfg = config.providers.effective(lt);
            for entry in cfg.match_providers.iter().chain(cfg.field_enrichers.iter()) {
                if entry.name == provider_name {
                    if let Some(ref key) = entry.key {
                        return Some(key.clone());
                    }
                }
            }
        }
        None
    }

    // TMDb (keyed).
    let tmdb: Arc<dyn MatchProvider> = if let Some(key) = resolve_key(config, "tmdb") {
        match TmdbProvider::new(key, Some(config.enrichment.metadata_language.clone())) {
            Ok(p) => {
                tracing::info!(
                    "TMDb provider configured (language={})",
                    config.enrichment.metadata_language
                );
                Arc::new(p)
            }
            Err(e) => {
                tracing::warn!("TMDb provider init failed: {e}");
                return None;
            }
        }
    } else {
        tracing::info!("no TMDb key — movie/TV enrichment disabled");
        into_match(NotFoundProvider)
    };

    // TVDb (keyed).
    let tvdb: Arc<dyn MatchProvider> = if let Some(key) = resolve_key(config, "tvdb") {
        match TvdbProvider::new(key) {
            Ok(p) => {
                tracing::info!("TVDb provider configured");
                Arc::new(p)
            }
            Err(e) => {
                tracing::warn!("TVDb provider init failed: {e}");
                return None;
            }
        }
    } else {
        tracing::info!("no TVDb key — TV enrichment will fall back to TMDb");
        into_match(NotFoundProvider)
    };

    // MusicBrainz (keyless — always available).
    let musicbrainz: Arc<dyn MatchProvider> = match MusicBrainzProvider::new() {
        Ok(p) => {
            tracing::info!("MusicBrainz provider configured");
            Arc::new(p)
        }
        Err(e) => {
            tracing::warn!("MusicBrainz provider init failed: {e}");
            return None;
        }
    };

    // iTunes (keyless — always available, music fallback).
    let itunes: Arc<dyn MatchProvider> = match ItunesProvider::new() {
        Ok(p) => {
            tracing::info!("iTunes provider configured");
            Arc::new(p)
        }
        Err(_e) => {
            tracing::warn!("iTunes provider init failed (non-fatal) — using NotFound fallback");
            into_match(NotFoundProvider)
        }
    };

    // Wikipedia (keyless — field enricher for all types).
    let wikipedia: Arc<dyn FieldEnricher> = match WikipediaEnricher::new(
        config.server.public_url.as_deref(),
        Some(&config.enrichment.metadata_language),
    ) {
        Ok(e) => {
            tracing::info!(
                "Wikipedia enricher configured (language={})",
                config.enrichment.metadata_language
            );
            Arc::new(e)
        }
        Err(_e) => {
            tracing::warn!("Wikipedia enricher init failed (non-fatal) — skipping");
            // Build gateway without enricher.
            let gateway = Gateway::new()
                .with_match_providers(LibraryType::Movie, vec![tmdb.clone()])
                .with_match_providers(LibraryType::Tv, vec![tvdb, tmdb.clone()])
                .with_match_providers(LibraryType::Music, vec![musicbrainz, itunes]);
            return Some(
                EnrichmentService::new(pool, gateway, events.clone(), write_actor.clone())
                    .with_max_concurrent(config.enrichment.max_concurrent)
                    .with_per_item_timeout(config.enrichment.per_item_timeout_seconds),
            );
        }
    };

    // ── Gateway assembly ─────────────────────────────────────────────────

    let gateway = Gateway::new()
        .with_match_providers(LibraryType::Movie, vec![tmdb.clone()])
        .with_field_enrichers(LibraryType::Movie, vec![wikipedia.clone()])
        .with_match_providers(LibraryType::Tv, vec![tvdb, tmdb])
        .with_field_enrichers(LibraryType::Tv, vec![wikipedia.clone()])
        .with_match_providers(LibraryType::Music, vec![musicbrainz, itunes])
        .with_field_enrichers(LibraryType::Music, vec![wikipedia]);

    Some(
        EnrichmentService::new(pool, gateway, events.clone(), write_actor)
            .with_max_concurrent(config.enrichment.max_concurrent)
            .with_per_item_timeout(config.enrichment.per_item_timeout_seconds),
    )
}

// ── Trickplay service builder (MAR-044) ────────────────────────────────────

async fn build_trickplay_service(
    pool: sqlx::SqlitePool,
    config: &Config,
    events: &EventBus,
) -> Option<(TrickplayService, TrickplayWorkerPool)> {
    use mariner_core::trickplay::{FfmpegTrickplayRunner, HwAccel};

    if !config.trickplay.enabled {
        tracing::info!("trickplay disabled by config");
        return None;
    }

    // Parse and validate hwaccel at startup. When validation fails (e.g.
    // Docker without GPU passthrough), fall back to software decode instead
    // of disabling trickplay entirely — the plan calls for graceful fallback.
    let mut hwaccel = HwAccel::from_config(&config.trickplay.hwaccel);
    let hwaccel_device = config.trickplay.hwaccel_device;

    if hwaccel.is_active() {
        match hwaccel
            .validate(mariner_core::trickplay::FFMPEG, hwaccel_device)
            .await
        {
            Ok(()) => {
                tracing::info!(
                    "trickplay hwaccel validated: {:?} (device {})",
                    hwaccel,
                    hwaccel_device
                );
            }
            Err(e) => {
                tracing::warn!(
                    "trickplay hwaccel '{}' not available: {e} — falling back to software decode",
                    config.trickplay.hwaccel
                );
                hwaccel = HwAccel::None;
            }
        }
    }

    // Create the cache directory on startup so the first generation doesn't
    // fail on a missing parent. std::fs is fine here — we're in main(), not
    // an async handler.
    if let Err(e) = std::fs::create_dir_all(&config.trickplay.cache_dir) {
        tracing::warn!(
            "cannot create trickplay cache dir {}: {e} — trickplay disabled",
            config.trickplay.cache_dir.display()
        );
        return None;
    }

    // Canonicalize the cache dir so relative paths in the DB don't break
    // if the working directory changes. Fall back to the original path on
    // failure (unlikely for a directory we just created).
    let cache_dir = std::fs::canonicalize(&config.trickplay.cache_dir)
        .unwrap_or_else(|_| config.trickplay.cache_dir.clone());

    let runner = Arc::new(FfmpegTrickplayRunner::new(
        config.trickplay.interval_seconds,
        config.trickplay.thumb_width,
        config.trickplay.thumb_height,
        config.trickplay.tile_columns,
        config.trickplay.jpeg_quality,
        config.trickplay.ffmpeg_threads,
        config.trickplay.filter_threads,
        hwaccel,
        hwaccel_device,
    ));

    tracing::info!(
        "trickplay configured: cache_dir={}, interval={}s, thumbs={}x{}, tile_columns={}, jpeg_quality={}, max_concurrent={}, ffmpeg_threads={}",
        cache_dir.display(),
        config.trickplay.interval_seconds,
        config.trickplay.thumb_width,
        config.trickplay.thumb_height,
        config.trickplay.tile_columns,
        config.trickplay.jpeg_quality,
        config.trickplay.max_concurrent,
        config.trickplay.ffmpeg_threads,
    );

    let service = TrickplayService::new(
        pool,
        runner,
        cache_dir,
        config.trickplay.interval_seconds,
        config.trickplay.thumb_width,
        config.trickplay.thumb_height,
        config.trickplay.tile_columns,
        config.trickplay.max_concurrent,
        events.clone(),
    );
    // TrickplayService is designed for cheap cloning: all heavy state (pool,
    // runner, semaphore, events) lives behind Arc. `spawn_pool` consumes one
    // clone; `with_pool` attaches the pool to the clone we keep for API handlers
    // so `generate_on_demand` routes through the shared worker pool.
    let worker_pool = service.clone().spawn_pool();
    let service = service.with_pool(worker_pool.clone());
    Some((service, worker_pool))
}

// ── Download service builder (MAR-046) ──────────────────────────────────────

fn wire_download_service(pool: sqlx::SqlitePool, config: &Config) -> DownloadService {
    // Create the cache directory on startup.
    if let Err(e) = std::fs::create_dir_all(&config.downloads.cache_dir) {
        tracing::warn!(
            "cannot create downloads cache dir {}: {e}",
            config.downloads.cache_dir.display()
        );
    }

    let cache_dir = std::fs::canonicalize(&config.downloads.cache_dir)
        .unwrap_or_else(|_| config.downloads.cache_dir.clone());

    tracing::info!(
        "downloads configured: cache_dir={}, ttl={}s",
        cache_dir.display(),
        config.downloads.ttl_seconds,
    );

    DownloadService::new(pool, cache_dir, config.downloads.ttl_seconds)
}
