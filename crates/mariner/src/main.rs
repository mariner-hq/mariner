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
use mariner_core::write_actor::{WriteActor, WriteActorHandle};
use std::net::SocketAddr;
use std::sync::Arc;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

mod db;

// ── Main ────────────────────────────────────────────────────────────────────

#[tokio::main]
async fn main() {
    // Dump the compile-time OpenAPI spec and exit. No config load, no database,
    // no external-tools check — the spec is a compile-time constant, so this
    // works on any machine that can build the binary.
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

    init_tracing(&config);

    // Warn (not fail) when the built SPA is missing — a dev workflow runs the
    // Vite dev server instead and never builds web/dist.
    let spa_index = std::path::Path::new(api::SPA_STATIC_DIR).join("index.html");
    if !spa_index.is_file() {
        tracing::warn!(
            "web UI not built ({} missing) — / will return 404. Build it with `cd web && pnpm install && pnpm run build`",
            spa_index.display()
        );
    }

    // ffmpeg/ffprobe are a required separate install for the single-binary
    // distribution — deliberately NOT vendored (a GPL ffmpeg build would be
    // incompatible with the MIT/Apache-2.0 dual license; see
    // docs/deployment.md). Fail fast with a plain-language message instead of
    // a panic or a cryptic subprocess error on the first transcode/probe.
    if let Err(e) = mariner_core::external::check_external_tools() {
        print_external_tools_error(&e);
        std::process::exit(1);
    }

    tracing::info!("Mariner starting");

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

    // Startup reconciliation (scan-pipeline-status Step 2): a restart cannot
    // have a live background run, so any persisted 'running' is a crash
    // leftover. Reset both pipeline statuses so the next scan takes the
    // catch-up full enrichment pass. Routed through the WriteActor (generic
    // update) so no raw write SQL lives outside the actor.
    if let Err(e) = mariner_core::services::LibraryService::new(pool.clone())
        .with_write_actor(write_actor_handle.clone())
        .reset_crash_leftover_pipeline_statuses()
        .await
    {
        tracing::warn!(error = %e, "pipeline-status startup reconciliation failed");
    }

    // Build the event bus and register every subscriber. The bus must be fully
    // populated BEFORE the enrichment service is constructed — enrichment
    // clones the bus, and clones taken earlier would miss subscribers
    // registered later.
    let (event_tx, _) = tokio::sync::broadcast::channel(SSE_CHANNEL_CAPACITY);
    let webhook_service =
        WebhookService::new(pool.clone()).with_write_actor(write_actor_handle.clone());
    let activity_feed_service = ActivityFeedService::new(events_pool.clone());
    let mut events = EventBus::new();
    events.subscribe(LoggingSubscriber);
    events.subscribe(SseSubscriber::new(event_tx.clone()));
    events.subscribe(WebhookSubscriber::new(webhook_service.clone()));
    events.subscribe(ActivityFeedSubscriber::new(activity_feed_service.clone()));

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

    // Build trickplay service and background worker pool. The pool lives for
    // the lifetime of the server — workers pull from an unbounded channel and
    // exit when the pool is dropped.
    let (trickplay_svc, trickplay_pool) =
        match build_trickplay_service(pool.clone(), &config, &events, &write_actor_handle).await {
            Some((svc, pool)) => (Some(svc), Some(pool)),
            None => (None, None),
        };

    let mut state = AppState::new(
        pool.clone(),
        Some(config.auth.session_expiry_hours as i64 * 3600),
    );
    // Inject the WriteActor handle into all migrated services.
    state = state.with_write_actor_all(&write_actor_handle);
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

    // Wire OIDC single sign-on when configured. from_config returns None when
    // issuer_url is unset, so existing installs are unaffected. Permanent
    // misconfiguration (invalid issuer URL, missing client_id) fails fast here;
    // a transient discovery failure (IdP unreachable at boot) only disables SSO
    // — it must not take down local media serving.
    match OidcService::from_config(pool.clone(), &config.oidc).await {
        Ok(Some(svc)) => {
            tracing::info!(issuer = ?config.oidc.issuer_url, "OIDC SSO enabled");
            let svc = svc.with_write_actor(write_actor_handle.clone());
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

    // Wire the download service with configured cache dir + TTL.
    state = state.with_downloads(wire_download_service(pool.clone(), &config));

    // Wire the shared webhook + activity-feed services into app state so the
    // route handlers and the subscribers operate on the same instances.
    state.webhook_service = webhook_service;
    state.activity_feed_service = activity_feed_service;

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

    // Start the background activity-feed cleanup task: hourly prune of entries
    // past the retention window or the row cap.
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

    // Build the scan orchestrator on the fully-populated bus (all subscribers
    // registered above). Spawn independent background worker pools for
    // enrichment, probing, and trickplay — each pool has its own concurrency
    // and processes items from the shared queue populated by the walk phase.
    // Pools are plug-and-play: omit a pool and that stage is skipped with zero
    // code changes elsewhere.
    let mut orch = mariner_core::scanner::ScanOrchestratorService::new(
        pool.clone(),
        mariner_core::scanner::ScannerService::with_event_bus(pool.clone(), state.events.clone())
            .with_write_actor(write_actor_handle.clone()),
        state.events.clone(),
        Some(write_actor_handle.clone()),
    );

    // The trickplay pool feeds the re-scan busy gate (enrichment/probe/trickplay
    // must all drain before the pipeline can re-trigger). It is never enqueued
    // by the orchestrator — the probe pool feeds it.
    if let Some(ref tp) = trickplay_pool {
        orch = orch.with_trickplay_pool(tp.clone());
    }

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

    // Register config-declared library paths at first boot and scan each
    // newly-created library once. Existing rows (matched by path) are skipped —
    // no re-scan on every boot. This closes the long-standing hole where
    // `config.libraries` was loaded but never acted on.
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

    let router = create_router(state, vec![]);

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

// ── Missing external tools ───────────────────────────────────────────────────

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
        ItunesProvider, MusicBrainzProvider, TmdbProvider, TvdbProvider, WikipediaEnricher,
    };
    use mariner_core::metadata::traits::{FieldEnricher, MatchProvider};
    use mariner_core::models::LibraryType;
    use std::collections::HashMap;

    // Resolve provider keys from the new config system.
    // This picks up keys from env vars (MARINER_PROVIDERS__*), TOML file,
    // and legacy fields (auto-mapped in Config::load).
    fn resolve_key(config: &Config, provider_name: &str) -> Option<String> {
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

    // Build only the providers that are actually configured. Keyed providers
    // (TMDb, TVDb) need a key; keyless ones (MusicBrainz, iTunes, Wikipedia)
    // need successful init. Anything missing is skipped entirely — never
    // substituted with a NotFound placeholder, which would still be "hit"
    // (and logged) during enrichment.
    let mut match_registry: HashMap<&'static str, Arc<dyn MatchProvider>> = HashMap::new();

    if let Some(key) = resolve_key(config, "tmdb") {
        match TmdbProvider::new(key, Some(config.enrichment.metadata_language.clone())) {
            Ok(p) => {
                tracing::info!(
                    "TMDb provider configured (language={})",
                    config.enrichment.metadata_language
                );
                match_registry.insert("tmdb", Arc::new(p));
            }
            Err(e) => tracing::warn!("TMDb provider init failed — skipped: {e}"),
        }
    } else {
        tracing::info!(
            "no TMDb key — TMDb skipped; movie/TV enrichment uses other configured providers"
        );
    }

    if let Some(key) = resolve_key(config, "tvdb") {
        match TvdbProvider::new(key) {
            Ok(p) => {
                tracing::info!("TVDb provider configured");
                match_registry.insert("tvdb", Arc::new(p));
            }
            Err(e) => tracing::warn!("TVDb provider init failed — skipped: {e}"),
        }
    } else {
        tracing::info!("no TVDb key — TVDb skipped; TV enrichment will use TMDb");
    }

    match MusicBrainzProvider::new() {
        Ok(p) => {
            tracing::info!("MusicBrainz provider configured");
            match_registry.insert("musicbrainz", Arc::new(p));
        }
        Err(e) => tracing::warn!("MusicBrainz provider init failed — skipped: {e}"),
    }

    match ItunesProvider::new() {
        Ok(p) => {
            tracing::info!("iTunes provider configured");
            match_registry.insert("itunes", Arc::new(p));
        }
        Err(e) => tracing::warn!("iTunes provider init failed — skipped: {e}"),
    }

    let mut enricher_registry: HashMap<&'static str, Arc<dyn FieldEnricher>> = HashMap::new();
    match WikipediaEnricher::new(
        config.server.public_url.as_deref(),
        Some(&config.enrichment.metadata_language),
    ) {
        Ok(e) => {
            tracing::info!(
                "Wikipedia enricher configured (language={})",
                config.enrichment.metadata_language
            );
            enricher_registry.insert("wikipedia", Arc::new(e));
        }
        Err(e) => tracing::warn!("Wikipedia enricher init failed — skipped: {e}"),
    }

    // Assemble the per-library-type pipeline from the configured provider
    // lists, keeping only providers that are actually available.
    let mut gateway = Gateway::new();
    for lt in [LibraryType::Movie, LibraryType::Tv, LibraryType::Music] {
        let cfg = config.providers.effective(&lt);
        let chain: Vec<Arc<dyn MatchProvider>> = cfg
            .match_providers
            .iter()
            .filter_map(|entry| match_registry.get(entry.name.as_str()).cloned())
            .collect();
        let field_chain: Vec<Arc<dyn FieldEnricher>> = cfg
            .field_enrichers
            .iter()
            .filter_map(|entry| enricher_registry.get(entry.name.as_str()).cloned())
            .collect();
        if !chain.is_empty() {
            gateway = gateway.with_match_providers(lt, chain);
        }
        if !field_chain.is_empty() {
            gateway = gateway.with_field_enrichers(lt, field_chain);
        }
    }

    Some(
        EnrichmentService::new(pool, gateway, events.clone(), write_actor)
            .with_max_concurrent(config.enrichment.max_concurrent)
            .with_per_item_timeout(config.enrichment.per_item_timeout_seconds),
    )
}

// ── Trickplay service builder ───────────────────────────────────────────────

async fn build_trickplay_service(
    pool: sqlx::SqlitePool,
    config: &Config,
    events: &EventBus,
    write_actor: &WriteActorHandle,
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
    )
    .with_write_actor(write_actor.clone());
    // TrickplayService is designed for cheap cloning: all heavy state (pool,
    // runner, semaphore, events) lives behind Arc. `spawn_pool` consumes one
    // clone; `with_pool` attaches the pool to the clone we keep for API handlers
    // so `generate_on_demand` routes through the shared worker pool.
    let worker_pool = service.clone().spawn_pool();
    let service = service.with_pool(worker_pool.clone());
    Some((service, worker_pool))
}

// ── Download service builder ────────────────────────────────────────────────

fn wire_download_service(pool: sqlx::SqlitePool, config: &Config) -> DownloadService {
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
