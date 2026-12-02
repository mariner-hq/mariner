use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::str::FromStr;

use super::ConfigError;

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
/// HTTP server. Fields related to remote access (TLS, trusted proxies,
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
    /// server binds with HTTPS (rustls). Setting only one of the pair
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
    /// forwarded headers. Headers from any other IP are silently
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
    /// poster URLs, OIDC redirect URIs, …). When `None` the server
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

    /// Maximum read connections in the main pool.
    ///
    /// Writes bypass the pool through the single-writer actor. Keep this small
    /// (and keep every request's read fan-out at or below two) to bound SQLite
    /// page caches and allocator arena growth.
    ///
    /// Default: 4
    /// Environment variable: `MARINER_DATABASE__MAX_CONNECTIONS`
    #[serde(default = "default_database_max_connections")]
    pub max_connections: u32,

    /// Maximum connections for the separate activity-feed database.
    ///
    /// Default: 2
    /// Environment variable: `MARINER_DATABASE__EVENTS_MAX_CONNECTIONS`
    #[serde(default = "default_events_max_connections")]
    pub events_max_connections: u32,

    /// Close idle connections after this many seconds.
    ///
    /// Default: 90
    /// Environment variable: `MARINER_DATABASE__IDLE_TIMEOUT_SECONDS`
    #[serde(default = "default_database_idle_timeout_seconds")]
    pub idle_timeout_seconds: u64,

    /// Fail a connection acquire after this many seconds instead of waiting
    /// indefinitely (surfaces as a 5xx server error).
    ///
    /// Default: 5
    /// Environment variable: `MARINER_DATABASE__ACQUIRE_TIMEOUT_SECONDS`
    #[serde(default = "default_database_acquire_timeout_seconds")]
    pub acquire_timeout_seconds: u64,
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
        }
    }
}

const fn default_database_max_connections() -> u32 {
    4
}

const fn default_events_max_connections() -> u32 {
    2
}

const fn default_database_idle_timeout_seconds() -> u64 {
    90
}

const fn default_database_acquire_timeout_seconds() -> u64 {
    5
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

    /// In-flight prepared copies (the queue's per-kind concurrency).
    ///
    /// Default: 1
    /// Environment variable: `MARINER_DOWNLOADS__MAX_CONCURRENT`
    #[serde(default = "default_downloads_max_concurrent")]
    pub max_concurrent: usize,

    /// Maximum copies one account may have queued/preparing at once
    /// (0 = unlimited). Bounds queue starvation; an existing copy is still
    /// reused through the dedupe path.
    ///
    /// Default: 4
    /// Environment variable: `MARINER_DOWNLOADS__MAX_IN_FLIGHT_PER_USER`
    #[serde(default = "default_downloads_max_in_flight_per_user")]
    pub max_in_flight_per_user: usize,

    /// ffmpeg thread cap for one copy; `0` = auto (`min(4, cores / 2)`).
    /// Environment variable: `MARINER_DOWNLOADS__THREADS`
    #[serde(default)]
    pub threads: u32,

    /// Per-user cap over ready + reserved download bytes (0 = unlimited).
    /// Default: 53687091200 (50 GiB)
    /// Environment variable: `MARINER_DOWNLOADS__MAX_BYTES_PER_USER`
    #[serde(default = "default_downloads_max_bytes_per_user")]
    pub max_bytes_per_user: u64,

    /// Never let a copy consume the last bytes of the cache volume.
    /// Default: 2147483648 (2 GiB)
    /// Environment variable: `MARINER_DOWNLOADS__MIN_FREE_BYTES`
    #[serde(default = "default_downloads_min_free_bytes")]
    pub min_free_bytes: u64,

    /// Global download cache budget (0 = unlimited).
    /// Default: 107374182400 (100 GiB)
    /// Environment variable: `MARINER_DOWNLOADS__MAX_CACHE_BYTES`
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

// ---------------------------------------------------------------------------
// Marker (skip intro/credits) configuration
// ---------------------------------------------------------------------------

/// Skip intro/credits markers configuration.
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

/// Artwork image cache configuration.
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
    /// batch phase. This is an I/O-heavy, fully configurable trade-off; each
    /// worker briefly checks the DB for a fresh probe before spawning ffprobe.
    /// Default: 8.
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

/// Background-job scheduler configuration.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SchedulerConfig {
    /// Maximum scheduled jobs allowed to run concurrently. Bounds their
    /// combined read-pool pressure; jobs beyond the cap are left due and
    /// picked up by a later tick.
    ///
    /// Default: 2
    /// Environment variable: `MARINER_SCHEDULER__MAX_CONCURRENT_JOBS`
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

/// On-demand job queue configuration.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct JobsConfig {
    /// Maximum one-off jobs running at once across every kind. Per-kind limits
    /// come from each job's queue policy; this is the global guardrail that
    /// bounds combined CPU and read-pool pressure. Probe concurrency defaults
    /// to 8 (`enrichment.probe_max_concurrent`), so the default leaves room
    /// for a full scan-time probe pass.
    ///
    /// Default: 8
    /// Environment variable: `MARINER_JOBS__MAX_CONCURRENT`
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
