//! Configuration system for Mariner.
//!
//! Config is resolved from three layers, in increasing precedence order
//! (later layers override earlier ones):
//!
//! 1. **Built-in defaults** — hardcoded in [`Config::default()`] via
//!    `Default` impls on each struct and field.
//! 2. **TOML config file** — optional. If no explicit path is given,
//!    `mariner.toml` in the current working directory is tried; if that
//!    file does not exist, config falls through to defaults + env overrides
//!    without error. An **explicit** path to a nonexistent file **is** an
//!    error.
//! 3. **Environment variables** — prefixed with `MARINER_`. Nested keys
//!    use a **double underscore** (`__`) separator to disambiguate from
//!    flat keys.
//!
//! ## Environment variable naming convention
//!
//! | Variable | Target field |
//! |---|---|
//! | `MARINER_SERVER__BIND_ADDRESS` | [`ServerConfig::bind_address`] |
//! | `MARINER_SERVER__PORT` | [`ServerConfig::port`] |
//! | `MARINER_SERVER__TLS_CERT_PATH` | [`ServerConfig::tls_cert_path`] |
//! | `MARINER_SERVER__TLS_KEY_PATH` | [`ServerConfig::tls_key_path`] |
//! | `MARINER_SERVER__TRUSTED_PROXIES` | [`ServerConfig::trusted_proxies`] (comma-separated IPs, e.g. `10.0.0.1,172.16.0.1`) |
//! | `MARINER_SERVER__PUBLIC_URL` | [`ServerConfig::public_url`] |
//! | `MARINER_LIBRARIES` | [`Config::libraries`] (semicolon-separated, e.g. `/media/movies;/media/tv`) |
//! | `MARINER_DATABASE__PATH` | [`DatabaseConfig::path`] |
//! | `MARINER_LOG_LEVEL` | [`Config::log_level`] (`trace`, `debug`, `info`, `warn`, `error`) |
//! | `MARINER_LOGGING__FORMAT` | [`LoggingConfig::format`] (`text`, `json`) |
//! | `MARINER_LOGGING__FILE`   | [`LoggingConfig::file`] (path for daily-rotated log file; also written to stderr) |
//! | `MARINER_PROVIDERS__TMDB__KEY` | TMDb API Read Access Token (sets key on all library types using `tmdb` provider) |
//! | `MARINER_PROVIDERS__TVDB__KEY` | TVDb API key, v4 login credential (sets key on all library types using `tvdb` provider) |
//! | `MARINER_HLS__CACHE_DIR`      | [`HlsConfig::cache_dir`] |
//! | `MARINER_HLS__SEGMENT_TTL_SECONDS` | [`HlsConfig::segment_ttl_seconds`] |
//! | `MARINER_HLS__MAX_CONCURRENT_SESSIONS` | [`HlsConfig::max_concurrent_sessions`] |
//! | `MARINER_HLS__MAX_SESSIONS_PER_USER` | [`HlsConfig::max_sessions_per_user`] |
//! | `MARINER_TRICKPLAY__JPEG_QUALITY` | [`TrickplayConfig::jpeg_quality`] |
//! | `MARINER_TRICKPLAY__MAX_CONCURRENT` | [`TrickplayConfig::max_concurrent`] |
//! | `MARINER_TRICKPLAY__FFMPEG_THREADS` | [`TrickplayConfig::ffmpeg_threads`] |
//! | `MARINER_TRICKPLAY__FILTER_THREADS` | [`TrickplayConfig::filter_threads`] |
//! | `MARINER_TRICKPLAY__HWACCEL_TIME_BUDGET_SECS` | [`TrickplayConfig::hwaccel_time_budget_secs`] |
//! | `MARINER_TRICKPLAY__HWACCEL_RECOVERY_GRACE_SECS` | [`TrickplayConfig::hwaccel_recovery_grace_secs`] |
//! | `MARINER_TRICKPLAY__ENABLED` | [`TrickplayConfig::enabled`] |
//! | `MARINER_IMAGES__CACHE_DIR` | [`ImagesConfig::cache_dir`] |
//! | `MARINER_IMAGES__ENABLED` | [`ImagesConfig::enabled`] |
//! | `MARINER_IMAGES__MAX_CONCURRENT_DOWNLOADS` | [`ImagesConfig::max_concurrent_downloads`] |
//! | `MARINER_IMAGES__MAX_CACHE_MB` | [`ImagesConfig::max_cache_mb`] |
//! | `MARINER_IMAGES__PREFETCH` | [`ImagesConfig::prefetch`] |
//!
//! # Example
//!
//! ```toml
//! # mariner.toml
//! [server]
//! bind_address = "0.0.0.0"
//! port = 7797
//!
//! [database]
//! path = "./data/mariner.db"
//!
//! [logging]
//! format = "text"
//!
//! libraries = ["/media/movies", "/media/tv"]
//! log_level = "info"
//! ```

use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use thiserror::Error;

/// Serialises access to environment variables so that parallel test threads
/// don't race on `env::set_var` / `env::remove_var`, which is documented as
/// unsafe in a multi-threaded context.
///
/// Shared by every module that mutates env vars in tests (config.rs and
/// config_store.rs) — one lock, one mutator at a time.
#[cfg(test)]
pub(crate) static ENV_LOCK: std::sync::LazyLock<std::sync::Mutex<()>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(()));

/// Environment-variable separator for list-valued config fields.
/// `trusted_proxies` is comma-separated (`;` would conflict with the
/// existing `MARINER_LIBRARIES` convention).
const LIST_SEPARATOR: char = ',';

// ---------------------------------------------------------------------------
// Log level
// ---------------------------------------------------------------------------

/// Log verbosity level.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Trace,
    Debug,
    #[default]
    Info,
    Warn,
    Error,
}

impl FromStr for LogLevel {
    type Err = ConfigError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "trace" => Ok(Self::Trace),
            "debug" => Ok(Self::Debug),
            "info" => Ok(Self::Info),
            "warn" => Ok(Self::Warn),
            "error" => Ok(Self::Error),
            _ => Err(ConfigError::InvalidEnvVar {
                key: "MARINER_LOG_LEVEL".into(),
                value: s.to_string(),
                detail: "expected one of: trace, debug, info, warn, error".into(),
            }),
        }
    }
}

impl LogLevel {
    /// The level as a lowercase `tracing`/`RUST_LOG`-compatible string.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trace => "trace",
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }
}

impl std::fmt::Display for LogLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

// ---------------------------------------------------------------------------
// Log format
// ---------------------------------------------------------------------------

/// Log output format.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LogFormat {
    /// Human-readable lines with optional ANSI colours (best for a terminal).
    #[default]
    Text,
    /// One structured JSON object per line (best for Docker / log collectors).
    Json,
}

impl FromStr for LogFormat {
    type Err = ConfigError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "text" => Ok(Self::Text),
            "json" => Ok(Self::Json),
            _ => Err(ConfigError::InvalidEnvVar {
                key: "MARINER_LOGGING__FORMAT".into(),
                value: s.to_string(),
                detail: "expected one of: text, json".into(),
            }),
        }
    }
}

impl LogFormat {
    /// The format as a lowercase string.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Json => "json",
        }
    }
}

impl std::fmt::Display for LogFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

// ---------------------------------------------------------------------------
// Sub-config structs
// ---------------------------------------------------------------------------

/// Server binding and remote-access configuration.
///
/// Controls the address, port, TLS, and reverse-proxy behaviour of the
/// HTTP server.  Fields related to remote access (TLS, trusted proxies,
/// public URL) are all optional — omitting them keeps the simple
/// plain-HTTP loopback default.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ServerConfig {
    /// IP address to bind to.
    ///
    /// Default: `127.0.0.1` (loopback only — safe for development and
    /// single-user setups; change to `0.0.0.0` for network-wide access).
    #[serde(default = "default_bind_address")]
    pub bind_address: IpAddr,

    /// TCP port to listen on.
    ///
    /// Default: `7797`. Change if port collision is a concern.
    #[serde(default = "default_port")]
    pub port: u16,

    /// Server display name — shown in the admin panel and API responses.
    ///
    /// Default: `Mariner`. Runtime-editable (hot).
    /// Environment variable: `MARINER_SERVER__NAME`
    #[serde(default = "default_server_name")]
    pub name: String,

    // ── Remote access ─────────────────────────────────────────
    /// Path to a PEM-encoded TLS certificate file.
    ///
    /// When **both** `tls_cert_path` and `tls_key_path` are set the
    /// server binds with HTTPS (rustls).  Setting only one of the pair
    /// is a configuration error.
    ///
    /// Default: `None` (plain HTTP).
    /// Environment variable: `MARINER_SERVER__TLS_CERT_PATH`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls_cert_path: Option<PathBuf>,

    /// Path to a PEM-encoded TLS private key file.
    ///
    /// Must be paired with `tls_cert_path` — see above.
    ///
    /// Default: `None` (plain HTTP).
    /// Environment variable: `MARINER_SERVER__TLS_KEY_PATH`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls_key_path: Option<PathBuf>,

    /// IP addresses of reverse proxies whose `X-Forwarded-*` headers
    /// are trusted.
    ///
    /// When a request arrives from one of these IPs the server resolves
    /// the real client IP, original scheme, and original host from the
    /// forwarded headers.  Headers from any other IP are silently
    /// ignored (secure-by-default).
    ///
    /// Default: empty (no forwarded headers are trusted).
    /// Environment variable: `MARINER_SERVER__TRUSTED_PROXIES`
    ///   (comma-separated IPs, e.g. `10.0.0.1,172.16.0.1`)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trusted_proxies: Vec<IpAddr>,

    /// Externally-visible base URL of this server.
    ///
    /// Used to construct absolute URLs in API responses (stream URLs,
    /// poster URLs, OIDC redirect URIs, …).  When `None` the server
    /// falls back to the connection-level information.
    ///
    /// Default: `None`.
    /// Environment variable: `MARINER_SERVER__PUBLIC_URL`
    ///
    /// Example: `"https://media.example.com"`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_url: Option<String>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind_address: default_bind_address(),
            port: default_port(),
            name: default_server_name(),
            tls_cert_path: None,
            tls_key_path: None,
            trusted_proxies: Vec::new(),
            public_url: None,
        }
    }
}

fn default_server_name() -> String {
    "Mariner".to_owned()
}

fn default_bind_address() -> IpAddr {
    IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))
}

const fn default_port() -> u16 {
    7797
}

/// Database configuration.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DatabaseConfig {
    /// Path to the main SQLite database file.
    ///
    /// Default: `./data/mariner.db` — a relative path under `data/` in the
    /// current working directory. Absolute paths are also accepted.
    #[serde(default = "default_database_path")]
    pub path: PathBuf,

    /// Path to the activity-feed / events database file.
    ///
    /// The activity_feed table lives in its own SQLite file to eliminate the
    /// most frequent colliding writer (ActivityFeedSubscriber fires 4+ INSERTs
    /// per scan). See `docs/plans/write-actor.md` §7.
    ///
    /// Default: `./data/events.db`
    #[serde(default = "default_events_path")]
    pub events_path: PathBuf,

    /// Directory where database backups are written.
    ///
    /// Created on first use; the default `./data/backups` only works because
    /// `./data` already holds the DB. Runtime-editable? No — file/env only.
    ///
    /// Default: `./data/backups`
    /// Environment variable: `MARINER_DATABASE__BACKUPS_DIR`
    #[serde(default = "default_backups_dir")]
    pub backups_dir: PathBuf,
}

impl Default for DatabaseConfig {
    fn default() -> Self {
        Self {
            path: default_database_path(),
            events_path: default_events_path(),
            backups_dir: default_backups_dir(),
        }
    }
}

fn default_database_path() -> PathBuf {
    PathBuf::from("./data/mariner.db")
}

fn default_events_path() -> PathBuf {
    PathBuf::from("./data/events.db")
}

fn default_backups_dir() -> PathBuf {
    PathBuf::from("./data/backups")
}

/// Logging configuration.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LoggingConfig {
    /// Log output format — `text` (human-readable, ANSI colours) or `json`
    /// (one structured object per line, for Docker / log collectors).
    #[serde(default)]
    pub format: LogFormat,

    /// Optional path to a log file. When set, logs are **also** written to
    /// this file (daily rotation, `mariner.log.<date>`) in addition to
    /// stderr. The parent directory is created if missing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<PathBuf>,
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            format: LogFormat::Text,
            file: None,
        }
    }
}

/// Offline download configuration.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DownloadsConfig {
    /// Directory where transcoded download files are cached.
    ///
    /// Each download gets its own file under this root (`{download_id}.mp4`).
    /// Files are cleaned up when the TTL expires.
    ///
    /// Default: `./data/downloads`.
    #[serde(default = "default_downloads_cache_dir")]
    pub cache_dir: PathBuf,

    /// Time-to-live for cached download files in seconds.
    ///
    /// After this many seconds, the download record and its cached file
    /// are eligible for cleanup. The default is 24 hours (86400 seconds).
    ///
    /// Default: `86400` (24 hours).
    #[serde(default = "default_downloads_ttl")]
    pub ttl_seconds: u64,
}

impl Default for DownloadsConfig {
    fn default() -> Self {
        Self {
            cache_dir: default_downloads_cache_dir(),
            ttl_seconds: default_downloads_ttl(),
        }
    }
}

fn default_downloads_cache_dir() -> PathBuf {
    PathBuf::from("./data/downloads")
}

const fn default_downloads_ttl() -> u64 {
    86400
}

/// Subtitle configuration.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SubtitlesConfig {
    /// Directory where extracted/converted subtitle files are cached.
    ///
    /// Extracted embedded tracks and WebVTT conversions are written here on
    /// first request and reused thereafter — never into the media directory
    /// itself. The per-item subdirectory structure is created on demand.
    ///
    /// Default: `./data/subtitles`.
    #[serde(default = "default_subtitles_cache_dir")]
    pub cache_dir: PathBuf,
}

impl Default for SubtitlesConfig {
    fn default() -> Self {
        Self {
            cache_dir: default_subtitles_cache_dir(),
        }
    }
}

fn default_subtitles_cache_dir() -> PathBuf {
    PathBuf::from("./data/subtitles")
}

/// HLS adaptive-bitrate streaming configuration.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct HlsConfig {
    /// Directory where HLS segments and playlists are cached per session.
    ///
    /// Each playback session gets its own subdirectory under this root.
    /// Directories are cleaned up when the session expires per
    /// `segment_ttl_seconds`.
    ///
    /// Default: `./data/hls`.
    #[serde(default = "default_hls_cache_dir")]
    pub cache_dir: PathBuf,

    /// Time-to-live for HLS segment directories in seconds.
    ///
    /// After this many seconds of inactivity (no segment/playlist request),
    /// the session directory is eligible for cleanup. The default is one hour.
    ///
    /// Default: `3600` (1 hour).
    #[serde(default = "default_hls_segment_ttl")]
    pub segment_ttl_seconds: u64,

    /// How many HLS transcode sessions may run at once (the single-transcode
    /// slot). Each session is one ffmpeg process encoding the full rendition
    /// ladder (1080p/720p/480p), so raising this multiplies CPU load — tune
    /// for the host. The player keeps one session per tab; extra tabs queue
    /// until a slot frees (503 `Busy`, which the client retries).
    ///
    /// Default: `1`.
    #[serde(default = "default_hls_max_concurrent_sessions")]
    pub max_concurrent_sessions: usize,

    /// Per-user cap on concurrent HLS transcode sessions, independent of the
    /// global [`max_concurrent_sessions`](Self::max_concurrent_sessions).
    ///
    /// Without it, a single user could open many tabs/devices (each with its
    /// own `client_session_id`) and hold every global slot, starving other
    /// users of the transcode pool. Completed sessions release their slot, so
    /// the cap counts live transcodes only.
    ///
    /// Default: `1`.
    #[serde(default = "default_hls_max_sessions_per_user")]
    pub max_sessions_per_user: usize,

    /// How long a paused player may go without requesting a segment before
    /// the transcode is suspended (SIGSTOP). Playlist polls don't count —
    /// only `.ts` segment requests keep the grace alive.
    ///
    /// Default: `20` (seconds).
    #[serde(default = "default_hls_pause_grace")]
    pub pause_grace_seconds: u64,

    /// How long a session (live or completed) may go without any request
    /// before its transcode is killed and the session dir removed. Replaces
    /// the old hardcoded 180 s idle timeout — completed sessions are reaped
    /// after this grace instead of lingering until the TTL cleanup.
    ///
    /// Default: `180` (seconds).
    #[serde(default = "default_hls_teardown_grace")]
    pub teardown_grace_seconds: u64,

    /// Whether the HLS ladder keeps frames on the GPU end-to-end (Fix F):
    /// `-hwaccel_output_format vaapi` + `scale_vaapi` per tier, no download →
    /// CPU scale → `hwupload` round-trip. Only applies to VAAPI; a GPU-ladder
    /// session that fails at startup falls back to the CPU chain, then
    /// software. Requires a restart to apply.
    ///
    /// Default: `true`.
    #[serde(default = "default_hls_full_gpu_ladder")]
    pub full_gpu_ladder: bool,

    /// Source audio codecs whose bitstream the HLS ladder copies into every
    /// variant instead of re-encoding to 128k AAC stereo (`-c:a copy`, WI-6 /
    /// MAR-127) — preserves 5.1 ac3/eac3 where the client can play it. The
    /// TS muxer carries ac3/eac3 and the auto-generated master playlist's
    /// `CODECS` attribute reflects the real codec. dts/truehd stay AAC (no
    /// browser MSE support; TrueHD can't mux to TS). Comma-separated in the
    /// env var. Requires a restart to apply.
    ///
    /// Default: **empty (passthrough OFF)** since Issue 12 — desktop Chrome's
    /// MSE has no AC-3 decode path, so an ac3/eac3 whitelist makes hls.js
    /// filter out every variant (endless loading). Set it (e.g. `ac3,eac3`)
    /// only for clients that can carry the bitstream (Safari, TV apps).
    #[serde(default = "default_hls_audio_passthrough_codecs")]
    pub audio_passthrough_codecs: Vec<String>,

    /// The HLS ladder's output video codec (WI-7 / MAR-128): `h264` (the
    /// always-available default), `hevc`, or `av1`. HEVC/AV1 are hardware-only
    /// — the artifact's software HEVC/AV1 encoders are far too slow for a live
    /// ladder — and are verified with a per-codec probe at startup; a
    /// mechanism that can't encode the selected codec (e.g. AV1 on the NAS's
    /// VCN-2, or HEVC on a V4L2M2M box) falls back to the H.264 ladder.
    /// Requires a restart to apply.
    ///
    /// Default: `"h264"`.
    #[serde(default = "default_hls_output_video_codec")]
    pub output_video_codec: String,
}

impl Default for HlsConfig {
    fn default() -> Self {
        Self {
            cache_dir: default_hls_cache_dir(),
            segment_ttl_seconds: default_hls_segment_ttl(),
            max_concurrent_sessions: default_hls_max_concurrent_sessions(),
            max_sessions_per_user: default_hls_max_sessions_per_user(),
            pause_grace_seconds: default_hls_pause_grace(),
            teardown_grace_seconds: default_hls_teardown_grace(),
            full_gpu_ladder: default_hls_full_gpu_ladder(),
            audio_passthrough_codecs: default_hls_audio_passthrough_codecs(),
            output_video_codec: default_hls_output_video_codec(),
        }
    }
}

fn default_hls_cache_dir() -> PathBuf {
    PathBuf::from("./data/hls")
}

const fn default_hls_segment_ttl() -> u64 {
    3600
}

const fn default_hls_pause_grace() -> u64 {
    20
}

const fn default_hls_teardown_grace() -> u64 {
    180
}

const fn default_hls_full_gpu_ladder() -> bool {
    true
}

/// Source audio codecs the HLS ladder copies instead of re-encoding to AAC
/// (WI-6 / MAR-127). EMPTY by default since Issue 12: ac3/eac3 passthrough
/// is unplayable on desktop Chrome (MSE has no AC-3), so the feature is
/// opt-in for clients that can carry the bitstream (Safari, TV apps).
fn default_hls_audio_passthrough_codecs() -> Vec<String> {
    Vec::new()
}

fn default_hls_output_video_codec() -> String {
    "h264".to_owned()
}

const fn default_hls_max_concurrent_sessions() -> usize {
    1
}

const fn default_hls_max_sessions_per_user() -> usize {
    1
}

/// mkv→fMP4 remux (Direct Stream) configuration (WI-5 / MAR-119).
///
/// Sources whose codecs the browser can play but whose container it can't
/// (e.g. h264/aac in matroska) are remuxed — `-c copy`, no re-encode — into a
/// fragmented MP4 that is cached on disk and served through the same Range
/// machinery as direct play.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct RemuxConfig {
    /// Directory where remuxed fMP4 files are cached, one subdirectory per
    /// media item (`<item_id>/<mtime>-<size>.mp4` — the key encodes the
    /// source file identity so a changed file gets a fresh remux).
    ///
    /// Default: `./data/remux`.
    #[serde(default = "default_remux_cache_dir")]
    pub cache_dir: PathBuf,

    /// How many remux subprocesses may run at once. A remux is mux-only
    /// (`-c copy`) — far cheaper than a transcode — but it still reads the
    /// whole source file, so an unbounded count would thrash disk I/O.
    ///
    /// Default: `2`.
    #[serde(default = "default_remux_max_concurrent")]
    pub max_concurrent: usize,

    /// Time-to-live for cached remux files in seconds. A remuxed fMP4 is a
    /// pure function of the source file (keyed by mtime+size), so staleness
    /// is detected on write; this TTL is the second-line eviction that keeps
    /// the cache from growing without bound (~1× the source size per file).
    /// The background cleanup task removes files older than this on a half-TTL
    /// cadence.
    ///
    /// Default: `604800` (7 days).
    #[serde(default = "default_remux_ttl_seconds")]
    pub ttl_seconds: u64,
}

impl Default for RemuxConfig {
    fn default() -> Self {
        Self {
            cache_dir: default_remux_cache_dir(),
            max_concurrent: default_remux_max_concurrent(),
            ttl_seconds: default_remux_ttl_seconds(),
        }
    }
}

fn default_remux_cache_dir() -> PathBuf {
    PathBuf::from("./data/remux")
}

const fn default_remux_max_concurrent() -> usize {
    2
}

const fn default_remux_ttl_seconds() -> u64 {
    604_800
}

/// Hardware-acceleration selection for one direction (encoding or decoding).
///
/// The admin UI exposes this as one row: an enabled toggle plus a driver
/// dropdown listing the **detected** devices ([`crate::hardware::detect_devices`]),
/// so the user picks a GPU by name and Mariner resolves the device index — the
/// raw index is never exposed. `device` stores the stable id
/// `"<mechanism>:<index>"` (e.g. `"nvenc:0"`, `"vaapi:1"`).
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct HardwareAccelSelection {
    /// Whether hardware acceleration is enabled for this direction. When
    /// false the operation always runs in software.
    ///
    /// Default: `true` (auto-detect — the historical behaviour).
    #[serde(default = "default_true")]
    pub enabled: bool,

    /// The selected device id: `"none"` (auto-detect — Mariner probes the
    /// candidate mechanisms at startup and picks the first that passes) or
    /// `"<mechanism>:<index>"` for a specific detected device.
    ///
    /// Default: `"none"` (auto-detect).
    #[serde(default = "default_hardware_device")]
    pub device: String,
}

/// Unified hardware-acceleration configuration (the `[hardware]` section).
///
/// One block owns every accelerated operation in Mariner: hardware encoding
/// (HLS ladder, direct transcode) is [`encoding`](Self::encoding), hardware
/// decoding (trickplay sprite generation) is [`decoding`](Self::decoding).
/// There is no per-feature hwaccel config anymore — features read their
/// direction's selection, so a single admin block controls the whole server.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct HardwareConfig {
    /// Hardware-accelerated encoding (HLS ladder + direct transcode).
    #[serde(default)]
    pub encoding: HardwareAccelSelection,

    /// Hardware-accelerated decoding (trickplay sprite generation).
    #[serde(default)]
    pub decoding: HardwareAccelSelection,

    /// When true Mariner probes the selected mechanisms once at startup and
    /// only enables them if the probe passes (init-level, not just "compiled
    /// in"). Default: `true`.
    #[serde(default = "default_true")]
    pub probe: bool,
}

fn default_hardware_device() -> String {
    "none".into()
}

impl Default for HardwareAccelSelection {
    fn default() -> Self {
        Self {
            enabled: default_true(),
            device: default_hardware_device(),
        }
    }
}

impl Default for HardwareConfig {
    fn default() -> Self {
        Self {
            encoding: HardwareAccelSelection::default(),
            decoding: HardwareAccelSelection::default(),
            probe: default_true(),
        }
    }
}

/// Trickplay scrubbing thumbnails configuration.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TrickplayConfig {
    #[serde(default = "default_trickplay_cache_dir")]
    pub cache_dir: PathBuf,
    #[serde(default = "default_trickplay_interval")]
    pub interval_seconds: u32,
    #[serde(default = "default_trickplay_thumb_width")]
    pub thumb_width: u32,
    #[serde(default = "default_trickplay_thumb_height")]
    pub thumb_height: u32,
    #[serde(default = "default_trickplay_tile_columns")]
    pub tile_columns: u32,
    #[serde(default = "default_trickplay_jpeg_quality")]
    pub jpeg_quality: u32,
    #[serde(default = "default_trickplay_max_concurrent")]
    pub max_concurrent: usize,
    #[serde(default = "default_trickplay_ffmpeg_threads")]
    pub ffmpeg_threads: u32,
    #[serde(default = "default_trickplay_filter_threads")]
    pub filter_threads: u32,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Wall-clock budget (seconds) for one hardware-accelerated generation
    /// job. A hwaccel job that takes this long or longer is treated as
    /// pathologically slow: the circuit-breaker degrades the trickplay
    /// pipeline to software decode for the rest of the run (until restart or
    /// device change). `0` disables the slowness guard (hard failures still
    /// degrade). Applied at startup — changes need a restart.
    #[serde(default = "default_trickplay_hwaccel_time_budget")]
    pub hwaccel_time_budget_secs: u64,
    /// Auto-heal grace period (seconds) after a hwaccel degrade: once this
    /// elapses the circuit-breaker re-probes and re-arms even with an
    /// unchanged device set, so a transient driver/GPU hiccup can't stick
    /// trickplay on software decode forever (B1). `0` disables auto-heal
    /// (device-change re-arming only). Applied at startup — changes need a
    /// restart.
    #[serde(default = "default_trickplay_hwaccel_recovery_grace")]
    pub hwaccel_recovery_grace_secs: u64,
}

impl Default for TrickplayConfig {
    fn default() -> Self {
        Self {
            cache_dir: default_trickplay_cache_dir(),
            interval_seconds: default_trickplay_interval(),
            thumb_width: default_trickplay_thumb_width(),
            thumb_height: default_trickplay_thumb_height(),
            tile_columns: default_trickplay_tile_columns(),
            jpeg_quality: default_trickplay_jpeg_quality(),
            max_concurrent: default_trickplay_max_concurrent(),
            ffmpeg_threads: default_trickplay_ffmpeg_threads(),
            filter_threads: default_trickplay_filter_threads(),
            enabled: default_true(),
            hwaccel_time_budget_secs: default_trickplay_hwaccel_time_budget(),
            hwaccel_recovery_grace_secs: default_trickplay_hwaccel_recovery_grace(),
        }
    }
}

fn default_trickplay_cache_dir() -> PathBuf {
    PathBuf::from("./data/trickplay")
}

const fn default_trickplay_interval() -> u32 {
    10
}

const fn default_trickplay_thumb_width() -> u32 {
    320
}

const fn default_trickplay_thumb_height() -> u32 {
    180
}

const fn default_trickplay_tile_columns() -> u32 {
    10
}

const fn default_trickplay_jpeg_quality() -> u32 {
    3
}

const fn default_trickplay_max_concurrent() -> usize {
    2
}

const fn default_trickplay_ffmpeg_threads() -> u32 {
    0
}

const fn default_trickplay_filter_threads() -> u32 {
    0
}

const fn default_true() -> bool {
    true
}

const fn default_false() -> bool {
    false
}

const fn default_trickplay_hwaccel_time_budget() -> u64 {
    60
}

const fn default_trickplay_hwaccel_recovery_grace() -> u64 {
    900
}

// ---------------------------------------------------------------------------
// Marker (skip intro/credits) configuration
// ---------------------------------------------------------------------------

/// Skip intro/credits markers configuration (MAR-045).
///
/// The embedded-chapter extraction (part of every probe) and the manual
/// admin override endpoints are always available when `enabled`; the
/// automatic cross-episode detection pipeline (phase 2A/2B) is built on the
/// same toggle — when disabled, markers endpoints return 503 (trickplay
/// convention).
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct MarkersConfig {
    /// Master switch. When `false`, the marker service is not constructed and
    /// the markers endpoints return 503 (same contract as trickplay).
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Automatic cross-episode intro/credits detection (phase 2). When
    /// `false`, only embedded chapters and manual markers exist.
    #[serde(default = "default_true")]
    pub auto_detect: bool,
    /// Analysis worker pool size (phase 2).
    #[serde(default = "default_markers_max_concurrent")]
    pub max_concurrent: usize,
    /// Intro scan window cap (seconds) — the analysis decodes at most the
    /// first `min(cap, duration × fraction)` seconds of each episode
    /// (phase 2A, prototype). 600 — corpus-tuned (B.11 follow-up): Example Title
    /// cold opens push the intro as far as 356 s (owner ground truth
    /// 2026-09-01: E06 05:56, E07 04:39, E08 05:38), and a 300 s window
    /// excluded/truncated exactly those episodes.
    #[serde(default = "default_markers_intro_window_seconds")]
    pub intro_scan_window_seconds: u32,
    /// Credits scan window cap (seconds), anchored at the episode end
    /// (phase 2A, prototype).
    #[serde(default = "default_markers_window_seconds")]
    pub credits_scan_window_seconds: u32,
    /// Window fraction — `window = min(cap, max(60, duration × fraction))`
    /// (phase 2A, prototype; only binds below 2× the cap, i.e. short-form
    /// content).
    #[serde(default = "default_markers_window_fraction")]
    pub intro_window_fraction: f64,
    #[serde(default = "default_markers_window_fraction")]
    pub credits_window_fraction: f64,
    /// Minimum episodes in a season for cross-episode detection (D-6).
    #[serde(default = "default_markers_min_episodes")]
    pub min_episodes_for_detection: u32,
    /// Fraction of *other* episodes that must agree for a position to count
    /// as consensus (D-6). Corpus-tuned (B.11): 0.5 — the class-1 fix showed
    /// 0.6 (5 of 8 votes on Example Title) exceeds the episodes that actually
    /// share fragile intro audio; 0.5 detects 5/8 there (E01–E05, verified
    /// E01–E03 exact) while the FP guards stay clean. The ratio scales with
    /// season size (Example Title: 6 of 12, 13/13 detected at conf 0.99).
    #[serde(default = "default_markers_consensus_ratio")]
    pub consensus_ratio: f64,
    /// Hamming bound for "the same second of audio" (re-encoded copies
    /// differ by a handful of fingerprint bits, never zero). Corpus-tuned
    /// (B.11): 12 sits at the class-1 fix's sweet spot — the 45-bit
    /// spectral-only hash scores 96% on acoustically-fragile shared intros
    /// (Example Title) and 2/53 on different content, where tolerance 8 on the
    /// old 47-bit hash missed the fragile intros entirely.
    #[serde(default = "default_markers_fingerprint_tolerance")]
    pub fingerprint_tolerance: u32,
    /// A window's recurring-segment clusters must together cover at least
    /// this fraction of the season's episodes to earn the intro/credits
    /// label (classification-stage prior, B.11 step 4 follow-up). Kills
    /// recurring non-intro content — a musical sting in 6/30 episodes is
    /// real repetition but not an intro. Corpus-confirmed (2026-09-01):
    /// Example Title's theme-music FP covers 6/30 = 20% (dropped), while real
    /// intros cover 100% (Example Title 8/8, Example Title 13/13) and variant splits keep
    /// full union coverage (7/12 + 5/12 = 100%).
    #[serde(default = "default_markers_min_season_coverage")]
    pub min_season_coverage: f64,
    /// Hard ceiling on automatic retries of failed analysis (D-7). Past it,
    /// the show stays `failed` and is surfaced via the status route.
    #[serde(default = "default_markers_max_analysis_attempts")]
    pub max_analysis_attempts: u32,
    /// Exponential backoff base (seconds) for failed-analysis retries (D-7).
    #[serde(default = "default_markers_backoff_base")]
    pub analysis_backoff_base_seconds: u64,
    /// Structural credits detection (addendum D-11..D-17): a single-episode
    /// black-frame detector for credits whose music is episode-specific and
    /// therefore invisible to audio consensus. Runs for EVERY episode and its
    /// verdict is FUSED with the audio one per episode (D-11 amendment) —
    /// neither signal unconditionally wins.
    #[serde(default = "default_true")]
    pub auto_detect_structural: bool,
    /// Minimum sustained black-run length (seconds) inside the credits window
    /// for a structural marker. Corpus-tuned (B.12.5): 25 s sits between the
    /// longest measured narrative fade (Example Title, 23 s) and the shortest real
    /// outro (Example Title E24, 27 s; Example Title runs 27–54 s; Example Title 86–113 s).
    /// The end-anchor gate (`structural_end_anchor_seconds`) rejects long runs
    /// deep inside the window that pass this gate.
    #[serde(default = "default_structural_min_run_seconds")]
    pub structural_min_run_seconds: u32,
    /// A structural black run qualifies only when it ends within this many
    /// seconds of the file end. Kills the class of false positives the length
    /// gate can't: short narrative fades positioned deep inside the credits
    /// window (corpus B.12.5: Example Title E36's 10 s fade sits 162 s from EOF;
    /// real credits end ≤ ~104 s from EOF, including Example Title's color-card tail).
    #[serde(default = "default_structural_end_anchor_seconds")]
    pub structural_end_anchor_seconds: u32,
    /// Black-frame sampling rate (fps) for the structural pass — resource /
    /// precision tradeoff (D-15).
    #[serde(default = "default_structural_scan_fps")]
    pub structural_scan_fps: f64,
    /// Whether silence detection narrows the black-frame search start (D-14:
    /// a hint, never a requirement — credits with background music are the
    /// common case). Default OFF: the silence pass is an extra ffmpeg decode
    /// (~0.3–0.5 s/episode) that never fired on the ~120-episode corpus — the
    /// end-anchored blackdetect + end-anchor gate make it redundant.
    #[serde(default = "default_false")]
    pub structural_use_silence_hint: bool,
    /// ffmpeg `blackdetect` picture-black ratio threshold — the PHASE-1
    /// existence gate (D-16 two-tier). Corpus measurement 2026-09-02:
    /// relaxing to 0.80 was tried for text-over-black credits (the Example Title
    /// shape) and REVERTED — real Example Title typography is below 80 % black
    /// (still missed) while Example Title's dark pre-credits scenes sit at
    /// 80–90 % (runs extended ~175 s early). The black-ratio signal cannot
    /// separate the two classes; text-over-black needs a content
    /// discriminator, not a threshold. 0.90 stays: it covers full credits
    /// and keeps dark scenes out.
    #[serde(default = "default_blackdetect_pic_th")]
    pub blackdetect_pic_th: f64,
    /// ffmpeg `blackdetect` picture-black ratio threshold for the START-
    /// REFINEMENT probe (D-16 two-tier): stays strict (0.90) because the
    /// backward chain is where dark non-credits scenes previously chained in
    /// (Example Title E08, Example Title E10, Example Title E23/E27). Phase 1 may be relaxed; the
    /// chain must not be.
    #[serde(default = "default_blackdetect_refine_pic_th")]
    pub blackdetect_refine_pic_th: f64,
    /// ffmpeg `blackdetect` per-pixel threshold (D-16).
    #[serde(default = "default_blackdetect_pix_th")]
    pub blackdetect_pix_th: f64,
}

impl Default for MarkersConfig {
    fn default() -> Self {
        Self {
            enabled: default_true(),
            auto_detect: default_true(),
            max_concurrent: default_markers_max_concurrent(),
            intro_scan_window_seconds: default_markers_intro_window_seconds(),
            credits_scan_window_seconds: default_markers_window_seconds(),
            intro_window_fraction: default_markers_window_fraction(),
            credits_window_fraction: default_markers_window_fraction(),
            min_episodes_for_detection: default_markers_min_episodes(),
            consensus_ratio: default_markers_consensus_ratio(),
            fingerprint_tolerance: default_markers_fingerprint_tolerance(),
            min_season_coverage: default_markers_min_season_coverage(),
            max_analysis_attempts: default_markers_max_analysis_attempts(),
            analysis_backoff_base_seconds: default_markers_backoff_base(),
            auto_detect_structural: default_true(),
            structural_min_run_seconds: default_structural_min_run_seconds(),
            structural_end_anchor_seconds: default_structural_end_anchor_seconds(),
            structural_scan_fps: default_structural_scan_fps(),
            structural_use_silence_hint: default_false(),
            blackdetect_pic_th: default_blackdetect_pic_th(),
            blackdetect_refine_pic_th: default_blackdetect_refine_pic_th(),
            blackdetect_pix_th: default_blackdetect_pix_th(),
        }
    }
}

const fn default_markers_max_concurrent() -> usize {
    2
}

const fn default_markers_window_seconds() -> u32 {
    300
}

const fn default_markers_intro_window_seconds() -> u32 {
    600
}

const fn default_markers_window_fraction() -> f64 {
    0.5
}

const fn default_markers_min_episodes() -> u32 {
    3
}

const fn default_markers_consensus_ratio() -> f64 {
    0.5
}

const fn default_markers_fingerprint_tolerance() -> u32 {
    12
}

const fn default_markers_min_season_coverage() -> f64 {
    0.5
}

const fn default_markers_max_analysis_attempts() -> u32 {
    5
}

const fn default_markers_backoff_base() -> u64 {
    3600
}

const fn default_structural_min_run_seconds() -> u32 {
    25
}

const fn default_structural_end_anchor_seconds() -> u32 {
    120
}

const fn default_structural_scan_fps() -> f64 {
    1.0
}

/// 0.90 — the corpus-validated value: covers full credits, keeps dark scenes
/// out. 0.80 was measured and rejected (2026-09-02): admits Example Title's
/// dark pre-credits scenes, still misses real Example Title text-over-black.
const fn default_blackdetect_pic_th() -> f64 {
    0.90
}

/// The strict threshold for the start-refinement chain — the backward chain
/// is where dark non-credits scenes previously chained in (Example Title E08, Example Title
/// E10, Example Title E23/E27), so it stays at 0.90 even if phase 1 is ever relaxed
/// again.
const fn default_blackdetect_refine_pic_th() -> f64 {
    0.90
}

const fn default_blackdetect_pix_th() -> f64 {
    0.10
}

// ---------------------------------------------------------------------------
// Image cache configuration
// ---------------------------------------------------------------------------

/// Artwork image cache configuration (ADR-068).
///
/// Mariner serves artwork (posters, backdrops, stills) through a local
/// fetch-through cache instead of hotlinking provider CDNs: the DB keeps the
/// origin URLs (source of truth) and the cache dir holds derived files at
/// `{cache_dir}/{owner_id}/{kind}`. The cache fills on first request through
/// the image proxy route and (when `prefetch` is enabled) at enrichment time.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ImagesConfig {
    /// Directory where cached artwork files live.
    ///
    /// Deterministic per-owner layout: `{cache_dir}/{item|show|season id}/{kind}`
    /// — one directory per item, so cleanup is one `remove_dir_all` (the
    /// `CacheCleaner` removes it on item/library delete).
    ///
    /// Default: `./data/images`.
    #[serde(default = "default_images_cache_dir")]
    pub cache_dir: PathBuf,

    /// Master switch for the local image cache.
    ///
    /// When `true` (default) the image routes serve cached bytes and fill
    /// themselves on miss. When `false` the routes redirect to the origin URL
    /// and DTOs keep returning provider URLs untouched — hotlink behaviour.
    ///
    /// Default: `true`.
    #[serde(default = "default_true")]
    pub enabled: bool,

    /// Cap on concurrent origin fetches (proxy misses + prefetch) — a small
    /// semaphore so a burst of cache misses can't hammer provider CDNs.
    ///
    /// Default: `8`.
    #[serde(default = "default_images_max_concurrent")]
    pub max_concurrent_downloads: usize,

    /// Eviction budget for the image cache in megabytes.
    ///
    /// `ImageMaintenance` (the `MaintenanceTask` behind the cache) evicts
    /// oldest-cached files past this cap. `0` disables size-based eviction.
    ///
    /// Default: `2048` (2 GiB).
    #[serde(default = "default_images_max_cache_mb")]
    pub max_cache_mb: u64,

    /// Whether enrichment prefetches artwork into the cache.
    ///
    /// When `true` (default), newly enriched items have their poster/backdrop
    /// downloaded right after the metadata write, so the UI is offline-safe
    /// from first render instead of waiting for the first view to fill the
    /// cache.
    ///
    /// Default: `true`.
    #[serde(default = "default_true")]
    pub prefetch: bool,
}

impl Default for ImagesConfig {
    fn default() -> Self {
        Self {
            cache_dir: default_images_cache_dir(),
            enabled: default_true(),
            max_concurrent_downloads: default_images_max_concurrent(),
            max_cache_mb: default_images_max_cache_mb(),
            prefetch: default_true(),
        }
    }
}

fn default_images_cache_dir() -> PathBuf {
    PathBuf::from("./data/images")
}

const fn default_images_max_concurrent() -> usize {
    8
}

const fn default_images_max_cache_mb() -> u64 {
    2048
}

// ---------------------------------------------------------------------------
// Enrichment configuration
// ---------------------------------------------------------------------------

/// Enrichment pipeline configuration.
///
/// Controls the metadata enrichment phase of library scans: concurrency,
/// timeouts, technical probing, and provider language.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct EnrichmentConfig {
    /// Maximum number of concurrent `enrich_item` calls that can hold a
    /// queue permit. Provider-level rate limiting (per-provider `RateLimiter`
    /// in the gateway) still gates individual API calls — this controls
    /// how many concurrent enrichment operations can run. When the background
    /// worker pool is active (production), this is the number of persistent
    /// workers processing items end-to-end (metadata → probe → trickplay).
    /// Default: 1 (safe, serial — current behaviour).
    #[serde(default = "default_enrichment_max_concurrent")]
    pub max_concurrent: usize,

    /// Per-item timeout for metadata provider calls (search + fetch).
    /// After this many seconds, the item is marked failed and the loop
    /// continues. Default: 120.
    #[serde(default = "default_enrichment_per_item_timeout")]
    pub per_item_timeout_seconds: u64,

    /// Maximum number of concurrent ffprobe processes during the probe
    /// batch phase. Default: 8.
    #[serde(default = "default_enrichment_probe_max_concurrent")]
    pub probe_max_concurrent: usize,

    /// Per-file timeout for ffprobe (hung NFS mount / corrupt file guard).
    /// Default: 30 seconds.
    #[serde(default = "default_enrichment_probe_timeout")]
    pub probe_timeout_seconds: u64,

    /// Whether to run the technical probe phase (ffprobe) during enrichment.
    /// When false, codec/bitrate/resolution info is not collected.
    /// Default: true.
    #[serde(default = "default_true")]
    pub probe_enabled: bool,

    /// Language tag for metadata provider API calls (TMDb, Wikipedia).
    /// Controls the language of titles, overviews, genres, and cast names.
    /// Uses BCP 47 / IETF language tags: "en-US", "fr-FR", "de-DE", etc.
    /// Default: "en-US".
    #[serde(default = "default_metadata_language")]
    pub metadata_language: String,
}

impl Default for EnrichmentConfig {
    fn default() -> Self {
        Self {
            max_concurrent: default_enrichment_max_concurrent(),
            per_item_timeout_seconds: default_enrichment_per_item_timeout(),
            probe_max_concurrent: default_enrichment_probe_max_concurrent(),
            probe_timeout_seconds: default_enrichment_probe_timeout(),
            probe_enabled: default_true(),
            metadata_language: default_metadata_language(),
        }
    }
}

const fn default_enrichment_max_concurrent() -> usize {
    1
}

const fn default_enrichment_per_item_timeout() -> u64 {
    120
}

const fn default_enrichment_probe_max_concurrent() -> usize {
    8
}

const fn default_enrichment_probe_timeout() -> u64 {
    30
}

fn default_metadata_language() -> String {
    "en-US".into()
}

// ---------------------------------------------------------------------------
// Top-level config
// ---------------------------------------------------------------------------

/// Authentication session configuration.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AuthConfig {
    /// Session lifetime in hours. Sessions expire this long after creation
    /// (there's no sliding expiration in v1). Default: 72 (3 days).
    /// Environment variable: MARINER_AUTH__SESSION_EXPIRY_HOURS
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

/// OIDC (OpenID Connect) configuration. When `issuer_url` is set, the OIDC
/// login flow is enabled.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct OidcConfig {
    /// The OIDC provider's issuer URL (e.g. "https://accounts.google.com").
    /// The `/.well-known/openid-configuration` discovery document is fetched
    /// from this URL at startup. When not set, OIDC is disabled.
    /// Environment variable: MARINER_OIDC__ISSUER_URL
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issuer_url: Option<String>,

    /// OAuth 2.0 client ID — obtained when registering Mariner with the IdP.
    /// Required when `issuer_url` is set.
    /// Environment variable: MARINER_OIDC__CLIENT_ID
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,

    /// OAuth 2.0 client secret — keep this secret.
    /// Environment variable: MARINER_OIDC__CLIENT_SECRET
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,

    /// The redirect URI registered with the IdP. Must match exactly.
    /// Defaults to "http://localhost:7797/api/v1/auth/oidc/callback".
    /// Environment variable: MARINER_OIDC__REDIRECT_URI
    #[serde(
        default = "default_oidc_redirect_uri",
        skip_serializing_if = "String::is_empty"
    )]
    pub redirect_uri: String,

    /// When true, users who authenticate via OIDC for the first time are
    /// automatically provisioned as standard users (no libraries, not admin).
    /// When false, only users with an existing Mariner account linked to
    /// their OIDC identity can log in.
    /// Environment variable: MARINER_OIDC__AUTO_PROVISION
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

const fn default_oidc_auto_provision() -> bool {
    true
}

/// Activity-feed retention policy.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ActivityFeedConfig {
    /// Retention window for feed entries (days). Runtime-editable (hot — next
    /// prune run). Default: 30.
    #[serde(default = "default_activity_feed_retention_days")]
    pub retention_days: u32,
    /// Hard cap on stored feed entries. Runtime-editable (hot — next prune
    /// run). Default: 10 000.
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

/// Call [`Config::load`] to resolve all three layers and produce a final
/// [`Config`].
#[derive(Debug, Default, Clone, Deserialize, Serialize)]
pub struct Config {
    /// HTTP server binding.
    #[serde(default)]
    pub server: ServerConfig,

    /// One or more library root paths on the filesystem.
    ///
    /// May be empty — that is valid at startup; the scanner will validate
    /// that these paths exist on disk when it runs.
    #[serde(default)]
    pub libraries: Vec<PathBuf>,

    /// Database connection settings.
    #[serde(default)]
    pub database: DatabaseConfig,

    /// Log verbosity level.
    #[serde(default)]
    pub log_level: LogLevel,

    /// Log output configuration — format and optional file sink.
    #[serde(default)]
    pub logging: LoggingConfig,

    /// Offline download caching.
    #[serde(default)]
    pub downloads: DownloadsConfig,

    /// Subtitle extraction/conversion caching.
    #[serde(default)]
    pub subtitles: SubtitlesConfig,

    /// HLS adaptive-bitrate streaming configuration.
    #[serde(default)]
    pub hls: HlsConfig,

    /// mkv→fMP4 remux (Direct Stream) caching configuration.
    #[serde(default)]
    pub remux: RemuxConfig,

    /// Trickplay scrubbing thumbnails configuration.
    #[serde(default)]
    pub trickplay: TrickplayConfig,

    /// Skip intro/credits markers configuration (MAR-045).
    #[serde(default)]
    pub markers: MarkersConfig,

    /// Artwork image cache configuration (ADR-068).
    #[serde(default)]
    pub images: ImagesConfig,

    /// Unified hardware acceleration (HLS encode + trickplay decode)
    /// configuration.
    #[serde(default)]
    pub hardware: HardwareConfig,

    /// Authentication configuration: session policy.
    #[serde(default)]
    pub auth: AuthConfig,

    /// OIDC (OpenID Connect) configuration. When `issuer_url` is set,
    /// the OIDC login flow is enabled.
    #[serde(default)]
    pub oidc: OidcConfig,

    /// Enrichment pipeline configuration.
    #[serde(default)]
    pub enrichment: EnrichmentConfig,

    /// Activity-feed retention policy.
    #[serde(default)]
    pub activity_feed: ActivityFeedConfig,

    /// Provider gateway configuration.
    #[serde(default)]
    pub providers: ProvidersConfig,
}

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
    U64,
    U32,
    U8,
    Usize,
    Bool,
    LogLevel,
    LogFormat,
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
    /// (`source() == Env`).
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
            if is_output_codec_key(def.key) && crate::hardware::OutputCodec::parse(s).is_none() {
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
        SettingKind::U64 | SettingKind::U32 | SettingKind::U8 | SettingKind::Usize => {
            let n = value.as_u64().ok_or_else(|| err("expected an integer"))?;
            let (min, max): (u64, u64) = match def.key {
                "auth.session_expiry_hours" => (1, u64::MAX),
                "activity_feed.retention_days" => (1, 365),
                "activity_feed.max_rows" => (100, 1_000_000),
                "downloads.ttl_seconds" => (0, u64::MAX),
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
            crate::hardware::Mechanism::from_config(mech).is_some_and(|m| m.is_active())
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
/// must parse through [`crate::hardware::OutputCodec`] (h264/hevc/av1).
pub fn is_output_codec_key(key: &str) -> bool {
    key == "hls.output_video_codec"
}

/// Look up an editable setting definition by its dotted key.
pub fn find_setting_def(key: &str) -> Option<&'static SettingDef> {
    EDITABLE_SETTINGS.iter().find(|d| d.key == key)
}

// ---------------------------------------------------------------------------
// Provider configuration types
// ---------------------------------------------------------------------------

/// Per-library-type provider pipeline configuration.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct ProvidersConfig {
    #[serde(default)]
    pub movie: LibraryProviderConfig,
    #[serde(default)]
    pub tv: LibraryProviderConfig,
    #[serde(default)]
    pub music: LibraryProviderConfig,
}

impl ProvidersConfig {
    /// Apply environment variable overrides. Call after deserialization.
    pub fn finalize(&mut self) {
        self.apply_env_overrides();
    }

    fn apply_env_overrides(&mut self) {
        use crate::models::LibraryType;
        let overrides: &[(&str, &str)] = &[
            ("tmdb", "MARINER_PROVIDERS__TMDB__KEY"),
            ("tvdb", "MARINER_PROVIDERS__TVDB__KEY"),
        ];
        for (name, env_key) in overrides {
            if let Ok(val) = std::env::var(env_key) {
                for lt in [LibraryType::Movie, LibraryType::Tv, LibraryType::Music] {
                    // Materialize the default pipeline first: `effective` returns
                    // `builtin_defaults` when the raw lists are empty, and the env
                    // key must land on the providers the server actually builds.
                    // Otherwise a bare `MARINER_PROVIDERS__TMDB__KEY` (no
                    // mariner.toml) is applied to an empty list and silently
                    // dropped when `effective` substitutes the defaults.
                    let mut cfg = self.effective(&lt);
                    for entry in &mut cfg.match_providers {
                        if entry.name == *name {
                            entry.key = Some(val.clone());
                        }
                    }
                    let target = match lt {
                        LibraryType::Movie => &mut self.movie,
                        LibraryType::Tv => &mut self.tv,
                        LibraryType::Music => &mut self.music,
                        _ => unreachable!(),
                    };
                    *target = cfg;
                }
            }
        }
    }

    /// Get the effective pipeline for a library type. Uses defaults if empty.
    pub fn effective(&self, lt: &crate::models::LibraryType) -> LibraryProviderConfig {
        use crate::models::LibraryType;
        let raw = match lt {
            LibraryType::Movie => &self.movie,
            LibraryType::Tv => &self.tv,
            LibraryType::Music => &self.music,
            _ => return LibraryProviderConfig::default(),
        };
        if !raw.match_providers.is_empty()
            || !raw.field_enrichers.is_empty()
            || !raw.artwork_fetchers.is_empty()
        {
            raw.clone()
        } else {
            Self::builtin_defaults(*lt)
        }
    }

    /// Hardcoded default provider pipelines.
    pub fn builtin_defaults(lt: crate::models::LibraryType) -> LibraryProviderConfig {
        use crate::models::LibraryType;
        let e = |name: &str| ProviderEntry {
            name: name.to_string(),
            key: None,
            kind: None,
        };
        let w = || e("wikipedia");
        match lt {
            LibraryType::Movie => LibraryProviderConfig {
                match_providers: vec![e("tmdb"), e("tvdb")],
                field_enrichers: vec![w()],
                artwork_fetchers: vec![],
            },
            LibraryType::Tv => LibraryProviderConfig {
                match_providers: vec![e("tvdb"), e("tmdb")],
                field_enrichers: vec![w()],
                artwork_fetchers: vec![],
            },
            LibraryType::Music => LibraryProviderConfig {
                match_providers: vec![e("musicbrainz"), e("itunes")],
                field_enrichers: vec![w()],
                artwork_fetchers: vec![],
            },
            _ => LibraryProviderConfig::default(),
        }
    }
}

/// Provider configuration for a single library type.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct LibraryProviderConfig {
    #[serde(default)]
    pub match_providers: Vec<ProviderEntry>,
    #[serde(default)]
    pub field_enrichers: Vec<ProviderEntry>,
    #[serde(default)]
    pub artwork_fetchers: Vec<ProviderEntry>,
}

/// A single provider entry.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ProviderEntry {
    pub name: String,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
}

// ---------------------------------------------------------------------------
// Error type
// ---------------------------------------------------------------------------

/// Errors that can occur while loading or resolving [`Config`].
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ConfigError {
    /// An explicitly-provided config file path does not exist on disk.
    #[error("config file not found: {0}")]
    FileNotFound(String),

    /// The config file exists but could not be parsed as valid TOML.
    #[error("failed to parse config file: {0}")]
    ParseError(String),

    /// An environment variable has a value that cannot be converted to the
    /// expected type.
    #[error("invalid environment variable {key}={value}: {detail}")]
    InvalidEnvVar {
        /// The variable name (e.g. `MARINER_SERVER__PORT`).
        key: String,
        /// The raw value found in the environment.
        value: String,
        /// A human-readable explanation of why it is invalid.
        detail: String,
    },

    /// The configuration is internally inconsistent (e.g. TLS cert path
    /// is set but key path is not).
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

impl Config {
    /// Resolve configuration from the three-layer precedence.
    ///
    /// - If `path` is `Some`, the file **must** exist — a missing file is
    ///   an error.
    /// - If `path` is `None`, the default `mariner.toml` in the current
    ///   working directory is tried silently; if it is absent the config
    ///   falls through to defaults + environment variables only.
    ///
    /// After any file values are loaded, environment variables prefixed
    /// with `MARINER_` override the corresponding fields (see the
    /// [module-level documentation](self) for the naming convention).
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

    /// Overwrite `self` fields with values from `other`.
    ///
    /// Because serde fills every field (using `Default` for anything
    /// absent from the file), this is a straightforward copy — `*self = other`
    /// is equivalent to a field-by-field assignment.  Env-var overrides
    /// applied *after* this call ensure the env layer always wins.
    ///
    /// We intentionally use whole-struct assignment rather than manual
    /// field-by-field copies so that new fields added to [`Config`] are
    /// automatically picked up without requiring a merge-site update.
    fn merge(&mut self, other: Config) {
        *self = other;
    }

    /// Validate internal consistency after all layers are resolved.
    ///
    /// Catches contradictions that only make sense to check once the
    /// final merged config is in hand (e.g. TLS cert without a key).
    fn validate(&self) -> Result<(), ConfigError> {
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
        Ok(())
    }

    /// The current value of an editable setting as JSON.
    ///
    /// Compile-time exhaustive: an unknown key is a match-miss, not a lookup.
    pub fn get_setting(&self, def: &SettingDef) -> serde_json::Value {
        match def.key {
            "server.name" => serde_json::json!(self.server.name),
            "auth.session_expiry_hours" => serde_json::json!(self.auth.session_expiry_hours),
            "log_level" => serde_json::json!(self.log_level.as_str()),
            "logging.format" => serde_json::json!(self.logging.format.as_str()),
            "activity_feed.retention_days" => {
                serde_json::json!(self.activity_feed.retention_days)
            }
            "activity_feed.max_rows" => serde_json::json!(self.activity_feed.max_rows),
            "downloads.ttl_seconds" => serde_json::json!(self.downloads.ttl_seconds),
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
            "hls.max_concurrent_sessions" => serde_json::json!(self.hls.max_concurrent_sessions),
            "hls.max_sessions_per_user" => serde_json::json!(self.hls.max_sessions_per_user),
            "remux.max_concurrent" => serde_json::json!(self.remux.max_concurrent),
            "remux.ttl_seconds" => serde_json::json!(self.remux.ttl_seconds),
            "oidc.auto_provision" => serde_json::json!(self.oidc.auto_provision),
            other => {
                debug_assert!(false, "get_setting called with unknown key: {other}");
                serde_json::Value::Null
            }
        }
    }

    /// Apply a validated JSON value to an editable setting.
    ///
    /// Validates first (single validation site — `validate_setting`), then
    /// updates the matching field. Unknown keys are a compile-time miss.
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
                    .filter(|s| crate::hardware::OutputCodec::parse(s).is_some())
                {
                    self.hls.output_video_codec = s.to_owned();
                }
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
            "oidc.auto_provision" => {
                self.oidc.auto_provision = value.as_bool().unwrap_or(true);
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

    /// Apply persisted DB overrides on top of the resolved file/env config.
    ///
    /// Called at startup after `Config::load`; the DB layer wins over env
    /// (the admin UI shows and controls the *effective* value, and provenance
    /// explains why).
    pub fn apply_db_overrides(
        &mut self,
        overrides: &[crate::models::app_setting::AppSetting],
    ) -> Result<(), ConfigError> {
        for setting in overrides {
            let Some(def) = find_setting_def(&setting.key) else {
                // Stale row: the registry is the source of truth, and a key
                // removed from it (e.g. the old `hardware.enabled`/`accel`/
                // `device` trio before the unified `[hardware]` block) must
                // not brick startup — warn and skip it.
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

    /// Read `MARINER_`-prefixed environment variables and override the
    /// corresponding fields.
    fn apply_env_overrides(&mut self) -> Result<(), ConfigError> {
        // ── server ──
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

        if let Ok(val) = std::env::var("MARINER_SERVER__PORT") {
            let port: u16 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_SERVER__PORT".into(),
                value: val,
                detail: "expected a valid TCP port number (0–65535)".into(),
            })?;
            // Reject port 0 as a binding convenience — 0 means
            // OS-assigned ephemeral, which is confusing for a config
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

        // ── server (remote access) ──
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

        // ── libraries ──
        if let Ok(val) = std::env::var("MARINER_LIBRARIES") {
            // Use `;` as the delimiter — `:` is part of Windows drive letters
            // (e.g. `C:\Movies`) and would split incorrectly.
            self.libraries = val
                .split(';')
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .collect();
        }

        // ── database ──
        if let Ok(val) = std::env::var("MARINER_DATABASE__PATH") {
            self.database.path = PathBuf::from(val);
        }

        if let Ok(val) = std::env::var("MARINER_DATABASE__BACKUPS_DIR") {
            self.database.backups_dir = PathBuf::from(val);
        }

        // ── log level ──
        if let Ok(val) = std::env::var("MARINER_LOG_LEVEL") {
            self.log_level = val.parse()?;
        }

        // ── logging ──
        if let Ok(val) = std::env::var("MARINER_LOGGING__FORMAT") {
            self.logging.format = val.parse()?;
        }

        if let Ok(val) = std::env::var("MARINER_LOGGING__FILE") {
            self.logging.file = Some(PathBuf::from(val));
        }

        // ── downloads ──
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

        // ── subtitles ──
        if let Ok(val) = std::env::var("MARINER_SUBTITLES__CACHE_DIR") {
            self.subtitles.cache_dir = PathBuf::from(val);
        }

        // ── hls ──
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
            // Same 1–300 range the admin-settings path enforces
            // (`validate_setting`): an out-of-range override would otherwise
            // make sessions linger or reap too eagerly.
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
            // Same 30–3600 range the admin-settings path enforces
            // (`validate_setting`): see the pause-grace arm above.
            if !(30..=3600).contains(&grace) {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_HLS__TEARDOWN_GRACE_SECONDS".into(),
                    value: grace.to_string(),
                    detail: "expected an integer between 30 and 3600".into(),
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
            // Issue 12: an empty value (the consumer compose's default
            // `MARINER_HLS__AUDIO_PASSTHROUGH_CODECS=""`) is the legitimate
            // "passthrough off" state — never a boot failure. A value that
            // parses to nothing (whitespace, stray commas) is treated the
            // same: bogus codec names are harmless (they never match a real
            // codec), so a hard error here only risks bricking boot.
            self.hls.audio_passthrough_codecs = codecs;
        }

        if let Ok(val) = std::env::var("MARINER_HLS__OUTPUT_VIDEO_CODEC") {
            if crate::hardware::OutputCodec::parse(&val).is_none() {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_HLS__OUTPUT_VIDEO_CODEC".into(),
                    value: val,
                    detail: "expected one of: h264, hevc, av1".into(),
                });
            }
            self.hls.output_video_codec = val;
        }

        if let Ok(val) = std::env::var("MARINER_HLS__MAX_CONCURRENT_SESSIONS") {
            let n: usize = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_HLS__MAX_CONCURRENT_SESSIONS".into(),
                value: val,
                detail: "expected a positive integer".into(),
            })?;
            // Same 1–64 range the admin-settings path enforces
            // (`validate_setting`): the semaphore is built from this value, so
            // an out-of-range override would otherwise create a degenerate
            // permit pool.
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
            // Same 1–64 range the admin-settings path enforces
            // (`validate_setting`): the per-user semaphore is built from this
            // value, so an out-of-range override would otherwise create a
            // degenerate permit pool.
            if !(1..=64).contains(&n) {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_HLS__MAX_SESSIONS_PER_USER".into(),
                    value: n.to_string(),
                    detail: "expected an integer between 1 and 64".into(),
                });
            }
            self.hls.max_sessions_per_user = n;
        }

        // ── remux (mkv→fMP4 Direct Stream cache, WI-5 / MAR-119) ──
        if let Ok(val) = std::env::var("MARINER_REMUX__CACHE_DIR") {
            self.remux.cache_dir = PathBuf::from(val);
        }

        if let Ok(val) = std::env::var("MARINER_REMUX__MAX_CONCURRENT") {
            let n: usize = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_REMUX__MAX_CONCURRENT".into(),
                value: val,
                detail: "expected a positive integer".into(),
            })?;
            // Same 1–64 range the admin-settings path enforces
            // (`validate_setting`): the semaphore is built from this value, so
            // an out-of-range override would otherwise create a degenerate
            // permit pool.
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
            // Same >= 60s floor the admin-settings path enforces
            // (`validate_setting`): a sub-minute TTL would thrash the cache.
            if ttl < 60 {
                return Err(ConfigError::InvalidEnvVar {
                    key: "MARINER_REMUX__TTL_SECONDS".into(),
                    value: ttl.to_string(),
                    detail: "expected at least 60 seconds".into(),
                });
            }
            self.remux.ttl_seconds = ttl;
        }

        // ── trickplay ──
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

        // ── trickplay v2 ──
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

        // ── markers (skip intro/credits, MAR-045) ──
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

        // ── markers structural credits (addendum D-11..D-17) ──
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

        // ── images (artwork cache, ADR-068) ──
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

        // ── hardware (unified acceleration — one block owns encode + decode) ──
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

        // auth
        if let Ok(val) = std::env::var("MARINER_AUTH__SESSION_EXPIRY_HOURS") {
            let hours: u64 = val.parse().map_err(|_| ConfigError::InvalidEnvVar {
                key: "MARINER_AUTH__SESSION_EXPIRY_HOURS".into(),
                value: val,
                detail: "expected a non-negative integer (hours)".into(),
            })?;
            self.auth.session_expiry_hours = hours;
        }

        // oidc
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

        // ── enrichment ──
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

        // ── activity_feed ──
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

        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::LibraryType;
    use std::env;
    use std::io::Write;

    /// All `MARINER_` env vars that the config system reads.
    ///
    /// Kept in sync with `apply_env_overrides()`. Every path in that function
    /// that calls `std::env::var("MARINER_...")` must have a corresponding
    /// entry here so that `with_clean_env` / `with_env_var` can save/restore
    /// it. If you add a new env var, add it here — see AGENTS.md.
    const MARINER_ENV_VARS: &[&str] = &[
        "MARINER_SERVER__BIND_ADDRESS",
        "MARINER_SERVER__PORT",
        "MARINER_SERVER__NAME",
        "MARINER_SERVER__TLS_CERT_PATH",
        "MARINER_SERVER__TLS_KEY_PATH",
        "MARINER_SERVER__TRUSTED_PROXIES",
        "MARINER_SERVER__PUBLIC_URL",
        "MARINER_LIBRARIES",
        "MARINER_DATABASE__PATH",
        "MARINER_DATABASE__BACKUPS_DIR",
        "MARINER_LOG_LEVEL",
        "MARINER_LOGGING__FORMAT",
        "MARINER_LOGGING__FILE",
        "MARINER_DOWNLOADS__CACHE_DIR",
        "MARINER_DOWNLOADS__TTL_SECONDS",
        "MARINER_SUBTITLES__CACHE_DIR",
        "MARINER_PROVIDERS__TMDB__KEY",
        "MARINER_PROVIDERS__TVDB__KEY",
        "MARINER_HLS__CACHE_DIR",
        "MARINER_HLS__SEGMENT_TTL_SECONDS",
        "MARINER_HLS__PAUSE_GRACE_SECONDS",
        "MARINER_HLS__TEARDOWN_GRACE_SECONDS",
        "MARINER_HLS__FULL_GPU_LADDER",
        "MARINER_HLS__AUDIO_PASSTHROUGH_CODECS",
        "MARINER_HLS__OUTPUT_VIDEO_CODEC",
        "MARINER_HLS__MAX_CONCURRENT_SESSIONS",
        "MARINER_HLS__MAX_SESSIONS_PER_USER",
        "MARINER_REMUX__CACHE_DIR",
        "MARINER_REMUX__MAX_CONCURRENT",
        "MARINER_REMUX__TTL_SECONDS",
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
        "MARINER_ACTIVITY_FEED__RETENTION_DAYS",
        "MARINER_ACTIVITY_FEED__MAX_ROWS",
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

    /// Create a temporary directory for test artifacts.
    fn test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mariner_test_config_{}", name));
        // Clean up any leftovers from a previous failed run.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Write a string to a file and return its path.
    fn write_config(dir: &Path, filename: &str, contents: &str) -> PathBuf {
        let path = dir.join(filename);
        let mut f = std::fs::File::create(&path).unwrap();
        write!(f, "{}", contents).unwrap();
        path
    }

    /// Save all `MARINER_` env vars, remove them, run `f`, then restore.
    /// This prevents parallel-test env-var pollution.
    fn with_clean_env(f: impl FnOnce()) {
        let _lock = ENV_LOCK.lock().unwrap();
        let saved: Vec<(&str, Option<String>)> = MARINER_ENV_VARS
            .iter()
            .map(|k| (*k, env::var(k).ok()))
            .collect();
        for k in MARINER_ENV_VARS {
            env::remove_var(k);
        }
        f();
        for (k, v) in saved {
            match v {
                Some(v) => env::set_var(k, v),
                None => env::remove_var(k),
            }
        }
    }

    /// Run a closure with a single temporary environment variable set
    /// and all other `MARINER_` vars cleared. Restores everything after.
    fn with_env_var(key: &str, value: &str, f: impl FnOnce()) {
        let _lock = ENV_LOCK.lock().unwrap();
        let saved_all: Vec<(&str, Option<String>)> = MARINER_ENV_VARS
            .iter()
            .map(|k| (*k, env::var(k).ok()))
            .collect();
        // Clear everything first.
        for k in MARINER_ENV_VARS {
            env::remove_var(k);
        }
        // Set the one we care about.
        env::set_var(key, value);
        f();
        // Restore everything.
        for (k, v) in saved_all {
            match v {
                Some(v) => env::set_var(k, v),
                None => env::remove_var(k),
            }
        }
    }

    // ── 1. Defaults alone produce a valid Config ──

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

            // [hardware] defaults.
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

    // ── 2. Config file overrides defaults ──

    #[test]
    fn test_config_file_overrides_defaults() {
        with_clean_env(|| {
            let dir = test_dir("config_file_overrides_defaults");
            // Root-level keys MUST appear before any [section] header in TOML,
            // otherwise they are parsed as belonging to the last opened table.
            let toml = r#"libraries = ["/media/movies"]
log_level = "debug"

[server]
bind_address = "0.0.0.0"
port = 8080

[database]
path = "./custom/mariner.db"
"#;
            let path = write_config(&dir, "mariner.toml", toml);

            let config =
                Config::load(Some(&path)).expect("valid config file should load successfully");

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

    // ── 3. Env var overrides a config file value ──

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

            // Port should be the env value, not the file value.
            assert_eq!(config.server.port, 9999);
            // Other fields should still come from the file / defaults.
            assert_eq!(
                config.server.bind_address,
                IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))
            );
        });
    }

    // ── 4. Malformed TOML returns ConfigError, not a panic ──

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
                    // It should mention something about the broken content.
                    assert!(
                        msg.contains("expected")
                            || msg.contains("invalid")
                            || msg.contains("break"),
                        "parse error message should hint at the location or cause: got {msg:?}"
                    );
                }
                other => panic!("expected ParseError, got {other:?}"),
            }
        });
    }

    // ── 5. Explicit path to nonexistent file returns ConfigError ──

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

    // ── 6. Invalid env var value returns ConfigError, not a panic ──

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

    // ── 6b. Logging env vars (format + file) ──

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

    // ── 6c. Subtitle env vars ──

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

    // ── Downloads env vars ──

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
    }

    // ── 6d. HLS env vars ──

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

        // Out-of-range grace values are rejected with a clear error,
        // mirroring the admin-settings validation ranges (and the remux
        // env-var rejection tests).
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
            // Issue 12: an empty/whitespace value means "passthrough off" —
            // the consumer compose's default, not a boot error.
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

        with_env_var("MARINER_HLS__OUTPUT_VIDEO_CODEC", "vp9", || {
            let err = Config::load(None).expect_err("an unknown output codec is invalid");
            assert!(
                format!("{err}").contains("MARINER_HLS__OUTPUT_VIDEO_CODEC"),
                "the error should name the offending env var: {err}"
            );
        });
    }

    // ── 6e. Remux env vars (WI-5 / MAR-119) ──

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

        // Out-of-range values are rejected with a clear error, mirroring the
        // admin-settings validation ranges.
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

    // ── 6f. Trickplay env vars ──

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
        // Regression: MARINER_PROVIDERS__TMDB__KEY alone (no mariner.toml) was
        // applied to the empty default provider lists and dropped when `effective`
        // substituted builtin_defaults, so the server never built a TMDb provider
        // ("no TMDb key"). The key must land on the providers actually built.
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

    // ── 7. No explicit path and no default file → no error ──

    #[test]
    fn test_no_default_file_no_error() {
        with_clean_env(|| {
            // Don't create mariner.toml in the cwd. The load should succeed
            // with pure defaults.
            let config = Config::load(None).expect("no config file should not be an error");
            assert_eq!(config.server.port, 7797);
            assert!(config.libraries.is_empty());
        });
    }

    // ── 8. Libraries via env var (semicolon-separated) ──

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

    // ── 9. Partial config file — unspecified fields keep defaults ──

    #[test]
    fn test_partial_config_file_keeps_defaults_for_missing_fields() {
        with_clean_env(|| {
            let dir = test_dir("partial_config_file_keeps_defaults");
            let toml = r#"[server]
port = 9000
"#;
            let path = write_config(&dir, "partial.toml", toml);

            let config = Config::load(Some(&path)).expect("partial config should load");
            // port came from the file
            assert_eq!(config.server.port, 9000);
            // bind_address should still be the default
            assert_eq!(
                config.server.bind_address,
                IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))
            );
            // log_level should be the default
            assert_eq!(config.log_level, LogLevel::Info);
        });
    }

    // ── 10. Example config — every field in its correct section ──────────
    //
    // This test mirrors the intended structure of mariner.toml.example. If
    // you add a new config field, the example file AND this test must both
    // be updated in lockstep — the test catches field-placement mistakes
    // (top-level key accidentally nested inside a [section]) that serde
    // would otherwise silently ignore.
    #[test]
    fn test_example_toml_structure() {
        with_clean_env(|| {
            let dir = test_dir("example_toml_structure");
            // Top-level keys MUST precede the first [section] header.
            // Every Config field is included below with a representative
            // value so the test catches structural drift.
            let toml = r#"libraries = ["/media/movies", "/media/tv"]
log_level = "info"

[server]
bind_address = "0.0.0.0"
port = 7797
name = "Home Server"
tls_cert_path = "/etc/ssl/certs/mariner.pem"
tls_key_path = "/etc/ssl/private/mariner.key"
trusted_proxies = ["10.0.0.1", "172.16.0.1"]
public_url = "https://media.example.com"

[database]
path = "./data/mariner.db"
backups_dir = "./data/backups"

[logging]
format = "json"
file = "./data/mariner.log"

[downloads]
cache_dir = "./data/downloads"
ttl_seconds = 86400

[subtitles]
cache_dir = "./data/subtitles"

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

[remux]
cache_dir = "./data/remux"
max_concurrent = 3
ttl_seconds = 1209600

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

            // Top-level fields — must be populated from the TOML, not defaults.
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

            // [server] fields.
            assert_eq!(
                config.server.bind_address,
                IpAddr::V4(Ipv4Addr::new(0, 0, 0, 0))
            );
            assert_eq!(config.server.port, 7797);
            assert_eq!(
                config.server.name, "Home Server",
                "server.name should come from the [server] section"
            );

            // TLS + remote-access fields.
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

            // [database] fields.
            assert_eq!(config.database.path, PathBuf::from("./data/mariner.db"));
            assert_eq!(
                config.database.backups_dir,
                PathBuf::from("./data/backups"),
                "database.backups_dir should come from the [database] section"
            );

            // [logging] fields.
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

            // [downloads] fields.
            assert_eq!(
                config.downloads.cache_dir,
                PathBuf::from("./data/downloads"),
                "downloads.cache_dir should come from the [downloads] section"
            );
            assert_eq!(
                config.downloads.ttl_seconds, 86400,
                "downloads.ttl_seconds should come from the [downloads] section"
            );

            // [subtitles] fields.
            assert_eq!(
                config.subtitles.cache_dir,
                PathBuf::from("./data/subtitles"),
                "subtitles.cache_dir should come from the [subtitles] section"
            );

            // [hls] fields.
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

            // [remux] fields.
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

            // [trickplay] fields.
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

            // [markers] fields — the test catches structural drift (ADR-015):
            // every field must load from TOML, not defaults.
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

            // [images] fields (ADR-068).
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

            // [hardware] fields — the unified block owns encode + decode.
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

            // [auth] fields.
            assert_eq!(
                config.auth.session_expiry_hours, 168,
                "auth.session_expiry_hours should come from the [auth] section"
            );

            // [activity_feed] fields.
            assert_eq!(
                config.activity_feed.retention_days, 30,
                "activity_feed.retention_days should come from the [activity_feed] section"
            );
            assert_eq!(
                config.activity_feed.max_rows, 10_000,
                "activity_feed.max_rows should come from the [activity_feed] section"
            );

            // [oidc] fields.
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

            // [enrichment] fields.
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

            // [providers] fields.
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

    // ── 11. Editable-setting registry — every def round-trips ──────────────

    #[test]
    fn every_editable_setting_round_trips_get_and_set() {
        with_clean_env(|| {
            let mut config = Config::default();
            let samples: &[(&str, serde_json::Value)] = &[
                ("server.name", serde_json::json!("Rerun Box")),
                ("auth.session_expiry_hours", serde_json::json!(24)),
                ("log_level", serde_json::json!("debug")),
                ("logging.format", serde_json::json!("json")),
                ("activity_feed.retention_days", serde_json::json!(7)),
                ("activity_feed.max_rows", serde_json::json!(500)),
                ("downloads.ttl_seconds", serde_json::json!(0)),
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
                ("hls.full_gpu_ladder", serde_json::json!(false)),
                ("hls.max_concurrent_sessions", serde_json::json!(3)),
                ("hls.max_sessions_per_user", serde_json::json!(2)),
                (
                    "hls.audio_passthrough_codecs",
                    serde_json::json!(["ac3", "dts"]),
                ),
                ("hls.output_video_codec", serde_json::json!("hevc")),
                ("remux.max_concurrent", serde_json::json!(4)),
                ("remux.ttl_seconds", serde_json::json!(86400)),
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
        // Regression: rows written by a previous registry (e.g. the old
        // `hardware.enabled`/`accel`/`device` trio before the unified
        // `[hardware]` block) are unknown now — they must be skipped with a
        // warning, never crash startup (previously `apply_db_overrides`
        // errored and `main` exited).
        use crate::models::app_setting::AppSetting;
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
            ("hls.max_concurrent_sessions", serde_json::json!(0)),
            ("hls.max_sessions_per_user", serde_json::json!(0)),
            ("hls.audio_passthrough_codecs", serde_json::json!("ac3")),
            (
                "hls.audio_passthrough_codecs",
                serde_json::json!(["ac3", ""]),
            ),
            ("hls.output_video_codec", serde_json::json!("vp9")),
            ("hls.output_video_codec", serde_json::json!("")),
            ("remux.max_concurrent", serde_json::json!(0)),
            ("remux.ttl_seconds", serde_json::json!(30)),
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

    // ── TLS validation ──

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
            std::env::set_var("MARINER_SERVER__TLS_CERT_PATH", "/certs/fullchain.pem");
            std::env::set_var("MARINER_SERVER__TLS_KEY_PATH", "/certs/privkey.pem");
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
}
