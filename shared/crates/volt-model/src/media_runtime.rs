use serde::{Deserialize, Serialize};

fn default_hardware_decoding_codecs() -> Vec<String> {
    vec!["h264".to_string(), "hevc".to_string(), "vc1".to_string()]
}

const fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaRuntimeState {
    Ready,
    Degraded,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaBackendKind {
    FfprobeProcess,
    FfmpegProcess,
    RustInProcess,
    Unconfigured,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaHardwareAcceleration {
    None,
    Amf,
    Qsv,
    Nvenc,
    V4l2m2m,
    Vaapi,
    VideoToolbox,
    Rkmpp,
}

impl MediaHardwareAcceleration {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Amf => "amf",
            Self::Qsv => "qsv",
            Self::Nvenc => "nvenc",
            Self::V4l2m2m => "v4l2m2m",
            Self::Vaapi => "vaapi",
            Self::VideoToolbox => "videotoolbox",
            Self::Rkmpp => "rkmpp",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct MediaBackendCapabilities {
    pub can_probe_sources: bool,
    pub can_extract_embedded_text_subtitles: bool,
    pub can_hls_remux: bool,
    pub can_hls_transcode: bool,
    pub can_hardware_accelerate_hls_transcode: bool,
    pub can_tonemap_hdr_to_sdr: bool,
    #[serde(default)]
    pub can_software_tonemap_hdr_to_sdr: bool,
    pub supported_hardware_accelerations: Vec<MediaHardwareAcceleration>,
    pub supported_hardware_decoders: Vec<String>,
    pub supported_hardware_filters: Vec<String>,
    #[serde(default)]
    pub supported_software_filters: Vec<String>,
    pub supported_hls_transcode_video_codecs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaBackendStatus {
    pub state: MediaRuntimeState,
    pub backend_kind: MediaBackendKind,
    pub binary_path: Option<String>,
    pub version: Option<String>,
    pub hardware_acceleration: MediaHardwareAcceleration,
    pub capabilities: MediaBackendCapabilities,
    pub last_error_summary: Option<String>,
}

impl Default for MediaBackendStatus {
    fn default() -> Self {
        Self {
            state: MediaRuntimeState::Unavailable,
            backend_kind: MediaBackendKind::Unconfigured,
            binary_path: None,
            version: None,
            hardware_acceleration: MediaHardwareAcceleration::None,
            capabilities: MediaBackendCapabilities::default(),
            last_error_summary: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaRuntimeStatus {
    pub state: MediaRuntimeState,
    pub last_validated_at_ms: u64,
    pub probe: MediaBackendStatus,
    pub subtitle_artifacts: MediaBackendStatus,
    pub stream_worker: MediaBackendStatus,
}

impl Default for MediaRuntimeStatus {
    fn default() -> Self {
        Self {
            state: MediaRuntimeState::Unavailable,
            last_validated_at_ms: 0,
            probe: MediaBackendStatus::default(),
            subtitle_artifacts: MediaBackendStatus::default(),
            stream_worker: MediaBackendStatus::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HardwareAccelerationPolicyMode {
    Automatic,
    SoftwareOnly,
    ForceStack,
}

impl HardwareAccelerationPolicyMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Automatic => "automatic",
            Self::SoftwareOnly => "software_only",
            Self::ForceStack => "force_stack",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HardwareAccelerationStackKind {
    Qsv,
    Vaapi,
    Nvenc,
    Amf,
    V4l2m2m,
    Videotoolbox,
    Rkmpp,
}

impl HardwareAccelerationStackKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Qsv => "qsv",
            Self::Vaapi => "vaapi",
            Self::Nvenc => "nvenc",
            Self::Amf => "amf",
            Self::V4l2m2m => "v4l2m2m",
            Self::Videotoolbox => "videotoolbox",
            Self::Rkmpp => "rkmpp",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Qsv => "Intel Quick Sync",
            Self::Vaapi => "VAAPI",
            Self::Nvenc => "NVIDIA NVENC",
            Self::Amf => "AMD AMF",
            Self::V4l2m2m => "Video4Linux2 V4L2M2M",
            Self::Videotoolbox => "Apple VideoToolbox",
            Self::Rkmpp => "Rockchip RKMPP",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HardwareAccelerationExecutionMode {
    FullHardware,
    EncodeOnlyHybrid,
    SoftwareOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HardwareAccelerationValidationState {
    Pending,
    Validated,
    Degraded,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HardwareAccelerationSelectionReason {
    PolicySoftwareOnly,
    AutomaticValidationPending,
    AutomaticPersistedRecommendation,
    AutomaticHighestRankedValidated,
    ForcedStackSelected,
    ForcedStackUnavailable,
    ForcedStackQuarantined,
    ForcedStackAtCapacity,
    UnsupportedRequirements,
    StackQuarantined,
    StackAtCapacity,
    NoValidatedHardwareStack,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HardwareDecodeProfileKey {
    #[serde(alias = "h264_8bit")]
    H2648Bit,
    #[serde(alias = "hevc_8bit")]
    Hevc8Bit,
    #[serde(alias = "hevc_10bit")]
    Hevc10Bit,
    #[serde(alias = "vp9_profile0_8bit")]
    Vp9Profile08Bit,
    #[serde(alias = "av1_main_8bit")]
    Av1Main8Bit,
}

impl HardwareDecodeProfileKey {
    pub const fn all() -> [Self; 5] {
        [
            Self::H2648Bit,
            Self::Hevc8Bit,
            Self::Hevc10Bit,
            Self::Vp9Profile08Bit,
            Self::Av1Main8Bit,
        ]
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::H2648Bit => "h264_8bit",
            Self::Hevc8Bit => "hevc_8bit",
            Self::Hevc10Bit => "hevc_10bit",
            Self::Vp9Profile08Bit => "vp9_profile0_8bit",
            Self::Av1Main8Bit => "av1_main_8bit",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::H2648Bit => "H.264 8-bit",
            Self::Hevc8Bit => "HEVC 8-bit",
            Self::Hevc10Bit => "HEVC 10-bit",
            Self::Vp9Profile08Bit => "VP9 Profile 0 8-bit",
            Self::Av1Main8Bit => "AV1 Main 8-bit",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscodeRequirements {
    pub source_video_codec: Option<String>,
    pub source_width: Option<u32>,
    pub source_height: Option<u32>,
    pub source_bit_depth: Option<u32>,
    #[serde(default)]
    pub source_profile: Option<String>,
    #[serde(default)]
    pub source_pixel_format: Option<String>,
    pub needs_resize: bool,
    pub needs_burn_in: bool,
    pub needs_tonemap: bool,
    pub needs_deinterlace: bool,
    pub target_video_codec: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscodeExecutionPath {
    pub mode: HardwareAccelerationExecutionMode,
    pub stack_kind: Option<HardwareAccelerationStackKind>,
    pub device_name: Option<String>,
    pub device_path: Option<String>,
}

impl TranscodeExecutionPath {
    pub fn software() -> Self {
        Self {
            mode: HardwareAccelerationExecutionMode::SoftwareOnly,
            stack_kind: None,
            device_name: None,
            device_path: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareAccelerationHostDevice {
    pub id: String,
    pub display_name: String,
    pub render_node: Option<String>,
    pub driver: Option<String>,
    pub stacks: Vec<HardwareAccelerationStackKind>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareDecodeProfileStatus {
    pub profile_key: HardwareDecodeProfileKey,
    pub validation_state: HardwareAccelerationValidationState,
    pub full_hardware_supported: bool,
    pub last_validated_at_ms: Option<u64>,
    pub last_error_summary: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareAccelerationStackStatus {
    pub stack_kind: HardwareAccelerationStackKind,
    pub validation_state: HardwareAccelerationValidationState,
    pub applicable: bool,
    pub device_name: Option<String>,
    pub device_path: Option<String>,
    pub supports_full_hardware: bool,
    pub supports_encode_only_hybrid: bool,
    pub supports_h264_encode: bool,
    #[serde(default)]
    pub supports_hevc_encode: bool,
    #[serde(default)]
    pub supports_av1_encode: bool,
    pub supports_resize: bool,
    #[serde(default)]
    pub supports_hdr_tonemap: bool,
    #[serde(default)]
    pub supports_deinterlace: bool,
    pub active_workers: u32,
    pub soft_limit: Option<u32>,
    pub at_capacity: bool,
    pub quarantine_until_ms: Option<u64>,
    pub last_validated_at_ms: Option<u64>,
    pub recent_startup_failures: u32,
    pub last_error_summary: Option<String>,
    #[serde(default)]
    pub decode_profiles: Vec<HardwareDecodeProfileStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareAccelerationRecommendation {
    pub execution_path: TranscodeExecutionPath,
    pub selection_reason: HardwareAccelerationSelectionReason,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareAccelerationDecodePolicy {
    #[serde(default = "default_hardware_decoding_codecs")]
    pub hardware_decoding_codecs: Vec<String>,
    #[serde(default = "default_true")]
    pub enable_decoding_color_depth_10_hevc: bool,
    #[serde(default = "default_true")]
    pub enable_decoding_color_depth_10_vp9: bool,
    #[serde(default)]
    pub enable_decoding_color_depth_10_hevc_rext: bool,
    #[serde(default)]
    pub enable_decoding_color_depth_12_hevc_rext: bool,
}

impl Default for HardwareAccelerationDecodePolicy {
    fn default() -> Self {
        Self {
            hardware_decoding_codecs: default_hardware_decoding_codecs(),
            enable_decoding_color_depth_10_hevc: true,
            enable_decoding_color_depth_10_vp9: true,
            enable_decoding_color_depth_10_hevc_rext: false,
            enable_decoding_color_depth_12_hevc_rext: false,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EncodingProfile {
    #[default]
    Normal,
    Performance,
    Quality,
}

impl EncodingProfile {
    pub fn as_str(self) -> &'static str {
        match self { Self::Normal => "normal", Self::Performance => "performance", Self::Quality => "quality" }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareAccelerationStatus {
    #[serde(default)]
    pub encoding_profile: EncodingProfile,
    pub state: MediaRuntimeState,
    pub policy_mode: HardwareAccelerationPolicyMode,
    pub forced_stack_kind: Option<HardwareAccelerationStackKind>,
    #[serde(default)]
    pub decode_policy: HardwareAccelerationDecodePolicy,
    pub host_fingerprint: String,
    pub ffmpeg_binary_path: Option<String>,
    pub ffmpeg_version: Option<String>,
    #[serde(default)]
    pub fixture_bundle_version: Option<String>,
    #[serde(default)]
    pub fixture_bundle_digest: Option<String>,
    pub last_completed_validation_at_ms: Option<u64>,
    pub validation_in_progress: bool,
    pub host_devices: Vec<HardwareAccelerationHostDevice>,
    pub stacks: Vec<HardwareAccelerationStackStatus>,
    pub recommendation: HardwareAccelerationRecommendation,
}

impl Default for HardwareAccelerationStatus {
    fn default() -> Self {
        Self {
            encoding_profile: EncodingProfile::Normal,
            state: MediaRuntimeState::Unavailable,
            policy_mode: HardwareAccelerationPolicyMode::Automatic,
            forced_stack_kind: None,
            decode_policy: HardwareAccelerationDecodePolicy::default(),
            host_fingerprint: "unknown".to_string(),
            ffmpeg_binary_path: None,
            ffmpeg_version: None,
            fixture_bundle_version: None,
            fixture_bundle_digest: None,
            last_completed_validation_at_ms: None,
            validation_in_progress: false,
            host_devices: Vec::new(),
            stacks: Vec::new(),
            recommendation: HardwareAccelerationRecommendation {
                execution_path: TranscodeExecutionPath::software(),
                selection_reason: HardwareAccelerationSelectionReason::NoValidatedHardwareStack,
                summary: "VOLT is using software transcoding because no validated hardware stack is available."
                    .to_string(),
            },
        }
    }
}
