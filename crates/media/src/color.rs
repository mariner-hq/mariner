//! HDR / color-plan decisions shared by the ffmpeg command builders.
//!
//! The tone-mapping chain uses the CPU `zscale` (libzimg) + `tonemap` filters:
//! linearize, convert to BT.709 primaries, apply the tone-map curve, encode
//! BT.709 limited-range 8-bit SDR with dithering. HDR/10-bit passthrough keeps
//! the source transfer/primaries/range and encodes 10-bit.

use mariner_types::{is_hlg_transfer, is_pq_transfer};

/// An HDR transfer characteristic we can tone-map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HdrTransfer {
    Pq,
    Hlg,
}

impl HdrTransfer {
    /// Parse from ffprobe's `color_transfer`; `None` for SDR/unknown.
    pub fn from_transfer(transfer: Option<&str>) -> Option<Self> {
        if is_pq_transfer(transfer) {
            Some(Self::Pq)
        } else if is_hlg_transfer(transfer) {
            Some(Self::Hlg)
        } else {
            None
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Pq => "pq",
            Self::Hlg => "hlg",
        }
    }

    /// Output transfer characteristic name for ffmpeg's `-color_trc`.
    pub fn ffmpeg_transfer(self) -> &'static str {
        match self {
            Self::Pq => "smpte2084",
            Self::Hlg => "arib-std-b67",
        }
    }
}

/// Curated, hard-coded SDR tone-map filter chain. Input properties are read
/// from the decoded frames' metadata; output is BT.709 limited-range 8-bit
/// with error-diffusion dithering.
pub const TONEMAP_FILTER: &str = "zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv:dither=error_diffusion,format=yuv420p";

/// How one encoded output handles color.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColorPlan {
    /// Exact pre-HDR behaviour: force 8-bit 4:2:0, no tone-map, no added tags.
    LegacySdr,
    /// HDR source → SDR tone-mapped output (8-bit BT.709). The source color
    /// fields are pinned with `setparams` so the zscale chain works even when
    /// the file's color tags are missing or inconsistent.
    ToneMapToSdr {
        transfer: HdrTransfer,
        primaries: String,
        colorspace: String,
        range: String,
    },
    /// 10-bit passthrough: HDR (PQ/HLG) or high-bit-depth SDR, with explicit
    /// output color tags.
    TenBit {
        /// True when the source has an HDR transfer (PQ/HLG); false for 10-bit SDR.
        hdr: bool,
        transfer: Option<HdrTransfer>,
        primaries: String,
        colorspace: String,
        range: String,
    },
}

impl ColorPlan {
    /// The pre-HDR behaviour used when tone mapping is disabled or the input is
    /// ordinary 8-bit SDR and no HDR output was requested.
    pub fn legacy_sdr() -> Self {
        Self::LegacySdr
    }

    /// Whether this plan encodes a 10-bit output stream.
    pub fn is_ten_bit(&self) -> bool {
        matches!(self, Self::TenBit { .. })
    }

    /// Whether the CPU `zscale`/`tonemap` stage runs for this plan.
    pub fn tone_maps(&self) -> bool {
        matches!(self, Self::ToneMapToSdr { .. })
    }

    /// The filter chain appended before the split/scale stage for tone mapping.
    pub fn tone_map_filter(&self) -> Option<String> {
        match self {
            Self::ToneMapToSdr {
                transfer,
                primaries,
                colorspace,
                range,
            } => Some(format!(
                "setparams=color_primaries={primaries}:color_trc={}:colorspace={colorspace}:range={range},{TONEMAP_FILTER}",
                transfer.ffmpeg_transfer()
            )),
            _ => None,
        }
    }

    /// Output pixel format for CPU-frame encoders.
    pub fn output_pix_fmt(&self) -> &'static str {
        if self.is_ten_bit() {
            "yuv420p10le"
        } else {
            "yuv420p"
        }
    }

    /// Output color metadata tags `(flag, value)`; empty for legacy SDR (no new
    /// tags added to pre-HDR behaviour).
    pub fn color_tags(&self) -> Vec<(&'static str, String)> {
        match self {
            Self::LegacySdr => Vec::new(),
            Self::ToneMapToSdr { .. } => vec![
                ("-color_primaries", "bt709".to_owned()),
                ("-color_trc", "bt709".to_owned()),
                ("-colorspace", "bt709".to_owned()),
                ("-color_range", "tv".to_owned()),
            ],
            Self::TenBit {
                transfer,
                primaries,
                colorspace,
                range,
                ..
            } => vec![
                ("-color_primaries", primaries.clone()),
                (
                    "-color_trc",
                    transfer
                        .map(HdrTransfer::ffmpeg_transfer)
                        .unwrap_or("bt709")
                        .to_owned(),
                ),
                ("-colorspace", colorspace.clone()),
                ("-color_range", range.clone()),
            ],
        }
    }

    /// Client-facing delivered dynamic-range label.
    pub fn delivered_mode(&self) -> &'static str {
        match self {
            Self::LegacySdr => "sdr",
            Self::ToneMapToSdr { .. } => "sdr_tone_mapped",
            Self::TenBit {
                hdr: true,
                transfer: Some(HdrTransfer::Pq),
                ..
            } => "hdr10",
            Self::TenBit {
                hdr: true,
                transfer: Some(HdrTransfer::Hlg),
                ..
            } => "hlg",
            Self::TenBit { hdr: true, .. } => "hdr10",
            Self::TenBit { hdr: false, .. } => "sdr10",
        }
    }

    /// Recommended source color plan from probed metadata and output capability.
    /// The caller decides whether tone mapping/HDR output is enabled/requested.
    #[allow(clippy::too_many_arguments)]
    pub fn for_source(
        tone_map_enabled: bool,
        hdr_requested: bool,
        ten_bit_possible: bool,
        color_transfer: Option<&str>,
        color_primaries: Option<&str>,
        color_space: Option<&str>,
        color_range: Option<&str>,
        high_bit_depth: bool,
        dolby_vision_profile: Option<i64>,
    ) -> Self {
        if !tone_map_enabled {
            return Self::LegacySdr;
        }
        let transfer = HdrTransfer::from_transfer(color_transfer);
        let is_hdr = transfer.is_some() || dolby_vision_profile.is_some();
        if is_hdr {
            if hdr_requested && ten_bit_possible {
                return Self::TenBit {
                    hdr: true,
                    transfer: Some(transfer.unwrap_or(HdrTransfer::Pq)),
                    primaries: color_primaries
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or("bt2020")
                        .to_owned(),
                    colorspace: color_space
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or("bt2020nc")
                        .to_owned(),
                    range: color_range
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or("tv")
                        .to_owned(),
                };
            }
            return Self::ToneMapToSdr {
                transfer: transfer.unwrap_or(HdrTransfer::Pq),
                primaries: color_primaries
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("bt2020")
                    .to_owned(),
                colorspace: color_space
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("bt2020nc")
                    .to_owned(),
                range: color_range
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("tv")
                    .to_owned(),
            };
        }
        if high_bit_depth && hdr_requested && ten_bit_possible {
            return Self::TenBit {
                hdr: false,
                transfer: None,
                primaries: color_primaries
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("bt709")
                    .to_owned(),
                colorspace: color_space
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("bt709")
                    .to_owned(),
                range: color_range
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("tv")
                    .to_owned(),
            };
        }
        Self::LegacySdr
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_pq_and_hlg_transfers() {
        assert_eq!(
            HdrTransfer::from_transfer(Some("smpte2084")),
            Some(HdrTransfer::Pq)
        );
        assert_eq!(
            HdrTransfer::from_transfer(Some("arib-std-b67")),
            Some(HdrTransfer::Hlg)
        );
        assert_eq!(HdrTransfer::from_transfer(Some("bt709")), None);
        assert_eq!(HdrTransfer::from_transfer(None), None);
    }

    #[test]
    fn disabled_tone_mapping_keeps_legacy_behavior() {
        assert_eq!(
            ColorPlan::for_source(
                false,
                true,
                true,
                Some("smpte2084"),
                Some("bt2020"),
                Some("bt2020nc"),
                Some("tv"),
                true,
                None
            ),
            ColorPlan::LegacySdr
        );
    }

    #[test]
    fn hdr_source_tone_maps_by_default() {
        let plan = ColorPlan::for_source(
            true,
            false,
            true,
            Some("smpte2084"),
            Some("bt2020"),
            Some("bt2020nc"),
            Some("tv"),
            true,
            None,
        );
        assert!(matches!(
            plan,
            ColorPlan::ToneMapToSdr {
                transfer: HdrTransfer::Pq,
                ..
            }
        ));
        assert!(plan.tone_maps());
        assert_eq!(plan.output_pix_fmt(), "yuv420p");
        assert_eq!(plan.delivered_mode(), "sdr_tone_mapped");
    }

    #[test]
    fn hdr_source_passes_through_when_requested_and_possible() {
        let plan = ColorPlan::for_source(
            true,
            true,
            true,
            Some("arib-std-b67"),
            Some("bt2020"),
            Some("bt2020nc"),
            Some("tv"),
            true,
            None,
        );
        assert!(plan.is_ten_bit());
        assert_eq!(plan.delivered_mode(), "hlg");
        assert_eq!(plan.output_pix_fmt(), "yuv420p10le");
        let tags = plan.color_tags();
        assert!(tags.contains(&("-color_trc", "arib-std-b67".to_owned())));
    }

    #[test]
    fn hdr_source_falls_back_to_tone_map_without_10bit_capability() {
        let plan = ColorPlan::for_source(
            true,
            true,
            false,
            Some("smpte2084"),
            Some("bt2020"),
            None,
            None,
            true,
            None,
        );
        assert!(matches!(
            plan,
            ColorPlan::ToneMapToSdr {
                transfer: HdrTransfer::Pq,
                ..
            }
        ));
    }

    #[test]
    fn ten_bit_sdr_only_preserves_when_requested() {
        let default_plan = ColorPlan::for_source(
            true,
            false,
            true,
            Some("bt709"),
            Some("bt709"),
            Some("bt709"),
            Some("tv"),
            true,
            None,
        );
        assert_eq!(default_plan, ColorPlan::LegacySdr);
        let requested = ColorPlan::for_source(
            true,
            true,
            true,
            Some("bt709"),
            Some("bt709"),
            Some("bt709"),
            Some("tv"),
            true,
            None,
        );
        assert!(requested.is_ten_bit());
        assert_eq!(requested.delivered_mode(), "sdr10");
    }
}
