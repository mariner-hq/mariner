//! Unified hardware-acceleration resolution.
//!
//! Turns the `[hardware]` config (an encode selection and a decode selection,
//! each a mechanism like `nvenc`/`vaapi` plus a device index) into the
//! concrete ffmpeg encoder and flags used for encoding (HLS ladder,
//! transcode) and the decode path used by trickplay. The `[hardware]` block
//! owns every accelerated operation — there is no per-feature hwaccel config.
//!
//! Device selection is by **detected device**: [`detect_devices`] lists the
//! GPUs actually present (NVIDIA cards, VAAPI render nodes) with human names
//! and availability, and the admin UI writes the chosen device's id
//! (`"nvenc:0"`, `"vaapi:1"`, …) into config. [`parse_device_id`] resolves a
//! configured id back to mechanism + index, so the user never types an index.
//!
//! The [`probe_ladder_encoder`] function is the init-level availability check:
//! it actually encodes one frame (`testsrc → null`) through the selected
//! mechanism, catching GPU/driver/ffmpeg-build mismatches (`CreateInputBuffer
//! failed: invalid param`) that a compile-in `-encoders` grep cannot. The
//! fallback is fail-closed: a probe failure degrades to software with a
//! clear reason instead of a silent per-session downgrade.
//!
//! VAAPI device resolution: the device index does **not** name the DRM node
//! suffix directly. Real machines expose `/dev/dri/renderD128`,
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

/// The HLS ladder's output video codec (WI-7 / MAR-128).
///
/// H.264 is the always-available default; HEVC/AV1 are hardware-only (the
/// artifact's software HEVC/AV1 encoders are far too slow for a live
/// multi-variant ladder) and are verified with a per-codec probe before use —
/// a mechanism that can't encode the selected codec falls back to the H.264
/// ladder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputCodec {
    /// H.264 — the default and the universal fallback.
    H264,
    /// H.265 / HEVC.
    Hevc,
    /// AV1.
    Av1,
}

impl OutputCodec {
    /// The default output codec (H.264).
    pub const DEFAULT: OutputCodec = OutputCodec::H264;

    /// Parse a configured codec name (`h264`/`hevc`/`av1`, case-insensitive;
    /// `h265` accepted as an alias for `hevc`). `None` for unknown values —
    /// config validation uses this as its single source of truth.
    pub fn parse(value: &str) -> Option<OutputCodec> {
        match value.trim().to_lowercase().as_str() {
            "h264" | "avc" => Some(OutputCodec::H264),
            "hevc" | "h265" => Some(OutputCodec::Hevc),
            "av1" => Some(OutputCodec::Av1),
            _ => None,
        }
    }

    /// A short label for logs / the admin UI.
    pub fn label(self) -> &'static str {
        match self {
            OutputCodec::H264 => "h264",
            OutputCodec::Hevc => "hevc",
            OutputCodec::Av1 => "av1",
        }
    }
}

/// A resolved video encoder for the HLS ladder (codec × mechanism).
///
/// The ladder's output codec is configurable (WI-7), so the software path
/// depends on the codec (`libx264`/`libx265`/`libaom-av1`) and each hardware
/// mechanism maps to its `h264_*`/`hevc_*`/`av1_*` encoder. [`flags`](Self::flags)
/// carries the per-mechanism device arguments (e.g. `-gpu 0` for NVENC or
/// `-vaapi_device` for VAAPI).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LadderEncoderMechanism {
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

/// A resolved ladder encoder (WI-7: codec × mechanism). The encoder's
/// behaviour — which ffmpeg encoder name, which device flags, whether the
/// filter graph must upload CPU frames into hardware surfaces, and whether a
/// `-pix_fmt` output override is allowed — is driven by the
/// [`LadderEncoderMechanism`] via `match`, so every consumer (probe, HLS
/// chain, trickplay) derives the same command shape from one decision point
/// instead of scattering `if name ==` checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LadderEncoder {
    /// The output video codec this encoder produces (WI-7).
    pub codec: OutputCodec,
    /// The mechanism this encoder was resolved from. Drives every behaviour
    /// decision (`match`, never `name` string comparisons).
    pub mechanism: LadderEncoderMechanism,
    /// The ffmpeg encoder name (e.g. `libx264`, `hevc_vaapi`).
    pub name: &'static str,
    /// Extra per-video ffmpeg flags for this mechanism (device selection)
    /// applied in the encoder/output section.
    pub flags: Vec<String>,
    /// Flags that must appear BEFORE `-i` (ffmpeg global/device init).
    /// VAAPI needs `-vaapi_device <path>` up front so `hwupload` in the
    /// filter graph has a device to upload into; NVENC's `-gpu` is a
    /// per-encoder option and belongs in [`flags`](Self::flags).
    pub input_flags: Vec<String>,
    /// Whether the HLS pipeline also decodes the SOURCE on hardware:
    /// `decode_flags()` emits a `-hwaccel` arg before `-i` unless this is
    /// false. Disabled when the startup decode probe fails (a broken decoder
    /// must not cost every session a failed spawn + software retry) or for
    /// software encoding. The per-session software fallback in the HLS
    /// service still covers sporadic per-file decode failures.
    pub decode_hw: bool,
    /// Whether the ladder keeps frames on the GPU end-to-end (Fix F / WI-3):
    /// `-hwaccel_output_format vaapi` + `scale_vaapi` per tier, no download →
    /// CPU scale → `hwupload` round-trip. Only meaningful for VAAPI; the
    /// session-level fallback retries with the CPU chain if the GPU ladder
    /// fails at startup. Config `hls.full_gpu_ladder`.
    pub gpu_ladder: bool,
}

impl LadderEncoder {
    /// The pure-software H.264 encoder — the universal fallback for every
    /// codec (the plan's "H.264 ladder" is what a failed codec/mechanism
    /// degrades to; see the resolution policy in the binary crate).
    pub fn software() -> LadderEncoder {
        LadderEncoder {
            codec: OutputCodec::H264,
            mechanism: LadderEncoderMechanism::Software,
            name: "libx264",
            flags: Vec::new(),
            input_flags: Vec::new(),
            decode_hw: false,
            gpu_ladder: false,
        }
    }

    /// Whether the encoder consumes VAAPI hardware surfaces that must be
    /// uploaded from CPU frames. VAAPI's `h264_vaapi` encoder lists
    /// `Supported pixel formats: vaapi` — it accepts only hardware surfaces —
    /// so the ladder's CPU-side frames go through `format=nv12,hwupload` and
    /// a `-pix_fmt` output override is forbidden (it would fight the graph).
    fn is_hardware_surface_encoder(&self) -> bool {
        matches!(self.mechanism, LadderEncoderMechanism::Vaapi)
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
        !matches!(self.mechanism, LadderEncoderMechanism::Software)
    }

    /// Whether the HLS pipeline decodes the source on hardware — false for
    /// software encoders and when the startup decode probe failed.
    pub fn hw_decode_enabled(&self) -> bool {
        self.decode_hw && self.is_hardware()
    }

    /// Disable/enable hardware source decode for the HLS pipeline. Called
    /// from the binary when the startup decode probe fails (keep the hardware
    /// ENCODER, decode on CPU instead of failing sessions).
    pub fn with_hw_decode(mut self, on: bool) -> Self {
        self.decode_hw = on;
        self
    }

    /// Enable/disable the full-GPU ladder (Fix F / WI-3). Only takes effect
    /// for VAAPI — other mechanisms keep the CPU chain.
    pub fn with_gpu_ladder(mut self, on: bool) -> Self {
        self.gpu_ladder = on;
        self
    }

    /// Whether this ladder uses the full-GPU path (`-hwaccel_output_format
    /// vaapi` + `scale_vaapi`, no CPU round-trip). VAAPI only.
    pub fn uses_gpu_ladder(&self) -> bool {
        self.gpu_ladder && matches!(self.mechanism, LadderEncoderMechanism::Vaapi)
    }

    /// The CPU-chain variant of this encoder — the Fix F fallback: same
    /// mechanism and encoder, but frames are auto-downloaded after decode and
    /// scaled on CPU (the pre-Fix-F shape).
    pub fn without_gpu_ladder(&self) -> Self {
        let mut enc = self.clone();
        enc.gpu_ladder = false;
        enc
    }

    /// The ffmpeg `-hwaccel` args that decode the source on the same GPU that
    /// encodes the ladder, placed before `-i`. Empty for software or when
    /// [`Self::hw_decode_enabled`] is false. VAAPI's `-vaapi_device`
    /// (in `input_flags`) doubles as the decode device init; every other
    /// mechanism needs no decode-side device flag (mirrors trickplay's
    /// `HwAccel::extra_flags`).
    ///
    /// `-hwaccel_output_format` is deliberately omitted here: the CPU-chain
    /// ladder's filter graph (scale/pad/format) is CPU-side, so frames are
    /// auto-downloaded after decode — the same proven shape as trickplay's
    /// generation path. The full-GPU ladder (Fix F) adds it separately in the
    /// command builder via [`Self::uses_gpu_ladder`].
    pub fn decode_flags(&self) -> Vec<String> {
        let flag = match self.mechanism {
            LadderEncoderMechanism::Software => return Vec::new(),
            LadderEncoderMechanism::Nvenc => "cuda",
            LadderEncoderMechanism::Vaapi => "vaapi",
            LadderEncoderMechanism::Qsv => "qsv",
            LadderEncoderMechanism::VideoToolbox => "videotoolbox",
            LadderEncoderMechanism::V4L2M2M => "v4l2m2m",
        };
        if !self.decode_hw {
            return Vec::new();
        }
        vec!["-hwaccel".to_string(), flag.to_string()]
    }
}

/// Build the ladder encoder for a mechanism + device index + output codec
/// (WI-7: the codec×mechanism matrix).
///
/// VAAPI resolves its `-vaapi_device` argument through [`vaapi_device`], so
/// the stored index maps to the real detected render node rather than the
/// DRM suffix directly. The device flag is emitted as an [`input_flags`]
/// entry (it must precede `-i`); NVENC's `-gpu` stays in [`flags`]
/// (LadderEncoder::flags). `None` when the mechanism has no encoder for the
/// codec — e.g. `av1` on QSV/VideoToolbox/V4L2M2M or `hevc` on V4L2M2M — and
/// for `none`/Vulkan with a non-H.264 codec (software HEVC/AV1 is
/// deliberately not offered: too slow for a live ladder). The caller (the
/// binary's HLS resolution) falls back to the H.264 ladder in those cases.
fn encoder_for_mechanism(
    mechanism: Mechanism,
    device: u32,
    codec: OutputCodec,
) -> Option<LadderEncoder> {
    let mech = match mechanism {
        Mechanism::None | Mechanism::Vulkan => return None,
        Mechanism::Nvenc => LadderEncoderMechanism::Nvenc,
        Mechanism::Vaapi => LadderEncoderMechanism::Vaapi,
        Mechanism::Qsv => LadderEncoderMechanism::Qsv,
        Mechanism::VideoToolbox => LadderEncoderMechanism::VideoToolbox,
        Mechanism::V4L2M2M => LadderEncoderMechanism::V4L2M2M,
    };
    // Mechanism → codec support. The artifact's verified encoders: NVENC and
    // VAAPI carry h264/hevc/av1; QSV h264/hevc; VideoToolbox h264/hevc;
    // V4L2M2M h264 only (its HEVC/AV1 support varies by device and driver).
    let (name, flags, input_flags) = match (mechanism, codec) {
        (Mechanism::None | Mechanism::Vulkan, _) => return None,
        (Mechanism::Nvenc, OutputCodec::H264) => ("h264_nvenc", device_flag(device), Vec::new()),
        (Mechanism::Nvenc, OutputCodec::Hevc) => ("hevc_nvenc", device_flag(device), Vec::new()),
        (Mechanism::Nvenc, OutputCodec::Av1) => ("av1_nvenc", device_flag(device), Vec::new()),
        (Mechanism::Vaapi, OutputCodec::H264) => ("h264_vaapi", Vec::new(), vaapi_flag(device)),
        (Mechanism::Vaapi, OutputCodec::Hevc) => ("hevc_vaapi", Vec::new(), vaapi_flag(device)),
        (Mechanism::Vaapi, OutputCodec::Av1) => ("av1_vaapi", Vec::new(), vaapi_flag(device)),
        (Mechanism::Qsv, OutputCodec::H264) => ("h264_qsv", Vec::new(), Vec::new()),
        (Mechanism::Qsv, OutputCodec::Hevc) => ("hevc_qsv", Vec::new(), Vec::new()),
        (Mechanism::Qsv, OutputCodec::Av1) => return None,
        (Mechanism::VideoToolbox, OutputCodec::H264) => {
            ("h264_videotoolbox", Vec::new(), Vec::new())
        }
        (Mechanism::VideoToolbox, OutputCodec::Hevc) => {
            ("hevc_videotoolbox", Vec::new(), Vec::new())
        }
        (Mechanism::VideoToolbox, OutputCodec::Av1) => return None,
        (Mechanism::V4L2M2M, OutputCodec::H264) => ("h264_v4l2m2m", Vec::new(), Vec::new()),
        (Mechanism::V4L2M2M, OutputCodec::Hevc | OutputCodec::Av1) => return None,
    };
    Some(LadderEncoder {
        codec,
        mechanism: mech,
        name,
        flags,
        input_flags,
        decode_hw: true,
        gpu_ladder: false,
    })
}

/// NVENC's `-gpu <index>` flag (a per-encoder option — emitted in the output
/// section).
fn device_flag(device: u32) -> Vec<String> {
    vec!["-gpu".into(), device.to_string()]
}

/// VAAPI's `-vaapi_device <path>` flag (must precede `-i`, resolved through
/// [`vaapi_device`]).
fn vaapi_flag(device: u32) -> Vec<String> {
    vec!["-vaapi_device".into(), vaapi_device(device)]
}

/// The stable device id for a mechanism + device index — what the
/// `[hardware] encoding.device` / `decoding.device` fields store (e.g.
/// `"nvenc:0"`, `"vaapi:1"`). `"none"` means auto-detect / software.
pub fn device_id(mechanism: Mechanism, device: u32) -> String {
    format!("{}:{device}", mechanism.label())
}

/// Parse a configured device id (`"none"` or `"<mechanism>:<index>"`) into
/// the mechanism + device index. Returns `None` for `"none"`/empty
/// (auto-detect / software) and for malformed or unknown ids.
pub fn parse_device_id(id: &str) -> Option<(Mechanism, u32)> {
    let id = id.trim();
    if id.is_empty() || id.eq_ignore_ascii_case("none") {
        return None;
    }
    let (mech, index) = id.split_once(':')?;
    let mechanism = Mechanism::from_config(mech)?;
    if !mechanism.is_active() {
        return None;
    }
    Some((mechanism, index.parse::<u32>().ok()?))
}

/// Resolve the ladder encoder for one direction of the `[hardware]` config
/// and a target output codec (WI-7).
///
/// The direction's `enabled` switch gates everything: when disabled (or the
/// device id is `"none"`/auto-detect), H.264 resolves to software and any
/// other codec resolves to `None` (no hardware → non-H.264 output is
/// unavailable; the caller falls back to the H.264 ladder). Auto-detect
/// itself lives in `main` — it probes [`AUTO_DETECT_CANDIDATES`] and picks
/// the first that passes.
pub fn ladder_encoder_for(
    codec: OutputCodec,
    sel: &crate::config::HardwareAccelSelection,
) -> Option<LadderEncoder> {
    if !sel.enabled {
        return (codec == OutputCodec::H264).then(LadderEncoder::software);
    }
    match parse_device_id(&sel.device) {
        Some((mechanism, device)) => encoder_for_mechanism(mechanism, device, codec),
        None => (codec == OutputCodec::H264).then(LadderEncoder::software),
    }
}

/// The H.264 ladder encoder for the `[hardware]` config — the pre-WI-7
/// resolution, kept as the always-available default (H.264 is supported by
/// every mechanism).
pub fn h264_encoder(sel: &crate::config::HardwareAccelSelection) -> LadderEncoder {
    ladder_encoder_for(OutputCodec::H264, sel).unwrap_or_else(LadderEncoder::software)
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
pub fn h264_encoder_for(mechanism: Mechanism, device: u32) -> LadderEncoder {
    encoder_for_mechanism(mechanism, device, OutputCodec::H264)
        .unwrap_or_else(LadderEncoder::software)
}

/// The ladder encoder for a specific mechanism + device index + output codec
/// (WI-7) — for callers that already hold a resolved mechanism (e.g. the
/// binary after an auto-detect probe), mirroring [`ladder_encoder_for`], which
/// re-reads the config selection. `None` when the mechanism can't encode the
/// codec or has no encoder at all (`none`/Vulkan).
pub fn ladder_encoder_for_mechanism(
    mechanism: Mechanism,
    device: u32,
    codec: OutputCodec,
) -> Option<LadderEncoder> {
    encoder_for_mechanism(mechanism, device, codec)
}

/// One direction's startup plan: the mechanism + device to probe, or the
/// auto-detect request when the device id was left at `"none"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccelPlan {
    /// Whether the direction's `enabled` toggle is on. False = software.
    pub enabled: bool,
    pub mechanism: Mechanism,
    pub device: u32,
    /// Whether the caller should probe [`AUTO_DETECT_CANDIDATES`] instead of
    /// this exact mechanism (the device id was `"none"` and the direction is
    /// enabled).
    pub auto_detect: bool,
}

/// Resolve one `[hardware]` selection (encoding or decoding) into the plan
/// the startup probe runs. Disabled → software (`None` mechanism, no probe).
pub fn accel_plan(sel: &crate::config::HardwareAccelSelection) -> AccelPlan {
    if !sel.enabled {
        return AccelPlan {
            enabled: false,
            mechanism: Mechanism::None,
            device: 0,
            auto_detect: false,
        };
    }
    match parse_device_id(&sel.device) {
        Some((mechanism, device)) => AccelPlan {
            enabled: true,
            mechanism,
            device,
            auto_detect: false,
        },
        None => AccelPlan {
            enabled: true,
            mechanism: Mechanism::None,
            device: 0,
            auto_detect: true,
        },
    }
}

/// The mechanisms to validate for hardware decoding, plus the device index to
/// use, given the decode selection and the resolved encode side.
///
/// - explicit decode device → that mechanism only, with **its** device;
/// - auto (`"none"`) → inherit the resolved encode mechanism **and device**
///   when the encode probe passed (one GPU serves both directions); otherwise
///   probe [`AUTO_DETECT_CANDIDATES`] on device 0;
/// - disabled → no candidates (software decode).
pub fn decode_probe_plan(
    decode: AccelPlan,
    encode_mechanism: Mechanism,
    encode_device: u32,
    encode_ok: bool,
) -> (Vec<Mechanism>, u32) {
    if !decode.enabled {
        return (Vec::new(), 0);
    }
    if decode.auto_detect {
        if encode_ok && encode_mechanism.is_active() {
            (vec![encode_mechanism], encode_device)
        } else {
            (AUTO_DETECT_CANDIDATES.to_vec(), 0)
        }
    } else {
        (vec![decode.mechanism], decode.device)
    }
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
/// Only render nodes whose DRM driver is a genuine VAAPI driver are kept
/// ([`is_vaapi_node`]): AMD (`amdgpu`/`radeon`), Intel (`i915`/`xe`), and
/// nouveau. NVIDIA proprietary nodes are excluded — VAAPI is not NVIDIA's
/// path (NVENC is, and the card is listed separately) — as are Raspberry Pi
/// (`v3d`/`vc4`, whose video codec goes through v4l2m2m) and mobile GPUs. A
/// node whose driver can't be determined (container where only the device
/// node is passed through, not sysfs) is kept, since excluding it would break
/// the common Docker VAAPI passthrough.
///
/// Returns an empty vec when `/dev/dri` is absent or unreadable (non-Linux
/// host, or a container without the device passed through). The caller falls
/// back to software in that case.
pub fn detected_render_nodes() -> Vec<std::path::PathBuf> {
    scan_render_nodes(std::path::Path::new("/dev/dri"))
        .into_iter()
        .filter(|node| is_vaapi_node(node))
        .collect()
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

/// A hardware device Mariner detected on this machine — the entries shown in
/// the admin Hardware driver dropdowns. The [`id`](Self::id) is what the
/// `[hardware]` config stores; the user picks by name and Mariner resolves
/// the index, so the raw device index is never exposed in the UI.
#[derive(Debug, Clone, serde::Serialize)]
pub struct DetectedDevice {
    /// Stable id stored in config: `"<mechanism>:<index>"` (e.g. `"nvenc:0"`).
    pub id: String,
    /// Mechanism label (`"nvenc"`, `"vaapi"`, …) — the id's mechanism.
    pub mechanism: &'static str,
    /// Device index within the mechanism (NVENC card index / VAAPI
    /// render-node index). Resolved by Mariner, never typed by the user.
    pub index: u32,
    /// Human-readable name (e.g. `NVIDIA GeForce RTX 3060`, `AMD GPU (renderD128)`).
    pub name: String,
    /// Whether the device is currently usable (its node exists).
    pub available: bool,
}

/// Detect the acceleration devices visible on this machine: NVIDIA cards
/// (NVENC) and VAAPI render nodes, each with a human name and an
/// availability flag. The admin settings Hardware card lists these so the
/// user picks a GPU by name instead of typing a mechanism + device index.
///
/// Cheap + bounded (a handful of `read_dir`/`read_to_string` calls) so it
/// runs directly in the settings snapshot; the init probes do the expensive
/// availability verification at startup.
pub fn detect_devices() -> Vec<DetectedDevice> {
    let mut devices = Vec::new();

    // NVIDIA cards: /proc/driver/nvidia/gpus/<n>/information names the card
    // (a "Model:" / "Name:" line, e.g. "NVIDIA GeForce RTX 3060").
    // Availability is gated by the /dev/nvidia<n> node, which only exists
    // while the driver has the card attached.
    for index in nvidia_card_indices() {
        let info =
            std::fs::read_to_string(format!("/proc/driver/nvidia/gpus/{index}/information")).ok();
        let name = info
            .as_deref()
            .and_then(|info| {
                info.lines().find_map(|line| {
                    line.strip_prefix("Model:")
                        .or_else(|| line.strip_prefix("Name:"))
                        .map(str::trim)
                })
            })
            .map(str::to_owned)
            .unwrap_or_else(|| format!("NVIDIA GPU (nvidia{index})"));
        let available = std::path::Path::new(&format!("/dev/nvidia{index}")).exists();
        devices.push(DetectedDevice {
            id: device_id(Mechanism::Nvenc, index),
            mechanism: Mechanism::Nvenc.label(),
            index,
            name,
            available,
        });
    }

    // VAAPI render nodes: each remaining /dev/dri/renderD* node is one device
    // (only genuine VAAPI drivers are listed — NVIDIA proprietary and
    // Raspberry Pi v3d/vc4 nodes are filtered out by driver name, so the card
    // shows up as NVENC and the Pi never tries VAAPI). The entry's index is
    // its position in the same sorted, filtered list `vaapi_device` resolves
    // against, so the id's index always lands on the node the dropdown
    // offered (see the index-consistency test).
    devices.extend(vaapi_devices_from_nodes(
        &detected_render_nodes(),
        render_node_vendor,
    ));

    // macOS has exactly one VideoToolbox device, always present.
    #[cfg(target_os = "macos")]
    devices.push(DetectedDevice {
        id: device_id(Mechanism::VideoToolbox, 0),
        mechanism: Mechanism::VideoToolbox.label(),
        index: 0,
        name: "Apple VideoToolbox".to_owned(),
        available: true,
    });

    devices
}

/// Build the VAAPI device entries for a set of render nodes (already filtered
/// to genuine VAAPI drivers by the caller). Each entry's index is its
/// position in the same list [`vaapi_device`] resolves against, so the id's
/// index always lands on the node the dropdown offered.
fn vaapi_devices_from_nodes(
    nodes: &[std::path::PathBuf],
    vendor: impl Fn(&std::path::Path) -> &'static str,
) -> Vec<DetectedDevice> {
    nodes
        .iter()
        .enumerate()
        .map(|(index, node)| {
            let node_name = node
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let brand = vendor(node);
            DetectedDevice {
                id: device_id(Mechanism::Vaapi, index as u32),
                mechanism: Mechanism::Vaapi.label(),
                index: index as u32,
                name: format!("{brand} GPU ({node_name})"),
                available: true,
            }
        })
        .collect()
}

/// The brand of a render-node path (the sysfs read in [`read_sysfs_vendor`]
/// keyed by the node's file name).
fn render_node_vendor(node: &std::path::Path) -> &'static str {
    node.file_name()
        .map(|name| read_sysfs_vendor(&name.to_string_lossy()))
        .unwrap_or("Unknown")
}

/// The brand name for a render node's PCI vendor id (read from
/// `/sys/class/drm/<node>/device/vendor`, e.g. `0x1002`). Unknown vendors
/// fall back to a generic label rather than a fabricated name.
fn read_sysfs_vendor(node_name: &str) -> &'static str {
    let vendor = std::fs::read_to_string(format!("/sys/class/drm/{node_name}/device/vendor")).ok();
    match vendor.as_deref().map(str::trim) {
        Some("0x10de") => "NVIDIA",
        Some("0x1002") => "AMD",
        Some("0x8086") => "Intel",
        Some("0x15ad") => "VMware",
        Some("0x1af4") => "Virtio",
        _ => "Unknown",
    }
}

/// DRM driver names whose render nodes are genuine VAAPI devices. The list is
/// deliberately conservative: AMD (`amdgpu`/`radeon`), Intel (`i915`/`xe`),
/// and nouveau. NVIDIA's proprietary driver is NOT here (its acceleration
/// path is NVENC, and the card is listed separately), and neither are
/// Raspberry Pi (`v3d`/`vc4` — the video codec is v4l2m2m) or
/// mobile/embedded GPUs (`panfrost`/`lima`/`msm`). New VAAPI-capable drivers
/// are added here.
fn is_known_vaapi_driver(driver: &str) -> bool {
    matches!(driver, "amdgpu" | "radeon" | "i915" | "xe" | "nouveau")
}

/// The DRM driver bound to a render node, read from the device's uevent
/// (`DRIVER=` line of `/sys/class/drm/<node>/device/uevent`). `None` when the
/// path is unreadable — e.g. a container where only the device node is passed
/// through, not sysfs.
fn render_node_driver(node: &std::path::Path) -> Option<String> {
    let node_name = node.file_name()?;
    std::fs::read_to_string(format!(
        "/sys/class/drm/{}/device/uevent",
        node_name.to_string_lossy()
    ))
    .ok()?
    .lines()
    .find_map(|line| line.strip_prefix("DRIVER=").map(str::to_owned))
}

/// Whether a render node is a real VAAPI device: a known VAAPI driver is
/// kept, a known non-VAAPI driver (NVIDIA proprietary, Raspberry Pi v3d/vc4,
/// mobile GPUs) is excluded, and an undeterminable driver (no sysfs — the
/// Docker passthrough case) is kept — excluding it would break the common
/// container VAAPI setup, and the startup probe fail-closes if the device
/// isn't actually usable.
fn is_vaapi_node(node: &std::path::Path) -> bool {
    match render_node_driver(node) {
        Some(driver) => is_known_vaapi_driver(&driver),
        None => true,
    }
}

/// The NVIDIA card indices on this machine: `/proc/driver/nvidia/gpus/<n>`
/// when the interface exists, else `/dev/nvidia{0,1,…}` nodes (a driver
/// without the proc interface, or an unreadable procfs).
fn nvidia_card_indices() -> Vec<u32> {
    let mut indices: Vec<u32> = std::fs::read_dir("/proc/driver/nvidia/gpus")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().to_string_lossy().parse::<u32>().ok())
        .collect();
    if indices.is_empty() {
        indices = std::fs::read_dir("/dev")
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().to_string();
                name.strip_prefix("nvidia")
                    .and_then(|idx| idx.parse::<u32>().ok())
            })
            .collect();
    }
    indices.sort_unstable();
    indices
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
/// mismatch). When `LadderEncoder` is software there is nothing to probe.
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
pub async fn probe_ladder_encoder(encoder: &LadderEncoder, probe: bool) -> Result<(), String> {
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

/// Probe that the HLS pipeline's hardware DECODE path works on this machine:
/// encode a tiny H.264 clip with software `libx264`, then decode it with the
/// exact `-hwaccel` flags the HLS ladder uses. A stable decode
/// failure (GPU broken, driver mismatch, missing device passthrough) fails
/// the probe so the binary keeps the hardware ENCODER but drops the decode
/// flags (`LadderEncoder::with_hw_decode(false)`) — sessions then decode on
/// CPU instead of every session paying a failed spawn + software retry.
/// Mirrors trickplay's `HwAccel::validate` (same encode-clip + hwaccel-decode
/// shape, including the `-skip_frame nokey` fast path). Sporadic per-file
/// decode failures can't be predicted here; the per-session software
/// fallback in `HlsService::start_session` covers those.
///
/// Returns `Ok(())` when there is nothing to probe (software mechanism, or
/// `probe` disabled) or the decode succeeds.
pub async fn probe_h264_decode(
    mechanism: Mechanism,
    device: u32,
    probe: bool,
) -> Result<(), String> {
    use crate::trickplay::HwAccel;
    if !probe {
        return Ok(());
    }
    let hw = HwAccel::from_config(mechanism.label());
    if !hw.is_active() {
        return Ok(());
    }
    hw.validate(crate::trickplay::FFMPEG, device).await
}

/// Whether the device can hardware-decode a specific codec — a per-codec
/// capability probe for the HLS GPU-ladder gate (Issue 19 follow-up).
/// `validate_codec` mirrors the h264/hevc boot probe's encode-clip +
/// runtime-hwaccel-flags shape, and the VAAPI arm verifies the "Decode to
/// surface" engagement marker, so a device that silently falls back to
/// software (e.g. AV1 on VCN-2) reports `false`. A device that CAN'T decode
/// the codec must not feed `scale_vaapi`; the session then starts on the CPU
/// chain instead of paying a guaranteed startup failure + fallback.
///
/// Returns `true` when there is nothing to probe (software mechanism or
/// `probe` disabled) or the codec hw-decodes.
pub async fn probe_codec_decode(
    mechanism: Mechanism,
    device: u32,
    probe: bool,
    codec: &str,
) -> bool {
    use crate::trickplay::HwAccel;
    if !probe {
        return true;
    }
    let hw = HwAccel::from_config(mechanism.label());
    if !hw.is_active() {
        return true;
    }
    hw.validate_codec(crate::trickplay::FFMPEG, device, codec)
        .await
        .is_ok()
}

/// The `-vf` filter graph for the startup probe, or `None` when the encoder
/// takes CPU frames directly (then a `-pix_fmt yuv420p` override is applied).
/// `filter_suffix()` is comma-led because it appends to the HLS ladder's
/// scale/format chain; a standalone `-vf` needs its own base filter, else the
/// leading comma creates an empty filter (`No such filter: ''`).
fn probe_upload_graph(encoder: &LadderEncoder) -> Option<String> {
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
    use crate::config::HardwareAccelSelection;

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

    fn sel(device: &str, enabled: bool) -> HardwareAccelSelection {
        HardwareAccelSelection {
            enabled,
            device: device.into(),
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
            h264_encoder(&sel("nvenc:0", false)),
            LadderEncoder::software()
        );
    }

    #[test]
    fn none_and_vulkan_degrade_to_software() {
        assert_eq!(h264_encoder(&sel("none", true)), LadderEncoder::software());
        assert_eq!(
            h264_encoder(&sel("vulkan:0", true)),
            LadderEncoder::software()
        );
    }

    #[test]
    fn decode_flags_map_mechanism_to_hwaccel_and_respect_disabled() {
        // MAR-121: the HLS pipeline decodes the source with the same
        // mechanism that encodes; software and probe-failed encoders emit
        // nothing.
        assert_eq!(
            LadderEncoder::software().decode_flags(),
            Vec::<String>::new()
        );

        let nv = h264_encoder(&sel("nvenc:0", true));
        assert_eq!(
            nv.decode_flags(),
            vec!["-hwaccel".to_string(), "cuda".to_string()]
        );
        assert!(nv.hw_decode_enabled());

        let va = h264_encoder(&sel("vaapi:0", true));
        assert_eq!(
            va.decode_flags(),
            vec!["-hwaccel".to_string(), "vaapi".to_string()]
        );

        let qsv = h264_encoder(&sel("qsv:0", true));
        assert_eq!(
            qsv.decode_flags(),
            vec!["-hwaccel".to_string(), "qsv".to_string()]
        );

        // A failed startup decode probe keeps the encoder, drops the flag.
        let probe_failed = va.clone().with_hw_decode(false);
        assert_eq!(probe_failed.decode_flags(), Vec::<String>::new());
        assert!(!probe_failed.hw_decode_enabled());
        assert!(
            probe_failed.is_hardware(),
            "encoder survives a failed decode probe"
        );
    }

    #[test]
    fn device_id_round_trips_through_parse() {
        for (mech, index) in [
            (Mechanism::Nvenc, 0u32),
            (Mechanism::Vaapi, 1),
            (Mechanism::Qsv, 2),
            (Mechanism::VideoToolbox, 0),
            (Mechanism::V4L2M2M, 3),
        ] {
            let id = device_id(mech, index);
            assert_eq!(parse_device_id(&id), Some((mech, index)));
        }
    }

    #[test]
    fn parse_device_id_accepts_none_and_rejects_garbage() {
        assert_eq!(parse_device_id("none"), None);
        assert_eq!(parse_device_id("NONE"), None);
        assert_eq!(parse_device_id(""), None);
        assert_eq!(parse_device_id("nvenc"), None, "missing index");
        assert_eq!(parse_device_id("nvenc:x"), None, "non-numeric index");
        assert_eq!(parse_device_id("garbage:0"), None, "unknown mechanism");
        assert_eq!(parse_device_id("none:0"), None, "none is not a device");
    }

    #[test]
    fn nvenc_maps_to_h264_nvenc_with_gpu_flag() {
        let enc = h264_encoder(&sel("nvenc:3", true));
        assert_eq!(enc.name, "h264_nvenc");
        assert_eq!(enc.flags, vec!["-gpu".to_string(), "3".to_string()]);
        assert!(enc.is_hardware());
    }

    #[test]
    fn vaapi_maps_to_h264_vaapi_with_device_flag_input() {
        let enc = h264_encoder(&sel("vaapi:1", true));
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
        let va = h264_encoder(&sel("vaapi:0", true));
        assert_eq!(va.filter_suffix(), ",format=nv12,hwupload");
        assert!(
            !va.allows_pixel_format_override(),
            "VAAPI must skip -pix_fmt"
        );
        let nv = h264_encoder(&sel("nvenc:0", true));
        assert_eq!(nv.filter_suffix(), "");
        assert!(
            nv.allows_pixel_format_override(),
            "NVENC keeps the yuv420p override"
        );
        assert_eq!(LadderEncoder::software().filter_suffix(), "");
    }

    #[test]
    fn probe_upload_graph_is_standalone_graph_for_surface_encoders() {
        // VAAPI's suffix is comma-led (it appends to the ladder); standalone it
        // must get a base filter, else `No such filter: ''`.
        let va = h264_encoder(&sel("vaapi:0", true));
        assert_eq!(
            probe_upload_graph(&va),
            Some("scale=320:180,format=yuv420p,format=nv12,hwupload".to_string())
        );
        // CPU-fed encoders skip the graph and use -pix_fmt instead.
        let nv = h264_encoder(&sel("nvenc:0", true));
        assert_eq!(probe_upload_graph(&nv), None);
        assert_eq!(probe_upload_graph(&LadderEncoder::software()), None);
    }

    // ── WI-7 (MAR-128): output video codec selection ──

    #[test]
    fn output_codec_parse_accepts_known_names_case_insensitively() {
        assert_eq!(OutputCodec::parse("h264"), Some(OutputCodec::H264));
        assert_eq!(OutputCodec::parse("H264"), Some(OutputCodec::H264));
        assert_eq!(OutputCodec::parse("avc"), Some(OutputCodec::H264));
        assert_eq!(OutputCodec::parse("hevc"), Some(OutputCodec::Hevc));
        assert_eq!(OutputCodec::parse("h265"), Some(OutputCodec::Hevc));
        assert_eq!(OutputCodec::parse("HEVC"), Some(OutputCodec::Hevc));
        assert_eq!(OutputCodec::parse("av1"), Some(OutputCodec::Av1));
        assert_eq!(OutputCodec::parse("AV1"), Some(OutputCodec::Av1));
        assert_eq!(OutputCodec::parse(" h264 "), Some(OutputCodec::H264));
        assert_eq!(OutputCodec::DEFAULT, OutputCodec::H264);
        assert_eq!(OutputCodec::H264.label(), "h264");
        assert_eq!(OutputCodec::Hevc.label(), "hevc");
        assert_eq!(OutputCodec::Av1.label(), "av1");
    }

    #[test]
    fn output_codec_parse_rejects_unknown_names() {
        for bad in ["", "vp9", "x265", "avc1", "hevc10", "garbage"] {
            assert_eq!(
                OutputCodec::parse(bad),
                None,
                "{bad:?} must not parse as an output codec"
            );
        }
    }

    #[test]
    fn ladder_encoder_for_disabled_or_autodetect_is_software_only_for_h264() {
        // Disabled hardware: h264 → software; hevc/av1 → None (no hardware to
        // encode them — the caller falls back to the H.264 ladder).
        assert_eq!(
            ladder_encoder_for(OutputCodec::H264, &sel("nvenc:0", false)),
            Some(LadderEncoder::software())
        );
        assert_eq!(
            ladder_encoder_for(OutputCodec::Hevc, &sel("nvenc:0", false)),
            None
        );
        assert_eq!(
            ladder_encoder_for(OutputCodec::Av1, &sel("nvenc:0", false)),
            None
        );
        // Auto-detect device id (`none`) behaves the same: h264 → software,
        // non-h264 → None.
        assert_eq!(
            ladder_encoder_for(OutputCodec::H264, &sel("none", true)),
            Some(LadderEncoder::software())
        );
        assert_eq!(
            ladder_encoder_for(OutputCodec::Hevc, &sel("none", true)),
            None
        );
        // Vulkan has no encoder counterpart (decode-only) — even h264 is None,
        // leaving the caller's software fallback to decide.
        assert_eq!(
            ladder_encoder_for(OutputCodec::H264, &sel("vulkan:0", true)),
            None
        );
    }

    #[test]
    fn ladder_encoder_for_maps_codec_to_nvenc_encoders() {
        let h = ladder_encoder_for(OutputCodec::H264, &sel("nvenc:2", true)).unwrap();
        assert_eq!(h.name, "h264_nvenc");
        assert_eq!(h.codec, OutputCodec::H264);
        assert_eq!(h.flags, vec!["-gpu".to_string(), "2".to_string()]);

        let he = ladder_encoder_for(OutputCodec::Hevc, &sel("nvenc:2", true)).unwrap();
        assert_eq!(he.name, "hevc_nvenc");
        assert_eq!(he.codec, OutputCodec::Hevc);
        assert_eq!(he.flags, vec!["-gpu".to_string(), "2".to_string()]);

        let av = ladder_encoder_for(OutputCodec::Av1, &sel("nvenc:2", true)).unwrap();
        assert_eq!(av.name, "av1_nvenc");
        assert_eq!(av.codec, OutputCodec::Av1);
        assert_eq!(av.flags, vec!["-gpu".to_string(), "2".to_string()]);
    }

    #[test]
    fn ladder_encoder_for_maps_codec_to_vaapi_encoders_with_input_flag() {
        let he = ladder_encoder_for(OutputCodec::Hevc, &sel("vaapi:1", true)).unwrap();
        assert_eq!(he.name, "hevc_vaapi");
        assert_eq!(
            he.input_flags,
            vec!["-vaapi_device".to_string(), vaapi_device(1)]
        );
        let av = ladder_encoder_for(OutputCodec::Av1, &sel("vaapi:1", true)).unwrap();
        assert_eq!(av.name, "av1_vaapi");
        assert_eq!(av.codec, OutputCodec::Av1);
        assert_eq!(
            av.input_flags,
            vec!["-vaapi_device".to_string(), vaapi_device(1)]
        );
    }

    #[test]
    fn ladder_encoder_for_rejects_unsupported_codec_mechanism_pairs() {
        // QSV: h264/hevc only — AV1 returns None.
        assert_eq!(
            ladder_encoder_for(OutputCodec::Av1, &sel("qsv:0", true)),
            None
        );
        assert_eq!(
            ladder_encoder_for(OutputCodec::Hevc, &sel("qsv:0", true))
                .unwrap()
                .name,
            "hevc_qsv"
        );
        // VideoToolbox: h264/hevc only.
        assert_eq!(
            ladder_encoder_for(OutputCodec::Av1, &sel("videotoolbox:0", true)),
            None
        );
        assert_eq!(
            ladder_encoder_for(OutputCodec::Hevc, &sel("videotoolbox:0", true))
                .unwrap()
                .name,
            "hevc_videotoolbox"
        );
        // V4L2M2M: h264 only — hevc and av1 are both unsupported.
        assert_eq!(
            ladder_encoder_for(OutputCodec::Hevc, &sel("v4l2m2m:0", true)),
            None
        );
        assert_eq!(
            ladder_encoder_for(OutputCodec::Av1, &sel("v4l2m2m:0", true)),
            None
        );
        // None/vulkan with a non-H.264 codec: no software HEVC/AV1 on offer.
        assert_eq!(
            ladder_encoder_for(OutputCodec::Av1, &sel("none", true)),
            None
        );
        assert_eq!(
            ladder_encoder_for(OutputCodec::Hevc, &sel("vulkan:0", true)),
            None
        );
    }

    #[test]
    fn h264_encoder_keeps_the_always_some_contract() {
        // `h264_encoder` is the pre-WI-7 wrapper: always an encoder (software
        // fallback for disabled/none/unsupported), never None.
        assert_eq!(
            h264_encoder(&sel("nvenc:0", false)),
            LadderEncoder::software()
        );
        assert_eq!(h264_encoder(&sel("none", true)), LadderEncoder::software());
        assert_eq!(
            h264_encoder(&sel("vulkan:0", true)),
            LadderEncoder::software()
        );
        assert_eq!(h264_encoder(&sel("nvenc:0", true)).name, "h264_nvenc");
    }

    #[test]
    fn ladder_encoder_for_mechanism_resolves_detected_mechanism() {
        // The binary resolves the codec against the DETECTED mechanism after
        // auto-detect (the config device id is still "none" there); this is
        // that resolver.
        let he = ladder_encoder_for_mechanism(Mechanism::Vaapi, 1, OutputCodec::Hevc).unwrap();
        assert_eq!(he.name, "hevc_vaapi");
        assert_eq!(
            he.input_flags,
            vec!["-vaapi_device".to_string(), vaapi_device(1)]
        );
        assert_eq!(
            ladder_encoder_for_mechanism(Mechanism::Qsv, 0, OutputCodec::Av1),
            None
        );
        assert_eq!(
            ladder_encoder_for_mechanism(Mechanism::None, 0, OutputCodec::H264),
            None,
            "no mechanism = no encoder; caller decides the software fallback"
        );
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
    fn vaapi_driver_allowlist_is_fail_closed() {
        // Known VAAPI-capable DRM drivers stay listed — AMD, Intel, nouveau.
        for driver in ["amdgpu", "radeon", "i915", "xe", "nouveau"] {
            assert!(
                is_known_vaapi_driver(driver),
                "{driver} must be offered as VAAPI"
            );
        }
        // Everything else is excluded: NVIDIA proprietary (its path is NVENC),
        // Raspberry Pi (v3d/vc4 — the video codec is v4l2m2m), and
        // mobile/embedded GPUs. Unknown drivers are never assumed VAAPI.
        for driver in [
            "nvidia",
            "nvidia-drm",
            "v3d",
            "vc4",
            "panfrost",
            "lima",
            "msm",
            "etnaviv",
            "virtio_gpu",
            "",
        ] {
            assert!(
                !is_known_vaapi_driver(driver),
                "{driver} must not be offered as VAAPI"
            );
        }
    }

    #[test]
    fn accel_plan_resolves_disabled_auto_and_explicit() {
        use crate::config::HardwareAccelSelection;

        let plan = |device: &str, enabled: bool| {
            accel_plan(&HardwareAccelSelection {
                enabled,
                device: device.into(),
            })
        };

        // Disabled → software, no probe.
        assert_eq!(
            plan("nvenc:0", false),
            AccelPlan {
                enabled: false,
                mechanism: Mechanism::None,
                device: 0,
                auto_detect: false,
            }
        );
        // "none" + enabled → auto-detect.
        assert_eq!(
            plan("none", true),
            AccelPlan {
                enabled: true,
                mechanism: Mechanism::None,
                device: 0,
                auto_detect: true,
            }
        );
        // Explicit device id → that mechanism + device, no auto-detect.
        assert_eq!(
            plan("vaapi:2", true),
            AccelPlan {
                enabled: true,
                mechanism: Mechanism::Vaapi,
                device: 2,
                auto_detect: false,
            }
        );
    }

    #[test]
    fn decode_probe_plan_inherits_encode_mechanism_and_device() {
        use crate::config::HardwareAccelSelection;
        let auto = accel_plan(&HardwareAccelSelection {
            enabled: true,
            device: "none".into(),
        });

        // Regression: auto decode used to inherit the encode MECHANISM but
        // fall back to device 0 — landing trickplay on the wrong GPU in
        // multi-GPU VAAPI setups. It must inherit the encode device too.
        let (candidates, device) = decode_probe_plan(auto, Mechanism::Vaapi, 2, true);
        assert_eq!(candidates, vec![Mechanism::Vaapi]);
        assert_eq!(device, 2);
    }

    #[test]
    fn decode_probe_plan_falls_back_to_candidates_when_encode_unavailable() {
        use crate::config::HardwareAccelSelection;
        let auto = accel_plan(&HardwareAccelSelection {
            enabled: true,
            device: "none".into(),
        });

        // Encode disabled (or its probe failed) → probe the candidates.
        let (candidates, device) = decode_probe_plan(auto, Mechanism::None, 0, false);
        assert_eq!(candidates, AUTO_DETECT_CANDIDATES.to_vec());
        assert_eq!(device, 0);
    }

    #[test]
    fn decode_probe_plan_explicit_wins_and_disabled_is_empty() {
        use crate::config::HardwareAccelSelection;
        let explicit = accel_plan(&HardwareAccelSelection {
            enabled: true,
            device: "nvenc:3".into(),
        });
        let (candidates, device) = decode_probe_plan(explicit, Mechanism::Vaapi, 1, true);
        assert_eq!(candidates, vec![Mechanism::Nvenc]);
        assert_eq!(device, 3, "an explicit decode device keeps its own index");

        let off = accel_plan(&HardwareAccelSelection {
            enabled: false,
            device: "none".into(),
        });
        let (candidates, _) = decode_probe_plan(off, Mechanism::Nvenc, 0, true);
        assert!(candidates.is_empty(), "disabled decode → software");
    }

    #[test]
    fn vaapi_device_indexes_match_the_list_they_were_enumerated_from() {
        // The dropdown's VAAPI device index must resolve, through
        // `resolve_vaapi_node`, to the exact node the entry was built from —
        // the contract that keeps the UI pick and the runtime ffmpeg device
        // in sync. (The same filtered list feeds both sides via
        // `detected_render_nodes`; this pins the pure mapping.)
        let nodes = vec![
            "/dev/dri/renderD128".into(),
            "/dev/dri/renderD129".into(),
            "/dev/dri/renderD130".into(),
        ];
        let devices = vaapi_devices_from_nodes(&nodes, |_| "AMD");
        for (i, device) in devices.iter().enumerate() {
            assert_eq!(device.index, i as u32);
            assert_eq!(device.mechanism, "vaapi");
            assert_eq!(
                resolve_vaapi_node(&nodes, device.index),
                nodes[i].to_string_lossy(),
                "device {i} must resolve back to its own node"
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
        assert_eq!(h264_encoder(&sel("qsv:0", true)).name, "h264_qsv");
        assert!(h264_encoder(&sel("qsv:0", true)).flags.is_empty());
        assert_eq!(
            h264_encoder(&sel("videotoolbox:0", true)).name,
            "h264_videotoolbox"
        );
    }

    #[tokio::test]
    async fn probe_skips_software_and_when_disabled() {
        assert_eq!(
            probe_ladder_encoder(&LadderEncoder::software(), true).await,
            Ok(())
        );
        assert_eq!(
            probe_ladder_encoder(&h264_encoder(&sel("nvenc:0", true)), false).await,
            Ok(())
        );
    }

    #[tokio::test]
    async fn probe_codec_decode_skips_when_disabled_or_software() {
        // The per-codec GPU-ladder capability probe (Issue 19 follow-up)
        // never fails closed when there is nothing to probe: disabled probing
        // and software mechanisms report "capable" (the static allowlist
        // governs).
        assert!(
            probe_codec_decode(Mechanism::Vaapi, 0, false, "av1").await,
            "probe disabled → capable"
        );
        assert!(
            probe_codec_decode(Mechanism::None, 0, true, "av1").await,
            "software mechanism → capable (nothing to probe)"
        );
    }
}
