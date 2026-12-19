//! Unified hardware-acceleration resolution.
//!
//! Resolves the `[hardware]` config (mechanism + device index) into the ffmpeg
//! encoder and flags used for encoding, and the decode path used by trickplay.
//! A device index is resolved against the render nodes actually present —
//! real machines start at `renderD128`, never `renderD0` — so one resolver
//! feeds both encode and decode. Probe failures fail closed to software
//! instead of downgrading silently per session.

/// The acceleration mechanism selected in `[hardware]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mechanism {
    None,
    /// NVIDIA CUDA / NVENC.
    Nvenc,
    /// AMD/Intel VAAPI.
    Vaapi,
    /// Intel Quick Sync.
    Qsv,
    /// macOS VideoToolbox.
    VideoToolbox,
    /// Decode only — there is no Vulkan encoder.
    Vulkan,
    /// Video4Linux2 memory-to-memory (Raspberry Pi, ARM SoCs).
    V4L2M2M,
}

impl Mechanism {
    /// Parse a config string, returning `None` for unknown values. This is the
    /// single source of truth for the accepted mechanism names.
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

    pub fn is_active(self) -> bool {
        !matches!(self, Mechanism::None)
    }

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

/// The HLS ladder's output video codec.
///
/// HEVC/AV1 are hardware-only (software encoders are far too slow for a live
/// ladder) and are checked by a per-codec probe; a mechanism that cannot
/// encode the selected codec falls back to the H.264 ladder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputCodec {
    /// The always-available default and universal fallback.
    H264,
    Hevc,
    Av1,
}

impl OutputCodec {
    pub const DEFAULT: OutputCodec = OutputCodec::H264;

    /// Parse a configured codec name (case-insensitive; `h265` is an alias for
    /// `hevc`). `None` for unknown values.
    pub fn parse(value: &str) -> Option<OutputCodec> {
        match value.trim().to_lowercase().as_str() {
            "h264" | "avc" => Some(OutputCodec::H264),
            "hevc" | "h265" => Some(OutputCodec::Hevc),
            "av1" => Some(OutputCodec::Av1),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            OutputCodec::H264 => "h264",
            OutputCodec::Hevc => "hevc",
            OutputCodec::Av1 => "av1",
        }
    }

    /// Whether the codec can encode 10-bit video in practice.
    pub fn supports_10bit(self) -> bool {
        matches!(self, OutputCodec::Hevc | OutputCodec::Av1)
    }
}

/// HDR output codec selection for explicit HDR/10-bit HLS requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HdrOutputCodec {
    Off,
    /// Try hardware HEVC 10-bit, then hardware AV1 10-bit.
    Auto,
    Hevc,
    Av1,
}

impl HdrOutputCodec {
    pub const DEFAULT: HdrOutputCodec = HdrOutputCodec::Auto;

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "off" => Some(Self::Off),
            "auto" => Some(Self::Auto),
            "hevc" => Some(Self::Hevc),
            "av1" => Some(Self::Av1),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Auto => "auto",
            Self::Hevc => "hevc",
            Self::Av1 => "av1",
        }
    }

    /// Codec candidates in preference order.
    pub fn codecs(self) -> &'static [OutputCodec] {
        match self {
            Self::Off => &[],
            Self::Auto => &[OutputCodec::Hevc, OutputCodec::Av1],
            Self::Hevc => &[OutputCodec::Hevc],
            Self::Av1 => &[OutputCodec::Av1],
        }
    }
}

/// A resolved video encoder for the HLS ladder (codec × mechanism): the software
/// path depends on the codec, and each hardware mechanism maps to its
/// `h264_*`/`hevc_*`/`av1_*` encoder with its own device flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LadderEncoderMechanism {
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

/// A resolved ladder encoder (codec × mechanism). Every behaviour — encoder
/// name, device flags, whether frames must be uploaded into hardware surfaces,
/// whether `-pix_fmt` may be set — comes from [`LadderEncoderMechanism`] via
/// `match`, so probe, HLS and trickplay cannot drift apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LadderEncoder {
    pub codec: OutputCodec,
    /// The mechanism this encoder came from; drives every behaviour decision.
    pub mechanism: LadderEncoderMechanism,
    pub name: &'static str,
    /// Per-output ffmpeg flags for this mechanism (device selection).
    pub flags: Vec<String>,
    /// Flags that must appear BEFORE `-i` (ffmpeg device init). VAAPI needs
    /// `-vaapi_device` there so `hwupload` has a device to upload into; NVENC's
    /// `-gpu` is per-encoder and belongs in [`flags`](Self::flags).
    pub input_flags: Vec<String>,
    /// Whether the pipeline also decodes the source on hardware. Turned off when
    /// the startup decode probe fails: one broken decoder must not cost every
    /// session a failed spawn and retry. Per-file failures fall back per session.
    pub decode_hw: bool,
    /// Whether the ladder keeps frames on the GPU end-to-end (`scale_vaapi`, no
    /// download → CPU scale → `hwupload` round-trip). VAAPI only.
    pub gpu_ladder: bool,
    /// Whether this encoder is treated as 10-bit-capable (always false for H.264;
    /// starts from codec support and a failed startup 10-bit probe clears it).
    pub supports_10bit: bool,
}

impl LadderEncoder {
    /// The pure-software H.264 encoder — what a failed codec or mechanism
    /// degrades to.
    pub fn software() -> LadderEncoder {
        LadderEncoder {
            codec: OutputCodec::H264,
            mechanism: LadderEncoderMechanism::Software,
            name: "libx264",
            flags: Vec::new(),
            input_flags: Vec::new(),
            decode_hw: false,
            gpu_ladder: false,
            supports_10bit: false,
        }
    }

    /// Whether the encoder consumes VAAPI surfaces, which must be uploaded from
    /// CPU frames: `h264_vaapi` accepts only `vaapi` pixel formats, so a
    /// `-pix_fmt` override would fight the upload graph.
    fn is_hardware_surface_encoder(&self) -> bool {
        matches!(self.mechanism, LadderEncoderMechanism::Vaapi)
    }

    /// The filter-graph suffix that feeds this mechanism, appended after the
    /// scale/format chain; empty when CPU frames feed the encoder directly.
    pub fn filter_suffix(&self) -> &'static str {
        self.filter_suffix_for(false)
    }

    /// Like [`filter_suffix`](Self::filter_suffix), with the surface format for
    /// 10-bit output (`p010le`) when `ten_bit` is true.
    pub fn filter_suffix_for(&self, ten_bit: bool) -> &'static str {
        if self.is_hardware_surface_encoder() {
            if ten_bit {
                ",format=p010le,hwupload"
            } else {
                ",format=nv12,hwupload"
            }
        } else {
            ""
        }
    }

    /// Whether a startup 10-bit encode probe proved this encoder can emit 10-bit.
    pub fn ten_bit_capable(&self) -> bool {
        self.supports_10bit && self.codec.supports_10bit()
    }

    /// Record the 10-bit probe verdict.
    pub fn with_10bit(mut self, supported: bool) -> Self {
        self.supports_10bit = supported;
        self
    }

    /// Whether a `-pix_fmt yuv420p` override may be applied (never for
    /// surface-fed VAAPI, where the graph owns the format).
    pub fn allows_pixel_format_override(&self) -> bool {
        !self.is_hardware_surface_encoder()
    }

    pub fn is_hardware(&self) -> bool {
        !matches!(self.mechanism, LadderEncoderMechanism::Software)
    }

    /// Whether the pipeline decodes the source on hardware (false for software,
    /// or after a failed decode probe).
    pub fn hw_decode_enabled(&self) -> bool {
        self.decode_hw && self.is_hardware()
    }

    /// Disable/enable hardware source decode. Used when the startup decode probe
    /// fails: keep the hardware ENCODER and decode on CPU instead.
    pub fn with_hw_decode(mut self, on: bool) -> Self {
        self.decode_hw = on;
        self
    }

    /// Enable/disable the full-GPU ladder; only takes effect for VAAPI.
    pub fn with_gpu_ladder(mut self, on: bool) -> Self {
        self.gpu_ladder = on;
        self
    }

    /// Whether this ladder uses the full-GPU path (VAAPI only).
    pub fn uses_gpu_ladder(&self) -> bool {
        self.gpu_ladder && matches!(self.mechanism, LadderEncoderMechanism::Vaapi)
    }

    /// The same mechanism and encoder with the CPU chain — the fallback when the
    /// GPU ladder fails at startup.
    pub fn without_gpu_ladder(&self) -> Self {
        let mut enc = self.clone();
        enc.gpu_ladder = false;
        enc
    }

    /// The `-hwaccel` args that decode the source on the same GPU that encodes
    /// the ladder; empty for software or after a failed decode probe.
    ///
    /// `-hwaccel_output_format` is deliberately omitted: the CPU-chain filter
    /// graph needs downloaded frames. The full-GPU ladder adds it separately.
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

/// Build the ladder encoder for a mechanism + device index + output codec. VAAPI
/// resolves its `-vaapi_device` through [`vaapi_device`] and emits it in
/// `input_flags` (it must precede `-i`); NVENC's `-gpu` stays in `flags`. `None`
/// when the mechanism has no encoder for the codec, which the caller turns into
/// the H.264 ladder.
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
    // Codec support: NVENC and VAAPI carry h264/hevc/av1, QSV and VideoToolbox
    // h264/hevc, V4L2M2M h264 only (its HEVC/AV1 support varies by device).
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
        supports_10bit: codec.supports_10bit(),
    })
}

/// NVENC's `-gpu <index>` — a per-encoder option, emitted in the output section.
fn device_flag(device: u32) -> Vec<String> {
    vec!["-gpu".into(), device.to_string()]
}

/// VAAPI's `-vaapi_device <path>`, resolved through [`vaapi_device`]; it must
/// precede `-i`.
fn vaapi_flag(device: u32) -> Vec<String> {
    vec!["-vaapi_device".into(), vaapi_device(device)]
}

/// The stable device id config stores (e.g. `"nvenc:0"`, `"vaapi:1"`);
/// `"none"` means auto-detect.
pub fn device_id(mechanism: Mechanism, device: u32) -> String {
    format!("{}:{device}", mechanism.label())
}

/// Parse a configured device id (`"<mechanism>:<index>"`) into mechanism +
/// index. `None` for `"none"`, empty, and malformed or unknown ids.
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

/// Resolve the ladder encoder for one direction of the `[hardware]` config and
/// a target output codec.
///
/// With hardware disabled (or the device id left at auto-detect), H.264
/// resolves to software and every other codec to `None`.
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

/// The always-available H.264 ladder encoder: hardware when configured,
/// otherwise software.
pub fn h264_encoder(sel: &crate::config::HardwareAccelSelection) -> LadderEncoder {
    ladder_encoder_for(OutputCodec::H264, sel).unwrap_or_else(LadderEncoder::software)
}

/// Probe order when hardware is enabled but no device is pinned: VAAPI (the
/// AMD/Intel iGPU on Linux) first, then NVENC, QSV and V4L2M2M.
pub const AUTO_DETECT_CANDIDATES: [Mechanism; 4] = [
    Mechanism::Vaapi,
    Mechanism::Nvenc,
    Mechanism::Qsv,
    Mechanism::V4L2M2M,
];

/// The H.264 encoder for a specific mechanism + device index (used to probe
/// auto-detect candidates); software for `none`.
pub fn h264_encoder_for(mechanism: Mechanism, device: u32) -> LadderEncoder {
    encoder_for_mechanism(mechanism, device, OutputCodec::H264)
        .unwrap_or_else(LadderEncoder::software)
}

/// The ladder encoder for a specific mechanism + device index + output codec,
/// for callers that already hold a resolved mechanism (e.g. after an
/// auto-detect probe). `None` when the mechanism cannot encode the codec.
pub fn ladder_encoder_for_mechanism(
    mechanism: Mechanism,
    device: u32,
    codec: OutputCodec,
) -> Option<LadderEncoder> {
    encoder_for_mechanism(mechanism, device, codec)
}

/// One direction's startup plan: the mechanism + device to probe, or an
/// auto-detect request when the device id was left at `"none"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccelPlan {
    /// Whether the direction's `enabled` toggle is on.
    pub enabled: bool,
    pub mechanism: Mechanism,
    pub device: u32,
    /// Probe [`AUTO_DETECT_CANDIDATES`] instead of this exact mechanism.
    pub auto_detect: bool,
}

/// Resolve one `[hardware]` selection into the plan the startup probe runs.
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

/// The mechanisms to validate for hardware decoding, plus the device index.
/// An explicit decode device wins; auto (`"none"`) inherits the encode mechanism
/// **and device** when the encode probe passed (one GPU serves both directions),
/// else probes [`AUTO_DETECT_CANDIDATES`] on device 0; disabled probes nothing.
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

/// The VAAPI device path for a configured index: the index selects among the
/// sorted, detected `/dev/dri/renderD*` nodes ([`detected_render_nodes`]), so
/// `0` names the first detected node, never a literal `renderD0`. With no
/// detected node it falls back to `/dev/dri/renderD{index}`.
pub fn vaapi_device(device: u32) -> String {
    let nodes = detected_render_nodes();
    resolve_vaapi_node(&nodes, device)
}

/// Pure index→node resolution shared by [`vaapi_device`]; an out-of-range index
/// clamps to the last node.
fn resolve_vaapi_node(nodes: &[std::path::PathBuf], device: u32) -> String {
    if nodes.is_empty() {
        return format!("/dev/dri/renderD{device}");
    }
    let idx = (device as usize).min(nodes.len() - 1);
    nodes[idx].to_string_lossy().to_string()
}

/// Detect the VAAPI render nodes by scanning `/dev/dri` for `renderD<n>`, sorted
/// by numeric suffix. Only genuine VAAPI drivers are kept (`is_vaapi_node`),
/// but a node whose driver cannot be read — the Docker passthrough case — is
/// kept too, since excluding it would break that setup. Empty when `/dev/dri`
/// is absent (non-Linux host, or no device passed through).
pub fn detected_render_nodes() -> Vec<std::path::PathBuf> {
    scan_render_nodes(std::path::Path::new("/dev/dri"))
        .into_iter()
        .filter(|node| is_vaapi_node(node))
        .collect()
}

/// A stable fingerprint of the visible GPUs — sorted render nodes plus NVIDIA
/// presence — that the trickplay circuit-breaker compares to notice a hot-plug
/// or substitution and re-probe instead of staying on software. The blocking
/// `std::fs` scan runs on `spawn_blocking`, never on a tokio worker.
pub async fn device_fingerprint() -> String {
    tokio::task::spawn_blocking(device_fingerprint_sync)
        .await
        .unwrap_or_else(|_| "unknown".to_owned())
}

/// The synchronous computation, callable from tests and `spawn_blocking`.
pub fn device_fingerprint_sync() -> String {
    let mut parts: Vec<String> = detected_render_nodes()
        .iter()
        .map(|p| format!("dri:{}", p.display()))
        .collect();
    // NVIDIA exposes /dev/nvidiactl (control) plus /dev/nvidia{N} per card; their
    // presence is part of the device set.
    parts.push(if std::path::Path::new("/dev/nvidiactl").exists() {
        "nvidia:yes".to_owned()
    } else {
        "nvidia:no".to_owned()
    });
    parts.sort();
    parts.dedup();
    parts.join(",")
}

/// A GPU detected on this machine, as listed in the admin Hardware dropdowns.
/// The user picks by name and Mariner resolves the index, so the raw index is
/// never shown; the [`id`](Self::id) is what config stores.
#[derive(Debug, Clone, serde::Serialize)]
pub struct DetectedDevice {
    /// Stable id stored in config: `"<mechanism>:<index>"` (e.g. `"nvenc:0"`).
    pub id: String,
    pub mechanism: &'static str,
    /// Device index within the mechanism, resolved by Mariner, never typed.
    pub index: u32,
    /// Human-readable name (e.g. `NVIDIA GeForce RTX 3060`).
    pub name: String,
    /// Whether the device's node currently exists.
    pub available: bool,
}

/// Detect the acceleration devices visible on this machine: NVIDIA cards (NVENC)
/// and VAAPI render nodes, each with a human name and an availability flag. It
/// is a handful of cheap filesystem reads, so it runs in the settings snapshot;
/// the real availability check happens in the startup probes.
pub fn detect_devices() -> Vec<DetectedDevice> {
    let mut devices = Vec::new();

    // NVIDIA cards: /proc/driver/nvidia/gpus/<n>/information names the card
    // ("Model:" / "Name:"); availability is gated by the /dev/nvidia<n> node,
    // which only exists while the driver has the card attached.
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

    // VAAPI: each remaining render node is one device (NVIDIA and Raspberry Pi
    // nodes are filtered out by driver name above). The index is the entry's
    // position in the same sorted, filtered list `vaapi_device` resolves
    // against, so a picked id always lands on the node it was built from.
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

/// Build the VAAPI entries for render nodes already filtered by the caller. Each
/// index is its position in the same list [`vaapi_device`] resolves against.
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

/// The brand of a render-node path, keyed by its file name.
fn render_node_vendor(node: &std::path::Path) -> &'static str {
    node.file_name()
        .map(|name| read_sysfs_vendor(&name.to_string_lossy()))
        .unwrap_or("Unknown")
}

/// The brand name for a render node's PCI vendor id (read from
/// `/sys/class/drm/<node>/device/vendor`, e.g. `0x1002`); unknown vendors get a
/// generic label rather than a fabricated name.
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

/// DRM drivers whose render nodes are genuine VAAPI devices: AMD, Intel and
/// nouveau. NVIDIA proprietary (its path is NVENC), Raspberry Pi (v4l2m2m) and
/// mobile GPUs are deliberately absent.
fn is_known_vaapi_driver(driver: &str) -> bool {
    matches!(driver, "amdgpu" | "radeon" | "i915" | "xe" | "nouveau")
}

/// The DRM driver bound to a render node, from the `DRIVER=` line of
/// `/sys/class/drm/<node>/device/uevent`. `None` when unreadable — e.g. a
/// container where only the device node is passed through, not sysfs.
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

/// Whether a render node is a real VAAPI device. An undeterminable driver (no
/// sysfs — the Docker passthrough case) is kept, because excluding it would break
/// that setup and the startup probe fail-closes if the device is unusable.
fn is_vaapi_node(node: &std::path::Path) -> bool {
    match render_node_driver(node) {
        Some(driver) => is_known_vaapi_driver(&driver),
        None => true,
    }
}

/// The NVIDIA card indices, from `/proc/driver/nvidia/gpus/<n>` when that
/// interface exists, else from `/dev/nvidia{0,1,…}` nodes.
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

/// Pure directory scan shared by [`detected_render_nodes`] and tests.
fn scan_render_nodes(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut nodes: Vec<std::path::PathBuf> = Vec::new();
    match std::fs::read_dir(dir) {
        Ok(entries) => {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if let Some(idx) = name.strip_prefix("renderD")
                    && idx.chars().all(|c| c.is_ascii_digit())
                {
                    nodes.push(entry.path());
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

/// Probe that the encoder can initialize by encoding one frame to null — the
/// init-level check a `-encoders` grep cannot give, since a listed `h264_nvenc`
/// can still fail `CreateInputBuffer` at session start.
///
/// The frame must be at least ~145×45: NVENC rejects smaller frames, so a tiny
/// `testsrc` would fail a healthy GPU and wrongly disable hardware.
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
    // Surface-fed encoders (VAAPI) upload the CPU frame and must NOT also get a
    // `-pix_fmt` override (it would fight the graph's format).
    if let Some(graph) = probe_upload_graph(encoder) {
        cmd.arg("-vf").arg(graph);
    } else {
        cmd.arg("-pix_fmt").arg("yuv420p");
    }
    cmd.arg("-c:v")
        .arg(encoder.name)
        // Mirror a real HLS encode's options (bitrate, GOP) so the probe gates on
        // the runtime config, not a bare invocation that could pass while a real
        // session fails.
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

/// Probe that a hardware HEVC/AV1 encoder can initialize a 10-bit encode.
///
/// Same shape as [`probe_ladder_encoder`] but with `-pix_fmt yuv420p10le` (or
/// the P010 upload graph for VAAPI surface encoders). Returns `Ok(())` for
/// non-hardware encoders or when probing is disabled; callers only treat a
/// hardware HEVC/AV1 probe failure as "no 10-bit path".
pub async fn probe_ladder_encoder_10bit(
    encoder: &LadderEncoder,
    probe: bool,
) -> Result<(), String> {
    if !probe || !encoder.is_hardware() || !encoder.codec.supports_10bit() {
        return Ok(());
    }
    let mut cmd = tokio::process::Command::new("ffmpeg");
    cmd.arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .args(&encoder.input_flags)
        .arg("-f")
        .arg("lavfi")
        .arg("-i")
        .arg("testsrc=duration=0.2:size=320x180:rate=30")
        .arg("-frames:v")
        .arg("1");
    if encoder.is_hardware_surface_encoder() {
        cmd.arg("-vf").arg(format!(
            "scale=320:180,format=yuv420p10le{}",
            encoder.filter_suffix_for(true)
        ));
    } else {
        cmd.arg("-pix_fmt").arg("yuv420p10le");
    }
    cmd.arg("-c:v")
        .arg(encoder.name)
        .arg("-b:v")
        .arg("4500k")
        .arg("-g")
        .arg("48");
    cmd.args(&encoder.flags).arg("-f").arg("null").arg("-");
    let output = match tokio::time::timeout(std::time::Duration::from_secs(8), cmd.output()).await {
        Ok(Ok(out)) => out,
        Ok(Err(e)) => return Err(format!("failed to spawn ffmpeg 10-bit probe: {e}")),
        Err(_) => return Err("ffmpeg 10-bit probe timed out".to_string()),
    };
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(format!(
            "{} failed 10-bit initialize: {}",
            encoder.name,
            stderr.trim()
        ))
    }
}

/// Startup probe for the CPU `zscale`/`tonemap` filters (libzimg-enabled
/// ffmpeg). Returns `Ok(())` only when both filters are compiled in.
pub async fn probe_tonemap_filters() -> Result<(), String> {
    let mut cmd = tokio::process::Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-filters"])
        .stdin(std::process::Stdio::null());
    let output = match tokio::time::timeout(std::time::Duration::from_secs(8), cmd.output()).await {
        Ok(Ok(out)) => out,
        Ok(Err(e)) => return Err(format!("failed to run ffmpeg filter probe: {e}")),
        Err(_) => return Err("ffmpeg filter probe timed out".to_string()),
    };
    if !output.status.success() {
        return Err(format!(
            "ffmpeg filter probe failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let listing = String::from_utf8_lossy(&output.stdout);
    let has_zscale = listing
        .lines()
        .any(|line| line.split_whitespace().any(|t| t == "zscale"));
    let has_tonemap = listing
        .lines()
        .any(|line| line.split_whitespace().any(|t| t == "tonemap"));
    match (has_zscale, has_tonemap) {
        (true, true) => Ok(()),
        (false, true) => Err("ffmpeg is missing the zscale filter (libzimg)".to_string()),
        (true, false) => Err("ffmpeg is missing the tonemap filter".to_string()),
        (false, false) => Err("ffmpeg is missing the zscale and tonemap filters".to_string()),
    }
}

/// Probe the HLS hardware DECODE path: encode a tiny clip with libx264, then
/// decode it with the exact `-hwaccel` flags the ladder uses. A stable failure
/// drops the decode flags only (the hardware encoder survives), so sessions
/// decode on CPU instead of paying a failed spawn and retry every time.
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

/// Whether the device can hardware-decode a specific codec — the per-codec
/// capability probe for the HLS GPU-ladder gate. A device that silently falls
/// back to software (e.g. AV1 on VCN-2) must not feed `scale_vaapi`, which would
/// cost the session a guaranteed startup failure and fallback.
///
/// Returns `true` when there is nothing to probe (software mechanism or `probe`
/// disabled) or the codec hw-decodes.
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

/// The `-vf` filter graph for the startup probe, or `None` when the encoder takes
/// CPU frames directly (then a `-pix_fmt` override is applied). The suffix is
/// comma-led, so a standalone `-vf` needs a base filter or the empty leading
/// filter fails with `No such filter: ''`.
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

    /// A throwaway `/dev/dri`-style directory, unique per call so parallel tests
    /// do not collide.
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
        // Config validation and `h264_encoder` must agree — both go through
        // `from_config`.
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
        // The pipeline decodes with the same mechanism that encodes; software and
        // probe-failed encoders emit nothing.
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
        // h264_vaapi takes only hardware surfaces, so CPU frames must be
        // uploaded; NVENC takes CPU frames directly.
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
        // The suffix is comma-led for the ladder, so standalone it needs a base
        // filter, else `No such filter: ''`.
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

    // ── Output video codec selection ──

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
        // Disabled hardware: h264 → software; hevc/av1 → None, so the caller
        // falls back to the H.264 ladder.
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
        // Auto-detect (`none`) behaves the same: h264 → software, else None.
        assert_eq!(
            ladder_encoder_for(OutputCodec::H264, &sel("none", true)),
            Some(LadderEncoder::software())
        );
        assert_eq!(
            ladder_encoder_for(OutputCodec::Hevc, &sel("none", true)),
            None
        );
        // Vulkan is decode-only, so even h264 is None — the caller decides the
        // software fallback.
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
        // `h264_encoder` always yields an encoder — software when nothing else
        // applies — and never None.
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
        // After auto-detect the config device id is still "none", so the binary
        // resolves the codec against the detected mechanism through here.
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
        // VAAPI (iGPU) first, then NVENC, QSV, V4L2M2M; each must map to a real
        // H.264 encoder.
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
        // Everything else is excluded — NVIDIA proprietary (its path is NVENC),
        // Raspberry Pi (v4l2m2m), mobile GPUs. Unknown never means VAAPI.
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

        // Auto decode must inherit the encode DEVICE too, not just the mechanism:
        // device 0 lands trickplay on the wrong GPU in multi-GPU VAAPI setups.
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
        // The dropdown's index must resolve back to the exact node the entry was
        // built from, keeping the UI pick and the runtime ffmpeg device in sync.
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
        // `resolve_vaapi_node` indexes a caller-provided list as-is (the scanner
        // sorts first). An out-of-range index clamps to the last node.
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
        // The fingerprint always carries an `nvidia:` component and must be
        // deterministic across calls, since the circuit-breaker compares it to
        // detect a device change.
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
        // With nothing to probe, the disabled/software cases report "capable"
        // rather than failing closed.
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
