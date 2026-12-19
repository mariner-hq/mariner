use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::str::FromStr;

use super::ConfigError;

// --- Log level ---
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

// --- Log format ---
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

// --- Sub-config structs ---

/// Server binding and remote access; TLS and proxy fields are optional and
/// omitting them keeps the plain-HTTP loopback default.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ServerConfig {
    /// Bind address; defaults to loopback. Set `0.0.0.0` for network-wide access.
    #[serde(default = "default_bind_address")]
    pub bind_address: IpAddr,

    /// Default: `7797`. Change if the port collides.
    #[serde(default = "default_port")]
    pub port: u16,

    /// Server display name shown in the admin panel and API responses.
    /// Default: `Mariner`; runtime-editable.
    #[serde(default = "default_server_name")]
    pub name: String,

    /// Default interface language for viewers whose profile and device language
    /// do not resolve to a supported locale. Lowercase ISO 639-1/639-3 code (2-3 letters).
    /// Default: `en`; runtime-editable.
    #[serde(default = "default_server_language")]
    pub default_language: String,

    // ── Remote access ─────────────────────────────────────────
    /// Path to a PEM-encoded TLS certificate. Setting only one of
    /// `tls_cert_path`/`tls_key_path` is a configuration error; both unset
    /// means plain HTTP.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls_cert_path: Option<PathBuf>,

    /// Path to a PEM-encoded TLS private key. Must be paired with
    /// `tls_cert_path`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls_key_path: Option<PathBuf>,

    /// Reverse-proxy IPs whose `X-Forwarded-*` headers are trusted; headers
    /// from any other IP are ignored. Default: empty (trust nothing).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trusted_proxies: Vec<IpAddr>,

    /// Externally-visible base URL used for absolute URLs in API responses
    /// (stream URLs, OIDC redirects, …). `None` falls back to the connection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_url: Option<String>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind_address: default_bind_address(),
            port: default_port(),
            name: default_server_name(),
            default_language: default_server_language(),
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

pub(super) fn default_server_language() -> String {
    "en".to_owned()
}

fn default_bind_address() -> IpAddr {
    IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))
}

const fn default_port() -> u16 {
    7797
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DatabaseConfig {
    /// Default: `./data/mariner.db`; absolute paths are accepted.
    #[serde(default = "default_database_path")]
    pub path: PathBuf,

    /// Activity-feed tables live in their own SQLite file so the busiest
    /// writer (4+ INSERTs per scan) can't contend with the main DB.
    #[serde(default = "default_events_path")]
    pub events_path: PathBuf,

    /// Default `./data/backups`; file/env only, not runtime-editable.
    #[serde(default = "default_backups_dir")]
    pub backups_dir: PathBuf,

    /// Read connections in the main pool; writes bypass it through the
    /// single-writer actor. Keep it small (and read fan-out ≤ 2) to bound
    /// SQLite page caches and allocator growth. Default: 4.
    #[serde(default = "default_database_max_connections")]
    pub max_connections: u32,

    /// Connections for the separate activity-feed database. Default: 2.
    #[serde(default = "default_events_max_connections")]
    pub events_max_connections: u32,

    /// Close idle connections after this many seconds. Default: 90.
    #[serde(default = "default_database_idle_timeout_seconds")]
    pub idle_timeout_seconds: u64,

    /// Fail a connection acquire after this many seconds (surfaces as a 5xx)
    /// instead of waiting indefinitely. Default: 5.
    #[serde(default = "default_database_acquire_timeout_seconds")]
    pub acquire_timeout_seconds: u64,

    /// Maximum time one write-actor command may run before the actor is
    /// treated as unhealthy and stopped. Default: 30.
    #[serde(default = "default_database_command_timeout_seconds")]
    pub command_timeout_seconds: u64,
}

impl Default for DatabaseConfig {
    fn default() -> Self {
        Self {
            path: default_database_path(),
            events_path: default_events_path(),
            backups_dir: default_backups_dir(),
            max_connections: default_database_max_connections(),
            events_max_connections: default_events_max_connections(),
            idle_timeout_seconds: default_database_idle_timeout_seconds(),
            acquire_timeout_seconds: default_database_acquire_timeout_seconds(),
            command_timeout_seconds: default_database_command_timeout_seconds(),
        }
    }
}

pub(super) const fn default_database_max_connections() -> u32 {
    4
}

pub(super) const fn default_events_max_connections() -> u32 {
    2
}

pub(super) const fn default_database_idle_timeout_seconds() -> u64 {
    90
}

pub(super) const fn default_database_acquire_timeout_seconds() -> u64 {
    5
}

pub(super) const fn default_database_command_timeout_seconds() -> u64 {
    30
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

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LoggingConfig {
    /// Output format: `text` (human-readable) or `json` (one object per line,
    /// for Docker / log collectors).
    #[serde(default)]
    pub format: LogFormat,

    /// When set, logs are also written here with daily rotation
    /// (`mariner.log.<date>`); the parent directory is created if missing.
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

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DownloadsConfig {
    /// Transcoded files are cached as `{cache_dir}/{download_id}.mp4` and
    /// removed when the TTL expires. Default: `./data/downloads`.
    #[serde(default = "default_downloads_cache_dir")]
    pub cache_dir: PathBuf,

    /// Seconds before a download record and its cached file become eligible
    /// for cleanup. Default: 86400 (24 h).
    #[serde(default = "default_downloads_ttl")]
    pub ttl_seconds: u64,

    /// In-flight prepared copies (the queue's per-kind concurrency). Default: 1.
    #[serde(default = "default_downloads_max_concurrent")]
    pub max_concurrent: usize,

    /// Copies one account may have queued/preparing at once (0 = unlimited);
    /// bounds queue starvation. An existing copy is still reused via dedupe.
    #[serde(default = "default_downloads_max_in_flight_per_user")]
    pub max_in_flight_per_user: usize,

    /// ffmpeg thread cap for one copy; `0` = auto (`min(4, cores / 2)`).
    #[serde(default)]
    pub threads: u32,

    /// Per-user cap over ready + reserved bytes (0 = unlimited). Default: 50 GiB.
    #[serde(default = "default_downloads_max_bytes_per_user")]
    pub max_bytes_per_user: u64,

    /// Never let a copy consume the last bytes of the cache volume. Default: 2 GiB.
    #[serde(default = "default_downloads_min_free_bytes")]
    pub min_free_bytes: u64,

    /// Global download cache budget (0 = unlimited). Default: 100 GiB.
    #[serde(default = "default_downloads_max_cache_bytes")]
    pub max_cache_bytes: u64,
}

impl Default for DownloadsConfig {
    fn default() -> Self {
        Self {
            cache_dir: default_downloads_cache_dir(),
            ttl_seconds: default_downloads_ttl(),
            max_concurrent: default_downloads_max_concurrent(),
            max_in_flight_per_user: default_downloads_max_in_flight_per_user(),
            threads: 0,
            max_bytes_per_user: default_downloads_max_bytes_per_user(),
            min_free_bytes: default_downloads_min_free_bytes(),
            max_cache_bytes: default_downloads_max_cache_bytes(),
        }
    }
}

const fn default_downloads_max_concurrent() -> usize {
    1
}

const fn default_downloads_max_in_flight_per_user() -> usize {
    4
}

const fn default_downloads_max_bytes_per_user() -> u64 {
    50 * 1024 * 1024 * 1024
}

const fn default_downloads_min_free_bytes() -> u64 {
    2 * 1024 * 1024 * 1024
}

const fn default_downloads_max_cache_bytes() -> u64 {
    100 * 1024 * 1024 * 1024
}

fn default_downloads_cache_dir() -> PathBuf {
    PathBuf::from("./data/downloads")
}

const fn default_downloads_ttl() -> u64 {
    86400
}

const fn default_true() -> bool {
    true
}

const fn default_false() -> bool {
    false
}

// --- Marker (skip intro/credits) configuration ---

/// Skip intro/credits markers configuration. When `enabled` is false the
/// marker service is not constructed and the endpoints return 503 (the
/// trickplay convention).
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct MarkersConfig {
    /// Master switch; when false the endpoints return 503 like trickplay.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Automatic cross-episode detection; when false only embedded chapters
    /// and manual markers exist.
    #[serde(default = "default_true")]
    pub auto_detect: bool,
    #[serde(default = "default_markers_max_concurrent")]
    pub max_concurrent: usize,
    /// Intro scan window cap: `min(cap, duration × fraction)` seconds are
    /// decoded. 600 s because long cold opens can push the intro past 300 s.
    #[serde(default = "default_markers_intro_window_seconds")]
    pub intro_scan_window_seconds: u32,
    /// Credits scan window cap, anchored at the episode end.
    #[serde(default = "default_markers_window_seconds")]
    pub credits_scan_window_seconds: u32,
    /// Window fraction: `window = min(cap, max(60, duration × fraction))`.
    /// Only binds below 2× the cap, i.e. short-form content.
    #[serde(default = "default_markers_window_fraction")]
    pub intro_window_fraction: f64,
    #[serde(default = "default_markers_window_fraction")]
    pub credits_window_fraction: f64,
    #[serde(default = "default_markers_min_episodes")]
    pub min_episodes_for_detection: u32,
    /// Fraction of *other* episodes that must agree for consensus. 0.5 is
    /// tuned: 0.6 misses fragile shared intros, 0.5 detects them.
    #[serde(default = "default_markers_consensus_ratio")]
    pub consensus_ratio: f64,
    /// Hamming bound for "the same second of audio" — re-encoded copies differ
    /// by a few bits, never zero. 12 is tuned for the 45-bit spectral hash.
    #[serde(default = "default_markers_fingerprint_tolerance")]
    pub fingerprint_tolerance: u32,
    /// Fraction of the season's episodes the recurring-segment clusters must
    /// jointly cover to earn the intro/credits label; kills a 6/30-episode sting.
    #[serde(default = "default_markers_min_season_coverage")]
    pub min_season_coverage: f64,
    /// Hard ceiling on automatic retries of a failed analysis; past it the
    /// show stays `failed` and is surfaced via the status route.
    #[serde(default = "default_markers_max_analysis_attempts")]
    pub max_analysis_attempts: u32,
    #[serde(default = "default_markers_backoff_base")]
    pub analysis_backoff_base_seconds: u64,
    /// Single-episode black-frame credits detector for credits whose music is
    /// episode-specific; fused with the audio verdict, neither wins outright.
    #[serde(default = "default_true")]
    pub auto_detect_structural: bool,
    /// Minimum sustained black-run length (seconds) inside the credits window;
    /// 25 s sits between the longest narrative fade (23 s) and real outros.
    #[serde(default = "default_structural_min_run_seconds")]
    pub structural_min_run_seconds: u32,
    /// A black run qualifies only when it ends within this many seconds of the
    /// file end; real credits end ≤ ~104 s from EOF.
    #[serde(default = "default_structural_end_anchor_seconds")]
    pub structural_end_anchor_seconds: u32,
    /// Black-frame sampling rate (fps) for the structural pass.
    #[serde(default = "default_structural_scan_fps")]
    pub structural_scan_fps: f64,
    /// Whether silence detection narrows the black-frame search start (a hint,
    /// never a requirement). Default off: it never fired on the ~120-episode corpus.
    #[serde(default = "default_false")]
    pub structural_use_silence_hint: bool,
    /// `blackdetect` picture-black ratio for the phase-1 existence gate. 0.90
    /// covers full credits and keeps dark scenes out; 0.80 was reverted because
    /// it admits dark pre-credits scenes yet still misses text-over-black credits.
    #[serde(default = "default_blackdetect_pic_th")]
    pub blackdetect_pic_th: f64,
    /// `blackdetect` ratio for the start-refinement probe: stays strict at 0.90
    /// because the backward chain is where dark non-credits scenes chained in.
    #[serde(default = "default_blackdetect_refine_pic_th")]
    pub blackdetect_refine_pic_th: f64,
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

/// 0.90 — covers full credits and keeps dark scenes out; 0.80 was measured and
/// rejected (admits dark pre-credits scenes, still misses text-over-black).
const fn default_blackdetect_pic_th() -> f64 {
    0.90
}

/// Strict start-refinement threshold: the backward chain is where dark
/// non-credits scenes chained in, so it stays at 0.90 even if phase 1 relaxes.
const fn default_blackdetect_refine_pic_th() -> f64 {
    0.90
}

const fn default_blackdetect_pix_th() -> f64 {
    0.10
}

// --- Image cache configuration ---

/// Artwork image cache. The DB keeps the provider origin URLs (source of
/// truth) and the cache dir holds derived files at `{cache_dir}/{owner}/{kind}`,
/// filled on first request and (optionally) at enrichment time.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ImagesConfig {
    /// One directory per item (`{cache_dir}/{item|show|season id}/{kind}`), so
    /// cleanup is a single `remove_dir_all`. Default: `./data/images`.
    #[serde(default = "default_images_cache_dir")]
    pub cache_dir: PathBuf,

    /// When true the image routes serve cached bytes and fill on miss; when
    /// false they redirect to the origin URL (hotlink behaviour).
    #[serde(default = "default_true")]
    pub enabled: bool,

    /// Cap on concurrent origin fetches (proxy misses + prefetch), so a burst
    /// of cache misses can't hammer provider CDNs. Default: 8.
    #[serde(default = "default_images_max_concurrent")]
    pub max_concurrent_downloads: usize,

    /// Oldest-cached files are evicted past this many megabytes; `0` disables
    /// size-based eviction. Default: 2048 (2 GiB).
    #[serde(default = "default_images_max_cache_mb")]
    pub max_cache_mb: u64,

    /// Download poster/backdrop right after the metadata write, so the UI is
    /// offline-safe from first render.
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

// --- Enrichment configuration ---

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct EnrichmentConfig {
    /// Concurrent `enrich_item` calls holding a queue permit; provider-level
    /// rate limiting still gates individual API calls. Default: 1 (serial).
    #[serde(default = "default_enrichment_max_concurrent")]
    pub max_concurrent: usize,

    /// Per-item timeout for metadata provider calls (search + fetch); past it
    /// the item is marked failed and the loop continues. Default: 120.
    #[serde(default = "default_enrichment_per_item_timeout")]
    pub per_item_timeout_seconds: u64,

    /// Concurrent ffprobe processes in the probe batch phase. Default: 8.
    #[serde(default = "default_enrichment_probe_max_concurrent")]
    pub probe_max_concurrent: usize,

    /// Per-file ffprobe timeout (hung NFS mount / corrupt file guard). Default: 30.
    #[serde(default = "default_enrichment_probe_timeout")]
    pub probe_timeout_seconds: u64,

    /// Run the technical probe (ffprobe) phase; when false, codec/bitrate/
    /// resolution info is not collected. Default: true.
    #[serde(default = "default_true")]
    pub probe_enabled: bool,

    /// BCP 47 language tag for provider calls (titles, overviews, genres, cast).
    /// Default: `en-US`.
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

/// Scheduled metadata and artwork refresh policy. Per-provider maximum age in
/// days; `0` disables that provider. TMDb is bounded by its six-month caching
/// term, so its age cannot exceed 180 days.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct MetadataRefreshConfig {
    /// Master switch for the scheduled refresh job. Default: true.
    #[serde(default = "default_true")]
    pub enabled: bool,

    /// Refresh TMDb-sourced rows older than this many days. Default: 150,
    /// leaving a margin below the six-month TMDb caching limit (max 180).
    #[serde(default = "default_tmdb_max_age_days")]
    pub tmdb_max_age_days: u32,

    /// Refresh TVDb-sourced rows older than this many days. `0` disables
    /// scheduled TVDb refresh. Default: 0.
    #[serde(default = "default_disabled_max_age_days")]
    pub tvdb_max_age_days: u32,

    /// Refresh TVmaze-sourced rows older than this many days. `0` disables
    /// scheduled TVmaze refresh. Default: 0.
    #[serde(default = "default_disabled_max_age_days")]
    pub tvmaze_max_age_days: u32,

    /// Number of due rows fetched per database page. Default: 100.
    #[serde(default = "default_metadata_refresh_batch_size")]
    pub batch_size: usize,
}

impl Default for MetadataRefreshConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            tmdb_max_age_days: default_tmdb_max_age_days(),
            tvdb_max_age_days: default_disabled_max_age_days(),
            tvmaze_max_age_days: default_disabled_max_age_days(),
            batch_size: default_metadata_refresh_batch_size(),
        }
    }
}

impl MetadataRefreshConfig {
    /// Configured per-provider maximum cache age in days, including zero
    /// entries (which disable that provider's scheduled refresh).
    pub fn provider_max_age_days(&self) -> Vec<(&'static str, u32)> {
        vec![
            ("tmdb", self.tmdb_max_age_days),
            ("tvdb", self.tvdb_max_age_days),
            ("tvmaze", self.tvmaze_max_age_days),
        ]
    }
}

const fn default_tmdb_max_age_days() -> u32 {
    150
}

const fn default_disabled_max_age_days() -> u32 {
    0
}

const fn default_metadata_refresh_batch_size() -> usize {
    100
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

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SchedulerConfig {
    /// Jobs allowed to run concurrently, bounding combined read-pool pressure;
    /// jobs beyond the cap stay due and are picked up by a later tick. Default: 2.
    #[serde(default = "default_scheduler_max_concurrent_jobs")]
    pub max_concurrent_jobs: usize,
}

impl Default for SchedulerConfig {
    fn default() -> Self {
        Self {
            max_concurrent_jobs: default_scheduler_max_concurrent_jobs(),
        }
    }
}

const fn default_scheduler_max_concurrent_jobs() -> usize {
    2
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct JobsConfig {
    /// Global cap on one-off jobs across every kind; per-kind limits come from
    /// each job's queue policy. Default 8 leaves room for a full probe pass.
    #[serde(default = "default_jobs_max_concurrent")]
    pub max_concurrent: usize,
}

impl Default for JobsConfig {
    fn default() -> Self {
        Self {
            max_concurrent: default_jobs_max_concurrent(),
        }
    }
}

const fn default_jobs_max_concurrent() -> usize {
    8
}
