use super::*;
use mariner_db::models::LibraryType;
use std::env;
use std::io::Write;
use std::net::Ipv4Addr;

/// Every `MARINER_` var `apply_env_overrides` reads, so the helpers below can
/// save and restore each; add new vars here (see AGENTS.md).
const MARINER_ENV_VARS: &[&str] = &[
    "MARINER_SERVER__BIND_ADDRESS",
    "MARINER_SERVER__PORT",
    "MARINER_SERVER__NAME",
    "MARINER_SERVER__DEFAULT_LANGUAGE",
    "MARINER_SERVER__TLS_CERT_PATH",
    "MARINER_SERVER__TLS_KEY_PATH",
    "MARINER_SERVER__TRUSTED_PROXIES",
    "MARINER_SERVER__PUBLIC_URL",
    "MARINER_LIBRARIES",
    "MARINER_DATABASE__PATH",
    "MARINER_DATABASE__BACKUPS_DIR",
    "MARINER_DATABASE__MAX_CONNECTIONS",
    "MARINER_DATABASE__EVENTS_MAX_CONNECTIONS",
    "MARINER_DATABASE__IDLE_TIMEOUT_SECONDS",
    "MARINER_DATABASE__ACQUIRE_TIMEOUT_SECONDS",
    "MARINER_DATABASE__COMMAND_TIMEOUT_SECONDS",
    "MARINER_LOG_LEVEL",
    "MARINER_LOGGING__FORMAT",
    "MARINER_LOGGING__FILE",
    #[cfg(feature = "telemetry")]
    "MARINER_TELEMETRY__ENABLED",
    #[cfg(feature = "telemetry")]
    "MARINER_TELEMETRY__OTLP_ENDPOINT",
    #[cfg(feature = "telemetry")]
    "MARINER_TELEMETRY__SERVICE_NAME",
    #[cfg(feature = "telemetry")]
    "MARINER_TELEMETRY__SAMPLE_RATIO",
    "MARINER_DOWNLOADS__CACHE_DIR",
    "MARINER_DOWNLOADS__TTL_SECONDS",
    "MARINER_DOWNLOADS__MAX_CONCURRENT",
    "MARINER_DOWNLOADS__MAX_IN_FLIGHT_PER_USER",
    "MARINER_DOWNLOADS__THREADS",
    "MARINER_DOWNLOADS__MAX_BYTES_PER_USER",
    "MARINER_DOWNLOADS__MIN_FREE_BYTES",
    "MARINER_DOWNLOADS__MAX_CACHE_BYTES",
    "MARINER_SUBTITLES__CACHE_DIR",
    "MARINER_SUBTITLES__PRE_EXTRACT",
    "MARINER_SUBTITLES__DOWNLOAD__ENABLED",
    "MARINER_SUBTITLES__DOWNLOAD__API_KEY",
    "MARINER_SUBTITLES__DOWNLOAD__BASE_URL",
    "MARINER_SUBTITLES__DOWNLOAD__SUBDL__ENABLED",
    "MARINER_SUBTITLES__DOWNLOAD__SUBDL__API_KEY",
    "MARINER_SUBTITLES__DOWNLOAD__SUBDL__BASE_URL",
    "MARINER_SUBTITLES__DOWNLOAD__PODNAPISI__ENABLED",
    "MARINER_SUBTITLES__DOWNLOAD__PODNAPISI__BASE_URL",
    "MARINER_SUBTITLES__DOWNLOAD__LANGUAGES",
    "MARINER_PROVIDERS__TMDB__KEY",
    "MARINER_PROVIDERS__TVDB__KEY",
    "MARINER_HLS__CACHE_DIR",
    "MARINER_HLS__SEGMENT_TTL_SECONDS",
    "MARINER_HLS__PAUSE_GRACE_SECONDS",
    "MARINER_HLS__TEARDOWN_GRACE_SECONDS",
    "MARINER_HLS__FULL_GPU_LADDER",
    "MARINER_HLS__AUDIO_PASSTHROUGH_CODECS",
    "MARINER_HLS__OUTPUT_VIDEO_CODEC",
    "MARINER_HLS__HDR_OUTPUT_VIDEO_CODEC",
    "MARINER_HLS__LOOKAHEAD_LIMIT_SECONDS",
    "MARINER_HLS__MAX_SESSION_BYTES",
    "MARINER_HLS__MAX_CACHE_BYTES",
    "MARINER_HLS__SEEK_BACK_GRACE_SECONDS",
    "MARINER_HLS__MAX_CONCURRENT_SESSIONS",
    "MARINER_HLS__MAX_SESSIONS_PER_USER",
    "MARINER_REMUX__CACHE_DIR",
    "MARINER_REMUX__MAX_CONCURRENT",
    "MARINER_REMUX__TTL_SECONDS",
    "MARINER_STREAMING__ACQUIRE_TIMEOUT_SECONDS",
    "MARINER_STREAMING__STARTUP_TIMEOUT_SECONDS",
    "MARINER_STREAMING__PRODUCER_STALL_TIMEOUT_SECONDS",
    "MARINER_STREAMING__PLAYBACK_GRANT_RENEWAL_SECONDS",
    "MARINER_STREAMING__DIRECT_TRANSCODE_MAX_CONCURRENT",
    "MARINER_STREAMING__TONEMAP_ENABLED",
    "MARINER_TRICKPLAY__CACHE_DIR",
    "MARINER_TRICKPLAY__INTERVAL_SECONDS",
    "MARINER_TRICKPLAY__THUMB_WIDTH",
    "MARINER_TRICKPLAY__THUMB_HEIGHT",
    "MARINER_TRICKPLAY__TILE_COLUMNS",
    "MARINER_TRICKPLAY__JPEG_QUALITY",
    "MARINER_TRICKPLAY__MAX_CONCURRENT",
    "MARINER_TRICKPLAY__FFMPEG_THREADS",
    "MARINER_TRICKPLAY__FILTER_THREADS",
    "MARINER_TRICKPLAY__HWACCEL_TIME_BUDGET_SECS",
    "MARINER_TRICKPLAY__HWACCEL_RECOVERY_GRACE_SECS",
    "MARINER_TRICKPLAY__ENABLED",
    "MARINER_IMAGES__CACHE_DIR",
    "MARINER_IMAGES__ENABLED",
    "MARINER_IMAGES__MAX_CONCURRENT_DOWNLOADS",
    "MARINER_IMAGES__MAX_CACHE_MB",
    "MARINER_IMAGES__PREFETCH",
    "MARINER_HARDWARE__ENCODING__ENABLED",
    "MARINER_HARDWARE__ENCODING__DEVICE",
    "MARINER_HARDWARE__DECODING__ENABLED",
    "MARINER_HARDWARE__DECODING__DEVICE",
    "MARINER_HARDWARE__PROBE",
    "MARINER_AUTH__SESSION_EXPIRY_HOURS",
    "MARINER_OIDC__ISSUER_URL",
    "MARINER_OIDC__CLIENT_ID",
    "MARINER_OIDC__CLIENT_SECRET",
    "MARINER_OIDC__REDIRECT_URI",
    "MARINER_OIDC__AUTO_PROVISION",
    "MARINER_ENRICHMENT__MAX_CONCURRENT",
    "MARINER_ENRICHMENT__PER_ITEM_TIMEOUT_SECONDS",
    "MARINER_ENRICHMENT__PROBE_MAX_CONCURRENT",
    "MARINER_ENRICHMENT__PROBE_TIMEOUT_SECONDS",
    "MARINER_ENRICHMENT__PROBE_ENABLED",
    "MARINER_ENRICHMENT__METADATA_LANGUAGE",
    "MARINER_METADATA_REFRESH__ENABLED",
    "MARINER_METADATA_REFRESH__TMDB_MAX_AGE_DAYS",
    "MARINER_METADATA_REFRESH__TVDB_MAX_AGE_DAYS",
    "MARINER_METADATA_REFRESH__TVMAZE_MAX_AGE_DAYS",
    "MARINER_METADATA_REFRESH__BATCH_SIZE",
    "MARINER_ACTIVITY_FEED__RETENTION_DAYS",
    "MARINER_ACTIVITY_FEED__MAX_ROWS",
    "MARINER_SCHEDULER__MAX_CONCURRENT_JOBS",
    "MARINER_JOBS__MAX_CONCURRENT",
    "MARINER_MARKERS__ENABLED",
    "MARINER_MARKERS__AUTO_DETECT",
    "MARINER_MARKERS__MAX_CONCURRENT",
    "MARINER_MARKERS__INTRO_SCAN_WINDOW_SECONDS",
    "MARINER_MARKERS__CREDITS_SCAN_WINDOW_SECONDS",
    "MARINER_MARKERS__INTRO_WINDOW_FRACTION",
    "MARINER_MARKERS__CREDITS_WINDOW_FRACTION",
    "MARINER_MARKERS__MIN_EPISODES_FOR_DETECTION",
    "MARINER_MARKERS__CONSENSUS_RATIO",
    "MARINER_MARKERS__FINGERPRINT_TOLERANCE",
    "MARINER_MARKERS__MIN_SEASON_COVERAGE",
    "MARINER_MARKERS__MAX_ANALYSIS_ATTEMPTS",
    "MARINER_MARKERS__ANALYSIS_BACKOFF_BASE_SECONDS",
    "MARINER_MARKERS__AUTO_DETECT_STRUCTURAL",
    "MARINER_MARKERS__STRUCTURAL_MIN_RUN_SECONDS",
    "MARINER_MARKERS__STRUCTURAL_END_ANCHOR_SECONDS",
    "MARINER_MARKERS__STRUCTURAL_SCAN_FPS",
    "MARINER_MARKERS__STRUCTURAL_USE_SILENCE_HINT",
    "MARINER_MARKERS__BLACKDETECT_PIC_TH",
    "MARINER_MARKERS__BLACKDETECT_REFINE_PIC_TH",
    "MARINER_MARKERS__BLACKDETECT_PIX_TH",
];

fn test_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mariner_test_config_{}", name));
    // Clean up any leftovers from a previous failed run.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_config(dir: &Path, filename: &str, contents: &str) -> PathBuf {
    let path = dir.join(filename);
    let mut f = std::fs::File::create(&path).unwrap();
    write!(f, "{}", contents).unwrap();
    path
}

/// The caller must hold [`ENV_LOCK`]: mutating the environment is `unsafe` in
/// edition 2024 while another thread may read it.
fn set_env_var(key: &str, value: &str) {
    // SAFETY: the caller holds ENV_LOCK, which serializes every env mutation
    // and env read in this module (config::store's tests take the same lock),
    // so no other thread observes the environment mid-write.
    unsafe { env::set_var(key, value) }
}

/// The caller must hold [`ENV_LOCK`], for the same reason as [`set_env_var`].
fn remove_env_var(key: &str) {
    // SAFETY: the caller holds ENV_LOCK, which serializes every env mutation
    // and env read in this module (config::store's tests take the same lock),
    // so no other thread observes the environment mid-write.
    unsafe { env::remove_var(key) }
}

/// Save and remove all `MARINER_` vars, run `f`, then restore them so parallel
/// tests don't pollute each other.
fn with_clean_env(f: impl FnOnce()) {
    let _lock = ENV_LOCK.lock().unwrap();
    let saved: Vec<(&str, Option<String>)> = MARINER_ENV_VARS
        .iter()
        .map(|k| (*k, env::var(k).ok()))
        .collect();
    for k in MARINER_ENV_VARS {
        remove_env_var(k);
    }
    f();
    for (k, v) in saved {
        match v {
            Some(v) => set_env_var(k, &v),
            None => remove_env_var(k),
        }
    }
}

/// Run `f` with one temporary var set and every other `MARINER_` var cleared,
/// restoring everything afterwards.
fn with_env_var(key: &str, value: &str, f: impl FnOnce()) {
    let _lock = ENV_LOCK.lock().unwrap();
    let saved_all: Vec<(&str, Option<String>)> = MARINER_ENV_VARS
        .iter()
        .map(|k| (*k, env::var(k).ok()))
        .collect();
    for k in MARINER_ENV_VARS {
        remove_env_var(k);
    }
    set_env_var(key, value);
    f();
    for (k, v) in saved_all {
        match v {
            Some(v) => set_env_var(k, &v),
            None => remove_env_var(k),
        }
    }
}

#[test]
fn test_defaults() {
    with_clean_env(|| {
        let config = Config::load(None).expect("defaults should produce a valid config");

        assert_eq!(
            config.server.bind_address,
            IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)),
            "default bind address should be 127.0.0.1"
        );
        assert_eq!(config.server.port, 7797, "default port should be 7797");
        assert!(
            config.libraries.is_empty(),
            "default libraries should be empty"
        );
        assert_eq!(
            config.database.path,
            PathBuf::from("./data/mariner.db"),
            "default database path should be ./data/mariner.db"
        );
        assert_eq!(
            config.log_level,
            LogLevel::Info,
            "default log level should be Info"
        );
        assert_eq!(
            config.logging.format,
            LogFormat::Text,
            "default log format should be Text"
        );
        assert!(
            config.logging.file.is_none(),
            "default logging.file should be None (stderr only)"
        );
        #[cfg(feature = "telemetry")]
        {
            assert!(
                !config.telemetry.enabled,
                "telemetry must be off by default even when the feature is compiled"
            );
            assert_eq!(
                config.telemetry.otlp_endpoint, "http://127.0.0.1:4318/v1/traces",
                "default telemetry endpoint should be the local collector traces path"
            );
            assert_eq!(
                config.telemetry.service_name, "mariner",
                "default telemetry service name should be mariner"
            );
            assert!(
                (config.telemetry.sample_ratio - 1.0).abs() < f64::EPSILON,
                "default telemetry sample ratio should be 1.0"
            );
        }
        assert_eq!(
            config.subtitles.cache_dir,
            PathBuf::from("./data/subtitles"),
            "default subtitles.cache_dir should be ./data/subtitles"
        );
        assert_eq!(
            config.hls.cache_dir,
            PathBuf::from("./data/hls"),
            "default hls.cache_dir should be ./data/hls"
        );
        assert_eq!(
            config.hls.segment_ttl_seconds, 3600,
            "default hls.segment_ttl_seconds should be 3600"
        );
        assert_eq!(
            config.hls.pause_grace_seconds, 20,
            "default hls.pause_grace_seconds should be 20"
        );
        assert_eq!(
            config.hls.teardown_grace_seconds, 180,
            "default hls.teardown_grace_seconds should be 180"
        );
        assert!(
            config.hls.full_gpu_ladder,
            "default hls.full_gpu_ladder should be true"
        );
        assert_eq!(
            config.hls.max_concurrent_sessions, 1,
            "default hls.max_concurrent_sessions should be 1"
        );
        assert_eq!(
            config.hls.max_sessions_per_user, 1,
            "default hls.max_sessions_per_user should be 1"
        );
        assert_eq!(
            config.hls.audio_passthrough_codecs,
            Vec::<String>::new(),
            "default hls.audio_passthrough_codecs should be empty (Issue 12: passthrough off for Chrome)"
        );
        assert_eq!(
            config.hls.output_video_codec, "h264",
            "default hls.output_video_codec should be h264"
        );
        assert_eq!(
            config.hls.hdr_output_video_codec, "auto",
            "default hls.hdr_output_video_codec should be auto"
        );
        assert_eq!(config.hls.lookahead_limit_seconds, 0);
        assert_eq!(config.hls.max_session_bytes, 0);
        assert_eq!(config.hls.max_cache_bytes, 0);
        assert_eq!(config.hls.seek_back_grace_seconds, 0);
        assert_eq!(
            config.remux.cache_dir,
            PathBuf::from("./data/remux"),
            "default remux.cache_dir should be ./data/remux"
        );
        assert_eq!(
            config.remux.max_concurrent, 2,
            "default remux.max_concurrent should be 2"
        );
        assert_eq!(
            config.remux.ttl_seconds, 604_800,
            "default remux.ttl_seconds should be 604800 (7 days)"
        );
        assert_eq!(config.streaming.acquire_timeout_seconds, 15);
        assert_eq!(config.streaming.startup_timeout_seconds, 10);
        assert_eq!(config.streaming.producer_stall_timeout_seconds, 300);
        assert_eq!(config.streaming.playback_grant_renewal_seconds, 300);
        assert_eq!(config.streaming.direct_transcode_max_concurrent, 2);
        assert!(config.streaming.tonemap_enabled);

        assert!(
            config.hardware.encoding.enabled,
            "default hardware.encoding.enabled should be true (auto-detect)"
        );
        assert_eq!(
            config.hardware.encoding.device, "none",
            "default hardware.encoding.device should be none (auto-detect)"
        );
        assert!(
            config.hardware.decoding.enabled,
            "default hardware.decoding.enabled should be true (auto-detect)"
        );
        assert_eq!(
            config.hardware.decoding.device, "none",
            "default hardware.decoding.device should be none (auto-detect)"
        );
        assert!(
            config.hardware.probe,
            "default hardware.probe should be true"
        );
    });
}

#[test]
fn test_config_file_overrides_defaults() {
    with_clean_env(|| {
        let dir = test_dir("config_file_overrides_defaults");
        // Root-level TOML keys MUST precede any [section] header, or they are
        // parsed as belonging to the last opened table.
        let toml = r#"libraries = ["/media/movies"]
log_level = "debug"

[server]
bind_address = "0.0.0.0"
port = 8080

[database]
path = "./custom/mariner.db"
"#;
        let path = write_config(&dir, "mariner.toml", toml);

        let config = Config::load(Some(&path)).expect("valid config file should load successfully");

        assert_eq!(
            config.server.bind_address,
            IpAddr::V4(Ipv4Addr::new(0, 0, 0, 0))
        );
        assert_eq!(config.server.port, 8080);
        assert_eq!(config.libraries, vec![PathBuf::from("/media/movies")]);
        assert_eq!(config.database.path, PathBuf::from("./custom/mariner.db"));
        assert_eq!(config.log_level, LogLevel::Debug);
    });
}

#[test]
fn test_env_var_overrides_config_file() {
    let dir = test_dir("env_var_overrides_config_file");
    let toml = r#"
[server]
port = 8080
"#;
    let path = write_config(&dir, "mariner.toml", toml);

    with_env_var("MARINER_SERVER__PORT", "9999", || {
        let config = Config::load(Some(&path)).expect("load should succeed");

        assert_eq!(config.server.port, 9999);
        assert_eq!(
            config.server.bind_address,
            IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))
        );
    });
}

#[test]
fn test_server_default_language_env_var() {
    with_env_var("MARINER_SERVER__DEFAULT_LANGUAGE", "fr", || {
        let config = Config::load(None).expect("valid language env should load");
        assert_eq!(config.server.default_language, "fr");
    });
    with_env_var("MARINER_SERVER__DEFAULT_LANGUAGE", "eng", || {
        let config = Config::load(None).expect("three-letter ISO 639-3 code should load");
        assert_eq!(config.server.default_language, "eng");
    });
    with_env_var("MARINER_SERVER__DEFAULT_LANGUAGE", "EN", || {
        let err = Config::load(None).unwrap_err();
        match err {
            ConfigError::InvalidEnvVar { key, value, .. } => {
                assert_eq!(key, "MARINER_SERVER__DEFAULT_LANGUAGE");
                assert_eq!(value, "EN");
            }
            other => panic!("expected InvalidEnvVar, got {other:?}"),
        }
    });
}

#[test]
fn test_config_validate_rejects_invalid_default_language() {
    let mut config = Config::default();
    for invalid in ["english", "EN", "e", "12"] {
        config.server.default_language = invalid.into();
        assert!(
            matches!(config.validate(), Err(ConfigError::InvalidConfig(_))),
            "{invalid:?} must be rejected by Config::validate"
        );
    }
    config.server.default_language = "fr".into();
    assert!(config.validate().is_ok());
}

#[test]
fn test_malformed_toml_returns_error() {
    with_clean_env(|| {
        let dir = test_dir("malformed_toml_returns_error");
        let path = write_config(&dir, "broken.toml", "[[server]]\nport = broken");

        let err = Config::load(Some(&path)).unwrap_err();
        match err {
            ConfigError::ParseError(msg) => {
                assert!(
                    !msg.is_empty(),
                    "parse error message should describe the problem"
                );
                assert!(
                    msg.contains("expected") || msg.contains("invalid") || msg.contains("break"),
                    "parse error message should hint at the location or cause: got {msg:?}"
                );
            }
            other => panic!("expected ParseError, got {other:?}"),
        }
    });
}

#[test]
fn test_explicit_path_nonexistent_returns_error() {
    with_clean_env(|| {
        let dir = test_dir("explicit_path_nonexistent_returns_error");
        let nonexistent = dir.join("does_not_exist.toml");

        let err = Config::load(Some(&nonexistent)).unwrap_err();
        match err {
            ConfigError::FileNotFound(msg) => {
                assert!(
                    msg.contains("does_not_exist.toml"),
                    "error message should mention the path: got {msg:?}"
                );
            }
            other => panic!("expected FileNotFound, got {other:?}"),
        }
    });
}

#[test]
fn test_env_var_invalid_value_returns_error() {
    with_env_var("MARINER_SERVER__PORT", "notanumber", || {
        let err = Config::load(None).unwrap_err();
        match err {
            ConfigError::InvalidEnvVar { key, value, .. } => {
                assert_eq!(key, "MARINER_SERVER__PORT");
                assert_eq!(value, "notanumber");
            }
            other => panic!("expected InvalidEnvVar, got {other:?}"),
        }
    });
}

#[test]
fn test_env_var_invalid_log_level_returns_error() {
    with_env_var("MARINER_LOG_LEVEL", "superverbose", || {
        let err = Config::load(None).unwrap_err();
        match err {
            ConfigError::InvalidEnvVar { key, value, .. } => {
                assert_eq!(key, "MARINER_LOG_LEVEL");
                assert_eq!(value, "superverbose");
            }
            other => panic!("expected InvalidEnvVar, got {other:?}"),
        }
    });
}

#[test]
fn test_env_var_invalid_log_format_returns_error() {
    with_env_var("MARINER_LOGGING__FORMAT", "xml", || {
        let err = Config::load(None).unwrap_err();
        match err {
            ConfigError::InvalidEnvVar { key, value, .. } => {
                assert_eq!(key, "MARINER_LOGGING__FORMAT");
                assert_eq!(value, "xml");
            }
            other => panic!("expected InvalidEnvVar, got {other:?}"),
        }
    });
}

#[test]
fn test_logging_env_vars() {
    with_env_var("MARINER_LOGGING__FORMAT", "json", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(
            config.logging.format,
            LogFormat::Json,
            "MARINER_LOGGING__FORMAT should set logging.format"
        );
    });

    with_env_var("MARINER_LOGGING__FILE", "/var/log/mariner.log", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(
            config.logging.file.as_deref(),
            Some(Path::new("/var/log/mariner.log")),
            "MARINER_LOGGING__FILE should set logging.file"
        );
    });
}

#[cfg(feature = "telemetry")]
#[test]
fn test_telemetry_env_vars() {
    with_env_var("MARINER_TELEMETRY__ENABLED", "true", || {
        let config = Config::load(None).expect("load should succeed");
        assert!(
            config.telemetry.enabled,
            "MARINER_TELEMETRY__ENABLED should set telemetry.enabled"
        );
    });

    with_env_var(
        "MARINER_TELEMETRY__OTLP_ENDPOINT",
        "https://collector.example.test/v1/traces",
        || {
            let config = Config::load(None).expect("load should succeed");
            assert_eq!(
                config.telemetry.otlp_endpoint, "https://collector.example.test/v1/traces",
                "MARINER_TELEMETRY__OTLP_ENDPOINT should set telemetry.otlp_endpoint"
            );
        },
    );

    with_env_var("MARINER_TELEMETRY__SERVICE_NAME", "mariner-lab", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(
            config.telemetry.service_name, "mariner-lab",
            "MARINER_TELEMETRY__SERVICE_NAME should set telemetry.service_name"
        );
    });

    with_env_var("MARINER_TELEMETRY__SAMPLE_RATIO", "0.1", || {
        let config = Config::load(None).expect("load should succeed");
        assert!(
            (config.telemetry.sample_ratio - 0.1).abs() < f64::EPSILON,
            "MARINER_TELEMETRY__SAMPLE_RATIO should set telemetry.sample_ratio"
        );
    });
}

#[cfg(feature = "telemetry")]
#[test]
fn test_telemetry_sample_ratio_out_of_range_is_rejected() {
    with_clean_env(|| {
        let dir = test_dir("telemetry_ratio");
        let toml = r#"
[telemetry]
enabled = true
sample_ratio = 1.5
"#;
        let path = write_config(&dir, "telemetry-ratio.toml", toml);
        match Config::load(Some(&path)) {
            Err(ConfigError::InvalidConfig(message)) => {
                assert!(
                    message.contains("sample_ratio"),
                    "error should name the offending field: {message}"
                );
            }
            other => panic!("expected InvalidConfig, got {other:?}"),
        }
    });
}

#[cfg(feature = "telemetry")]
#[test]
fn test_telemetry_invalid_endpoint_is_rejected_when_enabled() {
    with_clean_env(|| {
        let dir = test_dir("telemetry_endpoint");
        let toml = r#"
[telemetry]
enabled = true
otlp_endpoint = "collector:4318"
"#;
        let path = write_config(&dir, "telemetry-endpoint.toml", toml);
        match Config::load(Some(&path)) {
            Err(ConfigError::InvalidConfig(message)) => {
                assert!(
                    message.contains("otlp_endpoint"),
                    "error should name the offending field: {message}"
                );
            }
            other => panic!("expected InvalidConfig, got {other:?}"),
        }
    });
}

#[cfg(feature = "telemetry")]
#[test]
fn test_telemetry_disabled_ignores_empty_endpoint() {
    with_clean_env(|| {
        // A disabled section must never block boot, even with placeholder
        // values an operator left half-filled.
        let dir = test_dir("telemetry_disabled");
        let toml = r#"
[telemetry]
enabled = false
otlp_endpoint = ""
service_name = ""
"#;
        let path = write_config(&dir, "telemetry-disabled.toml", toml);
        let config = Config::load(Some(&path))
            .expect("a disabled telemetry section must not fail validation");
        assert!(!config.telemetry.enabled);
    });
}

#[test]
fn test_subtitles_env_var() {
    with_env_var(
        "MARINER_SUBTITLES__CACHE_DIR",
        "/var/cache/mariner/subtitles",
        || {
            let config = Config::load(None).expect("load should succeed");
            assert_eq!(
                config.subtitles.cache_dir,
                PathBuf::from("/var/cache/mariner/subtitles"),
                "MARINER_SUBTITLES__CACHE_DIR should set subtitles.cache_dir"
            );
        },
    );
}

#[test]
fn test_downloads_env_vars() {
    with_env_var(
        "MARINER_DOWNLOADS__CACHE_DIR",
        "/var/cache/mariner/downloads",
        || {
            let config = Config::load(None).expect("load should succeed");
            assert_eq!(
                config.downloads.cache_dir,
                PathBuf::from("/var/cache/mariner/downloads"),
                "MARINER_DOWNLOADS__CACHE_DIR should set downloads.cache_dir"
            );
        },
    );

    with_env_var("MARINER_DOWNLOADS__TTL_SECONDS", "43200", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(
            config.downloads.ttl_seconds, 43200,
            "MARINER_DOWNLOADS__TTL_SECONDS should set downloads.ttl_seconds"
        );
    });

    with_env_var("MARINER_DOWNLOADS__MAX_CONCURRENT", "2", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(config.downloads.max_concurrent, 2);
    });

    with_env_var("MARINER_DOWNLOADS__MAX_IN_FLIGHT_PER_USER", "6", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(config.downloads.max_in_flight_per_user, 6);
    });

    with_env_var("MARINER_DOWNLOADS__THREADS", "3", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(config.downloads.threads, 3);
    });

    with_env_var(
        "MARINER_DOWNLOADS__MAX_BYTES_PER_USER",
        "1073741824",
        || {
            let config = Config::load(None).expect("load should succeed");
            assert_eq!(config.downloads.max_bytes_per_user, 1_073_741_824);
        },
    );

    with_env_var("MARINER_DOWNLOADS__MIN_FREE_BYTES", "536870912", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(config.downloads.min_free_bytes, 536_870_912);
    });

    with_env_var("MARINER_DOWNLOADS__MAX_CACHE_BYTES", "2147483648", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(config.downloads.max_cache_bytes, 2_147_483_648);
    });
}

#[test]
fn test_hls_env_vars() {
    with_env_var("MARINER_HLS__CACHE_DIR", "/var/cache/mariner/hls", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(
            config.hls.cache_dir,
            PathBuf::from("/var/cache/mariner/hls"),
            "MARINER_HLS__CACHE_DIR should set hls.cache_dir"
        );
    });

    with_env_var("MARINER_HLS__SEGMENT_TTL_SECONDS", "1800", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(
            config.hls.segment_ttl_seconds, 1800,
            "MARINER_HLS__SEGMENT_TTL_SECONDS should set hls.segment_ttl_seconds"
        );
    });

    with_env_var("MARINER_HLS__PAUSE_GRACE_SECONDS", "45", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(
            config.hls.pause_grace_seconds, 45,
            "MARINER_HLS__PAUSE_GRACE_SECONDS should set hls.pause_grace_seconds"
        );
    });

    with_env_var("MARINER_HLS__TEARDOWN_GRACE_SECONDS", "240", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(
            config.hls.teardown_grace_seconds, 240,
            "MARINER_HLS__TEARDOWN_GRACE_SECONDS should set hls.teardown_grace_seconds"
        );
    });

    // Out-of-range graces are rejected, mirroring the admin-settings ranges.
    with_env_var("MARINER_HLS__PAUSE_GRACE_SECONDS", "0", || {
        let err = Config::load(None).unwrap_err();
        assert!(
            matches!(err, ConfigError::InvalidEnvVar { .. }),
            "0 must be rejected for hls.pause_grace_seconds"
        );
    });
    with_env_var("MARINER_HLS__TEARDOWN_GRACE_SECONDS", "10", || {
        let err = Config::load(None).unwrap_err();
        assert!(
            matches!(err, ConfigError::InvalidEnvVar { .. }),
            "sub-30s teardown grace must be rejected"
        );
    });
    with_env_var("MARINER_HLS__TEARDOWN_GRACE_SECONDS", "0", || {
        let config = Config::load(None).expect("0 means immediate completed reuse removal");
        assert_eq!(config.hls.teardown_grace_seconds, 0);
    });

    with_env_var("MARINER_HLS__FULL_GPU_LADDER", "false", || {
        let config = Config::load(None).expect("load should succeed");
        assert!(
            !config.hls.full_gpu_ladder,
            "MARINER_HLS__FULL_GPU_LADDER=false should set hls.full_gpu_ladder"
        );
    });

    with_env_var("MARINER_HLS__MAX_CONCURRENT_SESSIONS", "3", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(
            config.hls.max_concurrent_sessions, 3,
            "MARINER_HLS__MAX_CONCURRENT_SESSIONS should set hls.max_concurrent_sessions"
        );
    });

    with_env_var("MARINER_HLS__MAX_SESSIONS_PER_USER", "2", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(
            config.hls.max_sessions_per_user, 2,
            "MARINER_HLS__MAX_SESSIONS_PER_USER should set hls.max_sessions_per_user"
        );
    });

    with_env_var(
        "MARINER_HLS__AUDIO_PASSTHROUGH_CODECS",
        "ac3,eac3,dts",
        || {
            let config = Config::load(None).expect("load should succeed");
            assert_eq!(
                config.hls.audio_passthrough_codecs,
                vec!["ac3".to_owned(), "eac3".to_owned(), "dts".to_owned()],
                "MARINER_HLS__AUDIO_PASSTHROUGH_CODECS should set hls.audio_passthrough_codecs"
            );
        },
    );

    with_env_var("MARINER_HLS__AUDIO_PASSTHROUGH_CODECS", "  ", || {
        // Empty/whitespace means "passthrough off", not a boot error.
        let config = Config::load(None).expect("an empty codec list is the off state");
        assert!(
            config.hls.audio_passthrough_codecs.is_empty(),
            "an empty codec list must leave passthrough off"
        );
    });

    with_env_var("MARINER_HLS__OUTPUT_VIDEO_CODEC", "hevc", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(
            config.hls.output_video_codec, "hevc",
            "MARINER_HLS__OUTPUT_VIDEO_CODEC should set hls.output_video_codec"
        );
    });

    with_env_var("MARINER_HLS__HDR_OUTPUT_VIDEO_CODEC", "hevc", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(
            config.hls.hdr_output_video_codec, "hevc",
            "MARINER_HLS__HDR_OUTPUT_VIDEO_CODEC should set hls.hdr_output_video_codec"
        );
    });

    with_env_var("MARINER_HLS__HDR_OUTPUT_VIDEO_CODEC", "vp9", || {
        let err = Config::load(None).expect_err("an unknown HDR output codec is invalid");
        assert!(
            format!("{err}").contains("MARINER_HLS__HDR_OUTPUT_VIDEO_CODEC"),
            "the error should name the offending env var: {err}"
        );
    });

    with_env_var("MARINER_HLS__OUTPUT_VIDEO_CODEC", "vp9", || {
        let err = Config::load(None).expect_err("an unknown output codec is invalid");
        assert!(
            format!("{err}").contains("MARINER_HLS__OUTPUT_VIDEO_CODEC"),
            "the error should name the offending env var: {err}"
        );
    });

    with_env_var("MARINER_HLS__LOOKAHEAD_LIMIT_SECONDS", "60", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(config.hls.lookahead_limit_seconds, 60);
    });
    with_env_var("MARINER_HLS__LOOKAHEAD_LIMIT_SECONDS", "30", || {
        let err = Config::load(None).expect_err("sub-60 lookahead is invalid");
        assert!(format!("{err}").contains("MARINER_HLS__LOOKAHEAD_LIMIT_SECONDS"));
    });
    with_env_var("MARINER_HLS__MAX_SESSION_BYTES", "1048576", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(config.hls.max_session_bytes, 1_048_576);
    });
    with_env_var("MARINER_HLS__MAX_CACHE_BYTES", "2097152", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(config.hls.max_cache_bytes, 2_097_152);
    });
    with_env_var("MARINER_HLS__SEEK_BACK_GRACE_SECONDS", "60", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(config.hls.seek_back_grace_seconds, 60);
    });
    with_env_var("MARINER_HLS__SEEK_BACK_GRACE_SECONDS", "10", || {
        let err = Config::load(None).expect_err("sub-60 seek-back grace is invalid");
        assert!(format!("{err}").contains("MARINER_HLS__SEEK_BACK_GRACE_SECONDS"));
    });
    with_env_var("MARINER_STREAMING__ACQUIRE_TIMEOUT_SECONDS", "5", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(config.streaming.acquire_timeout_seconds, 5);
    });
    with_env_var("MARINER_STREAMING__ACQUIRE_TIMEOUT_SECONDS", "0", || {
        let err = Config::load(None).expect_err("zero acquire timeout is invalid");
        assert!(format!("{err}").contains("MARINER_STREAMING__ACQUIRE_TIMEOUT_SECONDS"));
    });
    with_env_var("MARINER_STREAMING__STARTUP_TIMEOUT_SECONDS", "20", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(config.streaming.startup_timeout_seconds, 20);
    });
    with_env_var("MARINER_STREAMING__STARTUP_TIMEOUT_SECONDS", "61", || {
        let err = Config::load(None).expect_err("over-60 startup timeout is invalid");
        assert!(format!("{err}").contains("MARINER_STREAMING__STARTUP_TIMEOUT_SECONDS"));
    });
    with_env_var(
        "MARINER_STREAMING__PLAYBACK_GRANT_RENEWAL_SECONDS",
        "60",
        || {
            let config = Config::load(None).expect("minimum grant interval");
            assert_eq!(config.streaming.playback_grant_renewal_seconds, 60);
        },
    );
    with_env_var(
        "MARINER_STREAMING__PLAYBACK_GRANT_RENEWAL_SECONDS",
        "59",
        || {
            assert!(Config::load(None).is_err());
        },
    );
    with_env_var(
        "MARINER_STREAMING__PRODUCER_STALL_TIMEOUT_SECONDS",
        "600",
        || {
            let config = Config::load(None).expect("load should succeed");
            assert_eq!(config.streaming.producer_stall_timeout_seconds, 600);
        },
    );
    with_env_var(
        "MARINER_STREAMING__PRODUCER_STALL_TIMEOUT_SECONDS",
        "10",
        || {
            let err = Config::load(None).expect_err("sub-30 stall timeout is invalid");
            assert!(format!("{err}").contains("MARINER_STREAMING__PRODUCER_STALL_TIMEOUT_SECONDS"));
        },
    );
    with_env_var(
        "MARINER_STREAMING__DIRECT_TRANSCODE_MAX_CONCURRENT",
        "4",
        || {
            let config = Config::load(None).expect("load should succeed");
            assert_eq!(config.streaming.direct_transcode_max_concurrent, 4);
            assert!(config.streaming.tonemap_enabled);
        },
    );
    with_env_var(
        "MARINER_STREAMING__DIRECT_TRANSCODE_MAX_CONCURRENT",
        "0",
        || {
            let err = Config::load(None).expect_err("zero concurrent transcodes is invalid");
            assert!(
                format!("{err}").contains("MARINER_STREAMING__DIRECT_TRANSCODE_MAX_CONCURRENT")
            );
        },
    );
    with_env_var("MARINER_STREAMING__TONEMAP_ENABLED", "false", || {
        let config = Config::load(None).expect("load should succeed");
        assert!(!config.streaming.tonemap_enabled);
    });
}

#[test]
fn test_remux_env_vars() {
    with_env_var(
        "MARINER_REMUX__CACHE_DIR",
        "/var/cache/mariner/remux",
        || {
            let config = Config::load(None).expect("load should succeed");
            assert_eq!(
                config.remux.cache_dir,
                PathBuf::from("/var/cache/mariner/remux"),
                "MARINER_REMUX__CACHE_DIR should set remux.cache_dir"
            );
        },
    );

    with_env_var("MARINER_REMUX__MAX_CONCURRENT", "4", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(
            config.remux.max_concurrent, 4,
            "MARINER_REMUX__MAX_CONCURRENT should set remux.max_concurrent"
        );
    });

    with_env_var("MARINER_REMUX__TTL_SECONDS", "86400", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(
            config.remux.ttl_seconds, 86400,
            "MARINER_REMUX__TTL_SECONDS should set remux.ttl_seconds"
        );
    });

    // Out-of-range values are rejected, mirroring the admin-settings ranges.
    with_env_var("MARINER_REMUX__MAX_CONCURRENT", "0", || {
        let err = Config::load(None).unwrap_err();
        assert!(
            matches!(err, ConfigError::InvalidEnvVar { .. }),
            "0 must be rejected for remux.max_concurrent"
        );
    });
    with_env_var("MARINER_REMUX__TTL_SECONDS", "10", || {
        let err = Config::load(None).unwrap_err();
        assert!(
            matches!(err, ConfigError::InvalidEnvVar { .. }),
            "sub-minute TTL must be rejected"
        );
    });
}

#[test]
fn test_trickplay_env_vars() {
    with_env_var(
        "MARINER_TRICKPLAY__CACHE_DIR",
        "/var/cache/mariner/trickplay",
        || {
            let config = Config::load(None).expect("load should succeed");
            assert_eq!(
                config.trickplay.cache_dir,
                PathBuf::from("/var/cache/mariner/trickplay"),
                "MARINER_TRICKPLAY__CACHE_DIR should set trickplay.cache_dir"
            );
        },
    );

    with_env_var("MARINER_TRICKPLAY__INTERVAL_SECONDS", "15", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(
            config.trickplay.interval_seconds, 15,
            "MARINER_TRICKPLAY__INTERVAL_SECONDS should set trickplay.interval_seconds"
        );
    });

    with_env_var("MARINER_TRICKPLAY__THUMB_WIDTH", "160", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(
            config.trickplay.thumb_width, 160,
            "MARINER_TRICKPLAY__THUMB_WIDTH should set trickplay.thumb_width"
        );
    });

    with_env_var("MARINER_TRICKPLAY__THUMB_HEIGHT", "90", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(
            config.trickplay.thumb_height, 90,
            "MARINER_TRICKPLAY__THUMB_HEIGHT should set trickplay.thumb_height"
        );
    });

    with_env_var("MARINER_TRICKPLAY__TILE_COLUMNS", "5", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(
            config.trickplay.tile_columns, 5,
            "MARINER_TRICKPLAY__TILE_COLUMNS should set trickplay.tile_columns"
        );
    });

    with_env_var("MARINER_TRICKPLAY__JPEG_QUALITY", "5", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(
            config.trickplay.jpeg_quality, 5,
            "MARINER_TRICKPLAY__JPEG_QUALITY should set trickplay.jpeg_quality"
        );
    });

    with_env_var("MARINER_TRICKPLAY__MAX_CONCURRENT", "4", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(
            config.trickplay.max_concurrent, 4,
            "MARINER_TRICKPLAY__MAX_CONCURRENT should set trickplay.max_concurrent"
        );
    });

    with_env_var("MARINER_TRICKPLAY__FFMPEG_THREADS", "2", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(
            config.trickplay.ffmpeg_threads, 2,
            "MARINER_TRICKPLAY__FFMPEG_THREADS should set trickplay.ffmpeg_threads"
        );
    });

    with_env_var("MARINER_TRICKPLAY__FILTER_THREADS", "2", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(
            config.trickplay.filter_threads, 2,
            "MARINER_TRICKPLAY__FILTER_THREADS should set trickplay.filter_threads"
        );
    });

    with_env_var("MARINER_TRICKPLAY__ENABLED", "false", || {
        let config = Config::load(None).expect("load should succeed");
        assert!(
            !config.trickplay.enabled,
            "MARINER_TRICKPLAY__ENABLED should disable trickplay"
        );
    });

    with_env_var("MARINER_TRICKPLAY__HWACCEL_TIME_BUDGET_SECS", "42", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(
            config.trickplay.hwaccel_time_budget_secs, 42,
            "MARINER_TRICKPLAY__HWACCEL_TIME_BUDGET_SECS should set trickplay.hwaccel_time_budget_secs"
        );
    });

    with_env_var(
        "MARINER_TRICKPLAY__HWACCEL_RECOVERY_GRACE_SECS",
        "300",
        || {
            let config = Config::load(None).expect("load should succeed");
            assert_eq!(
                config.trickplay.hwaccel_recovery_grace_secs, 300,
                "MARINER_TRICKPLAY__HWACCEL_RECOVERY_GRACE_SECS should set trickplay.hwaccel_recovery_grace_secs"
            );
        },
    );
}

#[test]
fn test_hardware_env_vars() {
    with_env_var("MARINER_HARDWARE__ENCODING__ENABLED", "false", || {
        let config = Config::load(None).expect("load should succeed");
        assert!(
            !config.hardware.encoding.enabled,
            "MARINER_HARDWARE__ENCODING__ENABLED should disable hardware encoding"
        );
    });

    with_env_var("MARINER_HARDWARE__ENCODING__DEVICE", "vaapi:1", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(
            config.hardware.encoding.device, "vaapi:1",
            "MARINER_HARDWARE__ENCODING__DEVICE should set hardware.encoding.device"
        );
    });

    with_env_var("MARINER_HARDWARE__DECODING__ENABLED", "false", || {
        let config = Config::load(None).expect("load should succeed");
        assert!(
            !config.hardware.decoding.enabled,
            "MARINER_HARDWARE__DECODING__ENABLED should disable hardware decoding"
        );
    });

    with_env_var("MARINER_HARDWARE__DECODING__DEVICE", "nvenc:0", || {
        let config = Config::load(None).expect("load should succeed");
        assert_eq!(
            config.hardware.decoding.device, "nvenc:0",
            "MARINER_HARDWARE__DECODING__DEVICE should set hardware.decoding.device"
        );
    });

    with_env_var("MARINER_HARDWARE__PROBE", "false", || {
        let config = Config::load(None).expect("load should succeed");
        assert!(
            !config.hardware.probe,
            "MARINER_HARDWARE__PROBE should disable the startup probe"
        );
    });
}

#[test]
fn test_provider_key_env_var_reaches_effective_defaults() {
    // Regression: a key applied to the empty default lists was dropped when
    // `effective()` substituted `builtin_defaults`, so TMDb was never built.
    with_env_var("MARINER_PROVIDERS__TMDB__KEY", "test-key", || {
        let config = Config::load(None).expect("load should succeed");
        for lt in [LibraryType::Movie, LibraryType::Tv] {
            let cfg = config.providers.effective(&lt);
            let tmdb = cfg
                .match_providers
                .iter()
                .find(|e| e.name == "tmdb")
                .expect("tmdb is in the builtin defaults for movie/tv");
            assert_eq!(
                tmdb.key.as_deref(),
                Some("test-key"),
                "MARINER_PROVIDERS__TMDB__KEY must reach the effective tmdb provider"
            );
        }
    });
}

#[test]
fn test_no_default_file_no_error() {
    with_clean_env(|| {
        let config = Config::load(None).expect("no config file should not be an error");
        assert_eq!(config.server.port, 7797);
        assert!(config.libraries.is_empty());
    });
}

#[test]
fn test_libraries_via_env_var() {
    with_env_var(
        "MARINER_LIBRARIES",
        "/media/movies;/media/tv;/media/music",
        || {
            let config = Config::load(None).expect("load should succeed");
            assert_eq!(
                config.libraries,
                vec![
                    PathBuf::from("/media/movies"),
                    PathBuf::from("/media/tv"),
                    PathBuf::from("/media/music"),
                ]
            );
        },
    );
}

#[test]
fn test_partial_config_file_keeps_defaults_for_missing_fields() {
    with_clean_env(|| {
        let dir = test_dir("partial_config_file_keeps_defaults");
        let toml = r#"[server]
port = 9000
"#;
        let path = write_config(&dir, "partial.toml", toml);

        let config = Config::load(Some(&path)).expect("partial config should load");
        assert_eq!(config.server.port, 9000);
        assert_eq!(
            config.server.bind_address,
            IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))
        );
        assert_eq!(config.log_level, LogLevel::Info);
    });
}

// Mirrors mariner.toml.example: catches field-placement mistakes (e.g. a
// top-level key nested in a section) that serde would silently ignore.
#[test]
fn test_example_toml_structure() {
    with_clean_env(|| {
        let dir = test_dir("example_toml_structure");
        // Top-level keys MUST precede the first [section] header.
        let toml = r#"libraries = ["/media/movies", "/media/tv"]
log_level = "info"

[server]
bind_address = "0.0.0.0"
port = 7797
name = "Home Server"
default_language = "fr"
tls_cert_path = "/etc/ssl/certs/mariner.pem"
tls_key_path = "/etc/ssl/private/mariner.key"
trusted_proxies = ["10.0.0.1", "172.16.0.1"]
public_url = "https://media.example.com"

[database]
path = "./data/mariner.db"
backups_dir = "./data/backups"
max_connections = 6
events_max_connections = 3
idle_timeout_seconds = 120
acquire_timeout_seconds = 8
command_timeout_seconds = 45

[logging]
format = "json"
file = "./data/mariner.log"

[telemetry]
enabled = true
otlp_endpoint = "http://collector.example.test:4318/v1/traces"
service_name = "mariner-test"
sample_ratio = 0.25

[downloads]
cache_dir = "./data/downloads"
ttl_seconds = 86400
max_concurrent = 2
max_in_flight_per_user = 6
threads = 3
max_bytes_per_user = 26843545600
min_free_bytes = 1073741824
max_cache_bytes = 53687091200

[subtitles]
cache_dir = "./data/subtitles"
pre_extract = false

[subtitles.download]
languages = ["en", "fr"]

[subtitles.download.opensubtitles]
enabled = true
api_key = "test-key"
base_url = "https://api.example.test/v1"

[subtitles.download.subdl]
enabled = true
api_key = "subdl-key"

[subtitles.download.podnapisi]
enabled = true

[hls]
cache_dir = "./data/hls"
segment_ttl_seconds = 7200
pause_grace_seconds = 40
teardown_grace_seconds = 240
full_gpu_ladder = false
max_concurrent_sessions = 2
max_sessions_per_user = 1
audio_passthrough_codecs = ["ac3", "eac3"]
output_video_codec = "hevc"
hdr_output_video_codec = "av1"
lookahead_limit_seconds = 90
max_session_bytes = 500000000
max_cache_bytes = 2000000000
seek_back_grace_seconds = 120

[remux]
cache_dir = "./data/remux"
max_concurrent = 3
ttl_seconds = 1209600

[streaming]
acquire_timeout_seconds = 25
startup_timeout_seconds = 20
producer_stall_timeout_seconds = 420
playback_grant_renewal_seconds = 180
direct_transcode_max_concurrent = 4
tonemap_enabled = false

[trickplay]
cache_dir = "./data/trickplay"
interval_seconds = 10
thumb_width = 320
thumb_height = 180
tile_columns = 10
jpeg_quality = 5
max_concurrent = 4
ffmpeg_threads = 2
filter_threads = 2
enabled = false
hwaccel_time_budget_secs = 45
hwaccel_recovery_grace_secs = 900

[markers]
enabled = false
auto_detect = false
max_concurrent = 3
intro_scan_window_seconds = 240
credits_scan_window_seconds = 200
intro_window_fraction = 0.4
credits_window_fraction = 0.35
min_episodes_for_detection = 4
consensus_ratio = 0.7
fingerprint_tolerance = 9
min_season_coverage = 0.6
max_analysis_attempts = 3
analysis_backoff_base_seconds = 1800
auto_detect_structural = false
structural_min_run_seconds = 30
structural_end_anchor_seconds = 90
structural_scan_fps = 0.5
structural_use_silence_hint = true
blackdetect_pic_th = 0.8
blackdetect_refine_pic_th = 0.85
blackdetect_pix_th = 0.15

[images]
cache_dir = "./data/images"
enabled = true
max_concurrent_downloads = 6
max_cache_mb = 4096
prefetch = false

[hardware]
probe = false

[hardware.encoding]
enabled = true
device = "vaapi:2"

[hardware.decoding]
enabled = false
device = "none"

[auth]
session_expiry_hours = 168

[scheduler]
max_concurrent_jobs = 3

[jobs]
max_concurrent = 6

[activity_feed]
retention_days = 30
max_rows = 10000

[oidc]
issuer_url = "https://accounts.google.com"
client_id = "test-client-id"
client_secret = "test-secret"
redirect_uri = "http://localhost:7797/api/v1/auth/oidc/callback"
auto_provision = true

[enrichment]
max_concurrent = 3
per_item_timeout_seconds = 90
probe_max_concurrent = 4
probe_timeout_seconds = 15
probe_enabled = false
metadata_language = "fr-FR"

[metadata_refresh]
enabled = true
tmdb_max_age_days = 120
tvdb_max_age_days = 30
tvmaze_max_age_days = 14
batch_size = 50

[providers.tvmaze]
enabled = true

[providers.movie]
match_providers = [{ name = "tmdb", key = "tmdb-key-123" }, { name = "tvdb" }]
field_enrichers = [{ name = "wikipedia" }]

[providers.tv]
match_providers = [{ name = "tvdb", key = "tvdb-key-456" }, { name = "tmdb" }]
field_enrichers = [{ name = "wikipedia" }]

[providers.music]
match_providers = [{ name = "musicbrainz" }, { name = "itunes" }]
field_enrichers = [{ name = "wikipedia" }]
"#;
        let path = write_config(&dir, "example.toml", toml);

        let config =
            Config::load(Some(&path)).expect("example TOML should deserialize without errors");

        assert_eq!(
            config.libraries,
            vec![PathBuf::from("/media/movies"), PathBuf::from("/media/tv"),],
            "libraries should come from the top-level key"
        );
        assert_eq!(
            config.log_level,
            LogLevel::Info,
            "log_level should come from the top-level key"
        );

        assert_eq!(
            config.server.bind_address,
            IpAddr::V4(Ipv4Addr::new(0, 0, 0, 0))
        );
        assert_eq!(config.server.port, 7797);
        assert_eq!(
            config.server.name, "Home Server",
            "server.name should come from the [server] section"
        );
        assert_eq!(
            config.server.default_language, "fr",
            "server.default_language should come from the [server] section"
        );

        assert_eq!(
            config.server.tls_cert_path.as_deref(),
            Some(Path::new("/etc/ssl/certs/mariner.pem")),
            "tls_cert_path should come from the [server] section"
        );
        assert_eq!(
            config.server.tls_key_path.as_deref(),
            Some(Path::new("/etc/ssl/private/mariner.key")),
            "tls_key_path should come from the [server] section"
        );
        assert_eq!(
            config.server.trusted_proxies,
            vec![
                IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)),
                IpAddr::V4(Ipv4Addr::new(172, 16, 0, 1)),
            ],
            "trusted_proxies should come from the [server] section"
        );
        assert_eq!(
            config.server.public_url.as_deref(),
            Some("https://media.example.com"),
            "public_url should come from the [server] section"
        );

        assert_eq!(config.database.path, PathBuf::from("./data/mariner.db"));
        assert_eq!(
            config.database.backups_dir,
            PathBuf::from("./data/backups"),
            "database.backups_dir should come from the [database] section"
        );
        assert_eq!(
            config.database.max_connections, 6,
            "database.max_connections should come from the [database] section"
        );
        assert_eq!(
            config.database.events_max_connections, 3,
            "database.events_max_connections should come from the [database] section"
        );
        assert_eq!(
            config.database.idle_timeout_seconds, 120,
            "database.idle_timeout_seconds should come from the [database] section"
        );
        assert_eq!(
            config.database.acquire_timeout_seconds, 8,
            "database.acquire_timeout_seconds should come from the [database] section"
        );
        assert_eq!(
            config.database.command_timeout_seconds, 45,
            "database.command_timeout_seconds should come from the [database] section"
        );

        assert_eq!(
            config.logging.format,
            LogFormat::Json,
            "logging.format should come from the [logging] section"
        );
        assert_eq!(
            config.logging.file.as_deref(),
            Some(Path::new("./data/mariner.log")),
            "logging.file should come from the [logging] section"
        );

        #[cfg(feature = "telemetry")]
        {
            assert!(
                config.telemetry.enabled,
                "telemetry.enabled should come from the [telemetry] section"
            );
            assert_eq!(
                config.telemetry.otlp_endpoint, "http://collector.example.test:4318/v1/traces",
                "telemetry.otlp_endpoint should come from the [telemetry] section"
            );
            assert_eq!(
                config.telemetry.service_name, "mariner-test",
                "telemetry.service_name should come from the [telemetry] section"
            );
            assert!(
                (config.telemetry.sample_ratio - 0.25).abs() < f64::EPSILON,
                "telemetry.sample_ratio should come from the [telemetry] section"
            );
        }

        assert_eq!(
            config.downloads.cache_dir,
            PathBuf::from("./data/downloads"),
            "downloads.cache_dir should come from the [downloads] section"
        );
        assert_eq!(
            config.downloads.ttl_seconds, 86400,
            "downloads.ttl_seconds should come from the [downloads] section"
        );
        assert_eq!(
            config.downloads.max_concurrent, 2,
            "downloads.max_concurrent should come from the [downloads] section"
        );
        assert_eq!(
            config.downloads.max_in_flight_per_user, 6,
            "downloads.max_in_flight_per_user should come from the [downloads] section"
        );
        assert_eq!(
            config.downloads.threads, 3,
            "downloads.threads should come from the [downloads] section"
        );
        assert_eq!(
            config.downloads.max_bytes_per_user, 26_843_545_600,
            "downloads.max_bytes_per_user should come from the [downloads] section"
        );
        assert_eq!(
            config.downloads.min_free_bytes, 1_073_741_824,
            "downloads.min_free_bytes should come from the [downloads] section"
        );
        assert_eq!(
            config.downloads.max_cache_bytes, 53_687_091_200,
            "downloads.max_cache_bytes should come from the [downloads] section"
        );

        assert_eq!(
            config.subtitles.cache_dir,
            PathBuf::from("./data/subtitles"),
            "subtitles.cache_dir should come from the [subtitles] section"
        );
        assert!(
            !config.subtitles.pre_extract,
            "subtitles.pre_extract should come from the [subtitles] section"
        );
        assert!(
            config.subtitles.download.opensubtitles.enabled,
            "subtitles.download.opensubtitles.enabled should come from the [subtitles.download.opensubtitles] section"
        );
        assert_eq!(config.subtitles.download.opensubtitles.api_key, "test-key");
        assert_eq!(config.subtitles.download.languages, vec!["en", "fr"]);
        assert_eq!(
            config.subtitles.download.opensubtitles.base_url.as_deref(),
            Some("https://api.example.test/v1"),
            "subtitles.download.opensubtitles.base_url should come from the section"
        );
        assert_eq!(config.subtitles.download.subdl.api_key, "subdl-key");
        assert!(config.subtitles.download.podnapisi.enabled);

        assert_eq!(
            config.hls.cache_dir,
            PathBuf::from("./data/hls"),
            "hls.cache_dir should come from the [hls] section"
        );
        assert_eq!(
            config.hls.segment_ttl_seconds, 7200,
            "hls.segment_ttl_seconds should come from the [hls] section"
        );
        assert_eq!(
            config.hls.pause_grace_seconds, 40,
            "hls.pause_grace_seconds should come from the [hls] section"
        );
        assert_eq!(
            config.hls.teardown_grace_seconds, 240,
            "hls.teardown_grace_seconds should come from the [hls] section"
        );
        assert!(
            !config.hls.full_gpu_ladder,
            "hls.full_gpu_ladder should come from the [hls] section"
        );
        assert_eq!(
            config.hls.max_concurrent_sessions, 2,
            "hls.max_concurrent_sessions should come from the [hls] section"
        );
        assert_eq!(
            config.hls.max_sessions_per_user, 1,
            "hls.max_sessions_per_user should come from the [hls] section"
        );
        assert_eq!(
            config.hls.audio_passthrough_codecs,
            vec!["ac3".to_owned(), "eac3".to_owned()],
            "hls.audio_passthrough_codecs should come from the [hls] section"
        );
        assert_eq!(
            config.hls.output_video_codec, "hevc",
            "hls.output_video_codec should come from the [hls] section"
        );
        assert_eq!(config.hls.hdr_output_video_codec, "av1");
        assert_eq!(config.hls.lookahead_limit_seconds, 90);
        assert_eq!(config.hls.max_session_bytes, 500_000_000);
        assert_eq!(config.hls.max_cache_bytes, 2_000_000_000);
        assert_eq!(config.hls.seek_back_grace_seconds, 120);

        assert_eq!(
            config.remux.cache_dir,
            PathBuf::from("./data/remux"),
            "remux.cache_dir should come from the [remux] section"
        );
        assert_eq!(
            config.remux.max_concurrent, 3,
            "remux.max_concurrent should come from the [remux] section"
        );
        assert_eq!(
            config.remux.ttl_seconds, 1_209_600,
            "remux.ttl_seconds should come from the [remux] section"
        );
        assert_eq!(config.streaming.acquire_timeout_seconds, 25);
        assert_eq!(config.streaming.startup_timeout_seconds, 20);
        assert_eq!(config.streaming.producer_stall_timeout_seconds, 420);
        assert_eq!(config.streaming.playback_grant_renewal_seconds, 180);
        assert_eq!(config.streaming.direct_transcode_max_concurrent, 4);
        assert!(!config.streaming.tonemap_enabled);

        assert_eq!(
            config.trickplay.cache_dir,
            PathBuf::from("./data/trickplay"),
            "trickplay.cache_dir should come from the [trickplay] section"
        );
        assert_eq!(
            config.trickplay.interval_seconds, 10,
            "trickplay.interval_seconds should come from the [trickplay] section"
        );
        assert_eq!(
            config.trickplay.thumb_width, 320,
            "trickplay.thumb_width should come from the [trickplay] section"
        );
        assert_eq!(
            config.trickplay.thumb_height, 180,
            "trickplay.thumb_height should come from the [trickplay] section"
        );
        assert_eq!(
            config.trickplay.tile_columns, 10,
            "trickplay.tile_columns should come from the [trickplay] section"
        );
        assert_eq!(
            config.trickplay.jpeg_quality, 5,
            "trickplay.jpeg_quality should come from the [trickplay] section"
        );
        assert_eq!(
            config.trickplay.max_concurrent, 4,
            "trickplay.max_concurrent should come from the [trickplay] section"
        );
        assert_eq!(
            config.trickplay.ffmpeg_threads, 2,
            "trickplay.ffmpeg_threads should come from the [trickplay] section"
        );
        assert_eq!(
            config.trickplay.filter_threads, 2,
            "trickplay.filter_threads should come from the [trickplay] section"
        );
        assert!(
            !config.trickplay.enabled,
            "trickplay.enabled should come from the [trickplay] section"
        );
        assert_eq!(
            config.trickplay.hwaccel_time_budget_secs, 45,
            "trickplay.hwaccel_time_budget_secs should come from the [trickplay] section"
        );
        assert_eq!(
            config.trickplay.hwaccel_recovery_grace_secs, 900,
            "trickplay.hwaccel_recovery_grace_secs should come from the [trickplay] section"
        );

        assert!(
            !config.markers.enabled,
            "markers.enabled should come from the [markers] section"
        );
        assert!(
            !config.markers.auto_detect,
            "markers.auto_detect should come from the [markers] section"
        );
        assert_eq!(
            config.markers.max_concurrent, 3,
            "markers.max_concurrent should come from the [markers] section"
        );
        assert_eq!(
            config.markers.intro_scan_window_seconds, 240,
            "markers.intro_scan_window_seconds should come from the [markers] section"
        );
        assert_eq!(
            config.markers.credits_scan_window_seconds, 200,
            "markers.credits_scan_window_seconds should come from the [markers] section"
        );
        assert_eq!(
            config.markers.intro_window_fraction, 0.4,
            "markers.intro_window_fraction should come from the [markers] section"
        );
        assert_eq!(
            config.markers.credits_window_fraction, 0.35,
            "markers.credits_window_fraction should come from the [markers] section"
        );
        assert_eq!(
            config.markers.min_episodes_for_detection, 4,
            "markers.min_episodes_for_detection should come from the [markers] section"
        );
        assert_eq!(
            config.markers.consensus_ratio, 0.7,
            "markers.consensus_ratio should come from the [markers] section"
        );
        assert_eq!(
            config.markers.min_season_coverage, 0.6,
            "markers.min_season_coverage should come from the [markers] section"
        );
        assert_eq!(
            config.markers.max_analysis_attempts, 3,
            "markers.max_analysis_attempts should come from the [markers] section"
        );
        assert_eq!(
            config.markers.analysis_backoff_base_seconds, 1800,
            "markers.analysis_backoff_base_seconds should come from the [markers] section"
        );

        assert_eq!(
            config.images.cache_dir,
            PathBuf::from("./data/images"),
            "images.cache_dir should come from the [images] section"
        );
        assert!(
            config.images.enabled,
            "images.enabled should come from the [images] section"
        );
        assert_eq!(
            config.images.max_concurrent_downloads, 6,
            "images.max_concurrent_downloads should come from the [images] section"
        );
        assert_eq!(
            config.images.max_cache_mb, 4096,
            "images.max_cache_mb should come from the [images] section"
        );
        assert!(
            !config.images.prefetch,
            "images.prefetch should come from the [images] section"
        );

        assert!(
            config.hardware.encoding.enabled,
            "hardware.encoding.enabled should come from the [hardware.encoding] section"
        );
        assert_eq!(
            config.hardware.encoding.device, "vaapi:2",
            "hardware.encoding.device should come from the [hardware.encoding] section"
        );
        assert!(
            !config.hardware.decoding.enabled,
            "hardware.decoding.enabled should come from the [hardware.decoding] section"
        );
        assert_eq!(
            config.hardware.decoding.device, "none",
            "hardware.decoding.device should come from the [hardware.decoding] section"
        );
        assert!(
            !config.hardware.probe,
            "hardware.probe should come from the [hardware] section"
        );

        assert_eq!(
            config.auth.session_expiry_hours, 168,
            "auth.session_expiry_hours should come from the [auth] section"
        );

        assert_eq!(
            config.scheduler.max_concurrent_jobs, 3,
            "scheduler.max_concurrent_jobs should come from the [scheduler] section"
        );

        assert_eq!(
            config.jobs.max_concurrent, 6,
            "jobs.max_concurrent should come from the [jobs] section"
        );

        assert_eq!(
            config.activity_feed.retention_days, 30,
            "activity_feed.retention_days should come from the [activity_feed] section"
        );
        assert_eq!(
            config.activity_feed.max_rows, 10_000,
            "activity_feed.max_rows should come from the [activity_feed] section"
        );

        assert_eq!(
            config.oidc.issuer_url.as_deref(),
            Some("https://accounts.google.com"),
            "oidc.issuer_url should come from the [oidc] section"
        );
        assert_eq!(
            config.oidc.client_id.as_deref(),
            Some("test-client-id"),
            "oidc.client_id should come from the [oidc] section"
        );
        assert!(
            config.oidc.auto_provision,
            "oidc.auto_provision should default to true"
        );

        assert_eq!(
            config.enrichment.max_concurrent, 3,
            "enrichment.max_concurrent should come from the [enrichment] section"
        );
        assert_eq!(
            config.enrichment.per_item_timeout_seconds, 90,
            "enrichment.per_item_timeout_seconds should come from the [enrichment] section"
        );
        assert_eq!(
            config.enrichment.probe_max_concurrent, 4,
            "enrichment.probe_max_concurrent should come from the [enrichment] section"
        );
        assert_eq!(
            config.enrichment.probe_timeout_seconds, 15,
            "enrichment.probe_timeout_seconds should come from the [enrichment] section"
        );
        assert!(
            !config.enrichment.probe_enabled,
            "enrichment.probe_enabled should come from the [enrichment] section"
        );
        assert_eq!(
            config.enrichment.metadata_language, "fr-FR",
            "enrichment.metadata_language should come from the [enrichment] section"
        );

        assert!(
            config.metadata_refresh.enabled,
            "metadata_refresh.enabled should come from the [metadata_refresh] section"
        );
        assert_eq!(
            config.metadata_refresh.tmdb_max_age_days, 120,
            "tmdb_max_age_days should come from the [metadata_refresh] section"
        );
        assert_eq!(
            config.metadata_refresh.tvdb_max_age_days, 30,
            "tvdb_max_age_days should come from the [metadata_refresh] section"
        );
        assert_eq!(
            config.metadata_refresh.tvmaze_max_age_days, 14,
            "tvmaze_max_age_days should come from the [metadata_refresh] section"
        );
        assert_eq!(
            config.metadata_refresh.batch_size, 50,
            "batch_size should come from the [metadata_refresh] section"
        );

        assert!(config.providers.tvmaze.enabled);
        let movie = config.providers.effective(&LibraryType::Movie);
        assert_eq!(movie.match_providers.len(), 2);
        assert_eq!(movie.match_providers[0].name, "tmdb");
        assert_eq!(
            movie.match_providers[0].key.as_deref(),
            Some("tmdb-key-123")
        );
        assert_eq!(movie.match_providers[1].name, "tvdb");
        assert!(movie.match_providers[1].key.is_none());
        assert_eq!(movie.field_enrichers.len(), 1);
        assert_eq!(movie.field_enrichers[0].name, "wikipedia");

        let tv = config.providers.effective(&LibraryType::Tv);
        assert_eq!(tv.match_providers.len(), 2);
        assert_eq!(tv.match_providers[0].name, "tvdb");
        assert_eq!(tv.match_providers[0].key.as_deref(), Some("tvdb-key-456"));
        assert_eq!(tv.match_providers[1].name, "tmdb");
        assert!(tv.match_providers[1].key.is_none());

        let music = config.providers.effective(&LibraryType::Music);
        assert_eq!(music.match_providers.len(), 2);
        assert_eq!(music.match_providers[0].name, "musicbrainz");
        assert_eq!(music.match_providers[1].name, "itunes");
    });
}

#[test]
fn example_toml_documents_providers_and_credentials() {
    let example = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../mariner.toml.example"
    ));
    let parsed: Config = toml::from_str(example).expect("mariner.toml.example parses");
    assert!(!parsed.providers.tvmaze.enabled);
    for needed in [
        "providers.tvmaze",
        "API Read Access Token",
        "v4 auth",
        "project-scoped API key",
        "subscriber PIN",
    ] {
        assert!(
            example.contains(needed),
            "mariner.toml.example must document `{needed}`"
        );
    }
}

#[test]
fn tvmaze_is_opt_in_and_always_last_in_tv_only() {
    let mut config = Config::default();
    let def = find_setting_def("providers.tvmaze.enabled").unwrap();
    assert_eq!(config.get_setting(def), false);
    let names = |cfg: &Config, lt| {
        cfg.providers
            .enabled_pipelines()
            .find(|(kind, _)| *kind == lt)
            .unwrap()
            .1
            .match_providers
            .into_iter()
            .map(|e| e.name)
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&config, LibraryType::Tv), ["tvdb", "tmdb"]);
    config.providers = toml::from_str(
        r#"
        [movie]
        match_providers = [{name="tvmaze"}, {name="tmdb"}]
        [tv]
        match_providers = [{name="tvmaze"}, {name="tmdb"}, {name="tvdb"}]
    "#,
    )
    .unwrap();
    config.set_setting(def, &serde_json::json!(true)).unwrap();
    assert_eq!(names(&config, LibraryType::Tv), ["tmdb", "tvdb", "tvmaze"]);
    assert_eq!(names(&config, LibraryType::Movie), ["tmdb"]);
    assert_eq!(
        names(&config, LibraryType::Music),
        ["musicbrainz", "itunes"]
    );
    config.providers.tv.match_providers[0].enabled = false;
    assert_eq!(names(&config, LibraryType::Tv), ["tmdb", "tvdb"]);
    config.providers.tv.match_providers[0].enabled = true;
    config.set_setting(def, &serde_json::json!(false)).unwrap();
    assert_eq!(names(&config, LibraryType::Tv), ["tmdb", "tvdb"]);
}

#[test]
fn enabling_tvmaze_clears_an_explicit_tv_disabled_entry() {
    let mut config = Config {
        providers: toml::from_str(
            r#"
            [tv]
            match_providers = [{name="tmdb"}, {name="tvmaze", enabled=false}]
            field_enrichers = []
        "#,
        )
        .unwrap(),
        ..Config::default()
    };
    config.providers.tvmaze.enabled = false;
    assert!(!config.providers.provider_enabled("tvmaze"));

    let def = find_setting_def("providers.tvmaze.enabled").unwrap();
    config.set_setting(def, &serde_json::json!(true)).unwrap();
    assert!(config.providers.provider_enabled("tvmaze"));
    let tv = config
        .providers
        .enabled_pipelines()
        .find(|(lt, _)| *lt == LibraryType::Tv)
        .unwrap()
        .1;
    assert_eq!(
        tv.match_providers
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["tmdb", "tvmaze"]
    );
    config.set_setting(def, &serde_json::json!(false)).unwrap();
    assert!(!config.providers.provider_enabled("tvmaze"));
}

#[test]
fn disabled_entries_are_skipped_per_library_and_only_active_keys_are_used() {
    let providers: ProvidersConfig = toml::from_str(
        r#"
        [movie]
        match_providers = [{name="tmdb", enabled=false, key="disabled"}, {name="tvdb", key=""}]
        field_enrichers = [{name="wikipedia", enabled=false}]
        [tv]
        match_providers = [{name="tmdb", key="active"}, {name="tvdb", enabled=true}]
        [music]
        match_providers = [{name="musicbrainz", enabled=false}, {name="itunes"}]
    "#,
    )
    .unwrap();
    let mut pipelines = providers.enabled_pipelines();
    let movie = pipelines.next().unwrap().1;
    assert!(movie.field_enrichers.is_empty());
    assert_eq!(movie.match_providers.len(), 1);
    assert_eq!(providers.enabled_key("tmdb").as_deref(), Some("active"));
    assert!(providers.enabled_key("tvdb").is_none());
    let music = pipelines.last().unwrap().1;
    assert_eq!(music.match_providers.len(), 1);
    assert_eq!(music.match_providers[0].name, "itunes");
}

#[test]
fn every_editable_setting_round_trips_get_and_set() {
    with_clean_env(|| {
        let mut config = Config::default();
        let samples: &[(&str, serde_json::Value)] = &[
            ("providers.tvmaze.enabled", serde_json::json!(true)),
            ("server.name", serde_json::json!("Rerun Box")),
            ("server.default_language", serde_json::json!("fr")),
            ("auth.session_expiry_hours", serde_json::json!(24)),
            ("log_level", serde_json::json!("debug")),
            ("logging.format", serde_json::json!("json")),
            ("activity_feed.retention_days", serde_json::json!(7)),
            ("activity_feed.max_rows", serde_json::json!(500)),
            ("downloads.ttl_seconds", serde_json::json!(0)),
            ("downloads.max_concurrent", serde_json::json!(2)),
            ("downloads.max_in_flight_per_user", serde_json::json!(6)),
            ("downloads.threads", serde_json::json!(4)),
            (
                "downloads.max_bytes_per_user",
                serde_json::json!(1_073_741_824),
            ),
            ("downloads.min_free_bytes", serde_json::json!(0)),
            (
                "downloads.max_cache_bytes",
                serde_json::json!(2_147_483_648u64),
            ),
            ("jobs.max_concurrent", serde_json::json!(3)),
            ("trickplay.enabled", serde_json::json!(false)),
            ("trickplay.jpeg_quality", serde_json::json!(10)),
            ("trickplay.max_concurrent", serde_json::json!(4)),
            ("trickplay.interval_seconds", serde_json::json!(20)),
            ("trickplay.thumb_width", serde_json::json!(640)),
            ("trickplay.thumb_height", serde_json::json!(360)),
            ("trickplay.tile_columns", serde_json::json!(12)),
            ("trickplay.ffmpeg_threads", serde_json::json!(4)),
            ("trickplay.filter_threads", serde_json::json!(2)),
            ("hardware.encoding.enabled", serde_json::json!(false)),
            ("hardware.encoding.device", serde_json::json!("vaapi:2")),
            ("hardware.decoding.enabled", serde_json::json!(false)),
            ("hardware.decoding.device", serde_json::json!("none")),
            ("hls.segment_ttl_seconds", serde_json::json!(7200)),
            ("hls.pause_grace_seconds", serde_json::json!(40)),
            ("hls.teardown_grace_seconds", serde_json::json!(240)),
            ("hls.lookahead_limit_seconds", serde_json::json!(120)),
            ("hls.max_session_bytes", serde_json::json!(1_048_576u64)),
            ("hls.max_cache_bytes", serde_json::json!(2_097_152u64)),
            ("hls.seek_back_grace_seconds", serde_json::json!(90)),
            ("hls.full_gpu_ladder", serde_json::json!(false)),
            ("hls.max_concurrent_sessions", serde_json::json!(3)),
            ("hls.max_sessions_per_user", serde_json::json!(2)),
            (
                "hls.audio_passthrough_codecs",
                serde_json::json!(["ac3", "dts"]),
            ),
            ("hls.output_video_codec", serde_json::json!("hevc")),
            ("hls.hdr_output_video_codec", serde_json::json!("av1")),
            ("remux.max_concurrent", serde_json::json!(4)),
            ("remux.ttl_seconds", serde_json::json!(86400)),
            ("streaming.acquire_timeout_seconds", serde_json::json!(20)),
            ("streaming.startup_timeout_seconds", serde_json::json!(15)),
            (
                "streaming.playback_grant_renewal_seconds",
                serde_json::json!(1800),
            ),
            (
                "streaming.producer_stall_timeout_seconds",
                serde_json::json!(600),
            ),
            (
                "streaming.direct_transcode_max_concurrent",
                serde_json::json!(3),
            ),
            ("streaming.tonemap_enabled", serde_json::json!(false)),
            ("oidc.auto_provision", serde_json::json!(false)),
            ("enrichment.metadata_language", serde_json::json!("de-DE")),
            ("enrichment.probe_enabled", serde_json::json!(false)),
            ("enrichment.max_concurrent", serde_json::json!(4)),
            ("enrichment.per_item_timeout_seconds", serde_json::json!(60)),
            ("enrichment.probe_max_concurrent", serde_json::json!(16)),
            ("enrichment.probe_timeout_seconds", serde_json::json!(10)),
        ];
        for (key, value) in samples {
            let def = find_setting_def(key).expect("registry contains key");
            config
                .set_setting(def, value)
                .unwrap_or_else(|e| panic!("set {key} failed: {e}"));
            assert_eq!(
                &config.get_setting(def),
                value,
                "get after set must round-trip {key}"
            );
        }
    });
}

#[test]
fn apply_db_overrides_skips_stale_keys_without_failing() {
    // Rows from a previous registry (e.g. the old `hardware.*` trio) are
    // unknown now and must be skipped with a warning, never crash startup.
    use mariner_db::models::app_setting::AppSetting;
    let overrides = vec![
        AppSetting {
            key: "hardware.enabled".into(),
            value: "true".into(),
            updated_at: 0,
        },
        AppSetting {
            key: "hardware.accel".into(),
            value: "\"vaapi\"".into(),
            updated_at: 0,
        },
        AppSetting {
            key: "server.name".into(),
            value: "\"New Box\"".into(),
            updated_at: 0,
        },
    ];
    let mut config = Config::default();
    config
        .apply_db_overrides(&overrides)
        .expect("stale keys must be skipped, valid keys still applied");
    assert_eq!(
        config.server.name, "New Box",
        "known key must still be applied alongside stale ones"
    );
    assert!(
        config.hardware.encoding.enabled && config.hardware.decoding.enabled,
        "stale rows must not mutate the unified hardware block"
    );
}

#[test]
fn registry_validates_ranges_and_types() {
    let bad: &[(&str, serde_json::Value)] = &[
        ("server.name", serde_json::json!("")),
        ("server.default_language", serde_json::json!("EN")),
        ("server.default_language", serde_json::json!("english")),
        ("auth.session_expiry_hours", serde_json::json!(0)),
        ("activity_feed.retention_days", serde_json::json!(0)),
        ("activity_feed.max_rows", serde_json::json!(10)),
        ("downloads.ttl_seconds", serde_json::json!(30)),
        ("trickplay.jpeg_quality", serde_json::json!(40)),
        ("trickplay.max_concurrent", serde_json::json!(0)),
        ("trickplay.interval_seconds", serde_json::json!(0)),
        ("trickplay.thumb_width", serde_json::json!(16)),
        ("trickplay.thumb_height", serde_json::json!(8)),
        ("trickplay.tile_columns", serde_json::json!(0)),
        ("hls.segment_ttl_seconds", serde_json::json!(10)),
        ("hls.pause_grace_seconds", serde_json::json!(0)),
        ("hls.teardown_grace_seconds", serde_json::json!(10)),
        ("hls.lookahead_limit_seconds", serde_json::json!(30)),
        ("hls.seek_back_grace_seconds", serde_json::json!(30)),
        ("hls.max_concurrent_sessions", serde_json::json!(0)),
        ("hls.max_sessions_per_user", serde_json::json!(0)),
        ("hls.audio_passthrough_codecs", serde_json::json!("ac3")),
        (
            "hls.audio_passthrough_codecs",
            serde_json::json!(["ac3", ""]),
        ),
        ("hls.output_video_codec", serde_json::json!("vp9")),
        ("hls.output_video_codec", serde_json::json!("")),
        ("hls.hdr_output_video_codec", serde_json::json!("vp9")),
        ("hls.hdr_output_video_codec", serde_json::json!("")),
        ("streaming.tonemap_enabled", serde_json::json!("yes")),
        ("remux.max_concurrent", serde_json::json!(0)),
        ("remux.ttl_seconds", serde_json::json!(30)),
        ("streaming.acquire_timeout_seconds", serde_json::json!(0)),
        ("streaming.startup_timeout_seconds", serde_json::json!(61)),
        (
            "streaming.playback_grant_renewal_seconds",
            serde_json::json!(59),
        ),
        (
            "streaming.playback_grant_renewal_seconds",
            serde_json::json!(1801),
        ),
        (
            "streaming.producer_stall_timeout_seconds",
            serde_json::json!(10),
        ),
        (
            "streaming.direct_transcode_max_concurrent",
            serde_json::json!(0),
        ),
        ("enrichment.max_concurrent", serde_json::json!(0)),
        ("enrichment.per_item_timeout_seconds", serde_json::json!(2)),
        ("enrichment.probe_max_concurrent", serde_json::json!(0)),
        ("enrichment.probe_timeout_seconds", serde_json::json!(0)),
        ("oidc.auto_provision", serde_json::json!("yes")),
        ("log_level", serde_json::json!("loud")),
        ("logging.format", serde_json::json!("yaml")),
        ("trickplay.enabled", serde_json::json!("yes")),
    ];
    for (key, value) in bad {
        let def = find_setting_def(key).expect("registry contains key");
        assert!(
            validate_setting(def, value).is_err(),
            "{key} with {value} must be rejected"
        );
    }
}

#[test]
fn provider_key_length_boundary_is_inclusive() {
    let def = find_setting_def("providers.tmdb.key").expect("provider key setting");
    let exact = "k".repeat(crate::config::MAX_PROVIDER_KEY_BYTES);
    validate_setting(def, &serde_json::json!(exact)).expect("4096-byte key is accepted");
    let overlong = "k".repeat(crate::config::MAX_PROVIDER_KEY_BYTES + 1);
    let error =
        validate_setting(def, &serde_json::json!(overlong)).expect_err("4097-byte key is rejected");
    assert!(
        error.to_string().contains("4096"),
        "error should name the limit, got: {error}"
    );
}

#[test]
fn test_tls_cert_without_key_is_error() {
    with_clean_env(|| {
        let dir = test_dir("tls_cert_without_key");
        let toml = r#"
[server]
tls_cert_path = "/etc/ssl/certs/mariner.pem"
"#;
        let path = write_config(&dir, "mariner.toml", toml);
        let result = Config::load(Some(&path));
        match &result {
            Err(ConfigError::InvalidConfig(msg)) => {
                assert!(
                    msg.contains("tls_key_path"),
                    "expected message about missing tls_key_path, got: {msg}"
                );
            }
            other => panic!("expected InvalidConfig, got {other:?}"),
        }
    });
}

#[test]
fn test_tls_key_without_cert_is_error() {
    with_clean_env(|| {
        let dir = test_dir("tls_key_without_cert");
        let toml = r#"
[server]
tls_key_path = "/etc/ssl/private/mariner.key"
"#;
        let path = write_config(&dir, "mariner.toml", toml);
        let result = Config::load(Some(&path));
        match &result {
            Err(ConfigError::InvalidConfig(msg)) => {
                assert!(
                    msg.contains("tls_cert_path"),
                    "expected message about missing tls_cert_path, got: {msg}"
                );
            }
            other => panic!("expected InvalidConfig, got {other:?}"),
        }
    });
}

#[test]
fn test_tls_both_set_is_valid() {
    with_clean_env(|| {
        let dir = test_dir("tls_both_set");
        let toml = r#"
[server]
tls_cert_path = "/etc/ssl/certs/mariner.pem"
tls_key_path = "/etc/ssl/private/mariner.key"
"#;
        let path = write_config(&dir, "mariner.toml", toml);
        let config = Config::load(Some(&path)).expect("both TLS paths set should be valid");
        assert_eq!(
            config.server.tls_cert_path.as_deref(),
            Some(Path::new("/etc/ssl/certs/mariner.pem"))
        );
        assert_eq!(
            config.server.tls_key_path.as_deref(),
            Some(Path::new("/etc/ssl/private/mariner.key"))
        );
    });
}

#[test]
fn test_trusted_proxies_env_var_parses_comma_separated_ips() {
    with_env_var(
        "MARINER_SERVER__TRUSTED_PROXIES",
        "10.0.0.1, 172.16.0.1 , 192.168.1.1",
        || {
            let config = Config::load(None).expect("valid config");
            assert_eq!(
                config.server.trusted_proxies,
                vec![
                    IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)),
                    IpAddr::V4(Ipv4Addr::new(172, 16, 0, 1)),
                    IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)),
                ],
            );
        },
    );
}

#[test]
fn test_trusted_proxies_env_var_empty_clears_list() {
    with_env_var("MARINER_SERVER__TRUSTED_PROXIES", "", || {
        let config = Config::load(None).expect("valid config");
        assert!(config.server.trusted_proxies.is_empty());
    });
}

#[test]
fn test_trusted_proxies_env_var_invalid_ip_is_error() {
    with_env_var(
        "MARINER_SERVER__TRUSTED_PROXIES",
        "10.0.0.1,not-an-ip",
        || {
            let result = Config::load(None);
            assert!(
                matches!(result, Err(ConfigError::InvalidEnvVar { .. })),
                "expected InvalidEnvVar, got {result:?}"
            );
        },
    );
}

#[test]
fn test_public_url_env_var() {
    with_env_var(
        "MARINER_SERVER__PUBLIC_URL",
        "https://media.example.com",
        || {
            let config = Config::load(None).expect("valid config");
            assert_eq!(
                config.server.public_url.as_deref(),
                Some("https://media.example.com"),
            );
        },
    );
}

#[test]
fn test_tls_env_vars_pair() {
    with_clean_env(|| {
        set_env_var("MARINER_SERVER__TLS_CERT_PATH", "/certs/fullchain.pem");
        set_env_var("MARINER_SERVER__TLS_KEY_PATH", "/certs/privkey.pem");
        let config = Config::load(None).expect("valid config");
        assert_eq!(
            config.server.tls_cert_path.as_deref(),
            Some(Path::new("/certs/fullchain.pem")),
        );
        assert_eq!(
            config.server.tls_key_path.as_deref(),
            Some(Path::new("/certs/privkey.pem")),
        );
    });
}

#[test]
fn test_server_defaults_no_tls() {
    with_clean_env(|| {
        let config = Config::default();
        assert!(config.server.tls_cert_path.is_none());
        assert!(config.server.tls_key_path.is_none());
        assert!(config.server.trusted_proxies.is_empty());
        assert!(config.server.public_url.is_none());
    });
}

#[test]
fn database_pool_defaults_are_small() {
    with_clean_env(|| {
        let config = Config::default();
        assert_eq!(
            config.database.max_connections, 4,
            "the read pool defaults to a four-connection budget"
        );
        assert_eq!(config.database.events_max_connections, 2);
        assert_eq!(config.database.idle_timeout_seconds, 90);
        assert_eq!(config.database.acquire_timeout_seconds, 5);
        assert_eq!(config.database.command_timeout_seconds, 30);
    });
}

#[test]
fn database_pool_settings_come_from_env() {
    with_clean_env(|| {
        set_env_var("MARINER_DATABASE__MAX_CONNECTIONS", "2");
        set_env_var("MARINER_DATABASE__EVENTS_MAX_CONNECTIONS", "1");
        set_env_var("MARINER_DATABASE__IDLE_TIMEOUT_SECONDS", "30");
        set_env_var("MARINER_DATABASE__ACQUIRE_TIMEOUT_SECONDS", "3");
        set_env_var("MARINER_DATABASE__COMMAND_TIMEOUT_SECONDS", "45");
        let config = Config::load(None).expect("valid config");
        assert_eq!(config.database.max_connections, 2);
        assert_eq!(config.database.events_max_connections, 1);
        assert_eq!(config.database.idle_timeout_seconds, 30);
        assert_eq!(config.database.acquire_timeout_seconds, 3);
        assert_eq!(config.database.command_timeout_seconds, 45);
    });
}

#[test]
fn database_pool_rejects_non_numeric_env() {
    with_clean_env(|| {
        set_env_var("MARINER_DATABASE__MAX_CONNECTIONS", "four");
        let err = Config::load(None).expect_err("non-numeric pool size must fail");
        assert!(
            err.to_string()
                .contains("MARINER_DATABASE__MAX_CONNECTIONS"),
            "error should name the offending env var: {err}"
        );
    });
}

#[test]
fn scheduler_defaults_to_two() {
    with_clean_env(|| {
        let config = Config::default();
        assert_eq!(config.scheduler.max_concurrent_jobs, 2);
    });
}

#[test]
fn jobs_config_defaults_to_eight() {
    with_clean_env(|| {
        let config = Config::default();
        assert_eq!(config.jobs.max_concurrent, 8);
    });
}

#[test]
fn scheduler_max_jobs_comes_from_env() {
    with_clean_env(|| {
        set_env_var("MARINER_SCHEDULER__MAX_CONCURRENT_JOBS", "4");
        let config = Config::load(None).expect("valid config");
        assert_eq!(config.scheduler.max_concurrent_jobs, 4);
    });
}

#[test]
fn scheduler_rejects_zero_env() {
    with_clean_env(|| {
        set_env_var("MARINER_SCHEDULER__MAX_CONCURRENT_JOBS", "0");
        let err = Config::load(None).expect_err("zero must fail");
        assert!(
            err.to_string()
                .contains("MARINER_SCHEDULER__MAX_CONCURRENT_JOBS"),
            "error should name the offending env var: {err}"
        );
    });
}

#[test]
fn metadata_refresh_defaults_and_tmdb_bound() {
    with_clean_env(|| {
        let config = Config::load(None).expect("defaults");
        assert!(config.metadata_refresh.enabled);
        assert_eq!(config.metadata_refresh.tmdb_max_age_days, 150);
        assert_eq!(config.metadata_refresh.tvdb_max_age_days, 0);
        assert_eq!(config.metadata_refresh.tvmaze_max_age_days, 0);
        assert_eq!(config.metadata_refresh.batch_size, 100);

        let dir = test_dir("metadata_refresh_tmdb_bound");
        let toml = "[metadata_refresh]\ntmdb_max_age_days = 181\n";
        let path = write_config(&dir, "bad.toml", toml);
        assert!(
            Config::load(Some(&path)).is_err(),
            "TMDb refresh age must stay within the six-month bound"
        );
    });
}

#[test]
fn metadata_refresh_env_overrides() {
    with_env_var("MARINER_METADATA_REFRESH__TMDB_MAX_AGE_DAYS", "90", || {
        let config = Config::load(None).expect("env override");
        assert_eq!(config.metadata_refresh.tmdb_max_age_days, 90);
    });
    with_env_var("MARINER_METADATA_REFRESH__ENABLED", "false", || {
        let config = Config::load(None).expect("env override");
        assert!(!config.metadata_refresh.enabled);
    });
    with_env_var("MARINER_METADATA_REFRESH__BATCH_SIZE", "25", || {
        let config = Config::load(None).expect("env override");
        assert_eq!(config.metadata_refresh.batch_size, 25);
    });
}
