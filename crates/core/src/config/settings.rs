use super::{ConfigError, LogFormat, LogLevel};

// ---------------------------------------------------------------------------
// Editable-setting registry (runtime config management)
// ---------------------------------------------------------------------------

/// The JSON value type an editable setting accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingKind {
    String,
    /// A list of strings — the admin panel renders it as a comma-separated
    /// text field; the env var and the JSON value are arrays/commas.
    StringList,
    /// A list of ISO 639-1 language codes. Values are normalized from codes or
    /// common names (e.g. "Arabic" → "ar") before storage.
    LanguageList,
    U64,
    U32,
    U8,
    Usize,
    /// An unsigned byte count. The admin UI edits these in GiB; the wire
    /// value stays bytes so services read one unit everywhere.
    Bytes,
    Bool,
    LogLevel,
    LogFormat,
    /// A write-only secret (API key). The settings API never echoes the
    /// stored value back — it reports only whether one is set.
    Secret,
}

impl SettingKind {
    /// Secret kinds are write-only: their value must never be published on an
    /// event or echoed back to a client. Single source of the redaction rule.
    pub fn is_secret(self) -> bool {
        matches!(self, SettingKind::Secret)
    }
}

/// Which settings-card an editable setting belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingSection {
    General,
    SignIn,
    Session,
    Logging,
    Downloads,
    Playback,
    Hardware,
    Streaming,
    Enrichment,
    Events,
    Providers,
    Subtitles,
    Queue,
}

/// One runtime-editable setting.
///
/// The registry is the single source of truth for what the admin panel can
/// edit — no serde round-trip of the whole `Config`, no silently-accepted
/// unknown keys. `key` is the dotted path used in the DB and the API.
#[derive(Debug, Clone, Copy)]
pub struct SettingDef {
    pub key: &'static str,
    pub kind: SettingKind,
    /// The env var that can also set this value — used for provenance
    /// (`source == Env`).
    pub env_var: Option<&'static str>,
    /// True = the change applies immediately; false = restart required.
    pub hot: bool,
    pub section: SettingSection,
}

/// Every setting the admin panel can read/write/reset.
///
/// Order matters — the UI renders cards in this order (grouped by
/// `SettingSection`) and entries in this order within each section.
pub static EDITABLE_SETTINGS: &[SettingDef] = &[
    SettingDef {
        key: "server.name",
        kind: SettingKind::String,
        env_var: Some("MARINER_SERVER__NAME"),
        hot: true,
        section: SettingSection::General,
    },
    SettingDef {
        key: "auth.session_expiry_hours",
        kind: SettingKind::U64,
        env_var: Some("MARINER_AUTH__SESSION_EXPIRY_HOURS"),
        hot: true, // new sessions only; existing sessions keep their expiry
        section: SettingSection::Session,
    },
    SettingDef {
        key: "log_level",
        kind: SettingKind::LogLevel,
        env_var: Some("MARINER_LOG_LEVEL"),
        hot: true, // applied instantly via the tracing reload hook
        section: SettingSection::Logging,
    },
    SettingDef {
        key: "logging.format",
        kind: SettingKind::LogFormat,
        env_var: Some("MARINER_LOGGING__FORMAT"),
        hot: false, // subscriber rebuild requires restart
        section: SettingSection::Logging,
    },
    SettingDef {
        key: "activity_feed.retention_days",
        kind: SettingKind::U32,
        env_var: Some("MARINER_ACTIVITY_FEED__RETENTION_DAYS"),
        hot: true, // next prune run
        section: SettingSection::Events,
    },
    SettingDef {
        key: "activity_feed.max_rows",
        kind: SettingKind::U32,
        env_var: Some("MARINER_ACTIVITY_FEED__MAX_ROWS"),
        hot: true, // next prune run
        section: SettingSection::Events,
    },
    SettingDef {
        key: "downloads.ttl_seconds",
        kind: SettingKind::U64,
        env_var: Some("MARINER_DOWNLOADS__TTL_SECONDS"),
        hot: true, // next cleanup tick; 0 disables the cleanup loop entirely
        section: SettingSection::Downloads,
    },
    SettingDef {
        key: "downloads.max_concurrent",
        kind: SettingKind::Usize,
        env_var: Some("MARINER_DOWNLOADS__MAX_CONCURRENT"),
        hot: false, // the kind's queue policy is declared once at boot
        section: SettingSection::Downloads,
    },
    SettingDef {
        key: "downloads.max_in_flight_per_user",
        kind: SettingKind::Usize,
        env_var: Some("MARINER_DOWNLOADS__MAX_IN_FLIGHT_PER_USER"),
        hot: false, // admission limits are built at startup
        section: SettingSection::Downloads,
    },
    SettingDef {
        key: "downloads.threads",
        kind: SettingKind::U32,
        env_var: Some("MARINER_DOWNLOADS__THREADS"),
        hot: false, // read from the service's construction-time limits
        section: SettingSection::Downloads,
    },
    SettingDef {
        key: "downloads.max_bytes_per_user",
        kind: SettingKind::Bytes,
        env_var: Some("MARINER_DOWNLOADS__MAX_BYTES_PER_USER"),
        hot: false, // admission limits are built at startup
        section: SettingSection::Downloads,
    },
    SettingDef {
        key: "downloads.min_free_bytes",
        kind: SettingKind::Bytes,
        env_var: Some("MARINER_DOWNLOADS__MIN_FREE_BYTES"),
        hot: false,
        section: SettingSection::Downloads,
    },
    SettingDef {
        key: "downloads.max_cache_bytes",
        kind: SettingKind::Bytes,
        env_var: Some("MARINER_DOWNLOADS__MAX_CACHE_BYTES"),
        hot: false,
        section: SettingSection::Downloads,
    },
    SettingDef {
        key: "jobs.max_concurrent",
        kind: SettingKind::Usize,
        env_var: Some("MARINER_JOBS__MAX_CONCURRENT"),
        hot: false, // queue capacity is built at startup
        section: SettingSection::Queue,
    },
    SettingDef {
        key: "images.enabled",
        kind: SettingKind::Bool,
        env_var: Some("MARINER_IMAGES__ENABLED"),
        hot: true, // read per image request; false restores hotlinked origin URLs
        section: SettingSection::Downloads,
    },
    SettingDef {
        key: "images.prefetch",
        kind: SettingKind::Bool,
        env_var: Some("MARINER_IMAGES__PREFETCH"),
        hot: false, // prefetch hook wired at enrichment-worker startup
        section: SettingSection::Downloads,
    },
    SettingDef {
        key: "images.max_concurrent_downloads",
        kind: SettingKind::Usize,
        env_var: Some("MARINER_IMAGES__MAX_CONCURRENT_DOWNLOADS"),
        hot: false, // fetch semaphore sized at startup
        section: SettingSection::Downloads,
    },
    SettingDef {
        key: "images.max_cache_mb",
        kind: SettingKind::U64,
        env_var: Some("MARINER_IMAGES__MAX_CACHE_MB"),
        hot: true, // read per maintenance sweep; 0 disables size eviction
        section: SettingSection::Downloads,
    },
    SettingDef {
        key: "trickplay.enabled",
        kind: SettingKind::Bool,
        env_var: Some("MARINER_TRICKPLAY__ENABLED"),
        hot: true, // next enqueue (both batch + on-demand)
        section: SettingSection::Playback,
    },
    SettingDef {
        key: "trickplay.jpeg_quality",
        kind: SettingKind::U8,
        env_var: Some("MARINER_TRICKPLAY__JPEG_QUALITY"),
        hot: true, // next generation job
        section: SettingSection::Playback,
    },
    SettingDef {
        key: "trickplay.max_concurrent",
        kind: SettingKind::Usize,
        env_var: Some("MARINER_TRICKPLAY__MAX_CONCURRENT"),
        hot: false, // pool size fixed at spawn
        section: SettingSection::Playback,
    },
    SettingDef {
        key: "markers.enabled",
        kind: SettingKind::Bool,
        env_var: Some("MARINER_MARKERS__ENABLED"),
        hot: false, // service constructed at startup
        section: SettingSection::Playback,
    },
    SettingDef {
        key: "markers.auto_detect",
        kind: SettingKind::Bool,
        env_var: Some("MARINER_MARKERS__AUTO_DETECT"),
        hot: false, // analysis service constructed at startup
        section: SettingSection::Playback,
    },
    SettingDef {
        key: "markers.max_concurrent",
        kind: SettingKind::Usize,
        env_var: Some("MARINER_MARKERS__MAX_CONCURRENT"),
        hot: false, // pool size fixed at spawn
        section: SettingSection::Playback,
    },
    SettingDef {
        key: "markers.auto_detect_structural",
        kind: SettingKind::Bool,
        env_var: Some("MARINER_MARKERS__AUTO_DETECT_STRUCTURAL"),
        hot: false, // read per analysis pass at the worker
        section: SettingSection::Playback,
    },
    SettingDef {
        key: "enrichment.metadata_language",
        kind: SettingKind::String,
        env_var: Some("MARINER_ENRICHMENT__METADATA_LANGUAGE"),
        hot: false, // providers constructed at startup
        section: SettingSection::Playback,
    },
    SettingDef {
        key: "enrichment.probe_enabled",
        kind: SettingKind::Bool,
        env_var: Some("MARINER_ENRICHMENT__PROBE_ENABLED"),
        hot: false, // probe pool spawned conditionally
        section: SettingSection::Enrichment,
    },
    SettingDef {
        key: "enrichment.max_concurrent",
        kind: SettingKind::Usize,
        env_var: Some("MARINER_ENRICHMENT__MAX_CONCURRENT"),
        hot: false, // enrichment worker pool sized at startup
        section: SettingSection::Enrichment,
    },
    SettingDef {
        key: "enrichment.per_item_timeout_seconds",
        kind: SettingKind::U64,
        env_var: Some("MARINER_ENRICHMENT__PER_ITEM_TIMEOUT_SECONDS"),
        hot: false, // enrichment loop built at startup
        section: SettingSection::Enrichment,
    },
    SettingDef {
        key: "enrichment.probe_max_concurrent",
        kind: SettingKind::Usize,
        env_var: Some("MARINER_ENRICHMENT__PROBE_MAX_CONCURRENT"),
        hot: false, // probe pool spawned conditionally
        section: SettingSection::Enrichment,
    },
    SettingDef {
        key: "enrichment.probe_timeout_seconds",
        kind: SettingKind::U64,
        env_var: Some("MARINER_ENRICHMENT__PROBE_TIMEOUT_SECONDS"),
        hot: false, // probe runner built at startup
        section: SettingSection::Enrichment,
    },
    SettingDef {
        key: "trickplay.interval_seconds",
        kind: SettingKind::U32,
        env_var: Some("MARINER_TRICKPLAY__INTERVAL_SECONDS"),
        hot: true, // read per generation job
        section: SettingSection::Playback,
    },
    SettingDef {
        key: "trickplay.thumb_width",
        kind: SettingKind::U32,
        env_var: Some("MARINER_TRICKPLAY__THUMB_WIDTH"),
        hot: true, // read per generation job
        section: SettingSection::Playback,
    },
    SettingDef {
        key: "trickplay.thumb_height",
        kind: SettingKind::U32,
        env_var: Some("MARINER_TRICKPLAY__THUMB_HEIGHT"),
        hot: true, // read per generation job
        section: SettingSection::Playback,
    },
    SettingDef {
        key: "trickplay.tile_columns",
        kind: SettingKind::U32,
        env_var: Some("MARINER_TRICKPLAY__TILE_COLUMNS"),
        hot: true, // read per generation job
        section: SettingSection::Playback,
    },
    SettingDef {
        key: "trickplay.ffmpeg_threads",
        kind: SettingKind::U32,
        env_var: Some("MARINER_TRICKPLAY__FFMPEG_THREADS"),
        hot: true, // read per generation job
        section: SettingSection::Playback,
    },
    SettingDef {
        key: "trickplay.filter_threads",
        kind: SettingKind::U32,
        env_var: Some("MARINER_TRICKPLAY__FILTER_THREADS"),
        hot: true, // read per generation job
        section: SettingSection::Playback,
    },
    SettingDef {
        key: "trickplay.hwaccel_time_budget_secs",
        kind: SettingKind::U64,
        env_var: Some("MARINER_TRICKPLAY__HWACCEL_TIME_BUDGET_SECS"),
        hot: false, // runner resolver built at startup; 0 disables the slowness guard
        section: SettingSection::Playback,
    },
    SettingDef {
        key: "trickplay.hwaccel_recovery_grace_secs",
        kind: SettingKind::U64,
        env_var: Some("MARINER_TRICKPLAY__HWACCEL_RECOVERY_GRACE_SECS"),
        hot: false, // runner resolved at startup; 0 disables auto-heal
        section: SettingSection::Playback,
    },
    SettingDef {
        key: "hardware.encoding.enabled",
        kind: SettingKind::Bool,
        env_var: Some("MARINER_HARDWARE__ENCODING__ENABLED"),
        hot: false, // HLS/transcode services resolved at startup
        section: SettingSection::Hardware,
    },
    SettingDef {
        key: "hardware.encoding.device",
        kind: SettingKind::String,
        env_var: Some("MARINER_HARDWARE__ENCODING__DEVICE"),
        hot: false, // accel mechanism resolved/probed at startup
        section: SettingSection::Hardware,
    },
    SettingDef {
        key: "hardware.decoding.enabled",
        kind: SettingKind::Bool,
        env_var: Some("MARINER_HARDWARE__DECODING__ENABLED"),
        hot: false, // trickplay runner resolved at startup
        section: SettingSection::Hardware,
    },
    SettingDef {
        key: "hardware.decoding.device",
        kind: SettingKind::String,
        env_var: Some("MARINER_HARDWARE__DECODING__DEVICE"),
        hot: false, // trickplay runner resolved at startup
        section: SettingSection::Hardware,
    },
    SettingDef {
        key: "hls.segment_ttl_seconds",
        kind: SettingKind::U64,
        env_var: Some("MARINER_HLS__SEGMENT_TTL_SECONDS"),
        hot: false, // HLS service built at startup
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "hls.pause_grace_seconds",
        kind: SettingKind::U64,
        env_var: Some("MARINER_HLS__PAUSE_GRACE_SECONDS"),
        hot: false, // HLS service built at startup
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "hls.teardown_grace_seconds",
        kind: SettingKind::U64,
        env_var: Some("MARINER_HLS__TEARDOWN_GRACE_SECONDS"),
        hot: false, // HLS service built at startup
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "hls.full_gpu_ladder",
        kind: SettingKind::Bool,
        env_var: Some("MARINER_HLS__FULL_GPU_LADDER"),
        hot: false, // HLS service built at startup
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "hls.audio_passthrough_codecs",
        kind: SettingKind::StringList,
        env_var: Some("MARINER_HLS__AUDIO_PASSTHROUGH_CODECS"),
        hot: false, // HLS service built at startup
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "hls.output_video_codec",
        kind: SettingKind::String,
        env_var: Some("MARINER_HLS__OUTPUT_VIDEO_CODEC"),
        hot: false, // HLS service built at startup
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "hls.max_concurrent_sessions",
        kind: SettingKind::U32,
        env_var: Some("MARINER_HLS__MAX_CONCURRENT_SESSIONS"),
        hot: false, // HLS service (and its semaphore) built at startup
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "hls.max_sessions_per_user",
        kind: SettingKind::U32,
        env_var: Some("MARINER_HLS__MAX_SESSIONS_PER_USER"),
        hot: false, // HLS service (and its semaphore) built at startup
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "remux.max_concurrent",
        kind: SettingKind::Usize,
        env_var: Some("MARINER_REMUX__MAX_CONCURRENT"),
        hot: false, // remux service (and its semaphore) built at startup
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "remux.ttl_seconds",
        kind: SettingKind::U64,
        env_var: Some("MARINER_REMUX__TTL_SECONDS"),
        hot: false, // remux cleanup cadence built at startup
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "oidc.auto_provision",
        kind: SettingKind::Bool,
        env_var: Some("MARINER_OIDC__AUTO_PROVISION"),
        hot: false, // OIDC service built at startup
        section: SettingSection::SignIn,
    },
    SettingDef {
        key: "providers.tmdb.enabled",
        kind: SettingKind::Bool,
        env_var: None,
        hot: false, // providers constructed at startup
        section: SettingSection::Providers,
    },
    SettingDef {
        key: "providers.tmdb.key",
        kind: SettingKind::Secret,
        env_var: Some("MARINER_PROVIDERS__TMDB__KEY"),
        hot: false, // providers constructed at startup
        section: SettingSection::Providers,
    },
    SettingDef {
        key: "providers.tvdb.enabled",
        kind: SettingKind::Bool,
        env_var: None,
        hot: false, // providers constructed at startup
        section: SettingSection::Providers,
    },
    SettingDef {
        key: "providers.tvdb.key",
        kind: SettingKind::Secret,
        env_var: Some("MARINER_PROVIDERS__TVDB__KEY"),
        hot: false, // providers constructed at startup
        section: SettingSection::Providers,
    },
    SettingDef {
        key: "subtitles.pre_extract",
        kind: SettingKind::Bool,
        env_var: Some("MARINER_SUBTITLES__PRE_EXTRACT"),
        hot: false, // subtitle service built at startup
        section: SettingSection::Subtitles,
    },
    SettingDef {
        key: "subtitles.opensubtitles.enabled",
        kind: SettingKind::Bool,
        env_var: Some("MARINER_SUBTITLES__DOWNLOAD__ENABLED"),
        hot: false, // provider gateway built at startup
        section: SettingSection::Subtitles,
    },
    SettingDef {
        key: "subtitles.opensubtitles.api_key",
        kind: SettingKind::Secret,
        env_var: Some("MARINER_SUBTITLES__DOWNLOAD__API_KEY"),
        hot: false, // provider gateway built at startup
        section: SettingSection::Subtitles,
    },
    SettingDef {
        key: "subtitles.subdl.enabled",
        kind: SettingKind::Bool,
        env_var: Some("MARINER_SUBTITLES__DOWNLOAD__SUBDL__ENABLED"),
        hot: false, // provider gateway built at startup
        section: SettingSection::Subtitles,
    },
    SettingDef {
        key: "subtitles.subdl.api_key",
        kind: SettingKind::Secret,
        env_var: Some("MARINER_SUBTITLES__DOWNLOAD__SUBDL__API_KEY"),
        hot: false, // provider gateway built at startup
        section: SettingSection::Subtitles,
    },
    SettingDef {
        key: "subtitles.download.languages",
        kind: SettingKind::LanguageList,
        env_var: Some("MARINER_SUBTITLES__DOWNLOAD__LANGUAGES"),
        hot: false, // read when the download flow builds its query
        section: SettingSection::Subtitles,
    },
];

/// Validate a raw JSON value against a setting definition — type + range.
///
/// This is the single validation site: `ConfigStore::set` and the settings
/// route both trust values that pass here.
pub fn validate_setting(def: &SettingDef, value: &serde_json::Value) -> Result<(), ConfigError> {
    let err = |detail: &str| ConfigError::InvalidConfig(format!("{}: {detail}", def.key));
    match def.kind {
        SettingKind::String => {
            let s = value.as_str().ok_or_else(|| err("expected a string"))?;
            if s.trim().is_empty() {
                return Err(err("must not be empty"));
            }
            if is_hardware_device_key(def.key) && !valid_device_id(s) {
                return Err(err(
                    "must be \"none\" or \"<mechanism>:<index>\" (e.g. \"nvenc:0\", \"vaapi:1\")",
                ));
            }
            if is_output_codec_key(def.key)
                && mariner_media::hardware::OutputCodec::parse(s).is_none()
            {
                return Err(err("must be one of: h264, hevc, av1"));
            }
            Ok(())
        }
        SettingKind::StringList => {
            let items = value
                .as_array()
                .ok_or_else(|| err("expected a list of strings"))?;
            for item in items {
                let s = item
                    .as_str()
                    .ok_or_else(|| err("expected a list of strings"))?;
                if s.trim().is_empty() {
                    return Err(err("list entries must not be empty"));
                }
            }
            Ok(())
        }
        SettingKind::LanguageList => {
            let items = value
                .as_array()
                .ok_or_else(|| err("expected a list of language codes"))?;
            for item in items {
                let s = item
                    .as_str()
                    .ok_or_else(|| err("expected a list of language codes"))?;
                if mariner_types::subtitle::normalize_language(s).is_none() {
                    return Err(err(
                        "unknown language — use an ISO 639 code (e.g. \"ar\") or a common name",
                    ));
                }
            }
            Ok(())
        }
        SettingKind::Bool => value
            .as_bool()
            .map(|_| ())
            .ok_or_else(|| err("expected true or false")),
        SettingKind::LogLevel => value
            .as_str()
            .and_then(|s| s.parse::<LogLevel>().ok())
            .map(|_| ())
            .ok_or_else(|| err("expected one of: trace, debug, info, warn, error")),
        SettingKind::LogFormat => value
            .as_str()
            .and_then(|s| s.parse::<LogFormat>().ok())
            .map(|_| ())
            .ok_or_else(|| err("expected one of: text, json")),
        SettingKind::Secret => {
            // Any string; an empty string clears the secret (and disables the
            // feature that needs it). Reject whitespace-only to avoid a key
            // that looks set but can never authenticate.
            let s = value.as_str().ok_or_else(|| err("expected a string"))?;
            if !s.is_empty() && s.chars().all(char::is_whitespace) {
                return Err(err("must not be only whitespace"));
            }
            Ok(())
        }
        SettingKind::Bytes
        | SettingKind::U64
        | SettingKind::U32
        | SettingKind::U8
        | SettingKind::Usize => {
            let n = value.as_u64().ok_or_else(|| err("expected an integer"))?;
            let (min, max): (u64, u64) = match def.key {
                "auth.session_expiry_hours" => (1, u64::MAX),
                "activity_feed.retention_days" => (1, 365),
                "activity_feed.max_rows" => (100, 1_000_000),
                "downloads.ttl_seconds" => (0, u64::MAX),
                "downloads.max_concurrent" => (1, 16),
                "downloads.max_in_flight_per_user" => (0, 32),
                "downloads.threads" => (0, 64),
                "downloads.max_bytes_per_user" => (0, u64::MAX),
                "downloads.min_free_bytes" => (0, u64::MAX),
                "downloads.max_cache_bytes" => (0, u64::MAX),
                "jobs.max_concurrent" => (1, 16),
                "trickplay.jpeg_quality" => (2, 31),
                "trickplay.max_concurrent" => (1, 16),
                "trickplay.interval_seconds" => (1, 3600),
                "trickplay.thumb_width" => (80, 1920),
                "trickplay.thumb_height" => (45, 1080),
                "trickplay.tile_columns" => (1, 20),
                "trickplay.ffmpeg_threads" => (0, 64),
                "trickplay.filter_threads" => (0, 64),
                "hls.segment_ttl_seconds" => (60, u64::MAX),
                "hls.pause_grace_seconds" => (1, 300),
                "hls.teardown_grace_seconds" => (30, 3600),
                "hls.max_concurrent_sessions" => (1, 64),
                "hls.max_sessions_per_user" => (1, 64),
                "remux.max_concurrent" => (1, 64),
                "remux.ttl_seconds" => (60, u64::MAX),
                "enrichment.max_concurrent" => (1, 64),
                "enrichment.per_item_timeout_seconds" => (5, 3600),
                "enrichment.probe_max_concurrent" => (1, 64),
                "enrichment.probe_timeout_seconds" => (1, 3600),
                "images.max_concurrent_downloads" => (1, 64),
                "images.max_cache_mb" => (0, u64::MAX),
                _ => (0, u64::MAX),
            };
            if n < min || n > max {
                return Err(err(&format!("must be between {min} and {max}")));
            }
            // 0 = cleanup disabled; any nonzero value must be at least a minute.
            if def.key == "downloads.ttl_seconds" && n != 0 && n < 60 {
                return Err(err("must be 0 (never) or at least 60 seconds"));
            }
            Ok(())
        }
    }
}

/// Whether a `hardware.*.device` string names a supported acceleration device:
/// `"none"` (auto-detect) or `"<mechanism>:<index>"` where the mechanism is
/// one of the active ones `hardware::Mechanism::from_config` accepts (so
/// validation and runtime parsing can never drift apart).
pub fn valid_device_id(value: &str) -> bool {
    if value.trim().is_empty() || value.eq_ignore_ascii_case("none") {
        return true;
    }
    match value.split_once(':') {
        Some((mech, index)) => {
            mariner_media::hardware::Mechanism::from_config(mech).is_some_and(|m| m.is_active())
                && index.parse::<u32>().is_ok()
        }
        None => false,
    }
}

/// The editable registry keys that hold a hardware device id (`hardware.encoding.device`
/// / `hardware.decoding.device`) — the ones validated by [`valid_device_id`].
pub fn is_hardware_device_key(key: &str) -> bool {
    matches!(key, "hardware.encoding.device" | "hardware.decoding.device")
}

/// Whether a registry key holds an HLS output video codec — its string value
/// must parse through [`mariner_media::hardware::OutputCodec`] (h264/hevc/av1).
pub fn is_output_codec_key(key: &str) -> bool {
    key == "hls.output_video_codec"
}

/// Look up an editable setting definition by its dotted key.
pub fn find_setting_def(key: &str) -> Option<&'static SettingDef> {
    EDITABLE_SETTINGS.iter().find(|d| d.key == key)
}
