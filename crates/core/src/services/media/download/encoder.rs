//! Hardware encoders for prepared copies.
//!
//! Resolution mirrors the HLS ladder: the binary resolves one encoding
//! mechanism/device at boot, and every copy that can use it does. Software is
//! the fallback and lives at the call site (`run_job`) so this set only ever
//! contains encoders we intend to try.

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
    /// Resolve the mechanism's encoders for every output codec. `None` means
    /// software only; a codec the mechanism cannot encode stays `None` and
    /// falls back to its software encoder at run time.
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

    /// Drop encoders whose real encode fails the startup probe. This is what
    /// keeps a VCN-2's missing AV1 encode (or a broken VAAPI driver) from
    /// failing a user's download after it has already been queued. The probe
    /// is a no-op unless `[hardware] probe` is enabled, matching HLS.
    pub async fn verify(&mut self, probe: bool) {
        // Sequential on purpose: the probes share one GPU and a device can
        // reject concurrent encoder sessions, which would drop a codec that
        // works fine on its own. Each probe is a single frame, so the cost is
        // small; a broken codec still costs at most its own timeout.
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
