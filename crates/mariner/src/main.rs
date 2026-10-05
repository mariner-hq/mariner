//! Mariner binary entry point.
//!
//! Wires core + api into one executable: parses config, opens the database,
//! runs migrations, builds the Axum router, and starts the server.

use api::events::LoggingSubscriber;
use api::{create_router, AppState};
use mariner_core::boot::WriteActor;
use mariner_core::config::Config;
use mariner_core::event_subscribers::{
    ActivityFeedSubscriber, SseSubscriber, WebhookSubscriber, SSE_CHANNEL_CAPACITY,
};
use mariner_core::events::EventBus;
use mariner_core::services::{
    ActivityFeedService, DownloadService, EnrichmentService, HlsService, OidcService, RemuxService,
    ServiceError, TrickplayService, TrickplayWorkerPool, WebhookService,
};
use mariner_core::WriteActorHandle;
use mariner_core::{LadderEncoder, Mechanism};
use std::net::SocketAddr;
use std::sync::Arc;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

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

    let mut config =
        Config::load(config_path.as_deref().map(std::path::Path::new)).unwrap_or_else(|e| {
            eprintln!("config error: {e}");
            std::process::exit(1);
        });

    let reload_handle = init_tracing(&config);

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

    let pool = mariner_core::boot::init_pool(&config.database.path)
        .await
        .unwrap_or_else(|e| {
            tracing::error!("database error: {e}");
            std::process::exit(1);
        });

    // Open the events DB (activity_feed on separate file — write-actor plan §7).
    let events_pool = mariner_core::boot::init_event_pool(&config.database.events_path)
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
            if def.key == "log_level" {
                if let Some(level) = value.as_str() {
                    tracing::info!(level, "reloading log level");
                    let _ = reload.reload(EnvFilter::new(level));
                }
            }
        });
        config_store.set_on_apply(hook);
    }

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

    // Build trickplay service and background worker pool. The pool lives for
    // the lifetime of the server — workers pull from a bounded channel and
    // exit when the pool is dropped.
    let (trickplay_svc, trickplay_pool) = match build_trickplay_service(
        pool.clone(),
        &config,
        &events,
        &write_actor_handle,
        config_store.clone(),
        decode_hwaccel,
        decode_device,
    )
    .await
    {
        Some((svc, pool)) => (Some(svc), Some(pool)),
        None => (None, None),
    };

    let mut state = AppState::new(
        pool.clone(),
        Some(config.auth.session_expiry_hours as i64 * 3600),
    )
    .with_config_management(config_store.clone(), settings_service)
    .with_hardware_if(direct_transcode_mech, encode_device);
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

    // Phase 2B: per-season analysis service + worker pool. Built
    // only when markers are enabled — the pool lives for the server's
    // lifetime (workers exit when it drops). Fed exactly like trickplay:
    // on-demand (the GET-markers read-side self-heal) + the manual admin
    // sweep — never by scans.
    let (marker_analysis_svc, marker_pool) =
        match build_marker_analysis_service(pool.clone(), &config, write_actor_handle.clone()) {
            Some((svc, pool)) => (Some(svc), Some(pool)),
            None => (None, None),
        };
    if let Some(ref pool) = marker_pool {
        state = state.with_markers_pool(pool.clone());
    }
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
        let item_svc = ItemService::new(
            pool.clone(),
            config.subtitles.cache_dir.clone(),
            config.trickplay.cache_dir.clone(),
            config.images.cache_dir.clone(),
            config.remux.cache_dir.clone(),
        )
        .with_write_actor(write_actor_handle.clone());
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
    state = state.with_downloads(wire_download_service(
        pool.clone(),
        &config,
        config_store.clone(),
        write_actor_handle.clone(),
    ));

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
        if config.subtitles.download.enabled && !config.subtitles.download.api_key.is_empty() {
            use mariner_core::{OpenSubtitlesProvider, SubtitleGateway, SubtitleProviderError};
            let provider_name = config.subtitles.download.provider.as_str();
            if !provider_name.eq_ignore_ascii_case("opensubtitles") {
                tracing::warn!(
                    provider = %provider_name,
                    "unknown subtitle provider — download disabled (only \"opensubtitles\" is implemented)"
                );
            } else {
                match OpenSubtitlesProvider::new(config.subtitles.download.api_key.clone()) {
                    Ok(mut provider) => {
                        if let Some(base) = &config.subtitles.download.base_url {
                            provider = provider.with_base_url(base.clone());
                        }
                        let gateway = SubtitleGateway::new()
                            .with_providers(vec![std::sync::Arc::new(provider)]);
                        subtitle_service = subtitle_service.with_gateway(gateway);
                        tracing::info!(
                            provider = %provider_name,
                            languages = ?config.subtitles.download.languages,
                            "subtitle provider download enabled"
                        );
                    }
                    Err(SubtitleProviderError::ProviderFailure(e)) => {
                        tracing::warn!(error = %e, "subtitle provider client failed to build — download disabled");
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "subtitle provider setup failed — download disabled");
                    }
                }
            }
        }
        if let Some(probe_pool) = state.probe_pool.clone() {
            subtitle_service = subtitle_service.with_probe_pool(probe_pool);
        }
        // Background convergence: warm embedded text subtitles that have not
        // been materialized yet (items already visited warm on `list`).
        if config.subtitles.pre_extract {
            let warm = subtitle_service.clone();
            tokio::spawn(async move {
                loop {
                    match warm.warm_pending(200).await {
                        Ok(0) => {}
                        Ok(n) => {
                            tracing::info!(items = n, "subtitle pre-extraction: warmed a batch")
                        }
                        Err(e) => {
                            tracing::warn!(error = %e, "subtitle pre-extraction pass failed")
                        }
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(1800)).await;
                }
            });
        }
        state = state.with_subtitles(subtitle_service);
    }

    // Wire the HLS service with the configured cache dir + TTL and the
    // resolved `[hardware]` encoder (the AppState default is./data/hls,
    // software-only).
    state = state.with_hls(wire_hls_service(&config, hls_encoder, av1_hw_decode));

    // Wire the remux (Direct Stream) service from `[remux]` — the AppState
    // default is./data/remux with the stock concurrency/TTL.
    state = state.with_remux(wire_remux_service(&config));

    // Wire the local artwork cache — the fetch-through proxy routes
    // and the enrichment prefetch hook. A client-build failure here means the
    // TLS backend is broken — the process cannot serve anything anyway.
    {
        use mariner_core::services::ImageService;
        let image_svc = ImageService::new(
            pool.clone(),
            config.images.cache_dir.clone(),
            config.images.enabled,
            config.images.max_concurrent_downloads,
        )
        .expect("image service: shared HTTP client must build")
        .with_write_actor(write_actor_handle.clone());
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

        // Image cache maintenance: a startup pass + a daily
        // sweep — size-cap LRU eviction (the max_cache_mb budget), orphan-file
        // removal, and cache-state self-healing. Same driver pattern as the
        // download/subtitle/activity-feed loops below; the MaintenanceTask
        // trait is the seam the scheduled-jobs runner will iterate.
        {
            use mariner_core::services::{ImageMaintenance, MaintenanceTask};
            let maintenance = ImageMaintenance::new(
                pool.clone(),
                config.images.cache_dir.clone(),
                config.images.max_cache_mb,
            )
            .with_write_actor(write_actor_handle.clone());
            tokio::spawn(async move {
                let now = mariner_core::util::now_secs().unwrap_or(0);
                let report = maintenance.run(now).await;
                tracing::info!(?report, "image cache maintenance: startup pass");
                let mut ticker = tokio::time::interval(std::time::Duration::from_secs(86_400));
                loop {
                    ticker.tick().await;
                    let now = mariner_core::util::now_secs().unwrap_or(0);
                    let report = maintenance.run(now).await;
                    tracing::info!(?report, "image cache maintenance: daily sweep");
                }
            });
        }
    }

    // Polite, item-aware: background trickplay generation yields while a
    // transcode session is live — EXCEPT for the item being watched, whose
    // preview is wanted right now (one bounded decode alongside the encode is
    // fine — on-demand generation provably runs during playback without
    // stalling segments). Anything else parks until playback ends; generation
    // is fed by on-demand (serve-404) and the manual admin pass, never by
    // scans, so this never delays scan or probe work.
    if let Some(ref tp) = trickplay_pool {
        let hls = state.hls_service.clone();
        tp.set_politeness(Arc::new(move |item_id| {
            hls.active_sessions() > 0 && !hls.is_item_active(&item_id)
        }));
    }

    // Marker analysis politeness — item-aware like trickplay: park while any
    // transcode session is live, EXCEPT for the season containing the item
    // being watched, whose analysis is wanted right now (the on-demand
    // self-heal: first play triggers analysis and the pill appears during
    // that watch). Everything else parks until playback ends. Analysis is
    // fed by on-demand (GET-markers self-heal) and the manual admin pass,
    // never by scans, so this never delays scan or probe work.
    if let Some(ref mp) = marker_pool {
        let hls = state.hls_service.clone();
        mp.set_politeness(Arc::new(move |item_ids: &[mariner_core::ItemId]| {
            hls.active_sessions() > 0 && !item_ids.iter().any(|id| hls.is_item_active(id))
        }));
    }

    // Wire the shared webhook + activity-feed services into app state so the
    // route handlers and the subscribers operate on the same instances.
    state.webhook_service = webhook_service;
    state.activity_feed_service = activity_feed_service;

    // Download TTL is hot — the cleanup interval follows the effective value.
    let dl_service = state.download_service.clone();
    let store_for_loop = config_store.clone();
    tokio::spawn(async move {
        loop {
            let ttl = {
                use mariner_core::config::find_setting_def;
                match find_setting_def("downloads.ttl_seconds") {
                    Some(def) => store_for_loop
                        .get(def)
                        .as_u64()
                        .unwrap_or(config.downloads.ttl_seconds),
                    None => config.downloads.ttl_seconds,
                }
            };
            let interval_secs = if ttl == 0 { 3600 } else { ttl.max(60) / 2 };
            tokio::time::sleep(std::time::Duration::from_secs(interval_secs)).await;
            match dl_service.cleanup_expired().await {
                Ok(0) => {}
                Ok(n) => tracing::info!("cleaned up {n} expired download(s)"),
                Err(e) => tracing::warn!("download cleanup error: {e}"),
            }
        }
    });

    // HLS session dirs accumulate until their TTL expires — without this loop
    // the cache grows without bound (~8 GB per 2h transcode) and the session
    // registry fills with dead entries. `hls.segment_ttl_seconds` is not hot
    // (the service is built at startup), so the interval follows the service's
    // fixed TTL: half the TTL, clamped to a sane cadence.
    let hls_service_for_loop = state.hls_service.clone();
    tokio::spawn(async move {
        loop {
            let ttl_secs = hls_service_for_loop.segment_ttl().as_secs();
            let interval_secs = if ttl_secs == 0 {
                3600
            } else {
                ttl_secs.max(60) / 2
            };
            tokio::time::sleep(std::time::Duration::from_secs(interval_secs)).await;
            match hls_service_for_loop.cleanup_expired().await {
                Ok(0) => {}
                Ok(n) => tracing::info!("cleaned up {n} expired HLS session(s)"),
                Err(e) => tracing::warn!("HLS cleanup error: {e}"),
            }
        }
    });

    // Start the background remux (Direct Stream) cache cleanup: cached fMP4s
    // older than `remux.ttl_seconds` are evicted on a half-TTL cadence (same
    // driver pattern as the HLS loop — the cache is a pure function of the
    // source file, so eviction only bounds disk growth, never correctness).
    let remux_service_for_loop = state.remux_service.clone();
    tokio::spawn(async move {
        loop {
            let ttl_secs = remux_service_for_loop.ttl().as_secs();
            let interval_secs = ttl_secs.max(60) / 2;
            tokio::time::sleep(std::time::Duration::from_secs(interval_secs)).await;
            match remux_service_for_loop.cleanup_expired().await {
                Ok(0) => {}
                Ok(n) => tracing::info!("cleaned up {n} expired remux cache file(s)"),
                Err(e) => tracing::warn!("remux cache cleanup error: {e}"),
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
    // Party presence events (`party.created`/`party.ended`) ride the global
    // SSE fan-out: re-point the party service at the LIVE broadcast channel
    // (with_hls ran before this replacement and captured the AppState
    // default sender, which no client ever reads —).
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

    // Wire the trickplay worker pool into the API state so the status
    // endpoint can report it.
    let trickplay_pool_for_state = trickplay_pool.clone();
    if let Some(pool) = trickplay_pool_for_state {
        state = state.with_trickplay_pool(pool);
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
    // and AppState (on-demand probe from the API). Probing never feeds
    // trickplay — sprite generation is on-demand / manual only, so scans
    // stay independent of trickplay's speed.
    if config.enrichment.probe_enabled {
        if let Some(ref svc) = state.probe_service {
            let pool = svc.clone().spawn_pool();
            tracing::info!("probe worker pool spawned");
            state = state.with_probe_pool(pool.clone());
            orch = orch.with_probe_pool(pool);
        }
    } else {
        tracing::info!("probe disabled by config — pool not spawned");
    }

    state.scan_orchestrator = orch.clone();

    // Wire the schedule service against the fully-wired orchestrator and
    // start the background tick: one tick immediately at boot (a schedule
    // that fell due while the server was down fires within seconds), then
    // every 60 seconds.
    {
        use mariner_core::services::ScheduleService;
        let schedule_service = ScheduleService::new(pool.clone(), orch)
            .with_write_actor(write_actor_handle.clone())
            .with_events(state.events.clone());
        let ticker = schedule_service.clone();
        tokio::spawn(async move {
            loop {
                let now = mariner_core::util::now_secs().unwrap_or(0);
                match ticker.tick(now).await {
                    Ok(0) => {}
                    Ok(n) => tracing::info!("scheduled scans fired: {n}"),
                    Err(e) => tracing::warn!("scan schedule tick error: {e}"),
                }
                tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            }
        });
        state = state.with_schedule_service(schedule_service);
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
    if let Err(e) = axum::serve(
        listener,
        // ConnectInfo: the auth rate limiter keys on the client IP; without
        // this the ForwardedHeadersLayer never sees a peer address and every
        // client falls back to the shared `unknown` bucket.
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await
    {
        tracing::error!("server error: {e}");
        std::process::exit(1);
    }
}

fn init_tracing(
    config: &Config,
) -> tracing_subscriber::reload::Handle<
    tracing_subscriber::filter::EnvFilter,
    tracing_subscriber::Registry,
> {
    let env_filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(config.log_level.as_str()));

    let (filter_layer, reload_handle) = tracing_subscriber::reload::Layer::new(env_filter);

    let fmt_layer = tracing_subscriber::fmt::layer()
        .with_target(false)
        .with_writer(std::io::stderr);

    tracing_subscriber::registry()
        .with(filter_layer)
        .with(fmt_layer)
        .init();

    reload_handle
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
) -> Option<(TrickplayService, TrickplayWorkerPool)> {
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
    // TrickplayService is designed for cheap cloning: all heavy state (pool,
    // runner, semaphore, events) lives behind Arc. `spawn_pool` consumes one
    // clone; `with_pool` attaches the pool to the clone we keep for API handlers
    // so `generate_on_demand` routes through the shared worker pool.
    let worker_pool = service.clone().spawn_pool();
    let service = service.with_pool(worker_pool.clone());
    Some((service, worker_pool))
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
) -> Option<(
    mariner_core::services::MarkerAnalysisService,
    mariner_core::services::MarkerWorkerPool,
)> {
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
    );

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

    // Workers pull from the bounded channel; `with_worker_pool` attaches the
    // pool to the clone kept for the orchestrator so scan-completion enqueue
    // routes through the same pool (trickplay pattern).
    let worker_pool = mariner_core::services::MarkerWorkerPool::spawn(
        config.markers.max_concurrent,
        service.clone(),
    );
    let service = service.with_worker_pool(worker_pool.clone());
    Some((service, worker_pool))
}

// ── Download service builder ────────────────────────────────────────────────

fn wire_download_service(
    pool: sqlx::SqlitePool,
    config: &Config,
    config_store: std::sync::Arc<mariner_core::config_store::ConfigStore>,
    write_actor: mariner_core::WriteActorHandle,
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
    // with write_actor: None and request_download would 500 without it.
    DownloadService::new(pool, cache_dir, config.downloads.ttl_seconds)
        .with_config_store(config_store)
        .with_write_actor(write_actor)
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
