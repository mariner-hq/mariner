use super::{ConfigError, LogFormat, LogLevel};

/// Upper bound for a provider credential accepted through settings or the
/// live-validation endpoint.
pub const MAX_PROVIDER_KEY_BYTES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingKind {
    String,
    /// A list of strings; the admin panel edits it as comma-separated text.
    StringList,
    /// ISO 639-1 codes, normalized from codes or common names before storage.
    LanguageList,
    U64,
    U32,
    U8,
    Usize,
    /// An unsigned byte count — the UI edits GiB, the wire value stays bytes.
    Bytes,
    Bool,
    LogLevel,
    LogFormat,
    /// A write-only secret; the API reports only whether one is set.
    Secret,
}

impl SettingKind {
    /// Single source of the redaction rule: secret values never leave the server.
    pub fn is_secret(self) -> bool {
        matches!(self, SettingKind::Secret)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingSection {
    General,
    Database,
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

/// One runtime-editable setting. The registry is the single source of truth for
/// what the admin panel can edit; `key` is the dotted path used in the DB and API.
#[derive(Debug, Clone, Copy)]
pub struct SettingDef {
    pub key: &'static str,
    pub kind: SettingKind,
    /// The env var that can also set this value; used for provenance.
    pub env_var: Option<&'static str>,
    /// True = the change applies immediately; false = restart required.
    pub hot: bool,
    pub section: SettingSection,
}

/// Every setting the admin panel can read/write/reset. Order matters — the UI
/// renders cards and their entries in this order.
pub static EDITABLE_SETTINGS: &[SettingDef] = &[
    SettingDef {
        key: "server.name",
        kind: SettingKind::String,
        env_var: Some("MARINER_SERVER__NAME"),
        hot: true,
        section: SettingSection::General,
    },
    SettingDef {
        key: "server.default_language",
        kind: SettingKind::String,
        env_var: Some("MARINER_SERVER__DEFAULT_LANGUAGE"),
        hot: true, // read by the locale boot script on the next page load
        section: SettingSection::General,
    },
    SettingDef {
        key: "database.max_connections",
        kind: SettingKind::U32,
        env_var: Some("MARINER_DATABASE__MAX_CONNECTIONS"),
        hot: false, // read pool is sized at boot
        section: SettingSection::Database,
    },
    SettingDef {
        key: "database.events_max_connections",
        kind: SettingKind::U32,
        env_var: Some("MARINER_DATABASE__EVENTS_MAX_CONNECTIONS"),
        hot: false, // events pool is sized at boot
        section: SettingSection::Database,
    },
    SettingDef {
        key: "database.idle_timeout_seconds",
        kind: SettingKind::U64,
        env_var: Some("MARINER_DATABASE__IDLE_TIMEOUT_SECONDS"),
        hot: false, // pool idle timeout is fixed when the pool is opened
        section: SettingSection::Database,
    },
    SettingDef {
        key: "database.acquire_timeout_seconds",
        kind: SettingKind::U64,
        env_var: Some("MARINER_DATABASE__ACQUIRE_TIMEOUT_SECONDS"),
        hot: false, // pool acquire timeout is fixed when the pool is opened
        section: SettingSection::Database,
    },
    SettingDef {
        key: "database.command_timeout_seconds",
        kind: SettingKind::U64,
        env_var: Some("MARINER_DATABASE__COMMAND_TIMEOUT_SECONDS"),
        hot: false, // writer deadline is fixed when the actor starts
        section: SettingSection::Database,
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
        hot: false, // admission semaphore is sized when the download service is constructed
        section: SettingSection::Downloads,
    },
    SettingDef {
        key: "downloads.threads",
        kind: SettingKind::U32,
        env_var: Some("MARINER_DOWNLOADS__THREADS"),
        hot: false, // FFmpeg thread caps are fixed when the download service is constructed
        section: SettingSection::Downloads,
    },
    SettingDef {
        key: "downloads.max_bytes_per_user",
        kind: SettingKind::Bytes,
        env_var: Some("MARINER_DOWNLOADS__MAX_BYTES_PER_USER"),
        hot: false, // admission semaphore is sized when the download service is constructed
        section: SettingSection::Downloads,
    },
    SettingDef {
        key: "downloads.min_free_bytes",
        kind: SettingKind::Bytes,
        env_var: Some("MARINER_DOWNLOADS__MIN_FREE_BYTES"),
        hot: false, // read from the download service's construction-time limits
        section: SettingSection::Downloads,
    },
    SettingDef {
        key: "downloads.max_cache_bytes",
        kind: SettingKind::Bytes,
        env_var: Some("MARINER_DOWNLOADS__MAX_CACHE_BYTES"),
        hot: false, // cleanup cap is fixed when the download service is constructed
        section: SettingSection::Downloads,
    },
    SettingDef {
        key: "jobs.max_concurrent",
        kind: SettingKind::Usize,
        env_var: Some("MARINER_JOBS__MAX_CONCURRENT"),
        hot: false, // queue worker count is sized when the queue starts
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
        hot: false, // image fetch semaphore is sized when the image service is constructed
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
        hot: false, // worker pool is sized when spawned
        section: SettingSection::Playback,
    },
    SettingDef {
        key: "markers.enabled",
        kind: SettingKind::Bool,
        env_var: Some("MARINER_MARKERS__ENABLED"),
        hot: false, // marker services are wired only when enabled at boot
        section: SettingSection::Playback,
    },
    SettingDef {
        key: "markers.auto_detect",
        kind: SettingKind::Bool,
        env_var: Some("MARINER_MARKERS__AUTO_DETECT"),
        hot: false, // analysis worker pool is spawned at boot
        section: SettingSection::Playback,
    },
    SettingDef {
        key: "markers.max_concurrent",
        kind: SettingKind::Usize,
        env_var: Some("MARINER_MARKERS__MAX_CONCURRENT"),
        hot: false, // worker pool is sized when spawned
        section: SettingSection::Playback,
    },
    SettingDef {
        key: "markers.auto_detect_structural",
        kind: SettingKind::Bool,
        env_var: Some("MARINER_MARKERS__AUTO_DETECT_STRUCTURAL"),
        hot: false, // analysis worker detector is fixed at boot
        section: SettingSection::Playback,
    },
    SettingDef {
        key: "enrichment.metadata_language",
        kind: SettingKind::String,
        env_var: Some("MARINER_ENRICHMENT__METADATA_LANGUAGE"),
        hot: false, // hot provider rebuild does not re-read metadata_language
        section: SettingSection::Playback,
    },
    SettingDef {
        key: "enrichment.probe_enabled",
        kind: SettingKind::Bool,
        env_var: Some("MARINER_ENRICHMENT__PROBE_ENABLED"),
        hot: false, // probe pool is spawned only when enabled at boot
        section: SettingSection::Enrichment,
    },
    SettingDef {
        key: "enrichment.max_concurrent",
        kind: SettingKind::Usize,
        env_var: Some("MARINER_ENRICHMENT__MAX_CONCURRENT"),
        hot: false, // enrichment worker pool is sized at boot
        section: SettingSection::Enrichment,
    },
    SettingDef {
        key: "enrichment.per_item_timeout_seconds",
        kind: SettingKind::U64,
        env_var: Some("MARINER_ENRICHMENT__PER_ITEM_TIMEOUT_SECONDS"),
        hot: false, // timeout is captured when the enrichment loop starts
        section: SettingSection::Enrichment,
    },
    SettingDef {
        key: "enrichment.probe_max_concurrent",
        kind: SettingKind::Usize,
        env_var: Some("MARINER_ENRICHMENT__PROBE_MAX_CONCURRENT"),
        hot: false, // probe pool is spawned only when enabled at boot
        section: SettingSection::Enrichment,
    },
    SettingDef {
        key: "enrichment.probe_timeout_seconds",
        kind: SettingKind::U64,
        env_var: Some("MARINER_ENRICHMENT__PROBE_TIMEOUT_SECONDS"),
        hot: false, // probe runner timeout is captured at boot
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
        hot: false, // runner resolver is built at boot; 0 disables the slowness guard
        section: SettingSection::Playback,
    },
    SettingDef {
        key: "trickplay.hwaccel_recovery_grace_secs",
        kind: SettingKind::U64,
        env_var: Some("MARINER_TRICKPLAY__HWACCEL_RECOVERY_GRACE_SECS"),
        hot: false, // runner resolver is built at boot; 0 disables auto-heal
        section: SettingSection::Playback,
    },
    SettingDef {
        key: "hardware.encoding.enabled",
        kind: SettingKind::Bool,
        env_var: Some("MARINER_HARDWARE__ENCODING__ENABLED"),
        hot: false, // HLS and transcode encoders are probed and fixed at boot
        section: SettingSection::Hardware,
    },
    SettingDef {
        key: "hardware.encoding.device",
        kind: SettingKind::String,
        env_var: Some("MARINER_HARDWARE__ENCODING__DEVICE"),
        hot: false, // accel mechanism is probed and fixed at boot
        section: SettingSection::Hardware,
    },
    SettingDef {
        key: "hardware.decoding.enabled",
        kind: SettingKind::Bool,
        env_var: Some("MARINER_HARDWARE__DECODING__ENABLED"),
        hot: false, // trickplay decoder is probed and fixed at boot
        section: SettingSection::Hardware,
    },
    SettingDef {
        key: "hardware.decoding.device",
        kind: SettingKind::String,
        env_var: Some("MARINER_HARDWARE__DECODING__DEVICE"),
        hot: false, // trickplay decoder is probed and fixed at boot
        section: SettingSection::Hardware,
    },
    SettingDef {
        key: "hls.segment_ttl_seconds",
        kind: SettingKind::U64,
        env_var: Some("MARINER_HLS__SEGMENT_TTL_SECONDS"),
        hot: false, // HLS session service is constructed at boot
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "hls.pause_grace_seconds",
        kind: SettingKind::U64,
        env_var: Some("MARINER_HLS__PAUSE_GRACE_SECONDS"),
        hot: false, // HLS session service is constructed at boot
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "hls.teardown_grace_seconds",
        kind: SettingKind::U64,
        env_var: Some("MARINER_HLS__TEARDOWN_GRACE_SECONDS"),
        hot: false, // HLS session service is constructed at boot
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "hls.full_gpu_ladder",
        kind: SettingKind::Bool,
        env_var: Some("MARINER_HLS__FULL_GPU_LADDER"),
        hot: false, // HLS session service is constructed at boot
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "hls.audio_passthrough_codecs",
        kind: SettingKind::StringList,
        env_var: Some("MARINER_HLS__AUDIO_PASSTHROUGH_CODECS"),
        hot: false, // HLS session service is constructed at boot
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "hls.output_video_codec",
        kind: SettingKind::String,
        env_var: Some("MARINER_HLS__OUTPUT_VIDEO_CODEC"),
        hot: false, // HLS session service is constructed at boot
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "hls.hdr_output_video_codec",
        kind: SettingKind::String,
        env_var: Some("MARINER_HLS__HDR_OUTPUT_VIDEO_CODEC"),
        hot: false, // HDR encoder probes are resolved at boot
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "hls.lookahead_limit_seconds",
        kind: SettingKind::U64,
        env_var: Some("MARINER_HLS__LOOKAHEAD_LIMIT_SECONDS"),
        hot: false, // HLS session tasks copy supervisor limits at boot
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "hls.max_session_bytes",
        kind: SettingKind::Bytes,
        env_var: Some("MARINER_HLS__MAX_SESSION_BYTES"),
        hot: false, // HLS session tasks copy supervisor limits at boot
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "hls.max_cache_bytes",
        kind: SettingKind::Bytes,
        env_var: Some("MARINER_HLS__MAX_CACHE_BYTES"),
        hot: false, // global eviction policy is fixed when the service is built
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "hls.seek_back_grace_seconds",
        kind: SettingKind::U64,
        env_var: Some("MARINER_HLS__SEEK_BACK_GRACE_SECONDS"),
        hot: false, // HLS session tasks copy supervisor limits at boot
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "hls.max_concurrent_sessions",
        kind: SettingKind::U32,
        env_var: Some("MARINER_HLS__MAX_CONCURRENT_SESSIONS"),
        hot: false, // HLS session semaphore is sized at boot
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "hls.max_sessions_per_user",
        kind: SettingKind::U32,
        env_var: Some("MARINER_HLS__MAX_SESSIONS_PER_USER"),
        hot: false, // HLS session semaphore is sized at boot
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "remux.max_concurrent",
        kind: SettingKind::Usize,
        env_var: Some("MARINER_REMUX__MAX_CONCURRENT"),
        hot: false, // remux semaphore is sized at boot
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "remux.ttl_seconds",
        kind: SettingKind::U64,
        env_var: Some("MARINER_REMUX__TTL_SECONDS"),
        hot: false, // remux cleanup cadence is fixed at boot
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "streaming.acquire_timeout_seconds",
        kind: SettingKind::U64,
        env_var: Some("MARINER_STREAMING__ACQUIRE_TIMEOUT_SECONDS"),
        hot: false, // streaming services copy it when they are constructed
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "streaming.startup_timeout_seconds",
        kind: SettingKind::U64,
        env_var: Some("MARINER_STREAMING__STARTUP_TIMEOUT_SECONDS"),
        hot: false, // streaming services copy it when they are constructed
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "streaming.playback_grant_renewal_seconds",
        kind: SettingKind::U64,
        env_var: Some("MARINER_STREAMING__PLAYBACK_GRANT_RENEWAL_SECONDS"),
        hot: true,
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "streaming.producer_stall_timeout_seconds",
        kind: SettingKind::U64,
        env_var: Some("MARINER_STREAMING__PRODUCER_STALL_TIMEOUT_SECONDS"),
        hot: false, // streaming services copy it when they are constructed
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "streaming.direct_transcode_max_concurrent",
        kind: SettingKind::Usize,
        env_var: Some("MARINER_STREAMING__DIRECT_TRANSCODE_MAX_CONCURRENT"),
        hot: false, // the direct-transcode semaphore is sized at boot
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "streaming.tonemap_enabled",
        kind: SettingKind::Bool,
        env_var: Some("MARINER_STREAMING__TONEMAP_ENABLED"),
        hot: false, // streaming services copy it at construction
        section: SettingSection::Streaming,
    },
    SettingDef {
        key: "oidc.auto_provision",
        kind: SettingKind::Bool,
        env_var: Some("MARINER_OIDC__AUTO_PROVISION"),
        hot: false, // OIDC service is discovered at boot
        section: SettingSection::SignIn,
    },
    SettingDef {
        key: "providers.tmdb.enabled",
        kind: SettingKind::Bool,
        env_var: None,
        hot: true, // swaps the provider gateway without a restart
        section: SettingSection::Providers,
    },
    SettingDef {
        key: "providers.tmdb.key",
        kind: SettingKind::Secret,
        env_var: Some("MARINER_PROVIDERS__TMDB__KEY"),
        hot: true, // rebuilt + swapped after credential validation
        section: SettingSection::Providers,
    },
    SettingDef {
        key: "providers.tvdb.enabled",
        kind: SettingKind::Bool,
        env_var: None,
        hot: true, // swaps the provider gateway without a restart
        section: SettingSection::Providers,
    },
    SettingDef {
        key: "providers.tvdb.key",
        kind: SettingKind::Secret,
        env_var: Some("MARINER_PROVIDERS__TVDB__KEY"),
        hot: true, // rebuilt + swapped after credential validation
        section: SettingSection::Providers,
    },
    SettingDef {
        key: "providers.tvmaze.enabled",
        kind: SettingKind::Bool,
        env_var: None,
        hot: true, // keyless provider rebuild + gateway swap
        section: SettingSection::Providers,
    },
    SettingDef {
        key: "subtitles.pre_extract",
        kind: SettingKind::Bool,
        env_var: Some("MARINER_SUBTITLES__PRE_EXTRACT"),
        hot: false, // subtitle pre-extract worker is wired at boot
        section: SettingSection::Subtitles,
    },
    SettingDef {
        key: "subtitles.opensubtitles.enabled",
        kind: SettingKind::Bool,
        env_var: Some("MARINER_SUBTITLES__DOWNLOAD__ENABLED"),
        hot: false, // subtitle gateway providers are built at boot
        section: SettingSection::Subtitles,
    },
    SettingDef {
        key: "subtitles.opensubtitles.api_key",
        kind: SettingKind::Secret,
        env_var: Some("MARINER_SUBTITLES__DOWNLOAD__API_KEY"),
        hot: false, // subtitle gateway providers are built at boot
        section: SettingSection::Subtitles,
    },
    SettingDef {
        key: "subtitles.subdl.enabled",
        kind: SettingKind::Bool,
        env_var: Some("MARINER_SUBTITLES__DOWNLOAD__SUBDL__ENABLED"),
        hot: false, // subtitle gateway providers are built at boot
        section: SettingSection::Subtitles,
    },
    SettingDef {
        key: "subtitles.subdl.api_key",
        kind: SettingKind::Secret,
        env_var: Some("MARINER_SUBTITLES__DOWNLOAD__SUBDL__API_KEY"),
        hot: false, // subtitle gateway providers are built at boot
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

/// Validate a raw JSON value against a setting definition — type and range. The
/// single validation site: `ConfigStore::set` and the settings route trust it.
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
            if def.key == "hls.hdr_output_video_codec"
                && mariner_media::hardware::HdrOutputCodec::parse(s).is_none()
            {
                return Err(err("must be one of: off, auto, hevc, av1"));
            }
            if def.key == "server.default_language" && !super::is_language_code(s) {
                return Err(err(
                    "must be a lowercase 2-3 letter ISO 639-1/639-3 code, e.g. \"en\"",
                ));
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
            // Any string; an empty string clears the secret. Reject whitespace-only
            // so a key never looks set but fails to authenticate.
            let s = value.as_str().ok_or_else(|| err("expected a string"))?;
            if !s.is_empty() && s.chars().all(char::is_whitespace) {
                return Err(err("must not be only whitespace"));
            }
            if matches!(def.key, "providers.tmdb.key" | "providers.tvdb.key")
                && s.len() > MAX_PROVIDER_KEY_BYTES
            {
                return Err(err(&format!(
                    "must be at most {MAX_PROVIDER_KEY_BYTES} bytes"
                )));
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
                "database.max_connections" | "database.events_max_connections" => (1, 64),
                "database.idle_timeout_seconds" => (1, 86_400),
                "database.acquire_timeout_seconds" => (1, 300),
                "database.command_timeout_seconds" => (1, 3600),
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
                "hls.teardown_grace_seconds" => (0, 3600),
                "hls.lookahead_limit_seconds" => (0, u64::MAX),
                "hls.max_session_bytes" => (0, u64::MAX),
                "hls.max_cache_bytes" => (0, u64::MAX),
                "hls.seek_back_grace_seconds" => (0, u64::MAX),
                "hls.max_concurrent_sessions" => (1, 64),
                "hls.max_sessions_per_user" => (1, 64),
                "remux.max_concurrent" => (1, 64),
                "remux.ttl_seconds" => (60, u64::MAX),
                "streaming.acquire_timeout_seconds" => (1, 60),
                "streaming.startup_timeout_seconds" => (1, 60),
                "streaming.producer_stall_timeout_seconds" => (30, 3600),
                "streaming.playback_grant_renewal_seconds" => {
                    mariner_media::config::GRANT_RENEWAL_BOUNDS
                }
                "streaming.direct_transcode_max_concurrent" => (1, 64),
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
            if matches!(
                def.key,
                "hls.lookahead_limit_seconds" | "hls.seek_back_grace_seconds"
            ) && n != 0
                && n < 60
            {
                return Err(err("must be 0 (disabled) or at least 60 seconds"));
            }
            if def.key == "hls.teardown_grace_seconds" && n != 0 && n < 30 {
                return Err(err("must be 0 (immediate) or between 30 and 3600"));
            }
            Ok(())
        }
    }
}

/// Whether a device id is `"none"` (auto-detect) or `"<mechanism>:<index>"` with a
/// mechanism `hardware::Mechanism::from_config` accepts, so validation cannot drift.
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

/// The registry keys holding a hardware device id; see [`valid_device_id`].
pub fn is_hardware_device_key(key: &str) -> bool {
    matches!(key, "hardware.encoding.device" | "hardware.decoding.device")
}

/// Whether a registry key holds an HLS output codec (h264/hevc/av1).
pub fn is_output_codec_key(key: &str) -> bool {
    key == "hls.output_video_codec"
}

pub fn find_setting_def(key: &str) -> Option<&'static SettingDef> {
    EDITABLE_SETTINGS.iter().find(|d| d.key == key)
}
