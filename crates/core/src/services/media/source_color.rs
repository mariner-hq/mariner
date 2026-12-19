//! Adapter from the persisted technical-info row to the media layer's
//! [`SourceColor`] descriptor, kept in one place so every output path uses the
//! same HDR/bit-depth derivation.

use mariner_db::models::technical_info::MediaTechnicalInfo;
use mariner_media::color::SourceColor;

/// Build a source color descriptor from an optional probe row.
pub(crate) fn from_tech_info(tech: Option<&MediaTechnicalInfo>) -> SourceColor {
    match tech {
        Some(info) => SourceColor {
            color_transfer: info.color_transfer.clone(),
            color_primaries: info.color_primaries.clone(),
            color_space: info.color_space.clone(),
            color_range: info.color_range.clone(),
            video_pix_fmt: info.video_pix_fmt.clone(),
            dolby_vision_profile: info.dolby_vision_profile,
        },
        None => SourceColor::default(),
    }
}
