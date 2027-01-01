//! HLS adaptive-bitrate streaming: one ffmpeg pass writes `.ts`/`.m3u8` per
//! tier under `{cache_dir}/{session}/`, and `master.m3u8` appears only after
//! the first segment. Requires ffmpeg on `PATH`, resolved at runtime.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use thiserror::Error;
use tracing;

use crate::process::StderrHandle;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenditionTier {
    pub name: &'static str,
    pub width: u32,
    pub height: u32,
    pub video_bitrate_kbps: u32,
    /// Average bandwidth in bps for the `#EXT-X-STREAM-INF` tag.
    pub bandwidth: u32,
}

/// Fixed v1 ladder: three tiers, audio fixed at 128 kbps AAC.
pub const RENDITION_LADDER: &[RenditionTier] = &[
    RenditionTier {
        name: "1080p",
        width: 1920,
        height: 1080,
        video_bitrate_kbps: 5000,
        // video + audio + ~10% overhead
        bandwidth: 5_800_000,
    },
    RenditionTier {
        name: "720p",
        width: 1280,
        height: 720,
        video_bitrate_kbps: 2800,
        bandwidth: 3_300_000,
    },
    RenditionTier {
        name: "480p",
        width: 854,
        height: 480,
        video_bitrate_kbps: 1400,
        bandwidth: 1_700_000,
    },
];

/// Tiers that do not exceed the source resolution (no upscaling), in order.
pub fn active_tiers(source_height: u32) -> Vec<&'static RenditionTier> {
    RENDITION_LADDER
        .iter()
        .filter(|t| t.height <= source_height)
        .collect()
}

/// Passthrough tier at the source's own resolution, used below the ladder floor
/// (a 720×404 FLV still streams). Dims round down to even; bitrate scales with pixel area.
pub fn source_tier(width: u32, height: u32) -> RenditionTier {
    let w = width.max(2) - (width.max(2) % 2);
    let h = height.max(2) - (height.max(2) % 2);
    let area = (w * h) as f64;
    let bitrate = ((1400.0 * (area / (854.0 * 480.0))).round() as u32).clamp(400, 1400);
    RenditionTier {
        name: "source",
        width: w,
        height: h,
        video_bitrate_kbps: bitrate,
        // video + audio + ~10% overhead (mirrors the ladder's bandwidth math)
        bandwidth: bitrate * 1000 + 250_000,
    }
}

/// The downscale tiers that fit, or one passthrough tier below the floor, so a
/// session always has a rung. Unknown height yields an empty set.
pub fn resolve_tiers(source_width: u32, source_height: u32) -> Vec<RenditionTier> {
    let mut tiers: Vec<RenditionTier> = active_tiers(source_height).into_iter().cloned().collect();
    if tiers.is_empty() && source_height > 0 {
        tiers.push(source_tier(source_width, source_height));
    }
    tiers
}

/// A running HLS transcode. Dropping the handle kills the child, like `TranscodeSession`.
pub struct HlsTranscodeHandle {
    child: tokio::process::Child,
    session_dir: PathBuf,
    /// Retained stderr tail, drained continuously by the shared media helper.
    stderr: StderrHandle,
    /// True once `wait`/`try_wait` reaped the child, so `drop` must not `start_kill`
    /// it and log a spurious warning.
    reaped: bool,
}

impl std::fmt::Debug for HlsTranscodeHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HlsTranscodeHandle")
            .field("child_id", &self.child.id())
            .field("session_dir", &self.session_dir)
            .finish()
    }
}

impl HlsTranscodeHandle {
    pub async fn wait(&mut self) -> std::io::Result<std::process::ExitStatus> {
        let status = self.child.wait().await;
        self.reaped = true;
        status
    }

    /// Stop the transcode (`SIGTERM`, then bounded `SIGKILL`) and reap the child,
    /// returning the outcome so an unkillable D-state child is visible. Idempotent
    /// with `Drop`.
    pub async fn terminate(
        &mut self,
        policy: crate::process::StopPolicy,
    ) -> crate::process::ChildStop {
        let outcome = crate::process::stop_child(&mut self.child, policy).await;
        // Mark reaped so `Drop` does not `start_kill` a pid that is already gone.
        if outcome.is_reaped() {
            self.reaped = true;
        }
        outcome
    }

    pub fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        let status = self.child.try_wait();
        if matches!(status, Ok(Some(_))) {
            self.reaped = true;
        }
        status
    }

    pub fn session_dir(&self) -> &Path {
        &self.session_dir
    }

    /// The pid the pause watchdog suspends and resumes.
    pub fn pid(&self) -> Option<u32> {
        self.child.id()
    }

    pub async fn stderr_tail(&self) -> String {
        self.stderr.tail().await
    }

    /// The stderr tail once the drain reaches EOF, bounded by `timeout` — a
    /// just-exited process flushes immediately, but the task may not have been
    /// scheduled yet.
    pub async fn stderr_tail_settled(&self, timeout: Duration) -> String {
        self.stderr.tail_settled(timeout).await
    }
}

impl Drop for HlsTranscodeHandle {
    fn drop(&mut self) {
        // Reaped: `start_kill` would error and log a warning on every completed transcode.
        if self.reaped {
            return;
        }
        if let Err(e) = self.child.start_kill() {
            tracing::warn!(
                child_id = self.child.id(),
                error = %e,
                "failed to kill HLS transcode process on drop"
            );
        }
    }
}

#[derive(Error, Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum HlsError {
    #[error("ffmpeg not found on PATH")]
    FfmpegNotFound,

    #[error("failed to spawn ffmpeg: {0}")]
    SpawnError(String),

    #[error("source has no video stream; audio-only HLS is not supported in v1")]
    NoVideoStream,

    #[error("I/O error: {0}")]
    IoError(String),

    #[error("cannot determine source resolution")]
    UnknownResolution,
}

/// Fast preset for software x264/x265: enough to emit the first segment in a couple
/// of seconds on a mid-range CPU. Hardware encoders keep defaults.
const SOFTWARE_ENCODE_PRESET: &str = "veryfast";
/// libaom-av1's fastest `-cpu-used`, its analogue of `veryfast`.
const AV1_CPU_USED: &str = "8";

/// Per-stream encoder flags: fast preset for x264/x265, `-cpu-used` for AV1 (both
/// verified on ffmpeg 8/9). Hardware encoders keep their own vocabulary.
fn encoder_preset_args(video_encoder: &str) -> &'static [&'static str] {
    match video_encoder {
        "libx264" | "libx265" => &["-preset:v", SOFTWARE_ENCODE_PRESET],
        "libaom-av1" => &["-cpu-used:v", AV1_CPU_USED],
        _ => &[],
    }
}

/// How the ladder handles audio: AAC re-encode (wide compatibility), a bitstream
/// copy of the source's primary audio, or no audio output at all for video-only
/// sources. Verified on ffmpeg 8/9; the master playlist's CODECS reflects the real
/// codec.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HlsAudioMode {
    /// Re-encode every variant with the given encoder at 128k.
    Reencode(&'static str),
    Passthrough,
    /// A probed source with no audio stream: emit video-only variants and no
    /// audio references in the stream map or command.
    NoAudio,
}

/// What the probe told us about the source audio stream. Keeping the
/// "no probe reading" case distinct from "probed and found no audio" prevents an
/// unprobed audio-bearing file from silently losing its audio track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HlsAudioProbe<'a> {
    /// No probe row is available; assume audio may exist and re-encode safely.
    Unknown,
    /// The probe completed and found no audio stream.
    NoAudio,
    /// The probe found an audio stream with this codec.
    Codec(&'a str),
}

/// Passthrough when the source codec is whitelisted (ac3/eac3), no audio when a
/// completed probe found none, else AAC — codecs the TS muxer cannot carry stay
/// AAC. An unknown probe reading falls back to AAC re-encoding.
pub fn audio_mode_for(
    source: HlsAudioProbe<'_>,
    passthrough_codecs: &[impl AsRef<str>],
    default_encoder: &'static str,
) -> HlsAudioMode {
    match source {
        HlsAudioProbe::Unknown => HlsAudioMode::Reencode(default_encoder),
        HlsAudioProbe::NoAudio => HlsAudioMode::NoAudio,
        HlsAudioProbe::Codec(codec)
            if passthrough_codecs
                .iter()
                .any(|c| c.as_ref().eq_ignore_ascii_case(codec)) =>
        {
            HlsAudioMode::Passthrough
        }
        HlsAudioProbe::Codec(_) => HlsAudioMode::Reencode(default_encoder),
    }
}

/// Whether a source codec can feed the full-GPU VAAPI ladder: `scale_vaapi` needs
/// hardware surfaces, so mpeg4 ASP (refused by AMD drivers) must start on the CPU
/// chain. Static mechanism-level set; the service additionally gates AV1 on the boot
/// decode probe. Names are ffprobe's `codec_name` values.
pub fn vaapi_decodable_codec(codec: Option<&str>) -> bool {
    matches!(
        codec.map(str::to_ascii_lowercase).as_deref(),
        Some("h264" | "hevc" | "vp9" | "av1" | "mpeg2video" | "vc1")
    )
}

/// Effective ladder encoder for a source codec. The full-GPU ladder only runs for
/// VAAPI-decodable codecs, and AV1 only when the boot probe proved hw decode. AV1
/// without hw decode must also drop `-hwaccel vaapi`: its decoder fails to init and
/// the session dies with zero frames, so decode in dav1d and hwupload.
pub fn resolve_session_encoder(
    encoder: crate::hardware::LadderEncoder,
    codec: Option<&str>,
    av1_gpu_ladder: bool,
) -> crate::hardware::LadderEncoder {
    let mut encoder = encoder;
    if encoder.uses_gpu_ladder() {
        let codec_ok = match codec {
            Some(c) if c.eq_ignore_ascii_case("av1") => av1_gpu_ladder,
            _ => true,
        };
        if !codec_ok || !vaapi_decodable_codec(codec) {
            encoder = encoder.without_gpu_ladder();
        }
    }
    if encoder.hw_decode_enabled()
        && codec.is_some_and(|c| c.eq_ignore_ascii_case("av1"))
        && !av1_gpu_ladder
    {
        encoder = encoder.with_hw_decode(false);
    }
    encoder
}

/// The fallback chain: the CPU-chain variant of the ladder encoder (when it uses the
/// GPU ladder), then pure software. AV1's CPU-chain variant drops decode hwaccel too:
/// the boot probe's synthetic clip passes but real AV1 files are refused, so it must
/// decode in software or the session limps to pure software.
pub fn session_fallbacks(
    encoder: &crate::hardware::LadderEncoder,
    codec: Option<&str>,
    sw_video_enc: &str,
) -> Vec<crate::hardware::LadderEncoder> {
    let sw_encoder = crate::hardware::LadderEncoder::software();
    let mut fallbacks = Vec::new();
    if encoder.uses_gpu_ladder() {
        let mut cpu_chain = encoder.without_gpu_ladder();
        if codec.is_some_and(|c| c.eq_ignore_ascii_case("av1")) {
            cpu_chain = cpu_chain.with_hw_decode(false);
        }
        fallbacks.push(cpu_chain);
    }
    if encoder.name != sw_video_enc {
        fallbacks.push(sw_encoder);
    }
    fallbacks
}

/// An optional subtitle burn-in applied to the HLS video before the ladder split.
///
/// Bitmap subtitles are decoded from the embedded stream and composited with
/// ffmpeg's `overlay` filter (verified against the shipped ffmpeg 9.0.1); only
/// CPU frames can enter this graph, so callers disable the full-GPU VAAPI ladder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HlsBurnIn {
    /// Burn an embedded bitmap subtitle stream, identified by its absolute
    /// ffmpeg input stream index (`0:<index>`).
    EmbeddedBitmap { stream_index: i64 },
}

/// Spawn ffmpeg for an HLS session. `tiers` are already capped, `video_enc` is the
/// resolved ladder encoder, `audio` is re-encode or passthrough, and `start_seconds`
/// is the lazy transcode anchor (`0` = beginning). `audio_channels` caps the re-encode at 6.
/// `burn_in` composites an embedded bitmap subtitle stream before splitting/scale.
#[allow(clippy::too_many_arguments)]
pub async fn start_hls_transcode(
    input: &Path,
    output_dir: &Path,
    tiers: &[RenditionTier],
    video_enc: &crate::hardware::LadderEncoder,
    audio: HlsAudioMode,
    start_seconds: f64,
    audio_channels: Option<i64>,
    burn_in: Option<HlsBurnIn>,
) -> Result<HlsTranscodeHandle, HlsError> {
    start_hls_transcode_with_color(
        input,
        output_dir,
        tiers,
        video_enc,
        audio,
        start_seconds,
        audio_channels,
        None,
        burn_in,
        &crate::color::ColorPlan::LegacySdr,
    )
    .await
}

/// Spawn ffmpeg for an HLS session with an explicit HDR/color plan.
#[allow(clippy::too_many_arguments)]
pub async fn start_hls_transcode_with_color(
    input: &Path,
    output_dir: &Path,
    tiers: &[RenditionTier],
    video_enc: &crate::hardware::LadderEncoder,
    audio: HlsAudioMode,
    start_seconds: f64,
    audio_channels: Option<i64>,
    audio_index: Option<i64>,
    burn_in: Option<HlsBurnIn>,
    color: &crate::color::ColorPlan,
) -> Result<HlsTranscodeHandle, HlsError> {
    if tiers.is_empty() {
        return Err(HlsError::NoVideoStream);
    }

    // Create tier subdirectories before ffmpeg starts writing into them.
    for tier in tiers {
        let tier_dir = output_dir.join(tier.name);
        tokio::fs::create_dir_all(&tier_dir).await.map_err(|e| {
            HlsError::IoError(format!(
                "failed to create tier dir {}: {e}",
                tier_dir.display()
            ))
        })?;
    }

    let filter_complex = build_hls_filter_complex_with_color(tiers, video_enc, burn_in, color);

    let mut cmd: tokio::process::Command = build_hls_command_with_color(
        input,
        output_dir,
        tiers,
        video_enc,
        audio,
        start_seconds,
        audio_channels,
        audio_index,
        &filter_complex,
        color,
    )
    .into();

    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => HlsError::FfmpegNotFound,
        _ => HlsError::SpawnError(e.to_string()),
    })?;

    // Drain stderr into the shared bounded tail. The pipe must be read
    // continuously (a full pipe would block ffmpeg mid-transcode) and the tail
    // gives the failure diagnostics a real error message to log instead of
    // silence.
    let stderr = child
        .stderr
        .take()
        .map(StderrHandle::spawn)
        .unwrap_or_default();

    Ok(HlsTranscodeHandle {
        child,
        session_dir: output_dir.to_path_buf(),
        stderr,
        reaped: false,
    })
}

/// Build the filter_complex graph: optional bitmap burn-in, then split + scale
/// each tier. Burn-in runs on the source-resolution CPU frames before the split so
/// every rendition gets the subtitle and the graph never touches VAAPI surfaces.
#[cfg(test)]
fn build_hls_filter_complex(
    tiers: &[RenditionTier],
    video_enc: &crate::hardware::LadderEncoder,
    burn_in: Option<HlsBurnIn>,
) -> String {
    build_hls_filter_complex_with_color(
        tiers,
        video_enc,
        burn_in,
        &crate::color::ColorPlan::LegacySdr,
    )
}

fn build_hls_filter_complex_with_color(
    tiers: &[RenditionTier],
    video_enc: &crate::hardware::LadderEncoder,
    burn_in: Option<HlsBurnIn>,
    color: &crate::color::ColorPlan,
) -> String {
    let mut filter_parts = Vec::with_capacity(tiers.len() + 3);
    let mut source = match burn_in {
        Some(HlsBurnIn::EmbeddedBitmap { stream_index }) => {
            // Pass the main video through after the subtitle stream ends and do
            // not hold the last bitmap on screen; `shortest=1` would truncate
            // the output at the last cue.
            filter_parts.push(format!(
                "[0:v][0:{stream_index}]overlay=eof_action=pass:repeatlast=0[vburn]"
            ));
            "vburn"
        }
        None => "0:v",
    };
    if let Some(tone_map) = color.tone_map_filter() {
        filter_parts.push(format!("[{source}]{tone_map}[vtm]"));
        source = "vtm";
    }
    let split_labels: Vec<String> = (0..tiers.len()).map(|i| format!("v{i}")).collect();
    filter_parts.push(format!(
        "[{source}]split={}{}",
        tiers.len(),
        split_labels
            .iter()
            .map(|l| format!("[{l}]"))
            .collect::<Vec<_>>()
            .join("")
    ));
    for (i, tier) in tiers.iter().enumerate() {
        filter_parts.push(tier_filter_chain_with_color(i, tier, video_enc, color));
    }
    filter_parts.join(";")
}

/// Build the ffmpeg command without spawning it, so tests can assert the args.
/// `start_hls_transcode` converts it to a tokio command.
/// The per-tier filter chain: full-GPU `scale_vaapi` or the CPU chain (scale + pad +
/// 8-bit format + optional hwupload).
#[cfg(test)]
fn tier_filter_chain(
    i: usize,
    tier: &RenditionTier,
    video_enc: &crate::hardware::LadderEncoder,
) -> String {
    tier_filter_chain_with_color(i, tier, video_enc, &crate::color::ColorPlan::LegacySdr)
}

fn tier_filter_chain_with_color(
    i: usize,
    tier: &RenditionTier,
    video_enc: &crate::hardware::LadderEncoder,
    color: &crate::color::ColorPlan,
) -> String {
    if video_enc.uses_gpu_ladder() && *color == crate::color::ColorPlan::LegacySdr {
        // Fix F: keep frames on the GPU — decode stays on the surface
        // (`-hwaccel_output_format vaapi`), `scale_vaapi` scales, the encoder
        // receives VAAPI frames; no download round-trip. `format=nv12` is required:
        // a 10-bit source would otherwise reach h264_vaapi and die.
        return format!(
            "[v{i}]scale_vaapi=w={w}:h={h}:force_original_aspect_ratio=decrease:format=nv12[v{i}out]",
            w = tier.width,
            h = tier.height,
        );
    }
    // The CPU chain forces an explicit pixel format in the graph: a high-bit-depth
    // source survives `scale` unchanged, and NVENC may then pick a format the
    // encoder rejects. HDR/10-bit plans select `yuv420p10le`; SDR forces `yuv420p`.
    format!(
        "[v{i}]scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,format={fmt}{upload}[v{i}out]",
        w = tier.width,
        h = tier.height,
        fmt = color.output_pix_fmt(),
        upload = video_enc.filter_suffix_for(color.is_ten_bit()),
    )
}

// Deliberate style exception (same as `TrickplayService::new`): one param per knob.
#[allow(clippy::too_many_arguments)]
#[cfg(test)]
fn build_hls_command(
    input: &Path,
    output_dir: &Path,
    tiers: &[RenditionTier],
    video_enc: &crate::hardware::LadderEncoder,
    audio: HlsAudioMode,
    start_seconds: f64,
    audio_channels: Option<i64>,
    filter_complex: &str,
) -> std::process::Command {
    build_hls_command_with_color(
        input,
        output_dir,
        tiers,
        video_enc,
        audio,
        start_seconds,
        audio_channels,
        None,
        filter_complex,
        &crate::color::ColorPlan::LegacySdr,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_hls_command_with_color(
    input: &Path,
    output_dir: &Path,
    tiers: &[RenditionTier],
    video_enc: &crate::hardware::LadderEncoder,
    audio: HlsAudioMode,
    start_seconds: f64,
    audio_channels: Option<i64>,
    audio_index: Option<i64>,
    filter_complex: &str,
    color: &crate::color::ColorPlan,
) -> std::process::Command {
    let mut cmd = std::process::Command::new("ffmpeg");

    // Fast input seek: `-ss` before `-i` seeks the demuxer, so a lazy transcode
    // starts at the requested position. GOPs are ~2s, well inside a 6s segment.
    if start_seconds > 0.0 {
        cmd.arg("-ss").arg(format!("{start_seconds:.3}"));
    }

    cmd.arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        // Hardware decode on the same GPU; must precede `-i`, and VAAPI's
        // `-vaapi_device` doubles as the decode device init.
        .args(video_enc.decode_flags());
    // Keep decoded frames on the GPU so `scale_vaapi` + the surface-fed encoder
    // never round-trip through RAM (VAAPI GPU ladder only).
    if video_enc.uses_gpu_ladder() && *color == crate::color::ColorPlan::LegacySdr {
        cmd.arg("-hwaccel_output_format").arg("vaapi");
    }
    cmd.args(&video_enc.input_flags)
        .arg("-i")
        .arg(crate::transcode::anchored_input(input))
        .arg("-filter_complex")
        .arg(filter_complex);

    // Audio is re-encoded per variant: the HLS muxer rejects one audio stream
    // referenced by several variants ("Same elementary stream found more than once").
    for (i, tier) in tiers.iter().enumerate() {
        cmd.arg("-map").arg(format!("[v{i}out]"));
        cmd.arg(format!("-c:v:{i}")).arg(video_enc.name);
        // Force 8-bit 4:2:0 for both NVENC and libx264 (high bit depth makes NVENC
        // fail `CreateInputBuffer` and can leave libx264 black). The `v:` prefix
        // targets the i-th VIDEO output; a bare index would hit an audio stream and
        // be silently dropped. Skipped for VAAPI, whose graph owns the input format.
        if video_enc.allows_pixel_format_override() {
            cmd.arg(format!("-pix_fmt:v:{i}"))
                .arg(color.output_pix_fmt());
        }
        for (flag, value) in color.color_tags() {
            cmd.arg(format!("{flag}:v:{i}")).arg(value);
        }
        // Mechanism-global device flags (e.g. `-gpu 0`, `-vaapi_device …`), applied
        // to every encoder instance.
        for flag in &video_enc.flags {
            cmd.arg(flag);
        }
        cmd.arg(format!("-b:v:{i}"))
            .arg(format!("{}k", tier.video_bitrate_kbps));
        // `-g` is generic to libx264 and h264_nvenc; `-keyint_min`/`+cgop` are
        // x264-only and make NVENC reject its config, which is why the init probe
        // passes while the real session falls back. The `v:` prefix stops the flag
        // landing on the tier's audio stream and being dropped.
        cmd.arg(format!("-g:v:{i}")).arg("48");
        // x264/x265 share `-keyint_min`/`+cgop`; libaom-av1 gets only the generic `-g`.
        if matches!(video_enc.name, "libx264" | "libx265") {
            cmd.arg(format!("-keyint_min:v:{i}")).arg("48");
            // Force closed GOPs so segments are independently decodable.
            cmd.arg(format!("-flags:v:{i}")).arg("+cgop");
        }
        if !matches!(audio, HlsAudioMode::NoAudio) {
            // Defensive optional map; the real stream map below still omits audio
            // for probed video-only sources so ffmpeg never receives an `a:i`.
            cmd.arg("-map")
                .arg(audio_index.map_or_else(|| "0:a:0?".to_owned(), |i| format!("0:{i}")));
            // Passthrough copies the source bitstream per variant; the re-encode path
            // keeps its encoder and 128k bitrate (meaningless for copy, so omitted).
            match audio {
                HlsAudioMode::Reencode(encoder) => {
                    cmd.arg(format!("-c:a:{i}")).arg(encoder);
                    cmd.arg(format!("-b:a:{i}")).arg("128k");
                    // ADTS cannot represent >7 channels (Atmos 5.1.2/7.1.4), so re-encode
                    // >6 as 5.1. The `a:` prefix is load-bearing: a bare index resolves to
                    // the tier's video stream and is silently dropped, so the cap must
                    // target the i-th AUDIO output.
                    if audio_channels.is_some_and(|ch| ch > 6) {
                        cmd.arg(format!("-ac:a:{i}")).arg("6");
                    }
                    // ac3/eac3 decode to 5.1(side), which AAC can only express via a PCE
                    // (channel_configuration=0) that hls.js cannot parse, so it fails the
                    // first segment. Normalising to standard 5.1 (BL/BR) is a pure channel
                    // reorder, and `-ac 6` above handles 7/8ch.
                    if audio_channels.is_some_and(|ch| ch == 6) {
                        cmd.arg(format!("-filter:a:{i}"))
                            .arg("aformat=channel_layouts=5.1");
                    }
                }
                HlsAudioMode::Passthrough => {
                    cmd.arg(format!("-c:a:{i}")).arg("copy");
                }
                HlsAudioMode::NoAudio => {}
            }
        }
    }

    // Fast preset so the first segment lands quickly; the `v` specifier applies it
    // to every video output. Hardware keeps defaults.
    cmd.args(encoder_preset_args(video_enc.name));

    cmd.arg("-f").arg("hls");
    cmd.arg("-hls_time").arg("6");
    cmd.arg("-hls_list_size").arg("0"); // keep all segments in playlist
    // `temp_file` writes each segment under a temp name and renames on close, so a
    // guessed URL never observes a partial segment (the route also requires the
    // playlist to reference it).
    cmd.arg("-hls_flags").arg("independent_segments+temp_file");
    cmd.arg("-hls_segment_type").arg("mpegts"); //  ts segments

    // One variant per (video, audio) pair, named after its tier so `%v` expands to
    // 1080p/720p/480p. The code creates tier dirs by that name and the master
    // playlist references it, so a numeric `%v` would make quality switches 404.
    let var_stream_parts: Vec<String> = (0..tiers.len())
        .map(|i| match audio {
            HlsAudioMode::NoAudio => format!("v:{i},name:{}", tiers[i].name),
            _ => format!("v:{i},a:{i},name:{}", tiers[i].name),
        })
        .collect();
    cmd.arg("-var_stream_map").arg(var_stream_parts.join(" "));

    // Master playlist is written by ffmpeg into the output dir with relative URLs.
    cmd.arg("-master_pl_name").arg("master.m3u8");

    cmd.arg("-hls_segment_filename")
        .arg(format!("{}/%v/segment_%03d.ts", output_dir.display()));

    // Each variant playlist goes in its tier subdir; `%v` is the stream index label.
    cmd.arg(format!("{}/%v/playlist.m3u8", output_dir.display()));

    cmd
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupState {
    /// Exited within the grace: a startup failure or a completed short tail, both
    /// handled by the caller.
    Exited,
    /// Master appeared while running, so the stage is healthy (ffmpeg writes it after
    /// the first segment). The fast path.
    Ready,
    /// Grace elapsed with no master yet (slow first segment); the caller's bounded
    /// manifest wait takes over.
    Running,
}

/// Poll interval for the startup wait: fine enough for a ~200–500 ms first segment.
const STARTUP_POLL: Duration = Duration::from_millis(100);

/// Wait up to `grace` for the transcode to exit or write its master playlist. A
/// healthy encoder never exits, so the master is the positive health signal; Ready
/// lets the caller return as soon as the first segment lands. An exit always wins
/// over a master, and the caller's exit logic handles it.
pub async fn wait_for_startup(
    handle: &mut HlsTranscodeHandle,
    master_playlist: &Path,
    grace: Duration,
) -> std::io::Result<StartupState> {
    let deadline = tokio::time::Instant::now() + grace;
    loop {
        if handle.try_wait()?.is_some() {
            return Ok(StartupState::Exited);
        }
        if tokio::fs::try_exists(master_playlist)
            .await
            .unwrap_or(false)
        {
            return Ok(StartupState::Ready);
        }
        if tokio::time::Instant::now() >= deadline {
            return Ok(StartupState::Running);
        }
        tokio::time::sleep(STARTUP_POLL).await;
    }
}

/// Whether a fast exit is a genuine startup failure, the only case that retries the
/// fallback chain. A successful exit — with a master (finished tail) or without one
/// (dead anchor) — is an anchor/source property owned by the anchor check; cascading
/// it strands the session on software.
pub fn should_fallback_on_fast_exit(exit_success: bool) -> bool {
    !exit_success
}

pub async fn create_session_dir(cache_dir: &Path) -> Result<PathBuf, HlsError> {
    let uuid = new_session_id();
    let dir = cache_dir.join(&uuid);
    tokio::fs::create_dir_all(&dir).await.map_err(|e| {
        HlsError::IoError(format!(
            "failed to create session dir {}: {e}",
            dir.display()
        ))
    })?;
    Ok(dir)
}

fn new_session_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Whether `id` is a UUID. The serving route validates the URL segment before
/// joining it into the cache dir, so `..` never reaches the filesystem.
pub fn is_valid_session_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok()
}

/// Lexically resolve a wildcard file path inside a session dir. The tail arrives
/// with a leading `/` (one is stripped) and is rejected if it contains `..`, a NUL,
/// or would replace the base when joined. Callers must still canonicalize before
/// opening to catch symlink escapes; this guard runs first.
pub fn resolve_session_file_path(session_dir: &Path, file_path: &str) -> Option<PathBuf> {
    if file_path.contains('\0') {
        return None;
    }
    let relative = file_path.strip_prefix('/').unwrap_or(file_path);
    if Path::new(relative)
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return None;
    }
    let resolved = session_dir.join(relative);
    resolved.starts_with(session_dir).then_some(resolved)
}

/// Whether the media playlist references `segment_file`. ffmpeg appends a segment's
/// entry only after closing it, so playlist membership plus `temp_file` means the
/// final `.ts` name never holds a partial segment.
pub fn playlist_references_segment(playlist: &str, segment_file: &str) -> bool {
    playlist.lines().any(|line| {
        let line = line.trim();
        !line.is_empty() && !line.starts_with('#') && line == segment_file
    })
}

/// A `.ts` is servable only when it resolves inside the session dir, its tier
/// playlist references it, and it is non-empty; otherwise 404, so a client never
/// gets a truncated segment.
pub async fn segment_is_complete(session_dir: &Path, file_path: &str) -> bool {
    let Some(resolved) = resolve_session_file_path(session_dir, file_path) else {
        return false;
    };
    let Some(file_name) = resolved.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    if !file_name.ends_with(".ts") {
        return false;
    }
    let Some(tier_dir) = resolved.parent().filter(|p| *p != session_dir) else {
        // ffmpeg writes segments under a tier dir, never at the session root.
        return false;
    };
    let playlist = match tokio::fs::read_to_string(tier_dir.join("playlist.m3u8")).await {
        Ok(playlist) => playlist,
        Err(_) => return false,
    };
    if !playlist_references_segment(&playlist, file_name) {
        return false;
    }
    tokio::fs::metadata(&resolved)
        .await
        .map(|meta| meta.len() > 0)
        .unwrap_or(false)
}

/// Remove session dirs older than `ttl`; returns how many.
pub async fn cleanup_expired(cache_dir: &Path, ttl: Duration) -> Result<u64, HlsError> {
    let now = SystemTime::now();
    let cutoff = now.checked_sub(ttl).unwrap_or(UNIX_EPOCH);

    let mut removed: u64 = 0;

    let mut entries = tokio::fs::read_dir(cache_dir).await.map_err(|e| {
        HlsError::IoError(format!(
            "failed to read cache dir {}: {e}",
            cache_dir.display()
        ))
    })?;

    while let Some(entry) = entries
        .next_entry()
        .await
        .map_err(|e| HlsError::IoError(format!("failed to read dir entry: {e}")))?
    {
        // Async file-type probe (never a blocking std::fs stat on the executor).
        let is_dir = match entry.file_type().await {
            Ok(ft) => ft.is_dir(),
            Err(_) => continue,
        };
        if !is_dir {
            continue;
        }

        let modified = match entry.metadata().await {
            Ok(m) => match m.modified() {
                Ok(t) => t,
                Err(_) => continue,
            },
            Err(_) => continue,
        };

        if modified < cutoff {
            let path = entry.path();
            if let Err(e) = tokio::fs::remove_dir_all(&path).await {
                tracing::warn!(
                    path = %path.display(),
                    error = %e,
                    "failed to clean up expired HLS session directory"
                );
            } else {
                removed += 1;
                tracing::debug!(
                    path = %path.display(),
                    "cleaned up expired HLS session"
                );
            }
        }
    }

    Ok(removed)
}

/// Touch the dir mtime so cleanup sees activity. `cleanup_expired` keys off the
/// DIRECTORY's mtime, and this is throttled to a stat-and-skip because segment
/// requests arrive every 2–6s per rendition.
pub async fn touch_session_dir(session_dir: &Path) -> Result<(), HlsError> {
    const TOUCH_INTERVAL: Duration = Duration::from_secs(15);
    if let Ok(meta) = tokio::fs::metadata(session_dir).await
        && let Ok(modified) = meta.modified()
        && let Ok(age) = modified.elapsed()
        && age < TOUCH_INTERVAL
    {
        return Ok(());
    }
    // Update the dir mtime in place — one open + utimensat, no content write (a
    // marker file never changed the dir mtime).
    let now = SystemTime::now();
    let file = tokio::fs::File::open(session_dir).await.map_err(|e| {
        HlsError::IoError(format!(
            "failed to open session dir {} for touch: {e}",
            session_dir.display()
        ))
    })?;
    // `set_times` is std-only; `into_std` hands the handle over for one utimensat. A
    // single stateless syscall needs no spawn_blocking.
    file.into_std()
        .await
        .set_times(std::fs::FileTimes::new().set_modified(now))
        .map_err(|e| {
            HlsError::IoError(format!(
                "failed to touch session dir {}: {e}",
                session_dir.display()
            ))
        })?;
    Ok(())
}

/// The first segment referenced by a REAL (positive-`#EXTINF`) entry — a dead
/// anchor writes at most an `#EXTINF:0` junk entry or nothing.
fn first_positive_segment(playlist: &str) -> Option<String> {
    let lines: Vec<&str> = playlist.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if !trimmed.starts_with("#EXTINF:") {
            continue;
        }
        let positive = trimmed
            .strip_prefix("#EXTINF:")
            .and_then(|rest| rest.split(',').next())
            .and_then(|n| n.trim().parse::<f64>().ok())
            .is_some_and(|value| value > 0.01);
        if !positive {
            continue;
        }
        for next in &lines[i + 1..] {
            let next = next.trim();
            if next.is_empty() || next.starts_with('#') {
                continue;
            }
            return Some(next.to_string());
        }
    }
    None
}

/// Whether the segment actually carries video packets (ffprobe `-count_packets`). A
/// past-the-video anchor can write positive-`#EXTINF` audio-only segments: the
/// playlist claims content but the client stalls waiting for a frame. `None` =
/// ffprobe failed to run, and the caller decides.
async fn segment_has_video(ffprobe: &Path, segment: &Path) -> Option<bool> {
    // Bounded because this runs inside the slot-holding anchor retry: a stalled probe
    // would pin the single transcode slot.
    let output = match tokio::time::timeout(
        std::time::Duration::from_secs(15),
        tokio::process::Command::new(ffprobe)
            .args([
                "-v",
                "error",
                "-count_packets",
                "-show_entries",
                "stream=codec_type,nb_read_packets",
                "-of",
                "csv=p=0",
            ])
            .arg(segment)
            .output(),
    )
    .await
    {
        Ok(Ok(out)) if out.status.success() => out,
        _ => return None,
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout.lines() {
        let Some(rest) = line.trim().strip_prefix("video,") else {
            continue;
        };
        // `nb_read_packets` prints "N/A" when the video stream has zero packets,
        // i.e. no playable video.
        let packets = rest.trim().parse::<u64>().unwrap_or(0);
        return Some(packets > 0);
    }
    Some(false)
}

/// Whether any rendition produced a REAL playable segment: a positive-`#EXTINF`
/// entry whose segment carries video packets. A dead anchor writes junk or audio-only
/// segments, and neither may pass as a finished tail. If every probe fails, the
/// playlist-only verdict stands so a healthy session is not churned.
async fn session_has_playable_content_with_ffprobe(session_dir: &Path, ffprobe: &Path) -> bool {
    let Ok(mut tiers) = tokio::fs::read_dir(session_dir).await else {
        return false;
    };
    let mut candidates: Vec<PathBuf> = Vec::new();
    while let Ok(Some(entry)) = tiers.next_entry().await {
        if !entry.file_type().await.map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        let Ok(text) = tokio::fs::read_to_string(entry.path().join("playlist.m3u8")).await else {
            continue;
        };
        if let Some(file) = first_positive_segment(&text) {
            candidates.push(entry.path().join(file));
        }
    }
    if candidates.is_empty() {
        return false; // no real segments anywhere — the dead-anchor junk shape
    }
    for segment in &candidates {
        if let Some(has_video) = segment_has_video(ffprobe, segment).await {
            return has_video;
        }
    }
    // Every probe failed: trust the playlist.
    true
}

pub async fn session_has_playable_content(session_dir: &Path) -> bool {
    session_has_playable_content_with_ffprobe(session_dir, Path::new(crate::probe::FFPROBE)).await
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rendition_ladder_has_three_tiers() {
        assert_eq!(RENDITION_LADDER.len(), 3);
    }

    // ---- Property tests: untrusted HLS paths and session ids ----

    use proptest::prelude::*;
    use proptest::test_runner::{Config, RngAlgorithm, TestRng, TestRunner};

    /// Run one property with a fixed seed and a CI-sized case count.
    fn assert_property<S: Strategy>(
        strategy: S,
        check: impl Fn(S::Value) -> Result<(), TestCaseError>,
    ) {
        let config = Config {
            cases: 128,
            ..Config::default()
        };
        let rng = TestRng::deterministic_rng(RngAlgorithm::ChaCha);
        let mut runner = TestRunner::new_with_rng(config, rng);
        runner
            .run(&strategy, check)
            .expect("property must hold for every generated HLS path");
    }

    fn arbitrary_file_path() -> impl Strategy<Value = String> {
        prop_oneof![
            4 => proptest::collection::vec(any::<char>(), 0..80).prop_map(String::from_iter),
            1 => proptest::sample::select(vec![
                String::new(),
                "master.m3u8".to_owned(),
                "1080p/segment_000.ts".to_owned(),
                "..".to_owned(),
                "../other/file.m3u8".to_owned(),
                "a/../../b.ts".to_owned(),
                "/etc/passwd".to_owned(),
                "//etc/passwd".to_owned(),
                "/../outside.ts".to_owned(),
                "./..".to_owned(),
                "..\\windows\\system32".to_owned(),
                "foo..bar.ts".to_owned(),
                "a\u{0}b.ts".to_owned(),
                "\u{0}".to_owned(),
            ]),
        ]
    }

    /// The guard never panics and never returns a path outside the session dir: NUL,
    /// `..`, and absolute tails are rejected.
    #[test]
    fn session_file_paths_can_never_escape_the_session_dir() {
        let session_dir = Path::new("/cache/hls/6f1c9a3e-0000-4000-8000-000000000000");
        assert_property(arbitrary_file_path(), |file_path| {
            let resolved = resolve_session_file_path(session_dir, &file_path);
            if file_path.contains('\0') {
                prop_assert_eq!(resolved, None);
                return Ok(());
            }
            if let Some(resolved) = resolved {
                prop_assert!(
                    resolved.starts_with(session_dir),
                    "resolved path escaped the session dir: {file_path:?} -> {resolved:?}"
                );
                let relative = file_path.strip_prefix('/').unwrap_or(&file_path);
                prop_assert!(
                    !Path::new(relative)
                        .components()
                        .any(|c| matches!(c, std::path::Component::ParentDir)),
                    "a `..` component must be rejected: {file_path:?}"
                );
            }
            Ok(())
        });
    }

    fn arbitrary_session_id() -> impl Strategy<Value = String> {
        prop_oneof![
            4 => proptest::collection::vec(any::<char>(), 0..64).prop_map(String::from_iter),
            1 => proptest::sample::select(vec![
                String::new(),
                "..".to_owned(),
                "../6f1c9a3e-0000-4000-8000-000000000000".to_owned(),
                "/etc/passwd".to_owned(),
                "6f1c9a3e-0000-4000-8000-000000000000".to_owned(),
                "6f1c9a3e000040008000000000000000".to_owned(),
                "{6f1c9a3e-0000-4000-8000-000000000000}".to_owned(),
                "a\u{0}b".to_owned(),
            ]),
        ]
    }

    /// An accepted id is one normal path component, so joining it stays under the cache dir.
    #[test]
    fn accepted_session_ids_are_a_single_safe_component() {
        let cache_dir = Path::new("/cache/hls");
        assert_property(arbitrary_session_id(), |session_id| {
            if is_valid_session_id(&session_id) {
                let components: Vec<_> = Path::new(&session_id).components().collect();
                prop_assert_eq!(components.len(), 1, "session id {:?}", session_id);
                prop_assert!(matches!(components[0], std::path::Component::Normal(_)));
                prop_assert!(!session_id.contains('\0'));
                let joined = cache_dir.join(&session_id);
                prop_assert!(joined.starts_with(cache_dir));
            }
            Ok(())
        });
    }

    #[tokio::test]
    async fn segment_completeness_requires_a_playlist_reference_and_bytes() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let session = tmp.path().join("session");
        let tier = session.join("720p");
        tokio::fs::create_dir_all(&tier).await.unwrap();

        // A referenced, non-empty segment is complete.
        tokio::fs::write(tier.join("segment_000.ts"), b"full segment")
            .await
            .unwrap();
        tokio::fs::write(
            tier.join("playlist.m3u8"),
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXTINF:6.000000,\nsegment_000.ts\n",
        )
        .await
        .unwrap();
        assert!(segment_is_complete(&session, "720p/segment_000.ts").await);

        // A segment on disk but not yet in the playlist is not served (the
        // partial-segment guard).
        tokio::fs::write(tier.join("segment_001.ts"), b"partial")
            .await
            .unwrap();
        assert!(!segment_is_complete(&session, "720p/segment_001.ts").await);

        // A referenced but empty segment is incomplete too.
        tokio::fs::write(tier.join("segment_002.ts"), b"")
            .await
            .unwrap();
        tokio::fs::write(
            tier.join("playlist.m3u8"),
            "#EXTM3U\n#EXTINF:6.0,\nsegment_000.ts\n#EXTINF:6.0,\nsegment_002.ts\n",
        )
        .await
        .unwrap();
        assert!(!segment_is_complete(&session, "720p/segment_002.ts").await);

        // `.ts` at the session root / unknown tier / traversal: never complete.
        assert!(!segment_is_complete(&session, "segment_000.ts").await);
        assert!(!segment_is_complete(&session, "360p/segment_000.ts").await);
        assert!(!segment_is_complete(&session, "../720p/segment_000.ts").await);
    }

    #[test]
    fn playlist_reference_parser_ignores_tags_comments_and_blank_lines() {
        let playlist = "#EXTM3U\n#EXTINF:6.0,\nsegment_000.ts\n\n#EXT-X-ENDLIST\n";
        assert!(playlist_references_segment(playlist, "segment_000.ts"));
        assert!(!playlist_references_segment(playlist, "#EXTINF:6.0,"));
        assert!(!playlist_references_segment(playlist, "segment_001.ts"));
    }

    #[test]
    fn build_hls_command_marks_segments_temporary_until_closed() {
        // The muxer renames a segment only when complete, so a guessed URL never sees
        // a partial `.ts`.
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..1],
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=1[v0];[v0]scale=1920:1080[v0out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
        let flags = args
            .iter()
            .position(|a| a == "-hls_flags")
            .map(|i| args[i + 1].clone())
            .expect("-hls_flags must be emitted");
        assert!(
            flags.split('+').any(|flag| flag == "temp_file"),
            "segments must be renamed only when complete, got {flags}"
        );
        assert!(
            flags.split('+').any(|flag| flag == "independent_segments"),
            "independent segments stay enabled, got {flags}"
        );
        assert_eq!(
            args.iter()
                .position(|a| a == "-hls_list_size")
                .map(|i| args[i + 1].as_str()),
            Some("0"),
            "the playlist must keep every referenced segment"
        );
    }

    #[test]
    fn encoder_preset_args_sets_fast_preset_for_software_encoders() {
        // x264/x265 share `-preset`; libaom-av1 uses `-cpu-used` (verified on ffmpeg 8/9).
        assert_eq!(encoder_preset_args("libx264"), &["-preset:v", "veryfast"]);
        assert_eq!(encoder_preset_args("libx265"), &["-preset:v", "veryfast"]);
        assert_eq!(encoder_preset_args("libaom-av1"), &["-cpu-used:v", "8"]);
    }

    #[test]
    fn encoder_preset_args_leaves_hardware_encoders_at_defaults() {
        assert!(encoder_preset_args("h264_nvenc").is_empty());
        assert!(encoder_preset_args("hevc_nvenc").is_empty());
        assert!(encoder_preset_args("hevc_vaapi").is_empty());
        assert!(encoder_preset_args("av1_vaapi").is_empty());
    }

    #[test]
    fn active_tiers_caps_at_source_height() {
        // 720p source → only 720p and 480p tiers (no 1080p).
        let tiers = active_tiers(720);
        assert_eq!(tiers.len(), 2);
        assert_eq!(tiers[0].name, "720p");
        assert_eq!(tiers[1].name, "480p");
    }

    #[test]
    fn active_tiers_480p_source_gets_only_480p() {
        let tiers = active_tiers(480);
        assert_eq!(tiers.len(), 1);
        assert_eq!(tiers[0].name, "480p");
    }

    #[test]
    fn active_tiers_below_480p_returns_empty() {
        // Source is too low-res for any tier.
        let tiers = active_tiers(240);
        assert!(tiers.is_empty());
    }

    /// A source below the ladder floor gets a passthrough tier instead of an empty
    /// ladder (which 422'd every SD stream).
    #[test]
    fn resolve_tiers_below_floor_returns_source_passthrough() {
        // Production repro: a 720×404 FLV is under the 480p floor, so the ladder is empty.
        let tiers = resolve_tiers(720, 404);
        assert_eq!(tiers.len(), 1, "exactly one passthrough tier expected");
        assert_eq!(tiers[0].name, "source");
        assert_eq!(tiers[0].width, 720);
        assert_eq!(tiers[0].height, 404);
    }

    #[test]
    fn resolve_tiers_rounds_odd_dims_down_to_even() {
        // yuv420p/nv12 need even dims — 721×405 becomes 720×404.
        let tiers = resolve_tiers(721, 405);
        assert_eq!(tiers.len(), 1);
        assert_eq!(tiers[0].width, 720);
        assert_eq!(tiers[0].height, 404);
    }

    #[test]
    fn resolve_tiers_keeps_downscale_ladder_when_it_fits() {
        // A 720p source keeps the normal downscale tiers — no passthrough.
        let tiers = resolve_tiers(1280, 720);
        assert_eq!(tiers.len(), 2);
        assert_eq!(tiers[0].name, "720p");
        assert_eq!(tiers[1].name, "480p");
    }

    #[test]
    fn resolve_tiers_unknown_source_height_stays_empty() {
        // No tech info: nothing to encode against.
        assert!(resolve_tiers(0, 0).is_empty());
    }

    #[test]
    fn active_tiers_1080p_source_gets_all_three() {
        let tiers = active_tiers(1080);
        assert_eq!(tiers.len(), 3);
        assert_eq!(tiers[0].name, "1080p");
        assert_eq!(tiers[1].name, "720p");
        assert_eq!(tiers[2].name, "480p");
    }

    #[test]
    fn active_tiers_2160p_source_still_gets_all_three() {
        // 4K source — we don't have a 4K tier, so cap at 1080p.
        let tiers = active_tiers(2160);
        assert_eq!(tiers.len(), 3);
    }

    #[test]
    fn active_tiers_above_1080p_caps_correctly() {
        // A common case: 1440p monitor recording. Should still get 1080p.
        let tiers = active_tiers(1440);
        assert_eq!(tiers.len(), 3);
        assert_eq!(tiers[0].name, "1080p");
    }

    #[test]
    fn rendition_ladder_bandwidth_is_monotonic() {
        // Higher tiers must carry higher bandwidth so ABR decisions work.
        for w in RENDITION_LADDER.windows(2) {
            assert!(
                w[0].bandwidth > w[1].bandwidth,
                "{} bandwidth {} should be > {} bandwidth {}",
                w[0].name,
                w[0].bandwidth,
                w[1].name,
                w[1].bandwidth,
            );
        }
    }

    #[tokio::test]
    async fn cleanup_removes_expired_dirs() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cache = tmp.path().join("hls");

        // Create a session dir and set its mtime to 2 hours ago.
        let old_dir = cache.join("old-session");
        tokio::fs::create_dir_all(&old_dir).await.unwrap();

        // Set mtime to the past.
        let past = SystemTime::now()
            .checked_sub(Duration::from_secs(7200))
            .unwrap();
        let file = std::fs::File::open(&old_dir).expect("open old session dir");
        file.set_times(std::fs::FileTimes::new().set_modified(past))
            .expect("set old session mtime");

        // Create a fresh session dir (just created = now).
        let fresh_dir = cache.join("fresh-session");
        tokio::fs::create_dir_all(&fresh_dir).await.unwrap();

        // Cleanup with 1-hour TTL.
        let removed = cleanup_expired(&cache, Duration::from_secs(3600))
            .await
            .expect("cleanup should succeed");

        assert_eq!(removed, 1, "only the old session should be removed");
        assert!(
            !old_dir.try_exists().unwrap_or(false),
            "old session dir should be deleted"
        );
        assert!(
            fresh_dir.try_exists().unwrap_or(false),
            "fresh session dir should still exist"
        );
    }

    /// Starts a real ffmpeg transcode and checks the output files; skips without ffmpeg.
    #[tokio::test]
    async fn hls_transcode_produces_segments_and_master_playlist() {
        let has_ffmpeg = tokio::process::Command::new("ffmpeg")
            .arg("-version")
            .output()
            .await
            .map(|o| o.status.success())
            .unwrap_or(false);

        if !has_ffmpeg {
            eprintln!(
                "skipping hls_transcode_produces_segments_and_master_playlist: ffmpeg not found"
            );
            return;
        }

        let tmp = tempfile::tempdir().expect("tempdir");
        let input = tmp.path().join("test_input.mp4");
        let output_dir = tmp.path().join("hls_output");
        tokio::fs::create_dir_all(&output_dir).await.unwrap();

        // One second of a 720p pattern: two active tiers, exercising per-variant audio.
        let gen_status = tokio::process::Command::new("ffmpeg")
            .args([
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=2:size=1280x720:rate=30",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=2",
                "-c:v",
                "libx264",
                "-c:a",
                "aac",
                "-t",
                "2",
                "-y",
            ])
            .arg(&input)
            .status()
            .await
            .expect("failed to spawn ffmpeg for test input");

        if !gen_status.success() {
            eprintln!(
                "skipping hls_transcode_produces_segments_and_master_playlist: failed to generate test input"
            );
            return;
        }

        // A 720p source yields 720p + 480p tiers.
        let tiers = active_tiers(720);
        assert!(
            tiers.len() >= 2,
            "a 720p source should produce at least two active tiers"
        );

        // Owned copies, since the refs are reused by the variant-dir loop below.
        let tier_owned: Vec<RenditionTier> = tiers.iter().map(|t| (**t).clone()).collect();
        let mut handle = start_hls_transcode(
            &input,
            &output_dir,
            &tier_owned,
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            None,
        )
        .await
        .expect("HLS transcode should start");

        let status = handle.wait().await.expect("ffmpeg should finish");
        assert!(status.success(), "ffmpeg should exit successfully");

        // Verify the master playlist exists.
        let master_pl = output_dir.join("master.m3u8");
        assert!(
            master_pl.exists(),
            "master playlist should exist at {}",
            master_pl.display()
        );

        let master_contents = tokio::fs::read_to_string(&master_pl)
            .await
            .expect("should read master playlist");
        assert!(
            master_contents.contains("#EXTM3U"),
            "master playlist should be valid M3U8"
        );
        assert!(
            master_contents.contains("#EXT-X-STREAM-INF"),
            "master playlist should reference variant streams"
        );

        // `%v` expands to the tier label (not a numeric index), matching the dirs the
        // code creates and the URLs the player requests.
        for tier in tiers {
            let vdir = output_dir.join(tier.name);
            let variant_pl = vdir.join("playlist.m3u8");
            assert!(
                variant_pl.exists(),
                "variant playlist should exist at {}",
                variant_pl.display()
            );

            // At least one.ts segment should exist.
            let mut has_segments = false;
            let mut entries = tokio::fs::read_dir(&vdir).await.unwrap();
            while let Ok(Some(entry)) = entries.next_entry().await {
                if entry
                    .file_name()
                    .to_str()
                    .map(|n| n.ends_with(".ts"))
                    .unwrap_or(false)
                {
                    has_segments = true;
                    break;
                }
            }

            assert!(
                has_segments,
                "variant {} should have at least one .ts segment",
                tier.name
            );
        }
    }

    #[tokio::test]
    async fn hls_transcode_passthrough_preserves_ac3_in_the_ladder() {
        // ffmpeg-gated: ac3 passthrough must transcode and produce variants whose
        // CODECS + segments carry ac3, not AAC.
        let has_ffmpeg = tokio::process::Command::new("ffmpeg")
            .arg("-version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .await
            .is_ok();
        if !has_ffmpeg {
            eprintln!(
                "skipping hls_transcode_passthrough_preserves_ac3_in_the_ladder: ffmpeg not found"
            );
            return;
        }

        let tmp = tempfile::tempdir().expect("tempdir");
        let input = tmp.path().join("ac3_input.mkv");
        let output_dir = tmp.path().join("hls_output");
        tokio::fs::create_dir_all(&output_dir).await.unwrap();

        // Put AAC first so accidentally mapping the primary track fails the check.
        let gen_status = tokio::process::Command::new("ffmpeg")
            .args([
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=2:size=1280x720:rate=30",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=2",
                "-map",
                "0:v",
                "-map",
                "1:a",
                "-map",
                "1:a",
                "-c:v",
                "libx264",
                "-c:a:0",
                "aac",
                "-c:a:1",
                "ac3",
                "-ac",
                "6",
                "-b:a",
                "192k",
                "-t",
                "2",
                "-y",
            ])
            .arg(&input)
            .status()
            .await
            .expect("failed to spawn ffmpeg for test input");
        if !gen_status.success() {
            eprintln!(
                "skipping hls_transcode_passthrough_preserves_ac3_in_the_ladder: failed to generate test input"
            );
            return;
        }

        let tiers = active_tiers(720);
        let tier_owned: Vec<RenditionTier> = tiers.iter().map(|t| (**t).clone()).collect();
        let mut handle = start_hls_transcode_with_color(
            &input,
            &output_dir,
            &tier_owned,
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::Passthrough,
            0.0,
            None,
            Some(2),
            None,
            &crate::color::ColorPlan::LegacySdr,
        )
        .await
        .expect("HLS transcode should start");

        let status = handle.wait().await.expect("ffmpeg should finish");
        assert!(
            status.success(),
            "passthrough ladder must transcode cleanly"
        );

        // The master playlist reflects the real codec (hls.js uses CODECS for filtering).
        let master_contents = tokio::fs::read_to_string(output_dir.join("master.m3u8"))
            .await
            .expect("master");
        assert!(
            master_contents.contains("ac-3"),
            "master CODECS must advertise ac-3, got:\n{master_contents}"
        );
        assert!(
            !master_contents.contains("mp4a"),
            "master CODECS must not advertise AAC, got:\n{master_contents}"
        );

        // The segments carry the original ac3 bitstream, not 128k AAC.
        let probe_status = tokio::process::Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-select_streams",
                "a:0",
                "-show_entries",
                "stream=codec_name",
                "-of",
                "csv=p=0",
            ])
            .arg(output_dir.join("720p/segment_000.ts"))
            .output()
            .await
            .expect("ffprobe should run");
        if probe_status.status.success() {
            let stdout = String::from_utf8_lossy(&probe_status.stdout);
            assert!(
                stdout.contains("ac3"),
                "segments must contain ac3 audio, got: {stdout}"
            );
        }
    }

    #[test]
    fn build_hls_command_omits_ss_at_zero_start() {
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..1],
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=1[v0];[v0]scale=1920:1080[v0out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        assert!(!args.iter().any(|a| a == "-ss"), "no -ss at start 0");
    }

    #[test]
    fn maps_the_selected_absolute_audio_stream_in_every_rendition() {
        let command = build_hls_command_with_color(
            Path::new("source.mkv"),
            Path::new("cache"),
            &RENDITION_LADDER[..2],
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::Reencode("aac"),
            12.0,
            Some(2),
            Some(7),
            "",
            &crate::color::ColorPlan::LegacySdr,
        );
        let args = command.get_args().collect::<Vec<_>>();
        assert_eq!(
            args.windows(2)
                .filter(|pair| pair[0] == "-map" && pair[1] == "0:7")
                .count(),
            2
        );
        assert!(!args.iter().any(|arg| *arg == "0:a:0?"));
    }

    #[test]
    fn build_hls_command_passthrough_copies_audio_per_variant() {
        // A whitelisted source codec is copied into EVERY variant; the bitrate arg is
        // meaningless for copy, so it is omitted.
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..2],
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::Passthrough,
            0.0,
            None,
            "[0:v]split=2[v0][v1];[v0]scale=1920:1080[v0out];[v1]scale=1280:720[v1out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        for i in ["0", "1"] {
            assert!(
                args.contains(&format!("-c:a:{i}")) && args.contains(&"copy".to_owned()),
                "variant {i} must copy the audio stream, got: {args:?}"
            );
        }
        assert!(
            !args.iter().any(|a| a.starts_with("-b:a:")),
            "no per-variant audio bitrate for a copy stream: {args:?}"
        );
    }

    #[test]
    fn build_hls_command_reencode_keeps_the_aac_bitrate() {
        // Non-passthrough keeps the per-variant AAC encoder + 128k bitrate.
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..1],
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=1[v0];[v0]scale=1920:1080[v0out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        assert!(args.contains(&"-c:a:0".to_owned()) && args.contains(&"aac".to_owned()));
        assert!(args.contains(&"-b:a:0".to_owned()) && args.contains(&"128k".to_owned()));
        assert!(
            !args.contains(&"copy".to_owned()),
            "no copy for a re-encode"
        );
    }

    #[test]
    fn build_hls_command_caps_reencode_channels_at_6_for_atmos_sources() {
        // ADTS cannot carry >7 channels, so >6ch sources are downmixed to 5.1.
        let over_cap: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..2],
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::Reencode("aac"),
            0.0,
            Some(8),
            "[0:v]split=2[v0][v1];[v0]scale=1920:1080[v0out];[v1]scale=1280:720[v1out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        for i in ["0", "1"] {
            assert!(
                over_cap.contains(&format!("-ac:a:{i}")) && over_cap.contains(&"6".to_owned()),
                "variant {i} must cap channels at 6 for an 8ch source: {over_cap:?}"
            );
        }

        // 5.1 and stereo pass untouched: `-ac 6` would UP-mix a smaller source, which
        // is why the cap is data-driven.
        for channels in [Some(6), Some(2), None] {
            let args: Vec<String> = build_hls_command(
                Path::new("/media/in.mkv"),
                Path::new("/cache/sess"),
                &RENDITION_LADDER[0..1],
                &crate::hardware::LadderEncoder::software(),
                HlsAudioMode::Reencode("aac"),
                0.0,
                channels,
                "[0:v]split=1[v0];[v0]scale=1920:1080[v0out]",
            )
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
            assert!(
                !args.iter().any(|a| a.starts_with("-ac:")),
                "no channel cap for {channels:?} channels: {args:?}"
            );
        }

        // Passthrough (`-c:a copy`) carries the bitstream verbatim — never capped.
        let passthrough: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..1],
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::Passthrough,
            0.0,
            Some(8),
            "[0:v]split=1[v0];[v0]scale=1920:1080[v0out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
        assert!(
            !passthrough.iter().any(|a| a.starts_with("-ac:")),
            "passthrough is never channel-capped: {passthrough:?}"
        );
    }

    #[test]
    fn build_hls_command_normalizes_6ch_reencode_to_standard_5_1() {
        // ac3/eac3 decode to 5.1(side), which AAC can only express as a PCE that
        // hls.js cannot parse, so a 6ch re-encode normalises to standard 5.1.
        let six_ch: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..2],
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::Reencode("aac"),
            0.0,
            Some(6),
            "[0:v]split=2[v0][v1];[v0]scale=1920:1080[v0out];[v1]scale=1280:720[v1out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        for i in ["0", "1"] {
            assert!(
                six_ch.contains(&format!("-filter:a:{i}"))
                    && six_ch.contains(&"aformat=channel_layouts=5.1".to_owned()),
                "variant {i} must normalize a 6ch re-encode to standard 5.1: {six_ch:?}"
            );
            assert!(
                !(six_ch.contains(&format!("-ac:a:{i}")) && six_ch.contains(&"6".to_owned())),
                "a 6ch source must not get the >6 downmix cap: {six_ch:?}"
            );
        }

        // Stereo (2ch) has a standard config — no layout filter, no up-mix.
        let stereo: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..1],
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::Reencode("aac"),
            0.0,
            Some(2),
            "[0:v]split=1[v0];[v0]scale=1920:1080[v0out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
        assert!(
            !stereo.iter().any(|a| a.starts_with("-filter:a")),
            "stereo must not carry a layout filter: {stereo:?}"
        );
    }

    #[test]
    fn vaapi_decodable_codec_set_covers_vaapi_sources_and_excludes_mpeg4() {
        // The GPU ladder needs VAAPI-decodable sources; mpeg4 ASP cannot feed
        // `scale_vaapi` and starts on the CPU chain.
        for codec in ["h264", "HEVC", "vp9", "av1", "mpeg2video", "vc1"] {
            assert!(
                vaapi_decodable_codec(Some(codec)),
                "{codec} should be VAAPI-decodable"
            );
        }
        assert!(!vaapi_decodable_codec(Some("mpeg4")));
        assert!(!vaapi_decodable_codec(Some("vp6")));
        assert!(
            !vaapi_decodable_codec(None),
            "unprobed sources can't use the gpu ladder"
        );
    }

    #[test]
    fn resolve_session_encoder_drops_decode_hwaccel_for_av1_without_hw_decode() {
        // On a device that cannot hw-decode AV1, `-hwaccel vaapi` does not fall back
        // to dav1d and the session dies with zero frames, so AV1 must decode in software.
        use crate::hardware::{LadderEncoder, LadderEncoderMechanism, OutputCodec};
        let vaapi_h264 = LadderEncoder {
            codec: OutputCodec::H264,
            mechanism: LadderEncoderMechanism::Vaapi,
            name: "h264_vaapi",
            flags: Vec::new(),
            input_flags: vec!["-vaapi_device".into(), "/dev/dri/renderD128".into()],
            decode_hw: true,
            gpu_ladder: true,
            supports_10bit: false,
        };

        // Device CAN hw-decode AV1: GPU ladder stays, decode hwaccel stays.
        let enc = resolve_session_encoder(vaapi_h264.clone(), Some("av1"), true);
        assert!(
            enc.uses_gpu_ladder() && enc.hw_decode_enabled(),
            "capable device keeps the AV1 GPU ladder + hw decode"
        );

        // No hw decode: CPU chain plus pure dav1d decode, encoder stays h264_vaapi.
        let enc = resolve_session_encoder(vaapi_h264.clone(), Some("av1"), false);
        assert!(
            !enc.uses_gpu_ladder(),
            "no GPU ladder without AV1 hw decode"
        );
        assert!(
            !enc.hw_decode_enabled(),
            "AV1 decode must be pure software (dav1d)"
        );
        assert!(
            enc.decode_flags().is_empty(),
            "no -hwaccel in the decode flags for AV1: {:?}",
            enc.decode_flags()
        );
        assert_eq!(
            enc.name, "h264_vaapi",
            "the encoder stays hardware (dav1d -> hwupload -> h264_vaapi)"
        );

        // Non-AV1 codecs keep hw decode (h264/hevc decode fine on VCN-2).
        let enc = resolve_session_encoder(vaapi_h264, Some("hevc"), false);
        assert!(
            enc.hw_decode_enabled(),
            "hevc keeps hw decode regardless of the av1 probe"
        );
    }

    #[test]
    fn session_fallbacks_use_dav1d_for_av1_cpu_chain() {
        // Real AV1 files are refused by the vaapi decoder (the boot probe's synthetic
        // clip is not), so AV1's CPU chain must decode in dav1d.
        use crate::hardware::{LadderEncoder, LadderEncoderMechanism, OutputCodec};
        let vaapi_h264 = LadderEncoder {
            codec: OutputCodec::H264,
            mechanism: LadderEncoderMechanism::Vaapi,
            name: "h264_vaapi",
            flags: Vec::new(),
            input_flags: vec!["-vaapi_device".into(), "/dev/dri/renderD128".into()],
            decode_hw: true,
            gpu_ladder: true,
            supports_10bit: false,
        };

        // AV1: CPU-chain fallback decodes in software (dav1d), keeps h264_vaapi.
        let fb = session_fallbacks(&vaapi_h264, Some("av1"), "libx264");
        assert_eq!(fb.len(), 2, "CPU chain + software");
        assert_eq!(fb[0].name, "h264_vaapi");
        assert!(
            !fb[0].hw_decode_enabled(),
            "AV1 CPU-chain fallback must decode via dav1d"
        );
        assert_eq!(fb[1].name, "libx264");

        // HEVC: CPU-chain fallback keeps hw decode (h264/hevc decode fine).
        let fb = session_fallbacks(&vaapi_h264, Some("hevc"), "libx264");
        assert!(
            fb[0].hw_decode_enabled(),
            "hevc CPU-chain fallback keeps hw decode"
        );

        // Software encoder: no ladder, same name → empty chain (skip the loop).
        let sw = LadderEncoder::software();
        assert!(session_fallbacks(&sw, Some("h264"), "libx264").is_empty());
    }

    #[test]
    fn audio_mode_for_whitelists_ac3_and_eac3_only() {
        let whitelist = vec!["ac3".to_owned(), "eac3".to_owned()];

        assert_eq!(
            audio_mode_for(HlsAudioProbe::Codec("ac3"), &whitelist, "aac"),
            HlsAudioMode::Passthrough,
            "ac3 is whitelisted"
        );
        assert_eq!(
            audio_mode_for(HlsAudioProbe::Codec("EAC3"), &whitelist, "aac"),
            HlsAudioMode::Passthrough,
            "the whitelist match is case-insensitive"
        );
        assert_eq!(
            audio_mode_for(HlsAudioProbe::Codec("dts"), &whitelist, "aac"),
            HlsAudioMode::Reencode("aac"),
            "dts stays AAC (no browser MSE support)"
        );
        assert_eq!(
            audio_mode_for(HlsAudioProbe::Codec("truehd"), &whitelist, "aac"),
            HlsAudioMode::Reencode("aac"),
            "truehd stays AAC (can't mux to TS)"
        );
        assert_eq!(
            audio_mode_for(HlsAudioProbe::Codec("aac"), &whitelist, "aac"),
            HlsAudioMode::Reencode("aac"),
            "an already-AAC source needs no passthrough"
        );
        assert_eq!(
            audio_mode_for(HlsAudioProbe::NoAudio, &whitelist, "aac"),
            HlsAudioMode::NoAudio,
            "a probed source without audio uses video-only variants"
        );
        assert_eq!(
            audio_mode_for(HlsAudioProbe::Unknown, &whitelist, "aac"),
            HlsAudioMode::Reencode("aac"),
            "an unprobed source falls back to AAC instead of dropping audio"
        );
        assert_eq!(
            audio_mode_for(HlsAudioProbe::Codec("ac3"), &Vec::<String>::new(), "aac"),
            HlsAudioMode::Reencode("aac"),
            "an empty whitelist disables passthrough"
        );
    }

    #[test]
    fn build_hls_command_anchors_relative_dash_prefixed_input() {
        // A path starting with `-` must not parse as an option; `./` anchors it as an
        // input path.
        let args: Vec<String> = build_hls_command(
            Path::new("-media/movies/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..1],
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=1[v0];[v0]scale=1920:1080[v0out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        let i = args.iter().position(|a| a == "-i").expect("-i present");
        assert_eq!(args[i + 1], "./-media/movies/in.mkv");
    }

    #[test]
    fn build_hls_command_seeks_input_when_started_mid_stream() {
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..1],
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::Reencode("aac"),
            4440.0,
            None,
            "[0:v]split=1[v0];[0:v]scale=1920:1080[v0out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        // Fast input seek: `-ss` before `-i`.
        let ss_index = args.iter().position(|a| a == "-ss").expect("-ss present");
        assert_eq!(args[ss_index + 1], "4440.000");
        let i_index = args.iter().position(|a| a == "-i").expect("-i present");
        assert!(ss_index < i_index, "-ss must precede -i");
    }

    #[test]
    fn build_hls_command_forces_yuv420p_pixel_format() {
        // Force 8-bit 4:2:0 for NVENC (its `CreateInputBuffer` rejects high-bit-depth
        // input), the libx264 fallback, and every HLS player.
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..2],
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=2[v0][v1];[v0]scale=1920:1080[v0out];[v1]scale=1280:720[v1out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        assert_eq!(
            args[args
                .iter()
                .position(|a| a == "-pix_fmt:v:0")
                .expect("-pix_fmt:v:0 present")
                + 1],
            "yuv420p"
        );
        assert_eq!(
            args[args
                .iter()
                .position(|a| a == "-pix_fmt:v:1")
                .expect("-pix_fmt:v:1 present")
                + 1],
            "yuv420p"
        );
        // libx264 keeps its x264 GOP flags. The `v:` prefix matters: a bare index lands
        // on an audio stream and is dropped.
        assert!(args.iter().any(|a| a == "-flags:v:0"), "libx264 gets +cgop");
        assert!(
            args.iter().any(|a| a == "-keyint_min:v:1"),
            "libx264 gets -keyint_min"
        );
    }

    #[test]
    fn build_hls_command_names_variants_after_tier_labels() {
        // Name each variant after its tier so `%v` expands to 1080p/720p; a numeric map
        // puts playlists in 0/1 and quality switches 404.
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..2],
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=2[v0][v1];[v0]scale=1920:1080[v0out];[v1]scale=1280:720[v1out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        let vmap_idx = args
            .iter()
            .position(|a| a == "-var_stream_map")
            .expect("-var_stream_map present");
        let vmap = &args[vmap_idx + 1];
        assert_eq!(vmap, "v:0,a:0,name:1080p v:1,a:1,name:720p");
        assert!(vmap.contains("name:1080p"), "1020p variant named");
        assert!(vmap.contains("name:720p"), "720p variant named");

        // The playlist path pattern uses %v, which now resolves to the name.
        let pl_idx = args.len() - 1;
        assert!(args[pl_idx].ends_with("/%v/playlist.m3u8"));
    }

    #[test]
    fn build_hls_command_emits_video_only_streams_without_audio_args() {
        let args: Vec<String> = build_hls_command(
            Path::new("/media/video-only.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..2],
            &crate::hardware::LadderEncoder::software(),
            HlsAudioMode::NoAudio,
            0.0,
            None,
            "[0:v]split=2[v0][v1];[v0]scale=1920:1080[v0out];[v1]scale=1280:720[v1out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        assert!(
            !args
                .iter()
                .any(|a| a.starts_with("-map 0:a") || a == "0:a:0?" || a == "0:a:0"),
            "video-only sources must not map an audio stream: {args:?}"
        );
        assert!(
            !args
                .iter()
                .any(|a| a.starts_with("-c:a:") || a.starts_with("-b:a:")),
            "video-only sources must not emit audio codec arguments: {args:?}"
        );
        let vmap_idx = args
            .iter()
            .position(|a| a == "-var_stream_map")
            .expect("-var_stream_map present");
        assert_eq!(
            args[vmap_idx + 1],
            "v:0,name:1080p v:1,name:720p",
            "variants must not reference an absent audio stream"
        );
    }

    #[test]
    fn build_hls_command_omits_x264_only_flags_for_hardware_encoder() {
        // x264-only flags: passing them makes NVENC reject its config, which is why the
        // init probe passes while the real session falls back.
        let enc = crate::hardware::LadderEncoder {
            codec: crate::hardware::OutputCodec::H264,
            mechanism: crate::hardware::LadderEncoderMechanism::Nvenc,
            name: "h264_nvenc",
            flags: vec!["-gpu".to_string(), "0".to_string()],
            input_flags: Vec::new(),
            decode_hw: true,
            gpu_ladder: false,
            supports_10bit: false,
        };
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..2],
            &enc,
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=2[v0][v1];[v0]scale=1920:1080[v0out];[v1]scale=1280:720[v1out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        assert!(
            !args
                .iter()
                .any(|a| a.ends_with("-flags:v:0") || a.ends_with("-flags:v:1")),
            "NVENC must not receive -flags:+cgop"
        );
        assert!(
            !args
                .iter()
                .any(|a| a.ends_with("-keyint_min:v:0") || a.ends_with("-keyint_min:v:1")),
            "NVENC must not receive -keyint_min"
        );
        assert_eq!(
            args[args
                .iter()
                .position(|a| a == "-g:v:0")
                .expect("-g:v:0 present")
                + 1],
            "48",
            "NVENC still gets the GOP for clean HLS seeking"
        );
    }

    #[test]
    fn build_hls_command_uses_x265_preset_and_gop_flags() {
        // libx265 shares x264's preset + GOP vocabulary (verified on ffmpeg 8/9).
        let enc = crate::hardware::LadderEncoder {
            codec: crate::hardware::OutputCodec::Hevc,
            mechanism: crate::hardware::LadderEncoderMechanism::Software,
            name: "libx265",
            flags: Vec::new(),
            input_flags: Vec::new(),
            decode_hw: false,
            gpu_ladder: false,
            supports_10bit: false,
        };
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..2],
            &enc,
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=2[v0][v1];[v0]scale=1920:1080[v0out];[v1]scale=1280:720[v1out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        assert!(
            args.iter().any(|a| a == "-preset:v"),
            "libx265 gets the fast preset"
        );
        assert_eq!(
            args[args.iter().position(|a| a == "-preset:v").unwrap() + 1],
            "veryfast"
        );
        assert!(args.iter().any(|a| a == "-flags:v:0"), "libx265 gets +cgop");
        assert!(
            args.iter().any(|a| a == "-keyint_min:v:1"),
            "libx265 gets -keyint_min"
        );
    }

    #[test]
    fn build_hls_command_uses_av1_cpu_used_without_x264_gop_flags() {
        // libaom-av1 ignores unknown options, so it gets only `-cpu-used:v 8` and the
        // generic `-g`.
        let enc = crate::hardware::LadderEncoder {
            codec: crate::hardware::OutputCodec::Av1,
            mechanism: crate::hardware::LadderEncoderMechanism::Software,
            name: "libaom-av1",
            flags: Vec::new(),
            input_flags: Vec::new(),
            decode_hw: false,
            gpu_ladder: false,
            supports_10bit: false,
        };
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..2],
            &enc,
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=2[v0][v1];[v0]scale=1920:1080[v0out];[v1]scale=1280:720[v1out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        assert!(
            args.iter().any(|a| a == "-cpu-used:v"),
            "libaom-av1 gets the speed knob"
        );
        assert_eq!(
            args[args.iter().position(|a| a == "-cpu-used:v").unwrap() + 1],
            "8"
        );
        assert!(
            !args.iter().any(|a| a == "-preset:v"),
            "libaom-av1 must not receive -preset"
        );
        assert!(
            !args
                .iter()
                .any(|a| a.ends_with("-flags:v:0") || a.ends_with("-flags:v:1")),
            "libaom-av1 must not receive -flags:+cgop"
        );
        assert!(
            !args
                .iter()
                .any(|a| a.ends_with("-keyint_min:v:0") || a.ends_with("-keyint_min:v:1")),
            "libaom-av1 must not receive -keyint_min"
        );
        assert!(
            args.iter().any(|a| a == "-g:v:0"),
            "libaom-av1 still gets the generic GOP"
        );
    }

    #[test]
    fn build_hls_command_places_vaapi_device_before_input_and_uploads() {
        // h264_vaapi consumes only VAAPI surfaces, so the device flag precedes `-i` and
        // frames are uploaded via `format=nv12,hwupload`.
        let enc = crate::hardware::LadderEncoder {
            codec: crate::hardware::OutputCodec::H264,
            mechanism: crate::hardware::LadderEncoderMechanism::Vaapi,
            name: "h264_vaapi",
            flags: Vec::new(),
            input_flags: vec!["-vaapi_device".into(), "/dev/dri/renderD128".into()],
            decode_hw: true,
            gpu_ladder: false,
            supports_10bit: false,
        };
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..1],
            &enc,
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=1[v0];[v0]scale=1920:1080,format=yuv420p[v0out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        // -vaapi_device must appear before -i.
        let input_pos = args.iter().position(|a| a == "-i").expect("-i present");
        let dev_pos = args
            .iter()
            .position(|a| a == "/dev/dri/renderD128")
            .expect("device path present");
        assert!(
            dev_pos < input_pos,
            "-vaapi_device precedes -i (got dev at {dev_pos}, -i at {input_pos})"
        );
        // The device flag's keyword immediately precedes the path.
        assert_eq!(
            args[dev_pos - 1],
            "-vaapi_device",
            "device path is paired with -vaapi_device"
        );
        // No `-pix_fmt` for VAAPI: the graph's hwupload owns the format.
        assert!(
            !args.iter().any(|a| a.starts_with("-pix_fmt")),
            "VAAPI must not emit per-output -pix_fmt"
        );
        // The upload suffix is applied by `tier_filter_chain`; the wiring is pinned in
        // hardware.rs.
    }

    #[test]
    fn tier_filter_chain_full_gpu_ladder_uses_scale_vaapi_without_upload() {
        // GPU ladder chain is `scale_vaapi` only — frames never leave the GPU.
        let enc = crate::hardware::LadderEncoder {
            codec: crate::hardware::OutputCodec::H264,
            mechanism: crate::hardware::LadderEncoderMechanism::Vaapi,
            name: "h264_vaapi",
            flags: Vec::new(),
            input_flags: vec!["-vaapi_device".into(), "/dev/dri/renderD128".into()],
            decode_hw: true,
            gpu_ladder: true,
            supports_10bit: false,
        };
        let chain = tier_filter_chain(0, &RENDITION_LADDER[0], &enc);
        assert!(
            chain.starts_with(
                "[v0]scale_vaapi=w=1920:h=1080:force_original_aspect_ratio=decrease:format=nv12"
            ),
            "gpu ladder must use scale_vaapi with an explicit nv12 conversion (Issue 19): {chain}"
        );
        assert!(
            !chain.contains("hwupload") && !chain.contains("format=yuv420p"),
            "gpu ladder must not upload or force a CPU format: {chain}"
        );

        // The CPU chain (same encoder, ladder off) keeps the classic shape.
        let cpu = tier_filter_chain(0, &RENDITION_LADDER[0], &enc.without_gpu_ladder());
        assert!(
            cpu.contains("scale=1920:1080") && cpu.contains("format=yuv420p"),
            "cpu chain keeps scale/pad/format: {cpu}"
        );
    }

    #[test]
    fn filter_complex_burns_bitmap_subtitle_before_the_ladder_split() {
        let tiers = &RENDITION_LADDER[0..2];
        let sw = crate::hardware::LadderEncoder::software();
        let plain = build_hls_filter_complex(tiers, &sw, None);
        assert!(
            plain.starts_with("[0:v]split=2[v0][v1];"),
            "no burn-in keeps the source split directly: {plain}"
        );
        let burned = build_hls_filter_complex(
            tiers,
            &sw,
            Some(HlsBurnIn::EmbeddedBitmap { stream_index: 2 }),
        );
        assert!(
            burned.starts_with(
                "[0:v][0:2]overlay=eof_action=pass:repeatlast=0[vburn];[vburn]split=2[v0][v1];"
            ),
            "bitmap burn-in must overlay before the split: {burned}"
        );
        assert!(burned.contains("[v0]scale=1920:1080"), "{burned}");
        assert!(burned.contains("[v1]scale=1280:720"), "{burned}");
    }

    #[test]
    fn build_hls_command_full_gpu_ladder_emits_vaapi_output_before_input() {
        // The GPU ladder keeps decoded frames on the GPU.
        let enc = crate::hardware::LadderEncoder {
            codec: crate::hardware::OutputCodec::H264,
            mechanism: crate::hardware::LadderEncoderMechanism::Vaapi,
            name: "h264_vaapi",
            flags: Vec::new(),
            input_flags: vec!["-vaapi_device".into(), "/dev/dri/renderD128".into()],
            decode_hw: true,
            gpu_ladder: true,
            supports_10bit: false,
        };
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..1],
            &enc,
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=1[v0];[v0]scale_vaapi=w=1920:h=1080:force_original_aspect_ratio=decrease:format=nv12[v0out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        let input_pos = args.iter().position(|a| a == "-i").expect("-i present");
        let ofmt_pos = args
            .iter()
            .position(|a| a == "-hwaccel_output_format")
            .expect("-hwaccel_output_format present");
        assert!(ofmt_pos < input_pos, "-hwaccel_output_format precedes -i");
        assert_eq!(args[ofmt_pos + 1], "vaapi");

        // The CPU-chain encoder (ladder off) must NOT emit the flag.
        let cpu_args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..1],
            &enc.without_gpu_ladder(),
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=1[v0];[v0]scale=1920:1080[v0out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
        assert!(
            !cpu_args.contains(&"-hwaccel_output_format".to_string()),
            "cpu chain keeps auto-download decode"
        );
    }

    #[test]
    fn build_hls_command_emits_hwaccel_decode_before_input_for_hardware() {
        // `-hwaccel` must precede `-i` (input option), before the device-init flags.
        let enc = crate::hardware::LadderEncoder {
            codec: crate::hardware::OutputCodec::H264,
            mechanism: crate::hardware::LadderEncoderMechanism::Vaapi,
            name: "h264_vaapi",
            flags: Vec::new(),
            input_flags: vec!["-vaapi_device".into(), "/dev/dri/renderD128".into()],
            decode_hw: true,
            gpu_ladder: false,
            supports_10bit: false,
        };
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..1],
            &enc,
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=1[v0];[v0]scale=1920:1080[v0out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

        let input_pos = args.iter().position(|a| a == "-i").expect("-i present");
        let hw_pos = args
            .iter()
            .position(|a| a == "-hwaccel")
            .expect("-hwaccel present");
        let va_pos = args
            .iter()
            .position(|a| a == "-vaapi_device")
            .expect("-vaapi_device present");
        assert!(hw_pos < input_pos, "-hwaccel precedes -i");
        assert_eq!(args[hw_pos + 1], "vaapi", "VAAPI decode mechanism");
        assert!(hw_pos < va_pos, "-hwaccel precedes the device-init flags");
    }

    #[test]
    fn build_hls_command_omits_hwaccel_for_software_or_disabled_decode() {
        // Software encoder: no -hwaccel at all.
        let sw = crate::hardware::LadderEncoder::software();
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..1],
            &sw,
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=1[v0];[v0]scale=1920:1080[v0out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
        assert!(
            !args.iter().any(|a| a == "-hwaccel"),
            "software encode must not emit -hwaccel"
        );

        // Probe failed: keep the encoder, drop the decode flag.
        let probe_failed = crate::hardware::LadderEncoder {
            codec: crate::hardware::OutputCodec::H264,
            mechanism: crate::hardware::LadderEncoderMechanism::Vaapi,
            name: "h264_vaapi",
            flags: Vec::new(),
            input_flags: vec!["-vaapi_device".into(), "/dev/dri/renderD128".into()],
            decode_hw: false,
            gpu_ladder: false,
            supports_10bit: false,
        };
        let args: Vec<String> = build_hls_command(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            &RENDITION_LADDER[0..1],
            &probe_failed,
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            "[0:v]split=1[v0];[v0]scale=1920:1080[v0out]",
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
        assert!(
            !args.iter().any(|a| a == "-hwaccel"),
            "failed decode probe must drop -hwaccel but keep h264_vaapi"
        );
        assert!(
            args.iter().any(|a| a == "h264_vaapi"),
            "the hardware encoder survives a failed decode probe"
        );
    }

    /// Generate a short h264+aac input; `None` skips the test when ffmpeg is absent.
    async fn generate_test_input(
        tmp: &std::path::Path,
        seconds: u32,
    ) -> Option<std::path::PathBuf> {
        let has_ffmpeg = tokio::process::Command::new("ffmpeg")
            .arg("-version")
            .output()
            .await
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !has_ffmpeg {
            eprintln!("skipping HLS test: ffmpeg not found");
            return None;
        }
        let input = tmp.join("test_input.mp4");
        let mut args = vec![
            "-f".to_string(),
            "lavfi".to_string(),
            "-i".to_string(),
            format!("testsrc=duration={seconds}:size=640x480:rate=30"),
            "-f".to_string(),
            "lavfi".to_string(),
            "-i".to_string(),
            format!("sine=frequency=440:duration={seconds}"),
            "-c:v".to_string(),
            "libx264".to_string(),
            "-c:a".to_string(),
            "aac".to_string(),
            "-t".to_string(),
            seconds.to_string(),
            "-y".to_string(),
        ];
        args.push(input.to_string_lossy().into_owned());
        let status = tokio::process::Command::new("ffmpeg")
            .args(args)
            .status()
            .await
            .expect("failed to spawn ffmpeg for test input");
        status.success().then_some(input)
    }

    #[test]
    fn should_fallback_on_fast_exit_only_for_non_zero_exits() {
        // The ladder cascades ONLY on a non-zero fast exit. A clean exit, with or
        // without a master, is an anchor property: cascading strands the session on
        // software.
        assert!(!should_fallback_on_fast_exit(true));
        assert!(should_fallback_on_fast_exit(false));
    }

    #[tokio::test]
    async fn wait_for_startup_detects_a_fast_failing_encoder() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let Some(input) = generate_test_input(tmp.path(), 2).await else {
            return;
        };

        let output_dir = tmp.path().join("hls_bad_encoder");
        tokio::fs::create_dir_all(&output_dir).await.unwrap();
        let tiers = active_tiers(480);

        // A nonexistent encoder fails at spawn on every machine, exercising the
        // early-exit fallback.
        let broken = crate::hardware::LadderEncoder {
            codec: crate::hardware::OutputCodec::H264,
            mechanism: crate::hardware::LadderEncoderMechanism::Software,
            name: "no-such-encoder",
            flags: Vec::new(),
            input_flags: Vec::new(),
            decode_hw: false,
            gpu_ladder: false,
            supports_10bit: false,
        };
        let tier_owned: Vec<RenditionTier> = tiers.iter().map(|t| (**t).clone()).collect();
        let mut handle = start_hls_transcode(
            &input,
            &output_dir,
            &tier_owned,
            &broken,
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            None,
        )
        .await
        .expect("HLS transcode should start");

        assert_eq!(
            wait_for_startup(
                &mut handle,
                &output_dir.join("master.m3u8"),
                Duration::from_secs(10)
            )
            .await
            .expect("try_wait"),
            StartupState::Exited,
            "a failing encoder must be detected as an early exit"
        );
        assert_eq!(
            handle.try_wait().expect("try_wait").map(|s| s.success()),
            Some(false),
            "the failed transcode must have exited non-zero"
        );

        // The captured stderr is what makes a broken hardware encoder debuggable.
        let stderr = handle
            .stderr_tail_settled(crate::process::STDERR_SETTLE_TIMEOUT)
            .await;
        assert!(
            stderr.to_lowercase().contains("no-such-encoder"),
            "stderr tail should name the failing encoder, got: {stderr}"
        );
    }

    /// Teardown stops the producer with a bounded SIGTERM → SIGKILL and reaps it.
    #[tokio::test]
    async fn terminate_stops_and_reaps_the_hls_producer() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let child = tokio::process::Command::new("/bin/sh")
            .arg("-c")
            .arg("trap 'exit 0' TERM; while :; do sleep 0.05; done")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .expect("spawn fake ffmpeg");
        let pid = child.id().expect("child pid");
        let mut handle = HlsTranscodeHandle {
            child,
            session_dir: tmp.path().to_path_buf(),
            stderr: StderrHandle::default(),
            reaped: false,
        };
        // Give the shell time to install its SIGTERM trap before the stop.
        tokio::time::sleep(Duration::from_millis(100)).await;

        let stopped = handle.terminate(crate::process::DEFAULT_STOP_POLICY).await;
        assert!(
            matches!(stopped, crate::process::ChildStop::Terminated(_)),
            "a cooperative producer exits on SIGTERM: {stopped:?}"
        );
        // SAFETY: signal 0 probes a pid we spawned; no signal is delivered.
        let rc = unsafe { libc::kill(pid as i32, 0) };
        assert_ne!(rc, 0, "the producer must be reaped, not left as a zombie");
    }

    /// Once the master exists, a running transcode is healthy and returns immediately
    /// instead of waiting out the grace.
    #[tokio::test]
    async fn wait_for_startup_returns_ready_as_soon_as_the_master_lands() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let master = tmp.path().join("master.m3u8");
        tokio::fs::write(&master, b"#EXTM3U\n").await.unwrap();

        let child = tokio::process::Command::new("sleep")
            .arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .expect("spawn sleep");
        let mut handle = HlsTranscodeHandle {
            child,
            session_dir: tmp.path().to_path_buf(),
            stderr: StderrHandle::default(),
            reaped: false,
        };

        let started = tokio::time::Instant::now();
        assert_eq!(
            wait_for_startup(&mut handle, &master, Duration::from_secs(10))
                .await
                .expect("try_wait"),
            StartupState::Ready,
            "a written master playlist must be treated as a healthy stage"
        );
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "the ready check must not burn the grace, took {:?}",
            started.elapsed()
        );
        drop(handle);
    }

    /// Alive but slow: no master and no exit, so the grace elapses and the caller falls
    /// through to its manifest wait.
    #[tokio::test]
    async fn wait_for_startup_reports_running_after_the_grace() {
        let tmp = tempfile::tempdir().expect("tempdir");

        let child = tokio::process::Command::new("sleep")
            .arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .expect("spawn sleep");
        let mut handle = HlsTranscodeHandle {
            child,
            session_dir: tmp.path().to_path_buf(),
            stderr: StderrHandle::default(),
            reaped: false,
        };

        assert_eq!(
            wait_for_startup(
                &mut handle,
                &tmp.path().join("master.m3u8"),
                Duration::from_millis(300)
            )
            .await
            .expect("try_wait"),
            StartupState::Running,
            "a live process without a master playlist is not a startup failure"
        );
        drop(handle);
    }

    #[tokio::test]
    async fn wait_for_startup_leaves_a_healthy_transcode_alone() {
        let has_ffmpeg = tokio::process::Command::new("ffmpeg")
            .arg("-version")
            .output()
            .await
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !has_ffmpeg {
            eprintln!(
                "skipping wait_for_startup_leaves_a_healthy_transcode_alone: ffmpeg not found"
            );
            return;
        }

        // A real-time lavfi transcode cannot outpace the wall clock, so it is still
        // running when the grace expires on any hardware.
        let child = tokio::process::Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-re",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=2:size=640x480:rate=30",
                "-f",
                "null",
                "-",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .expect("spawn ffmpeg");
        let mut handle = HlsTranscodeHandle {
            child,
            session_dir: std::path::PathBuf::from("/tmp"),
            stderr: StderrHandle::default(),
            reaped: false,
        };

        assert_eq!(
            wait_for_startup(
                &mut handle,
                &std::path::PathBuf::from("/tmp/does-not-exist-master.m3u8"),
                Duration::from_millis(300)
            )
            .await
            .expect("try_wait"),
            StartupState::Running,
            "a running transcode must not be treated as an early exit"
        );
        // Drop kills the child — no dangling process between tests.
        drop(handle);
    }

    #[test]
    fn first_positive_segment_parses_the_referenced_file_only_for_real_extinf() {
        // Junk and comment lines between an entry and its filename must not confuse the
        // parser.
        assert_eq!(
            first_positive_segment("#EXTM3U\n#EXT-X-VERSION:3\n#EXTINF:0.000000,\nseg_000.ts\n"),
            None,
            "EXTINF:0 is junk, not a segment"
        );
        assert_eq!(
            first_positive_segment(
                "#EXTM3U\n#EXTINF:6.000000,\n#EXT-X-DISCONTINUITY\nseg_001.ts\n"
            )
            .as_deref(),
            Some("seg_001.ts"),
            "the filename is the first non-comment line after a real EXTINF"
        );
        assert_eq!(first_positive_segment("#EXTM3U\n#EXT-X-ENDLIST\n"), None);
    }

    #[tokio::test]
    async fn session_has_playable_content_distinguishes_real_segments_from_dead_anchor_junk() {
        // A dead anchor yields at most an `#EXTINF:0` junk segment; a real session has
        // positive durations.
        let tmp = tempfile::tempdir().expect("tempdir");
        let tier = tmp.path().join("1080p");
        std::fs::create_dir_all(&tier).unwrap();

        // Nothing written yet → no content.
        assert!(!session_has_playable_content(tmp.path()).await);

        // Junk: `#EXTINF:0.000000` (zero-frame anchor).
        std::fs::write(
            tier.join("playlist.m3u8"),
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXTINF:0.000000,\nseg_000.ts\n",
        )
        .unwrap();
        assert!(
            !session_has_playable_content(tmp.path()).await,
            "EXTINF:0 is not content"
        );

        // Positive EXTINF with no probe result (the segment is absent) → the playlist
        // verdict stands.
        std::fs::write(
            tier.join("playlist.m3u8"),
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXTINF:6.000000,\nseg_001.ts\n",
        )
        .unwrap();
        assert!(session_has_playable_content(tmp.path()).await);

        // The root master playlist has no EXTINF and is never a tier playlist.
        std::fs::write(
            tmp.path().join("master.m3u8"),
            "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=100,RESOLUTION=1920x1080\n1080p/playlist.m3u8\n",
        )
        .unwrap();
        assert!(session_has_playable_content(tmp.path()).await);
    }

    /// A session whose 1080p playlist references a positive-EXTINF `seg_000.ts`; the
    /// probes decide if it is playable.
    fn write_positive_session(session: &Path) {
        let tier = session.join("1080p");
        std::fs::create_dir_all(&tier).unwrap();
        std::fs::write(
            tier.join("playlist.m3u8"),
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXTINF:6.000000,\nseg_000.ts\n",
        )
        .unwrap();
    }

    #[tokio::test]
    async fn session_has_playable_content_rejects_a_positive_extinf_audio_only_tail() {
        // The dead zone: audio outlives the video, so ffmpeg writes positive-EXTINF
        // audio-only segments. The playlist claims content, but a client would stall
        // without video, so the probe must reject it.
        let tmp = tempfile::tempdir().expect("tempdir");
        write_positive_session(tmp.path());
        let fake = crate::test_support::write_fake_ffprobe(tmp.path(), "echo 'audio,48'");
        assert!(
            !session_has_playable_content_with_ffprobe(tmp.path(), &fake).await,
            "an audio-only tail is not playable content"
        );
    }

    #[tokio::test]
    async fn session_has_playable_content_accepts_a_segment_with_real_video() {
        let tmp = tempfile::tempdir().expect("tempdir");
        write_positive_session(tmp.path());
        let fake = crate::test_support::write_fake_ffprobe(
            tmp.path(),
            "echo 'video,41'; echo 'audio,142'",
        );
        assert!(session_has_playable_content_with_ffprobe(tmp.path(), &fake).await);
    }

    #[tokio::test]
    async fn session_has_playable_content_accepts_a_mapped_but_empty_video_stream() {
        // Some builds write video headers with zero packets (N/A), which still means no
        // playable video.
        let tmp = tempfile::tempdir().expect("tempdir");
        write_positive_session(tmp.path());
        let fake = crate::test_support::write_fake_ffprobe(
            tmp.path(),
            "echo 'video,N/A'; echo 'audio,48'",
        );
        assert!(!session_has_playable_content_with_ffprobe(tmp.path(), &fake).await);
    }

    #[tokio::test]
    async fn session_has_playable_content_falls_back_to_the_playlist_when_probing_fails() {
        // Probe unavailable: the pre-probe playlist verdict stands, so a healthy session
        // is not churned.
        let tmp = tempfile::tempdir().expect("tempdir");
        write_positive_session(tmp.path());
        let fake = crate::test_support::write_fake_ffprobe(tmp.path(), "exit 1");
        assert!(session_has_playable_content_with_ffprobe(tmp.path(), &fake).await);
    }

    #[test]
    fn hdr_tone_map_graph_and_sdr_tags_are_emitted() {
        use crate::color::ColorPlan;
        let sw = crate::hardware::LadderEncoder::software();
        let tiers = &RENDITION_LADDER[0..1];
        let color = ColorPlan::for_source(
            true,
            false,
            true,
            &crate::color::SourceColor::new(
                Some("smpte2084"),
                Some("bt2020"),
                Some("bt2020nc"),
                Some("tv"),
                Some("yuv420p10le"),
                None,
            ),
        );
        let graph = build_hls_filter_complex_with_color(tiers, &sw, None, &color);
        assert!(
            graph.contains("setparams=color_primaries=bt2020"),
            "{graph}"
        );
        assert!(graph.contains("zscale=t=linear:npl=100"), "{graph}");
        assert!(graph.contains("tonemap=tonemap=hable:desat=0"), "{graph}");
        assert!(graph.contains("[vtm]split=1"), "{graph}");
        let args: Vec<String> = build_hls_command_with_color(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            tiers,
            &sw,
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            None,
            &graph,
            &color,
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
        assert!(args.windows(2).any(|p| p == ["-pix_fmt:v:0", "yuv420p"]));
        assert!(
            args.windows(2)
                .any(|p| p == ["-color_primaries:v:0", "bt709"])
        );
        assert!(args.windows(2).any(|p| p == ["-color_trc:v:0", "bt709"]));
        assert!(args.windows(2).any(|p| p == ["-colorspace:v:0", "bt709"]));
        assert!(args.windows(2).any(|p| p == ["-color_range:v:0", "tv"]));
    }

    #[test]
    fn hdr_passthrough_graph_uses_10bit_and_preserves_hdr_tags() {
        use crate::color::ColorPlan;
        let enc = crate::hardware::ladder_encoder_for_mechanism(
            crate::hardware::Mechanism::Vaapi,
            0,
            crate::hardware::OutputCodec::Hevc,
        )
        .expect("veapi hevc")
        .without_gpu_ladder();
        let tiers = &RENDITION_LADDER[0..1];
        let color = ColorPlan::for_source(
            true,
            true,
            true,
            &crate::color::SourceColor::new(
                Some("arib-std-b67"),
                Some("bt2020"),
                Some("bt2020nc"),
                Some("tv"),
                Some("yuv420p10le"),
                None,
            ),
        );
        let graph = build_hls_filter_complex_with_color(tiers, &enc, None, &color);
        assert!(!graph.contains("tonemap"), "{graph}");
        assert!(graph.contains("format=yuv420p10le"), "{graph}");
        assert!(graph.contains("format=p010le,hwupload"), "{graph}");
        let args: Vec<String> = build_hls_command_with_color(
            Path::new("/media/in.mkv"),
            Path::new("/cache/sess"),
            tiers,
            &enc,
            HlsAudioMode::Reencode("aac"),
            0.0,
            None,
            None,
            &graph,
            &color,
        )
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
        assert!(
            args.windows(2)
                .any(|p| p == ["-color_trc:v:0", "arib-std-b67"])
        );
        assert!(
            args.windows(2)
                .any(|p| p == ["-color_primaries:v:0", "bt2020"])
        );
    }
}
