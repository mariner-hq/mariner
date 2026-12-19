//! Color-plan ffmpeg flags for the direct-transcode path (kept out of the
//! service module so the module stays within the code-size budget).

use super::{Mechanism, hardware_encoder_for};
use mariner_media::color::ColorPlan;

/// Append the explicit output color metadata flags for a non-legacy plan.
pub(super) fn push_color_tags(flags: &mut Vec<String>, color: &ColorPlan) {
    for (flag, value) in color.color_tags() {
        flags.push(flag.to_owned());
        flags.push(value);
    }
}

/// CPU-frame direct-transcode filter for a color plan (no hwupload suffix).
pub(super) fn software_color_filter(color: &ColorPlan) -> Option<String> {
    match color {
        ColorPlan::LegacySdr => None,
        ColorPlan::ToneMapToSdr { .. } => color.tone_map_filter(),
        ColorPlan::TenBit { .. } => Some("format=yuv420p10le".to_owned()),
    }
}

/// Direct hardware encoder flags including the per-plan CPU filter/hwupload.
pub(super) fn hardware_encoder_for_color(
    sw_encoder: &str,
    mechanism: Mechanism,
    device: u32,
    color: &ColorPlan,
) -> Option<(String, Vec<String>, Vec<String>)> {
    let (name, input_flags, mut flags) = hardware_encoder_for(sw_encoder, mechanism, device)?;
    // hardware_encoder_for already emits VAAPI's legacy upload `-vf`.
    if matches!(mechanism, Mechanism::Vaapi) {
        if flags.len() >= 2 && flags[0] == "-vf" {
            flags.clear();
        }
        let filter = match color {
            ColorPlan::LegacySdr => Some("format=nv12,hwupload".to_owned()),
            ColorPlan::ToneMapToSdr { .. } => color
                .tone_map_filter()
                .map(|filter| format!("{filter},format=nv12,hwupload")),
            ColorPlan::TenBit { .. } => Some("format=p010le,hwupload".to_owned()),
        };
        if let Some(filter) = filter {
            flags.push("-vf".into());
            flags.push(filter);
        }
    } else if (!matches!(mechanism, Mechanism::V4L2M2M) || !matches!(color, ColorPlan::LegacySdr))
        && let Some(filter) = software_color_filter(color)
    {
        flags.push("-vf".into());
        flags.push(filter);
    }
    Some((name, input_flags, flags))
}
