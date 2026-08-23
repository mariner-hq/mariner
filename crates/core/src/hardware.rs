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
//!
//! VAAPI device resolution: the `[hardware] device` index does **not** name
//! the DRM node suffix directly. Real machines expose `/dev/dri/renderD128`,
//! `renderD129`, … (or higher), so a raw `renderD{device}` never matches.
//! [`vaapi_device`] instead resolves the index against the set of detected
//! render nodes ([`detected_render_nodes`]), falling back to
//! `/dev/dri/renderD{index}` when nothing is detected (e.g. a host that
//! presents `renderD0`). Both the encode path ([`h264_encoder`]) and the
//! trickplay decode path (`HwAccel` in [`crate::trickplay`]) build their
//! `-vaapi_device` argument through this one resolver, so the fix lands once.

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
    /// Video4Linux2 memory-to-memory (Raspberry Pi, ARM SoCs, embedded).
    V4L2M2M,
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
            "v4l2m2m" => Some(Mechanism::V4L2M2M),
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
            Mechanism::V4L2M2M => "v4l2m2m",
        }
    }
}

/// A resolved H.264 encoder for the HLS ladder / on-demand transcode.
///
/// The HLS ladder is fixed H.264, so the software path is `libx264` and each
/// hardware mechanism maps to its `h264_*` encoder. [`flags`](Self::flags)
/// carries the per-mechanism device arguments (e.g. `-gpu 0` for NVENC or
/// The ffmpeg encoder name (`libx264`, `h264_vaapi`, …).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum H264EncoderMechanism {
    /// Software — no acceleration.
    Software,
    /// NVIDIA CUDA / NVENC.
    Nvenc,
    /// Intel/AMD VAAPI.
    Vaapi,
    /// Intel Quick Sync.
    Qsv,
    /// macOS VideoToolbox.
    VideoToolbox,
    /// V4L2 memory-to-memory (Raspberry Pi / ARM embedded).
    V4L2M2M,
}

/// A resolved H.264 encoder for the HLS ladder. The encoder's behaviour —
/// which ffmpeg encoder name, which device flags, whether the filter graph
/// must upload CPU frames into hardware surfaces, and whether a `-pix_fmt`
/// output override is allowed — is driven by the [`H264EncoderMechanism`] via
/// `match`, so every consumer (probe, HLS chain, trickplay) derives the same
/// command shape from one decision point instead of scattering `if name ==`
/// checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct H264Encoder {
    /// The mechanism this encoder was resolved from. Drives every behaviour
    /// decision (`match`, never `name` string comparisons).
    pub mechanism: H264EncoderMechanism,
    /// The ffmpeg encoder name (e.g. `libx264`, `h264_vaapi`).
    pub name: &'static str,
    /// Extra per-video ffmpeg flags for this mechanism (device selection)
    /// applied in the encoder/output section.
    pub flags: Vec<String>,
    /// Flags that must appear BEFORE `-i` (ffmpeg global/device init).
    /// VAAPI needs `-vaapi_device <path>` up front so `hwupload` in the
    /// filter graph has a device to upload into; NVENC's `-gpu` is a
    /// per-encoder option and belongs in [`flags`](Self::flags).
    pub input_flags: Vec<String>,
}

impl H264Encoder {
    /// The pure-software encoder.
    pub fn software() -> H264Encoder {
        H264Encoder {
            mechanism: H264EncoderMechanism::Software,
            name: "libx264",
            flags: Vec::new(),
            input_flags: Vec::new(),
        }
    }

    /// Whether the encoder consumes VAAPI hardware surfaces that must be
    /// uploaded from CPU frames. VAAPI's `h264_vaapi` encoder lists
    /// `Supported pixel formats: vaapi` — it accepts only hardware surfaces —
    /// so the ladder's CPU-side frames go through `format=nv12,hwupload` and
    /// a `-pix_fmt` output override is forbidden (it would fight the graph).
    fn is_hardware_surface_encoder(&self) -> bool {
        matches!(self.mechanism, H264EncoderMechanism::Vaapi)
    }

    /// The filter-graph suffix needed to feed this mechanism, appended after
    /// the scale/format chain, or empty when CPU frames feed the encoder
    /// directly.
    pub fn filter_suffix(&self) -> &'static str {
        if self.is_hardware_surface_encoder() {
            ",format=nv12,hwupload"
        } else {
            ""
        }
    }

    /// Whether a `-pix_fmt yuv420p` output override may be applied. Forbidden
    /// for surface-fed encoders (VAAPI) where the graph owns the format.
    pub fn allows_pixel_format_override(&self) -> bool {
        !self.is_hardware_surface_encoder()
    }

    /// Whether this uses a hardware encoder (not software).
    pub fn is_hardware(&self) -> bool {
        !matches!(self.mechanism, H264EncoderMechanism::Software)
    }
}

/// Build the H.264 encoder for a mechanism + device index.
///
/// VAAPI resolves its `-vaapi_device` argument through [`vaapi_device`], so
/// the stored index maps to the real detected render node rather than the
/// DRM suffix directly. The device flag is emitted as an [`input_flags`]
/// entry (it must precede `-i`); NVENC's `-gpu` stays in [`flags`]
/// (H264Encoder::flags). Mechanisms with no H.264 encoder (Vulkan; `none`)
/// degrade to software.
fn encoder_for_mechanism(mechanism: Mechanism, device: u32) -> H264Encoder {
    match mechanism {
        Mechanism::None | Mechanism::Vulkan => H264Encoder::software(),
        Mechanism::Nvenc => H264Encoder {
            mechanism: H264EncoderMechanism::Nvenc,
            name: "h264_nvenc",
            flags: vec!["-gpu".into(), device.to_string()],
            input_flags: Vec::new(),
        },
        Mechanism::Vaapi => H264Encoder {
            mechanism: H264EncoderMechanism::Vaapi,
            name: "h264_vaapi",
            flags: Vec::new(),
            input_flags: vec!["-vaapi_device".into(), vaapi_device(device)],
        },
        Mechanism::Qsv => H264Encoder {
            mechanism: H264EncoderMechanism::Qsv,
            name: "h264_qsv",
            flags: Vec::new(),
            input_flags: Vec::new(),
        },
        Mechanism::VideoToolbox => H264Encoder {
            mechanism: H264EncoderMechanism::VideoToolbox,
            name: "h264_videotoolbox",
            flags: Vec::new(),
            input_flags: Vec::new(),
        },
        Mechanism::V4L2M2M => H264Encoder {
            mechanism: H264EncoderMechanism::V4L2M2M,
            name: "h264_v4l2m2m",
            flags: Vec::new(),
            input_flags: Vec::new(),
        },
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
    encoder_for_mechanism(Mechanism::parse(&cfg.accel), cfg.device)
}

/// Candidate mechanisms Mariner auto-selects as the default when the user
/// left `[hardware] accel` at its `none` default but hardware is enabled.
/// Probe order: VAAPI first (AMD/Intel iGPU on Linux), then NVENC. The user
/// can always pin one explicitly via `[hardware] accel` to override.
pub const AUTO_DETECT_CANDIDATES: [Mechanism; 4] = [
    Mechanism::Vaapi,
    Mechanism::Nvenc,
    Mechanism::Qsv,
    Mechanism::V4L2M2M,
];

/// The H.264 encoder for a specific mechanism + device index (used to probe
/// auto-detect candidates). Falls back to software for `none`.
pub fn h264_encoder_for(mechanism: Mechanism, device: u32) -> H264Encoder {
    encoder_for_mechanism(mechanism, device)
}

/// The VAAPI device path for a configured device index.
///
/// The index selects among the **sorted** set of detected `/dev/dri/renderD*`
/// nodes ([`detected_render_nodes`]) — real systems expose `renderD128`,
/// `renderD129`, … so `device: 0` names the first detected node, not a literal
/// `renderD0`. When no render node is detected (bare-metal host presenting
/// `renderD0`, or no DRM at all) it falls back to `/dev/dri/renderD{index}`
/// to preserve historical behaviour; a missing device still surfaces via the
/// startup probe, which fail-closes to software.
pub fn vaapi_device(device: u32) -> String {
    let nodes = detected_render_nodes();
    resolve_vaapi_node(&nodes, device)
}

/// Pure index→node resolution shared by [`vaapi_device`].
fn resolve_vaapi_node(nodes: &[std::path::PathBuf], device: u32) -> String {
    if nodes.is_empty() {
        return format!("/dev/dri/renderD{device}");
    }
    let idx = (device as usize).min(nodes.len() - 1);
    nodes[idx].to_string_lossy().to_string()
}

/// Detect the VAAPI render nodes on this machine by scanning `/dev/dri` for
/// entries named `renderD<n>`, sorted by their numeric suffix
/// (`renderD128` before `renderD129`).
///
/// Returns an empty vec when `/dev/dri` is absent or unreadable (non-Linux
/// host, or a container without the device passed through). The caller falls
/// back to software in that case.
pub fn detected_render_nodes() -> Vec<std::path::PathBuf> {
    scan_render_nodes(std::path::Path::new("/dev/dri"))
}

/// A stable fingerprint of the locally-visible GPU devices: the sorted VAAPI
/// render nodes (e.g. `/dev/dri/renderD128`) plus whether any NVIDIA device is
/// present. The trickplay circuit-breaker records one at degrade time and
/// re-checks it to detect a device hot-plug / substitution while the pipeline
/// is degraded — if the set changed, the breaker re-arms and re-probes instead
/// of staying stuck on software.
///
/// The underlying scan is a handful of cheap filesystem reads (`read_dir` +
/// existence checks), but it runs on the async executor when called from an
/// async context, so it is dispatched via `spawn_blocking` (ADR-016: no
/// blocking `std::fs` on the tokio worker). Returns a stable `String` (sorted,
/// deduped) so callers can compare by equality.
pub async fn device_fingerprint() -> String {
    tokio::task::spawn_blocking(device_fingerprint_sync)
        .await
        .unwrap_or_else(|_| "unknown".to_owned())
}

/// The synchronous fingerprint computation — kept pure/`fn` so tests and
/// `spawn_blocking` can call it without an async harness.
pub fn device_fingerprint_sync() -> String {
    let mut parts: Vec<String> = detected_render_nodes()
        .iter()
        .map(|p| format!("dri:{}", p.display()))
        .collect();
    // NVIDIA: the driver exposes /dev/nvidiactl (control) and /dev/nvidia{N}
    // per card. Their presence (or absence) is part of the device set.
    parts.push(if std::path::Path::new("/dev/nvidiactl").exists() {
        "nvidia:yes".to_owned()
    } else {
        "nvidia:no".to_owned()
    });
    parts.sort();
    parts.dedup();
    parts.join(",")
}

/// Pure directory scan shared by [`detected_render_nodes`] (and tests).
fn scan_render_nodes(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut nodes: Vec<std::path::PathBuf> = Vec::new();
    match std::fs::read_dir(dir) {
        Ok(entries) => {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if let Some(idx) = name.strip_prefix("renderD") {
                    if idx.chars().all(|c| c.is_ascii_digit()) {
                        nodes.push(entry.path());
                    }
                }
            }
        }
        Err(_) => return Vec::new(),
    }
    nodes.sort_by_key(|p| {
        let s = p
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        s.strip_prefix("renderD")
            .and_then(|i| i.parse::<u32>().ok())
            .unwrap_or(u32::MAX)
    });
    nodes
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
        // Device-init flags (VAAPI's `-vaapi_device`) must precede `-i`.
        .args(&encoder.input_flags)
        .arg("-f")
        .arg("lavfi")
        .arg("-i")
        .arg("testsrc=duration=0.2:size=320x180:rate=30")
        .arg("-frames:v")
        .arg("1");
    // Surface-fed encoders (VAAPI) need the CPU frame uploaded into the
    // device and must NOT also get a `-pix_fmt` override (it would fight the
    // graph's format). Both facts derive from the mechanism in one place.
    if let Some(graph) = probe_upload_graph(encoder) {
        cmd.arg("-vf").arg(graph);
    } else {
        cmd.arg("-pix_fmt").arg("yuv420p");
    }
    cmd.arg("-c:v")
        .arg(encoder.name)
        // Mirror a real HLS encode's NVENC-relevant options (bitrate + GOP +
        // forced 8-bit 4:2:0) so the probe gates on the same config the
        // runtime uses, not a bare minimal invocation that could pass while
        // the real session fails.
        .arg("-b:v")
        .arg("4500k")
        .arg("-g")
        .arg("48");
    cmd.args(&encoder.flags).arg("-f").arg("null").arg("-");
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

/// The `-vf` filter graph for the startup probe, or `None` when the encoder
/// takes CPU frames directly (then a `-pix_fmt yuv420p` override is applied).
/// `filter_suffix()` is comma-led because it appends to the HLS ladder's
/// scale/format chain; a standalone `-vf` needs its own base filter, else the
/// leading comma creates an empty filter (`No such filter: ''`).
fn probe_upload_graph(encoder: &H264Encoder) -> Option<String> {
    let suffix = encoder.filter_suffix();
    if suffix.is_empty() {
        None
    } else {
        Some(format!("scale=320:180,format=yuv420p{suffix}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::HardwareConfig;

    /// A fixture `/dev/dri`-style directory created for the duration of a
    /// test. Returns the path; unique per call so parallel tests don't
    /// collide.
    fn dri_fixture(files: &[&str]) -> std::path::PathBuf {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("mariner-dri-fixture-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for f in files {
            std::fs::write(dir.join(f), b"\x00\x00\x00\x00").unwrap();
        }
        dir
    }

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
    fn vaapi_maps_to_h264_vaapi_with_device_flag_input() {
        let enc = h264_encoder(&cfg("vaapi", 1, true));
        assert_eq!(enc.name, "h264_vaapi");
        // The path is resolved through `vaapi_device`; assert the wiring —
        // VAAPI's device flag must precede `-i` (input_flags), not ride the
        // per-output encoder flags.
        assert!(enc.flags.is_empty(), "no per-output flags for VAAPI");
        assert_eq!(
            enc.input_flags,
            vec!["-vaapi_device".to_string(), vaapi_device(1)]
        );
    }

    #[test]
    fn vaapi_filter_suffix_uploads_cpu_frames() {
        // h264_vaapi only accepts VAAPI hardware surfaces, so the ladder's
        // CPU-side frames must be uploaded; NVENC takes CPU frames directly.
        let va = h264_encoder(&cfg("vaapi", 0, true));
        assert_eq!(va.filter_suffix(), ",format=nv12,hwupload");
        assert!(
            !va.allows_pixel_format_override(),
            "VAAPI must skip -pix_fmt"
        );
        let nv = h264_encoder(&cfg("nvenc", 0, true));
        assert_eq!(nv.filter_suffix(), "");
        assert!(
            nv.allows_pixel_format_override(),
            "NVENC keeps the yuv420p override"
        );
        assert_eq!(H264Encoder::software().filter_suffix(), "");
    }

    #[test]
    fn probe_upload_graph_is_standalone_graph_for_surface_encoders() {
        // VAAPI's suffix is comma-led (it appends to the ladder); standalone it
        // must get a base filter, else `No such filter: ''`.
        let va = h264_encoder(&cfg("vaapi", 0, true));
        assert_eq!(
            probe_upload_graph(&va),
            Some("scale=320:180,format=yuv420p,format=nv12,hwupload".to_string())
        );
        // CPU-fed encoders skip the graph and use -pix_fmt instead.
        let nv = h264_encoder(&cfg("nvenc", 0, true));
        assert_eq!(probe_upload_graph(&nv), None);
        assert_eq!(probe_upload_graph(&H264Encoder::software()), None);
    }

    #[test]
    fn auto_detect_candidates_are_probed_in_preference_order() {
        // VAAPI (iGPU) then NVENC then QSV then V4L2 M2M when Mariner picks the
        // default; each must map to a real H.264 encoder.
        assert_eq!(
            AUTO_DETECT_CANDIDATES,
            [
                Mechanism::Vaapi,
                Mechanism::Nvenc,
                Mechanism::Qsv,
                Mechanism::V4L2M2M
            ]
        );
        for m in AUTO_DETECT_CANDIDATES {
            assert!(
                h264_encoder_for(m, 0).is_hardware(),
                "{m:?} maps to hardware"
            );
        }
    }

    #[test]
    fn vaapi_device_indexes_into_detected_render_nodes() {
        // `resolve_vaapi_node` indexes a caller-provided list as-is (the
        // scanner sorts first). device 0 -> first, 1 -> second, 2 -> third.
        // Clamped: device 9 still resolves to the last node.
        let nodes = vec![
            "/dev/dri/renderD128".into(),
            "/dev/dri/renderD129".into(),
            "/dev/dri/renderD130".into(),
        ];
        assert_eq!(resolve_vaapi_node(&nodes, 0), "/dev/dri/renderD128");
        assert_eq!(resolve_vaapi_node(&nodes, 1), "/dev/dri/renderD129");
        assert_eq!(resolve_vaapi_node(&nodes, 2), "/dev/dri/renderD130");
        assert_eq!(resolve_vaapi_node(&nodes, 9), "/dev/dri/renderD130");
    }

    #[test]
    fn vaapi_device_falls_back_to_render_suffix_without_nodes() {
        assert_eq!(resolve_vaapi_node(&[], 3), "/dev/dri/renderD3");
    }

    #[test]
    fn scan_render_nodes_sorts_by_numeric_suffix() {
        let dir = dri_fixture(&["renderD128", "renderD130", "renderD129"]);
        let nodes = scan_render_nodes(&dir);
        let nums: Vec<u32> = nodes
            .iter()
            .filter_map(|p| {
                let name = p.file_name()?.to_string_lossy();
                name.strip_prefix("renderD")?.parse().ok()
            })
            .collect();
        assert_eq!(nums, vec![128, 129, 130]);
    }

    #[test]
    fn scan_render_nodes_ignores_non_render_entries() {
        let dir = dri_fixture(&["controlD64", "card0", "renderD131", "renderDabc"]);
        let nodes = scan_render_nodes(&dir);
        assert_eq!(nodes.len(), 1);
        assert!(nodes[0].to_string_lossy().ends_with("renderD131"));
    }

    #[test]
    fn scan_render_nodes_empty_when_dir_missing() {
        let dir = std::env::temp_dir().join(format!("mariner-dri-missing-{}", std::process::id()));
        assert!(scan_render_nodes(&dir).is_empty());
    }

    #[test]
    fn device_fingerprint_is_stable_and_marks_nvidia_presence() {
        // The fingerprint is a sorted, deduped comma-joined string that always
        // carries an `nvidia:` component (and reports any /dev/dri render
        // node). It feeds the trickplay circuit-breaker's device-change check,
        // so it must be deterministic across two calls on an unchanged host.
        let a = device_fingerprint_sync();
        let b = device_fingerprint_sync();
        assert_eq!(a, b, "unchanged host yields the same fingerprint");
        assert!(
            a.starts_with("nvidia:") || a.contains(",nvidia:"),
            "fingerprint always marks nvidia presence: {a}"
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
