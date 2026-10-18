//! Media leaf configuration sections.
//!
//! Owned by `mariner-media`; composed into core's `Config` and enumerated by
//! core's `EDITABLE_SETTINGS` / `ConfigStore`.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const fn default_true() -> bool {
    true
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

    /// Pre-extract embedded text subtitles to WebVTT in the background after
    /// discovery, so a track's first play is a cache read instead of a
    /// full-file ffmpeg pass. Bounded by the subtitle job semaphore; bitmap
    /// tracks are skipped. Requires a restart to apply.
    ///
    /// Default: `true`.
    #[serde(default = "default_true")]
    pub pre_extract: bool,

    /// External provider download configuration.
    #[serde(default)]
    pub download: SubtitleDownloadConfig,
}

/// Per-provider subtitle download settings.
#[derive(Clone, Default, Deserialize, Serialize)]
pub struct SubtitleProviderConfig {
    /// Enable this provider. Off by default — it reaches the network and, for
    /// keyed providers, requires an API key.
    #[serde(default)]
    pub enabled: bool,

    /// Provider API key (never logged). Empty = the provider is not built.
    #[serde(default)]
    pub api_key: String,

    /// Optional base URL override (self-hosted compatible endpoints). Default:
    /// the provider's built-in URL.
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

/// Provider subtitle download configuration (the `[subtitles.download]`
/// section).
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct SubtitleDownloadConfig {
    /// Preferred ISO 639-1 languages for search/download.
    ///
    /// Default: empty (no language filter).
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
    /// ) — preserves 5.1 ac3/eac3 where the client can play it. The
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

    /// The HLS ladder's output video codec: `h264` (the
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
///  EMPTY by default since Issue 12: ac3/eac3 passthrough
/// is unplayable on desktop Chrome (MSE has no AC-3), so the feature is
/// opt-in for clients that can carry the bitstream (Safari, TV apps).
pub fn default_hls_audio_passthrough_codecs() -> Vec<String> {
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

/// mkv→fMP4 remux (Direct Stream) configuration.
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
const fn default_trickplay_hwaccel_time_budget() -> u64 {
    60
}

const fn default_trickplay_hwaccel_recovery_grace() -> u64 {
    900
}
