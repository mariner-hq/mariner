//! Media leaf configuration sections, owned by `mariner-media` and composed
//! into core's `Config`.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SubtitlesConfig {
    /// Where extracted tracks and WebVTT conversions are cached, written on first
    /// request and reused; never into the media directory. Default:
    /// `./data/subtitles`.
    #[serde(default = "default_subtitles_cache_dir")]
    pub cache_dir: PathBuf,

    /// Pre-extract embedded text subtitles to WebVTT after discovery, so a first
    /// play is a cache read rather than a full ffmpeg pass. Runs under the subtitle
    /// job semaphore; bitmap tracks are skipped. Needs a restart. Default: `true`.
    #[serde(default = "default_true")]
    pub pre_extract: bool,

    #[serde(default)]
    pub download: SubtitleDownloadConfig,
}

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct SubtitleProviderConfig {
    /// Off by default — it reaches the network and, for keyed providers, needs a key.
    #[serde(default)]
    pub enabled: bool,

    /// Never logged. Empty means the provider is not built.
    #[serde(default)]
    pub api_key: String,

    /// Override for self-hosted compatible endpoints; defaults to the provider's URL.
    #[serde(default)]
    pub base_url: Option<String>,
}

/// Redacting `Debug` — the API key must never reach a log line via `{:?}`.
impl std::fmt::Debug for SubtitleProviderConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SubtitleProviderConfig")
            .field("enabled", &self.enabled)
            .field(
                "api_key",
                &if self.api_key.is_empty() {
                    "<unset>"
                } else {
                    "<redacted>"
                },
            )
            .field("base_url", &self.base_url)
            .finish()
    }
}

/// The `[subtitles.download]` section.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct SubtitleDownloadConfig {
    /// Preferred ISO 639-1 languages for search and download; empty means no filter.
    #[serde(default)]
    pub languages: Vec<String>,

    /// OpenSubtitles.com (keyed).
    #[serde(default)]
    pub opensubtitles: SubtitleProviderConfig,

    /// SubDL (keyed).
    #[serde(default)]
    pub subdl: SubtitleProviderConfig,

    /// Podnapisi (keyless).
    #[serde(default)]
    pub podnapisi: SubtitleProviderConfig,
}

impl Default for SubtitlesConfig {
    fn default() -> Self {
        Self {
            cache_dir: default_subtitles_cache_dir(),
            pre_extract: true,
            download: SubtitleDownloadConfig::default(),
        }
    }
}

fn default_subtitles_cache_dir() -> PathBuf {
    PathBuf::from("./data/subtitles")
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct HlsConfig {
    /// Per-session HLS root: each session gets its own subdirectory, cleaned up
    /// after `segment_ttl_seconds` of inactivity. Default: `./data/hls`.
    #[serde(default = "default_hls_cache_dir")]
    pub cache_dir: PathBuf,

    /// Seconds without a segment or playlist request before a session directory
    /// is eligible for cleanup. Default: `3600` (1 hour).
    #[serde(default = "default_hls_segment_ttl")]
    pub segment_ttl_seconds: u64,

    /// How many HLS sessions may run at once — each is one ffmpeg process
    /// encoding the full ladder, so raising this multiplies CPU load. Extra tabs
    /// queue behind a 503 `Busy` the client retries. Default: `1`.
    #[serde(default = "default_hls_max_concurrent_sessions")]
    pub max_concurrent_sessions: usize,

    /// Per-user cap on concurrent HLS sessions, independent of the global limit.
    /// Without it one user could open many tabs (each with its own
    /// `client_session_id`) and hold every global slot. Only live transcodes count —
    /// completed sessions release their slot. Default: `1`.
    #[serde(default = "default_hls_max_sessions_per_user")]
    pub max_sessions_per_user: usize,

    /// How long a paused player may go without requesting a `.ts` segment before
    /// the transcode is suspended (SIGSTOP); playlist polls do not count.
    /// Default: `20`.
    #[serde(default = "default_hls_pause_grace")]
    pub pause_grace_seconds: u64,

    /// How long a session may go without any request before its transcode is
    /// killed and its directory removed. Default: `180`.
    #[serde(default = "default_hls_teardown_grace")]
    pub teardown_grace_seconds: u64,

    /// Whether the ladder keeps frames on the GPU end-to-end (`scale_vaapi` per
    /// tier, no CPU round-trip). VAAPI only; a failed GPU ladder falls back to the
    /// CPU chain, then software.
    #[serde(default = "default_hls_full_gpu_ladder")]
    pub full_gpu_ladder: bool,

    /// Source audio codecs copied into every variant instead of re-encoded to 128k
    /// AAC stereo (`-c:a copy`), preserving 5.1 ac3/eac3 where the client can play
    /// it; dts/truehd stay AAC (no browser MSE support). Empty by default: desktop
    /// Chrome cannot decode AC-3, so hls.js would filter out every variant. Enable
    /// only for clients that carry the bitstream.
    #[serde(default = "default_hls_audio_passthrough_codecs")]
    pub audio_passthrough_codecs: Vec<String>,

    /// The ladder's output video codec: `h264` (default), `hevc` or `av1`. HEVC/AV1
    /// are hardware-only and verified with a per-codec probe; a mechanism that
    /// cannot encode the codec falls back to the H.264 ladder.
    #[serde(default = "default_hls_output_video_codec")]
    pub output_video_codec: String,

    /// Output codec for explicit HDR/10-bit HLS requests: `off` disables the
    /// capability, `auto` (default) tries hardware HEVC 10-bit then hardware AV1
    /// 10-bit, and `hevc`/`av1` pin the codec. Streaming stays hardware-only.
    #[serde(default = "default_hls_hdr_output_video_codec")]
    pub hdr_output_video_codec: String,

    /// Maximum encoded media lead ahead of the furthest-behind active reader, in
    /// seconds. `0` disables lookahead pacing. Nonzero values must be at least 60.
    #[serde(default = "default_hls_zero_u64")]
    pub lookahead_limit_seconds: u64,

    /// Per-session directory byte budget. `0` disables per-session eviction.
    #[serde(default = "default_hls_zero_u64")]
    pub max_session_bytes: u64,

    /// Global HLS cache-root byte budget. `0` disables global eviction.
    #[serde(default = "default_hls_zero_u64")]
    pub max_cache_bytes: u64,

    /// Minimum history retained behind the furthest-behind active reader, in
    /// seconds. `0` adds no protection beyond already-consumed segments; nonzero
    /// values must be at least 60.
    #[serde(default = "default_hls_zero_u64")]
    pub seek_back_grace_seconds: u64,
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
            hdr_output_video_codec: default_hls_hdr_output_video_codec(),
            lookahead_limit_seconds: default_hls_zero_u64(),
            max_session_bytes: default_hls_zero_u64(),
            max_cache_bytes: default_hls_zero_u64(),
            seek_back_grace_seconds: default_hls_zero_u64(),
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

const fn default_hls_zero_u64() -> u64 {
    0
}

const fn default_hls_full_gpu_ladder() -> bool {
    true
}

/// Source audio codecs the ladder copies instead of re-encoding to AAC. Empty by
/// default: ac3/eac3 passthrough is unplayable on desktop Chrome (MSE has no AC-3),
/// so the feature is opt-in for clients that can carry the bitstream.
pub fn default_hls_audio_passthrough_codecs() -> Vec<String> {
    Vec::new()
}

fn default_hls_output_video_codec() -> String {
    "h264".to_owned()
}

fn default_hls_hdr_output_video_codec() -> String {
    "auto".to_owned()
}

const fn default_hls_max_concurrent_sessions() -> usize {
    1
}

const fn default_hls_max_sessions_per_user() -> usize {
    1
}

/// mkv→fMP4 remux (Direct Stream) configuration: sources the browser can play
/// but whose container it cannot are copied (`-c copy`, no re-encode) into a
/// cached fragmented MP4 served through the same Range machinery as direct play.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct RemuxConfig {
    /// Where remuxed fMP4 files are cached, one subdirectory per media item
    /// (`<item_id>/<mtime>-<size>.mp4`, keyed so a changed file re-remuxes).
    /// Default: `./data/remux`.
    #[serde(default = "default_remux_cache_dir")]
    pub cache_dir: PathBuf,

    /// How many remux subprocesses may run at once. A remux is far cheaper than a
    /// transcode, but it reads the whole source, so an unbounded count would
    /// thrash disk I/O. Default: `2`.
    #[serde(default = "default_remux_max_concurrent")]
    pub max_concurrent: usize,

    /// Time-to-live for cached remux files. Staleness is already caught on write by
    /// the mtime+size key; this TTL is the second-line eviction that stops the cache
    /// growing without bound (~1× the source per file), reaped on a half-TTL
    /// cadence. Default: `604800` (7 days).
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

/// Shared lifecycle limits for every streaming media path (HLS, remux, and
/// direct HTTP transcode). Timeouts are deadlines on waiting/progress, not
/// fixed delays; changing any of these requires a restart because the
/// services copy them when they are constructed.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct StreamingConfig {
    /// How long a request waits for a streaming slot before failing with a
    /// retryable busy error. Applies to HLS initial slot acquisition, remux,
    /// and direct HTTP transcode. Default: `15`.
    #[serde(default = "default_streaming_acquire_timeout")]
    pub acquire_timeout_seconds: u64,

    /// How long a streaming start may wait for its first sign of output (HLS
    /// master playlist or child exit; direct-transcode first stdout byte)
    /// before failing. Returns as soon as the output is ready. Default: `10`.
    #[serde(default = "default_streaming_startup_timeout")]
    pub startup_timeout_seconds: u64,

    /// How long a live producer may make neither output progress nor child CPU
    /// progress before the stall watchdog reaps it. Default: `300`.
    #[serde(default = "default_streaming_stall_timeout")]
    pub producer_stall_timeout_seconds: u64,

    /// Native players renew the same playback URL at this interval.
    #[serde(default = "default_grant_renewal")]
    pub playback_grant_renewal_seconds: u64,

    /// Maximum concurrent direct HTTP transcode sessions. Default: `2`.
    #[serde(default = "default_direct_transcode_max_concurrent")]
    pub direct_transcode_max_concurrent: usize,

    /// Enables HDR processing for encoded outputs: automatic HDR→SDR
    /// tone-mapping plus explicit HDR/10-bit output capability when true
    /// (default). When false, outputs keep the pre-HDR 8-bit behaviour and HDR
    /// output affordances are disabled.
    #[serde(default = "default_streaming_tonemap_enabled")]
    pub tonemap_enabled: bool,
}

impl Default for StreamingConfig {
    fn default() -> Self {
        Self {
            acquire_timeout_seconds: default_streaming_acquire_timeout(),
            startup_timeout_seconds: default_streaming_startup_timeout(),
            producer_stall_timeout_seconds: default_streaming_stall_timeout(),
            playback_grant_renewal_seconds: default_grant_renewal(),
            direct_transcode_max_concurrent: default_direct_transcode_max_concurrent(),
            tonemap_enabled: default_streaming_tonemap_enabled(),
        }
    }
}

pub const GRANT_RENEWAL_BOUNDS: (u64, u64) = (60, 1800);

pub const fn default_grant_renewal() -> u64 {
    300
}

const fn default_streaming_acquire_timeout() -> u64 {
    15
}

const fn default_streaming_startup_timeout() -> u64 {
    10
}

const fn default_streaming_stall_timeout() -> u64 {
    300
}

const fn default_direct_transcode_max_concurrent() -> usize {
    2
}

const fn default_streaming_tonemap_enabled() -> bool {
    true
}

/// Hardware-acceleration selection for one direction (encoding or decoding).
///
/// The admin UI shows one row: an enabled toggle plus a dropdown of the detected
/// devices ([`crate::hardware::detect_devices`]), so the user picks a GPU by name
/// and Mariner resolves the index. `device` stores the id `"<mechanism>:<index>"`.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct HardwareAccelSelection {
    /// Whether hardware acceleration is enabled for this direction; false means the
    /// operation always runs in software. Default: `true`.
    #[serde(default = "default_true")]
    pub enabled: bool,

    /// `"none"` (auto-detect: probe the candidates at startup and use the first that
    /// passes) or `"<mechanism>:<index>"` for a specific device.
    #[serde(default = "default_hardware_device")]
    pub device: String,
}

/// Unified hardware-acceleration configuration (the `[hardware]` section): one
/// block owns every accelerated operation — [`encoding`](Self::encoding) for the
/// HLS ladder and direct transcode, [`decoding`](Self::decoding) for trickplay.
/// There is no per-feature hwaccel config.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct HardwareConfig {
    /// Hardware-accelerated encoding (HLS ladder + direct transcode).
    #[serde(default)]
    pub encoding: HardwareAccelSelection,

    /// Hardware-accelerated decoding (trickplay sprite generation).
    #[serde(default)]
    pub decoding: HardwareAccelSelection,

    /// Probe the selected mechanisms once at startup and only enable them if the
    /// probe passes (compiled-in is not enough). Default: `true`.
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
    /// Wall-clock budget (seconds) for one hardware-accelerated generation job. A
    /// job at or beyond this is treated as pathologically slow and trips the
    /// circuit-breaker, which degrades trickplay to software decode until restart or
    /// a device change. `0` disables the slowness guard (hard failures still
    /// degrade). Applied at startup.
    #[serde(default = "default_trickplay_hwaccel_time_budget")]
    pub hwaccel_time_budget_secs: u64,
    /// Auto-heal grace period (seconds) after a hwaccel degrade: once it elapses the
    /// circuit-breaker re-probes even with an unchanged device set, so a transient
    /// driver/GPU hiccup cannot stick trickplay on software forever. `0` disables
    /// auto-heal (device-change re-arming only). Applied at startup.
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
const fn default_trickplay_hwaccel_time_budget() -> u64 {
    60
}

const fn default_trickplay_hwaccel_recovery_grace() -> u64 {
    900
}
