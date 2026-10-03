//! Transcode service — capability-decision layer + ffmpeg orchestration.
//!
//! One business capability: determine whether a probed source can be served
//! directly to a client with a given profile, and if not, spawn a transcode
//! subprocess via the injected [`TranscodeRunner`].
//!
//! The runner is injectable so tests can substitute a stub without a real
//! ffmpeg on `PATH` — the same pattern as `ProbeService` / `ProbeRunner`.

use mariner_db::models::technical_info::MediaTechnicalInfo;
use mariner_media::hardware::Mechanism;
use mariner_media::transcode::{TranscodeError, TranscodeRunner, TranscodeSession};
use std::path::Path;
use std::sync::Arc;
use thiserror::Error;
use tokio::sync::Semaphore;

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

/// A client's requested output format — "what one container+codec combo
/// do you want" (v1 design decision: single profile, not a matrix).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscodeProfile {
    /// Target container, e.g. "mp4", "webm", "mkv".
    pub container: String,
    /// Target video codec, e.g. "h264", "h265", "vp9".
    /// `None` for audio-only streams.
    pub video_codec: Option<String>,
    /// Target audio codec, e.g. "aac", "mp3", "opus".
    /// `None` for video-only streams.
    pub audio_codec: Option<String>,
}

/// Errors from the transcode service layer (wraps runner errors).
#[derive(Error, Debug)]
pub enum TranscodeServiceError {
    /// The runner could not spawn or complete the transcode.
    #[error(transparent)]
    Runner(#[from] TranscodeError),

    /// The client requested a codec or container we don't know how to encode.
    #[error("unsupported transcode target: {0}")]
    UnsupportedTarget(String),
}

// ---------------------------------------------------------------------------
// Encoder / container mappings
// ---------------------------------------------------------------------------

/// Map a profile video codec name to the ffmpeg encoder name.
pub(crate) fn video_encoder_for(codec: &str) -> Option<&'static str> {
    match codec.to_lowercase().as_str() {
        "h264" => Some("libx264"),
        "h265" | "hevc" => Some("libx265"),
        "vp9" => Some("libvpx-vp9"),
        "vp8" => Some("libvpx"),
        "av1" => Some("libaom-av1"),
        _ => None,
    }
}

/// Map a profile audio codec name to the ffmpeg encoder name.
pub(crate) fn audio_encoder_for(codec: &str) -> Option<&'static str> {
    match codec.to_lowercase().as_str() {
        "aac" => Some("aac"),
        "mp3" => Some("libmp3lame"),
        "opus" => Some("libopus"),
        "vorbis" => Some("libvorbis"),
        "flac" => Some("flac"),
        _ => None,
    }
}

/// Map a profile container name to ffmpeg's `-f` value + extra flags.
pub(crate) fn container_args(container: &str) -> Option<(&'static str, &'static [&'static str])> {
    match container.to_lowercase().as_str() {
        "mp4" => Some(("mp4", &["-movflags", "frag_keyframe+empty_moov"])),
        "webm" => Some(("webm", &[])),
        "mkv" => Some(("matroska", &[])),
        "ogg" => Some(("ogg", &[])),
        _ => None,
    }
}

/// Containers the remux path (`-c copy` → fMP4) can convert from: the source
/// muxer's streams are structurally compatible with MP4, so a stream copy is
/// legal without a re-encode. ffprobe reports comma-joined format aliases
/// (e.g. `matroska,webm`), so each token is matched.
const REMUXABLE_SOURCE_CONTAINERS: &[&str] = &["matroska", "webm", "avi", "mov", "flv"];

/// Video codecs the remux path can carry into an MP4 (browser-playable in
/// `video/mp4`). `-c copy` cannot convert, so the source codec must already
/// be one of these.
const REMUXABLE_VIDEO_CODECS: &[&str] = &["h264", "hevc", "av1", "vp9"];

/// Whether the (video, audio) codec pair can ride in an MP4 that browsers
/// play. Video-only sources (no audio stream) are allowed: the mp4 muxer
/// handles the missing audio with an optional stream map.
fn remuxable_pair(video: &str, audio: Option<&str>) -> bool {
    match audio {
        Some(a) => {
            (video.eq_ignore_ascii_case("h264")
                && (a.eq_ignore_ascii_case("aac") || a.eq_ignore_ascii_case("mp3")))
                || (video.eq_ignore_ascii_case("hevc") && a.eq_ignore_ascii_case("aac"))
                || ((video.eq_ignore_ascii_case("av1") || video.eq_ignore_ascii_case("vp9"))
                    && a.eq_ignore_ascii_case("opus"))
        }
        None => true, // video-only source
    }
}

// ---------------------------------------------------------------------------
// TranscodeService
// ---------------------------------------------------------------------------

/// Maximum number of concurrent transcode sessions.
///
/// Process-per-request with no limit would exhaust RAM under load
/// (two simultaneous 4K software transcodes can saturate a modest
/// server). This semaphore gates `start_transcode` — requests beyond
/// the limit wait for a slot. Same pattern as `ProbeService` (which
/// uses a semaphore of 8 for ffprobe).
const MAX_CONCURRENT_TRANSCODES: usize = 2;

/// Transcoding capability — software + optional hardware acceleration.
///
/// Owns the decision logic, ffmpeg flag construction, and a
/// try-hardware-then-software fallback chain. The software runner is always
/// present. The hardware runner is `None` when no mechanism passed its
/// startup probe.
#[derive(Clone)]
pub struct TranscodeService {
    software_runner: Arc<dyn TranscodeRunner>,
    hardware_runner: Option<Arc<dyn TranscodeRunner>>,
    /// The active hardware mechanism + device index, used to resolve encoder
    /// names and device flags at transcode time. `None` when software-only.
    hardware: Option<(Mechanism, u32)>,
    semaphore: Arc<Semaphore>,
}

impl TranscodeService {
    /// Create a software-only transcode service (used when hardware
    /// acceleration is unavailable or for testing).
    pub fn new(runner: Arc<dyn TranscodeRunner>) -> Self {
        Self {
            software_runner: runner,
            hardware_runner: None,
            hardware: None,
            semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_TRANSCODES)),
        }
    }

    /// Create a service with both software and a hardware runner for the
    /// given mechanism.
    /// `start_transcode` tries the hardware runner first, falling back
    /// to software on failure.
    pub fn with_hardware(
        software: Arc<dyn TranscodeRunner>,
        hardware: Arc<dyn TranscodeRunner>,
        mechanism: Mechanism,
        device: u32,
    ) -> Self {
        Self {
            software_runner: software,
            hardware_runner: Some(hardware),
            hardware: Some((mechanism, device)),
            semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_TRANSCODES)),
        }
    }

    /// Create a service using the default ffmpeg runner from `PATH`
    /// (software-only — used when NVENC detection fails at startup).
    pub fn with_default_runner() -> Self {
        Self::new(Arc::new(mariner_media::transcode::FfmpegRunner::new()))
    }

    /// Decide whether the probed source can be served directly to a client
    /// that only supports `profile`.
    ///
    /// Returns `true` if the source container contains the profile's
    /// container token, and both video and audio codecs match (case-
    /// insensitive). Returns `true` if no probe data is available (can't
    /// compare — safest fallback is direct play).
    pub fn can_direct_play(
        source: Option<&MediaTechnicalInfo>,
        profile: &TranscodeProfile,
    ) -> bool {
        let tech = match source {
            Some(t) => t,
            // No probe data — can't compare. Direct play is the safe default.
            None => return true,
        };

        // Container match: split probe's comma-separated tokens, check if
        // any token equals the profile container (case-insensitive).
        let container_match = tech
            .container
            .as_deref()
            .unwrap_or("")
            .split(',')
            .any(|t| t.trim().eq_ignore_ascii_case(&profile.container));

        if !container_match {
            return false;
        }

        // Video codec match.
        let video_match = match (&tech.video_codec, &profile.video_codec) {
            (None, None) => true,
            (Some(src), Some(prof)) => src.eq_ignore_ascii_case(prof),
            _ => false, // one has video, the other doesn't
        };

        if !video_match {
            return false;
        }

        // Audio codec match.
        match (&tech.audio_codec, &profile.audio_codec) {
            (None, None) => true,
            (Some(src), Some(prof)) => src.eq_ignore_ascii_case(prof),
            _ => false,
        }
    }

    /// Decide whether the probed source can be remuxed (`-c copy`, no
    /// re-encode) into the profile's container.
    ///
    /// The remux path sits between direct play and transcode: the browser
    /// can play the source's *codecs* but not its *container* (e.g.
    /// h264/aac in matroska). Because the copy never re-encodes, the profile
    /// codecs must match the source codecs exactly and be a pair the MP4
    /// muxer + browsers accept (see [`remuxable_pair`]).
    ///
    /// Returns `false` (→ transcode) when the profile is not an mp4 target,
    /// the source container is already browser-direct-playable (handled by
    /// [`Self::can_direct_play`]), or the codecs don't fit the whitelist.
    pub fn can_remux(source: Option<&MediaTechnicalInfo>, profile: &TranscodeProfile) -> bool {
        let tech = match source {
            Some(t) => t,
            // No probe data — direct play is the safe default (see
            // `can_direct_play`); remux needs to know the codecs to decide.
            None => return false,
        };

        // The remux target is always a fragmented MP4.
        if !profile.container.eq_ignore_ascii_case("mp4") {
            return false;
        }

        // The source container must be remuxable but NOT already playable:
        // a source whose tokens include mp4/mov direct-plays (handled by
        // [`Self::can_direct_play`]) must never be treated as a remux
        // candidate — the decision layer stays self-consistent even if a
        // future caller skips the direct-play check. Single pass, no
        // allocation (sonic L12).
        let container = tech.container.as_deref().unwrap_or("");
        let mut remuxable_container = false;
        for token in container.split(',').map(str::trim) {
            if token.eq_ignore_ascii_case("mp4") || token.eq_ignore_ascii_case("mov") {
                return false;
            }
            if REMUXABLE_SOURCE_CONTAINERS
                .iter()
                .any(|c| token.eq_ignore_ascii_case(c))
            {
                remuxable_container = true;
            }
        }
        if !remuxable_container {
            return false;
        }

        // Video: the profile's target codec must be remuxable AND equal the
        // source codec (a stream copy cannot convert). Audio-only sources
        // have no video to remux.
        let (Some(src_video), Some(prof_video)) = (&tech.video_codec, &profile.video_codec) else {
            return false;
        };
        if !src_video.eq_ignore_ascii_case(prof_video)
            || !REMUXABLE_VIDEO_CODECS
                .iter()
                .any(|c| src_video.eq_ignore_ascii_case(c))
        {
            return false;
        }

        // Audio: the profile's target audio codec must equal the source's
        // (both present, or both absent for a video-only remux).
        match (&tech.audio_codec, &profile.audio_codec) {
            (None, None) => true,
            (Some(src_audio), Some(prof_audio)) => {
                src_audio.eq_ignore_ascii_case(prof_audio)
                    && remuxable_pair(src_video, Some(src_audio))
            }
            _ => false,
        }
    }

    /// Resolve the target content type from a profile's container.
    ///
    /// Returns `audio/*` MIME types when the profile has audio but no
    /// video codec (e.g. `?container=mp4&audio_codec=aac` → `audio/mp4`).
    pub fn content_type_for(profile: &TranscodeProfile) -> &'static str {
        let has_video = profile.video_codec.is_some();
        match profile.container.to_lowercase().as_str() {
            "mp4" if has_video => "video/mp4",
            "mp4" => "audio/mp4",
            "webm" if has_video => "video/webm",
            "webm" => "audio/webm",
            "mkv" => "video/x-matroska",
            "ogg" if has_video => "video/ogg",
            "ogg" => "audio/ogg",
            _ => "application/octet-stream",
        }
    }

    /// Start a transcode for `input` targeting `profile`.
    ///
    /// Resolves encoder names and container flags, gates concurrency via
    /// a semaphore, then tries the hardware runner (if available and
    /// codec-compatible) before falling back to software. `start_seconds` > 0
    /// fast-seeks the input so an anchored session (WI-5 v2 remux fallback)
    /// resumes at the playhead instead of from 0. `audio_channels` (the
    /// source's primary-audio channel count from the probe) caps the AAC
    /// re-encode at 6ch (Issue 20).
    pub async fn start_transcode(
        &self,
        input: &Path,
        profile: &TranscodeProfile,
        start_seconds: f64,
        audio_channels: Option<i64>,
    ) -> Result<TranscodeSession, TranscodeServiceError> {
        let _permit = self.semaphore.acquire().await.map_err(|_| {
            TranscodeServiceError::Runner(TranscodeError::SpawnError(
                "transcode semaphore closed".into(),
            ))
        })?;

        let (container_fmt, base_flags) = container_args(&profile.container).ok_or_else(|| {
            TranscodeServiceError::UnsupportedTarget(format!("container '{}'", profile.container))
        })?;

        let sw_video_enc = match &profile.video_codec {
            Some(vc) => video_encoder_for(vc).ok_or_else(|| {
                TranscodeServiceError::UnsupportedTarget(format!("video codec '{}'", vc))
            })?,
            None => "",
        };

        let audio_enc = match &profile.audio_codec {
            Some(ac) => audio_encoder_for(ac).ok_or_else(|| {
                TranscodeServiceError::UnsupportedTarget(format!("audio codec '{}'", ac))
            })?,
            None => "",
        };

        let extra_flags = build_extra_flags(base_flags, sw_video_enc, audio_enc, audio_channels);

        // Try hardware path if available and codec-compatible. `hardware` is
        // always set whenever `hardware_runner` is (they're built together),
        // so resolve both in one match.
        if let (Some(hw), Some((mechanism, device))) =
            (self.hardware_runner.as_ref(), self.hardware)
        {
            if let Some((hw_video, hw_input_flags, hw_flags)) =
                hardware_encoder_for(sw_video_enc, mechanism, device)
            {
                // Device paths/flags are runtime strings (e.g. the resolved
                // `-vaapi_device` path) that must outlive the ffmpeg run —
                // build owned values here and borrow them into the runner call.
                let input_refs: Vec<&str> = hw_input_flags.iter().map(|s| s.as_str()).collect();
                let mut flags: Vec<String> = extra_flags.iter().map(|s| s.to_string()).collect();
                flags.extend(hw_flags);
                let flag_refs: Vec<&str> = flags.iter().map(|s| s.as_str()).collect();
                match hw
                    .run(
                        input,
                        &input_refs,
                        &hw_video,
                        audio_enc,
                        container_fmt,
                        &flag_refs,
                        start_seconds,
                    )
                    .await
                {
                    Ok(session) => return Ok(session),
                    Err(e) => {
                        tracing::warn!(
                            mechanism = mechanism.label(),
                            error = %e,
                            "hardware transcode failed, falling back to software"
                        );
                    }
                }
            }
        }

        // Software path (also the fallback). No pre-input device flags.
        self.software_runner
            .run(
                input,
                &[],
                sw_video_enc,
                audio_enc,
                container_fmt,
                &extra_flags,
                start_seconds,
            )
            .await
            .map_err(Into::into)
    }
}

// ---------------------------------------------------------------------------
// Hardware encoder mapping
// ---------------------------------------------------------------------------

/// Map a resolved software encoder name to its NVENC equivalent.
///
/// Takes ffmpeg encoder names (e.g. `"libx264"`), not profile codec
/// names (e.g. `"h264"`), because the caller has already resolved the
/// software encoder through [`video_encoder_for`].
/// Returns `None` for codecs NVENC doesn't support (vp8, vp9).
pub(crate) fn nvenc_video_encoder_for(sw_encoder: &str) -> Option<&'static str> {
    match sw_encoder {
        "libx264" => Some("h264_nvenc"),
        "libx265" => Some("hevc_nvenc"),
        "libaom-av1" => Some("av1_nvenc"),
        _ => None,
    }
}

/// Resolve the hardware encoder identity for the direct-transcode path from
/// the software encoder name, the active mechanism, and the device index.
///
/// Returns `(encoder_name, pre_input_flags, extra_flags)`:
/// - `pre_input_flags` are emitted before `-i` (device init) — VAAPI's
///   `-vaapi_device`; empty for NVENC.
/// - `extra_flags` ride the output section — NVENC's `-gpu`, and VAAPI's
///   `format=nv12,hwupload` filter so the encoder gets hardware surfaces.
///
/// Returns `None` when the mechanism/codec has no direct-transcode wiring
/// (the caller falls back to software). Mirrors `hardware::h264_encoder`'s
/// VAAPI device resolution so the path matches the HLS encode.
pub(crate) fn hardware_encoder_for(
    sw_encoder: &str,
    mechanism: Mechanism,
    device: u32,
) -> Option<(String, Vec<String>, Vec<String>)> {
    let (name, input_flags, flags) = match mechanism {
        Mechanism::Nvenc => (
            nvenc_video_encoder_for(sw_encoder)?,
            Vec::new(),
            vec!["-gpu".into(), device.to_string()],
        ),
        Mechanism::Vaapi => (
            vaapi_video_encoder_for(sw_encoder)?,
            vec![
                "-vaapi_device".into(),
                mariner_media::hardware::vaapi_device(device),
            ],
            vec!["-vf".into(), "format=nv12,hwupload".into()],
        ),
        // V4L2 M2M takes CPU frames directly (no hwupload / no device flag);
        // ffmpeg auto-selects the right /dev/video* node. Only wired for H.264
        // — the most common Pi/ARM target — other codecs fall back to software.
        Mechanism::V4L2M2M => (
            v4l2_m2m_video_encoder_for(sw_encoder)?,
            Vec::new(),
            Vec::new(),
        ),
        _ => return None,
    };
    Some((name.to_string(), input_flags, flags))
}

/// Map a resolved software encoder name to its VAAPI equivalent.
pub(crate) fn vaapi_video_encoder_for(sw_encoder: &str) -> Option<&'static str> {
    match sw_encoder {
        "libx264" => Some("h264_vaapi"),
        "libx265" => Some("hevc_vaapi"),
        "libaom-av1" => Some("av1_vaapi"),
        _ => None,
    }
}

/// Map a resolved software encoder to its V4L2 memory-to-memory equivalent
/// (Raspberry Pi / ARM SoCs). ffmpeg's `h264_v4l2m2m` is the widely-supported
/// path; H.265/VT-`hevc_v4l2m2m` exists but is less universally available, so
/// we wire only H.264 for now (others fall back to software).
pub(crate) fn v4l2_m2m_video_encoder_for(sw_encoder: &str) -> Option<&'static str> {
    match sw_encoder {
        "libx264" => Some("h264_v4l2m2m"),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Flag construction helper
// ---------------------------------------------------------------------------

/// Build the extra ffmpeg flags from container flags + stream exclusion.
///
/// -vn: skip video when profile is audio-only (prevents video leak)
/// -an: skip audio when profile is video-only (prevents audio leak)
/// -ac: cap the AAC re-encode at 6ch (Issue 20) — ADTS can't carry >7
///      channel configurations, so a 5.1.2/7.1.4 source (8ch) would kill the
///      session with "channelConfiguration > 7 is not supported in ADTS".
fn build_extra_flags<'a>(
    base_flags: &[&'a str],
    video_enc: &str,
    audio_enc: &str,
    audio_channels: Option<i64>,
) -> Vec<&'a str> {
    let mut flags: Vec<&str> = base_flags.to_vec();
    if video_enc.is_empty() && !audio_enc.is_empty() {
        flags.push("-vn");
    }
    if audio_enc.is_empty() && !video_enc.is_empty() {
        flags.push("-an");
    }
    if audio_enc == "aac" && audio_channels.is_some_and(|ch| ch > 6) {
        flags.extend(["-ac", "6"]);
    }
    flags
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use mariner_db::models::technical_info::MediaTechnicalInfo;
    use mariner_media::transcode::{StubTranscodeRunner, TranscodeRunner, TranscodeSession};
    #[allow(unused_imports)]
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    // ------------------------------------------------------------------
    // can_direct_play
    // ------------------------------------------------------------------

    fn probe(container: &str, video: &str, audio: &str) -> MediaTechnicalInfo {
        MediaTechnicalInfo {
            id: crate::MediaTechnicalInfoId::new(),
            media_item_id: crate::ItemId::new(),
            container: Some(container.to_owned()),
            video_codec: Some(video.to_owned()),
            video_profile: None,
            video_pix_fmt: None,
            color_transfer: None,
            color_primaries: None,
            audio_codec: Some(audio.to_owned()),
            audio_channels: None,
            audio_sample_rate: None,
            resolution_width: Some(1920),
            resolution_height: Some(1080),
            duration_seconds: Some(120.0),
            created_at: 1,
            updated_at: 1,
        }
    }

    #[test]
    fn can_direct_play_exact_match() {
        let src = probe("mov,mp4,m4a,3gp,3g2,mj2", "h264", "aac");
        let profile = TranscodeProfile {
            container: "mp4".into(),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
        };
        assert!(TranscodeService::can_direct_play(Some(&src), &profile));
    }

    #[test]
    fn can_direct_play_container_mismatch() {
        let src = probe("matroska,webm", "h264", "aac");
        let profile = TranscodeProfile {
            container: "mp4".into(),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
        };
        assert!(!TranscodeService::can_direct_play(Some(&src), &profile));
    }

    #[test]
    fn can_direct_play_video_codec_mismatch() {
        let src = probe("mov,mp4,m4a,3gp,3g2,mj2", "h265", "aac");
        let profile = TranscodeProfile {
            container: "mp4".into(),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
        };
        assert!(!TranscodeService::can_direct_play(Some(&src), &profile));
    }

    #[test]
    fn can_direct_play_audio_codec_mismatch() {
        let src = probe("mov,mp4,m4a,3gp,3g2,mj2", "h264", "ac3");
        let profile = TranscodeProfile {
            container: "mp4".into(),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
        };
        assert!(!TranscodeService::can_direct_play(Some(&src), &profile));
    }

    #[test]
    fn can_direct_play_case_insensitive() {
        let src = probe("mov,mp4,m4a,3gp,3g2,mj2", "H264", "AAC");
        let profile = TranscodeProfile {
            container: "MP4".into(),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
        };
        assert!(TranscodeService::can_direct_play(Some(&src), &profile));
    }

    #[test]
    fn can_direct_play_container_comma_split() {
        let src = probe("matroska,webm", "h264", "aac");
        let profile = TranscodeProfile {
            container: "webm".into(),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
        };
        assert!(TranscodeService::can_direct_play(Some(&src), &profile));
    }

    #[test]
    fn can_direct_play_no_probe_data() {
        let profile = TranscodeProfile {
            container: "mp4".into(),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
        };
        assert!(TranscodeService::can_direct_play(None, &profile));
    }

    #[test]
    fn can_direct_play_audio_only_source_video_profile() {
        let mut src = probe("mov,mp4,m4a,3gp,3g2,mj2", "h264", "aac");
        src.video_codec = None;
        let profile = TranscodeProfile {
            container: "mp4".into(),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
        };
        assert!(!TranscodeService::can_direct_play(Some(&src), &profile));
    }

    #[test]
    fn can_direct_play_video_only_source_audio_profile() {
        let mut src = probe("mov,mp4,m4a,3gp,3g2,mj2", "h264", "aac");
        src.audio_codec = None;
        let profile = TranscodeProfile {
            container: "mp4".into(),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
        };
        assert!(!TranscodeService::can_direct_play(Some(&src), &profile));
    }

    #[test]
    fn can_direct_play_audio_only_match() {
        let mut src = probe("m4a", "h264", "aac");
        src.video_codec = None;
        let profile = TranscodeProfile {
            container: "mp4".into(),
            video_codec: None,
            audio_codec: Some("aac".into()),
        };
        // Container "m4a" not in comma-split "mp4" → mismatch
        assert!(!TranscodeService::can_direct_play(Some(&src), &profile));
    }

    #[test]
    fn can_direct_play_no_container_in_source() {
        let mut src = probe("mov,mp4,m4a,3gp,3g2,mj2", "h264", "aac");
        src.container = None;
        let profile = TranscodeProfile {
            container: "mp4".into(),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
        };
        // None.unwrap_or("") → empty string → no tokens match
        assert!(!TranscodeService::can_direct_play(Some(&src), &profile));
    }

    // ------------------------------------------------------------------
    // can_remux (mkv→fMP4 Direct Stream, WI-5 / MAR-119)
    // ------------------------------------------------------------------

    fn mp4_profile(video: &str, audio: &str) -> TranscodeProfile {
        TranscodeProfile {
            container: "mp4".into(),
            video_codec: Some(video.into()),
            audio_codec: Some(audio.into()),
        }
    }

    #[test]
    fn can_remux_h264_aac_in_mkv() {
        let src = probe("matroska,webm", "h264", "aac");
        assert!(TranscodeService::can_remux(
            Some(&src),
            &mp4_profile("h264", "aac")
        ));
    }

    #[test]
    fn can_remux_hevc_aac_in_avi() {
        let src = probe("avi", "hevc", "aac");
        assert!(TranscodeService::can_remux(
            Some(&src),
            &mp4_profile("hevc", "aac")
        ));
    }

    #[test]
    fn can_remux_vp9_opus_in_flv() {
        let src = probe("flv", "vp9", "opus");
        assert!(TranscodeService::can_remux(
            Some(&src),
            &mp4_profile("vp9", "opus")
        ));
    }

    #[test]
    fn can_remux_av1_opus_in_webm() {
        let src = probe("webm", "av1", "opus");
        assert!(TranscodeService::can_remux(
            Some(&src),
            &mp4_profile("av1", "opus")
        ));
    }

    #[test]
    fn can_remux_h264_mp3_in_mkv() {
        let src = probe("matroska,webm", "h264", "mp3");
        assert!(TranscodeService::can_remux(
            Some(&src),
            &mp4_profile("h264", "mp3")
        ));
    }

    #[test]
    fn can_remux_video_only_h264_in_mkv() {
        let mut src = probe("matroska,webm", "h264", "aac");
        src.audio_codec = None;
        let profile = TranscodeProfile {
            container: "mp4".into(),
            video_codec: Some("h264".into()),
            audio_codec: None,
        };
        assert!(TranscodeService::can_remux(Some(&src), &profile));
    }

    #[test]
    fn can_remux_case_insensitive() {
        let src = probe("MATROSKA,WEBM", "H264", "AAC");
        assert!(TranscodeService::can_remux(
            Some(&src),
            &mp4_profile("h264", "aac")
        ));
    }

    // Negative cases — these must stay on the transcode path.

    #[test]
    fn can_remux_rejects_non_mp4_target() {
        // A client asking for webm output from an mkv is a transcode, not a
        // remux (the remux target is always fMP4).
        let src = probe("matroska,webm", "h264", "aac");
        let profile = TranscodeProfile {
            container: "webm".into(),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
        };
        assert!(!TranscodeService::can_remux(Some(&src), &profile));
    }

    #[test]
    fn can_remux_rejects_non_remuxable_container() {
        // mpeg4-in-avi is NOT remuxable: mpeg4 video is not in the mp4
        // browser-playable codec whitelist → transcode.
        let src = probe("avi", "mpeg4", "mp3");
        assert!(!TranscodeService::can_remux(
            Some(&src),
            &mp4_profile("mpeg4", "mp3")
        ));
    }

    #[test]
    fn can_remux_rejects_unknown_container() {
        let src = probe("rm", "h264", "aac");
        assert!(!TranscodeService::can_remux(
            Some(&src),
            &mp4_profile("h264", "aac")
        ));
    }

    #[test]
    fn can_remux_rejects_video_codec_mismatch_with_profile() {
        // `-c copy` cannot convert — the profile video codec must equal the
        // source's. A mismatch means transcode.
        let src = probe("matroska,webm", "hevc", "aac");
        assert!(!TranscodeService::can_remux(
            Some(&src),
            &mp4_profile("h264", "aac")
        ));
    }

    #[test]
    fn can_remux_rejects_audio_codec_mismatch_with_profile() {
        let src = probe("matroska,webm", "h264", "ac3");
        assert!(!TranscodeService::can_remux(
            Some(&src),
            &mp4_profile("h264", "aac")
        ));
    }

    #[test]
    fn can_remux_rejects_non_whitelisted_video_codec() {
        // h264/HEVC/AV1/VP9 only — e.g. VC-1 in mkv stays a transcode.
        let src = probe("matroska,webm", "vc1", "aac");
        assert!(!TranscodeService::can_remux(
            Some(&src),
            &mp4_profile("vc1", "aac")
        ));
    }

    #[test]
    fn can_remux_rejects_non_whitelisted_audio_pair() {
        // dts-in-mkv is not browser-playable in mp4 → transcode.
        let src = probe("matroska,webm", "h264", "dts");
        assert!(!TranscodeService::can_remux(
            Some(&src),
            &mp4_profile("h264", "dts")
        ));
    }

    #[test]
    fn can_remux_rejects_audio_only_source() {
        // No video stream → nothing to remux (audio-only sources direct-play
        // as mp4/m4a when compatible).
        let mut src = probe("matroska,webm", "h264", "aac");
        src.video_codec = None;
        assert!(!TranscodeService::can_remux(
            Some(&src),
            &mp4_profile("h264", "aac")
        ));
    }

    #[test]
    fn can_remux_no_probe_data() {
        // No probe data → can't confirm the codecs → transcode (direct play
        // is the no-probe default, remux is not).
        assert!(!TranscodeService::can_remux(
            None,
            &mp4_profile("h264", "aac")
        ));
    }

    #[test]
    fn can_remux_rejects_mp4_source() {
        // A source whose tokens already include mp4 direct-plays — remux is
        // only reached after direct play fails, so this is a guard, not a
        // reachable branch.
        let src = probe("mov,mp4,m4a,3gp,3g2,mj2", "h264", "aac");
        assert!(!TranscodeService::can_remux(
            Some(&src),
            &mp4_profile("h264", "aac")
        ));
    }

    // ------------------------------------------------------------------
    // Encoder mapping
    // ------------------------------------------------------------------

    #[test]
    fn encoder_mapping_h264() {
        assert_eq!(video_encoder_for("h264"), Some("libx264"));
    }

    #[test]
    fn encoder_mapping_h265() {
        assert_eq!(video_encoder_for("h265"), Some("libx265"));
        assert_eq!(video_encoder_for("hevc"), Some("libx265"));
    }

    #[test]
    fn encoder_mapping_vp9() {
        assert_eq!(video_encoder_for("vp9"), Some("libvpx-vp9"));
    }

    #[test]
    fn encoder_mapping_unknown_video_codec() {
        assert_eq!(video_encoder_for("prores"), None);
    }

    #[test]
    fn encoder_mapping_aac() {
        assert_eq!(audio_encoder_for("aac"), Some("aac"));
    }

    #[test]
    fn encoder_mapping_mp3() {
        assert_eq!(audio_encoder_for("mp3"), Some("libmp3lame"));
    }

    #[test]
    fn encoder_mapping_opus() {
        assert_eq!(audio_encoder_for("opus"), Some("libopus"));
    }

    #[test]
    fn encoder_mapping_unknown_audio_codec() {
        assert_eq!(audio_encoder_for("dts"), None);
    }

    // ------------------------------------------------------------------
    // Container mapping
    // ------------------------------------------------------------------

    #[test]
    fn container_mapping_mp4_has_frag_flags() {
        let (fmt, flags) = container_args("mp4").unwrap();
        assert_eq!(fmt, "mp4");
        assert!(flags.contains(&"-movflags"));
        assert!(flags.contains(&"frag_keyframe+empty_moov"));
    }

    #[test]
    fn container_mapping_webm_no_extra_flags() {
        let (fmt, flags) = container_args("webm").unwrap();
        assert_eq!(fmt, "webm");
        assert!(flags.is_empty());
    }

    #[test]
    fn container_mapping_mkv() {
        let (fmt, _) = container_args("mkv").unwrap();
        assert_eq!(fmt, "matroska");
    }

    // ------------------------------------------------------------------
    // Unsupported target
    // ------------------------------------------------------------------

    #[tokio::test]
    async fn unsupported_container_returns_error() {
        let service = TranscodeService::new(Arc::new(StubTranscodeRunner));
        let profile = TranscodeProfile {
            container: "avi".into(),
            video_codec: Some("h264".into()),
            audio_codec: Some("aac".into()),
        };
        let err = service
            .start_transcode(Path::new("/nonexistent"), &profile, 0.0, None)
            .await
            .expect_err("should fail");
        match err {
            TranscodeServiceError::UnsupportedTarget(_) => {}
            other => panic!("expected UnsupportedTarget, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn unsupported_video_codec_returns_error() {
        let service = TranscodeService::new(Arc::new(StubTranscodeRunner));
        let profile = TranscodeProfile {
            container: "mp4".into(),
            video_codec: Some("prores".into()),
            audio_codec: Some("aac".into()),
        };
        let err = service
            .start_transcode(Path::new("/nonexistent"), &profile, 0.0, None)
            .await
            .expect_err("should fail");
        match err {
            TranscodeServiceError::UnsupportedTarget(_) => {}
            other => panic!("expected UnsupportedTarget, got {other:?}"),
        }
    }

    // ------------------------------------------------------------------
    // content_type_for
    // ------------------------------------------------------------------

    #[test]
    fn content_type_for_mp4() {
        let profile = TranscodeProfile {
            container: "mp4".into(),
            video_codec: Some("h264".into()),
            audio_codec: None,
        };
        assert_eq!(TranscodeService::content_type_for(&profile), "video/mp4");
    }

    #[test]
    fn content_type_for_mp4_audio_only() {
        let profile = TranscodeProfile {
            container: "mp4".into(),
            video_codec: None,
            audio_codec: Some("aac".into()),
        };
        assert_eq!(TranscodeService::content_type_for(&profile), "audio/mp4");
    }

    #[test]
    fn content_type_for_webm() {
        let profile = TranscodeProfile {
            container: "webm".into(),
            video_codec: Some("vp9".into()),
            audio_codec: None,
        };
        assert_eq!(TranscodeService::content_type_for(&profile), "video/webm");
    }

    #[test]
    fn content_type_for_ogg_audio_only() {
        let profile = TranscodeProfile {
            container: "ogg".into(),
            video_codec: None,
            audio_codec: Some("opus".into()),
        };
        assert_eq!(TranscodeService::content_type_for(&profile), "audio/ogg");
    }

    #[test]
    fn content_type_for_unknown_container() {
        let profile = TranscodeProfile {
            container: "xyz".into(),
            video_codec: None,
            audio_codec: None,
        };
        assert_eq!(
            TranscodeService::content_type_for(&profile),
            "application/octet-stream"
        );
    }

    // ------------------------------------------------------------------
    // NVENC encoder mapping
    // ------------------------------------------------------------------

    #[test]
    fn nvenc_encoder_h264() {
        assert_eq!(nvenc_video_encoder_for("libx264"), Some("h264_nvenc"));
    }

    #[test]
    fn nvenc_encoder_hevc() {
        assert_eq!(nvenc_video_encoder_for("libx265"), Some("hevc_nvenc"));
    }

    #[test]
    fn nvenc_encoder_av1() {
        assert_eq!(nvenc_video_encoder_for("libaom-av1"), Some("av1_nvenc"));
    }

    #[test]
    fn nvenc_encoder_unsupported() {
        assert_eq!(nvenc_video_encoder_for("libvpx-vp9"), None);
    }

    #[test]
    fn hardware_encoder_for_returns_name_and_device_flags_for_nvenc() {
        // NVENC: encoder name + `-gpu <device>` in the output flags, no
        // pre-input flags.
        let (name, input_flags, flags) =
            hardware_encoder_for("libx264", Mechanism::Nvenc, 2).unwrap();
        assert_eq!(name, "h264_nvenc");
        assert!(input_flags.is_empty());
        assert_eq!(flags, vec!["-gpu".to_string(), "2".to_string()]);
    }

    #[test]
    fn hardware_encoder_for_vaapi_uploads_and_init_device() {
        // VAAPI: `-vaapi_device` must precede `-i`, and the encoder needs a
        // `format=nv12,hwupload` graph (it only consumes hardware surfaces).
        let (name, input_flags, flags) =
            hardware_encoder_for("libx264", Mechanism::Vaapi, 3).unwrap();
        assert_eq!(name, "h264_vaapi");
        assert_eq!(
            input_flags,
            vec![
                "-vaapi_device".to_string(),
                mariner_media::hardware::vaapi_device(3)
            ]
        );
        assert_eq!(
            flags,
            vec!["-vf".to_string(), "format=nv12,hwupload".to_string()]
        );
    }

    #[test]
    fn software_mechanism_has_no_hardware_encoder() {
        assert!(hardware_encoder_for("libx264", Mechanism::None, 0).is_none());
        assert!(hardware_encoder_for("libx264", Mechanism::Qsv, 0).is_none());
    }

    #[test]
    fn v4l2_m2m_encoder_h264() {
        assert_eq!(v4l2_m2m_video_encoder_for("libx264"), Some("h264_v4l2m2m"));
        // Only H.264 is wired for V4L2 M2M; other codecs fall back to software.
        assert_eq!(v4l2_m2m_video_encoder_for("libx265"), None);
    }

    #[test]
    fn hardware_encoder_for_v4l2_m2m_cpu_frames_no_device_flags() {
        // V4L2 M2M feeds CPU frames directly: no pre-input device init and no
        // hwupload filter (unlike VAAPI). ffmpeg auto-selects the /dev/video* node.
        let (name, input_flags, flags) =
            hardware_encoder_for("libx264", Mechanism::V4L2M2M, 1).unwrap();
        assert_eq!(name, "h264_v4l2m2m");
        assert!(input_flags.is_empty());
        assert!(flags.is_empty());
    }

    // ------------------------------------------------------------------
    // Hardware/software routing
    // ------------------------------------------------------------------

    /// A runner that records how many times it was called and returns a
    /// pre-configured result.
    #[derive(Clone)]
    struct RecordingRunner {
        calls: Arc<std::sync::atomic::AtomicUsize>,
        result: Result<(), TranscodeError>,
    }

    impl RecordingRunner {
        fn new_success() -> Self {
            Self {
                calls: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
                result: Ok(()),
            }
        }

        fn new_failure() -> Self {
            Self {
                calls: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
                result: Err(TranscodeError::SpawnError("simulated failure".into())),
            }
        }

        fn call_count(&self) -> usize {
            self.calls.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    #[async_trait]
    impl TranscodeRunner for RecordingRunner {
        async fn run(
            &self,
            _input: &Path,
            _pre_input_flags: &[&str],
            _video_encoder: &str,
            _audio_encoder: &str,
            _container_format: &str,
            _extra_flags: &[&str],
            _start_seconds: f64,
        ) -> Result<TranscodeSession, TranscodeError> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            match &self.result {
                Ok(()) => {
                    // Use cat on a known file to create a valid session.
                    let child = tokio::process::Command::new("cat")
                        .arg("/dev/null")
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::piped())
                        .stderr(std::process::Stdio::piped())
                        .kill_on_drop(true)
                        .spawn()
                        .map_err(|e| TranscodeError::SpawnError(e.to_string()))?;
                    Ok(TranscodeSession { child })
                }
                Err(e) => Err(e.clone()),
            }
        }
    }

    #[tokio::test]
    async fn nvenc_available_routes_to_hardware() {
        let sw = Arc::new(RecordingRunner::new_success());
        let hw = Arc::new(RecordingRunner::new_success());
        let service = TranscodeService::with_hardware(sw.clone(), hw.clone(), Mechanism::Nvenc, 0);

        let result = service
            .start_transcode(
                Path::new("/dev/null"),
                &TranscodeProfile {
                    container: "mp4".into(),
                    video_codec: Some("h264".into()),
                    audio_codec: Some("aac".into()),
                },
                0.0,
                None,
            )
            .await;

        assert!(result.is_ok(), "transcode should succeed");
        assert_eq!(hw.call_count(), 1, "hardware runner should be called once");
        assert_eq!(sw.call_count(), 0, "software runner should not be called");
    }

    #[tokio::test]
    async fn vaapi_routes_to_hardware_with_upload_graph() {
        // VAAPI is wired into direct transcode: even the recording runner is
        // a hardware runner, so with a VAAPI mechanism the hardware path is
        // taken.
        let sw = Arc::new(RecordingRunner::new_success());
        let hw = Arc::new(RecordingRunner::new_success());
        let service = TranscodeService::with_hardware(sw.clone(), hw.clone(), Mechanism::Vaapi, 0);

        let result = service
            .start_transcode(
                Path::new("/dev/null"),
                &TranscodeProfile {
                    container: "mp4".into(),
                    video_codec: Some("h264".into()),
                    audio_codec: Some("aac".into()),
                },
                0.0,
                None,
            )
            .await;

        assert!(result.is_ok(), "transcode should succeed");
        assert_eq!(hw.call_count(), 1, "hardware runner should be called");
        assert_eq!(sw.call_count(), 0, "software runner should not be called");
    }

    #[tokio::test]
    async fn nvenc_unavailable_routes_to_software() {
        let sw = Arc::new(RecordingRunner::new_success());
        let service = TranscodeService::new(sw.clone());

        let result = service
            .start_transcode(
                Path::new("/dev/null"),
                &TranscodeProfile {
                    container: "mp4".into(),
                    video_codec: Some("h264".into()),
                    audio_codec: Some("aac".into()),
                },
                0.0,
                None,
            )
            .await;

        assert!(result.is_ok(), "transcode should succeed");
        assert_eq!(sw.call_count(), 1, "software runner should be called");
    }

    #[tokio::test]
    async fn nvenc_runtime_failure_falls_back_to_software() {
        let sw = Arc::new(RecordingRunner::new_success());
        let hw = Arc::new(RecordingRunner::new_failure());
        let service = TranscodeService::with_hardware(sw.clone(), hw.clone(), Mechanism::Nvenc, 0);

        let result = service
            .start_transcode(
                Path::new("/dev/null"),
                &TranscodeProfile {
                    container: "mp4".into(),
                    video_codec: Some("h264".into()),
                    audio_codec: Some("aac".into()),
                },
                0.0,
                None,
            )
            .await;

        assert!(result.is_ok(), "transcode should succeed");
        assert_eq!(hw.call_count(), 1, "hardware runner should be called once");
        assert_eq!(
            sw.call_count(),
            1,
            "software runner should be called as fallback"
        );
    }

    #[tokio::test]
    async fn nvenc_unsupported_codec_falls_back_to_software() {
        let sw = Arc::new(RecordingRunner::new_success());
        let hw = Arc::new(RecordingRunner::new_success());
        let service = TranscodeService::with_hardware(sw.clone(), hw.clone(), Mechanism::Nvenc, 0);

        let result = service
            .start_transcode(
                Path::new("/dev/null"),
                &TranscodeProfile {
                    container: "webm".into(),
                    video_codec: Some("vp9".into()),
                    audio_codec: Some("opus".into()),
                },
                0.0,
                None,
            )
            .await;

        assert!(result.is_ok(), "transcode should succeed");
        assert_eq!(
            hw.call_count(),
            0,
            "hardware runner should not be called (vp9 unsupported)"
        );
        assert_eq!(sw.call_count(), 1, "software runner should be called");
    }
}
