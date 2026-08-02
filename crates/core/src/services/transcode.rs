//! Transcode service — capability-decision layer + ffmpeg orchestration (MAR-028).
//!
//! One business capability (ADR-027): determine whether a probed source can
//! be served directly to a client with a given profile, and if not, spawn a
//! transcode subprocess via the injected [`TranscodeRunner`].
//!
//! The runner is injectable so tests can substitute a stub without a real
//! ffmpeg on `PATH` — the same pattern as `ProbeService` / `ProbeRunner`.

use crate::models::technical_info::MediaTechnicalInfo;
use crate::transcode::{TranscodeError, TranscodeRunner, TranscodeSession};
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
fn video_encoder_for(codec: &str) -> Option<&'static str> {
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
fn audio_encoder_for(codec: &str) -> Option<&'static str> {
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
fn container_args(container: &str) -> Option<(&'static str, &'static [&'static str])> {
    match container.to_lowercase().as_str() {
        "mp4" => Some(("mp4", &["-movflags", "frag_keyframe+empty_moov"])),
        "webm" => Some(("webm", &[])),
        "mkv" => Some(("matroska", &[])),
        "ogg" => Some(("ogg", &[])),
        _ => None,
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

/// Software transcoding capability (ADR-027).
///
/// Owns the decision logic (can this source be direct-played to this
/// client?) and the ffmpeg flag construction. Delegates actual process
/// spawning to the injected [`TranscodeRunner`].
#[derive(Clone)]
pub struct TranscodeService {
    runner: Arc<dyn TranscodeRunner>,
    semaphore: Arc<Semaphore>,
}

impl TranscodeService {
    /// Create a transcode service with the given runner (injectable for tests).
    pub fn new(runner: Arc<dyn TranscodeRunner>) -> Self {
        Self {
            runner,
            semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_TRANSCODES)),
        }
    }

    /// Create a service using the default ffmpeg runner from `PATH`.
    pub fn with_default_runner() -> Self {
        Self {
            runner: Arc::new(crate::transcode::FfmpegRunner::new()),
            semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_TRANSCODES)),
        }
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
    /// Resolves encoder names and container flags, gates concurrency
    /// via a semaphore (max 2 concurrent — prevents RAM exhaustion),
    /// and delegates to the injected [`TranscodeRunner`]. Returns a
    /// [`TranscodeSession`] whose stdout is the transcoded output.
    pub async fn start_transcode(
        &self,
        input: &Path,
        profile: &TranscodeProfile,
    ) -> Result<TranscodeSession, TranscodeServiceError> {
        let _permit = self.semaphore.acquire().await.map_err(|_| {
            TranscodeServiceError::Runner(TranscodeError::SpawnError(
                "transcode semaphore closed".into(),
            ))
        })?;

        let (container_fmt, base_flags) = container_args(&profile.container).ok_or_else(|| {
            TranscodeServiceError::UnsupportedTarget(format!("container '{}'", profile.container))
        })?;

        let video_enc = match &profile.video_codec {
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

        // Build extra flags: container flags + stream exclusion.
        // -vn: skip video when profile is audio-only (prevents video leak)
        // -an: skip audio when profile is video-only (prevents audio leak)
        let mut extra_flags: Vec<&str> = base_flags.to_vec();
        if video_enc.is_empty() && !audio_enc.is_empty() {
            extra_flags.push("-vn");
        }
        if audio_enc.is_empty() && !video_enc.is_empty() {
            extra_flags.push("-an");
        }

        let session = self
            .runner
            .run(input, video_enc, audio_enc, container_fmt, &extra_flags)
            .await?;

        Ok(session)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::technical_info::MediaTechnicalInfo;
    use crate::transcode::StubTranscodeRunner;

    // ------------------------------------------------------------------
    // can_direct_play
    // ------------------------------------------------------------------

    fn probe(container: &str, video: &str, audio: &str) -> MediaTechnicalInfo {
        MediaTechnicalInfo {
            id: 1,
            media_item_id: crate::domain::ItemId(1),
            container: Some(container.to_owned()),
            video_codec: Some(video.to_owned()),
            audio_codec: Some(audio.to_owned()),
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
            .start_transcode(Path::new("/nonexistent"), &profile)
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
            .start_transcode(Path::new("/nonexistent"), &profile)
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
}
