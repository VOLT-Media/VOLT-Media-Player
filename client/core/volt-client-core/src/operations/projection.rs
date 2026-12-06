use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OperationsEventKindSnapshot {
    HardwareAccelerationPolicyChanged,
    HardwareAccelerationRevalidated,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum HardwareAccelerationPolicyModeSnapshot {
    Automatic,
    SoftwareOnly,
    ForceStack,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum HardwareAccelerationSelectionReasonSnapshot {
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

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HardwareAccelerationDecodePolicySnapshot {
    pub hardware_decoding_codecs: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HardwareAccelerationRecommendationSnapshot {
    pub selection_reason: HardwareAccelerationSelectionReasonSnapshot,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HardwareAccelerationStatusSnapshot {
    pub policy_mode: HardwareAccelerationPolicyModeSnapshot,
    pub decode_policy: HardwareAccelerationDecodePolicySnapshot,
    pub recommendation: HardwareAccelerationRecommendationSnapshot,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OperationsEventSnapshot {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub event_kind: OperationsEventKindSnapshot,
    pub hardware_acceleration_status: HardwareAccelerationStatusSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedHardwareAccelerationStatus {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub event_kind: OperationsEventKindSnapshot,
    pub status: HardwareAccelerationStatusSnapshot,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum HistoryResolutionSnapshot {
    Minute,
    Hour,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MediaRuntimeStateSnapshot {
    Ready,
    Degraded,
    Unavailable,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MediaBackendKindSnapshot {
    FfprobeProcess,
    FfmpegProcess,
    RustInProcess,
    Unconfigured,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MediaHardwareAccelerationSnapshot {
    None,
    Amf,
    Qsv,
    Nvenc,
    #[serde(rename = "V4L2M2M")]
    V4l2m2m,
    Vaapi,
    VideoToolbox,
    Rkmpp,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum HardwareAccelerationStackKindSnapshot {
    Qsv,
    Vaapi,
    Nvenc,
    Amf,
    #[serde(rename = "V4L2M2M")]
    V4l2m2m,
    #[serde(alias = "VIDEO_TOOLBOX", rename = "VIDEOTOOLBOX")]
    VideoToolbox,
    Rkmpp,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum HardwareAccelerationExecutionModeSnapshot {
    FullHardware,
    EncodeOnlyHybrid,
    SoftwareOnly,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum HardwareAccelerationValidationStateSnapshot {
    Pending,
    Validated,
    Degraded,
    Unavailable,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MediaBackendCapabilitiesSnapshot {
    pub can_probe_sources: bool,
    pub can_extract_embedded_text_subtitles: bool,
    pub can_hls_remux: bool,
    pub can_hls_transcode: bool,
    pub can_hardware_accelerate_hls_transcode: bool,
    pub supported_hardware_accelerations: Vec<MediaHardwareAccelerationSnapshot>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MediaBackendStatusSnapshot {
    pub state: MediaRuntimeStateSnapshot,
    pub backend_kind: MediaBackendKindSnapshot,
    pub binary_path: Option<String>,
    pub version: Option<String>,
    pub hardware_acceleration: MediaHardwareAccelerationSnapshot,
    pub capabilities: MediaBackendCapabilitiesSnapshot,
    pub last_error_summary: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MediaRuntimeStatusSnapshot {
    pub state: MediaRuntimeStateSnapshot,
    pub last_validated_at_ms: u64,
    pub probe: MediaBackendStatusSnapshot,
    pub subtitle_artifacts: MediaBackendStatusSnapshot,
    pub stream_worker: MediaBackendStatusSnapshot,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HardwareAccelerationDetailedDecodePolicySnapshot {
    pub hardware_decoding_codecs: Vec<String>,
    pub enable_decoding_color_depth_10_hevc: bool,
    pub enable_decoding_color_depth_10_vp9: bool,
    pub enable_decoding_color_depth_10_hevc_rext: bool,
    pub enable_decoding_color_depth_12_hevc_rext: bool,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TranscodeExecutionPathSnapshot {
    pub mode: HardwareAccelerationExecutionModeSnapshot,
    pub stack_kind: Option<HardwareAccelerationStackKindSnapshot>,
    pub device_name: Option<String>,
    pub device_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HardwareAccelerationDetailedRecommendationSnapshot {
    pub execution_path: TranscodeExecutionPathSnapshot,
    pub selection_reason: HardwareAccelerationSelectionReasonSnapshot,
    pub summary: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HardwareAccelerationSummaryRecommendationSnapshot {
    pub selection_reason: HardwareAccelerationSelectionReasonSnapshot,
    pub summary: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HardwareAccelerationStackStatusSnapshot {
    pub stack_kind: HardwareAccelerationStackKindSnapshot,
    pub validation_state: HardwareAccelerationValidationStateSnapshot,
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
    pub quarantine_until_ms: Option<u64>,
    pub last_validated_at_ms: Option<u64>,
    pub recent_startup_failures: u32,
    pub last_error_summary: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HardwareAccelerationStatusQueryPayloadSnapshot {
    pub state: MediaRuntimeStateSnapshot,
    pub policy_mode: HardwareAccelerationPolicyModeSnapshot,
    pub forced_stack_kind: Option<HardwareAccelerationStackKindSnapshot>,
    pub decode_policy: HardwareAccelerationDetailedDecodePolicySnapshot,
    pub validation_in_progress: bool,
    pub recommendation: HardwareAccelerationDetailedRecommendationSnapshot,
    pub stacks: Vec<HardwareAccelerationStackStatusSnapshot>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RevalidateHardwareAccelerationPayloadSnapshot {
    pub state: MediaRuntimeStateSnapshot,
    pub policy_mode: HardwareAccelerationPolicyModeSnapshot,
    pub validation_in_progress: bool,
    pub recommendation: HardwareAccelerationSummaryRecommendationSnapshot,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SetHardwareAccelerationPolicyPayloadSnapshot {
    pub state: MediaRuntimeStateSnapshot,
    pub policy_mode: HardwareAccelerationPolicyModeSnapshot,
    pub forced_stack_kind: Option<HardwareAccelerationStackKindSnapshot>,
    pub decode_policy: HardwareAccelerationDetailedDecodePolicySnapshot,
    pub recommendation: HardwareAccelerationDetailedRecommendationSnapshot,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OperationsResourceSnapshot {
    pub cpu_percent: f64,
    pub memory_used_bytes: u64,
    pub memory_total_bytes: u64,
    pub disk_used_bytes: u64,
    pub disk_total_bytes: u64,
    pub rx_bytes_per_sec: f64,
    pub tx_bytes_per_sec: f64,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OperationsRequestSnapshot {
    pub requests_per_minute: f64,
    pub errors_per_minute: f64,
    pub p50_duration_ms: f64,
    pub p95_duration_ms: f64,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OperationsHealthSnapshot {
    pub database_ok: bool,
    pub sampler_healthy: bool,
    pub exporter_enabled: bool,
    pub last_sampler_error_at_ms: Option<u64>,
    pub last_successful_flush_at_ms: Option<u64>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OperationsStreamingSnapshot {
    pub active_direct_file_sessions: u64,
    pub active_hls_remux_sessions: u64,
    pub active_hls_transcode_sessions: u64,
    pub active_hls_workers: u64,
    pub worker_limit: u64,
    pub workspace_usage_bytes: u64,
    pub workspace_budget_bytes: u64,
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

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OperationsDashboardSnapshot {
    pub generated_at_ms: u64,
    pub resources: OperationsResourceSnapshot,
    pub requests: OperationsRequestSnapshot,
    pub health: OperationsHealthSnapshot,
    pub streaming: OperationsStreamingSnapshot,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EventLogStatsSnapshot {
    pub retained_event_count: u64,
    pub oldest_retained_sequence: Option<u64>,
    pub oldest_retained_occurred_at_ms: Option<u64>,
    pub newest_retained_sequence: Option<u64>,
    pub newest_retained_occurred_at_ms: Option<u64>,
    pub next_live_sequence: u64,
    pub database_file_size_bytes: u64,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ResourceHistoryPointSnapshot {
    pub occurred_at_ms: u64,
    pub cpu_percent: f64,
    pub memory_used_bytes: u64,
    pub memory_total_bytes: u64,
    pub disk_used_bytes: u64,
    pub disk_total_bytes: u64,
    pub rx_bytes_per_sec: f64,
    pub tx_bytes_per_sec: f64,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ResourceHistorySnapshot {
    pub resolution: HistoryResolutionSnapshot,
    pub points: Vec<ResourceHistoryPointSnapshot>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RequestHistoryPointSnapshot {
    pub occurred_at_ms: u64,
    pub request_count: u64,
    pub error_count: u64,
    pub average_duration_ms: f64,
    pub min_duration_ms: f64,
    pub max_duration_ms: f64,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RequestHistorySnapshot {
    pub resolution: HistoryResolutionSnapshot,
    pub points: Vec<RequestHistoryPointSnapshot>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OperationsDashboardQuerySnapshot {
    pub operations_dashboard: OperationsDashboardSnapshot,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EventLogStatsQuerySnapshot {
    pub event_log_stats: EventLogStatsSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResourceHistoryQuerySnapshot {
    pub resource_history: ResourceHistorySnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RequestHistoryQuerySnapshot {
    pub request_history: RequestHistorySnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaRuntimeStatusQuerySnapshot {
    pub media_runtime_status: MediaRuntimeStatusSnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HardwareAccelerationStatusQuerySnapshot {
    pub hardware_acceleration_status: HardwareAccelerationStatusQueryPayloadSnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevalidateHardwareAccelerationSnapshot {
    pub revalidate_hardware_acceleration: RevalidateHardwareAccelerationPayloadSnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetHardwareAccelerationPolicySnapshot {
    pub set_hardware_acceleration_policy: SetHardwareAccelerationPolicyPayloadSnapshot,
}

#[derive(Debug, thiserror::Error)]
pub enum OperationsDecodeError {
    #[error("GraphQL response did not include {field}")]
    MissingField { field: &'static str },
    #[error("invalid {field} payload: {source}")]
    InvalidPayload {
        field: &'static str,
        #[source]
        source: serde_json::Error,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum OperationsEventHistoryBatchError {
    #[error("GraphQL operationsEventHistory response did not include operationsEventHistory")]
    MissingOperationsEventHistory,
    #[error("invalid operations event history payload: {0}")]
    InvalidPayload(#[source] serde_json::Error),
}

#[derive(Debug, Clone)]
pub struct OperationsEventHistoryBatch {
    operations_event_history: Value,
    events: Vec<OperationsEventSnapshot>,
}

#[derive(Debug, Default)]
pub struct OperationsProjectionState {
    hardware_acceleration_status: Option<ProjectedHardwareAccelerationStatus>,
    latest_sequence: Option<u64>,
}

impl OperationsDashboardQuerySnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, OperationsDecodeError> {
        decode_operations_graphql_field_value(data, "operationsDashboard")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, OperationsDecodeError> {
        Ok(Self {
            operations_dashboard: decode_operations_graphql_field(data, "operationsDashboard")?,
        })
    }
}

impl EventLogStatsQuerySnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, OperationsDecodeError> {
        decode_operations_graphql_field_value(data, "eventLogStats")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, OperationsDecodeError> {
        Ok(Self {
            event_log_stats: decode_operations_graphql_field(data, "eventLogStats")?,
        })
    }
}

impl ResourceHistoryQuerySnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, OperationsDecodeError> {
        decode_operations_graphql_field_value(data, "resourceHistory")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, OperationsDecodeError> {
        Ok(Self {
            resource_history: decode_operations_graphql_field(data, "resourceHistory")?,
        })
    }
}

impl RequestHistoryQuerySnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, OperationsDecodeError> {
        decode_operations_graphql_field_value(data, "requestHistory")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, OperationsDecodeError> {
        Ok(Self {
            request_history: decode_operations_graphql_field(data, "requestHistory")?,
        })
    }
}

impl MediaRuntimeStatusQuerySnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, OperationsDecodeError> {
        decode_operations_graphql_field_value(data, "mediaRuntimeStatus")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, OperationsDecodeError> {
        Ok(Self {
            media_runtime_status: decode_operations_graphql_field(data, "mediaRuntimeStatus")?,
        })
    }
}

impl HardwareAccelerationStatusQuerySnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, OperationsDecodeError> {
        decode_operations_graphql_field_value(data, "hardwareAccelerationStatus")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, OperationsDecodeError> {
        Ok(Self {
            hardware_acceleration_status: decode_operations_graphql_field(
                data,
                "hardwareAccelerationStatus",
            )?,
        })
    }
}

impl RevalidateHardwareAccelerationSnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, OperationsDecodeError> {
        decode_operations_graphql_field_value(data, "revalidateHardwareAcceleration")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, OperationsDecodeError> {
        Ok(Self {
            revalidate_hardware_acceleration: decode_operations_graphql_field(
                data,
                "revalidateHardwareAcceleration",
            )?,
        })
    }
}

impl SetHardwareAccelerationPolicySnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, OperationsDecodeError> {
        decode_operations_graphql_field_value(data, "setHardwareAccelerationPolicy")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, OperationsDecodeError> {
        Ok(Self {
            set_hardware_acceleration_policy: decode_operations_graphql_field(
                data,
                "setHardwareAccelerationPolicy",
            )?,
        })
    }
}

impl OperationsEventHistoryBatch {
    pub fn from_graphql_data(data: &Value) -> Result<Self, OperationsEventHistoryBatchError> {
        let operations_event_history = data
            .get("operationsEventHistory")
            .cloned()
            .ok_or(OperationsEventHistoryBatchError::MissingOperationsEventHistory)?;
        let events = serde_json::from_value::<Vec<OperationsEventSnapshot>>(
            operations_event_history.clone(),
        )
        .map_err(OperationsEventHistoryBatchError::InvalidPayload)?;

        Ok(Self {
            operations_event_history,
            events,
        })
    }

    pub fn into_parts(self) -> (Value, Vec<OperationsEventSnapshot>) {
        (self.operations_event_history, self.events)
    }
}

impl OperationsProjectionState {
    pub fn apply_event(&mut self, event: OperationsEventSnapshot) -> bool {
        self.latest_sequence = Some(
            self.latest_sequence
                .map_or(event.sequence, |latest| latest.max(event.sequence)),
        );

        if self
            .hardware_acceleration_status
            .as_ref()
            .is_some_and(|existing| existing.sequence > event.sequence)
        {
            return false;
        }

        self.hardware_acceleration_status = Some(ProjectedHardwareAccelerationStatus {
            sequence: event.sequence,
            occurred_at_ms: event.occurred_at_ms,
            event_kind: event.event_kind,
            status: event.hardware_acceleration_status,
        });
        true
    }

    pub fn apply_events<I>(&mut self, events: I) -> usize
    where
        I: IntoIterator<Item = OperationsEventSnapshot>,
    {
        let mut applied_count = 0;
        for event in events {
            if self.apply_event(event) {
                applied_count += 1;
            }
        }
        applied_count
    }

    pub fn hardware_acceleration_status(&self) -> Option<&ProjectedHardwareAccelerationStatus> {
        self.hardware_acceleration_status.as_ref()
    }

    pub fn latest_sequence(&self) -> Option<u64> {
        self.latest_sequence
    }
}

fn decode_operations_graphql_field<T>(
    data: &Value,
    field: &'static str,
) -> Result<T, OperationsDecodeError>
where
    T: DeserializeOwned,
{
    let payload = decode_operations_graphql_field_value(data, field)?;

    serde_json::from_value(payload.clone())
        .map_err(|source| OperationsDecodeError::InvalidPayload { field, source })
}

fn decode_operations_graphql_field_value<'a>(
    data: &'a Value,
    field: &'static str,
) -> Result<&'a Value, OperationsDecodeError> {
    data.get(field)
        .ok_or(OperationsDecodeError::MissingField { field })
}
