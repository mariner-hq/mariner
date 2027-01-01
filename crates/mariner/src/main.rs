//! Mariner binary entry point: boots config, database, event bus and background
//! services, then serves the HTTP API.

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
    ActivityFeedService, DownloadService, EnrichmentService, HlsService, HlsSupervisorLimits,
    OidcService, RemuxService, ServiceError, TrickplayService, WebhookService,
};
use mariner_core::{LadderEncoder, Mechanism};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tracing_subscriber::{EnvFilter, layer::SubscriberExt, util::SubscriberInitExt};

/// Whether a queued job's opaque config lists any item currently being watched
/// (marker jobs carry their season's episode ids).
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

/// Safety bounds for `MALLOC_ARENA_MAX`: two is the memory floor, a larger value
/// allows more allocator parallelism, and the clamp keeps a typo from making the
/// arena count unbounded.
#[cfg(target_env = "gnu")]
const ARENA_MIN: i32 = 2;
#[cfg(target_env = "gnu")]
const ARENA_MAX: i32 = 8;

/// Read and clamp the requested arena count into [`ARENA_MIN`]..=[`ARENA_MAX`].
#[cfg(target_env = "gnu")]
fn arena_max_from_env(raw: Option<&str>) -> i32 {
    let requested = raw
        .and_then(|value| value.trim().parse::<i32>().ok())
        .unwrap_or(ARENA_MIN);
    requested.clamp(ARENA_MIN, ARENA_MAX)
}

/// Bound glibc's per-thread heap arenas.
///
/// glibc creates a 64 MiB arena per contending thread and never destroys it, so a
/// long-lived server's transient blocking threads leave freed-but-retained pages
/// in RSS. The count comes from `MALLOC_ARENA_MAX`, clamped to
/// [`ARENA_MIN`]..=[`ARENA_MAX`].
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
    // Dump the compile-time OpenAPI spec and exit: no config, database or
    // external-tools check, so it works on any machine that can build the binary.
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
    // The queue cap leaves one global slot for interactive work; probe work
    // inherits the same reserve whether it runs as item jobs or one bulk scan job.
    let queue_max_concurrent = config.jobs.max_concurrent.clamp(1, 16);

    // Root cancellation path for long-lived media work: every child owner (HLS,
    // remux, transcode, download, probe) observes it and shutdown awaits it.
    let media_shutdown = mariner_core::shutdown::ShutdownCoordinator::new();

    // Warn, don't fail: a dev workflow runs the Vite server and never builds web/dist.
    let spa_index = std::path::Path::new(api::SPA_STATIC_DIR).join("index.html");
    if !spa_index.is_file() {
        tracing::warn!(
            "web UI not built ({} missing) — / will return 404. Build it with `cd web && pnpm install && pnpm run build`",
            spa_index.display()
        );
    }

    // ffmpeg/ffprobe are a required separate install, deliberately not vendored
    // (a GPL build would clash with the MIT/Apache-2.0 license). Fail fast with a
    // plain-language message instead of a cryptic subprocess error later.
    if let Err(e) = mariner_core::boot::check_external_tools() {
        print_external_tools_error(&e);
        std::process::exit(1);
    }

    tracing::info!("Mariner starting");

    // Resolve restore authority before migrations or application writes.
    // The blocking boot worker owns the paths until disk recovery completes.
    let database = config.database.path.clone();
    let backups = config.database.backups_dir.clone();
    let restore = tokio::task::spawn_blocking(move || {
        mariner_core::services::backup::try_apply_pending_restore(&database, &backups)
    }).await.unwrap_or_else(|e| {
        tracing::error!("restore worker failed before startup: {e}");
        std::process::exit(1);
    }).unwrap_or_else(|e| {
        tracing::error!(database = ?config.database.path, backups = ?config.database.backups_dir,
            "unsafe to open database: {e}; preserve the database, sidecars and restore files, check permissions and verify recovery state before restarting");
        std::process::exit(1);
    });

    // Bootstrap pool: migrations must run before persisted admin overrides can
    // be read, but pool sizes/timeouts are themselves overridable, so open a
    // temporary pool, load overrides, close it, then build the final pools from
    // the resolved config.
    let bootstrap_pool_config = mariner_core::boot::PoolConfig {
        max_connections: config.database.max_connections,
        min_connections: 1,
        idle_timeout: Duration::from_secs(config.database.idle_timeout_seconds),
        acquire_timeout: Duration::from_secs(config.database.acquire_timeout_seconds),
        ..mariner_core::boot::PoolConfig::default()
    };
    let bootstrap_pool =
        mariner_core::boot::init_pool_with(&config.database.path, &bootstrap_pool_config)
            .await
            .unwrap_or_else(|e| {
                tracing::error!("database error: {e}");
                std::process::exit(1);
            });

    // DB overrides win over file/env and must be applied before any pool,
    // writer, or service is constructed so restart-required settings take
    // effect at boot.
    let config_store = {
        use mariner_core::boot::app_setting;
        use mariner_core::config_store::ConfigStore;
        let base = config.clone();
        let overrides = app_setting::find_all(&bootstrap_pool)
            .await
            .unwrap_or_else(|e| {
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
    bootstrap_pool.close().await;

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
    // quick_check gates the boot, and a crashed process's WAL is checkpointed
    // before anything else opens the file.
    let database_report = match mariner_core::services::reconcile_database(&pool).await {
        Ok(report) => report,
        Err(e) => {
            tracing::error!("database integrity check failed: {e}");
            std::process::exit(1);
        }
    };

    // The activity feed lives in a separate database file from the media DB.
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
    // Same WAL checkpoint for the events sidecar, but a failure only warns: it
    // must not fail the boot.
    if let Err(e) = mariner_core::boot::checkpoint_wal(&events_pool).await {
        tracing::warn!(error = %e, "events WAL startup checkpoint failed");
    }

    let command_timeout = Duration::from_secs(config.database.command_timeout_seconds.max(1));
    let (write_actor, write_actor_handle) =
        WriteActor::new_with_timeout(&config.database.path, command_timeout)
            .await
            .unwrap_or_else(|e| {
                tracing::error!("write actor creation failed: {e}");
                std::process::exit(1);
            });
    let write_actor_task = write_actor.spawn();
    tracing::info!(
        command_timeout_seconds = command_timeout.as_secs(),
        "write actor started"
    );

    // Hot log-level reload: re-apply the filter whenever `log_level` is set.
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
        config_store.add_on_apply(hook);
    }

    // A restart cannot have a live background run, so persisted 'running' rows
    // are crash leftovers; reset them so the next scan takes the catch-up pass.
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

    // Every subscriber must be registered before the enrichment service is
    // constructed: it clones the bus and would miss later subscribers.
    let (event_tx, _) = tokio::sync::broadcast::channel(SSE_CHANNEL_CAPACITY);
    let webhook_service =
        WebhookService::new(pool.clone()).with_write_actor(write_actor_handle.clone());
    // Prime the "any webhook enabled" cache so the subscriber can skip its
    // per-event query in the common no-webhooks case.
    if let Err(e) = webhook_service.refresh_enabled_cache().await {
        tracing::warn!(error = %e, "webhook enabled-cache refresh failed");
    }
    let activity_feed_service =
        ActivityFeedService::new(events_pool.clone()).with_config_store(config_store.clone());
    let mut events = EventBus::new();
    events.subscribe(LoggingSubscriber);
    events.subscribe(SseSubscriber::new(event_tx.clone()));
    events.subscribe(WebhookSubscriber::new(webhook_service.clone()));
    let activity_feed_subscriber = ActivityFeedSubscriber::new(activity_feed_service.clone());
    events.subscribe(activity_feed_subscriber.clone());

    let credential_validator: Arc<dyn mariner_core::services::ProviderCredentialValidator> =
        Arc::new(mariner_core::services::LiveProviderCredentialValidator::new());
    let credential_state = Arc::new(mariner_core::services::ProviderCredentialState::default());
    let settings_service = mariner_core::services::SettingsService::new(config_store.clone())
        .with_write_actor(write_actor_handle.clone())
        .with_events(events.clone())
        .with_credential_validator(credential_validator.clone())
        .with_credential_state(credential_state.clone());

    let provider_runtime = mariner_core::boot::ProviderGatewayRuntime::boot(
        &config_store,
        credential_validator,
        credential_state,
    )
    .await;
    let gateway_handle = provider_runtime.gateway_handle();
    let enrichment = build_enrichment_service(
        pool.clone(),
        &config,
        &events,
        write_actor_handle.clone(),
        gateway_handle,
        config_store.clone(),
    );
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

    // Resolve `[hardware]`: each direction is an enable switch plus a device id
    // ("none" = auto-detect). Encoding drives the HLS ladder and direct
    // transcode, decoding drives trickplay. A real encode/decode probe verifies
    // each mechanism and fails closed to software rather than degrading silently.
    let encode_plan = mariner_core::accel_plan(&config.hardware.encoding);
    let mut encode_mechanism = encode_plan.mechanism;
    let encode_device = encode_plan.device;
    let mut encode_reason: Option<String> = None;
    // With device id "none" the first passing auto-detect candidate (VAAPI, then
    // NVENC) wins; an explicit device id always overrides.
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
        // `is_active` implies the toggle is on (a disabled direction resolves to
        // `None`). The H.264 encoder is the mechanism gate; codec probes follow.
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
    // HLS output codec: `h264` by default; `hevc`/`av1` are hardware-only and
    // probed below, falling back to the always-available H.264 ladder.
    let output_codec = mariner_core::OutputCodec::parse(&config.hls.output_video_codec)
        .unwrap_or(mariner_core::OutputCodec::DEFAULT);
    // After auto-detect the config device id is still "none", so resolve the
    // fallback against the detected mechanism to keep the validated hardware.
    let fallback_h264 = || {
        if encode_mechanism.is_active() && encode_plan.auto_detect {
            mariner_core::h264_encoder_for(encode_mechanism, encode_device)
        } else {
            mariner_core::h264_encoder(&config.hardware.encoding)
        }
    };
    let mut hls_encoder = if encode_reason.is_none() {
        // Auto-detect case: `ladder_encoder_for` would re-read the "none" device
        // id and return `None` for every non-H264 codec; use the detected one.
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
    // A non-H264 codec needs its own probe: the mechanism probe above only proved
    // H.264 (e.g. VCN-2 encodes HEVC but not AV1).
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
    // The encode probe does not prove decode, and a GPU can fail decode alone. On
    // failure keep the hardware ENCODER but drop `-hwaccel` so sessions decode on
    // CPU instead of paying a failed spawn + software retry each time.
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
    // Direct transcode shares the resolved mechanism so HLS and downloads never
    // drift; only NVENC and VAAPI have an encoder mapping, everything else stays
    // software.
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
    // Verify each codec now with the same probe as HLS, so a device that cannot
    // encode HEVC/AV1 falls back to software before a copy is queued, not when it runs.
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

    // Decoding (trickplay) is validated with a real hwaccel decode and fails
    // closed to software. An explicit decode device wins; auto inherits the
    // resolved encode mechanism and device when that probe passed.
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

    // The full-GPU ladder needs the device to surface-decode the source codec.
    // h264/hevc came from the probe above; AV1 is the notable exception (VCN-2
    // cannot), so probe it separately and let AV1 sources start on the CPU chain
    // when the device can't. Only probe when the ladder is actually in play, else
    // the static allowlist governs and the probe would cost a boot-time encode.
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

    // HDR tone-mapping capabilities: probe the CPU zscale/tonemap filters and
    // resolve the hardware 10-bit HDR encoder for explicit HDR requests.
    let tonemap_filters_available = match mariner_core::probe_tonemap_filters().await {
        Ok(()) => true,
        Err(reason) => {
            tracing::warn!(
                error = %reason,
                "HDR tone-mapping filters unavailable; HDR tone-map requests will fail"
            );
            false
        }
    };
    let hdr_output_pref = mariner_core::HdrOutputCodec::parse(&config.hls.hdr_output_video_codec)
        .unwrap_or(mariner_core::HdrOutputCodec::DEFAULT);
    let mut hdr_encoder: Option<LadderEncoder> = None;
    if config.streaming.tonemap_enabled && encode_reason.is_none() && encode_mechanism.is_active() {
        for codec in hdr_output_pref.codecs() {
            let Some(enc) =
                mariner_core::ladder_encoder_for_mechanism(encode_mechanism, encode_device, *codec)
            else {
                continue;
            };
            if !enc.is_hardware() {
                continue;
            }
            match mariner_core::probe_ladder_encoder(&enc, config.hardware.probe).await {
                Ok(()) => {
                    match mariner_core::probe_ladder_encoder_10bit(&enc, config.hardware.probe)
                        .await
                    {
                        Ok(()) => {
                            tracing::info!(
                                codec = codec.label(),
                                encoder = enc.name,
                                "HLS HDR output codec verified (10-bit)"
                            );
                            hdr_encoder = Some(enc);
                            break;
                        }
                        Err(reason) => tracing::warn!(
                            codec = codec.label(),
                            encoder = enc.name,
                            error = %reason,
                            "HDR output codec lacks 10-bit support; trying next"
                        ),
                    }
                }
                Err(reason) => tracing::warn!(
                    codec = codec.label(),
                    encoder = enc.name,
                    error = %reason,
                    "HDR output codec unavailable; trying next"
                ),
            }
        }
    }
    // Direct-transcode HDR hardware codecs: only NVENC/VAAPI are wired there.
    let mut direct_hdr_codecs: Vec<mariner_core::OutputCodec> = Vec::new();
    if config.streaming.tonemap_enabled
        && encode_reason.is_none()
        && matches!(encode_mechanism, Mechanism::Nvenc | Mechanism::Vaapi)
    {
        for codec in [
            mariner_core::OutputCodec::Hevc,
            mariner_core::OutputCodec::Av1,
        ] {
            let Some(enc) =
                mariner_core::ladder_encoder_for_mechanism(encode_mechanism, encode_device, codec)
            else {
                continue;
            };
            if !enc.is_hardware() {
                continue;
            }
            let ok = mariner_core::probe_ladder_encoder(&enc, config.hardware.probe)
                .await
                .is_ok()
                && mariner_core::probe_ladder_encoder_10bit(&enc, config.hardware.probe)
                    .await
                    .is_ok();
            if ok {
                direct_hdr_codecs.push(codec);
            }
        }
    }
    tracing::info!(
        tonemap_enabled = config.streaming.tonemap_enabled,
        tonemap_filters_available,
        hdr_output_codec = ?config.hls.hdr_output_video_codec,
        hls_hdr_encoder = hdr_encoder.as_ref().map(|enc| enc.name),
        direct_hdr_codecs = ?direct_hdr_codecs.iter().map(|c| c.label()).collect::<Vec<_>>(),
        "HDR tone-mapping capability"
    );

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

    let request_shutdown = tokio_util::sync::CancellationToken::new();
    let mut background_tasks: Vec<tokio::task::JoinHandle<()>> = Vec::new();
    let mut state = AppState::new(
        pool.clone(),
        Some(config.auth.session_expiry_hours as i64 * 3600),
    )
    .with_config_management(config_store.clone(), settings_service)
    .with_hardware_if(direct_transcode_mech, encode_device)
    .with_shutdown_token(request_shutdown.clone());
    // A direct transcode's child must stop even when its HTTP response is no
    // longer being polled during the drain.
    state.transcode_service = state
        .transcode_service
        .with_streaming_limits(
            config.streaming.direct_transcode_max_concurrent,
            Duration::from_secs(config.streaming.acquire_timeout_seconds),
            Duration::from_secs(config.streaming.startup_timeout_seconds),
            Duration::from_secs(config.streaming.producer_stall_timeout_seconds),
        )
        .with_shutdown(media_shutdown.clone())
        .with_tonemap(
            config.streaming.tonemap_enabled,
            tonemap_filters_available,
            direct_hdr_codecs.clone(),
        );
    // Per-library mount circuit breaker: fail fast on a hung/dead mount. Shared
    // by browse (503 when offline) and the scanner (probe before a walk).
    let mount_health = mariner_core::services::MountHealth::new(pool.clone());
    state = state.with_mount_health(mount_health.clone());
    state = state.with_write_actor_all(&write_actor_handle);
    state.auth_service = state.auth_service.with_config_store(config_store.clone());

    // Markers stay unset when disabled, so the endpoints return 503.
    if config.markers.enabled {
        let marker_svc =
            mariner_core::services::MarkerService::new(pool.clone(), write_actor_handle.clone());
        state = state.with_markers(marker_svc);
    } else {
        tracing::info!("markers disabled by config");
    }

    // Per-season analysis is built only when markers are enabled and is fed
    // on-demand plus the manual admin sweep, never by scans.
    let marker_analysis_svc =
        build_marker_analysis_service(pool.clone(), &config, write_actor_handle.clone());
    if let Some(svc) = marker_analysis_svc.clone() {
        state = state.with_marker_analysis(svc);
    }

    // Admin introspection: the system service owns uptime and the display name,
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
        // Item and library deletion clean the same per-item caches, so the paths
        // are applied once from config instead of delegated between the services.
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

    // Probe is a first-class service, not a child of enrichment, and must use the
    // fully populated `events` bus: `state.events` still lacks the SSE subscriber.
    {
        use mariner_core::services::ProbeService;
        let probe_concurrency = mariner_core::services::probe_concurrency(
            config.enrichment.probe_max_concurrent,
            queue_max_concurrent,
        );
        let probe_svc =
            ProbeService::new(pool.clone(), probe_concurrency, write_actor_handle.clone())
                .with_events(events.clone())
                .with_shutdown(media_shutdown.clone())
                .with_per_probe_timeout(std::time::Duration::from_secs(
                    config.enrichment.probe_timeout_seconds,
                ));
        tracing::info!(
            configured = config.enrichment.probe_max_concurrent,
            max_concurrent = probe_concurrency,
            timeout_s = config.enrichment.probe_timeout_seconds,
            "probe service configured"
        );
        state = state.with_probe(probe_svc);
    }

    if let Some(svc) = trickplay_svc {
        state = state.with_trickplay(svc);
    }

    // OIDC SSO: `from_config` returns `None` when unset. Permanent
    // misconfiguration fails the boot, but an unreachable IdP at boot only
    // disables SSO — never local media serving.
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

    // The AppState default hardcodes its cache dir and would ignore
    // `config.subtitles.cache_dir`; this replacement also drops the write actor
    // that `with_write_actor_all` attached, so both are set here.
    {
        use mariner_core::services::SubtitleService;
        let mut subtitle_service =
            SubtitleService::with_cache_dir(pool.clone(), config.subtitles.cache_dir.clone())
                .with_write_actor(write_actor_handle.clone())
                .with_pre_extract(config.subtitles.pre_extract)
                .with_download_languages(config.subtitles.download.languages.clone());
        // Build enabled, configured providers in priority order; with none, the
        // gateway stays unattached and search/download returns 422.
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
        state = state.with_subtitles(subtitle_service);
    }

    // The subtitle service lets a requested track be burned into a download or
    // an HLS transcode.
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
        .with_tonemap(config.streaming.tonemap_enabled, tonemap_filters_available)
        .with_subtitle_service(subtitle_service.clone()),
    );

    // Replace the software-only AppState default with the configured encoder.
    state = state.with_hls(
        wire_hls_service(
            &config,
            hls_encoder,
            av1_hw_decode,
            hdr_encoder.clone(),
            tonemap_filters_available,
        )
        .with_shutdown(media_shutdown.clone())
        .with_subtitle_service(subtitle_service),
    );

    // Replace the stock AppState default with the configured remux limits.
    state = state.with_remux(wire_remux_service(&config).with_shutdown(media_shutdown.clone()));

    // Boot-resolved HDR output capability for technical-info reads.
    let hdr_available = config.streaming.tonemap_enabled && hdr_encoder.is_some();
    let hdr_codec = hdr_encoder.as_ref().map(|enc| enc.codec.label().to_owned());
    state.technical_info_service = state
        .technical_info_service
        .with_hdr_output(hdr_available, hdr_codec);

    // Local artwork cache behind the fetch-through proxy and the enrichment
    // prefetch hook.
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
        // Prefetch artwork for freshly enriched items so first render is
        // offline-safe instead of waiting for a first view.
        if let Some(svc) = state.enrichment_service.take() {
            state.enrichment_service = if config.images.prefetch {
                Some(svc.with_image_prefetch(image_svc))
            } else {
                Some(svc)
            };
        }

        // Keep a startup pass (the schedule owns later runs) so a stale cache is
        // self-healed immediately on boot.
        {
            use mariner_core::services::{ImageMaintenance, MaintenanceTask};
            let maintenance = ImageMaintenance::new(
                pool.clone(),
                config.images.cache_dir.clone(),
                config.images.max_cache_mb,
            )
            .with_provider_max_age_days(config.metadata_refresh.provider_max_age_days())
            .with_write_actor(write_actor_handle.clone());
            // Background: never block readiness on a large cache sweep.
            let shutdown = request_shutdown.clone();
            background_tasks.push(tokio::spawn(async move {
                tokio::select! {
                    biased;
                    _ = shutdown.cancelled() => (),
                    report = async {
                        let now = mariner_core::util::now_secs().unwrap_or(0);
                        maintenance.run(now).await
                    } => {
                        tracing::info!(?report, "image cache maintenance: startup pass");
                    }
                }
            }));
        }
    }

    // Route handlers and subscribers must share these instances.
    state.webhook_service = webhook_service;
    state.activity_feed_service = activity_feed_service;

    state.events = events;
    state.event_broadcast = event_tx;
    // `<redacted>` rides the viewer-scoped SSE stream, so re-point the party
    // service at the live broadcast channel that clients actually read.
    state.party_service = state
        .party_service
        .with_presence_events(state.event_broadcast.clone());

    // A restore applied at boot happened before the bus existed; announce it now.
    if let mariner_core::services::backup::RestoreOutcome::Applied(id) = restore {
        state
            .events
            .publish(&mariner_core::events::BackupRestored {
                backup_id: id.to_string(),
            })
            .await;
    }

    // Built on the fully populated bus. Enrichment and probe pools process the
    // queue the walk phase fills, each with its own concurrency. Trickplay is
    // deliberately absent: scans never feed it, so it must not gate re-scans.
    let mut orch = mariner_core::scanner::ScanOrchestratorService::new(
        pool.clone(),
        mariner_core::scanner::ScannerService::with_event_bus(pool.clone(), state.events.clone())
            .with_write_actor(write_actor_handle.clone()),
        state.events.clone(),
        Some(write_actor_handle.clone()),
    )
    .with_mount_health(mount_health.clone());

    if let Some(ref svc) = state.enrichment_service {
        let pool = svc.spawn_pool();
        tracing::info!(
            workers = svc.max_concurrent,
            "enrichment worker pool spawned"
        );
        orch = orch.with_enrichment_pool(pool);
    }

    // Probe is gated by `probe_enabled` and shares one service between the scan
    // orchestrator and AppState; work runs as `probe` jobs on the shared queue. It
    // never feeds trickplay, so scans stay independent of sprite generation speed.
    if config.enrichment.probe_enabled {
        if let Some(ref svc) = state.probe_service {
            tracing::info!("probe jobs registered on the shared queue");
            orch = orch.with_probe(svc.clone());
        }
    } else {
        tracing::info!("probe disabled by config — kind not registered");
    }

    state.scan_orchestrator = orch.clone();

    // Retry tick: re-probe libraries whose circuit is open and whose backoff
    // elapsed. The registry's semaphores bound each spawn, so the tick cannot
    // flood the blocking pool; a healthy registry is a no-op.
    {
        let mount_health = mount_health.clone();
        let shutdown = request_shutdown.clone();
        background_tasks.push(tokio::spawn(async move {
            let mut ticker = tokio::time::interval(std::time::Duration::from_secs(15));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    biased;
                    _ = shutdown.cancelled() => break,
                    _ = ticker.tick() => mount_health.probe_due(),
                }
            }
        }));
    }

    // Schedule CRUD plus the scheduler engine that ticks it and every maintenance
    // task. The first tick fires immediately, so a window missed while the server
    // was down runs within seconds.
    let queue_recovery: mariner_core::services::QueueRecoveryReport;
    {
        use mariner_core::services::{
            DbMaintenance, ExecutorRegistry, ImageMaintenance, JobDeps, QueueConfig, QueueService,
            ScheduleService, SchedulerService, backup::RestoreCleanup,
        };

        let schedule_service = ScheduleService::new(pool.clone())
            .with_write_actor(write_actor_handle.clone())
            .with_events(state.events.clone());
        state = state.with_schedule_service(schedule_service);

        // Jobs come from the catalog, so adding one touches only that module. The
        // global cap keeps background kinds (notably probe) from filling every
        // slot and starving an interactive download.
        let registry = ExecutorRegistry::from_jobs(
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
                .with_provider_max_age_days(config.metadata_refresh.provider_max_age_days())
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
                enrichment: state.enrichment_service.clone(),
            }
            .with_restore_cleanup(
                queue_max_concurrent,
                RestoreCleanup::new(config.database.path.clone()),
            ),
        );

        // The on-demand queue shares this registry, so a job is defined once and
        // can be scheduled, queued, or both.
        let queue = QueueService::new(pool.clone(), registry.clone())
            .with_write_actor(write_actor_handle.clone())
            .with_events(state.events.clone())
            .with_config(QueueConfig {
                max_concurrent: queue_max_concurrent,
                retry_base_seconds: 30,
            });
        {
            // Only kinds whose policy opts into politeness consult this gate (it
            // counts live HLS sessions, not direct play); it receives the row so
            // the watched item's own job still runs during playback.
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
                // Without recovery every queued feature would silently stall, so
                // fail the boot instead of degrading.
                tracing::error!(error = %e, "job queue failed to start");
                std::process::exit(1);
            }
        }
        let queue_cell = std::sync::Arc::new(tokio::sync::OnceCell::new());
        let _ = queue_cell.set(queue.clone());
        // Only the API-facing service enqueues; the registry's copy just runs the
        // transcode.
        state.download_service = state.download_service.clone().with_queue(queue.clone());
        // These share the queue through the same `OnceLock` the registry captured,
        // so producers and handlers observe one admission point.
        if let Some(service) = state.trickplay_service.clone() {
            state.trickplay_service = Some(service.with_queue(queue.clone()));
        }
        if let Some(service) = state.marker_analysis.clone() {
            state.marker_analysis = Some(service.with_queue(queue.clone()));
        }
        if let Some(service) = state.probe_service.clone() {
            state.probe_service = Some(service.with_queue(queue.clone()));
        }
        if let Some(service) = state.enrichment_service.clone() {
            state.enrichment_service = Some(service.with_queue(queue.clone()));
        }
        if let Some(service) = &state.enrichment_service
            && !service.has_queue()
        {
            tracing::error!(
                "enrichment service has no job queue — admin enrichment will return 503"
            );
        }
        {
            // The watched item's own sprite/analysis is enqueued at
            // `WATCHED_PRIORITY` so the gate lets it run during playback.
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
        let shutdown = request_shutdown.clone();
        background_tasks.push(tokio::spawn(async move {
            loop {
                let now = mariner_core::util::now_secs().unwrap_or(0);
                match ticker.tick(now).await {
                    Ok(0) => {}
                    Ok(n) => tracing::debug!("scheduled tasks fired: {n}"),
                    Err(e) => tracing::warn!("scheduled-task tick error: {e}"),
                }
                tokio::select! {
                    biased;
                    _ = shutdown.cancelled() => break,
                    _ = tokio::time::sleep(std::time::Duration::from_secs(60)) => {}
                }
            }
        }));
        state = state.with_scheduler_service(scheduler);
    }

    // Party background tasks: a 1 Hz heartbeat keeps a Live party's followers in
    // drift-corrected sync. The 15 s sweep evicts seats past the disconnect grace,
    // tears down empty rooms and recovers a crashed shared session; a finished
    // session leaves the party alive, because a party ends by presence, never by
    // encoder exit.
    {
        use mariner_core::services::party::{PARTY_HEARTBEAT_INTERVAL, PARTY_SWEEP_INTERVAL};
        let heartbeat = state.party_service.clone();
        let heartbeat_playback = state.playback_service.clone();
        let shutdown = request_shutdown.clone();
        background_tasks.push(tokio::spawn(async move {
            let mut ticker = tokio::time::interval(PARTY_HEARTBEAT_INTERVAL);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    biased;
                    _ = shutdown.cancelled() => break,
                    _ = ticker.tick() => {
                        heartbeat
                            .heartbeat_tick(std::time::Instant::now(), &heartbeat_playback)
                            .await;
                    }
                }
            }
        }));
        let sweeper = state.party_service.clone();
        let stream = state.stream_service.clone();
        let playback = state.playback_service.clone();
        let events = state.events.clone();
        let shutdown = request_shutdown.clone();
        background_tasks.push(tokio::spawn(async move {
            let mut ticker = tokio::time::interval(PARTY_SWEEP_INTERVAL);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    biased;
                    _ = shutdown.cancelled() => break,
                    _ = ticker.tick() => {
                        sweeper
                            .sweep_tick(std::time::Instant::now(), &stream, &playback, &events)
                            .await;
                    }
                }
            }
        }));
    }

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

    // Register config-declared libraries at first boot and scan each new one once;
    // existing rows (matched by path) are skipped so a boot never re-scans.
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

    // Crash-only startup reconciliation: stale HLS dirs, interrupted remux
    // partials/tombstones, temp files, orphan ffmpeg and ephemeral registries are
    // reclaimed here, before the listener binds.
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

    // Captured before `state` moves into the router; shutdown drains the queue.
    let queue_for_shutdown = state.queue_service.clone();
    let pool_for_shutdown = pool.clone();
    let events_pool_for_shutdown = events_pool.clone();
    let router = create_router(state, config.server.trusted_proxies.clone());

    // Direct TLS is not implemented; fail loud rather than serve plaintext to an
    // operator who believes they are on HTTPS.
    if config.server.tls_cert_path.is_some() || config.server.tls_key_path.is_some() {
        tracing::error!(
            "direct TLS is not implemented yet — remove `server.tls_cert_path`/\
             `server.tls_key_path` from your config and terminate TLS at a reverse proxy \
             (see https://github.com/mariner-hq/mariner-docs/blob/main/docs/guide/remote-access.md)"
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
    let emergency_exit_armed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let armed_on_signal = emergency_exit_armed.clone();
    let signal_shutdown = request_shutdown.clone();
    let serve_result =
        mariner::lifecycle::serve_until_signal(listener, router, signal_shutdown, async move {
            shutdown_signal().await;
            tracing::info!("shutdown signal received — stopping accepts and draining HTTP");
            // A second signal skips the graceful drain and exits now: an escape
            // hatch when Docker's stop grace is about to become SIGKILL.
            if !armed_on_signal.swap(true, std::sync::atomic::Ordering::SeqCst) {
                spawn_emergency_exit();
            }
        })
        .await;

    // Any server exit path (signal or early listener error) must cancel the
    // shared token and arm the immediate-exit escape before teardown joins
    // token-observing background loops.
    request_shutdown.cancel();
    if !emergency_exit_armed.swap(true, std::sync::atomic::Ordering::SeqCst) {
        spawn_emergency_exit();
    }

    // HTTP is drained. Now stop write-producing background work, drain the
    // activity-feed worker, stop the writer completely, then checkpoint both WALs.
    mariner::lifecycle::graceful_teardown(mariner::lifecycle::TeardownResources {
        shutdown: request_shutdown,
        queue: queue_for_shutdown,
        media: media_shutdown,
        background_tasks,
        activity_feed: activity_feed_subscriber,
        writer: write_actor_handle,
        writer_task: write_actor_task,
        main_pool: pool_for_shutdown,
        events_pool: events_pool_for_shutdown,
    })
    .await;

    // Flush queued telemetry spans before exit; dropping the provider shuts the
    // batch processor down with a timeout.
    telemetry_guard.shutdown();

    if let Err(e) = serve_result {
        tracing::error!("server error: {e}");
        std::process::exit(1);
    }
}

/// Arm the post-startup immediate exit: the next shutdown signal skips all
/// remaining drain/teardown waits. Runs until the process exits.
fn spawn_emergency_exit() {
    tokio::spawn(async {
        shutdown_signal().await;
        tracing::warn!("second shutdown signal — exiting immediately");
        std::process::exit(1);
    });
}

/// Resolve on the first shutdown signal (Ctrl-C or SIGTERM). Docker sends SIGTERM
/// on every deploy; without this the process dies abruptly and running jobs
/// survive only as boot-reconciliation leftovers.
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

    // Build OTLP before the subscriber (the layer needs the tracer); a failure
    // degrades to logs only, never a failed boot.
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
/// compiled in.
#[cfg(feature = "telemetry")]
struct TelemetryGuard {
    // Held for the process lifetime: dropping it flushes the batch processor.
    _telemetry: Option<mariner_core::telemetry::Telemetry>,
}

/// No-op guard for the default build.
#[cfg(not(feature = "telemetry"))]
struct TelemetryGuard;

impl TelemetryGuard {
    /// Flush queued telemetry spans at shutdown: consuming the guard drops the
    /// provider, which shuts the batch processor down with a timeout.
    fn shutdown(self) {}
}

/// Print the missing-tools banner straight to stderr, not via tracing, so it is
/// identical regardless of log format and greppable for "ffmpeg".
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
    eprintln!("dual license (see docs/packaging.md for the full rationale).");
    eprintln!();
    eprintln!("Install them with your system package manager (e.g. `sudo apt install");
    eprintln!("ffmpeg` on Debian/Ubuntu), or see https://ffmpeg.org/download.html");
    eprintln!("for prebuilt binaries for every platform.");
    eprintln!();
    eprintln!("Full install guide: https://github.com/mariner-hq/mariner-docs");
    eprintln!();
}

fn build_enrichment_service(
    pool: sqlx::SqlitePool,
    config: &Config,
    events: &EventBus,
    write_actor: mariner_core::WriteActorHandle,
    gateway: mariner_core::services::GatewayHandle,
    config_store: std::sync::Arc<mariner_core::config_store::ConfigStore>,
) -> Option<EnrichmentService> {
    Some(
        EnrichmentService::new(pool, gateway, events.clone(), write_actor)
            .with_max_concurrent(config.enrichment.max_concurrent)
            .with_per_item_timeout(config.enrichment.per_item_timeout_seconds)
            .with_refresh_config(config.metadata_refresh.clone())
            .with_config_store(config_store),
    )
}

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

    // Decode was resolved and validated once in `main` (auto-detect inherits the
    // encode mechanism, an explicit device wins), so this builder trusts the value.

    // Each generation job decodes the whole file, so N concurrent software jobs are
    // N full decodes — hardware decode is the difference between minutes and hours.
    if !hwaccel.is_active() && config.trickplay.max_concurrent > 2 {
        tracing::warn!(
            "trickplay: software decode with {} concurrent jobs — each job's auto thread budget is cores ÷ {} (capped at 4); consider enabling [hardware] decoding or a smaller max_concurrent for large libraries",
            config.trickplay.max_concurrent,
            config.trickplay.max_concurrent,
        );
    }

    // Create the cache dir now so the first generation does not fail on a missing
    // parent (we are in main, not an async handler).
    if let Err(e) = std::fs::create_dir_all(&config.trickplay.cache_dir) {
        tracing::warn!(
            "cannot create trickplay cache dir {}: {e} — trickplay disabled",
            config.trickplay.cache_dir.display()
        );
        return None;
    }

    // Canonicalize so relative paths in the DB survive a working-directory change.
    let cache_dir = std::fs::canonicalize(&config.trickplay.cache_dir)
        .unwrap_or_else(|_| config.trickplay.cache_dir.clone());

    // Log the decode backend so boot output confirms the GPU is in use; a later
    // circuit-breaker warning means trickplay degraded to software.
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
    // The queue is attached later (boot order); the service shares its
    // `OnceLock` with the executor captured by the registry.
    Some(service)
}

/// Build the per-season analysis service, or `None` when markers are disabled
/// (the endpoints then return 503).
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

    // Bump to force a library-wide re-analysis when the detector or its tuning
    // changes. 6 covers the MIN_RUN_LEN 20 → 15 change, so rows analysed at 5 no
    // longer look fresh and re-analyze the sub-20 s intros they missed.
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

    // The queue is attached later (boot order); the service shares its
    // `OnceLock` with the executor captured by the registry.
    Some(service)
}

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

    // This replacement discards the write actor `with_write_actor_all` set on the
    // default (a fresh service starts with `None`), and uses the fully populated
    // bus so `download.updated` reaches SSE, webhooks and the owner's devices.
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

fn opensubtitles_provider(
    cfg: &mariner_core::config::SubtitleProviderConfig,
) -> Result<Box<dyn mariner_core::SubtitleProvider>, mariner_core::SubtitleProviderError> {
    let mut provider = mariner_core::OpenSubtitlesProvider::new(cfg.api_key.clone())?;
    if let Some(base) = &cfg.base_url {
        provider = provider.with_base_url(base.clone());
    }
    Ok(Box::new(provider))
}

fn subdl_provider(
    cfg: &mariner_core::config::SubtitleProviderConfig,
) -> Result<Box<dyn mariner_core::SubtitleProvider>, mariner_core::SubtitleProviderError> {
    let mut provider = mariner_core::SubdlProvider::new(cfg.api_key.clone())?;
    if let Some(base) = &cfg.base_url {
        provider = provider.with_base_url(base.clone());
    }
    Ok(Box::new(provider))
}

/// Build the configured subtitle providers in priority order. Adding one is a row
/// in the spec table; a broken provider is warned and skipped, never disabling the
/// others.
///
/// Podnapisi is deliberately not wired: its TLS is unverified against the live
/// service, so it stays out of the selectable set.
fn build_subtitle_providers(
    config: &mariner_core::config::SubtitleDownloadConfig,
) -> Vec<std::sync::Arc<dyn mariner_core::SubtitleProvider>> {
    use mariner_core::config::SubtitleProviderConfig;

    type Builder =
        fn(
            &SubtitleProviderConfig,
        )
            -> Result<Box<dyn mariner_core::SubtitleProvider>, mariner_core::SubtitleProviderError>;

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

/// HLS service with the configured cache dir, TTL and resolved encoder, replacing
/// the software-only AppState default.
fn wire_hls_service(
    config: &Config,
    encoder: LadderEncoder,
    av1_hw_decode: bool,
    hdr_encoder: Option<LadderEncoder>,
    tonemap_filters_available: bool,
) -> HlsService {
    // The constructor creates the cache dir and canonicalizes it for the traversal
    // guard.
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
    .with_supervisor_limits(HlsSupervisorLimits {
        lookahead_limit_seconds: config.hls.lookahead_limit_seconds,
        max_session_bytes: config.hls.max_session_bytes,
        max_cache_bytes: config.hls.max_cache_bytes,
        seek_back_grace_seconds: config.hls.seek_back_grace_seconds,
        producer_stall_timeout_seconds: config.streaming.producer_stall_timeout_seconds,
    })
    .with_streaming_timeouts(
        Duration::from_secs(config.streaming.acquire_timeout_seconds),
        Duration::from_secs(config.streaming.startup_timeout_seconds),
    )
    .with_encoder(encoder)
    .with_hdr_encoder(hdr_encoder)
    .with_tonemap(config.streaming.tonemap_enabled, tonemap_filters_available)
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

/// Remux (Direct Stream) service with the configured cache dir, concurrency and
/// TTL, replacing the stock AppState default.
fn wire_remux_service(config: &Config) -> RemuxService {
    let service = RemuxService::with_streaming_limits(
        config.remux.cache_dir.clone(),
        config.remux.max_concurrent,
        config.remux.ttl_seconds,
        Duration::from_secs(config.streaming.acquire_timeout_seconds),
        Duration::from_secs(config.streaming.producer_stall_timeout_seconds),
    );

    tracing::info!(
        cache_dir = %service.cache_dir().display(),
        max_concurrent = config.remux.max_concurrent,
        ttl_s = config.remux.ttl_seconds,
        "remux (Direct Stream) configured"
    );

    service
}
