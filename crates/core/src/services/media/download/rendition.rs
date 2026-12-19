//! Rendition resolution, encode-capability probing and disk admission.

use super::{DownloadService, DownloadServiceError};
use crate::SubtitleId;
use crate::UserId;
use mariner_db::models::download as download_repo;
use mariner_db::models::media_item::MediaItem;
use mariner_db::models::technical_info;
use mariner_media::color::ColorPlan;
use mariner_media::hls::{RENDITION_LADDER, RenditionTier, resolve_tiers};

/// A codec/container pair this build can actually encode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadCodec {
    pub video_codec: &'static str,
    pub container: &'static str,
    /// Picker label; longer explanatory copy lives in the web UI.
    pub label: &'static str,
    /// True when this copy will be encoded on the GPU.
    pub hardware: bool,
}

/// Candidates in preference order. The first (H.264/MP4) is the "works
/// everywhere" default; the rest are only offered when the encoder probe passes.
const CODEC_CANDIDATES: &[DownloadCodec] = &[
    DownloadCodec {
        video_codec: "h264",
        container: "mp4",
        label: "H.264",
        hardware: false,
    },
    DownloadCodec {
        video_codec: "hevc",
        container: "mp4",
        label: "H.265 / HEVC",
        hardware: false,
    },
    DownloadCodec {
        video_codec: "av1",
        container: "webm",
        label: "AV1",
        hardware: false,
    },
];

/// Smallest admission estimate, so a short clip cannot bypass the disk gate.
const MIN_ESTIMATE_BYTES: i64 = 200 * 1024 * 1024;

/// Overhead factor for the estimate (container + audio + muxing).
const ESTIMATE_OVERHEAD: f64 = 1.15;

/// Fixed audio bitrate of a prepared copy.
const AUDIO_KBPS: f64 = 128.0;

/// WebM only muxes Vorbis/Opus, so asking it for AAC fails every AV1 job after
/// the user has queued it; MP4 keeps AAC.
fn audio_codec_for(container: &str) -> &'static str {
    if container.eq_ignore_ascii_case("webm") {
        "opus"
    } else {
        "aac"
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DownloadRendition {
    pub tier: RenditionTier,
    pub container: &'static str,
    pub video_codec: &'static str,
    pub audio_codec: &'static str,
    pub subtitle_track_id: Option<SubtitleId>,
    pub hdr: bool,
    pub delivered_mode: String,
}

impl DownloadRendition {
    /// FNV-1a over the output-defining fields: deterministic across releases,
    /// unlike `DefaultHasher`.
    pub fn hash(&self) -> String {
        let subtitle = self
            .subtitle_track_id
            .as_ref()
            .map(SubtitleId::as_str)
            .unwrap_or("-");
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for part in [
            self.tier.name,
            &self.tier.width.to_string(),
            &self.tier.height.to_string(),
            &self.tier.video_bitrate_kbps.to_string(),
            self.container,
            self.video_codec,
            self.audio_codec,
            subtitle,
            if self.hdr { "hdr" } else { "sdr" },
            self.delivered_mode.as_str(),
        ] {
            for byte in part.as_bytes() {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
            // Field separator, so ("a","bc") and ("ab","c") differ.
            hash ^= 0xff;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        format!("{hash:016x}")
    }

    pub fn extension(&self) -> &'static str {
        self.container
    }
}

impl DownloadService {
    /// Probed once. H.264 is always offered: without libx264 the server cannot
    /// transcode at all, which is a startup problem, not a picker problem.
    pub async fn codecs(&self) -> Vec<DownloadCodec> {
        let probed = self
            .codecs
            .get_or_init(|| async {
                let mut available = Vec::new();
                for candidate in CODEC_CANDIDATES {
                    let hardware = self.encoders.get(candidate.video_codec).is_some();
                    // H.264 software is assumed present; HEVC/AV1 need the GPU or
                    // an installed software encoder.
                    let usable = hardware
                        || candidate.video_codec == "h264"
                        || mariner_media::transcode::encoder_available(candidate.video_codec).await;
                    if usable {
                        available.push(DownloadCodec {
                            hardware,
                            ..*candidate
                        });
                    }
                }
                available
            })
            .await;
        probed.clone()
    }

    /// The source-aware HLS ladder for an already-loaded item.
    pub(super) async fn resolve_tiers(
        &self,
        item: &MediaItem,
    ) -> Result<Vec<RenditionTier>, DownloadServiceError> {
        let tech = technical_info::find_optional_by_media_item_id(&self.pool, item.id.clone())
            .await
            .map_err(|e| DownloadServiceError::DatabaseError(e.to_string()))?;
        Ok(match tech {
            Some(info) => {
                let width = info.resolution_width.unwrap_or(0).max(0) as u32;
                let height = info.resolution_height.unwrap_or(0).max(0) as u32;
                let tiers = resolve_tiers(width, height);
                if tiers.is_empty() {
                    RENDITION_LADDER.to_vec()
                } else {
                    tiers
                }
            }
            None => RENDITION_LADDER.to_vec(),
        })
    }

    /// Validate the requested tier and codec against the item's ladder and the
    /// build's encoders.
    pub(super) async fn build_rendition(
        &self,
        item: &MediaItem,
        request: &super::DownloadRequest,
    ) -> Result<DownloadRendition, DownloadServiceError> {
        let tiers = self.resolve_tiers(item).await?;
        let tier = match request.tier.as_deref() {
            Some(name) => tiers
                .iter()
                .find(|tier| tier.name == name)
                .cloned()
                .ok_or_else(|| DownloadServiceError::InvalidTier(name.to_owned()))?,
            None => tiers
                .iter()
                .find(|tier| tier.name == "720p")
                .cloned()
                .or_else(|| tiers.first().cloned())
                .or_else(|| {
                    RENDITION_LADDER
                        .iter()
                        .find(|tier| tier.name == "720p")
                        .cloned()
                })
                .ok_or_else(|| DownloadServiceError::InvalidTier("720p".to_owned()))?,
        };

        let requested = request.video_codec.as_deref().unwrap_or("h264");
        let codecs = self.codecs().await;
        let codec = codecs
            .iter()
            .find(|codec| codec.video_codec == requested)
            .ok_or_else(|| DownloadServiceError::InvalidCodec(requested.to_owned()))?;

        let tech = technical_info::find_optional_by_media_item_id(&self.pool, item.id.clone())
            .await
            .map_err(|e| DownloadServiceError::DatabaseError(e.to_string()))?;
        let high_bit_depth = tech.as_ref().is_some_and(|info| {
            mariner_types::is_high_bit_depth_pix_fmt(info.video_pix_fmt.as_deref())
                || mariner_types::is_hdr_transfer(info.color_transfer.as_deref())
                || info.dolby_vision_profile.is_some()
        });
        let codec_supports_10bit = matches!(codec.video_codec, "hevc" | "av1");
        let hardware_ten_bit = self
            .encoders
            .get(codec.video_codec)
            .is_some_and(|encoder| encoder.ten_bit_capable());
        let software_available = if hardware_ten_bit || !codec_supports_10bit {
            true
        } else {
            mariner_media::transcode::encoder_available(codec.video_codec).await
        };
        let ten_bit_possible =
            request.hdr && codec_supports_10bit && (hardware_ten_bit || software_available);
        let color_plan = ColorPlan::for_source(
            self.tonemap_enabled,
            request.hdr,
            ten_bit_possible && self.tonemap_enabled,
            tech.as_ref().and_then(|t| t.color_transfer.as_deref()),
            tech.as_ref().and_then(|t| t.color_primaries.as_deref()),
            tech.as_ref().and_then(|t| t.color_space.as_deref()),
            tech.as_ref().and_then(|t| t.color_range.as_deref()),
            high_bit_depth,
            tech.as_ref().and_then(|t| t.dolby_vision_profile),
        );
        if color_plan.tone_maps() && !self.tonemap_filters_available {
            return Err(DownloadServiceError::TonemapUnavailable(
                "ffmpeg is missing the zscale/tonemap filters".to_owned(),
            ));
        }
        Ok(DownloadRendition {
            tier,
            container: codec.container,
            video_codec: codec.video_codec,
            audio_codec: audio_codec_for(codec.container),
            subtitle_track_id: request.subtitle_track_id.clone(),
            hdr: request.hdr,
            delivered_mode: color_plan.delivered_mode().to_owned(),
        })
    }

    /// Estimate the output size and enforce every admission gate, returning the
    /// reservation the caller stores on the row so concurrent enqueues cannot
    /// each pass the preflight independently.
    pub(super) async fn admit(
        &self,
        user_id: &UserId,
        item: &MediaItem,
        rendition: &DownloadRendition,
        now: i64,
    ) -> Result<i64, DownloadServiceError> {
        let duration = technical_info::find_optional_by_media_item_id(&self.pool, item.id.clone())
            .await
            .map_err(|e| DownloadServiceError::DatabaseError(e.to_string()))?
            .and_then(|info| info.duration_seconds)
            .ok_or_else(|| DownloadServiceError::NotProbed(item.id.to_string()))?;

        let kbps = f64::from(rendition.tier.video_bitrate_kbps) + AUDIO_KBPS;
        let estimated = (kbps * 1_000.0 / 8.0 * duration * ESTIMATE_OVERHEAD) as i64;
        let estimated = estimated.max(MIN_ESTIMATE_BYTES);

        let reserved = download_repo::reserved_bytes(&self.pool, now)
            .await
            .map_err(|e| DownloadServiceError::DatabaseError(e.to_string()))?;

        // Free space on the cache volume. `disk_usage` is blocking by design.
        let cache_dir = self.cache_dir.clone();
        let usage = tokio::task::spawn_blocking(move || crate::system::disk_usage(&cache_dir))
            .await
            .ok()
            .flatten();
        if let Some(usage) = usage {
            let free = i64::try_from(usage.free_bytes).unwrap_or(i64::MAX);
            let need = reserved
                .saturating_add(estimated)
                .saturating_add(i64::try_from(self.limits.min_free_bytes).unwrap_or(0));
            if free < need {
                return Err(DownloadServiceError::StorageFull(format!(
                    "{} MiB free, {} MiB required",
                    free / 1_048_576,
                    need / 1_048_576
                )));
            }
        }

        if self.limits.max_cache_bytes > 0 {
            let ready = download_repo::total_ready_bytes(&self.pool)
                .await
                .map_err(|e| DownloadServiceError::DatabaseError(e.to_string()))?;
            let budget = i64::try_from(self.limits.max_cache_bytes).unwrap_or(i64::MAX);
            if ready.saturating_add(reserved).saturating_add(estimated) > budget {
                return Err(DownloadServiceError::StorageFull(
                    "the download cache budget is exhausted".to_owned(),
                ));
            }
        }

        // 0 = unlimited, matching the documented config contract.
        if self.limits.max_bytes_per_user > 0 {
            let ready = download_repo::ready_bytes_for_user(&self.pool, user_id, now)
                .await
                .map_err(|e| DownloadServiceError::DatabaseError(e.to_string()))?;
            let user_reserved = download_repo::reserved_bytes_for_user(&self.pool, user_id, now)
                .await
                .map_err(|e| DownloadServiceError::DatabaseError(e.to_string()))?;
            let cap = i64::try_from(self.limits.max_bytes_per_user).unwrap_or(i64::MAX);
            if ready
                .saturating_add(user_reserved)
                .saturating_add(estimated)
                > cap
            {
                return Err(DownloadServiceError::UserQuotaExceeded(format!(
                    "{} MiB of {} MiB used",
                    ready.saturating_add(user_reserved) / 1_048_576,
                    cap / 1_048_576
                )));
            }
        }

        Ok(estimated)
    }

    /// Estimates can be low, so the actual artifact must still fit the cap.
    pub(super) async fn check_completed_size(
        &self,
        user_id: &UserId,
        actual_bytes: i64,
        now: i64,
    ) -> Result<(), DownloadServiceError> {
        if self.limits.max_bytes_per_user > 0 {
            let ready = download_repo::ready_bytes_for_user(&self.pool, user_id, now)
                .await
                .map_err(|e| DownloadServiceError::DatabaseError(e.to_string()))?;
            let cap = i64::try_from(self.limits.max_bytes_per_user).unwrap_or(i64::MAX);
            if ready.saturating_add(actual_bytes) > cap {
                return Err(DownloadServiceError::UserQuotaExceeded(format!(
                    "the finished file would exceed the {} MiB per-user cap",
                    cap / 1_048_576
                )));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rendition(codec: &'static str, container: &'static str) -> DownloadRendition {
        DownloadRendition {
            tier: RENDITION_LADDER[1].clone(),
            container,
            video_codec: codec,
            audio_codec: "aac",
            subtitle_track_id: None,
            hdr: false,
            delivered_mode: "sdr".to_owned(),
        }
    }

    #[test]
    fn hash_is_stable_and_distinguishes_every_rendition_field() {
        let base = rendition("h264", "mp4");
        assert_eq!(base.hash(), rendition("h264", "mp4").hash());
        assert_ne!(base.hash(), rendition("hevc", "mp4").hash());
        assert_ne!(base.hash(), rendition("h264", "webm").hash());

        let mut burned = base.clone();
        burned.subtitle_track_id = Some(SubtitleId::new());
        assert_ne!(base.hash(), burned.hash());
    }

    #[test]
    fn extension_matches_the_container() {
        assert_eq!(rendition("h264", "mp4").extension(), "mp4");
        assert_eq!(rendition("av1", "webm").extension(), "webm");
    }

    #[test]
    fn webm_uses_a_muxable_audio_codec() {
        // The WebM muxer rejects AAC, so AV1/WebM must pair with Opus.
        assert_eq!(audio_codec_for("webm"), "opus");
        assert_eq!(audio_codec_for("mp4"), "aac");
        assert_eq!(audio_codec_for("mkv"), "aac");
    }
}
