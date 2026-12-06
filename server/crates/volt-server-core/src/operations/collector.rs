use std::collections::{HashMap, VecDeque};

use volt_model::common::time::TimestampMs;
use volt_model::playback::model::PlaybackMethod;

use crate::operations::model::{
    HostSample, OperationsDashboard, OperationsHealthSnapshot, StreamingSnapshot,
};
use crate::operations::registry::{
    MetricKey, RequestOutcomeClass, RouteGroup, SeekArtifactMetricStatus,
};

const REQUEST_WINDOW_MS: u64 = 60_000;

#[derive(Debug, Clone, PartialEq)]
pub struct BucketAggregate {
    pub count: u64,
    pub sum: f64,
    pub min: f64,
    pub max: f64,
    pub last: f64,
}

impl BucketAggregate {
    pub fn from_value(value: f64) -> Self {
        Self {
            count: 1,
            sum: value,
            min: value,
            max: value,
            last: value,
        }
    }

    pub fn observe(&mut self, value: f64) {
        self.count += 1;
        self.sum += value;
        self.min = self.min.min(value);
        self.max = self.max.max(value);
        self.last = value;
    }

    pub fn merge(&mut self, other: &Self) {
        if other.count == 0 {
            return;
        }
        if self.count == 0 {
            *self = other.clone();
            return;
        }
        self.count += other.count;
        self.sum += other.sum;
        self.min = self.min.min(other.min);
        self.max = self.max.max(other.max);
        self.last = other.last;
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MetricDelta {
    pub key: MetricKey,
    pub bucket_start_ms: u64,
    pub aggregate: BucketAggregate,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PrometheusSnapshot {
    pub current_gauges: HashMap<MetricKey, f64>,
    pub lifetime_aggregates: HashMap<MetricKey, BucketAggregate>,
    pub health: OperationsHealthSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
struct RecentRequest {
    observed_at_ms: u64,
    duration_ms: f64,
    is_error: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct NetworkTotals {
    observed_at_ms: u64,
    rx_bytes: u64,
    tx_bytes: u64,
}

#[derive(Debug)]
pub struct MetricsCollector {
    dirty_buckets: HashMap<(MetricKey, u64), BucketAggregate>,
    lifetime_aggregates: HashMap<MetricKey, BucketAggregate>,
    current_gauges: HashMap<MetricKey, f64>,
    recent_requests: VecDeque<RecentRequest>,
    last_network_totals: Option<NetworkTotals>,
    dashboard: OperationsDashboard,
}

impl MetricsCollector {
    pub fn new(exporter_enabled: bool) -> Self {
        let mut collector = Self {
            dirty_buckets: HashMap::new(),
            lifetime_aggregates: HashMap::new(),
            current_gauges: HashMap::new(),
            recent_requests: VecDeque::new(),
            last_network_totals: None,
            dashboard: OperationsDashboard::default(),
        };
        collector.dashboard.health.exporter_enabled = exporter_enabled;
        collector.observe_gauge(
            MetricKey::ExporterEnabled,
            if exporter_enabled { 1.0 } else { 0.0 },
            TimestampMs::now().0,
        );
        collector.observe_gauge(MetricKey::SamplerHealthy, 1.0, TimestampMs::now().0);
        collector
    }

    pub fn dashboard(&self) -> OperationsDashboard {
        self.dashboard.clone()
    }

    pub fn prometheus_snapshot(&self) -> PrometheusSnapshot {
        PrometheusSnapshot {
            current_gauges: self.current_gauges.clone(),
            lifetime_aggregates: self.lifetime_aggregates.clone(),
            health: self.dashboard.health.clone(),
        }
    }

    pub fn record_request(
        &mut self,
        route: RouteGroup,
        outcome: RequestOutcomeClass,
        duration_ms: f64,
        observed_at_ms: u64,
        is_error: bool,
    ) {
        self.observe_counter(
            MetricKey::ApiRequestCount { route, outcome },
            1.0,
            observed_at_ms,
        );
        if is_error {
            self.observe_counter(
                MetricKey::ApiRequestErrorCount { route, outcome },
                1.0,
                observed_at_ms,
            );
        }
        self.observe_summary(
            MetricKey::ApiRequestDurationMs { route, outcome },
            duration_ms,
            observed_at_ms,
        );

        self.recent_requests.push_back(RecentRequest {
            observed_at_ms,
            duration_ms,
            is_error,
        });
        self.prune_recent_requests(observed_at_ms);
        self.dashboard.requests = request_snapshot(&self.recent_requests);
        self.dashboard.generated_at_ms = observed_at_ms;
    }

    pub fn record_upload(&mut self, remote: bool, bytes: u64, observed_at_ms: u64) {
        self.observe_counter(MetricKey::HttpUploadBytes { remote }, bytes as f64, observed_at_ms);
    }

    pub fn record_host_sample(&mut self, sample: HostSample) {
        self.record_upload(false, 0, sample.observed_at_ms);
        self.record_upload(true, 0, sample.observed_at_ms);
        let rx_bytes_per_sec = self
            .last_network_totals
            .as_ref()
            .and_then(|previous| {
                let elapsed_ms = sample
                    .observed_at_ms
                    .saturating_sub(previous.observed_at_ms);
                if elapsed_ms == 0 {
                    return None;
                }

                let rx_delta = sample.network_rx_bytes.saturating_sub(previous.rx_bytes) as f64;
                let tx_delta = sample.network_tx_bytes.saturating_sub(previous.tx_bytes) as f64;
                Some((
                    (rx_delta * 1000.0) / elapsed_ms as f64,
                    (tx_delta * 1000.0) / elapsed_ms as f64,
                ))
            })
            .unwrap_or((0.0, 0.0));

        self.observe_gauge(
            MetricKey::HostCpuPercent,
            sample.cpu_percent,
            sample.observed_at_ms,
        );
        self.observe_gauge(
            MetricKey::HostMemoryUsedBytes,
            sample.memory_used_bytes as f64,
            sample.observed_at_ms,
        );
        self.observe_gauge(
            MetricKey::HostMemoryTotalBytes,
            sample.memory_total_bytes as f64,
            sample.observed_at_ms,
        );
        self.observe_gauge(
            MetricKey::HostDiskUsedBytes,
            sample.disk_used_bytes as f64,
            sample.observed_at_ms,
        );
        self.observe_gauge(
            MetricKey::HostDiskTotalBytes,
            sample.disk_total_bytes as f64,
            sample.observed_at_ms,
        );
        self.observe_gauge(
            MetricKey::HostNetworkRxBytes,
            sample.network_rx_bytes as f64,
            sample.observed_at_ms,
        );
        self.observe_gauge(
            MetricKey::HostNetworkTxBytes,
            sample.network_tx_bytes as f64,
            sample.observed_at_ms,
        );
        self.observe_gauge(MetricKey::SamplerHealthy, 1.0, sample.observed_at_ms);

        for (key, value) in [
            (MetricKey::VoltCpuPercent, sample.volt_cpu_percent),
            (MetricKey::VoltMemoryUsedBytes, sample.volt_memory_used_bytes.map(|bytes| bytes as f64)),
        ] {
            if let Some(value) = value {
                self.observe_gauge(key, value, sample.observed_at_ms);
            } else {
                self.current_gauges.remove(&key);
            }
        }
        // Persist sampled rates so restarting the process doesn't create counter-reset spikes.
        if self.last_network_totals.is_some() {
            self.observe_gauge(MetricKey::HostNetworkTxBytesPerSecond, rx_bytes_per_sec.1, sample.observed_at_ms);
        }
        self.dashboard.resources.volt_cpu_percent = sample.volt_cpu_percent;
        self.dashboard.resources.volt_memory_used_bytes = sample.volt_memory_used_bytes;
        self.dashboard.resources.cpu_percent = sample.cpu_percent;
        self.dashboard.resources.memory_used_bytes = sample.memory_used_bytes;
        self.dashboard.resources.memory_total_bytes = sample.memory_total_bytes;
        self.dashboard.resources.disk_used_bytes = sample.disk_used_bytes;
        self.dashboard.resources.disk_total_bytes = sample.disk_total_bytes;
        self.dashboard.resources.rx_bytes_per_sec = rx_bytes_per_sec.0;
        self.dashboard.resources.tx_bytes_per_sec = rx_bytes_per_sec.1;
        self.dashboard.health.database_ok = sample.database_ok;
        self.dashboard.health.sampler_healthy = true;
        self.dashboard.generated_at_ms = sample.observed_at_ms;
        self.last_network_totals = Some(NetworkTotals {
            observed_at_ms: sample.observed_at_ms,
            rx_bytes: sample.network_rx_bytes,
            tx_bytes: sample.network_tx_bytes,
        });
    }

    pub fn record_sampler_error(&mut self, observed_at_ms: u64) {
        self.observe_gauge(MetricKey::SamplerHealthy, 0.0, observed_at_ms);
        self.observe_gauge(
            MetricKey::LastSamplerErrorAtMs,
            observed_at_ms as f64,
            observed_at_ms,
        );
        self.dashboard.health.sampler_healthy = false;
        self.dashboard.health.last_sampler_error_at_ms = Some(observed_at_ms);
        self.dashboard.generated_at_ms = observed_at_ms;
    }

    pub fn record_flush_success(&mut self, observed_at_ms: u64) {
        self.observe_gauge(
            MetricKey::LastSuccessfulFlushAtMs,
            observed_at_ms as f64,
            observed_at_ms,
        );
        self.dashboard.health.last_successful_flush_at_ms = Some(observed_at_ms);
        self.dashboard.generated_at_ms = observed_at_ms;
    }

    pub fn record_streaming_snapshot(&mut self, snapshot: StreamingSnapshot, observed_at_ms: u64) {
        self.observe_gauge(
            MetricKey::ActivePlaybackSessions {
                method: PlaybackMethod::DirectFile,
            },
            snapshot.active_direct_file_sessions as f64,
            observed_at_ms,
        );
        self.observe_gauge(
            MetricKey::ActivePlaybackSessions {
                method: PlaybackMethod::HlsRemux,
            },
            snapshot.active_hls_remux_sessions as f64,
            observed_at_ms,
        );
        self.observe_gauge(
            MetricKey::ActivePlaybackSessions {
                method: PlaybackMethod::HlsTranscode,
            },
            snapshot.active_hls_transcode_sessions as f64,
            observed_at_ms,
        );
        self.observe_gauge(
            MetricKey::ActiveHlsWorkers,
            snapshot.active_hls_workers as f64,
            observed_at_ms,
        );
        self.observe_gauge(
            MetricKey::PlaybackWorkerLimit,
            snapshot.worker_limit as f64,
            observed_at_ms,
        );
        self.observe_gauge(
            MetricKey::PlaybackHlsWorkspaceUsageBytes,
            snapshot.workspace_usage_bytes as f64,
            observed_at_ms,
        );
        self.observe_gauge(
            MetricKey::PlaybackHlsWorkspaceBudgetBytes,
            snapshot.workspace_budget_bytes as f64,
            observed_at_ms,
        );
        self.observe_gauge(
            MetricKey::PlaybackWorkerReadyLatencyMs,
            snapshot.hls_worker_ready_latency_ms,
            observed_at_ms,
        );
        self.observe_gauge(
            MetricKey::SeekArtifacts {
                status: SeekArtifactMetricStatus::Ready,
            },
            snapshot.seek_artifacts_ready as f64,
            observed_at_ms,
        );
        self.observe_gauge(
            MetricKey::SeekArtifacts {
                status: SeekArtifactMetricStatus::Pending,
            },
            snapshot.seek_artifacts_pending as f64,
            observed_at_ms,
        );
        self.observe_gauge(
            MetricKey::SeekArtifacts {
                status: SeekArtifactMetricStatus::Failed,
            },
            snapshot.seek_artifacts_failed as f64,
            observed_at_ms,
        );
        self.dashboard.streaming.active_direct_file_sessions = snapshot.active_direct_file_sessions;
        self.dashboard.streaming.active_hls_remux_sessions = snapshot.active_hls_remux_sessions;
        self.dashboard.streaming.active_hls_transcode_sessions =
            snapshot.active_hls_transcode_sessions;
        self.dashboard.streaming.active_hls_workers = snapshot.active_hls_workers;
        self.dashboard.streaming.worker_limit = snapshot.worker_limit;
        self.dashboard.streaming.workspace_usage_bytes = snapshot.workspace_usage_bytes;
        self.dashboard.streaming.workspace_budget_bytes = snapshot.workspace_budget_bytes;
        self.dashboard.streaming.hls_worker_ready_latency_ms = snapshot.hls_worker_ready_latency_ms;
        self.dashboard.streaming.seek_artifacts_ready = snapshot.seek_artifacts_ready;
        self.dashboard.streaming.seek_artifacts_pending = snapshot.seek_artifacts_pending;
        self.dashboard.streaming.seek_artifacts_failed = snapshot.seek_artifacts_failed;
        self.dashboard.generated_at_ms = observed_at_ms;
    }

    pub fn record_stream_worker_started(
        &mut self,
        method: PlaybackMethod,
        startup_latency_ms: f64,
        observed_at_ms: u64,
    ) {
        self.observe_counter(
            MetricKey::PlaybackWorkerStarts { method },
            1.0,
            observed_at_ms,
        );
        self.observe_summary(
            MetricKey::PlaybackWorkerStartupMs { method },
            startup_latency_ms,
            observed_at_ms,
        );
        if method == PlaybackMethod::HlsTranscode {
            self.dashboard.streaming.transcode_starts_total = self
                .dashboard
                .streaming
                .transcode_starts_total
                .saturating_add(1);
        }
        self.dashboard.streaming.hls_worker_ready_latency_ms = startup_latency_ms;
        self.dashboard.generated_at_ms = observed_at_ms;
    }

    pub fn record_stream_worker_failed(&mut self, method: PlaybackMethod, observed_at_ms: u64) {
        self.observe_counter(
            MetricKey::PlaybackWorkerFailures { method },
            1.0,
            observed_at_ms,
        );
        if method == PlaybackMethod::HlsTranscode {
            self.dashboard.streaming.transcode_failures_total = self
                .dashboard
                .streaming
                .transcode_failures_total
                .saturating_add(1);
        }
        self.dashboard.generated_at_ms = observed_at_ms;
    }

    pub fn record_stream_capacity_rejection(&mut self, observed_at_ms: u64) {
        self.observe_counter(
            MetricKey::PlaybackWorkerCapacityRejections,
            1.0,
            observed_at_ms,
        );
        self.dashboard.streaming.worker_capacity_rejections_total = self
            .dashboard
            .streaming
            .worker_capacity_rejections_total
            .saturating_add(1);
        self.dashboard.generated_at_ms = observed_at_ms;
    }

    pub fn record_seek_restart(&mut self, observed_at_ms: u64) {
        self.observe_counter(MetricKey::PlaybackSeekRestarts, 1.0, observed_at_ms);
        self.dashboard.streaming.seek_restarts_total = self
            .dashboard
            .streaming
            .seek_restarts_total
            .saturating_add(1);
        self.dashboard.generated_at_ms = observed_at_ms;
    }

    pub fn record_subtitle_artifact_failure(&mut self, observed_at_ms: u64) {
        self.observe_counter(MetricKey::SubtitleArtifactFailures, 1.0, observed_at_ms);
        self.dashboard.streaming.subtitle_artifact_failures_total = self
            .dashboard
            .streaming
            .subtitle_artifact_failures_total
            .saturating_add(1);
        self.dashboard.generated_at_ms = observed_at_ms;
    }

    pub fn record_seek_artifact_failure(&mut self, observed_at_ms: u64) {
        self.observe_counter(MetricKey::SeekArtifactFailures, 1.0, observed_at_ms);
        self.dashboard.streaming.seek_artifact_failures_total = self
            .dashboard
            .streaming
            .seek_artifact_failures_total
            .saturating_add(1);
        self.dashboard.generated_at_ms = observed_at_ms;
    }

    pub fn record_hls_workspace_cleanup(&mut self, removed_count: u64, observed_at_ms: u64) {
        if removed_count == 0 {
            return;
        }
        self.observe_counter(
            MetricKey::PlaybackHlsWorkspaceCleanups,
            removed_count as f64,
            observed_at_ms,
        );
        self.dashboard.streaming.hls_workspace_cleanups_total = self
            .dashboard
            .streaming
            .hls_workspace_cleanups_total
            .saturating_add(removed_count);
        self.dashboard.generated_at_ms = observed_at_ms;
    }

    pub fn take_dirty_buckets(&mut self) -> Vec<MetricDelta> {
        self.dirty_buckets
            .drain()
            .map(|((key, bucket_start_ms), aggregate)| MetricDelta {
                key,
                bucket_start_ms,
                aggregate,
            })
            .collect()
    }

    pub fn restore_dirty_buckets(&mut self, deltas: Vec<MetricDelta>) {
        for delta in deltas {
            self.dirty_buckets
                .entry((delta.key, delta.bucket_start_ms))
                .and_modify(|aggregate| aggregate.merge(&delta.aggregate))
                .or_insert(delta.aggregate);
        }
    }

    fn observe_counter(&mut self, key: MetricKey, value: f64, observed_at_ms: u64) {
        self.observe(key, value, observed_at_ms);
    }

    fn observe_gauge(&mut self, key: MetricKey, value: f64, observed_at_ms: u64) {
        self.observe(key, value, observed_at_ms);
        self.current_gauges.insert(key, value);
    }

    fn observe_summary(&mut self, key: MetricKey, value: f64, observed_at_ms: u64) {
        self.observe(key, value, observed_at_ms);
    }

    fn observe(&mut self, key: MetricKey, value: f64, observed_at_ms: u64) {
        let bucket_start_ms = minute_bucket_start(observed_at_ms);
        self.dirty_buckets
            .entry((key, bucket_start_ms))
            .and_modify(|aggregate| aggregate.observe(value))
            .or_insert_with(|| BucketAggregate::from_value(value));

        self.lifetime_aggregates
            .entry(key)
            .and_modify(|aggregate| aggregate.observe(value))
            .or_insert_with(|| BucketAggregate::from_value(value));
    }

    fn prune_recent_requests(&mut self, now_ms: u64) {
        let cutoff_ms = now_ms.saturating_sub(REQUEST_WINDOW_MS);
        while self
            .recent_requests
            .front()
            .is_some_and(|request| request.observed_at_ms < cutoff_ms)
        {
            self.recent_requests.pop_front();
        }
    }
}

fn request_snapshot(
    requests: &VecDeque<RecentRequest>,
) -> crate::operations::model::RequestSnapshot {
    if requests.is_empty() {
        return crate::operations::model::RequestSnapshot::default();
    }

    let mut durations = requests
        .iter()
        .map(|request| request.duration_ms)
        .collect::<Vec<_>>();
    durations.sort_by(f64::total_cmp);

    crate::operations::model::RequestSnapshot {
        requests_per_minute: requests.len() as f64,
        errors_per_minute: requests.iter().filter(|request| request.is_error).count() as f64,
        p50_duration_ms: percentile(&durations, 0.50),
        p95_duration_ms: percentile(&durations, 0.95),
    }
}

fn percentile(values: &[f64], percentile: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let index = ((values.len() - 1) as f64 * percentile).round() as usize;
    values[index.min(values.len() - 1)]
}

fn minute_bucket_start(timestamp_ms: u64) -> u64 {
    timestamp_ms - (timestamp_ms % 60_000)
}
