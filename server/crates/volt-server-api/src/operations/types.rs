use async_graphql::{Enum, InputObject, SimpleObject};

use volt_model::media_runtime::{
    HardwareAccelerationDecodePolicy, HardwareAccelerationExecutionMode,
    HardwareAccelerationHostDevice, HardwareAccelerationPolicyMode,
    HardwareAccelerationRecommendation, HardwareAccelerationSelectionReason,
    HardwareAccelerationStackKind, HardwareAccelerationStackStatus, HardwareAccelerationStatus,
    HardwareAccelerationValidationState, HardwareDecodeProfileKey, HardwareDecodeProfileStatus,
    MediaBackendCapabilities, MediaBackendKind, MediaBackendStatus, MediaHardwareAcceleration,
    MediaRuntimeState, MediaRuntimeStatus, TranscodeExecutionPath,
};
use volt_server_core::operations::model::{
    HistoryResolution, OperationsDashboard, OperationsHealthSnapshot, OperationsHistoryInput,
    RequestHistory, RequestHistoryPoint, RequestSnapshot, ResourceHistory, ResourceHistoryPoint,
    PlayStatistics, PlayStatisticsDay, PlayStatisticsEntry, ResourceSnapshot, StreamingSnapshot,
    UploadHistoryPoint, ViewerHistoryPage, ViewerOverview, ViewingSession,
};
use volt_server_core::retention::model::EventLogStats;

use crate::long::Long;

#[derive(Debug, Clone, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct OperationsHistoryInputType {
    pub start_ms: Option<Long>,
    pub end_ms: Option<Long>,
}

impl From<OperationsHistoryInputType> for OperationsHistoryInput {
    fn from(value: OperationsHistoryInputType) -> Self {
        Self {
            start_ms: value.start_ms.map(|value| value.0),
            end_ms: value.end_ms.map(|value| value.0),
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum HistoryResolutionType {
    Minute,
    Hour,
}

impl From<HistoryResolution> for HistoryResolutionType {
    fn from(value: HistoryResolution) -> Self {
        match value {
            HistoryResolution::Minute => Self::Minute,
            HistoryResolution::Hour => Self::Hour,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct ResourceSnapshotType {
    pub cpu_percent: f64,
    pub volt_cpu_percent: Option<f64>,
    pub volt_memory_used_bytes: Option<Long>,
    pub memory_used_bytes: Long,
    pub memory_total_bytes: Long,
    pub disk_used_bytes: Long,
    pub disk_total_bytes: Long,
    pub rx_bytes_per_sec: f64,
    pub tx_bytes_per_sec: f64,
}

impl From<ResourceSnapshot> for ResourceSnapshotType {
    fn from(value: ResourceSnapshot) -> Self {
        Self {
            cpu_percent: value.cpu_percent,
            volt_cpu_percent: value.volt_cpu_percent,
            volt_memory_used_bytes: value.volt_memory_used_bytes.map(Long),
            memory_used_bytes: Long(value.memory_used_bytes),
            memory_total_bytes: Long(value.memory_total_bytes),
            disk_used_bytes: Long(value.disk_used_bytes),
            disk_total_bytes: Long(value.disk_total_bytes),
            rx_bytes_per_sec: value.rx_bytes_per_sec,
            tx_bytes_per_sec: value.tx_bytes_per_sec,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct RequestSnapshotType {
    pub requests_per_minute: f64,
    pub errors_per_minute: f64,
    pub p50_duration_ms: f64,
    pub p95_duration_ms: f64,
}

impl From<RequestSnapshot> for RequestSnapshotType {
    fn from(value: RequestSnapshot) -> Self {
        Self {
            requests_per_minute: value.requests_per_minute,
            errors_per_minute: value.errors_per_minute,
            p50_duration_ms: value.p50_duration_ms,
            p95_duration_ms: value.p95_duration_ms,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct OperationsHealthSnapshotType {
    pub database_ok: bool,
    pub sampler_healthy: bool,
    pub exporter_enabled: bool,
    pub last_sampler_error_at_ms: Option<Long>,
    pub last_successful_flush_at_ms: Option<Long>,
}

impl From<OperationsHealthSnapshot> for OperationsHealthSnapshotType {
    fn from(value: OperationsHealthSnapshot) -> Self {
        Self {
            database_ok: value.database_ok,
            sampler_healthy: value.sampler_healthy,
            exporter_enabled: value.exporter_enabled,
            last_sampler_error_at_ms: value.last_sampler_error_at_ms.map(Long),
            last_successful_flush_at_ms: value.last_successful_flush_at_ms.map(Long),
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct StreamingSnapshotType {
    pub active_direct_file_sessions: u64,
    pub active_hls_remux_sessions: u64,
    pub active_hls_transcode_sessions: u64,
    pub active_hls_workers: u64,
    pub worker_limit: u64,
    pub workspace_usage_bytes: Long,
    pub workspace_budget_bytes: Long,
    pub hls_worker_ready_latency_ms: f64,
    pub transcode_starts_total: u64,
    pub transcode_failures_total: u64,
    pub seek_restarts_total: u64,
    pub seek_artifacts_ready: u64,
    pub seek_artifacts_pending: u64,
    pub seek_artifacts_failed: u64,
    pub seek_artifact_failures_total: u64,
    pub worker_capacity_rejections_total: u64,
    pub subtitle_artifact_failures_total: u64,
    pub hls_workspace_cleanups_total: u64,
}

impl From<StreamingSnapshot> for StreamingSnapshotType {
    fn from(value: StreamingSnapshot) -> Self {
        Self {
            active_direct_file_sessions: value.active_direct_file_sessions,
            active_hls_remux_sessions: value.active_hls_remux_sessions,
            active_hls_transcode_sessions: value.active_hls_transcode_sessions,
            active_hls_workers: value.active_hls_workers,
            worker_limit: value.worker_limit,
            workspace_usage_bytes: Long(value.workspace_usage_bytes),
            workspace_budget_bytes: Long(value.workspace_budget_bytes),
            hls_worker_ready_latency_ms: value.hls_worker_ready_latency_ms,
            transcode_starts_total: value.transcode_starts_total,
            transcode_failures_total: value.transcode_failures_total,
            seek_restarts_total: value.seek_restarts_total,
            seek_artifacts_ready: value.seek_artifacts_ready,
            seek_artifacts_pending: value.seek_artifacts_pending,
            seek_artifacts_failed: value.seek_artifacts_failed,
            seek_artifact_failures_total: value.seek_artifact_failures_total,
            worker_capacity_rejections_total: value.worker_capacity_rejections_total,
            subtitle_artifact_failures_total: value.subtitle_artifact_failures_total,
            hls_workspace_cleanups_total: value.hls_workspace_cleanups_total,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct OperationsDashboardType {
    pub generated_at_ms: Long,
    pub resources: ResourceSnapshotType,
    pub requests: RequestSnapshotType,
    pub health: OperationsHealthSnapshotType,
    pub streaming: StreamingSnapshotType,
}

impl From<OperationsDashboard> for OperationsDashboardType {
    fn from(value: OperationsDashboard) -> Self {
        Self {
            generated_at_ms: Long(value.generated_at_ms),
            resources: value.resources.into(),
            requests: value.requests.into(),
            health: value.health.into(),
            streaming: value.streaming.into(),
        }
    }
}

/// Health of the SMG metadata provider. Never exposes key material or the secret.
#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct MetadataProviderStatusType {
    pub provider: String,
    /// One of `unconfigured`, `registration_secret_missing`, `not_enrolled`,
    /// `enrolled`, `enrollment_failed`.
    pub state: String,
    pub healthy: bool,
    pub base_url_configured: bool,
    pub registration_secret_embedded: bool,
    pub enrolled: bool,
    pub last_registration_attempt_at_ms: Option<Long>,
    pub last_registration_error_code: Option<String>,
    pub last_registration_error_summary: Option<String>,
    pub message: String,
}

impl From<volt_server_core::metadata::smg::MetadataProviderStatus> for MetadataProviderStatusType {
    fn from(value: volt_server_core::metadata::smg::MetadataProviderStatus) -> Self {
        Self {
            provider: value.provider,
            state: value.state.as_str().to_string(),
            healthy: value.state.is_healthy(),
            base_url_configured: value.base_url_configured,
            registration_secret_embedded: value.registration_secret_embedded,
            enrolled: value.enrolled,
            last_registration_attempt_at_ms: value.last_registration_attempt_at_ms.map(Long),
            last_registration_error_code: value.last_registration_error_code,
            last_registration_error_summary: value.last_registration_error_summary,
            message: value.message,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct EventLogStatsType {
    pub retained_event_count: u64,
    pub oldest_retained_sequence: Option<Long>,
    pub oldest_retained_occurred_at_ms: Option<Long>,
    pub newest_retained_sequence: Option<Long>,
    pub newest_retained_occurred_at_ms: Option<Long>,
    pub next_live_sequence: Long,
    pub database_file_size_bytes: Long,
}

impl From<EventLogStats> for EventLogStatsType {
    fn from(value: EventLogStats) -> Self {
        Self {
            retained_event_count: value.retained_event_count,
            oldest_retained_sequence: value.oldest_retained_sequence.map(Long),
            oldest_retained_occurred_at_ms: value.oldest_retained_occurred_at_ms.map(Long),
            newest_retained_sequence: value.newest_retained_sequence.map(Long),
            newest_retained_occurred_at_ms: value.newest_retained_occurred_at_ms.map(Long),
            next_live_sequence: Long(value.next_live_sequence),
            database_file_size_bytes: Long(value.database_file_size_bytes),
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct ResourceHistoryPointType {
    pub occurred_at_ms: Long,
    pub cpu_percent: f64,
    pub volt_cpu_percent: Option<f64>,
    pub volt_memory_used_bytes: Option<Long>,
    pub memory_used_bytes: Long,
    pub memory_total_bytes: Long,
    pub disk_used_bytes: Long,
    pub disk_total_bytes: Long,
    pub rx_bytes_per_sec: f64,
    pub tx_bytes_per_sec: f64,
}

impl From<ResourceHistoryPoint> for ResourceHistoryPointType {
    fn from(value: ResourceHistoryPoint) -> Self {
        Self {
            occurred_at_ms: Long(value.occurred_at_ms),
            cpu_percent: value.cpu_percent,
            volt_cpu_percent: value.volt_cpu_percent,
            volt_memory_used_bytes: value.volt_memory_used_bytes.map(Long),
            memory_used_bytes: Long(value.memory_used_bytes),
            memory_total_bytes: Long(value.memory_total_bytes),
            disk_used_bytes: Long(value.disk_used_bytes),
            disk_total_bytes: Long(value.disk_total_bytes),
            rx_bytes_per_sec: value.rx_bytes_per_sec,
            tx_bytes_per_sec: value.tx_bytes_per_sec,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct ResourceHistoryType {
    pub resolution: HistoryResolutionType,
    pub points: Vec<ResourceHistoryPointType>,
}

impl From<ResourceHistory> for ResourceHistoryType {
    fn from(value: ResourceHistory) -> Self {
        Self {
            resolution: value.resolution.into(),
            points: value.points.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct RequestHistoryPointType {
    pub occurred_at_ms: Long,
    pub request_count: u64,
    pub error_count: u64,
    pub average_duration_ms: f64,
    pub min_duration_ms: f64,
    pub max_duration_ms: f64,
}

impl From<RequestHistoryPoint> for RequestHistoryPointType {
    fn from(value: RequestHistoryPoint) -> Self {
        Self {
            occurred_at_ms: Long(value.occurred_at_ms),
            request_count: value.request_count,
            error_count: value.error_count,
            average_duration_ms: value.average_duration_ms,
            min_duration_ms: value.min_duration_ms,
            max_duration_ms: value.max_duration_ms,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct RequestHistoryType {
    pub resolution: HistoryResolutionType,
    pub points: Vec<RequestHistoryPointType>,
}

impl From<RequestHistory> for RequestHistoryType {
    fn from(value: RequestHistory) -> Self {
        Self {
            resolution: value.resolution.into(),
            points: value.points.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum MediaRuntimeStateType {
    Ready,
    Degraded,
    Unavailable,
}

impl From<MediaRuntimeState> for MediaRuntimeStateType {
    fn from(value: MediaRuntimeState) -> Self {
        match value {
            MediaRuntimeState::Ready => Self::Ready,
            MediaRuntimeState::Degraded => Self::Degraded,
            MediaRuntimeState::Unavailable => Self::Unavailable,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum MediaBackendKindType {
    FfprobeProcess,
    FfmpegProcess,
    RustInProcess,
    Unconfigured,
}

impl From<MediaBackendKind> for MediaBackendKindType {
    fn from(value: MediaBackendKind) -> Self {
        match value {
            MediaBackendKind::FfprobeProcess => Self::FfprobeProcess,
            MediaBackendKind::FfmpegProcess => Self::FfmpegProcess,
            MediaBackendKind::RustInProcess => Self::RustInProcess,
            MediaBackendKind::Unconfigured => Self::Unconfigured,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum MediaHardwareAccelerationType {
    None,
    Amf,
    Qsv,
    Nvenc,
    V4l2m2m,
    Vaapi,
    VideoToolbox,
    Rkmpp,
}

impl From<MediaHardwareAcceleration> for MediaHardwareAccelerationType {
    fn from(value: MediaHardwareAcceleration) -> Self {
        match value {
            MediaHardwareAcceleration::None => Self::None,
            MediaHardwareAcceleration::Amf => Self::Amf,
            MediaHardwareAcceleration::Qsv => Self::Qsv,
            MediaHardwareAcceleration::Nvenc => Self::Nvenc,
            MediaHardwareAcceleration::V4l2m2m => Self::V4l2m2m,
            MediaHardwareAcceleration::Vaapi => Self::Vaapi,
            MediaHardwareAcceleration::VideoToolbox => Self::VideoToolbox,
            MediaHardwareAcceleration::Rkmpp => Self::Rkmpp,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct MediaBackendCapabilitiesType {
    pub can_probe_sources: bool,
    pub can_extract_embedded_text_subtitles: bool,
    pub can_hls_remux: bool,
    pub can_hls_transcode: bool,
    pub can_hardware_accelerate_hls_transcode: bool,
    pub supported_hardware_accelerations: Vec<MediaHardwareAccelerationType>,
}

impl From<MediaBackendCapabilities> for MediaBackendCapabilitiesType {
    fn from(value: MediaBackendCapabilities) -> Self {
        Self {
            can_probe_sources: value.can_probe_sources,
            can_extract_embedded_text_subtitles: value.can_extract_embedded_text_subtitles,
            can_hls_remux: value.can_hls_remux,
            can_hls_transcode: value.can_hls_transcode,
            can_hardware_accelerate_hls_transcode: value.can_hardware_accelerate_hls_transcode,
            supported_hardware_accelerations: value
                .supported_hardware_accelerations
                .into_iter()
                .map(MediaHardwareAccelerationType::from)
                .collect(),
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct MediaBackendStatusType {
    pub state: MediaRuntimeStateType,
    pub backend_kind: MediaBackendKindType,
    pub binary_path: Option<String>,
    pub version: Option<String>,
    pub hardware_acceleration: MediaHardwareAccelerationType,
    pub capabilities: MediaBackendCapabilitiesType,
    pub last_error_summary: Option<String>,
}

impl From<MediaBackendStatus> for MediaBackendStatusType {
    fn from(value: MediaBackendStatus) -> Self {
        Self {
            state: value.state.into(),
            backend_kind: value.backend_kind.into(),
            binary_path: value.binary_path,
            version: value.version,
            hardware_acceleration: value.hardware_acceleration.into(),
            capabilities: value.capabilities.into(),
            last_error_summary: value.last_error_summary,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct MediaRuntimeStatusType {
    pub state: MediaRuntimeStateType,
    pub last_validated_at_ms: Long,
    pub probe: MediaBackendStatusType,
    pub subtitle_artifacts: MediaBackendStatusType,
    pub stream_worker: MediaBackendStatusType,
}

impl From<MediaRuntimeStatus> for MediaRuntimeStatusType {
    fn from(value: MediaRuntimeStatus) -> Self {
        Self {
            state: value.state.into(),
            last_validated_at_ms: Long(value.last_validated_at_ms),
            probe: value.probe.into(),
            subtitle_artifacts: value.subtitle_artifacts.into(),
            stream_worker: value.stream_worker.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum HardwareAccelerationPolicyModeType {
    Automatic,
    SoftwareOnly,
    ForceStack,
}

impl From<HardwareAccelerationPolicyMode> for HardwareAccelerationPolicyModeType {
    fn from(value: HardwareAccelerationPolicyMode) -> Self {
        match value {
            HardwareAccelerationPolicyMode::Automatic => Self::Automatic,
            HardwareAccelerationPolicyMode::SoftwareOnly => Self::SoftwareOnly,
            HardwareAccelerationPolicyMode::ForceStack => Self::ForceStack,
        }
    }
}

impl From<HardwareAccelerationPolicyModeType> for HardwareAccelerationPolicyMode {
    fn from(value: HardwareAccelerationPolicyModeType) -> Self {
        match value {
            HardwareAccelerationPolicyModeType::Automatic => Self::Automatic,
            HardwareAccelerationPolicyModeType::SoftwareOnly => Self::SoftwareOnly,
            HardwareAccelerationPolicyModeType::ForceStack => Self::ForceStack,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum HardwareAccelerationStackKindType {
    Qsv,
    Vaapi,
    Nvenc,
    Amf,
    V4l2m2m,
    Videotoolbox,
    Rkmpp,
}

impl From<HardwareAccelerationStackKind> for HardwareAccelerationStackKindType {
    fn from(value: HardwareAccelerationStackKind) -> Self {
        match value {
            HardwareAccelerationStackKind::Qsv => Self::Qsv,
            HardwareAccelerationStackKind::Vaapi => Self::Vaapi,
            HardwareAccelerationStackKind::Nvenc => Self::Nvenc,
            HardwareAccelerationStackKind::Amf => Self::Amf,
            HardwareAccelerationStackKind::V4l2m2m => Self::V4l2m2m,
            HardwareAccelerationStackKind::Videotoolbox => Self::Videotoolbox,
            HardwareAccelerationStackKind::Rkmpp => Self::Rkmpp,
        }
    }
}

impl From<HardwareAccelerationStackKindType> for HardwareAccelerationStackKind {
    fn from(value: HardwareAccelerationStackKindType) -> Self {
        match value {
            HardwareAccelerationStackKindType::Qsv => Self::Qsv,
            HardwareAccelerationStackKindType::Vaapi => Self::Vaapi,
            HardwareAccelerationStackKindType::Nvenc => Self::Nvenc,
            HardwareAccelerationStackKindType::Amf => Self::Amf,
            HardwareAccelerationStackKindType::V4l2m2m => Self::V4l2m2m,
            HardwareAccelerationStackKindType::Videotoolbox => Self::Videotoolbox,
            HardwareAccelerationStackKindType::Rkmpp => Self::Rkmpp,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum HardwareAccelerationExecutionModeType {
    FullHardware,
    EncodeOnlyHybrid,
    SoftwareOnly,
}

impl From<HardwareAccelerationExecutionMode> for HardwareAccelerationExecutionModeType {
    fn from(value: HardwareAccelerationExecutionMode) -> Self {
        match value {
            HardwareAccelerationExecutionMode::FullHardware => Self::FullHardware,
            HardwareAccelerationExecutionMode::EncodeOnlyHybrid => Self::EncodeOnlyHybrid,
            HardwareAccelerationExecutionMode::SoftwareOnly => Self::SoftwareOnly,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum HardwareAccelerationValidationStateType {
    Pending,
    Validated,
    Degraded,
    Unavailable,
}

impl From<HardwareAccelerationValidationState> for HardwareAccelerationValidationStateType {
    fn from(value: HardwareAccelerationValidationState) -> Self {
        match value {
            HardwareAccelerationValidationState::Pending => Self::Pending,
            HardwareAccelerationValidationState::Validated => Self::Validated,
            HardwareAccelerationValidationState::Degraded => Self::Degraded,
            HardwareAccelerationValidationState::Unavailable => Self::Unavailable,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum HardwareAccelerationSelectionReasonType {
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

impl From<HardwareAccelerationSelectionReason> for HardwareAccelerationSelectionReasonType {
    fn from(value: HardwareAccelerationSelectionReason) -> Self {
        match value {
            HardwareAccelerationSelectionReason::PolicySoftwareOnly => Self::PolicySoftwareOnly,
            HardwareAccelerationSelectionReason::AutomaticValidationPending => {
                Self::AutomaticValidationPending
            }
            HardwareAccelerationSelectionReason::AutomaticPersistedRecommendation => {
                Self::AutomaticPersistedRecommendation
            }
            HardwareAccelerationSelectionReason::AutomaticHighestRankedValidated => {
                Self::AutomaticHighestRankedValidated
            }
            HardwareAccelerationSelectionReason::ForcedStackSelected => Self::ForcedStackSelected,
            HardwareAccelerationSelectionReason::ForcedStackUnavailable => {
                Self::ForcedStackUnavailable
            }
            HardwareAccelerationSelectionReason::ForcedStackQuarantined => {
                Self::ForcedStackQuarantined
            }
            HardwareAccelerationSelectionReason::ForcedStackAtCapacity => {
                Self::ForcedStackAtCapacity
            }
            HardwareAccelerationSelectionReason::UnsupportedRequirements => {
                Self::UnsupportedRequirements
            }
            HardwareAccelerationSelectionReason::StackQuarantined => Self::StackQuarantined,
            HardwareAccelerationSelectionReason::StackAtCapacity => Self::StackAtCapacity,
            HardwareAccelerationSelectionReason::NoValidatedHardwareStack => {
                Self::NoValidatedHardwareStack
            }
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct TranscodeExecutionPathType {
    pub mode: HardwareAccelerationExecutionModeType,
    pub stack_kind: Option<HardwareAccelerationStackKindType>,
    pub device_name: Option<String>,
    pub device_path: Option<String>,
}

impl From<TranscodeExecutionPath> for TranscodeExecutionPathType {
    fn from(value: TranscodeExecutionPath) -> Self {
        Self {
            mode: value.mode.into(),
            stack_kind: value.stack_kind.map(Into::into),
            device_name: value.device_name,
            device_path: value.device_path,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum HardwareDecodeProfileKeyType {
    #[graphql(name = "H264_8BIT")]
    H2648Bit,
    #[graphql(name = "HEVC_8BIT")]
    Hevc8Bit,
    #[graphql(name = "HEVC_10BIT")]
    Hevc10Bit,
    #[graphql(name = "VP9_PROFILE0_8BIT")]
    Vp9Profile08Bit,
    #[graphql(name = "AV1_MAIN_8BIT")]
    Av1Main8Bit,
}

impl From<HardwareDecodeProfileKey> for HardwareDecodeProfileKeyType {
    fn from(value: HardwareDecodeProfileKey) -> Self {
        match value {
            HardwareDecodeProfileKey::H2648Bit => Self::H2648Bit,
            HardwareDecodeProfileKey::Hevc8Bit => Self::Hevc8Bit,
            HardwareDecodeProfileKey::Hevc10Bit => Self::Hevc10Bit,
            HardwareDecodeProfileKey::Vp9Profile08Bit => Self::Vp9Profile08Bit,
            HardwareDecodeProfileKey::Av1Main8Bit => Self::Av1Main8Bit,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct HardwareAccelerationHostDeviceType {
    pub id: String,
    pub display_name: String,
    pub render_node: Option<String>,
    pub driver: Option<String>,
    pub stacks: Vec<HardwareAccelerationStackKindType>,
}

impl From<HardwareAccelerationHostDevice> for HardwareAccelerationHostDeviceType {
    fn from(value: HardwareAccelerationHostDevice) -> Self {
        Self {
            id: value.id,
            display_name: value.display_name,
            render_node: value.render_node,
            driver: value.driver,
            stacks: value.stacks.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct HardwareDecodeProfileStatusType {
    pub profile_key: HardwareDecodeProfileKeyType,
    pub validation_state: HardwareAccelerationValidationStateType,
    pub full_hardware_supported: bool,
    pub last_validated_at_ms: Option<Long>,
    pub last_error_summary: Option<String>,
}

impl From<HardwareDecodeProfileStatus> for HardwareDecodeProfileStatusType {
    fn from(value: HardwareDecodeProfileStatus) -> Self {
        Self {
            profile_key: value.profile_key.into(),
            validation_state: value.validation_state.into(),
            full_hardware_supported: value.full_hardware_supported,
            last_validated_at_ms: value.last_validated_at_ms.map(Long),
            last_error_summary: value.last_error_summary,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct HardwareAccelerationStackStatusType {
    pub stack_kind: HardwareAccelerationStackKindType,
    pub validation_state: HardwareAccelerationValidationStateType,
    pub applicable: bool,
    pub device_name: Option<String>,
    pub device_path: Option<String>,
    pub supports_full_hardware: bool,
    pub supports_encode_only_hybrid: bool,
    pub supports_h264_encode: bool,
    pub supports_hevc_encode: bool,
    pub supports_av1_encode: bool,
    pub supports_resize: bool,
    pub supports_hdr_tonemap: bool,
    pub supports_deinterlace: bool,
    pub active_workers: u32,
    pub soft_limit: Option<u32>,
    pub at_capacity: bool,
    pub quarantine_until_ms: Option<Long>,
    pub last_validated_at_ms: Option<Long>,
    pub recent_startup_failures: u32,
    pub last_error_summary: Option<String>,
    pub decode_profiles: Vec<HardwareDecodeProfileStatusType>,
}

impl From<HardwareAccelerationStackStatus> for HardwareAccelerationStackStatusType {
    fn from(value: HardwareAccelerationStackStatus) -> Self {
        Self {
            stack_kind: value.stack_kind.into(),
            validation_state: value.validation_state.into(),
            applicable: value.applicable,
            device_name: value.device_name,
            device_path: value.device_path,
            supports_full_hardware: value.supports_full_hardware,
            supports_encode_only_hybrid: value.supports_encode_only_hybrid,
            supports_h264_encode: value.supports_h264_encode,
            supports_hevc_encode: value.supports_hevc_encode,
            supports_av1_encode: value.supports_av1_encode,
            supports_resize: value.supports_resize,
            supports_hdr_tonemap: value.supports_hdr_tonemap,
            supports_deinterlace: value.supports_deinterlace,
            active_workers: value.active_workers,
            soft_limit: value.soft_limit,
            at_capacity: value.at_capacity,
            quarantine_until_ms: value.quarantine_until_ms.map(Long),
            last_validated_at_ms: value.last_validated_at_ms.map(Long),
            recent_startup_failures: value.recent_startup_failures,
            last_error_summary: value.last_error_summary,
            decode_profiles: value.decode_profiles.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct HardwareAccelerationRecommendationType {
    pub execution_path: TranscodeExecutionPathType,
    pub selection_reason: HardwareAccelerationSelectionReasonType,
    pub summary: String,
}

impl From<HardwareAccelerationRecommendation> for HardwareAccelerationRecommendationType {
    fn from(value: HardwareAccelerationRecommendation) -> Self {
        Self {
            execution_path: value.execution_path.into(),
            selection_reason: value.selection_reason.into(),
            summary: value.summary,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct HardwareAccelerationStatusType {
    pub encoding_profile: EncodingProfileType,
    pub state: MediaRuntimeStateType,
    pub policy_mode: HardwareAccelerationPolicyModeType,
    pub forced_stack_kind: Option<HardwareAccelerationStackKindType>,
    pub decode_policy: HardwareAccelerationDecodePolicyType,
    pub host_fingerprint: String,
    pub ffmpeg_binary_path: Option<String>,
    pub ffmpeg_version: Option<String>,
    pub fixture_bundle_version: Option<String>,
    pub fixture_bundle_digest: Option<String>,
    pub last_completed_validation_at_ms: Option<Long>,
    pub validation_in_progress: bool,
    pub host_devices: Vec<HardwareAccelerationHostDeviceType>,
    pub stacks: Vec<HardwareAccelerationStackStatusType>,
    pub recommendation: HardwareAccelerationRecommendationType,
}

impl From<HardwareAccelerationStatus> for HardwareAccelerationStatusType {
    fn from(value: HardwareAccelerationStatus) -> Self {
        Self {
            encoding_profile: value.encoding_profile.into(),
            state: value.state.into(),
            policy_mode: value.policy_mode.into(),
            forced_stack_kind: value.forced_stack_kind.map(Into::into),
            decode_policy: value.decode_policy.into(),
            host_fingerprint: value.host_fingerprint,
            ffmpeg_binary_path: value.ffmpeg_binary_path,
            ffmpeg_version: value.ffmpeg_version,
            fixture_bundle_version: value.fixture_bundle_version,
            fixture_bundle_digest: value.fixture_bundle_digest,
            last_completed_validation_at_ms: value.last_completed_validation_at_ms.map(Long),
            validation_in_progress: value.validation_in_progress,
            host_devices: value.host_devices.into_iter().map(Into::into).collect(),
            stacks: value.stacks.into_iter().map(Into::into).collect(),
            recommendation: value.recommendation.into(),
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct HardwareAccelerationDecodePolicyType {
    pub hardware_decoding_codecs: Vec<String>,
    pub enable_decoding_color_depth_10_hevc: bool,
    pub enable_decoding_color_depth_10_vp9: bool,
    pub enable_decoding_color_depth_10_hevc_rext: bool,
    pub enable_decoding_color_depth_12_hevc_rext: bool,
}

impl From<HardwareAccelerationDecodePolicy> for HardwareAccelerationDecodePolicyType {
    fn from(value: HardwareAccelerationDecodePolicy) -> Self {
        Self {
            hardware_decoding_codecs: value.hardware_decoding_codecs,
            enable_decoding_color_depth_10_hevc: value.enable_decoding_color_depth_10_hevc,
            enable_decoding_color_depth_10_vp9: value.enable_decoding_color_depth_10_vp9,
            enable_decoding_color_depth_10_hevc_rext: value
                .enable_decoding_color_depth_10_hevc_rext,
            enable_decoding_color_depth_12_hevc_rext: value
                .enable_decoding_color_depth_12_hevc_rext,
        }
    }
}

#[derive(Debug, Clone, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct HardwareAccelerationDecodePolicyInputType {
    pub hardware_decoding_codecs: Vec<String>,
    pub enable_decoding_color_depth_10_hevc: bool,
    pub enable_decoding_color_depth_10_vp9: bool,
    pub enable_decoding_color_depth_10_hevc_rext: bool,
    pub enable_decoding_color_depth_12_hevc_rext: bool,
}

impl From<HardwareAccelerationDecodePolicyInputType> for HardwareAccelerationDecodePolicy {
    fn from(value: HardwareAccelerationDecodePolicyInputType) -> Self {
        Self {
            hardware_decoding_codecs: value.hardware_decoding_codecs,
            enable_decoding_color_depth_10_hevc: value.enable_decoding_color_depth_10_hevc,
            enable_decoding_color_depth_10_vp9: value.enable_decoding_color_depth_10_vp9,
            enable_decoding_color_depth_10_hevc_rext: value
                .enable_decoding_color_depth_10_hevc_rext,
            enable_decoding_color_depth_12_hevc_rext: value
                .enable_decoding_color_depth_12_hevc_rext,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum EncodingProfileType { Normal, Performance, Quality }

impl From<volt_model::media_runtime::EncodingProfile> for EncodingProfileType {
    fn from(value: volt_model::media_runtime::EncodingProfile) -> Self {
        use volt_model::media_runtime::EncodingProfile;
        match value { EncodingProfile::Normal => Self::Normal, EncodingProfile::Performance => Self::Performance, EncodingProfile::Quality => Self::Quality }
    }
}
impl From<EncodingProfileType> for volt_model::media_runtime::EncodingProfile {
    fn from(value: EncodingProfileType) -> Self {
        match value { EncodingProfileType::Normal => Self::Normal, EncodingProfileType::Performance => Self::Performance, EncodingProfileType::Quality => Self::Quality }
    }
}

#[derive(Debug, Clone, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct SetHardwareAccelerationPolicyInputType {
    pub encoding_profile: Option<EncodingProfileType>,
    pub policy_mode: HardwareAccelerationPolicyModeType,
    pub forced_stack_kind: Option<HardwareAccelerationStackKindType>,
    pub decode_policy: Option<HardwareAccelerationDecodePolicyInputType>,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum OperationsEventKindType {
    HardwareAccelerationPolicyChanged,
    HardwareAccelerationRevalidated,
}

#[derive(Debug, Clone, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct OperationsEventFilterInput {
    pub event_kinds: Option<Vec<OperationsEventKindType>>,
}

#[derive(Debug, Clone, Default, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct OperationsEventHistoryInputType {
    pub after_sequence: Option<Long>,
    pub limit: Option<i32>,
    pub filter: Option<OperationsEventFilterInput>,
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct OperationsEventType {
    pub sequence: Long,
    pub occurred_at_ms: Long,
    pub event_kind: OperationsEventKindType,
    pub hardware_acceleration_status: HardwareAccelerationStatusType,
}

// The types below replace answers that used to be plain JSON. Each conversion names every
// field of the core's type, so a field added there does not compile until it is added here.

/// One playback, running or finished.
#[derive(Debug, Clone, SimpleObject)]
#[graphql(name = "ViewingSession")]
pub struct ViewingSessionType {
    pub id: String,
    pub user_id: String,
    pub user_name: String,
    pub device_name: String,
    pub platform: String,
    pub title: String,
    /// `direct_file`, `hls_remux` or `hls_transcode`.
    pub mode: String,
    pub state: String,
    pub position_ms: u64,
    pub runtime_ms: Option<u64>,
    pub started_at_ms: Long,
    pub updated_at_ms: Long,
    pub active: bool,
}

impl From<ViewingSession> for ViewingSessionType {
    fn from(value: ViewingSession) -> Self {
        let ViewingSession {
            id,
            user_id,
            user_name,
            device_name,
            platform,
            title,
            mode,
            state,
            position_ms,
            runtime_ms,
            started_at_ms,
            updated_at_ms,
            active,
        } = value;
        Self {
            id,
            user_id,
            user_name,
            device_name,
            platform,
            title,
            mode,
            state,
            position_ms,
            runtime_ms,
            started_at_ms: Long(started_at_ms),
            updated_at_ms: Long(updated_at_ms),
            active,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(name = "ViewingSessionPage")]
pub struct ViewingSessionPageType {
    pub sessions: Vec<ViewingSessionType>,
    /// Pass it as `cursor` for older sessions. Left out on the last page.
    pub next_cursor: Option<String>,
}

impl From<ViewerHistoryPage> for ViewingSessionPageType {
    fn from(value: ViewerHistoryPage) -> Self {
        let ViewerHistoryPage {
            sessions,
            next_cursor,
        } = value;
        Self {
            sessions: sessions.into_iter().map(Into::into).collect(),
            next_cursor,
        }
    }
}

/// What one account has played.
#[derive(Debug, Clone, SimpleObject)]
#[graphql(name = "ViewerSummary")]
pub struct ViewerSummaryType {
    pub user_id: String,
    pub username: String,
    pub display_name: String,
    pub last_seen_at_ms: Option<Long>,
    pub movies: u64,
    pub tv: u64,
    pub anime: u64,
    pub plays: u64,
    pub plays_last_30_days: u64,
    /// Added up over every playback, so it is not limited to the length of a title.
    pub measured_watch_ms: Option<Long>,
    pub active_streams: u64,
}

impl From<ViewerOverview> for ViewerSummaryType {
    fn from(value: ViewerOverview) -> Self {
        let ViewerOverview {
            user_id,
            username,
            display_name,
            last_seen_at_ms,
            movies,
            tv,
            anime,
            plays,
            plays_last_30_days,
            measured_watch_ms,
            active_streams,
        } = value;
        Self {
            user_id,
            username,
            display_name,
            last_seen_at_ms: last_seen_at_ms.map(Long),
            movies,
            tv,
            anime,
            plays,
            plays_last_30_days,
            measured_watch_ms: measured_watch_ms.map(Long),
            active_streams,
        }
    }
}

/// How fast Volt was sending video at one moment.
#[derive(Debug, Clone, SimpleObject)]
#[graphql(name = "UploadSample")]
pub struct UploadSampleType {
    pub occurred_at_ms: Long,
    pub local_bytes_per_sec: f64,
    pub remote_bytes_per_sec: f64,
}

impl From<UploadHistoryPoint> for UploadSampleType {
    fn from(value: UploadHistoryPoint) -> Self {
        let UploadHistoryPoint {
            occurred_at_ms,
            local_bytes_per_sec,
            remote_bytes_per_sec,
        } = value;
        Self {
            occurred_at_ms: Long(occurred_at_ms),
            local_bytes_per_sec,
            remote_bytes_per_sec,
        }
    }
}

/// What was played over a number of days.
#[derive(Debug, Clone, SimpleObject)]
#[graphql(name = "PlayReport")]
pub struct PlayReportType {
    pub total_plays: u64,
    pub total_watched_ms: Long,
    pub days: Vec<PlayReportDayType>,
    pub titles: Vec<PlayReportEntryType>,
    pub users: Vec<PlayReportEntryType>,
    pub platforms: Vec<PlayReportEntryType>,
    pub methods: Vec<PlayReportEntryType>,
}

impl From<PlayStatistics> for PlayReportType {
    fn from(value: PlayStatistics) -> Self {
        let PlayStatistics {
            total_plays,
            total_watched_ms,
            days,
            titles,
            users,
            platforms,
            methods,
        } = value;
        let entries = |entries: Vec<PlayStatisticsEntry>| {
            entries.into_iter().map(PlayReportEntryType::from).collect()
        };
        Self {
            total_plays,
            total_watched_ms: Long(total_watched_ms),
            days: days.into_iter().map(Into::into).collect(),
            titles: entries(titles),
            users: entries(users),
            platforms: entries(platforms),
            methods: entries(methods),
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(name = "PlayReportDay")]
pub struct PlayReportDayType {
    /// Midnight at the requested offset from UTC, in milliseconds since 1970-01-01 UTC.
    pub start_ms: Long<i64>,
    pub plays: u64,
    pub watched_ms: Long,
}

impl From<PlayStatisticsDay> for PlayReportDayType {
    fn from(value: PlayStatisticsDay) -> Self {
        let PlayStatisticsDay {
            start_ms,
            plays,
            watched_ms,
        } = value;
        Self {
            start_ms: Long(start_ms),
            plays,
            watched_ms: Long(watched_ms),
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(name = "PlayReportEntry")]
pub struct PlayReportEntryType {
    pub key: String,
    pub label: String,
    pub plays: u64,
    pub watched_ms: Long,
    /// Different accounts that played this.
    pub viewers: u64,
}

impl From<PlayStatisticsEntry> for PlayReportEntryType {
    fn from(value: PlayStatisticsEntry) -> Self {
        let PlayStatisticsEntry {
            key,
            label,
            plays,
            watched_ms,
            viewers,
        } = value;
        Self {
            key,
            label,
            plays,
            watched_ms: Long(watched_ms),
            viewers,
        }
    }
}
