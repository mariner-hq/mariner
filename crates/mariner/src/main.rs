//! Mariner binary entry point.
//!
//! Wires core + api into one executable: parses config, opens the database,
//! runs migrations, builds the Axum router, and starts the server.

#![cfg_attr(test, allow(clippy::panic))]
use api::events::LoggingSubscriber;
use api::{AppState, create_router};
use mariner_core::WriteActorHandle;
use mariner_core::boot::WriteActor;
use mariner_core::config::Config;
use mariner_core::event_subscribers::{
    ActivityFeedSubscriber, SSE_CHANNEL_CAPACITY, SseSubscriber, WebhookSubscriber,
};
use mariner_core::events::EventBus;
use mariner_core::services::{
    ActivityFeedService, DownloadService, EnrichmentService, HlsService, OidcService, RemuxService,
    ServiceError, TrickplayService, WebhookService,
};
use mariner_core::{LadderEncoder, Mechanism};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tracing_subscriber::{EnvFilter, layer::SubscriberExt, util::SubscriberInitExt};

/// Whether a queued job's opaque config snapshots any item that is being
/// watched right now (marker analysis carries its season's episode ids).
fn job_config_mentions_active_item(
    config: &str,
    is_active: impl Fn(&mariner_core::ItemId) -> bool,
) -> bool {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(config) else {
        return false;
    };
    value
        .get("item_ids")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|ids| {
            ids.iter()
                .filter_map(serde_json::Value::as_str)
                .filter_map(|value| mariner_core::ItemId::parse_str(value).ok())
                .any(|item_id| is_active(&item_id))
        })
}

// ── Main ────────────────────────────────────────────────────────────────────

/// Static safety bounds for `MALLOC_ARENA_MAX`.
///
/// Two is the memory floor; a larger value permits more allocator parallelism
/// under heavy scan/stream concurrency. The operator's `MALLOC_ARENA_MAX` is honoured but
/// clamped into this range so a typo cannot disable the memory fix or create an
/// unbounded number of arenas.
#[cfg(target_env = "gnu")]
const ARENA_MIN: i32 = 2;
#[cfg(target_env = "gnu")]
const ARENA_MAX: i32 = 8;

/// Read and clamp the requested arena count. Unset, unparseable, or
/// out-of-range values fall back to the nearest safe bound.
#[cfg(target_env = "gnu")]
fn arena_max_from_env(raw: Option<&str>) -> i32 {
    let requested = raw
        .and_then(|value| value.trim().parse::<i32>().ok())
        .unwrap_or(ARENA_MIN);
    requested.clamp(ARENA_MIN, ARENA_MAX)
}

/// Bound glibc's per-thread heap arenas.
///
/// Rust uses the system allocator on Linux. glibc creates a 64 MiB heap arena
/// per thread that allocates under contention and never destroys it, so a
/// long-lived server's transient blocking threads leave freed-but-retained
/// pages in RSS. The requested arena count comes from `MALLOC_ARENA_MAX` and is
/// clamped to [`ARENA_MIN`]..=[`ARENA_MAX`]; two arenas is the default and caps
/// the growth at the allocator level.
///
/// SAFETY: `mallopt` takes integer tuning constants and returns an int. No
/// pointers cross the FFI boundary and it neither retains nor frees caller
/// memory.
#[cfg(target_env = "gnu")]
fn tune_glibc_allocator() {
    let arena_max = arena_max_from_env(std::env::var("MALLOC_ARENA_MAX").ok().as_deref());
    // SAFETY: see the function comment.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, arena_max);
    }
}

#[cfg(not(target_env = "gnu"))]
fn tune_glibc_allocator() {}

#[cfg(all(test, target_env = "gnu"))]
mod allocator_tests {
    use super::arena_max_from_env;

    #[test]
    fn arena_max_defaults_to_two() {
        assert_eq!(arena_max_from_env(None), 2);
        assert_eq!(arena_max_from_env(Some("not-a-number")), 2);
    }

    #[test]
    fn arena_max_honours_env_within_static_bounds() {
        assert_eq!(arena_max_from_env(Some("4")), 4);
        assert_eq!(arena_max_from_env(Some("0")), 2);
        assert_eq!(arena_max_from_env(Some("99")), 8);
    }
}

fn main() {
    // Must run before the Tokio runtime spawns worker threads: allocator
    // arenas are created lazily and cannot be removed once they exist.
    tune_glibc_allocator();

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            eprintln!("failed to start async runtime: {e}");
            std::process::exit(1);
        }
    };
    runtime.block_on(run());
}

async fn run() {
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

    let mut config =
        Config::load(config_path.as_deref().map(std::path::Path::new)).unwrap_or_else(|e| {
            eprintln!("config error: {e}");
            std::process::exit(1);
        });

    let (reload_handle, telemetry_guard) = init_tracing(&config);

    // R1: the root cancellation path for long-lived media work. Every child
    // owner (HLS producer, remux, direct transcode, download, probe) observes
    // this token and is awaited by the graceful-shutdown sequence below.
    let media_shutdown = mariner_core::shutdown::ShutdownCoordinator::new();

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
    if let Err(e) = mariner_core::boot::check_external_tools() {
        print_external_tools_error(&e);
        std::process::exit(1);
    }

    tracing::info!("Mariner starting");

    // Boot-time restore hook: a pending restore replaces the DB file BEFORE
    // any connection opens. On failure the existing DB is kept (the hook logs
    // loudly and returns None). The restored backup's id is captured so the
    // `backup.restored` event can be published once the event bus exists.
    let restored_backup_id = mariner_core::services::apply_pending_restore(
        &config.database.path,
        &config.database.backups_dir,
    );

    let pool_config = mariner_core::boot::PoolConfig {
        max_connections: config.database.max_connections,
        min_connections: 1,
        idle_timeout: Duration::from_secs(config.database.idle_timeout_seconds),
        acquire_timeout: Duration::from_secs(config.database.acquire_timeout_seconds),
        ..mariner_core::boot::PoolConfig::default()
    };
    let pool = mariner_core::boot::init_pool_with(&config.database.path, &pool_config)
        .await
        .unwrap_or_else(|e| {
            tracing::error!("database error: {e}");
            std::process::exit(1);
        });
    // R2 boot gate: quick_check still gates the boot, and the WAL left by a
    // crashed process is checkpointed before anything else opens the file.
    let database_report = match mariner_core::services::reconcile_database(&pool).await {
        Ok(report) => report,
        Err(e) => {
            tracing::error!("database integrity check failed: {e}");
            std::process::exit(1);
        }
    };

    // Open the events DB (activity_feed on separate file — write-actor plan §7).
    let events_pool_config = mariner_core::boot::PoolConfig {
        max_connections: config.database.events_max_connections,
        min_connections: 0,
        ..pool_config.clone()
    };
    let events_pool =
        mariner_core::boot::init_event_pool_with(&config.database.events_path, &events_pool_config)
            .await
            .unwrap_or_else(|e| {
                tracing::error!("events database error: {e}");
                std::process::exit(1);
            });
    // Same startup checkpoint for the events sidecar: it is not critical enough
    // to fail the boot, but a crashed process must not leave its WAL behind.
    if let Err(e) = mariner_core::boot::checkpoint_wal(&events_pool).await {
        tracing::warn!(error = %e, "events WAL startup checkpoint failed");
    }

    // Create and spawn the WriteActor — single serial writer for SQLite.
    let (write_actor, write_actor_handle) = WriteActor::new(&config.database.path)
        .await
        .unwrap_or_else(|e| {
            tracing::error!("write actor creation failed: {e}");
            std::process::exit(1);
        });
    let write_actor_task = write_actor.spawn();
    tracing::info!("write actor started");

    // Runtime config management: load the DB overrides and build the store.
    // The DB layer wins over file/env (the admin UI shows the *effective*
    // value and provenance explains why) — apply it before any service is
    // constructed so restart-required settings take effect at boot.
    let config_store = {
        use mariner_core::boot::app_setting;
        use mariner_core::config_store::ConfigStore;
        let base = config.clone();
        let overrides = app_setting::find_all(&pool).await.unwrap_or_else(|e| {
            tracing::error!("app_settings read failed: {e}");
            std::process::exit(1);
        });
        if let Err(e) = config.apply_db_overrides(&overrides) {
            tracing::error!("app_settings apply failed: {e}");
            std::process::exit(1);
        }
        let defaults = mariner_core::config::Config::default();
        let overrides_map = overrides.into_iter().map(|s| (s.key.clone(), s)).collect();
        std::sync::Arc::new(ConfigStore::new(
            config.clone(),
            base,
            defaults,
            overrides_map,
        ))
    };

    // Hot log-level reload: the on_apply hook fires on every `log_level` set.
    {
        use mariner_core::config::SettingDef;
        let reload = reload_handle.clone();
        let hook = std::sync::Arc::new(move |def: &SettingDef, value: &serde_json::Value| {
            if def.key == "log_level"
                && let Some(level) = value.as_str()
            {
                tracing::info!(level, "reloading log level");
                let _ = reload.reload(EnvFilter::new(level));
            }
        });
        config_store.set_on_apply(hook);
    }

    // Startup reconciliation (scan-pipeline-status Step 2): a restart cannot
    // have a live background run, so any persisted 'running' is a crash
    // leftover. Reset both pipeline statuses so the next scan takes the
    // catch-up full enrichment pass. Routed through the WriteActor (generic
    // update) so no raw write SQL lives outside the actor.
    let pipeline_rows_reset = match mariner_core::services::LibraryService::new(pool.clone())
        .with_write_actor(write_actor_handle.clone())
        .reset_crash_leftover_pipeline_statuses()
        .await
    {
        Ok(rows) => rows,
        Err(e) => {
            tracing::warn!(error = %e, "pipeline-status startup reconciliation failed");
            0
        }
    };

    // Build the event bus and register every subscriber. The bus must be fully
    // populated BEFORE the enrichment service is constructed — enrichment
    // clones the bus, and clones taken earlier would miss subscribers
    // registered later.
    let (event_tx, _) = tokio::sync::broadcast::channel(SSE_CHANNEL_CAPACITY);
    let webhook_service =
        WebhookService::new(pool.clone()).with_write_actor(write_actor_handle.clone());
    // Prime the "any webhook enabled" cache so the subscriber skips its
    // per-event query when no webhooks are configured (the common case).
    if let Err(e) = webhook_service.refresh_enabled_cache().await {
        tracing::warn!(error = %e, "webhook enabled-cache refresh failed");
    }
    let activity_feed_service =
        ActivityFeedService::new(events_pool.clone()).with_config_store(config_store.clone());
    let mut events = EventBus::new();
    events.subscribe(LoggingSubscriber);
    events.subscribe(SseSubscriber::new(event_tx.clone()));
    events.subscribe(WebhookSubscriber::new(webhook_service.clone()));
    events.subscribe(ActivityFeedSubscriber::new(activity_feed_service.clone()));

    // Settings service — runtime config read/apply/reset through the store.
    let settings_service = mariner_core::services::SettingsService::new(config_store.clone())
        .with_write_actor(write_actor_handle.clone())
        .with_events(events.clone());

    let enrichment =
        build_enrichment_service(pool.clone(), &config, &events, write_actor_handle.clone()).await;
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

    // Resolve hardware acceleration from the unified `[hardware]` block: each
    // direction (encoding / decoding) is an enabled switch plus a device id
    // (`"none"` = auto-detect, or `"<mechanism>:<index>"` from the detected-
    // device list). Encoding drives the HLS ladder + direct transcode;
    // decoding drives trickplay sprite generation. An init-level probe — one
    // real encode (and, for decode, a real hwaccel decode) — verifies each
    // selected mechanism, so a GPU/driver/ffmpeg-build mismatch that
    // `-encoders` would miss surfaces here as a clear warning and fails
    // CLOSED (software) instead of silently degrading every session.

    // ── Encoding ──
    let encode_plan = mariner_core::accel_plan(&config.hardware.encoding);
    let mut encode_mechanism = encode_plan.mechanism;
    let encode_device = encode_plan.device;
    let mut encode_reason: Option<String> = None;
    // When the user leaves the device id unset (`none`) but keeps encoding
    // enabled, Mariner picks the default by probing the auto-detect candidates
    // in order (VAAPI, then NVENC) and using the first that passes. An
    // explicit device id always wins.
    let auto_detect_encode = encode_plan.auto_detect && config.hardware.probe;
    if auto_detect_encode {
        for candidate in mariner_core::AUTO_DETECT_CANDIDATES {
            let enc = mariner_core::h264_encoder_for(candidate, encode_device);
            match mariner_core::probe_ladder_encoder(&enc, true).await {
                Ok(()) => {
                    tracing::info!(
                        mechanism = candidate.label(),
                        "auto-detected hardware encoding mechanism"
                    );
                    encode_mechanism = candidate;
                    encode_reason = None;
                    break;
                }
                Err(reason) => {
                    tracing::warn!(
                        mechanism = candidate.label(),
                        error = %reason,
                        "candidate unavailable; trying next"
                    );
                    encode_reason = Some(reason);
                }
            }
        }
    } else if encode_mechanism.is_active() {
        // Explicit mechanism (a disabled direction resolves to `None`, so
        // `is_active` implies the toggle is on). Probe the mechanism's H.264
        // encoder — the mechanism gate; the output codec's own probe follows.
        let probe_encoder = mariner_core::h264_encoder(&config.hardware.encoding);
        match mariner_core::probe_ladder_encoder(&probe_encoder, config.hardware.probe).await {
            Ok(()) => {}
            Err(reason) => {
                tracing::warn!(
                    device = config.hardware.encoding.device,
                    error = %reason,
                    "hardware encoding unavailable; falling back to software"
                );
                encode_reason = Some(reason);
            }
        }
    }
    // The HLS ladder's output codec: `h264` by default;
    // `hevc`/`av1` are hardware-only and per-codec-probed below. A codec the
    // selected mechanism can't encode (no hardware, or e.g. AV1 on QSV/
    // VideoToolbox) falls back to the H.264 ladder — the always-available
    // default.
    let output_codec = mariner_core::OutputCodec::parse(&config.hls.output_video_codec)
        .unwrap_or(mariner_core::OutputCodec::DEFAULT);
    // The H.264 fallback ladder. After a successful auto-detect the config
    // device id is still `"none"` — resolve against the DETECTED mechanism so
    // the fallback keeps the hardware that was just validated.
    let fallback_h264 = || {
        if encode_mechanism.is_active() && encode_plan.auto_detect {
            mariner_core::h264_encoder_for(encode_mechanism, encode_device)
        } else {
            mariner_core::h264_encoder(&config.hardware.encoding)
        }
    };
    let mut hls_encoder = if encode_reason.is_none() {
        // Auto-detect case: `ladder_encoder_for` would re-read the `"none"`
        // device id and resolve every non-H264 codec to `None` — use the
        // detected mechanism instead.
        let resolved = if encode_plan.auto_detect && encode_mechanism.is_active() {
            mariner_core::ladder_encoder_for_mechanism(
                encode_mechanism,
                encode_device,
                output_codec,
            )
        } else {
            mariner_core::ladder_encoder_for(output_codec, &config.hardware.encoding)
        };
        match resolved {
            Some(enc) => enc,
            None => {
                tracing::warn!(
                    codec = output_codec.label(),
                    "HLS output codec unavailable on the selected mechanism; using the H.264 ladder"
                );
                fallback_h264()
            }
        }
    } else {
        LadderEncoder::software()
    };
    // A non-H264 output codec is verified with its OWN probe (the mechanism
    // probe above only proves the H.264 encoder — e.g. VCN-2 encodes HEVC but
    // not AV1, so `av1_vaapi` must fail closed to the H.264 ladder).
    if output_codec != mariner_core::OutputCodec::H264 && hls_encoder.is_hardware() {
        match mariner_core::probe_ladder_encoder(&hls_encoder, config.hardware.probe).await {
            Ok(()) => {
                tracing::info!(
                    codec = output_codec.label(),
                    encoder = hls_encoder.name,
                    "HLS output codec verified"
                );
            }
            Err(reason) => {
                tracing::warn!(
                    codec = output_codec.label(),
                    error = %reason,
                    "HLS output codec unavailable; falling back to the H.264 ladder"
                );
                hls_encoder = fallback_h264();
            }
        }
    }
    // HLS also decodes the SOURCE on the same GPU — decode is the
    // CPU-heavy part of a session, and the encode probe only proves the
    // encoder path. A GPU can encode yet fail decode (the trickplay VAAPI
    // outage class), so run a separate decode probe; on failure keep the
    // hardware ENCODER but drop the `-hwaccel` flag so sessions decode on
    // CPU instead of every session paying a failed spawn + software retry.
    if hls_encoder.hw_decode_enabled() {
        match mariner_core::probe_h264_decode(
            encode_mechanism,
            encode_device,
            config.hardware.probe,
        )
        .await
        {
            Ok(()) => {
                tracing::info!(
                    mechanism = encode_mechanism.label(),
                    device = encode_device,
                    "HLS hardware decode available"
                );
            }
            Err(reason) => {
                tracing::warn!(
                    mechanism = encode_mechanism.label(),
                    error = %reason,
                    "hardware decode unavailable for HLS — decoding on CPU (encoding stays hardware)"
                );
                hls_encoder = hls_encoder.with_hw_decode(false);
            }
        }
    }
    // The direct-transcode/download path keys off the resolved encode
    // mechanism and supports every mechanism with an encoder mapping — NVENC
    // and VAAPI today (VAAPI emits `-vaapi_device` before `-i` + a
    // `format=nv12,hwupload` upload graph, the same shape the HLS encode
    // uses). One resolution controls HLS and direct transcode together.
    let direct_transcode_mech = if encode_reason.is_none() {
        match encode_mechanism {
            Mechanism::Nvenc | Mechanism::Vaapi => Some(encode_mechanism),
            // QSV/Videotoolbox/Vulkan have no generic direct-transcode
            // encoder mapping today — keep those paths software.
            _ => None,
        }
    } else {
        None
    };
    // Prepared copies reuse the resolved encoding mechanism (HLS and downloads
    // never drift). Verify each codec's encoder with the same probe as HLS so a
    // device that cannot actually encode HEVC/AV1 falls back to software
    // before a user queues a copy, not when it runs.
    let mut download_encoders = mariner_core::services::DownloadEncoders::resolve(
        if encode_reason.is_none() && config.hardware.encoding.enabled {
            Some(encode_mechanism)
        } else {
            None
        },
        encode_device,
    );
    download_encoders.verify(config.hardware.probe).await;
    tracing::info!(
        codecs = ?download_encoders.hardware_codecs(),
        "download hardware encoders"
    );

    tracing::info!(
        encoding_enabled = config.hardware.encoding.enabled,
        encoding_device = %config.hardware.encoding.device,
        effective_encode = encode_mechanism.label(),
        encode_probe_error = ?encode_reason,
        direct_transcode = ?direct_transcode_mech,
        "hardware encoding"
    );

    // ── Decoding ──
    // The decode path (trickplay) is validated with a real hwaccel decode
    // (`HwAccel::validate` decodes an encoded clip with the runtime flags),
    // the same fail-closed semantics as encoding. The candidate list + device
    // come from `mariner_core::decode_probe_plan` (pure, unit-tested): an
    // explicit decode device wins; auto inherits the resolved encode
    // mechanism AND device when the encode probe passed.
    use mariner_core::HwAccel;
    let (decode_candidates, decode_device) = mariner_core::decode_probe_plan(
        mariner_core::accel_plan(&config.hardware.decoding),
        encode_mechanism,
        encode_device,
        encode_reason.is_none(),
    );
    let mut decode_hwaccel = HwAccel::None;
    let mut decode_mechanism_label = "none";
    let mut decode_reason: Option<String> = None;
    for candidate in decode_candidates {
        let hw = HwAccel::from_config(candidate.label());
        match hw.validate(mariner_core::FFMPEG, decode_device).await {
            Ok(()) => {
                tracing::info!(
                    mechanism = candidate.label(),
                    device = decode_device,
                    "hardware decoding available"
                );
                decode_hwaccel = hw;
                decode_mechanism_label = candidate.label();
                decode_reason = None;
                break;
            }
            Err(reason) => {
                tracing::warn!(
                    mechanism = candidate.label(),
                    error = %reason,
                    "hardware decoding unavailable; trying next"
                );
                decode_reason = Some(reason);
            }
        }
    }
    tracing::info!(
        decoding_enabled = config.hardware.decoding.enabled,
        decoding_device = %config.hardware.decoding.device,
        effective_decode = decode_mechanism_label,
        decode_probe_error = ?decode_reason,
        "hardware decoding"
    );

    // Per-codec GPU-ladder capability (Issue 19 follow-up): the full-GPU
    // ladder needs the device to SURFACE-decode the source codec. The h264/
    // hevc verdict is the decode probe above; AV1 is the notable exception
    // (VCN-2 has no AV1 hw decode), so probe it separately and tell the HLS
    // service — AV1 sources start on the CPU chain when the device can't.
    // Gated on the ladder actually being in play (VAAPI mechanism, gpu_ladder
    // on, hw decode engaged): otherwise the probe would burn a libaom-av1
    // encode + hw decode at every boot for a signal nothing consumes, and the
    // static allowlist governs instead.
    let av1_hw_decode = if hls_encoder.uses_gpu_ladder() && hls_encoder.hw_decode_enabled() {
        mariner_core::probe_codec_decode(
            encode_mechanism,
            encode_device,
            config.hardware.probe,
            "av1",
        )
        .await
    } else {
        true
    };
    tracing::info!(av1_hw_decode, "HLS AV1 hardware decode");

    // Build the trickplay service. Generation runs as `trickplay` jobs on the
    // shared on-demand queue (registered below with the rest of the catalog).
    let trickplay_svc = build_trickplay_service(
        pool.clone(),
        &config,
        &events,
        &write_actor_handle,
        config_store.clone(),
        decode_hwaccel,
        decode_device,
    )
    .await;

    let mut state = AppState::new(
        pool.clone(),
        Some(config.auth.session_expiry_hours as i64 * 3600),
    )
    .with_config_management(config_store.clone(), settings_service)
    .with_hardware_if(direct_transcode_mech, encode_device);
    // R1: a direct transcode's child must stop even when its HTTP response is
    // no longer being polled during the drain.
    state.transcode_service = state
        .transcode_service
        .with_shutdown(media_shutdown.clone());
    // Per-library mount circuit breaker: fail fast on a hung/dead mount and
    // bound probes. Shared by browse (503 when offline) and the scanner
    // (probe before a walk).
    let mount_health = mariner_core::services::MountHealth::new(pool.clone());
    state = state.with_mount_health(mount_health.clone());
    // Inject the WriteActor handle into all migrated services.
    state = state.with_write_actor_all(&write_actor_handle);
    // Attach the runtime config store to the hot-read services.
    state.auth_service = state.auth_service.with_config_store(config_store.clone());

    // Skip intro/credits marker service. Null when disabled by
    // config — the markers endpoints then return 503 (trickplay contract).
    if config.markers.enabled {
        let marker_svc =
            mariner_core::services::MarkerService::new(pool.clone(), write_actor_handle.clone());
        state = state.with_markers(marker_svc);
    } else {
        tracing::info!("markers disabled by config");
    }

    // Phase 2B: per-season analysis service. Built only when markers are
    // enabled; fed like trickplay — on-demand (the GET-markers read-side
    // self-heal) + the manual admin sweep — never by scans. Work runs as
    // `marker_analysis` jobs on the shared queue.
    let marker_analysis_svc =
        build_marker_analysis_service(pool.clone(), &config, write_actor_handle.clone());
    if let Some(svc) = marker_analysis_svc.clone() {
        state = state.with_marker_analysis(svc);
    }

    // Wire the admin introspection services with config-backed paths. The
    // system service owns uptime (started_at) and the server display name;
    // the item service owns the delete-path cache directories.
    {
        use mariner_core::services::{ItemService, OidcStatus, StorageDirs, SystemService};
        let data_dir = config
            .database
            .path
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| std::path::PathBuf::from("./data"));
        let oidc = config.oidc.issuer_url.as_ref().map(|_| OidcStatus {
            issuer_url: config.oidc.issuer_url.clone(),
            auto_provision: config.oidc.auto_provision,
        });
        let started_at = std::time::Instant::now();
        let system_svc = SystemService::new(
            pool.clone(),
            config.server.name.clone(),
            StorageDirs::new(
                data_dir,
                config.downloads.cache_dir.clone(),
                config.subtitles.cache_dir.clone(),
                config.hls.cache_dir.clone(),
                config.trickplay.cache_dir.clone(),
                config.remux.cache_dir.clone(),
            ),
            oidc,
            started_at,
        )
        .with_config_store(config_store.clone());
        state = state.with_system_service(system_svc);
        let item_svc = ItemService::new(pool.clone()).with_write_actor(write_actor_handle.clone());
        state = state.with_item_service(item_svc);
        // Both the item and library services clean the same per-item caches;
        // applied once from config so there is no stale delegation between them.
        state = state.with_cleaners(mariner_core::services::CacheCleaner::new(
            config.subtitles.cache_dir.clone(),
            config.trickplay.cache_dir.clone(),
            config.images.cache_dir.clone(),
            config.remux.cache_dir.clone(),
        ));
    }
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
        .with_shutdown(media_shutdown.clone())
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

    // Wire the subtitle service with the configured cache dir — the AppState
    // default hardcodes `./data/subtitles` and would silently ignore
    // `config.subtitles.cache_dir` (and thus MARINER_SUBTITLES__CACHE_DIR).
    // Re-attach the write actor: with_write_actor_all ran on the AppState
    // default, which this replacement discards.
    {
        use mariner_core::services::SubtitleService;
        let mut subtitle_service =
            SubtitleService::with_cache_dir(pool.clone(), config.subtitles.cache_dir.clone())
                .with_write_actor(write_actor_handle.clone())
                .with_pre_extract(config.subtitles.pre_extract)
                .with_download_languages(config.subtitles.download.languages.clone());
        // Build every enabled+configured provider, in priority order. The
        // gateway is only attached when at least one provider is usable;
        // otherwise search/download stays disabled (422).
        let provider_config = &config.subtitles.download;
        let providers = build_subtitle_providers(provider_config);
        if !providers.is_empty() {
            let gateway = mariner_core::SubtitleGateway::new().with_providers(providers);
            tracing::info!(
                providers = ?gateway.provider_names(),
                languages = ?provider_config.languages,
                "subtitle provider download enabled"
            );
            subtitle_service = subtitle_service.with_gateway(gateway);
        }
        if let Some(probe) = state.probe_service.clone() {
            subtitle_service = subtitle_service.with_probe_service(probe);
        }
        // Subtitle pre-extraction is a scheduled task (`warm_subtitles`),
        // registered below when `[subtitles] pre_extract` is on.
        state = state.with_subtitles(subtitle_service);
    }

    // Wire the download service with configured cache dir + TTL, and hand it
    // the subtitle service so a requested track can be burned into the
    // offline rendition.
    let subtitle_service = state.subtitle_service.clone();
    state = state.with_downloads(
        wire_download_service(
            pool.clone(),
            &config,
            config_store.clone(),
            write_actor_handle.clone(),
            download_encoders,
            &events,
        )
        .with_subtitle_service(subtitle_service),
    );

    // Wire the HLS service with the configured cache dir + TTL and the
    // resolved `[hardware]` encoder (the AppState default is./data/hls,
    // software-only).
    state = state.with_hls(
        wire_hls_service(&config, hls_encoder, av1_hw_decode).with_shutdown(media_shutdown.clone()),
    );

    // Wire the remux (Direct Stream) service from `[remux]` — the AppState
    // default is./data/remux with the stock concurrency/TTL.
    state = state.with_remux(wire_remux_service(&config).with_shutdown(media_shutdown.clone()));

    // Wire the local artwork cache — the fetch-through proxy routes
    // and the enrichment prefetch hook. A client-build failure here means the
    // TLS backend is broken — the process cannot serve anything anyway.
    {
        use mariner_core::services::ImageService;
        let image_svc = match ImageService::new(
            pool.clone(),
            config.images.cache_dir.clone(),
            config.images.enabled,
            config.images.max_concurrent_downloads,
        ) {
            Ok(service) => service.with_write_actor(write_actor_handle.clone()),
            Err(error) => {
                // A client-build failure means the TLS backend is broken; the
                // process cannot serve anything, so fail loudly and cleanly.
                tracing::error!(%error, "image service: cannot build the shared HTTP client");
                std::process::exit(1);
            }
        };
        tracing::info!(
            cache_dir = ?config.images.cache_dir,
            enabled = config.images.enabled,
            max_concurrent = config.images.max_concurrent_downloads,
            max_cache_mb = config.images.max_cache_mb,
            prefetch = config.images.prefetch,
            "images configured"
        );
        state = state.with_images(image_svc.clone());
        // Freshly enriched items prefetch their artwork so first
        // render is offline-safe instead of waiting for a first view.
        if let Some(svc) = state.enrichment_service.take() {
            state.enrichment_service = if config.images.prefetch {
                Some(svc.with_image_prefetch(image_svc))
            } else {
                Some(svc)
            };
        }

        // Image cache maintenance runs as a scheduled task (`image_maintenance`,
        // daily) registered below; keep the startup pass so a stale cache is
        // self-healed immediately on boot.
        {
            use mariner_core::services::{ImageMaintenance, MaintenanceTask};
            let maintenance = ImageMaintenance::new(
                pool.clone(),
                config.images.cache_dir.clone(),
                config.images.max_cache_mb,
            )
            .with_write_actor(write_actor_handle.clone());
            // Background: never block readiness on a large cache sweep.
            tokio::spawn(async move {
                let now = mariner_core::util::now_secs().unwrap_or(0);
                let report = maintenance.run(now).await;
                tracing::info!(?report, "image cache maintenance: startup pass");
            });
        }
    }

    // Wire the shared webhook + activity-feed services into app state so the
    // route handlers and the subscribers operate on the same instances.
    state.webhook_service = webhook_service;
    state.activity_feed_service = activity_feed_service;

    state.events = events;
    state.event_broadcast = event_tx;
    // Party presence events (`party.created`/`party.ended`) ride the
    // viewer-scoped SSE stream: re-point the party service at the LIVE
    // broadcast channel (with_hls ran before this replacement and captured the
    // AppState default sender, which no client ever reads —).
    state.party_service = state
        .party_service
        .with_presence_events(state.event_broadcast.clone());

    // A restore applied at boot happened before the bus existed — announce it
    // now that every subscriber is registered.
    if let Some(backup_id) = restored_backup_id {
        state
            .events
            .publish(&mariner_core::events::BackupRestored { backup_id })
            .await;
    }

    // Build the scan orchestrator on the fully-populated bus (all subscribers
    // registered above). Spawn independent background worker pools for
    // enrichment and probing — each pool has its own concurrency and processes
    // items from the shared queue populated by the walk phase. Pools are
    // plug-and-play: omit a pool and that stage is skipped with zero code
    // changes elsewhere. Trickplay is deliberately NOT attached: scans never
    // feed it (on-demand + the manual admin pass do), so its background
    // activity must not gate re-scans.
    let mut orch = mariner_core::scanner::ScanOrchestratorService::new(
        pool.clone(),
        mariner_core::scanner::ScannerService::with_event_bus(pool.clone(), state.events.clone())
            .with_write_actor(write_actor_handle.clone()),
        state.events.clone(),
        Some(write_actor_handle.clone()),
    )
    .with_mount_health(mount_health.clone());

    // Enrichment pool: metadata (provider search + fetch + DB write).
    if let Some(ref svc) = state.enrichment_service {
        let pool = svc.spawn_pool();
        tracing::info!(
            workers = svc.max_concurrent,
            "enrichment worker pool spawned"
        );
        orch = orch.with_enrichment_pool(pool);
    }

    // Probe: ffprobe technical info. Gated by probe_enabled config. The same
    // service is shared between the scan orchestrator (batch enqueue) and
    // AppState (on-demand probe from the API); work runs as `probe` jobs on
    // the shared queue. Probing never feeds trickplay — sprite generation is
    // on-demand / manual only, so scans stay independent of trickplay's speed.
    if config.enrichment.probe_enabled {
        if let Some(ref svc) = state.probe_service {
            tracing::info!("probe jobs registered on the shared queue");
            orch = orch.with_probe(svc.clone());
        }
    } else {
        tracing::info!("probe disabled by config — kind not registered");
    }

    state.scan_orchestrator = orch.clone();

    // Mount-health retry tick: re-probe libraries whose circuit is open and
    // whose backoff elapsed. Each spawn is bounded by the registry's
    // semaphores (one per library, two global), so the tick can never flood
    // the blocking pool; probe_due is a no-op when every mount is healthy.
    {
        let mount_health = mount_health.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(std::time::Duration::from_secs(15));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                ticker.tick().await;
                mount_health.probe_due();
            }
        });
    }

    // Scan-schedule CRUD service + the generic scheduler engine that ticks it
    // and every global maintenance task. One 60 s tick replaces the ad-hoc
    // background loops; the first tick fires immediately so a window that fell
    // due while the server was down runs within seconds.
    let queue_recovery: mariner_core::services::QueueRecoveryReport;
    {
        use mariner_core::services::{
            DbMaintenance, ExecutorRegistry, ImageMaintenance, JobDeps, QueueConfig, QueueService,
            ScheduleService, SchedulerService, builtin_jobs,
        };

        let schedule_service = ScheduleService::new(pool.clone())
            .with_write_actor(write_actor_handle.clone())
            .with_events(state.events.clone());
        state = state.with_schedule_service(schedule_service);

        // Every built-in job is registered from the catalog — see
        // `core::services::ops::scheduler::builtins`. Adding a job touches only
        // that module. The queue's global cap is passed to the catalog so
        // background kinds (notably probe) cannot fill every slot and starve
        // an interactive download.
        let queue_max_concurrent = config.jobs.max_concurrent.clamp(1, 16);
        let registry = ExecutorRegistry::from_jobs(builtin_jobs(
            JobDeps {
                scanner: orch,
                auth: state.auth_service.clone(),
                activity_feed: state.activity_feed_service.clone(),
                downloads: state.download_service.clone(),
                hls: state.hls_service.clone(),
                remux: state.remux_service.clone(),
                images: ImageMaintenance::new(
                    pool.clone(),
                    config.images.cache_dir.clone(),
                    config.images.max_cache_mb,
                )
                .with_write_actor(write_actor_handle.clone()),
                db: DbMaintenance::new(write_actor_handle.clone()),
                subtitles: config
                    .subtitles
                    .pre_extract
                    .then(|| state.subtitle_service.clone()),
                trickplay: state.trickplay_service.clone(),
                markers: state.marker_analysis.clone(),
                probe: config
                    .enrichment
                    .probe_enabled
                    .then(|| state.probe_service.clone())
                    .flatten(),
            },
            queue_max_concurrent,
        ));

        // The on-demand queue resolves the same catalog through the same
        // registry: a job is defined once and can be scheduled, queued, or
        // both. Every background pool (trickplay, marker analysis, probe,
        // download) is now admitted here.
        let queue = QueueService::new(pool.clone(), registry.clone())
            .with_write_actor(write_actor_handle.clone())
            .with_events(state.events.clone())
            .with_config(QueueConfig {
                max_concurrent: queue_max_concurrent,
                retry_base_seconds: 30,
            });
        {
            // Only kinds whose policy opts into politeness consult this gate;
            // it counts live HLS transcode sessions, not direct play. The
            // gate receives the candidate row so the watched item's own
            // generation/analysis runs during playback.
            let hls = state.hls_service.clone();
            queue.set_politeness(std::sync::Arc::new(move |job| {
                if hls.active_sessions() == 0 {
                    return false;
                }
                match job.kind.as_str() {
                    mariner_core::services::TRICKPLAY_JOB_KIND => {
                        let watched = job
                            .subject
                            .as_deref()
                            .and_then(|value| mariner_core::ItemId::parse_str(value).ok())
                            .is_some_and(|item_id| hls.is_item_active(&item_id));
                        !watched
                    }
                    mariner_core::services::MARKER_ANALYSIS_JOB_KIND => {
                        !job_config_mentions_active_item(&job.config, |item_id| {
                            hls.is_item_active(item_id)
                        })
                    }
                    // Every other polite kind defers wholesale.
                    _ => true,
                }
            }));
        }
        match queue.start().await {
            Ok(recovery) => queue_recovery = recovery,
            Err(e) => {
                // A queue that cannot recover is not a degraded mode: every
                // queued feature would silently stall, so fail the boot.
                tracing::error!(error = %e, "job queue failed to start");
                std::process::exit(1);
            }
        }
        let queue_cell = std::sync::Arc::new(tokio::sync::OnceCell::new());
        let _ = queue_cell.set(queue.clone());
        // The API-facing service enqueues; the handler copy captured by the
        // registry does not need the queue (it only runs the transcode).
        state.download_service = state.download_service.clone().with_queue(queue.clone());
        // Trickplay, marker analysis and probe share the same pattern: the
        // service captured by the registry gets the queue through a shared
        // `OnceLock`, so producers and handlers observe one admission point.
        if let Some(service) = state.trickplay_service.clone() {
            state.trickplay_service = Some(service.with_queue(queue.clone()));
        }
        if let Some(service) = state.marker_analysis.clone() {
            state.marker_analysis = Some(service.with_queue(queue.clone()));
        }
        if let Some(service) = state.probe_service.clone() {
            state.probe_service = Some(service.with_queue(queue.clone()));
        }
        {
            // Item-aware politeness: the watched item's own sprite/analysis is
            // enqueued at `WATCHED_PRIORITY`, so the queue gate can run it while
            // playback is live and defer everything else.
            let hls = state.hls_service.clone();
            if let Some(service) = state.trickplay_service.clone() {
                let hls = hls.clone();
                state.trickplay_service =
                    Some(service.with_watch_gate(std::sync::Arc::new(move |item_id| {
                        hls.is_item_active(item_id)
                    })));
            }
            if let Some(service) = state.marker_analysis.clone() {
                state.marker_analysis =
                    Some(service.with_watch_gate(std::sync::Arc::new(move |item_id| {
                        hls.is_item_active(item_id)
                    })));
            }
        }
        state = state.with_queue_service(queue);

        let scheduler = SchedulerService::new(pool.clone(), registry)
            .with_write_actor(write_actor_handle.clone())
            .with_events(state.events.clone())
            .with_max_concurrent_jobs(config.scheduler.max_concurrent_jobs)
            .with_queue(queue_cell);
        if let Err(e) = scheduler.ensure_seeded().await {
            tracing::warn!(error = %e, "scheduled-task seeding failed");
        }
        let ticker = scheduler.clone();
        tokio::spawn(async move {
            loop {
                let now = mariner_core::util::now_secs().unwrap_or(0);
                match ticker.tick(now).await {
                    Ok(0) => {}
                    Ok(n) => tracing::debug!("scheduled tasks fired: {n}"),
                    Err(e) => tracing::warn!("scheduled-task tick error: {e}"),
                }
                tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            }
        });
        state = state.with_scheduler_service(scheduler);
    }

    // Party background tasks: the 1 Hz transport heartbeat keeps a
    // Live party's followers in drift-corrected sync; the 15 s sweep evicts
    // seats past the disconnect grace, tears down empty rooms, and recovers a
    // Live room's crashed shared session (1S: a completed session leaves the
    // party alive — it ends by presence, never by encoder exit). The sweep
    // needs the stream/playback/events trio to re-mint.
    {
        use mariner_core::services::party::{PARTY_HEARTBEAT_INTERVAL, PARTY_SWEEP_INTERVAL};
        let heartbeat = state.party_service.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(PARTY_HEARTBEAT_INTERVAL);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                ticker.tick().await;
                heartbeat.heartbeat_tick(std::time::Instant::now()).await;
            }
        });
        let sweeper = state.party_service.clone();
        let stream = state.stream_service.clone();
        let playback = state.playback_service.clone();
        let events = state.events.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(PARTY_SWEEP_INTERVAL);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                ticker.tick().await;
                sweeper
                    .sweep_tick(std::time::Instant::now(), &stream, &playback, &events)
                    .await;
            }
        });
    }

    // Wire the backup service against the config-backed paths.
    {
        use mariner_core::services::BackupService;
        let backup_service = BackupService::new(
            pool.clone(),
            config.database.path.clone(),
            config.database.backups_dir.clone(),
            config.server.name.clone(),
        )
        .with_write_actor(write_actor_handle.clone())
        .with_events(state.events.clone());
        state = state.with_backup_service(backup_service);
    }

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

    // R2 crash-only startup reconciliation: everything a hard kill left behind
    // (stale HLS dirs, interrupted remux partials/tombstones, app temp files,
    // orphan ffmpeg, ephemeral registries) is reclaimed here, before the
    // listener is bound. The report is one structured log event, not an
    // artifact; the database/queue/pipeline outcomes were captured at their
    // boot points above.
    {
        use mariner_core::services::{DEFAULT_STALE_PARTIAL_GRACE, StartupReconciler};
        let reconciler = StartupReconciler::new()
            .with_hls_cache(
                config.hls.cache_dir.clone(),
                Duration::from_secs(config.hls.teardown_grace_seconds),
            )
            .with_remux_cache(
                config.remux.cache_dir.clone(),
                Duration::from_secs(config.remux.ttl_seconds),
                state.remux_service.retry_after(),
                DEFAULT_STALE_PARTIAL_GRACE,
            )
            .with_download_cache(
                config.downloads.cache_dir.clone(),
                DEFAULT_STALE_PARTIAL_GRACE,
            )
            .with_image_cache(config.images.cache_dir.clone(), DEFAULT_STALE_PARTIAL_GRACE)
            .with_hls_service(state.hls_service.clone())
            .with_remux_service(state.remux_service.clone())
            .with_party_registry(state.party_service.registry())
            .with_database(database_report)
            .with_pipeline_rows_reset(pipeline_rows_reset)
            .with_queue_recovery(queue_recovery);
        let report = reconciler.run().await;
        report.log();
    }

    // Captured before `state` moves into the router: a shutdown signal drains
    // the queue (running jobs are requeued as interruptions, not failed).
    let queue_for_shutdown = state.queue_service.clone();
    let pool_for_shutdown = pool.clone();
    let router = create_router(state, config.server.trusted_proxies.clone());

    // Direct TLS is not implemented yet — the config fields exist and are
    // documented, so fail loud instead of silently serving
    // plaintext to an operator who believes they are on HTTPS.
    if config.server.tls_cert_path.is_some() || config.server.tls_key_path.is_some() {
        tracing::error!(
            "direct TLS is not implemented yet — remove `server.tls_cert_path`/\
             `server.tls_key_path` from your config and terminate TLS at a reverse proxy \
             (see docs/remote-access.md)"
        );
        std::process::exit(1);
    }

    let addr: SocketAddr =
        match format!("{}:{}", config.server.bind_address, config.server.port).parse() {
            Ok(addr) => addr,
            Err(e) => {
                tracing::error!("invalid bind address: {e}");
                std::process::exit(1);
            }
        };
    tracing::info!("listening on {}", addr);
    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(listener) => listener,
        Err(e) => {
            tracing::error!("failed to bind {addr}: {e}");
            std::process::exit(1);
        }
    };
    let serve_result = axum::serve(
        listener,
        // ConnectInfo: the auth rate limiter keys on the client IP; without
        // this the ForwardedHeadersLayer never sees a peer address and every
        // client falls back to the shared `unknown` bucket.
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        shutdown_signal().await;
        tracing::info!("shutdown signal received — draining the job queue");
        // A second SIGTERM/SIGINT skips the bounded teardown and exits now.
        // Docker sends SIGKILL after its stop grace; this gives an operator an
        // explicit escape hatch on a slow or hung teardown.
        tokio::spawn(async {
            shutdown_signal().await;
            tracing::warn!("second shutdown signal — exiting immediately");
            std::process::exit(1);
        });
        // Sequence: stop the queue (which cancels running jobs), cancel and
        // cull media children with a bounded grace, then stop the single
        // SQLite writer and checkpoint the WAL. Children never write the
        // database, but keeping them ahead of the writer means no worker can
        // enqueue new write work while the actor is draining.
        queue_for_shutdown.shutdown().await;
        let report = media_shutdown
            .shutdown(mariner_core::shutdown::DEFAULT_SHUTDOWN_GRACE)
            .await;
        tracing::info!(
            finished = report.finished,
            aborted = report.aborted,
            abandoned = report.abandoned,
            "media children stopped"
        );
        // Stop accepting writes, let the actor drain its queued batch, then
        // checkpoint. A hung write must not block shutdown forever.
        write_actor_handle.shutdown();
        if tokio::time::timeout(std::time::Duration::from_secs(10), write_actor_task)
            .await
            .is_err()
        {
            tracing::warn!("write actor did not drain within 10s; proceeding");
        }
        if let Err(e) = mariner_core::boot::checkpoint_wal(&pool_for_shutdown).await {
            tracing::warn!(error = %e, "shutdown WAL checkpoint failed");
        }
    })
    .await;

    // Flush queued telemetry spans before the process exits (dropping the
    // provider shuts the batch processor down with a timeout).
    telemetry_guard.shutdown();

    if let Err(e) = serve_result {
        tracing::error!("server error: {e}");
        std::process::exit(1);
    }
}

/// Resolve on the first shutdown signal (Ctrl-C or SIGTERM).
///
/// Docker sends SIGTERM on every deploy; without this the process is killed
/// abruptly and running jobs are recovered by boot reconciliation only.
async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(e) = tokio::signal::ctrl_c().await {
            tracing::warn!(error = %e, "cannot listen for Ctrl-C");
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(e) => {
                tracing::warn!(error = %e, "cannot listen for SIGTERM");
                std::future::pending::<()>().await;
            }
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
}

fn init_tracing(
    config: &Config,
) -> (
    tracing_subscriber::reload::Handle<
        tracing_subscriber::filter::EnvFilter,
        tracing_subscriber::Registry,
    >,
    TelemetryGuard,
) {
    let env_filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(config.log_level.as_str()));

    let (filter_layer, reload_handle) = tracing_subscriber::reload::Layer::new(env_filter);

    let fmt_layer = tracing_subscriber::fmt::layer()
        .with_target(false)
        .with_writer(std::io::stderr);

    // Build the OTLP pipeline before the subscriber: the layer needs the
    // tracer, and a configuration/export failure must degrade to "logs only",
    // never to a failed boot.
    #[cfg(feature = "telemetry")]
    let telemetry = match mariner_core::telemetry::Telemetry::init(&config.telemetry) {
        Ok(telemetry) => telemetry,
        Err(error) => {
            // tracing is not initialized yet — report on stderr.
            eprintln!("warning: telemetry export disabled: {error}");
            None
        }
    };

    #[cfg(feature = "telemetry")]
    match &telemetry {
        Some(telemetry) => {
            tracing_subscriber::registry()
                .with(filter_layer)
                .with(fmt_layer)
                .with(tracing_opentelemetry::layer().with_tracer(telemetry.tracer()))
                .init();
        }
        None => {
            tracing_subscriber::registry()
                .with(filter_layer)
                .with(fmt_layer)
                .init();
        }
    }

    #[cfg(not(feature = "telemetry"))]
    {
        tracing_subscriber::registry()
            .with(filter_layer)
            .with(fmt_layer)
            .init();
    }

    #[cfg(feature = "telemetry")]
    let guard = TelemetryGuard {
        _telemetry: telemetry,
    };
    #[cfg(not(feature = "telemetry"))]
    let guard = TelemetryGuard;

    (reload_handle, guard)
}

/// Keeps the OTLP provider alive for the process lifetime when the feature is
/// compiled in; shutting it down flushes the batch processor.
#[cfg(feature = "telemetry")]
struct TelemetryGuard {
    // Held for the process lifetime: dropping it flushes the batch processor.
    _telemetry: Option<mariner_core::telemetry::Telemetry>,
}

/// No-op guard for the default build.
#[cfg(not(feature = "telemetry"))]
struct TelemetryGuard;

impl TelemetryGuard {
    /// Flush queued telemetry spans at shutdown.
    ///
    /// Consuming the guard drops the provider (which shuts the batch processor
    /// down with a timeout); the default build has nothing to flush.
    fn shutdown(self) {}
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

async fn build_enrichment_service(
    pool: sqlx::SqlitePool,
    config: &Config,
    events: &EventBus,
    write_actor: mariner_core::WriteActorHandle,
) -> Option<EnrichmentService> {
    use mariner_core::Gateway;
    use mariner_core::LibraryType;
    use mariner_core::ProviderError;
    use mariner_core::{FieldEnricher, MatchProvider};
    use mariner_core::{
        ItunesProvider, MusicBrainzProvider, TmdbProvider, TvdbProvider, WikipediaEnricher,
    };
    use std::collections::HashMap;

    // Resolve provider keys from the new config system.
    // This picks up keys from env vars (MARINER_PROVIDERS__*), TOML file,
    // and legacy fields (auto-mapped in Config::load).
    fn resolve_key(config: &Config, provider_name: &str) -> Option<String> {
        // A provider disabled in settings is treated as unconfigured — it is
        // never constructed (and the pipeline falls through to the rest).
        if !config.providers.provider_enabled(provider_name) {
            return None;
        }
        for lt in &[LibraryType::Movie, LibraryType::Tv, LibraryType::Music] {
            let cfg = config.providers.effective(lt);
            for entry in cfg.match_providers.iter().chain(cfg.field_enrichers.iter()) {
                if entry.name == provider_name
                    && let Some(ref key) = entry.key
                {
                    return Some(key.clone());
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
                // Issue 1: validate the key at boot — a bad token used to
                // surface only on the first enrichment run (and abort the
                // whole match chain). A definite rejection disables the
                // provider so the chain falls through; a transient probe
                // failure keeps it (requests retry naturally).
                match p.validate_credentials().await {
                    Ok(()) => {
                        tracing::info!(
                            "TMDb provider configured (language={})",
                            config.enrichment.metadata_language
                        );
                        match_registry.insert("tmdb", Arc::new(p));
                    }
                    Err(ProviderError::InvalidCredentials(msg)) => {
                        tracing::warn!(
                            "TMDb key rejected at startup — provider disabled ({msg}); movie/TV enrichment falls through to remaining providers"
                        );
                    }
                    Err(e) => {
                        tracing::warn!(
                            "TMDb credential probe failed (transient?) — keeping provider: {e}"
                        );
                        match_registry.insert("tmdb", Arc::new(p));
                    }
                }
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
            Ok(p) => match p.validate_credentials().await {
                Ok(()) => {
                    tracing::info!("TVDb provider configured");
                    match_registry.insert("tvdb", Arc::new(p));
                }
                Err(ProviderError::InvalidCredentials(msg)) => {
                    tracing::warn!(
                        "TVDb key rejected at startup — provider disabled ({msg}); TV enrichment falls through to TMDb"
                    );
                }
                Err(e) => {
                    tracing::warn!(
                        "TVDb credential probe failed (transient?) — keeping provider: {e}"
                    );
                    match_registry.insert("tvdb", Arc::new(p));
                }
            },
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
    config_store: std::sync::Arc<mariner_core::config_store::ConfigStore>,
    hwaccel: mariner_core::HwAccel,
    hwaccel_device: u32,
) -> Option<TrickplayService> {
    use mariner_core::FfmpegTrickplayRunner;

    if !config.trickplay.enabled {
        tracing::info!("trickplay disabled by config");
        return None;
    }

    // The decode selection is resolved once in `main` from `[hardware]
    // decoding` (auto-detect inherits the resolved encode mechanism, an
    // explicit device id wins, and the mechanism is validated with a real
    // hwaccel decode). A validation failure there degrades to software, so
    // this builder trusts the passed value — there is no per-feature hwaccel
    // config anymore.

    // Heads-up for wide software-decode pools: every generation job decodes
    // the whole file, so N concurrent jobs are N full software decodes. Auto
    // threading now divides the cores across jobs, but for large libraries
    // hardware decode is the difference between minutes and hours.
    if !hwaccel.is_active() && config.trickplay.max_concurrent > 2 {
        tracing::warn!(
            "trickplay: software decode with {} concurrent jobs — each job's auto thread budget is cores ÷ {} (capped at 4); consider enabling [hardware] decoding or a smaller max_concurrent for large libraries",
            config.trickplay.max_concurrent,
            config.trickplay.max_concurrent,
        );
    }

    // Create the cache directory on startup so the first generation doesn't
    // fail on a missing parent. std::fs is fine here — we're in main, not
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

    // Make the decode backend obvious at boot — the quickest way to confirm
    // trickplay is actually using the GPU: hardware (mechanism + device) or
    // software. A later warn here (circuit-breaker) means a hwaccel job
    // failed or exceeded its time budget and trickplay degraded to software.
    if hwaccel.is_active() {
        tracing::info!(
            hwaccel = ?hwaccel,
            device = hwaccel_device,
            "trickplay: hardware decode"
        );
    } else {
        tracing::info!("trickplay: software decode");
    }

    let runner = Arc::new(
        FfmpegTrickplayRunner::new(
            config.trickplay.interval_seconds,
            config.trickplay.thumb_width,
            config.trickplay.thumb_height,
            config.trickplay.tile_columns,
            config.trickplay.jpeg_quality,
            config.trickplay.ffmpeg_threads,
            config.trickplay.filter_threads,
            hwaccel,
            hwaccel_device,
            config.trickplay.max_concurrent,
        )
        .with_hwaccel_time_budget(config.trickplay.hwaccel_time_budget_secs)
        .with_hwaccel_recovery_grace(std::time::Duration::from_secs(
            config.trickplay.hwaccel_recovery_grace_secs,
        ))
        .with_overrides(std::sync::Arc::new(
            mariner_core::TrickplayConfigOverrides::new(config_store.clone()),
        )),
    );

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
    .with_write_actor(write_actor.clone())
    .with_config_store(config_store);
    // The queue is attached after it exists (boot order); the service shares
    // its `OnceLock` with the executor captured by the registry.
    Some(service)
}

// ── Marker analysis service builder ────────────────────

/// Build the per-season analysis service + worker pool. Returns `None` when
/// markers are disabled (the 503 contract). The thresholds are initial guesses
/// (plan B.2.6) — 2A corpus validation tunes them; nothing here is
/// architecture (D-9).
fn build_marker_analysis_service(
    pool: sqlx::SqlitePool,
    config: &Config,
    write_actor: WriteActorHandle,
) -> Option<mariner_core::services::MarkerAnalysisService> {
    use mariner_core::services::MarkerAnalysisService;

    if !config.markers.enabled || !config.markers.auto_detect {
        tracing::info!("marker analysis disabled by config");
        return None;
    }

    // Algorithm version: bump to force a library-wide re-analysis when the
    // detector or its tuning changes (D-7 freshness). 6 since 2026-09-02:
    // MIN_RUN_LEN adopted 20 → 15 (BB 16–17 s title cards now detected) —
    // any Completed row recorded at 5 would otherwise stay "fresh" and never
    // re-analyze the sub-20 s intros it missed.
    const ALGORITHM_VERSION: i64 = 6;

    let service = MarkerAnalysisService::new(
        pool,
        write_actor,
        ALGORITHM_VERSION,
        mariner_core::services::AnalysisSettings {
            intro_window_seconds: config.markers.intro_scan_window_seconds,
            credits_window_seconds: config.markers.credits_scan_window_seconds,
            intro_window_fraction: config.markers.intro_window_fraction,
            credits_window_fraction: config.markers.credits_window_fraction,
            min_episodes_for_detection: config.markers.min_episodes_for_detection,
            consensus_ratio: config.markers.consensus_ratio,
            fingerprint_tolerance: config.markers.fingerprint_tolerance,
            min_season_coverage: config.markers.min_season_coverage,
            max_analysis_attempts: config.markers.max_analysis_attempts,
            analysis_backoff_base_seconds: config.markers.analysis_backoff_base_seconds,
        },
        mariner_core::services::StructuralConfig {
            auto_detect: config.markers.auto_detect_structural,
            min_run_seconds: config.markers.structural_min_run_seconds,
            end_anchor_seconds: config.markers.structural_end_anchor_seconds,
            scan_fps: config.markers.structural_scan_fps,
            use_silence_hint: config.markers.structural_use_silence_hint,
            blackdetect_pic_th: config.markers.blackdetect_pic_th,
            blackdetect_refine_pic_th: config.markers.blackdetect_refine_pic_th,
            blackdetect_pix_th: config.markers.blackdetect_pix_th,
        },
    )
    .with_max_concurrent(config.markers.max_concurrent);

    tracing::info!(
        "marker analysis configured: intro_window={}s, credits_window={}s, min_episodes={}, consensus_ratio={}, min_season_coverage={}, max_concurrent={}, max_attempts={}, backoff_base={}s",
        config.markers.intro_scan_window_seconds,
        config.markers.credits_scan_window_seconds,
        config.markers.min_episodes_for_detection,
        config.markers.consensus_ratio,
        config.markers.min_season_coverage,
        config.markers.max_concurrent,
        config.markers.max_analysis_attempts,
        config.markers.analysis_backoff_base_seconds,
    );

    // The queue is attached after it exists (boot order); the service shares
    // its `OnceLock` with the executor captured by the registry.
    Some(service)
}

// ── Download service builder ────────────────────────────────────────────────

fn wire_download_service(
    pool: sqlx::SqlitePool,
    config: &Config,
    config_store: std::sync::Arc<mariner_core::config_store::ConfigStore>,
    write_actor: mariner_core::WriteActorHandle,
    encoders: mariner_core::services::DownloadEncoders,
    events: &mariner_core::events::EventBus,
) -> DownloadService {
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

    // Attach the write actor here — with_write_actor_all ran on the AppState
    // default, which this replacement discards; a fresh DownloadService starts
    // with write_actor: None and request_download would 500 without it. The
    // event bus is the fully-populated one, so `download.updated` reaches SSE,
    // webhooks and the owner's other devices.
    DownloadService::new(pool, cache_dir, config.downloads.ttl_seconds)
        .with_events(events.clone())
        .with_config_store(config_store)
        .with_limits(mariner_core::services::DownloadLimits {
            max_concurrent: config.downloads.max_concurrent.clamp(1, 16),
            threads: config.downloads.threads.min(64),
            max_bytes_per_user: config.downloads.max_bytes_per_user,
            min_free_bytes: config.downloads.min_free_bytes,
            max_cache_bytes: config.downloads.max_cache_bytes,
            max_in_flight_per_user: config.downloads.max_in_flight_per_user.min(32),
        })
        .with_encoders(encoders)
        .with_write_actor(write_actor)
}

/// Build one OpenSubtitles provider from its config.
fn opensubtitles_provider(
    cfg: &mariner_core::config::SubtitleProviderConfig,
) -> Result<Box<dyn mariner_core::SubtitleProvider>, mariner_core::SubtitleProviderError> {
    let mut provider = mariner_core::OpenSubtitlesProvider::new(cfg.api_key.clone())?;
    if let Some(base) = &cfg.base_url {
        provider = provider.with_base_url(base.clone());
    }
    Ok(Box::new(provider))
}

/// Build one SubDL provider from its config.
fn subdl_provider(
    cfg: &mariner_core::config::SubtitleProviderConfig,
) -> Result<Box<dyn mariner_core::SubtitleProvider>, mariner_core::SubtitleProviderError> {
    let mut provider = mariner_core::SubdlProvider::new(cfg.api_key.clone())?;
    if let Some(base) = &cfg.base_url {
        provider = provider.with_base_url(base.clone());
    }
    Ok(Box::new(provider))
}

/// Build the configured subtitle providers, in priority order.
///
/// Adding a provider is a new row in the spec table — the bin never
/// special-cases a concrete provider's shape beyond its constructor. A provider
/// is included only when enabled; keyed providers additionally need a non-empty
/// key. A provider whose HTTP client fails to build is warned and skipped — one
/// broken provider must never disable the others.
///
/// Podnapisi is intentionally **not** wired: it is unverified against the live
/// service (non-standard TLS), so it stays out of the selectable set. Its
/// implementation lives on in `mariner-providers` for a future verification
/// pass.
fn build_subtitle_providers(
    config: &mariner_core::config::SubtitleDownloadConfig,
) -> Vec<std::sync::Arc<dyn mariner_core::SubtitleProvider>> {
    use mariner_core::config::SubtitleProviderConfig;

    type Builder =
        fn(
            &SubtitleProviderConfig,
        )
            -> Result<Box<dyn mariner_core::SubtitleProvider>, mariner_core::SubtitleProviderError>;

    /// One provider's identity, whether it needs a key, its config accessor,
    /// and its constructor.
    struct Spec {
        name: &'static str,
        keyed: bool,
        config: fn(&mariner_core::config::SubtitleDownloadConfig) -> &SubtitleProviderConfig,
        build: Builder,
    }

    let specs = [
        Spec {
            name: "opensubtitles",
            keyed: true,
            config: |c| &c.opensubtitles,
            build: opensubtitles_provider,
        },
        Spec {
            name: "subdl",
            keyed: true,
            config: |c| &c.subdl,
            build: subdl_provider,
        },
    ];

    let mut providers: Vec<std::sync::Arc<dyn mariner_core::SubtitleProvider>> = Vec::new();
    for spec in &specs {
        let provider_config = (spec.config)(config);
        if !provider_config.enabled || (spec.keyed && provider_config.api_key.is_empty()) {
            continue;
        }
        match (spec.build)(provider_config) {
            Ok(provider) => providers.push(std::sync::Arc::from(provider)),
            Err(e) => tracing::warn!(
                provider = spec.name,
                error = %e,
                "subtitle provider disabled — client build failed"
            ),
        }
    }
    providers
}

/// HLS service with the configured cache dir + TTL, upgraded to the
/// `[hardware]` encoder profile when the startup detection Enabled it.
/// Mirrors `wire_download_service` — the AppState default (`./data/hls`,
/// software-only) is replaced in main.rs.
fn wire_hls_service(config: &Config, encoder: LadderEncoder, av1_hw_decode: bool) -> HlsService {
    // The constructor creates the cache dir (idempotent) and canonicalizes it
    // for the session traversal guard — no need to duplicate that here.
    let encoder_name = encoder.name;
    let service = HlsService::new(
        config.hls.cache_dir.clone(),
        config.hls.segment_ttl_seconds,
        config.hls.max_concurrent_sessions,
        config.hls.max_sessions_per_user,
    )
    .with_grace_periods(
        config.hls.pause_grace_seconds,
        config.hls.teardown_grace_seconds,
    )
    .with_encoder(encoder)
    .with_gpu_ladder(config.hls.full_gpu_ladder)
    .with_audio_passthrough(config.hls.audio_passthrough_codecs.clone())
    .with_av1_gpu_ladder(av1_hw_decode);

    tracing::info!(
        cache_dir = %service.cache_dir().display(),
        ttl_s = config.hls.segment_ttl_seconds,
        max_concurrent_sessions = config.hls.max_concurrent_sessions,
        max_sessions_per_user = config.hls.max_sessions_per_user,
        encoder = encoder_name,
        audio_passthrough = ?config.hls.audio_passthrough_codecs,
        "HLS configured"
    );

    service
}

/// Remux (Direct Stream) service with the configured `[remux]` cache dir,
/// concurrency, and TTL — mirrors `wire_hls_service` (the AppState default is
/// replaced in main.rs so the cache lands where config says).
fn wire_remux_service(config: &Config) -> RemuxService {
    let service = RemuxService::new(
        config.remux.cache_dir.clone(),
        config.remux.max_concurrent,
        config.remux.ttl_seconds,
    );

    tracing::info!(
        cache_dir = %service.cache_dir().display(),
        max_concurrent = config.remux.max_concurrent,
        ttl_s = config.remux.ttl_seconds,
        "remux (Direct Stream) configured"
    );

    service
}
