use volt_model::playback::model::PlaybackMethod;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RouteGroup {
    Graphql,
    Health,
    Playground,
}

impl RouteGroup {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Graphql => "graphql",
            Self::Health => "health",
            Self::Playground => "playground",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RequestOutcomeClass {
    Success,
    ClientError,
    ServerError,
    Other,
}

impl RequestOutcomeClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::ClientError => "client_error",
            Self::ServerError => "server_error",
            Self::Other => "other",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetricKind {
    Counter,
    Gauge,
    Summary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MetricKey {
    HttpUploadBytes { remote: bool },
    HostCpuPercent,
    VoltCpuPercent,
    VoltMemoryUsedBytes,
    HostNetworkTxBytesPerSecond,
    HostMemoryUsedBytes,
    HostMemoryTotalBytes,
    HostDiskUsedBytes,
    HostDiskTotalBytes,
    HostNetworkRxBytes,
    HostNetworkTxBytes,
    ApiRequestCount {
        route: RouteGroup,
        outcome: RequestOutcomeClass,
    },
    ApiRequestErrorCount {
        route: RouteGroup,
        outcome: RequestOutcomeClass,
    },
    ApiRequestDurationMs {
        route: RouteGroup,
        outcome: RequestOutcomeClass,
    },
    SamplerHealthy,
    ExporterEnabled,
    LastSamplerErrorAtMs,
    LastSuccessfulFlushAtMs,
    ActivePlaybackSessions {
        method: PlaybackMethod,
    },
    ActiveHlsWorkers,
    PlaybackWorkerLimit,
    PlaybackHlsWorkspaceUsageBytes,
    PlaybackHlsWorkspaceBudgetBytes,
    PlaybackWorkerReadyLatencyMs,
    PlaybackWorkerStarts {
        method: PlaybackMethod,
    },
    PlaybackWorkerFailures {
        method: PlaybackMethod,
    },
    PlaybackWorkerStartupMs {
        method: PlaybackMethod,
    },
    PlaybackWorkerCapacityRejections,
    PlaybackSeekRestarts,
    SeekArtifacts {
        status: SeekArtifactMetricStatus,
    },
    SeekArtifactFailures,
    SubtitleArtifactFailures,
    PlaybackHlsWorkspaceCleanups,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SeekArtifactMetricStatus {
    Ready,
    Pending,
    Failed,
}

impl SeekArtifactMetricStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Pending => "pending",
            Self::Failed => "failed",
        }
    }
}

impl MetricKey {
    pub fn kind(self) -> MetricKind {
        match self {
            Self::HostCpuPercent
            | Self::VoltCpuPercent
            | Self::VoltMemoryUsedBytes
            | Self::HostNetworkTxBytesPerSecond
            | Self::HostMemoryUsedBytes
            | Self::HostMemoryTotalBytes
            | Self::HostDiskUsedBytes
            | Self::HostDiskTotalBytes
            | Self::HostNetworkRxBytes
            | Self::HostNetworkTxBytes
            | Self::SamplerHealthy
            | Self::ExporterEnabled
            | Self::LastSamplerErrorAtMs
            | Self::LastSuccessfulFlushAtMs
            | Self::ActivePlaybackSessions { .. }
            | Self::ActiveHlsWorkers
            | Self::PlaybackWorkerLimit
            | Self::PlaybackHlsWorkspaceUsageBytes
            | Self::PlaybackHlsWorkspaceBudgetBytes
            | Self::PlaybackWorkerReadyLatencyMs
            | Self::SeekArtifacts { .. } => MetricKind::Gauge,
            Self::HttpUploadBytes { .. }
            | Self::ApiRequestCount { .. }
            | Self::ApiRequestErrorCount { .. }
            | Self::PlaybackWorkerStarts { .. }
            | Self::PlaybackWorkerFailures { .. }
            | Self::PlaybackWorkerCapacityRejections
            | Self::PlaybackSeekRestarts
            | Self::SeekArtifactFailures
            | Self::SubtitleArtifactFailures
            | Self::PlaybackHlsWorkspaceCleanups => MetricKind::Counter,
            Self::ApiRequestDurationMs { .. } | Self::PlaybackWorkerStartupMs { .. } => {
                MetricKind::Summary
            }
        }
    }

    pub fn render(self) -> String {
        match self {
            Self::HttpUploadBytes { remote } => format!("http_upload_bytes|network={}", if remote { "remote" } else { "local" }),
            Self::VoltCpuPercent => "volt_cpu_percent".to_string(),
            Self::VoltMemoryUsedBytes => "volt_memory_used_bytes".to_string(),
            Self::HostNetworkTxBytesPerSecond => "host_network_tx_bytes_per_second".to_string(),
            Self::HostCpuPercent => "host_cpu_percent".to_string(),
            Self::HostMemoryUsedBytes => "host_memory_used_bytes".to_string(),
            Self::HostMemoryTotalBytes => "host_memory_total_bytes".to_string(),
            Self::HostDiskUsedBytes => "host_disk_used_bytes".to_string(),
            Self::HostDiskTotalBytes => "host_disk_total_bytes".to_string(),
            Self::HostNetworkRxBytes => "host_network_rx_bytes".to_string(),
            Self::HostNetworkTxBytes => "host_network_tx_bytes".to_string(),
            Self::ApiRequestCount { route, outcome } => {
                format!(
                    "api_request_count|route={}|outcome={}",
                    route.as_str(),
                    outcome.as_str()
                )
            }
            Self::ApiRequestErrorCount { route, outcome } => {
                format!(
                    "api_request_error_count|route={}|outcome={}",
                    route.as_str(),
                    outcome.as_str()
                )
            }
            Self::ApiRequestDurationMs { route, outcome } => {
                format!(
                    "api_request_duration_ms|route={}|outcome={}",
                    route.as_str(),
                    outcome.as_str()
                )
            }
            Self::SamplerHealthy => "collector_sampler_healthy".to_string(),
            Self::ExporterEnabled => "collector_exporter_enabled".to_string(),
            Self::LastSamplerErrorAtMs => "collector_last_sampler_error_at_ms".to_string(),
            Self::LastSuccessfulFlushAtMs => "collector_last_successful_flush_at_ms".to_string(),
            Self::ActivePlaybackSessions { method } => {
                format!("playback_active_sessions|method={}", method.as_str())
            }
            Self::ActiveHlsWorkers => "playback_active_hls_workers".to_string(),
            Self::PlaybackWorkerLimit => "playback_worker_limit".to_string(),
            Self::PlaybackHlsWorkspaceUsageBytes => {
                "playback_hls_workspace_usage_bytes".to_string()
            }
            Self::PlaybackHlsWorkspaceBudgetBytes => {
                "playback_hls_workspace_budget_bytes".to_string()
            }
            Self::PlaybackWorkerReadyLatencyMs => "playback_worker_ready_latency_ms".to_string(),
            Self::PlaybackWorkerStarts { method } => {
                format!("playback_worker_starts|method={}", method.as_str())
            }
            Self::PlaybackWorkerFailures { method } => {
                format!("playback_worker_failures|method={}", method.as_str())
            }
            Self::PlaybackWorkerStartupMs { method } => {
                format!("playback_worker_startup_ms|method={}", method.as_str())
            }
            Self::PlaybackWorkerCapacityRejections => {
                "playback_worker_capacity_rejections".to_string()
            }
            Self::PlaybackSeekRestarts => "playback_seek_restarts".to_string(),
            Self::SeekArtifacts { status } => {
                format!("playback_seek_artifacts|status={}", status.as_str())
            }
            Self::SeekArtifactFailures => "playback_seek_artifact_failures".to_string(),
            Self::SubtitleArtifactFailures => "subtitle_artifact_failures".to_string(),
            Self::PlaybackHlsWorkspaceCleanups => "playback_hls_workspace_cleanups".to_string(),
        }
    }
}

pub fn all_request_metric_keys() -> Vec<MetricKey> {
    let mut keys = Vec::new();
    for route in [
        RouteGroup::Graphql,
        RouteGroup::Health,
        RouteGroup::Playground,
    ] {
        for outcome in [
            RequestOutcomeClass::Success,
            RequestOutcomeClass::ClientError,
            RequestOutcomeClass::ServerError,
            RequestOutcomeClass::Other,
        ] {
            keys.push(MetricKey::ApiRequestCount { route, outcome });
            keys.push(MetricKey::ApiRequestErrorCount { route, outcome });
            keys.push(MetricKey::ApiRequestDurationMs { route, outcome });
        }
    }
    keys
}

#[cfg(test)]
mod tests {
    use volt_model::playback::model::PlaybackMethod;

    use super::{MetricKey, RequestOutcomeClass, RouteGroup};

    #[test]
    fn metric_key_rendering_is_stable() {
        assert_eq!(MetricKey::HostCpuPercent.render(), "host_cpu_percent");
        assert_eq!(
            MetricKey::ApiRequestCount {
                route: RouteGroup::Graphql,
                outcome: RequestOutcomeClass::Success,
            }
            .render(),
            "api_request_count|route=graphql|outcome=success"
        );
        assert_eq!(
            MetricKey::ApiRequestDurationMs {
                route: RouteGroup::Health,
                outcome: RequestOutcomeClass::ClientError,
            }
            .render(),
            "api_request_duration_ms|route=health|outcome=client_error"
        );
        assert_eq!(
            MetricKey::ActivePlaybackSessions {
                method: PlaybackMethod::HlsTranscode,
            }
            .render(),
            "playback_active_sessions|method=hls_transcode"
        );
    }
}
