//! Configuration system for Mariner.
//!
//! Layers are applied in increasing precedence: built-in defaults, an optional
//! TOML file, then `MARINER_*` environment variables (nested keys use `__`).
//! A missing default `mariner.toml` is skipped silently; an explicit path that
//! does not exist is an error.

use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::path::{Path, PathBuf};

// The media leaf owns these sections; re-exported so `crate::config::HlsConfig`
// and friends keep resolving inside core.
pub use mariner_media::config::default_hls_audio_passthrough_codecs;
pub use mariner_media::config::{
    HardwareAccelSelection, HardwareConfig, HlsConfig, RemuxConfig, StreamingConfig,
    SubtitleDownloadConfig, SubtitleProviderConfig, SubtitlesConfig, TrickplayConfig,
};

/// Serialises env-var mutation in tests: `set_var`/`remove_var` are unsafe in a
/// multi-threaded context. Shared by every module that mutates env vars.
#[cfg(test)]
pub(crate) static ENV_LOCK: std::sync::LazyLock<std::sync::Mutex<()>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(()));

/// `trusted_proxies` is comma-separated because `;` is already the
/// `MARINER_LIBRARIES` delimiter.
const LIST_SEPARATOR: char = ',';

mod error;
mod providers;
mod sections;
mod settings;
pub mod store;
#[cfg(feature = "telemetry")]
mod telemetry;
#[cfg(test)]
mod tests;

pub use error::*;
pub use providers::*;
pub use sections::*;
pub use settings::*;
#[cfg(feature = "telemetry")]
pub use telemetry::TelemetryConfig;

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AuthConfig {
    /// Session lifetime in hours; sessions expire this long after creation (no
    /// sliding expiration). Default: 72.
    #[serde(default = "default_session_expiry_hours")]
    pub session_expiry_hours: u64,
}

impl Default for AuthConfig {
    fn default() -> Self {
        AuthConfig {
            session_expiry_hours: default_session_expiry_hours(),
        }
    }
}

const fn default_session_expiry_hours() -> u64 {
    72
}

/// Login flow is enabled when `issuer_url` is set.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct OidcConfig {
    /// The discovery document is fetched from this URL at startup; when unset,
    /// OIDC is disabled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issuer_url: Option<String>,

    /// Required when `issuer_url` is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,

    /// Must match the URI registered with the IdP exactly.
    #[serde(
        default = "default_oidc_redirect_uri",
        skip_serializing_if = "String::is_empty"
    )]
    pub redirect_uri: String,

    /// When true, first-time OIDC users are provisioned as standard users (no
    /// libraries, not admin); when false only already-linked accounts log in.
    #[serde(default = "default_oidc_auto_provision")]
    pub auto_provision: bool,
}

impl Default for OidcConfig {
    fn default() -> Self {
        OidcConfig {
            issuer_url: None,
            client_id: None,
            client_secret: None,
            redirect_uri: default_oidc_redirect_uri(),
            auto_provision: default_oidc_auto_provision(),
        }
    }
}

fn default_oidc_redirect_uri() -> String {
    "http://localhost:7797/api/v1/auth/oidc/callback".to_owned()
}

/// Lowercase ISO 639-1/639-3 UI language code shape (2-3 ASCII lowercase letters).
pub fn is_language_code(value: &str) -> bool {
    (2..=3).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_lowercase())
}

/// Parses `1/true/yes/on` and `0/false/no/off`, case-insensitively.
fn parse_env_bool(key: &str, val: &str) -> Result<bool, ConfigError> {
    match val.to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Ok(true),
        "0" | "false" | "no" | "off" => Ok(false),
        _ => Err(ConfigError::InvalidEnvVar {
            key: key.to_owned(),
            value: val.to_owned(),
            detail: "expected a boolean".to_owned(),
        }),
    }
}

fn parse_env_u32(key: &str, val: &str) -> Result<u32, ConfigError> {
    val.parse::<u32>().map_err(|_| ConfigError::InvalidEnvVar {
        key: key.to_owned(),
        value: val.to_owned(),
        detail: "expected a non-negative integer".to_owned(),
    })
}

fn parse_env_u64(key: &str, val: &str) -> Result<u64, ConfigError> {
    val.parse::<u64>().map_err(|_| ConfigError::InvalidEnvVar {
        key: key.to_owned(),
        value: val.to_owned(),
        detail: "expected a non-negative integer".to_owned(),
    })
}

const fn default_oidc_auto_provision() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ActivityFeedConfig {
    /// Runtime-editable; takes effect on the next prune run. Default: 30.
    #[serde(default = "default_activity_feed_retention_days")]
    pub retention_days: u32,
    /// Runtime-editable; takes effect on the next prune run. Default: 10 000.
    #[serde(default = "default_activity_feed_max_rows")]
    pub max_rows: u32,
}

impl Default for ActivityFeedConfig {
    fn default() -> Self {
        Self {
            retention_days: default_activity_feed_retention_days(),
            max_rows: default_activity_feed_max_rows(),
        }
    }
}

const fn default_activity_feed_retention_days() -> u32 {
    30
}

const fn default_activity_feed_max_rows() -> u32 {
    10_000
}

#[derive(Debug, Default, Clone, Deserialize, Serialize)]
pub struct Config {
    #[serde(default)]
    pub server: ServerConfig,

    /// May be empty at startup; the scanner validates paths on disk when it runs.
    #[serde(default)]
    pub libraries: Vec<PathBuf>,

    #[serde(default)]
    pub database: DatabaseConfig,

    #[serde(default)]
    pub log_level: LogLevel,

    #[serde(default)]
    pub logging: LoggingConfig,

    /// Compiled only with the `telemetry` feature.
    #[cfg(feature = "telemetry")]
    #[serde(default)]
    pub telemetry: TelemetryConfig,

    #[serde(default)]
    pub downloads: DownloadsConfig,

    #[serde(default)]
    pub subtitles: SubtitlesConfig,

    #[serde(default)]
    pub hls: HlsConfig,

    #[serde(default)]
    pub remux: RemuxConfig,

    #[serde(default)]
    pub streaming: StreamingConfig,

    #[serde(default)]
    pub trickplay: TrickplayConfig,

    #[serde(default)]
    pub markers: MarkersConfig,

    #[serde(default)]
    pub images: ImagesConfig,

    /// One block owns both HLS encode and trickplay decode acceleration.
    #[serde(default)]
    pub hardware: HardwareConfig,

    #[serde(default)]
    pub auth: AuthConfig,

    #[serde(default)]
    pub oidc: OidcConfig,

    #[serde(default)]
    pub enrichment: EnrichmentConfig,

    #[serde(default)]
    pub metadata_refresh: MetadataRefreshConfig,

    #[serde(default)]
    pub activity_feed: ActivityFeedConfig,

    #[serde(default)]
    pub scheduler: SchedulerConfig,

    #[serde(default)]
    pub jobs: JobsConfig,

    #[serde(default)]
    pub providers: ProvidersConfig,
}

impl Config {
    /// `Some(path)` must exist; without a path, `mariner.toml` is tried
    /// silently. Environment variables override file values afterwards.
    pub fn load(path: Option<&Path>) -> Result<Self, ConfigError> {
        let mut config = Config::default();

        match path {
            Some(p) => {
                let contents = std::fs::read_to_string(p)
                    .map_err(|_| ConfigError::FileNotFound(p.display().to_string()))?;
                let file_config: Config = toml::from_str(&contents)
                    .map_err(|e| ConfigError::ParseError(e.to_string()))?;
                config.merge(file_config);
            }
            None => {
                let default_path = Path::new("mariner.toml");
                if default_path.exists() {
                    let contents = std::fs::read_to_string(default_path).map_err(|_| {
                        ConfigError::FileNotFound(default_path.display().to_string())
                    })?;
                    let file_config: Config = toml::from_str(&contents)
                        .map_err(|e| ConfigError::ParseError(e.to_string()))?;
                    config.merge(file_config);
                }
                // File absent with no explicit path → not an error.
            }
        }

        config.apply_env_overrides()?;
        config.providers.finalize();
        config.validate()?;
        Ok(config)
    }

    /// Whole-struct assignment so new `Config` fields need no merge-site
    /// update; env overrides run after this and still win.
    fn merge(&mut self, other: Config) {
        *self = other;
    }

    /// Catches contradictions only visible once the final config is assembled,
    /// e.g. a TLS certificate without a key.
    fn validate(&self) -> Result<(), ConfigError> {
        let (min, max) = mariner_media::config::GRANT_RENEWAL_BOUNDS;
        if !(min..=max).contains(&self.streaming.playback_grant_renewal_seconds) {
            return Err(ConfigError::InvalidConfig(format!(
                "streaming.playback_grant_renewal_seconds must be between {min} and {max}"
            )));
        }
        match (&self.server.tls_cert_path, &self.server.tls_key_path) {
            (Some(_), None) => {
                return Err(ConfigError::InvalidConfig(
                    "tls_cert_path is set but tls_key_path is not — \
                     both must be set for TLS"
                        .into(),
                ));
            }
            (None, Some(_)) => {
                return Err(ConfigError::InvalidConfig(
                    "tls_key_path is set but tls_cert_path is not — \
                     both must be set for TLS"
                        .into(),
                ));
            }
            _ => { /* both set or both unset — valid */ }
        }
        #[cfg(feature = "telemetry")]
        self.telemetry.validate()?;
        if self.metadata_refresh.tmdb_max_age_days > 180 {
            return Err(ConfigError::InvalidConfig(
                "metadata_refresh.tmdb_max_age_days must be at most 180 days (TMDb's six-month caching limit)"
                    .into(),
            ));
        }
        if self.metadata_refresh.batch_size == 0 || self.metadata_refresh.batch_size > 1000 {
            return Err(ConfigError::InvalidConfig(
                "metadata_refresh.batch_size must be between 1 and 1000".into(),
            ));
        }
        if !is_language_code(&self.server.default_language) {
            return Err(ConfigError::InvalidConfig(
                "server.default_language must be a lowercase 2-3 letter ISO 639-1/639-3 code (e.g. \"en\")"
                    .into(),
            ));
        }
        Ok(())
    }

    /// Compile-time exhaustive: an unknown key is a match-miss, not a lookup.
    pub fn get_setting(&self, def: &SettingDef) -> serde_json::Value {
        match def.key {
            "server.name" => serde_json::json!(self.server.name),
            "server.default_language" => serde_json::json!(self.server.default_language),
            "database.max_connections" => serde_json::json!(self.database.max_connections),
            "database.events_max_connections" => {
                serde_json::json!(self.database.events_max_connections)
            }
            "database.idle_timeout_seconds" => {
                serde_json::json!(self.database.idle_timeout_seconds)
            }
            "database.acquire_timeout_seconds" => {
                serde_json::json!(self.database.acquire_timeout_seconds)
            }
            "database.command_timeout_seconds" => {
                serde_json::json!(self.database.command_timeout_seconds)
            }
            "auth.session_expiry_hours" => serde_json::json!(self.auth.session_expiry_hours),
            "log_level" => serde_json::json!(self.log_level.as_str()),
            "logging.format" => serde_json::json!(self.logging.format.as_str()),
            "activity_feed.retention_days" => {
                serde_json::json!(self.activity_feed.retention_days)
            }
            "activity_feed.max_rows" => serde_json::json!(self.activity_feed.max_rows),
            "downloads.ttl_seconds" => serde_json::json!(self.downloads.ttl_seconds),
            "downloads.max_concurrent" => serde_json::json!(self.downloads.max_concurrent),
            "downloads.max_in_flight_per_user" => {
                serde_json::json!(self.downloads.max_in_flight_per_user)
            }
            "downloads.threads" => serde_json::json!(self.downloads.threads),
            "downloads.max_bytes_per_user" => {
                serde_json::json!(self.downloads.max_bytes_per_user)
            }
            "downloads.min_free_bytes" => serde_json::json!(self.downloads.min_free_bytes),
            "downloads.max_cache_bytes" => serde_json::json!(self.downloads.max_cache_bytes),
            "jobs.max_concurrent" => serde_json::json!(self.jobs.max_concurrent),
            "images.enabled" => serde_json::json!(self.images.enabled),
            "images.prefetch" => serde_json::json!(self.images.prefetch),
            "images.max_concurrent_downloads" => {
                serde_json::json!(self.images.max_concurrent_downloads)
            }
            "images.max_cache_mb" => serde_json::json!(self.images.max_cache_mb),
            "trickplay.enabled" => serde_json::json!(self.trickplay.enabled),
            "trickplay.jpeg_quality" => serde_json::json!(self.trickplay.jpeg_quality),
            "trickplay.max_concurrent" => serde_json::json!(self.trickplay.max_concurrent),
            "markers.enabled" => serde_json::json!(self.markers.enabled),
            "markers.auto_detect" => serde_json::json!(self.markers.auto_detect),
            "markers.max_concurrent" => serde_json::json!(self.markers.max_concurrent),
            "markers.auto_detect_structural" => {
                serde_json::json!(self.markers.auto_detect_structural)
            }
            "trickplay.interval_seconds" => serde_json::json!(self.trickplay.interval_seconds),
            "trickplay.thumb_width" => serde_json::json!(self.trickplay.thumb_width),
            "trickplay.thumb_height" => serde_json::json!(self.trickplay.thumb_height),
            "trickplay.tile_columns" => serde_json::json!(self.trickplay.tile_columns),
            "trickplay.ffmpeg_threads" => serde_json::json!(self.trickplay.ffmpeg_threads),
            "trickplay.filter_threads" => serde_json::json!(self.trickplay.filter_threads),
            "trickplay.hwaccel_time_budget_secs" => {
                serde_json::json!(self.trickplay.hwaccel_time_budget_secs)
            }
            "trickplay.hwaccel_recovery_grace_secs" => {
                serde_json::json!(self.trickplay.hwaccel_recovery_grace_secs)
            }
            "hardware.encoding.enabled" => serde_json::json!(self.hardware.encoding.enabled),
            "hardware.encoding.device" => serde_json::json!(self.hardware.encoding.device),
            "hardware.decoding.enabled" => serde_json::json!(self.hardware.decoding.enabled),
            "hardware.decoding.device" => serde_json::json!(self.hardware.decoding.device),
            "enrichment.metadata_language" => serde_json::json!(self.enrichment.metadata_language),
            "enrichment.probe_enabled" => serde_json::json!(self.enrichment.probe_enabled),
            "enrichment.max_concurrent" => serde_json::json!(self.enrichment.max_concurrent),
            "enrichment.per_item_timeout_seconds" => {
                serde_json::json!(self.enrichment.per_item_timeout_seconds)
            }
            "enrichment.probe_max_concurrent" => {
                serde_json::json!(self.enrichment.probe_max_concurrent)
            }
            "enrichment.probe_timeout_seconds" => {
                serde_json::json!(self.enrichment.probe_timeout_seconds)
            }
            "hls.segment_ttl_seconds" => serde_json::json!(self.hls.segment_ttl_seconds),
            "hls.pause_grace_seconds" => serde_json::json!(self.hls.pause_grace_seconds),
            "hls.teardown_grace_seconds" => serde_json::json!(self.hls.teardown_grace_seconds),
            "hls.full_gpu_ladder" => serde_json::json!(self.hls.full_gpu_ladder),
            "hls.audio_passthrough_codecs" => {
                serde_json::json!(self.hls.audio_passthrough_codecs)
            }
            "hls.output_video_codec" => serde_json::json!(self.hls.output_video_codec),
            "hls.hdr_output_video_codec" => {
                serde_json::json!(self.hls.hdr_output_video_codec)
            }
            "hls.lookahead_limit_seconds" => serde_json::json!(self.hls.lookahead_limit_seconds),
            "hls.max_session_bytes" => serde_json::json!(self.hls.max_session_bytes),
            "hls.max_cache_bytes" => serde_json::json!(self.hls.max_cache_bytes),
            "hls.seek_back_grace_seconds" => serde_json::json!(self.hls.seek_back_grace_seconds),
            "hls.max_concurrent_sessions" => serde_json::json!(self.hls.max_concurrent_sessions),
            "hls.max_sessions_per_user" => serde_json::json!(self.hls.max_sessions_per_user),
            "remux.max_concurrent" => serde_json::json!(self.remux.max_concurrent),
            "remux.ttl_seconds" => serde_json::json!(self.remux.ttl_seconds),
            "streaming.acquire_timeout_seconds" => {
                serde_json::json!(self.streaming.acquire_timeout_seconds)
            }
            "streaming.startup_timeout_seconds" => {
                serde_json::json!(self.streaming.startup_timeout_seconds)
            }
            "streaming.playback_grant_renewal_seconds" => {
                serde_json::json!(self.streaming.playback_grant_renewal_seconds)
            }
            "streaming.producer_stall_timeout_seconds" => {
                serde_json::json!(self.streaming.producer_stall_timeout_seconds)
            }
            "streaming.direct_transcode_max_concurrent" => {
                serde_json::json!(self.streaming.direct_transcode_max_concurrent)
            }
            "streaming.tonemap_enabled" => serde_json::json!(self.streaming.tonemap_enabled),
            "oidc.auto_provision" => serde_json::json!(self.oidc.auto_provision),
            "providers.tvmaze.enabled" => {
                serde_json::json!(self.providers.provider_enabled("tvmaze"))
            }
            "providers.tmdb.enabled" => {
                serde_json::json!(self.providers.provider_enabled("tmdb"))
            }
            "providers.tmdb.key" => {
                serde_json::json!(self.providers.provider_key("tmdb").unwrap_or_default())
            }
            "providers.tvdb.enabled" => {
                serde_json::json!(self.providers.provider_enabled("tvdb"))
            }
            "providers.tvdb.key" => {
                serde_json::json!(self.providers.provider_key("tvdb").unwrap_or_default())
            }
            "subtitles.pre_extract" => serde_json::json!(self.subtitles.pre_extract),
            "subtitles.opensubtitles.enabled" => {
                serde_json::json!(self.subtitles.download.opensubtitles.enabled)
            }
            "subtitles.opensubtitles.api_key" => {
                serde_json::json!(self.subtitles.download.opensubtitles.api_key)
            }
            "subtitles.subdl.enabled" => serde_json::json!(self.subtitles.download.subdl.enabled),
            "subtitles.subdl.api_key" => serde_json::json!(self.subtitles.download.subdl.api_key),
            "subtitles.download.languages" => {
                serde_json::json!(self.subtitles.download.languages)
            }
            other => {
                debug_assert!(false, "get_setting called with unknown key: {other}");
                serde_json::Value::Null
            }
        }
    }

    /// Validates via `validate_setting` first, then writes the matching field —
    /// one validation site for every caller.
    pub fn set_setting(
        &mut self,
        def: &SettingDef,
        value: &serde_json::Value,
    ) -> Result<(), ConfigError> {
        validate_setting(def, value)?;
        match def.key {
            "server.name" => {
                self.server.name = value.as_str().unwrap_or("").to_owned();
            }
            "server.default_language" => {
                self.server.default_language = value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(sections::default_server_language);
            }
            "database.max_connections" => {
                self.database.max_connections = value
                    .as_u64()
                    .unwrap_or(sections::default_database_max_connections() as u64)
                    as u32;
            }
            "database.events_max_connections" => {
                self.database.events_max_connections = value
                    .as_u64()
                    .unwrap_or(sections::default_events_max_connections() as u64)
                    as u32;
            }
            "database.idle_timeout_seconds" => {
                self.database.idle_timeout_seconds = value
                    .as_u64()
                    .unwrap_or(sections::default_database_idle_timeout_seconds());
            }
            "database.acquire_timeout_seconds" => {
                self.database.acquire_timeout_seconds = value
                    .as_u64()
                    .unwrap_or(sections::default_database_acquire_timeout_seconds());
            }
            "database.command_timeout_seconds" => {
                self.database.command_timeout_seconds = value
                    .as_u64()
                    .unwrap_or(sections::default_database_command_timeout_seconds());
            }
            "auth.session_expiry_hours" => {
                self.auth.session_expiry_hours = value.as_u64().unwrap_or(1);
            }
            "log_level" => {
                self.log_level = value.as_str().unwrap_or("info").parse()?;
            }
            "logging.format" => {
                self.logging.format = value.as_str().unwrap_or("text").parse()?;
            }
            "activity_feed.retention_days" => {
                self.activity_feed.retention_days = value.as_u64().unwrap_or(30) as u32;
            }
            "activity_feed.max_rows" => {
                self.activity_feed.max_rows = value.as_u64().unwrap_or(10_000) as u32;
            }
            "downloads.ttl_seconds" => {
                self.downloads.ttl_seconds = value.as_u64().unwrap_or(86_400);
            }
            "downloads.max_concurrent" => {
                self.downloads.max_concurrent = value.as_u64().unwrap_or(1) as usize;
            }
            "downloads.max_in_flight_per_user" => {
                self.downloads.max_in_flight_per_user =
                    (value.as_u64().unwrap_or(4) as usize).min(32);
            }
            "downloads.threads" => {
                self.downloads.threads = value.as_u64().unwrap_or(0) as u32;
            }
            "downloads.max_bytes_per_user" => {
                self.downloads.max_bytes_per_user =
                    value.as_u64().unwrap_or(50 * 1024 * 1024 * 1024);
            }
            "downloads.min_free_bytes" => {
                self.downloads.min_free_bytes = value.as_u64().unwrap_or(2 * 1024 * 1024 * 1024);
            }
            "downloads.max_cache_bytes" => {
                self.downloads.max_cache_bytes = value.as_u64().unwrap_or(100 * 1024 * 1024 * 1024);
            }
            "jobs.max_concurrent" => {
                self.jobs.max_concurrent = (value.as_u64().unwrap_or(8) as usize).max(1);
            }
            "images.enabled" => {
                self.images.enabled = value.as_bool().unwrap_or(true);
            }
            "images.prefetch" => {
                self.images.prefetch = value.as_bool().unwrap_or(true);
            }
            "images.max_concurrent_downloads" => {
                self.images.max_concurrent_downloads = value.as_u64().unwrap_or(8) as usize;
            }
            "images.max_cache_mb" => {
                self.images.max_cache_mb = value.as_u64().unwrap_or(2048);
            }
            "trickplay.enabled" => {
                self.trickplay.enabled = value.as_bool().unwrap_or(true);
            }
            "markers.enabled" => {
                self.markers.enabled = value.as_bool().unwrap_or(true);
            }
            "markers.auto_detect" => {
                self.markers.auto_detect = value.as_bool().unwrap_or(true);
            }
            "markers.max_concurrent" => {
                self.markers.max_concurrent = value.as_u64().unwrap_or(2) as usize;
            }
            "markers.auto_detect_structural" => {
                self.markers.auto_detect_structural = value.as_bool().unwrap_or(true);
            }
            "trickplay.jpeg_quality" => {
                self.trickplay.jpeg_quality = value.as_u64().unwrap_or(3) as u32;
            }
            "trickplay.max_concurrent" => {
                self.trickplay.max_concurrent = value.as_u64().unwrap_or(2) as usize;
            }
            "trickplay.interval_seconds" => {
                self.trickplay.interval_seconds = value.as_u64().unwrap_or(10) as u32;
            }
            "trickplay.thumb_width" => {
                self.trickplay.thumb_width = value.as_u64().unwrap_or(320) as u32;
            }
            "trickplay.thumb_height" => {
                self.trickplay.thumb_height = value.as_u64().unwrap_or(180) as u32;
            }
            "trickplay.tile_columns" => {
                self.trickplay.tile_columns = value.as_u64().unwrap_or(10) as u32;
            }
            "trickplay.ffmpeg_threads" => {
                self.trickplay.ffmpeg_threads = value.as_u64().unwrap_or(0) as u32;
            }
            "trickplay.filter_threads" => {
                self.trickplay.filter_threads = value.as_u64().unwrap_or(0) as u32;
            }
            "trickplay.hwaccel_time_budget_secs" => {
                self.trickplay.hwaccel_time_budget_secs = value.as_u64().unwrap_or(60);
            }
            "trickplay.hwaccel_recovery_grace_secs" => {
                self.trickplay.hwaccel_recovery_grace_secs = value.as_u64().unwrap_or(900);
            }
            "hardware.encoding.enabled" => {
                self.hardware.encoding.enabled = value.as_bool().unwrap_or(true);
            }
            "hardware.encoding.device" => {
                self.hardware.encoding.device = value.as_str().unwrap_or("").to_owned();
            }
            "hardware.decoding.enabled" => {
                self.hardware.decoding.enabled = value.as_bool().unwrap_or(true);
            }
            "hardware.decoding.device" => {
                self.hardware.decoding.device = value.as_str().unwrap_or("").to_owned();
            }
            "enrichment.metadata_language" => {
                self.enrichment.metadata_language = value.as_str().unwrap_or("").to_owned();
            }
            "enrichment.probe_enabled" => {
                self.enrichment.probe_enabled = value.as_bool().unwrap_or(true);
            }
            "enrichment.max_concurrent" => {
                self.enrichment.max_concurrent = value.as_u64().unwrap_or(1) as usize;
            }
            "enrichment.per_item_timeout_seconds" => {
                self.enrichment.per_item_timeout_seconds = value.as_u64().unwrap_or(120);
            }
            "enrichment.probe_max_concurrent" => {
                self.enrichment.probe_max_concurrent = value.as_u64().unwrap_or(8) as usize;
            }
            "enrichment.probe_timeout_seconds" => {
                self.enrichment.probe_timeout_seconds = value.as_u64().unwrap_or(30);
            }
            "hls.segment_ttl_seconds" => {
                self.hls.segment_ttl_seconds = value.as_u64().unwrap_or(3600);
            }
            "hls.pause_grace_seconds" => {
                self.hls.pause_grace_seconds = value.as_u64().unwrap_or(20);
            }
            "hls.teardown_grace_seconds" => {
                self.hls.teardown_grace_seconds = value.as_u64().unwrap_or(180);
            }
            "hls.full_gpu_ladder" => {
                self.hls.full_gpu_ladder = value.as_bool().unwrap_or(true);
            }
            "hls.audio_passthrough_codecs" => {
                self.hls.audio_passthrough_codecs = value
                    .as_array()
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|v| v.as_str().map(|s| s.to_owned()))
                            .collect()
                    })
                    .unwrap_or_else(default_hls_audio_passthrough_codecs);
            }
            "hls.output_video_codec" => {
                if let Some(s) = value
                    .as_str()
                    .filter(|s| mariner_media::hardware::OutputCodec::parse(s).is_some())
                {
                    self.hls.output_video_codec = s.to_owned();
                }
            }
            "hls.hdr_output_video_codec" => {
                if let Some(codec) = value
                    .as_str()
                    .and_then(mariner_media::hardware::HdrOutputCodec::parse)
                {
                    self.hls.hdr_output_video_codec = codec.as_str().to_owned();
                }
            }
            "hls.lookahead_limit_seconds" => {
                self.hls.lookahead_limit_seconds = value.as_u64().unwrap_or(0);
            }
            "hls.max_session_bytes" => {
                self.hls.max_session_bytes = value.as_u64().unwrap_or(0);
            }
            "hls.max_cache_bytes" => {
                self.hls.max_cache_bytes = value.as_u64().unwrap_or(0);
            }
            "hls.seek_back_grace_seconds" => {
                self.hls.seek_back_grace_seconds = value.as_u64().unwrap_or(0);
            }
            "hls.max_concurrent_sessions" => {
                self.hls.max_concurrent_sessions = value.as_u64().unwrap_or(1) as usize;
            }
            "hls.max_sessions_per_user" => {
                self.hls.max_sessions_per_user = value.as_u64().unwrap_or(1) as usize;
            }
            "remux.max_concurrent" => {
                self.remux.max_concurrent = value.as_u64().unwrap_or(2) as usize;
            }
            "remux.ttl_seconds" => {
                self.remux.ttl_seconds = value.as_u64().unwrap_or(604_800);
            }
            "streaming.acquire_timeout_seconds" => {
                self.streaming.acquire_timeout_seconds = value.as_u64().unwrap_or(15);
            }
            "streaming.startup_timeout_seconds" => {
                self.streaming.startup_timeout_seconds = value.as_u64().unwrap_or(10);
            }
            "streaming.playback_grant_renewal_seconds" => {
                self.streaming.playback_grant_renewal_seconds = value
                    .as_u64()
                    .unwrap_or_else(mariner_media::config::default_grant_renewal);
            }
            "streaming.producer_stall_timeout_seconds" => {
                self.streaming.producer_stall_timeout_seconds = value.as_u64().unwrap_or(300);
            }
            "streaming.direct_transcode_max_concurrent" => {
                self.streaming.direct_transcode_max_concurrent =
                    value.as_u64().unwrap_or(2) as usize;
            }
            "streaming.tonemap_enabled" => {
                self.streaming.tonemap_enabled = value.as_bool().unwrap_or(true);
            }
            "oidc.auto_provision" => {
                self.oidc.auto_provision = value.as_bool().unwrap_or(true);
            }
            "providers.tvmaze.enabled" => {
                self.providers
                    .set_provider_enabled("tvmaze", value.as_bool().unwrap_or(false));
            }
            "providers.tmdb.enabled" => {
                self.providers
                    .set_provider_enabled("tmdb", value.as_bool().unwrap_or(true));
            }
            "providers.tmdb.key" => {
                let key = value.as_str().unwrap_or("");
                self.providers.set_provider_key(
                    "tmdb",
                    if key.is_empty() {
                        None
                    } else {
                        Some(key.to_owned())
                    },
                );
            }
            "providers.tvdb.enabled" => {
                self.providers
                    .set_provider_enabled("tvdb", value.as_bool().unwrap_or(true));
            }
            "providers.tvdb.key" => {
                let key = value.as_str().unwrap_or("");
                self.providers.set_provider_key(
                    "tvdb",
                    if key.is_empty() {
                        None
                    } else {
                        Some(key.to_owned())
                    },
                );
            }
            "subtitles.pre_extract" => {
                self.subtitles.pre_extract = value.as_bool().unwrap_or(true);
            }
            "subtitles.opensubtitles.enabled" => {
                self.subtitles.download.opensubtitles.enabled = value.as_bool().unwrap_or(false);
            }
            "subtitles.opensubtitles.api_key" => {
                self.subtitles.download.opensubtitles.api_key =
                    value.as_str().unwrap_or("").to_owned();
            }
            "subtitles.subdl.enabled" => {
                self.subtitles.download.subdl.enabled = value.as_bool().unwrap_or(false);
            }
            "subtitles.subdl.api_key" => {
                self.subtitles.download.subdl.api_key = value.as_str().unwrap_or("").to_owned();
            }
            "subtitles.download.languages" => {
                let mut codes: Vec<String> = Vec::new();
                if let Some(items) = value.as_array() {
                    for item in items {
                        if let Some(s) = item.as_str()
                            && let Some(code) = mariner_types::subtitle::normalize_language(s)
                            && !codes.contains(&code)
                        {
                            codes.push(code);
                        }
                    }
                }
                self.subtitles.download.languages = codes;
            }
            other => {
                debug_assert!(false, "set_setting called with unknown key: {other}");
                return Err(ConfigError::InvalidConfig(format!(
                    "unknown setting key: {other}"
                )));
            }
        }
        Ok(())
    }

    /// DB overrides win over file and env: the admin UI shows and controls the
    /// effective value.
    pub fn apply_db_overrides(
        &mut self,
        overrides: &[mariner_db::models::app_setting::AppSetting],
    ) -> Result<(), ConfigError> {
        for setting in overrides {
            let Some(def) = find_setting_def(&setting.key) else {
                // A key removed from the registry must not brick startup —
                // the registry is the source of truth, so warn and skip.
                tracing::warn!(
                    key = %setting.key,
                    "ignoring unknown setting key in app_settings — removed from the registry; \
                     delete the row to silence this warning"
                );
                continue;
            };
            let value: serde_json::Value = serde_json::from_str(&setting.value).map_err(|e| {
                ConfigError::InvalidConfig(format!("invalid stored value for {}: {e}", setting.key))
            })?;
            self.set_setting(def, &value)?;
        }
        Ok(())
    }

    /// Read `MARINER_`-prefixed vars and override the matching fields.
    fn apply_env_overrides(&mut self) -> Result<(), ConfigError> {
        if let Ok(val) = std::env::var("MARINER_SERVER__BIND_ADDRESS") {
            self.server.bind_address = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_SERVER__BIND_ADDRESS".into(),
                value: val,
                detail: "invalid IP address (expected e.g. 127.0.0.1 or 0.0.0.0)".into(),
            })?;
        }

        if let Ok(val) = std::env::var("MARINER_SERVER__NAME") {
            if val.trim().is_empty() {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_SERVER__NAME".into(),
                    value: val,
                    detail: "server name must not be empty".into(),
                });
            }
            self.server.name = val;
        }

        if let Ok(val) = std::env::var("MARINER_SERVER__DEFAULT_LANGUAGE") {
            if !is_language_code(&val) {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_SERVER__DEFAULT_LANGUAGE".into(),
                    value: val,
                    detail: "must be a lowercase 2-3 letter ISO 639-1/639-3 code, e.g. \"en\""
                        .into(),
                });
            }
            self.server.default_language = val;
        }

        if let Ok(val) = std::env::var("MARINER_SERVER__PORT") {
            let port: u16 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_SERVER__PORT".into(),
                value: val,
                detail: "expected a valid TCP port number (0–65535)".into(),
            })?;
            // 0 means OS-assigned ephemeral, which is confusing for a config
            // value meant to be stable.
            if port == 0 {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_SERVER__PORT".into(),
                    value: "0".into(),
                    detail: "port must be between 1 and 65535".into(),
                });
            }
            self.server.port = port;
        }

        if let Ok(val) = std::env::var("MARINER_SERVER__TLS_CERT_PATH") {
            self.server.tls_cert_path = Some(PathBuf::from(val));
        }

        if let Ok(val) = std::env::var("MARINER_SERVER__TLS_KEY_PATH") {
            self.server.tls_key_path = Some(PathBuf::from(val));
        }

        if let Ok(val) = std::env::var("MARINER_SERVER__TRUSTED_PROXIES") {
            let mut ips = Vec::new();
            for part in val.split(LIST_SEPARATOR) {
                let part = part.trim();
                if part.is_empty() {
                    continue;
                }
                let ip: IpAddr = part.parse().map_err(|_| ConfigError::InvalidEnvVar {
                    key: "MARINER_SERVER__TRUSTED_PROXIES".into(),
                    value: val.clone(),
                    detail: format!("invalid IP address '{part}' — expected e.g. 10.0.0.1"),
                })?;
                ips.push(ip);
            }
            self.server.trusted_proxies = ips;
        }

        if let Ok(val) = std::env::var("MARINER_SERVER__PUBLIC_URL") {
            self.server.public_url = Some(val);
        }

        if let Ok(val) = std::env::var("MARINER_LIBRARIES") {
            // `:` is part of Windows drive letters (e.g. `C:\Movies`).
            self.libraries = val
                .split(';')
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .collect();
        }

        if let Ok(val) = std::env::var("MARINER_DATABASE__PATH") {
            self.database.path = PathBuf::from(val);
        }

        if let Ok(val) = std::env::var("MARINER_DATABASE__BACKUPS_DIR") {
            self.database.backups_dir = PathBuf::from(val);
        }

        if let Ok(val) = std::env::var("MARINER_DATABASE__MAX_CONNECTIONS") {
            self.database.max_connections =
                parse_env_u32("MARINER_DATABASE__MAX_CONNECTIONS", &val)?;
        }

        if let Ok(val) = std::env::var("MARINER_DATABASE__EVENTS_MAX_CONNECTIONS") {
            self.database.events_max_connections =
                parse_env_u32("MARINER_DATABASE__EVENTS_MAX_CONNECTIONS", &val)?;
        }

        if let Ok(val) = std::env::var("MARINER_DATABASE__IDLE_TIMEOUT_SECONDS") {
            self.database.idle_timeout_seconds =
                parse_env_u64("MARINER_DATABASE__IDLE_TIMEOUT_SECONDS", &val)?;
        }

        if let Ok(val) = std::env::var("MARINER_DATABASE__ACQUIRE_TIMEOUT_SECONDS") {
            self.database.acquire_timeout_seconds =
                parse_env_u64("MARINER_DATABASE__ACQUIRE_TIMEOUT_SECONDS", &val)?;
        }

        if let Ok(val) = std::env::var("MARINER_DATABASE__COMMAND_TIMEOUT_SECONDS") {
            self.database.command_timeout_seconds =
                parse_env_u64("MARINER_DATABASE__COMMAND_TIMEOUT_SECONDS", &val)?;
        }

        if let Ok(val) = std::env::var("MARINER_LOG_LEVEL") {
            self.log_level = val.parse()?;
        }

        if let Ok(val) = std::env::var("MARINER_LOGGING__FORMAT") {
            self.logging.format = val.parse()?;
        }

        if let Ok(val) = std::env::var("MARINER_LOGGING__FILE") {
            self.logging.file = Some(PathBuf::from(val));
        }

        #[cfg(feature = "telemetry")]
        {
            if let Ok(val) = std::env::var("MARINER_TELEMETRY__ENABLED") {
                self.telemetry.enabled = parse_env_bool("MARINER_TELEMETRY__ENABLED", &val)?;
            }
            if let Ok(val) = std::env::var("MARINER_TELEMETRY__OTLP_ENDPOINT") {
                self.telemetry.otlp_endpoint = val;
            }
            if let Ok(val) = std::env::var("MARINER_TELEMETRY__SERVICE_NAME") {
                self.telemetry.service_name = val;
            }
            if let Ok(val) = std::env::var("MARINER_TELEMETRY__SAMPLE_RATIO") {
                self.telemetry.sample_ratio =
                    val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                        key: "MARINER_TELEMETRY__SAMPLE_RATIO".into(),
                        value: val,
                        detail: "expected a number between 0.0 and 1.0".into(),
                    })?;
            }
        }

        if let Ok(val) = std::env::var("MARINER_DOWNLOADS__CACHE_DIR") {
            self.downloads.cache_dir = PathBuf::from(val);
        }

        if let Ok(val) = std::env::var("MARINER_DOWNLOADS__TTL_SECONDS") {
            let ttl: u64 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_DOWNLOADS__TTL_SECONDS".into(),
                value: val,
                detail: "expected a non-negative integer (seconds)".into(),
            })?;
            self.downloads.ttl_seconds = ttl;
        }

        if let Ok(val) = std::env::var("MARINER_SUBTITLES__CACHE_DIR") {
            self.subtitles.cache_dir = PathBuf::from(val);
        }
        if let Ok(val) = std::env::var("MARINER_SUBTITLES__PRE_EXTRACT") {
            self.subtitles.pre_extract = parse_env_bool("MARINER_SUBTITLES__PRE_EXTRACT", &val)?;
        }
        if let Ok(val) = std::env::var("MARINER_SUBTITLES__DOWNLOAD__ENABLED") {
            self.subtitles.download.opensubtitles.enabled =
                parse_env_bool("MARINER_SUBTITLES__DOWNLOAD__ENABLED", &val)?;
        }
        if let Ok(val) = std::env::var("MARINER_SUBTITLES__DOWNLOAD__API_KEY") {
            self.subtitles.download.opensubtitles.api_key = val;
        }
        if let Ok(val) = std::env::var("MARINER_SUBTITLES__DOWNLOAD__BASE_URL") {
            self.subtitles.download.opensubtitles.base_url = Some(val);
        }
        if let Ok(val) = std::env::var("MARINER_SUBTITLES__DOWNLOAD__SUBDL__ENABLED") {
            self.subtitles.download.subdl.enabled =
                parse_env_bool("MARINER_SUBTITLES__DOWNLOAD__SUBDL__ENABLED", &val)?;
        }
        if let Ok(val) = std::env::var("MARINER_SUBTITLES__DOWNLOAD__SUBDL__API_KEY") {
            self.subtitles.download.subdl.api_key = val;
        }
        if let Ok(val) = std::env::var("MARINER_SUBTITLES__DOWNLOAD__SUBDL__BASE_URL") {
            self.subtitles.download.subdl.base_url = Some(val);
        }
        if let Ok(val) = std::env::var("MARINER_SUBTITLES__DOWNLOAD__PODNAPISI__ENABLED") {
            self.subtitles.download.podnapisi.enabled =
                parse_env_bool("MARINER_SUBTITLES__DOWNLOAD__PODNAPISI__ENABLED", &val)?;
        }
        if let Ok(val) = std::env::var("MARINER_SUBTITLES__DOWNLOAD__PODNAPISI__BASE_URL") {
            self.subtitles.download.podnapisi.base_url = Some(val);
        }
        if let Ok(val) = std::env::var("MARINER_SUBTITLES__DOWNLOAD__LANGUAGES") {
            self.subtitles.download.languages = val
                .split(',')
                .filter_map(mariner_types::subtitle::normalize_language)
                .collect();
        }

        if let Ok(val) = std::env::var("MARINER_HLS__CACHE_DIR") {
            self.hls.cache_dir = PathBuf::from(val);
        }

        if let Ok(val) = std::env::var("MARINER_HLS__SEGMENT_TTL_SECONDS") {
            let ttl: u64 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_HLS__SEGMENT_TTL_SECONDS".into(),
                value: val,
                detail: "expected a non-negative integer (seconds)".into(),
            })?;
            self.hls.segment_ttl_seconds = ttl;
        }

        if let Ok(val) = std::env::var("MARINER_HLS__PAUSE_GRACE_SECONDS") {
            let grace: u64 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_HLS__PAUSE_GRACE_SECONDS".into(),
                value: val,
                detail: "expected a non-negative integer (seconds)".into(),
            })?;
            // Matches the 1–300 range `validate_setting` enforces; otherwise
            // sessions linger or are reaped too eagerly.
            if !(1..=300).contains(&grace) {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_HLS__PAUSE_GRACE_SECONDS".into(),
                    value: grace.to_string(),
                    detail: "expected an integer between 1 and 300".into(),
                });
            }
            self.hls.pause_grace_seconds = grace;
        }

        if let Ok(val) = std::env::var("MARINER_HLS__TEARDOWN_GRACE_SECONDS") {
            let grace: u64 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_HLS__TEARDOWN_GRACE_SECONDS".into(),
                value: val,
                detail: "expected a non-negative integer (seconds)".into(),
            })?;
            // Matches `validate_setting`: 0 (immediate completed reuse removal) or
            // the 30–3600 range (see the pause-grace arm above).
            if grace != 0 && !(30..=3600).contains(&grace) {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_HLS__TEARDOWN_GRACE_SECONDS".into(),
                    value: grace.to_string(),
                    detail: "expected 0 or an integer between 30 and 3600".into(),
                });
            }
            self.hls.teardown_grace_seconds = grace;
        }

        if let Ok(val) = std::env::var("MARINER_HLS__FULL_GPU_LADDER") {
            let b: bool = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_HLS__FULL_GPU_LADDER".into(),
                value: val,
                detail: "expected true or false".into(),
            })?;
            self.hls.full_gpu_ladder = b;
        }

        if let Ok(val) = std::env::var("MARINER_HLS__AUDIO_PASSTHROUGH_CODECS") {
            let codecs: Vec<String> = val
                .split(',')
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect();
            // Empty is the legitimate "passthrough off" state, never a boot
            // failure; unparseable values are treated the same because bogus
            // codec names never match and a hard error only risks bricking boot.
            self.hls.audio_passthrough_codecs = codecs;
        }

        if let Ok(val) = std::env::var("MARINER_HLS__OUTPUT_VIDEO_CODEC") {
            if mariner_media::hardware::OutputCodec::parse(&val).is_none() {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_HLS__OUTPUT_VIDEO_CODEC".into(),
                    value: val,
                    detail: "expected one of: h264, hevc, av1".into(),
                });
            }
            self.hls.output_video_codec = val;
        }

        if let Ok(val) = std::env::var("MARINER_HLS__HDR_OUTPUT_VIDEO_CODEC") {
            match mariner_media::hardware::HdrOutputCodec::parse(&val) {
                Some(codec) => self.hls.hdr_output_video_codec = codec.as_str().to_owned(),
                None => {
                    return Err(ConfigError::InvalidEnvVar {
                        key: "MARINER_HLS__HDR_OUTPUT_VIDEO_CODEC".into(),
                        value: val,
                        detail: "expected one of: off, auto, hevc, av1".into(),
                    });
                }
            }
        }

        if let Ok(val) = std::env::var("MARINER_HLS__LOOKAHEAD_LIMIT_SECONDS") {
            let n: u64 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_HLS__LOOKAHEAD_LIMIT_SECONDS".into(),
                value: val,
                detail: "expected a non-negative integer (seconds)".into(),
            })?;
            if n != 0 && n < 60 {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_HLS__LOOKAHEAD_LIMIT_SECONDS".into(),
                    value: n.to_string(),
                    detail: "expected 0 (disabled) or at least 60 seconds".into(),
                });
            }
            self.hls.lookahead_limit_seconds = n;
        }

        if let Ok(val) = std::env::var("MARINER_HLS__MAX_SESSION_BYTES") {
            let n: u64 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_HLS__MAX_SESSION_BYTES".into(),
                value: val,
                detail: "expected a non-negative integer (bytes)".into(),
            })?;
            self.hls.max_session_bytes = n;
        }

        if let Ok(val) = std::env::var("MARINER_HLS__MAX_CACHE_BYTES") {
            let n: u64 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_HLS__MAX_CACHE_BYTES".into(),
                value: val,
                detail: "expected a non-negative integer (bytes)".into(),
            })?;
            self.hls.max_cache_bytes = n;
        }

        if let Ok(val) = std::env::var("MARINER_HLS__SEEK_BACK_GRACE_SECONDS") {
            let n: u64 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_HLS__SEEK_BACK_GRACE_SECONDS".into(),
                value: val,
                detail: "expected a non-negative integer (seconds)".into(),
            })?;
            if n != 0 && n < 60 {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_HLS__SEEK_BACK_GRACE_SECONDS".into(),
                    value: n.to_string(),
                    detail: "expected 0 (disabled) or at least 60 seconds".into(),
                });
            }
            self.hls.seek_back_grace_seconds = n;
        }

        if let Ok(val) = std::env::var("MARINER_HLS__MAX_CONCURRENT_SESSIONS") {
            let n: usize = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_HLS__MAX_CONCURRENT_SESSIONS".into(),
                value: val,
                detail: "expected a positive integer".into(),
            })?;
            // Matches the 1–64 range `validate_setting` enforces; the semaphore
            // is built from this value, so a bad one degenerates the permit pool.
            if !(1..=64).contains(&n) {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_HLS__MAX_CONCURRENT_SESSIONS".into(),
                    value: n.to_string(),
                    detail: "expected an integer between 1 and 64".into(),
                });
            }
            self.hls.max_concurrent_sessions = n;
        }

        if let Ok(val) = std::env::var("MARINER_HLS__MAX_SESSIONS_PER_USER") {
            let n: usize = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_HLS__MAX_SESSIONS_PER_USER".into(),
                value: val,
                detail: "expected a positive integer".into(),
            })?;
            // Matches the 1–64 range `validate_setting` enforces; the per-user
            // semaphore is built from this value, so a bad one degenerates the
            // permit pool.
            if !(1..=64).contains(&n) {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_HLS__MAX_SESSIONS_PER_USER".into(),
                    value: n.to_string(),
                    detail: "expected an integer between 1 and 64".into(),
                });
            }
            self.hls.max_sessions_per_user = n;
        }

        if let Ok(val) = std::env::var("MARINER_REMUX__CACHE_DIR") {
            self.remux.cache_dir = PathBuf::from(val);
        }

        if let Ok(val) = std::env::var("MARINER_REMUX__MAX_CONCURRENT") {
            let n: usize = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_REMUX__MAX_CONCURRENT".into(),
                value: val,
                detail: "expected a positive integer".into(),
            })?;
            // Matches the 1–64 range `validate_setting` enforces; the semaphore
            // is built from this value, so a bad one degenerates the permit pool.
            if !(1..=64).contains(&n) {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_REMUX__MAX_CONCURRENT".into(),
                    value: n.to_string(),
                    detail: "expected an integer between 1 and 64".into(),
                });
            }
            self.remux.max_concurrent = n;
        }

        if let Ok(val) = std::env::var("MARINER_REMUX__TTL_SECONDS") {
            let ttl: u64 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_REMUX__TTL_SECONDS".into(),
                value: val,
                detail: "expected a non-negative integer (seconds)".into(),
            })?;
            // Matches `validate_setting`'s 60s floor; a sub-minute TTL would
            // thrash the cache.
            if ttl < 60 {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_REMUX__TTL_SECONDS".into(),
                    value: ttl.to_string(),
                    detail: "expected at least 60 seconds".into(),
                });
            }
            self.remux.ttl_seconds = ttl;
        }

        if let Ok(val) = std::env::var("MARINER_STREAMING__ACQUIRE_TIMEOUT_SECONDS") {
            let n: u64 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_STREAMING__ACQUIRE_TIMEOUT_SECONDS".into(),
                value: val,
                detail: "expected an integer between 1 and 60".into(),
            })?;
            if !(1..=60).contains(&n) {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_STREAMING__ACQUIRE_TIMEOUT_SECONDS".into(),
                    value: n.to_string(),
                    detail: "expected an integer between 1 and 60".into(),
                });
            }
            self.streaming.acquire_timeout_seconds = n;
        }

        if let Ok(val) = std::env::var("MARINER_STREAMING__STARTUP_TIMEOUT_SECONDS") {
            let n: u64 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_STREAMING__STARTUP_TIMEOUT_SECONDS".into(),
                value: val,
                detail: "expected an integer between 1 and 60".into(),
            })?;
            if !(1..=60).contains(&n) {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_STREAMING__STARTUP_TIMEOUT_SECONDS".into(),
                    value: n.to_string(),
                    detail: "expected an integer between 1 and 60".into(),
                });
            }
            self.streaming.startup_timeout_seconds = n;
        }

        const RENEWAL: &str = "MARINER_STREAMING__PLAYBACK_GRANT_RENEWAL_SECONDS";
        if let Ok(val) = std::env::var(RENEWAL) {
            self.streaming.playback_grant_renewal_seconds = parse_env_u64(RENEWAL, &val)?;
        }
        if let Ok(val) = std::env::var("MARINER_STREAMING__PRODUCER_STALL_TIMEOUT_SECONDS") {
            let n: u64 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_STREAMING__PRODUCER_STALL_TIMEOUT_SECONDS".into(),
                value: val,
                detail: "expected an integer between 30 and 3600".into(),
            })?;
            if !(30..=3600).contains(&n) {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_STREAMING__PRODUCER_STALL_TIMEOUT_SECONDS".into(),
                    value: n.to_string(),
                    detail: "expected an integer between 30 and 3600".into(),
                });
            }
            self.streaming.producer_stall_timeout_seconds = n;
        }

        if let Ok(val) = std::env::var("MARINER_STREAMING__DIRECT_TRANSCODE_MAX_CONCURRENT") {
            let n: usize = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_STREAMING__DIRECT_TRANSCODE_MAX_CONCURRENT".into(),
                value: val,
                detail: "expected an integer between 1 and 64".into(),
            })?;
            if !(1..=64).contains(&n) {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_STREAMING__DIRECT_TRANSCODE_MAX_CONCURRENT".into(),
                    value: n.to_string(),
                    detail: "expected an integer between 1 and 64".into(),
                });
            }
            self.streaming.direct_transcode_max_concurrent = n;
        }

        if let Ok(val) = std::env::var("MARINER_STREAMING__TONEMAP_ENABLED") {
            self.streaming.tonemap_enabled =
                parse_env_bool("MARINER_STREAMING__TONEMAP_ENABLED", &val)?;
        }

        if let Ok(val) = std::env::var("MARINER_TRICKPLAY__CACHE_DIR") {
            self.trickplay.cache_dir = PathBuf::from(val);
        }

        if let Ok(val) = std::env::var("MARINER_TRICKPLAY__INTERVAL_SECONDS") {
            let n: u32 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_TRICKPLAY__INTERVAL_SECONDS".into(),
                value: val,
                detail: "expected a positive integer (seconds)".into(),
            })?;
            if n == 0 {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_TRICKPLAY__INTERVAL_SECONDS".into(),
                    value: n.to_string(),
                    detail: "interval must be >= 1".into(),
                });
            }
            self.trickplay.interval_seconds = n;
        }

        if let Ok(val) = std::env::var("MARINER_TRICKPLAY__THUMB_WIDTH") {
            let n: u32 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_TRICKPLAY__THUMB_WIDTH".into(),
                value: val,
                detail: "expected a positive integer (pixels)".into(),
            })?;
            self.trickplay.thumb_width = n;
        }

        if let Ok(val) = std::env::var("MARINER_TRICKPLAY__THUMB_HEIGHT") {
            let n: u32 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_TRICKPLAY__THUMB_HEIGHT".into(),
                value: val,
                detail: "expected a positive integer (pixels)".into(),
            })?;
            self.trickplay.thumb_height = n;
        }

        if let Ok(val) = std::env::var("MARINER_TRICKPLAY__TILE_COLUMNS") {
            let n: u32 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_TRICKPLAY__TILE_COLUMNS".into(),
                value: val,
                detail: "expected a positive integer (columns)".into(),
            })?;
            if n == 0 {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_TRICKPLAY__TILE_COLUMNS".into(),
                    value: n.to_string(),
                    detail: "tile columns must be >= 1".into(),
                });
            }
            self.trickplay.tile_columns = n;
        }

        if let Ok(val) = std::env::var("MARINER_TRICKPLAY__JPEG_QUALITY") {
            let n: u32 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_TRICKPLAY__JPEG_QUALITY".into(),
                value: val,
                detail: "expected positive integer (2-31)".into(),
            })?;
            self.trickplay.jpeg_quality = n;
        }

        if let Ok(val) = std::env::var("MARINER_TRICKPLAY__MAX_CONCURRENT") {
            let n: usize = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_TRICKPLAY__MAX_CONCURRENT".into(),
                value: val,
                detail: "expected positive integer".into(),
            })?;
            if n == 0 {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_TRICKPLAY__MAX_CONCURRENT".into(),
                    value: n.to_string(),
                    detail: "max_concurrent must be >= 1".into(),
                });
            }
            self.trickplay.max_concurrent = n;
        }

        if let Ok(val) = std::env::var("MARINER_TRICKPLAY__FFMPEG_THREADS") {
            let n: u32 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_TRICKPLAY__FFMPEG_THREADS".into(),
                value: val,
                detail: "expected non-negative integer".into(),
            })?;
            self.trickplay.ffmpeg_threads = n;
        }

        if let Ok(val) = std::env::var("MARINER_TRICKPLAY__FILTER_THREADS") {
            let n: u32 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_TRICKPLAY__FILTER_THREADS".into(),
                value: val,
                detail: "expected non-negative integer".into(),
            })?;
            self.trickplay.filter_threads = n;
        }

        if let Ok(val) = std::env::var("MARINER_TRICKPLAY__HWACCEL_TIME_BUDGET_SECS") {
            let n: u64 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_TRICKPLAY__HWACCEL_TIME_BUDGET_SECS".into(),
                value: val,
                detail: "expected non-negative integer (seconds; 0 disables)".into(),
            })?;
            self.trickplay.hwaccel_time_budget_secs = n;
        }

        if let Ok(val) = std::env::var("MARINER_TRICKPLAY__HWACCEL_RECOVERY_GRACE_SECS") {
            let n: u64 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_TRICKPLAY__HWACCEL_RECOVERY_GRACE_SECS".into(),
                value: val,
                detail: "expected non-negative integer (seconds; 0 disables auto-heal)".into(),
            })?;
            self.trickplay.hwaccel_recovery_grace_secs = n;
        }

        if let Ok(val) = std::env::var("MARINER_TRICKPLAY__ENABLED") {
            let b: bool = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_TRICKPLAY__ENABLED".into(),
                value: val,
                detail: "expected true or false".into(),
            })?;
            self.trickplay.enabled = b;
        }

        if let Ok(val) = std::env::var("MARINER_MARKERS__ENABLED") {
            let b: bool = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_MARKERS__ENABLED".into(),
                value: val,
                detail: "expected true or false".into(),
            })?;
            self.markers.enabled = b;
        }

        if let Ok(val) = std::env::var("MARINER_MARKERS__AUTO_DETECT") {
            let b: bool = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_MARKERS__AUTO_DETECT".into(),
                value: val,
                detail: "expected true or false".into(),
            })?;
            self.markers.auto_detect = b;
        }

        if let Ok(val) = std::env::var("MARINER_MARKERS__MAX_CONCURRENT") {
            let n: usize = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_MARKERS__MAX_CONCURRENT".into(),
                value: val,
                detail: "expected positive integer".into(),
            })?;
            if n == 0 {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_MARKERS__MAX_CONCURRENT".into(),
                    value: n.to_string(),
                    detail: "max_concurrent must be >= 1".into(),
                });
            }
            self.markers.max_concurrent = n;
        }

        if let Ok(val) = std::env::var("MARINER_MARKERS__INTRO_SCAN_WINDOW_SECONDS") {
            let n: u32 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_MARKERS__INTRO_SCAN_WINDOW_SECONDS".into(),
                value: val,
                detail: "expected non-negative integer (seconds)".into(),
            })?;
            self.markers.intro_scan_window_seconds = n;
        }

        if let Ok(val) = std::env::var("MARINER_MARKERS__CREDITS_SCAN_WINDOW_SECONDS") {
            let n: u32 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_MARKERS__CREDITS_SCAN_WINDOW_SECONDS".into(),
                value: val,
                detail: "expected non-negative integer".into(),
            })?;
            self.markers.credits_scan_window_seconds = n;
        }

        if let Ok(val) = std::env::var("MARINER_MARKERS__INTRO_WINDOW_FRACTION") {
            let f: f64 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_MARKERS__INTRO_WINDOW_FRACTION".into(),
                value: val,
                detail: "expected number between 0 and 1".into(),
            })?;
            self.markers.intro_window_fraction = f;
        }

        if let Ok(val) = std::env::var("MARINER_MARKERS__CREDITS_WINDOW_FRACTION") {
            let f: f64 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_MARKERS__CREDITS_WINDOW_FRACTION".into(),
                value: val,
                detail: "expected number between 0 and 1".into(),
            })?;
            self.markers.credits_window_fraction = f;
        }

        if let Ok(val) = std::env::var("MARINER_MARKERS__MIN_EPISODES_FOR_DETECTION") {
            let n: u32 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_MARKERS__MIN_EPISODES_FOR_DETECTION".into(),
                value: val,
                detail: "expected non-negative integer".into(),
            })?;
            self.markers.min_episodes_for_detection = n;
        }

        if let Ok(val) = std::env::var("MARINER_MARKERS__CONSENSUS_RATIO") {
            let f: f64 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_MARKERS__CONSENSUS_RATIO".into(),
                value: val,
                detail: "expected number between 0 and 1".into(),
            })?;
            self.markers.consensus_ratio = f;
        }

        if let Ok(val) = std::env::var("MARINER_MARKERS__MIN_SEASON_COVERAGE") {
            let f: f64 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_MARKERS__MIN_SEASON_COVERAGE".into(),
                value: val,
                detail: "expected number between 0 and 1".into(),
            })?;
            self.markers.min_season_coverage = f;
        }

        if let Ok(val) = std::env::var("MARINER_MARKERS__FINGERPRINT_TOLERANCE") {
            let n: u32 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_MARKERS__FINGERPRINT_TOLERANCE".into(),
                value: val,
                detail: "expected non-negative integer (hamming bits)".into(),
            })?;
            self.markers.fingerprint_tolerance = n;
        }

        if let Ok(val) = std::env::var("MARINER_MARKERS__MAX_ANALYSIS_ATTEMPTS") {
            let n: u32 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_MARKERS__MAX_ANALYSIS_ATTEMPTS".into(),
                value: val,
                detail: "expected non-negative integer".into(),
            })?;
            self.markers.max_analysis_attempts = n;
        }

        if let Ok(val) = std::env::var("MARINER_MARKERS__ANALYSIS_BACKOFF_BASE_SECONDS") {
            let n: u64 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_MARKERS__ANALYSIS_BACKOFF_BASE_SECONDS".into(),
                value: val,
                detail: "expected non-negative integer (seconds)".into(),
            })?;
            self.markers.analysis_backoff_base_seconds = n;
        }

        if let Ok(val) = std::env::var("MARINER_MARKERS__AUTO_DETECT_STRUCTURAL") {
            let b: bool = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_MARKERS__AUTO_DETECT_STRUCTURAL".into(),
                value: val,
                detail: "expected true or false".into(),
            })?;
            self.markers.auto_detect_structural = b;
        }

        if let Ok(val) = std::env::var("MARINER_MARKERS__STRUCTURAL_MIN_RUN_SECONDS") {
            let n: u32 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_MARKERS__STRUCTURAL_MIN_RUN_SECONDS".into(),
                value: val,
                detail: "expected non-negative integer".into(),
            })?;
            self.markers.structural_min_run_seconds = n;
        }

        if let Ok(val) = std::env::var("MARINER_MARKERS__STRUCTURAL_END_ANCHOR_SECONDS") {
            let n: u32 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_MARKERS__STRUCTURAL_END_ANCHOR_SECONDS".into(),
                value: val,
                detail: "expected non-negative integer".into(),
            })?;
            self.markers.structural_end_anchor_seconds = n;
        }

        if let Ok(val) = std::env::var("MARINER_MARKERS__STRUCTURAL_SCAN_FPS") {
            let f: f64 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_MARKERS__STRUCTURAL_SCAN_FPS".into(),
                value: val,
                detail: "expected positive number".into(),
            })?;
            self.markers.structural_scan_fps = f;
        }

        if let Ok(val) = std::env::var("MARINER_MARKERS__STRUCTURAL_USE_SILENCE_HINT") {
            let b: bool = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_MARKERS__STRUCTURAL_USE_SILENCE_HINT".into(),
                value: val,
                detail: "expected true or false".into(),
            })?;
            self.markers.structural_use_silence_hint = b;
        }

        if let Ok(val) = std::env::var("MARINER_MARKERS__BLACKDETECT_PIC_TH") {
            let f: f64 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_MARKERS__BLACKDETECT_PIC_TH".into(),
                value: val,
                detail: "expected number between 0 and 1".into(),
            })?;
            self.markers.blackdetect_pic_th = f;
        }

        if let Ok(val) = std::env::var("MARINER_MARKERS__BLACKDETECT_REFINE_PIC_TH") {
            let f: f64 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_MARKERS__BLACKDETECT_REFINE_PIC_TH".into(),
                value: val,
                detail: "expected number between 0 and 1".into(),
            })?;
            self.markers.blackdetect_refine_pic_th = f;
        }

        if let Ok(val) = std::env::var("MARINER_MARKERS__BLACKDETECT_PIX_TH") {
            let f: f64 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_MARKERS__BLACKDETECT_PIX_TH".into(),
                value: val,
                detail: "expected number between 0 and 1".into(),
            })?;
            self.markers.blackdetect_pix_th = f;
        }

        if let Ok(val) = std::env::var("MARINER_IMAGES__CACHE_DIR") {
            self.images.cache_dir = PathBuf::from(val);
        }

        if let Ok(val) = std::env::var("MARINER_IMAGES__ENABLED") {
            let b: bool = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_IMAGES__ENABLED".into(),
                value: val,
                detail: "expected true or false".into(),
            })?;
            self.images.enabled = b;
        }

        if let Ok(val) = std::env::var("MARINER_IMAGES__MAX_CONCURRENT_DOWNLOADS") {
            let n: usize = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_IMAGES__MAX_CONCURRENT_DOWNLOADS".into(),
                value: val,
                detail: "expected positive integer".into(),
            })?;
            if n == 0 {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_IMAGES__MAX_CONCURRENT_DOWNLOADS".into(),
                    value: n.to_string(),
                    detail: "max_concurrent_downloads must be >= 1".into(),
                });
            }
            self.images.max_concurrent_downloads = n;
        }

        if let Ok(val) = std::env::var("MARINER_IMAGES__MAX_CACHE_MB") {
            let n: u64 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_IMAGES__MAX_CACHE_MB".into(),
                value: val,
                detail: "expected non-negative integer (megabytes; 0 disables)".into(),
            })?;
            self.images.max_cache_mb = n;
        }

        if let Ok(val) = std::env::var("MARINER_IMAGES__PREFETCH") {
            let b: bool = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_IMAGES__PREFETCH".into(),
                value: val,
                detail: "expected true or false".into(),
            })?;
            self.images.prefetch = b;
        }

        if let Ok(val) = std::env::var("MARINER_HARDWARE__ENCODING__ENABLED") {
            let b: bool = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_HARDWARE__ENCODING__ENABLED".into(),
                value: val,
                detail: "expected true or false".into(),
            })?;
            self.hardware.encoding.enabled = b;
        }

        if let Ok(val) = std::env::var("MARINER_HARDWARE__ENCODING__DEVICE") {
            self.hardware.encoding.device = val;
        }

        if let Ok(val) = std::env::var("MARINER_HARDWARE__DECODING__ENABLED") {
            let b: bool = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_HARDWARE__DECODING__ENABLED".into(),
                value: val,
                detail: "expected true or false".into(),
            })?;
            self.hardware.decoding.enabled = b;
        }

        if let Ok(val) = std::env::var("MARINER_HARDWARE__DECODING__DEVICE") {
            self.hardware.decoding.device = val;
        }

        if let Ok(val) = std::env::var("MARINER_HARDWARE__PROBE") {
            let b: bool = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_HARDWARE__PROBE".into(),
                value: val,
                detail: "expected true or false".into(),
            })?;
            self.hardware.probe = b;
        }

        if let Ok(val) = std::env::var("MARINER_AUTH__SESSION_EXPIRY_HOURS") {
            let hours: u64 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_AUTH__SESSION_EXPIRY_HOURS".into(),
                value: val,
                detail: "expected a non-negative integer (hours)".into(),
            })?;
            self.auth.session_expiry_hours = hours;
        }

        if let Ok(val) = std::env::var("MARINER_OIDC__ISSUER_URL") {
            self.oidc.issuer_url = Some(val);
        }

        if let Ok(val) = std::env::var("MARINER_OIDC__CLIENT_ID") {
            self.oidc.client_id = Some(val);
        }

        if let Ok(val) = std::env::var("MARINER_OIDC__CLIENT_SECRET") {
            self.oidc.client_secret = Some(val);
        }

        if let Ok(val) = std::env::var("MARINER_OIDC__REDIRECT_URI") {
            self.oidc.redirect_uri = val;
        }

        if let Ok(val) = std::env::var("MARINER_OIDC__AUTO_PROVISION") {
            let ap: bool = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_OIDC__AUTO_PROVISION".into(),
                value: val,
                detail: "expected true or false".into(),
            })?;
            self.oidc.auto_provision = ap;
        }

        if let Ok(val) = std::env::var("MARINER_ENRICHMENT__MAX_CONCURRENT") {
            let n: usize = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_ENRICHMENT__MAX_CONCURRENT".into(),
                value: val,
                detail: "expected positive integer".into(),
            })?;
            if n == 0 {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_ENRICHMENT__MAX_CONCURRENT".into(),
                    value: n.to_string(),
                    detail: "max_concurrent must be >= 1".into(),
                });
            }
            self.enrichment.max_concurrent = n;
        }

        if let Ok(val) = std::env::var("MARINER_ENRICHMENT__PER_ITEM_TIMEOUT_SECONDS") {
            let n: u64 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_ENRICHMENT__PER_ITEM_TIMEOUT_SECONDS".into(),
                value: val,
                detail: "expected positive integer (seconds)".into(),
            })?;
            if n == 0 {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_ENRICHMENT__PER_ITEM_TIMEOUT_SECONDS".into(),
                    value: n.to_string(),
                    detail: "per_item_timeout_seconds must be >= 1".into(),
                });
            }
            self.enrichment.per_item_timeout_seconds = n;
        }

        if let Ok(val) = std::env::var("MARINER_ENRICHMENT__PROBE_MAX_CONCURRENT") {
            let n: usize = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_ENRICHMENT__PROBE_MAX_CONCURRENT".into(),
                value: val,
                detail: "expected positive integer".into(),
            })?;
            if n == 0 {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_ENRICHMENT__PROBE_MAX_CONCURRENT".into(),
                    value: n.to_string(),
                    detail: "probe_max_concurrent must be >= 1".into(),
                });
            }
            self.enrichment.probe_max_concurrent = n;
        }

        if let Ok(val) = std::env::var("MARINER_ENRICHMENT__PROBE_TIMEOUT_SECONDS") {
            let n: u64 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_ENRICHMENT__PROBE_TIMEOUT_SECONDS".into(),
                value: val,
                detail: "expected positive integer (seconds)".into(),
            })?;
            if n == 0 {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_ENRICHMENT__PROBE_TIMEOUT_SECONDS".into(),
                    value: n.to_string(),
                    detail: "probe_timeout_seconds must be >= 1".into(),
                });
            }
            self.enrichment.probe_timeout_seconds = n;
        }

        if let Ok(val) = std::env::var("MARINER_ENRICHMENT__PROBE_ENABLED") {
            let b: bool = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_ENRICHMENT__PROBE_ENABLED".into(),
                value: val,
                detail: "expected true or false".into(),
            })?;
            self.enrichment.probe_enabled = b;
        }

        if let Ok(val) = std::env::var("MARINER_ENRICHMENT__METADATA_LANGUAGE") {
            self.enrichment.metadata_language = val;
        }

        if let Ok(val) = std::env::var("MARINER_ACTIVITY_FEED__RETENTION_DAYS") {
            let n: u32 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_ACTIVITY_FEED__RETENTION_DAYS".into(),
                value: val,
                detail: "expected a positive integer (days)".into(),
            })?;
            if n == 0 || n > 365 {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_ACTIVITY_FEED__RETENTION_DAYS".into(),
                    value: n.to_string(),
                    detail: "retention must be between 1 and 365 days".into(),
                });
            }
            self.activity_feed.retention_days = n;
        }

        if let Ok(val) = std::env::var("MARINER_ACTIVITY_FEED__MAX_ROWS") {
            let n: u32 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_ACTIVITY_FEED__MAX_ROWS".into(),
                value: val,
                detail: "expected a positive integer".into(),
            })?;
            if !(100..=1_000_000).contains(&n) {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_ACTIVITY_FEED__MAX_ROWS".into(),
                    value: n.to_string(),
                    detail: "max_rows must be between 100 and 1_000_000".into(),
                });
            }
            self.activity_feed.max_rows = n;
        }

        if let Ok(val) = std::env::var("MARINER_SCHEDULER__MAX_CONCURRENT_JOBS") {
            let n = parse_env_u32("MARINER_SCHEDULER__MAX_CONCURRENT_JOBS", &val)?;
            if n == 0 {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_SCHEDULER__MAX_CONCURRENT_JOBS".into(),
                    value: val,
                    detail: "must be at least 1".into(),
                });
            }
            self.scheduler.max_concurrent_jobs = n as usize;
        }

        if let Ok(val) = std::env::var("MARINER_DOWNLOADS__MAX_CONCURRENT") {
            let n = parse_env_u32("MARINER_DOWNLOADS__MAX_CONCURRENT", &val)?;
            self.downloads.max_concurrent = (n as usize).clamp(1, 16);
        }
        if let Ok(val) = std::env::var("MARINER_DOWNLOADS__MAX_IN_FLIGHT_PER_USER") {
            let n = parse_env_u32("MARINER_DOWNLOADS__MAX_IN_FLIGHT_PER_USER", &val)?;
            self.downloads.max_in_flight_per_user = (n as usize).min(32);
        }
        if let Ok(val) = std::env::var("MARINER_DOWNLOADS__THREADS") {
            self.downloads.threads = parse_env_u32("MARINER_DOWNLOADS__THREADS", &val)?;
        }
        if let Ok(val) = std::env::var("MARINER_DOWNLOADS__MAX_BYTES_PER_USER") {
            self.downloads.max_bytes_per_user =
                val.parse::<u64>().map_err(|_| ConfigError::InvalidEnvVar {
                    key: "MARINER_DOWNLOADS__MAX_BYTES_PER_USER".into(),
                    value: val,
                    detail: "expected a byte count".into(),
                })?;
        }
        if let Ok(val) = std::env::var("MARINER_DOWNLOADS__MIN_FREE_BYTES") {
            self.downloads.min_free_bytes =
                val.parse::<u64>().map_err(|_| ConfigError::InvalidEnvVar {
                    key: "MARINER_DOWNLOADS__MIN_FREE_BYTES".into(),
                    value: val,
                    detail: "expected a byte count".into(),
                })?;
        }
        if let Ok(val) = std::env::var("MARINER_DOWNLOADS__MAX_CACHE_BYTES") {
            self.downloads.max_cache_bytes =
                val.parse::<u64>().map_err(|_| ConfigError::InvalidEnvVar {
                    key: "MARINER_DOWNLOADS__MAX_CACHE_BYTES".into(),
                    value: val,
                    detail: "expected a byte count".into(),
                })?;
        }

        if let Ok(val) = std::env::var("MARINER_JOBS__MAX_CONCURRENT") {
            let n = parse_env_u32("MARINER_JOBS__MAX_CONCURRENT", &val)?;
            if n == 0 {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_JOBS__MAX_CONCURRENT".into(),
                    value: val,
                    detail: "must be at least 1".into(),
                });
            }
            self.jobs.max_concurrent = (n as usize).clamp(1, 16);
        }

        if let Ok(val) = std::env::var("MARINER_METADATA_REFRESH__ENABLED") {
            let b: bool = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_METADATA_REFRESH__ENABLED".into(),
                value: val,
                detail: "expected true or false".into(),
            })?;
            self.metadata_refresh.enabled = b;
        }
        if let Ok(val) = std::env::var("MARINER_METADATA_REFRESH__TMDB_MAX_AGE_DAYS") {
            let n = parse_env_u32("MARINER_METADATA_REFRESH__TMDB_MAX_AGE_DAYS", &val)?;
            if n > 180 {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_METADATA_REFRESH__TMDB_MAX_AGE_DAYS".into(),
                    value: val,
                    detail: "must be at most 180 days (TMDb's six-month caching limit)".into(),
                });
            }
            self.metadata_refresh.tmdb_max_age_days = n;
        }
        if let Ok(val) = std::env::var("MARINER_METADATA_REFRESH__TVDB_MAX_AGE_DAYS") {
            self.metadata_refresh.tvdb_max_age_days =
                parse_env_u32("MARINER_METADATA_REFRESH__TVDB_MAX_AGE_DAYS", &val)?;
        }
        if let Ok(val) = std::env::var("MARINER_METADATA_REFRESH__TVMAZE_MAX_AGE_DAYS") {
            self.metadata_refresh.tvmaze_max_age_days =
                parse_env_u32("MARINER_METADATA_REFRESH__TVMAZE_MAX_AGE_DAYS", &val)?;
        }
        if let Ok(val) = std::env::var("MARINER_METADATA_REFRESH__BATCH_SIZE") {
            let n = parse_env_u32("MARINER_METADATA_REFRESH__BATCH_SIZE", &val)? as usize;
            if n == 0 || n > 1000 {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_METADATA_REFRESH__BATCH_SIZE".into(),
                    value: val,
                    detail: "must be between 1 and 1000".into(),
                });
            }
            self.metadata_refresh.batch_size = n;
        }

        Ok(())
    }
}
