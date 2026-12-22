use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerHealth {
    pub status: String,
    pub datastore_location: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HostSample {
    pub observed_at_ms: u64,
    pub cpu_percent: f64,
    pub volt_cpu_percent: Option<f64>,
    pub volt_memory_used_bytes: Option<u64>,
    pub memory_used_bytes: u64,
    pub memory_total_bytes: u64,
    pub disk_used_bytes: u64,
    pub disk_total_bytes: u64,
    pub network_rx_bytes: u64,
    pub network_tx_bytes: u64,
    pub database_ok: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HttpRequestMetric {
    pub route: crate::operations::registry::RouteGroup,
    pub status_code: u16,
    pub duration: Duration,
    pub execution_error: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OperationsDashboard {
    pub generated_at_ms: u64,
    pub resources: ResourceSnapshot,
    pub requests: RequestSnapshot,
    pub health: OperationsHealthSnapshot,
    pub streaming: StreamingSnapshot,
}

impl Default for OperationsDashboard {
    fn default() -> Self {
        Self {
            generated_at_ms: 0,
            resources: ResourceSnapshot::default(),
            requests: RequestSnapshot::default(),
            health: OperationsHealthSnapshot::default(),
            streaming: StreamingSnapshot::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResourceSnapshot {
    pub cpu_percent: f64,
    pub volt_cpu_percent: Option<f64>,
    pub volt_memory_used_bytes: Option<u64>,
    pub memory_used_bytes: u64,
    pub memory_total_bytes: u64,
    pub disk_used_bytes: u64,
    pub disk_total_bytes: u64,
    pub rx_bytes_per_sec: f64,
    pub tx_bytes_per_sec: f64,
}

impl Default for ResourceSnapshot {
    fn default() -> Self {
        Self {
            cpu_percent: 0.0,
            volt_cpu_percent: None,
            volt_memory_used_bytes: None,
            memory_used_bytes: 0,
            memory_total_bytes: 0,
            disk_used_bytes: 0,
            disk_total_bytes: 0,
            rx_bytes_per_sec: 0.0,
            tx_bytes_per_sec: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RequestSnapshot {
    pub requests_per_minute: f64,
    pub errors_per_minute: f64,
    pub p50_duration_ms: f64,
    pub p95_duration_ms: f64,
}

impl Default for RequestSnapshot {
    fn default() -> Self {
        Self {
            requests_per_minute: 0.0,
            errors_per_minute: 0.0,
            p50_duration_ms: 0.0,
            p95_duration_ms: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationsHealthSnapshot {
    pub database_ok: bool,
    pub sampler_healthy: bool,
    pub exporter_enabled: bool,
    pub last_sampler_error_at_ms: Option<u64>,
    pub last_successful_flush_at_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct StreamingSnapshot {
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

impl Default for OperationsHealthSnapshot {
    fn default() -> Self {
        Self {
            database_ok: true,
            sampler_healthy: true,
            exporter_enabled: false,
            last_sampler_error_at_ms: None,
            last_successful_flush_at_ms: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationsHistoryInput {
    pub start_ms: Option<u64>,
    pub end_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryResolution {
    Minute,
    Hour,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResourceHistory {
    pub resolution: HistoryResolution,
    pub points: Vec<ResourceHistoryPoint>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResourceHistoryPoint {
    pub occurred_at_ms: u64,
    pub cpu_percent: f64,
    pub volt_cpu_percent: Option<f64>,
    pub volt_memory_used_bytes: Option<u64>,
    pub memory_used_bytes: u64,
    pub memory_total_bytes: u64,
    pub disk_used_bytes: u64,
    pub disk_total_bytes: u64,
    pub rx_bytes_per_sec: f64,
    pub tx_bytes_per_sec: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RequestHistory {
    pub resolution: HistoryResolution,
    pub points: Vec<RequestHistoryPoint>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RequestHistoryPoint {
    pub occurred_at_ms: u64,
    pub request_count: u64,
    pub error_count: u64,
    pub average_duration_ms: f64,
    pub min_duration_ms: f64,
    pub max_duration_ms: f64,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadHistoryPoint {
    pub occurred_at_ms: u64,
    pub local_bytes_per_sec: f64,
    pub remote_bytes_per_sec: f64,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewingSession {
    pub id: String,
    pub user_id: String,
    pub user_name: String,
    pub device_name: String,
    pub platform: String,
    pub title: String,
    pub mode: String,
    pub state: String,
    pub position_ms: u64,
    pub runtime_ms: Option<u64>,
    pub started_at_ms: u64,
    pub updated_at_ms: u64,
    pub active: bool,
}

/// What was played over a number of days, for the statistics page.
#[derive(Debug, Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayStatistics {
    pub total_plays: u64,
    pub total_watched_ms: u64,
    pub days: Vec<PlayStatisticsDay>,
    pub titles: Vec<PlayStatisticsEntry>,
    pub users: Vec<PlayStatisticsEntry>,
    pub platforms: Vec<PlayStatisticsEntry>,
    pub methods: Vec<PlayStatisticsEntry>,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayStatisticsDay {
    /// Local midnight for the requested UTC offset.
    pub start_ms: i64,
    pub plays: u64,
    pub watched_ms: u64,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayStatisticsEntry {
    pub key: String,
    pub label: String,
    pub plays: u64,
    pub watched_ms: u64,
    /// Distinct accounts that played this.
    pub viewers: u64,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewerOverview {
    pub user_id: String,
    pub username: String,
    pub display_name: String,
    pub last_seen_at_ms: Option<u64>,
    pub movies: u64,
    pub tv: u64,
    pub anime: u64,
    pub plays: u64,
    pub plays_last_30_days: u64,
    pub measured_watch_ms: Option<u64>,
    pub active_streams: u64,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewerHistoryPage {
    pub sessions: Vec<ViewingSession>,
    pub next_cursor: Option<String>,
}
