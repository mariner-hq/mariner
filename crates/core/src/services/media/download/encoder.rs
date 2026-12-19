//! Hardware encoders for prepared copies, resolved once at boot like the HLS
//! ladder. This set only holds encoders we intend to try; the software fallback
//! lives at the call site (`run_job`).

use crate::{Mechanism, OutputCodec};
use mariner_media::hardware::LadderEncoder;

/// Hardware encoders available to prepared copies, one per output codec.
#[derive(Debug, Clone, Default)]
pub struct DownloadEncoders {
    h264: Option<LadderEncoder>,
    hevc: Option<LadderEncoder>,
    av1: Option<LadderEncoder>,
}

impl DownloadEncoders {
    /// A codec the mechanism cannot encode stays `None` and falls back to its
    /// software encoder at run time.
    pub fn resolve(mechanism: Option<Mechanism>, device: u32) -> Self {
        let Some(mechanism) = mechanism.filter(|mechanism| mechanism.is_active()) else {
            return Self::default();
        };
        let resolve =
            |codec| mariner_media::hardware::ladder_encoder_for_mechanism(mechanism, device, codec);
        Self {
            h264: resolve(OutputCodec::H264),
            hevc: resolve(OutputCodec::Hevc),
            av1: resolve(OutputCodec::Av1),
        }
    }

    /// Drop encoders whose real encode fails the startup probe, so a missing AV1
    /// encode or a broken driver can't fail a download after it was queued. A
    /// no-op unless `[hardware] probe` is enabled, matching HLS.
    pub async fn verify(&mut self, probe: bool) {
        // Sequential on purpose: the probes share one GPU, and a device can reject
        // concurrent sessions, dropping a codec that works fine alone. Each probe
        // is a single frame, so the cost is small.
        for (codec, slot) in [
            ("h264", &mut self.h264),
            ("hevc", &mut self.hevc),
            ("av1", &mut self.av1),
        ] {
            let Some(encoder) = slot.as_ref() else {
                continue;
            };
            if let Err(reason) = mariner_media::hardware::probe_ladder_encoder(encoder, probe).await
            {
                tracing::warn!(
                    codec,
                    encoder = encoder.name,
                    error = %reason,
                    "download hardware encoder unavailable; using software"
                );
                *slot = None;
                continue;
            }
            if encoder.ten_bit_capable()
                && let Err(reason) =
                    mariner_media::hardware::probe_ladder_encoder_10bit(encoder, probe).await
            {
                tracing::warn!(
                    codec,
                    encoder = encoder.name,
                    error = %reason,
                    "download hardware encoder lacks 10-bit support; HDR copies use software"
                );
                *slot = Some(encoder.clone().with_10bit(false));
            }
        }
    }

    /// The hardware encoder for an output codec, when resolved.
    pub fn get(&self, codec: &str) -> Option<&LadderEncoder> {
        match codec {
            "h264" => self.h264.as_ref(),
            "hevc" => self.hevc.as_ref(),
            "av1" => self.av1.as_ref(),
            _ => None,
        }
    }

    /// Output codecs with a hardware encoder (for logging and the options API).
    pub fn hardware_codecs(&self) -> Vec<&'static str> {
        [
            ("h264", self.h264.is_some()),
            ("hevc", self.hevc.is_some()),
            ("av1", self.av1.is_some()),
        ]
        .into_iter()
        .filter_map(|(codec, available)| available.then_some(codec))
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn software_only_resolves_no_hardware() {
        let encoders = DownloadEncoders::resolve(None, 0);
        assert!(encoders.hardware_codecs().is_empty());
        assert!(encoders.get("h264").is_none());
    }

    #[test]
    fn vaapi_resolves_the_codec_matrix() {
        let encoders = DownloadEncoders::resolve(Some(Mechanism::Vaapi), 0);
        let h264 = encoders.get("h264").expect("h264_vaapi");
        assert_eq!(h264.name, "h264_vaapi");
        assert!(h264.input_flags.iter().any(|flag| flag == "-vaapi_device"));
        assert_eq!(h264.filter_suffix(), ",format=nv12,hwupload");
        assert!(encoders.get("hevc").is_some());
        assert!(encoders.get("av1").is_some());
    }

    #[test]
    fn mechanisms_without_av1_leave_that_codec_software() {
        let encoders = DownloadEncoders::resolve(Some(Mechanism::Qsv), 0);
        assert!(encoders.get("h264").is_some());
        assert!(encoders.get("av1").is_none());
    }
}
