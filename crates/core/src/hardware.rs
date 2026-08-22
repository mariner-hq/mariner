//! Unified hardware-acceleration resolution.
//!
//! Turns the `[hardware]` config (a mechanism like `nvenc`/`vaapi` plus a
//! device index) into the concrete ffmpeg encoder and flags used for
//! encoding (HLS ladder, transcode) and the decode path used by trickplay.
//! One selector — `[hardware] accel` — drives every accelerated operation so
//! a single admin toggle plus a mechanism selector controls the whole server.
//!
//! The [`probe_h264_encoder`] function is the init-level availability check:
//! it actually encodes one frame (`testsrc → null`) through the selected
//! mechanism, catching GPU/driver/ffmpeg-build mismatches (`CreateInputBuffer
//! failed: invalid param`) that a compile-in `-encoders` grep cannot. The
//! fallback is fail-closed: a probe failure degrades to software with a
//! clear reason instead of a silent per-session downgrade.

/// The acceleration mechanism selected in `[hardware] accel`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mechanism {
    /// Software (no acceleration).
    None,
    /// NVIDIA CUDA / NVENC.
    Nvenc,
    /// Intel/AMD VAAPI.
    Vaapi,
    /// Intel Quick Sync.
    Qsv,
    /// macOS VideoToolbox.
    VideoToolbox,
    /// Vulkan (decode only today — no encoder counterpart).
    Vulkan,
}

impl Mechanism {
    /// Parse a config string, returning `None` for unknown values. This is
    /// the single source of truth for the accepted mechanism names — config
    /// validation (`config::valid_accel`) and [`Self::parse`] both build on
    /// it, and `HwAccel::from_config` in `trickplay` mirrors the same set.
    pub fn from_config(value: &str) -> Option<Mechanism> {
        match value.to_lowercase().as_str() {
            "none" | "" => Some(Mechanism::None),
            "nvenc" | "nvidia" | "cuda" => Some(Mechanism::Nvenc),
            "vaapi" => Some(Mechanism::Vaapi),
            "qsv" => Some(Mechanism::Qsv),
            "videotoolbox" => Some(Mechanism::VideoToolbox),
            "vulkan" => Some(Mechanism::Vulkan),
            _ => None,
        }
    }

    /// Parse a config string, degrading unknown values to [`Mechanism::None`].
    pub fn parse(value: &str) -> Mechanism {
        Self::from_config(value).unwrap_or(Mechanism::None)
    }

    /// Whether any hardware acceleration is selected.
    pub fn is_active(self) -> bool {
        !matches!(self, Mechanism::None)
    }

    /// A short label for logs / the admin UI.
    pub fn label(self) -> &'static str {
        match self {
            Mechanism::None => "none",
            Mechanism::Nvenc => "nvenc",
            Mechanism::Vaapi => "vaapi",
            Mechanism::Qsv => "qsv",
            Mechanism::VideoToolbox => "videotoolbox",
            Mechanism::Vulkan => "vulkan",
        }
    }
}

/// A resolved H.264 encoder for the HLS ladder / on-demand transcode.
///
/// The HLS ladder is fixed H.264, so the software path is `libx264` and each
/// hardware mechanism maps to its `h264_*` encoder. [`flags`](Self::flags)
/// carries the per-mechanism device arguments (e.g. `-gpu 0` for NVENC or
/// `-vaapi_device /dev/dri/renderD0` for VAAPI).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct H264Encoder {
    /// The ffmpeg encoder name (`libx264`, `h264_nvenc`, …).
    pub name: &'static str,
    /// Extra per-video ffmpeg flags for this mechanism (device selection).
    pub flags: Vec<String>,
}

impl H264Encoder {
    /// The pure-software encoder.
    pub fn software() -> H264Encoder {
        H264Encoder {
            name: "libx264",
            flags: Vec::new(),
        }
    }

    /// Whether this uses a hardware encoder (not software).
    pub fn is_hardware(&self) -> bool {
        self.name != "libx264"
    }
}

/// Resolve the H.264 encoder for the given `[hardware]` config.
///
/// The master `enabled` switch gates everything: when disabled (or the
/// mechanism has no H.264 encoder, e.g. Vulkan), the result is software.
pub fn h264_encoder(cfg: &crate::config::HardwareConfig) -> H264Encoder {
    if !cfg.enabled {
        return H264Encoder::software();
    }
    match Mechanism::parse(&cfg.accel) {
        Mechanism::None => H264Encoder::software(),
        Mechanism::Nvenc => H264Encoder {
            name: "h264_nvenc",
            flags: vec!["-gpu".into(), cfg.device.to_string()],
        },
        Mechanism::Vaapi => H264Encoder {
            name: "h264_vaapi",
            flags: vec![
                "-vaapi_device".into(),
                format!("/dev/dri/renderD{}", cfg.device),
            ],
        },
        Mechanism::Qsv => H264Encoder {
            name: "h264_qsv",
            flags: Vec::new(),
        },
        Mechanism::VideoToolbox => H264Encoder {
            name: "h264_videotoolbox",
            flags: Vec::new(),
        },
        // No encode path in ffmpeg for Vulkan — degrade to software.
        Mechanism::Vulkan => H264Encoder::software(),
    }
}

/// Probe that the encoder can initialize on this machine by encoding one
/// frame to null. Returns `Ok(())` when the probe succeeds, or a human
/// reason when the mechanism is compiled in but not usable (GPU/driver
/// mismatch). When `H264Encoder` is software there is nothing to probe.
///
/// This is the init-level check that a `-encoders` grep cannot provide —
/// it catches `h264_nvenc` listing in `-encoders` but failing
/// `CreateInputBuffer` at session start.
///
/// The probe frame size matters: NVENC rejects frames below its minimum
/// supported dimension (≥ 145×45 across generations; most drivers report
/// 145×45), so a tiny `testsrc` like `128x128` fails a *healthy* GPU and
/// wrongly disables hardware. Use a size representative of a real encode
/// (here 320×180) that every mechanism accepts.
pub async fn probe_h264_encoder(encoder: &H264Encoder, probe: bool) -> Result<(), String> {
    if !probe || !encoder.is_hardware() {
        return Ok(());
    }
    let mut cmd = tokio::process::Command::new("ffmpeg");
    cmd.arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .arg("-f")
        .arg("lavfi")
        .arg("-i")
        .arg("testsrc=duration=0.2:size=320x180:rate=30")
        .arg("-frames:v")
        .arg("1")
        .arg("-c:v")
        .arg(encoder.name)
        // Mirror a real HLS encode's NVENC-relevant options (bitrate + GOP +
        // forced 8-bit 4:2:0) so the probe gates on the same config the
        // runtime uses, not a bare minimal invocation that could pass while
        // the real session fails.
        .arg("-pix_fmt")
        .arg("yuv420p")
        .arg("-b:v")
        .arg("4500k")
        .arg("-g")
        .arg("48")
        .args(&encoder.flags)
        .arg("-f")
        .arg("null")
        .arg("-");
    let output = match tokio::time::timeout(std::time::Duration::from_secs(8), cmd.output()).await {
        Ok(Ok(out)) => out,
        Ok(Err(e)) => {
            return Err(format!("failed to spawn ffmpeg probe: {e}"));
        }
        Err(_) => {
            return Err("ffmpeg probe timed out".to_string());
        }
    };
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(format!(
            "{} failed to initialize: {}",
            encoder.name,
            stderr.trim()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::HardwareConfig;

    fn cfg(accel: &str, device: u32, enabled: bool) -> HardwareConfig {
        HardwareConfig {
            enabled,
            accel: accel.into(),
            device,
            probe: true,
        }
    }

    #[test]
    fn mechanism_parse_accepts_known_and_degrades_unknown() {
        assert_eq!(Mechanism::parse("nvenc"), Mechanism::Nvenc);
        assert_eq!(Mechanism::parse("NVENC"), Mechanism::Nvenc);
        assert_eq!(Mechanism::parse("nvidia"), Mechanism::Nvenc);
        assert_eq!(Mechanism::parse("cuda"), Mechanism::Nvenc);
        assert_eq!(Mechanism::parse("vaapi"), Mechanism::Vaapi);
        assert_eq!(Mechanism::parse("qsv"), Mechanism::Qsv);
        assert_eq!(Mechanism::parse("videotoolbox"), Mechanism::VideoToolbox);
        assert_eq!(Mechanism::parse(""), Mechanism::None);
        assert_eq!(Mechanism::parse("garbage"), Mechanism::None);
    }

    #[test]
    fn from_config_rejects_unknown_names() {
        assert_eq!(Mechanism::from_config("nvenc"), Some(Mechanism::Nvenc));
        assert_eq!(Mechanism::from_config(""), Some(Mechanism::None));
        assert_eq!(Mechanism::from_config("garbage"), None);
        // The names config validation accepts must stay in sync with what
        // `h264_encoder` understands — both go through `from_config`.
        for name in [
            "none",
            "nvenc",
            "nvidia",
            "cuda",
            "vaapi",
            "qsv",
            "videotoolbox",
            "vulkan",
        ] {
            assert!(
                Mechanism::from_config(name).is_some(),
                "{name} must be a valid mechanism name"
            );
        }
    }

    #[test]
    fn disabled_force_software() {
        assert_eq!(
            h264_encoder(&cfg("nvenc", 0, false)),
            H264Encoder::software()
        );
    }

    #[test]
    fn none_and_vulkan_degrade_to_software() {
        assert_eq!(h264_encoder(&cfg("none", 0, true)), H264Encoder::software());
        assert_eq!(
            h264_encoder(&cfg("vulkan", 0, true)),
            H264Encoder::software()
        );
    }

    #[test]
    fn nvenc_maps_to_h264_nvenc_with_gpu_flag() {
        let enc = h264_encoder(&cfg("nvenc", 3, true));
        assert_eq!(enc.name, "h264_nvenc");
        assert_eq!(enc.flags, vec!["-gpu".to_string(), "3".to_string()]);
        assert!(enc.is_hardware());
    }

    #[test]
    fn vaapi_maps_to_h264_vaapi_with_device_path() {
        let enc = h264_encoder(&cfg("vaapi", 1, true));
        assert_eq!(enc.name, "h264_vaapi");
        assert_eq!(
            enc.flags,
            vec!["-vaapi_device".to_string(), "/dev/dri/renderD1".to_string()]
        );
    }

    #[test]
    fn qsv_and_videotoolbox_map_without_flags() {
        assert_eq!(h264_encoder(&cfg("qsv", 0, true)).name, "h264_qsv");
        assert!(h264_encoder(&cfg("qsv", 0, true)).flags.is_empty());
        assert_eq!(
            h264_encoder(&cfg("videotoolbox", 0, true)).name,
            "h264_videotoolbox"
        );
    }

    #[tokio::test]
    async fn probe_skips_software_and_when_disabled() {
        assert_eq!(
            probe_h264_encoder(&H264Encoder::software(), true).await,
            Ok(())
        );
        assert_eq!(
            probe_h264_encoder(&h264_encoder(&cfg("nvenc", 0, true)), false).await,
            Ok(())
        );
    }
}
