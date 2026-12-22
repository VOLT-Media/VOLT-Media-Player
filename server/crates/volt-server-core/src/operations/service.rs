use anyhow::Result;
use std::fmt::Write as _;
use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard};
use volt_model::common::time::TimestampMs;
use volt_model::playback::model::PlaybackMethod;

use crate::config::AppConfig;
use crate::operations::collector::MetricsCollector;
use crate::operations::model::{
    HostSample, HttpRequestMetric, OperationsDashboard, OperationsHistoryInput, RequestHistory,
    ResourceHistory, ServerHealth, StreamingSnapshot,
};
use crate::operations::registry::{MetricKey, RequestOutcomeClass, RouteGroup};
use crate::operations::repository::MetricsRepository;
use crate::persistence::event_store::DatastoreInfoStore;
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::StoreDatastore;

#[derive(Debug, Clone)]
pub struct OperationsService {
    inner: Arc<OperationsInner>,
}

#[derive(Debug)]
struct OperationsInner {
    collector: RwLock<MetricsCollector>,
    repository: MetricsRepository,
    datastore_info: Arc<DatastoreInfoStore>,
    database_location: String,
    sampling_interval_secs: u64,
    flush_interval_secs: u64,
}

impl OperationsService {
    pub fn new(
        config: AppConfig,
        datastore_info: Arc<DatastoreInfoStore>,
        database_location: impl Into<String>,
        datastore: StoreDatastore,
    ) -> Result<Self> {
        Ok(Self {
            inner: Arc::new(OperationsInner {
                collector: RwLock::new(MetricsCollector::new(config.metrics_export_enabled)),
                repository: MetricsRepository::with_datastore(datastore),
                datastore_info,
                database_location: database_location.into(),
                sampling_interval_secs: config.metrics_sampling_interval_secs,
                flush_interval_secs: config.metrics_flush_interval_secs,
            }),
        })
    }

    pub fn health(&self) -> ServerHealth {
        ServerHealth {
            status: if self.main_database_ok() {
                "ok".to_string()
            } else {
                "degraded".to_string()
            },
            datastore_location: self.inner.database_location.clone(),
        }
    }

    pub fn dashboard(&self) -> OperationsDashboard {
        read_lock(&self.inner.collector).dashboard()
    }

    pub fn resource_history(&self, input: OperationsHistoryInput) -> Result<ResourceHistory> {
        self.inner.repository.load_resource_history(input)
    }

    pub fn request_history(&self, input: OperationsHistoryInput) -> Result<RequestHistory> {
        self.inner.repository.load_request_history(input)
    }

    pub fn record_upload(&self, remote: bool, bytes: u64) {
        read_write_lock(&self.inner.collector).record_upload(remote, bytes, TimestampMs::now().0);
    }
    pub fn upload_history(&self, input: OperationsHistoryInput) -> Result<Vec<super::model::UploadHistoryPoint>> {
        self.inner.repository.load_upload_history(input)
    }
    pub fn viewing_history(&self) -> Result<Vec<super::model::ViewingSession>> {
        self.inner.repository.viewing_history()
    }

    pub fn play_statistics(&self, days: u32, utc_offset_minutes: i32) -> Result<super::model::PlayStatistics> {
        self.inner.repository.play_statistics(days, utc_offset_minutes)
    }

    pub fn viewer_overview(&self) -> Result<Vec<super::model::ViewerOverview>> {
        self.inner.repository.viewer_overview()
    }

    pub fn viewer_history(&self, user_id: String, cursor: Option<String>, limit: u32) -> Result<super::model::ViewerHistoryPage> {
        self.inner.repository.viewer_history(user_id, cursor, limit)
    }

    pub fn record_http_request(&self, metric: HttpRequestMetric) {
        let observed_at_ms = TimestampMs::now().0;
        let outcome = classify_request_outcome(metric.status_code, metric.execution_error);
        let is_error = !matches!(outcome, RequestOutcomeClass::Success);

        read_write_lock(&self.inner.collector).record_request(
            metric.route,
            outcome,
            metric.duration.as_secs_f64() * 1000.0,
            observed_at_ms,
            is_error,
        );
    }

    pub fn record_host_sample(&self, sample: HostSample) {
        read_write_lock(&self.inner.collector).record_host_sample(sample);
    }

    pub fn record_sampler_error(&self, observed_at_ms: u64) {
        read_write_lock(&self.inner.collector).record_sampler_error(observed_at_ms);
    }

    pub fn record_streaming_snapshot(&self, snapshot: StreamingSnapshot) {
        read_write_lock(&self.inner.collector)
            .record_streaming_snapshot(snapshot, TimestampMs::now().0);
    }

    pub fn record_stream_worker_started(&self, method: PlaybackMethod, startup_latency_ms: f64) {
        read_write_lock(&self.inner.collector).record_stream_worker_started(
            method,
            startup_latency_ms,
            TimestampMs::now().0,
        );
    }

    pub fn record_stream_worker_failed(&self, method: PlaybackMethod) {
        read_write_lock(&self.inner.collector)
            .record_stream_worker_failed(method, TimestampMs::now().0);
    }

    pub fn record_stream_capacity_rejection(&self) {
        read_write_lock(&self.inner.collector)
            .record_stream_capacity_rejection(TimestampMs::now().0);
    }

    pub fn record_seek_restart(&self) {
        read_write_lock(&self.inner.collector).record_seek_restart(TimestampMs::now().0);
    }

    pub fn record_subtitle_artifact_failure(&self) {
        read_write_lock(&self.inner.collector)
            .record_subtitle_artifact_failure(TimestampMs::now().0);
    }

    pub fn record_seek_artifact_failure(&self) {
        read_write_lock(&self.inner.collector).record_seek_artifact_failure(TimestampMs::now().0);
    }

    pub fn record_hls_workspace_cleanup(&self, removed_count: u64) {
        read_write_lock(&self.inner.collector)
            .record_hls_workspace_cleanup(removed_count, TimestampMs::now().0);
    }

    pub fn flush_dirty_buckets(&self) -> Result<()> {
        let deltas = read_write_lock(&self.inner.collector).take_dirty_buckets();

        match self.inner.repository.flush_deltas(&deltas) {
            Ok(()) => {
                read_write_lock(&self.inner.collector).record_flush_success(TimestampMs::now().0);
                Ok(())
            }
            Err(error) => {
                read_write_lock(&self.inner.collector).restore_dirty_buckets(deltas);
                Err(error)
            }
        }
    }

    pub fn compact_and_retain(&self) -> Result<()> {
        self.inner
            .repository
            .compact_and_retain(TimestampMs::now().0)
    }

    pub fn main_database_ok(&self) -> bool {
        let datastore_info = self.inner.datastore_info.clone();
        wait_for_sql(async move { datastore_info.load().await }).is_ok()
    }

    pub fn sampling_interval_secs(&self) -> u64 {
        self.inner.sampling_interval_secs
    }

    pub fn flush_interval_secs(&self) -> u64 {
        self.inner.flush_interval_secs
    }

    pub fn prometheus_text(&self) -> String {
        let snapshot = self
            .inner
            .collector
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .prometheus_snapshot();
        let mut out = String::new();

        for (key, name, help) in [
            (MetricKey::VoltCpuPercent, "volt_process_cpu_percent", "Volt and child process CPU as a percent of whole-host capacity."),
            (MetricKey::VoltMemoryUsedBytes, "volt_process_memory_used_bytes", "Volt and child process resident memory in bytes."),
        ] {
            if let Some(value) = snapshot.current_gauges.get(&key) {
                render_gauge(&mut out, name, help, *value, None);
            }
        }
        render_gauge(
            &mut out,
            "volt_host_cpu_percent",
            "Current host CPU usage percent.",
            snapshot
                .current_gauges
                .get(&MetricKey::HostCpuPercent)
                .copied()
                .unwrap_or_default(),
            None,
        );
        render_gauge(
            &mut out,
            "volt_host_memory_used_bytes",
            "Current host memory usage in bytes.",
            snapshot
                .current_gauges
                .get(&MetricKey::HostMemoryUsedBytes)
                .copied()
                .unwrap_or_default(),
            None,
        );
        render_gauge(
            &mut out,
            "volt_host_memory_total_bytes",
            "Current host total memory in bytes.",
            snapshot
                .current_gauges
                .get(&MetricKey::HostMemoryTotalBytes)
                .copied()
                .unwrap_or_default(),
            None,
        );
        render_gauge(
            &mut out,
            "volt_host_disk_used_bytes",
            "Current host used disk space in bytes.",
            snapshot
                .current_gauges
                .get(&MetricKey::HostDiskUsedBytes)
                .copied()
                .unwrap_or_default(),
            None,
        );
        render_gauge(
            &mut out,
            "volt_host_disk_total_bytes",
            "Current host total disk space in bytes.",
            snapshot
                .current_gauges
                .get(&MetricKey::HostDiskTotalBytes)
                .copied()
                .unwrap_or_default(),
            None,
        );
        render_gauge(
            &mut out,
            "volt_host_network_rx_bytes_total",
            "Current observed cumulative received network bytes.",
            snapshot
                .current_gauges
                .get(&MetricKey::HostNetworkRxBytes)
                .copied()
                .unwrap_or_default(),
            None,
        );
        render_gauge(
            &mut out,
            "volt_host_network_tx_bytes_total",
            "Current observed cumulative transmitted network bytes.",
            snapshot
                .current_gauges
                .get(&MetricKey::HostNetworkTxBytes)
                .copied()
                .unwrap_or_default(),
            None,
        );

        render_counter_header(
            &mut out,
            "volt_api_requests_total",
            "Total API requests observed by route and outcome.",
        );
        render_counter_header(
            &mut out,
            "volt_api_request_errors_total",
            "Total API requests classified as errors by route and outcome.",
        );
        render_counter_header(
            &mut out,
            "volt_api_request_duration_ms_sum",
            "Accumulated API request duration in milliseconds by route and outcome.",
        );
        render_counter_header(
            &mut out,
            "volt_api_request_duration_ms_count",
            "Observed API request durations by route and outcome.",
        );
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
                let labels = format!(
                    "route=\"{}\",outcome=\"{}\"",
                    route.as_str(),
                    outcome.as_str()
                );
                render_counter_sample(
                    &mut out,
                    "volt_api_requests_total",
                    &labels,
                    snapshot
                        .lifetime_aggregates
                        .get(&MetricKey::ApiRequestCount { route, outcome })
                        .map(|aggregate| aggregate.sum)
                        .unwrap_or_default(),
                );
                render_counter_sample(
                    &mut out,
                    "volt_api_request_errors_total",
                    &labels,
                    snapshot
                        .lifetime_aggregates
                        .get(&MetricKey::ApiRequestErrorCount { route, outcome })
                        .map(|aggregate| aggregate.sum)
                        .unwrap_or_default(),
                );

                let duration = snapshot
                    .lifetime_aggregates
                    .get(&MetricKey::ApiRequestDurationMs { route, outcome });
                render_counter_sample(
                    &mut out,
                    "volt_api_request_duration_ms_sum",
                    &labels,
                    duration.map(|aggregate| aggregate.sum).unwrap_or_default(),
                );
                render_counter_sample(
                    &mut out,
                    "volt_api_request_duration_ms_count",
                    &labels,
                    duration
                        .map(|aggregate| aggregate.count as f64)
                        .unwrap_or_default(),
                );
            }
        }

        render_gauge(
            &mut out,
            "volt_operations_sampler_healthy",
            "Whether the metrics sampler is currently healthy.",
            if snapshot.health.sampler_healthy {
                1.0
            } else {
                0.0
            },
            None,
        );
        render_gauge(
            &mut out,
            "volt_operations_exporter_enabled",
            "Whether the Prometheus exporter is enabled.",
            if snapshot.health.exporter_enabled {
                1.0
            } else {
                0.0
            },
            None,
        );
        render_gauge(
            &mut out,
            "volt_operations_last_sampler_error_at_ms",
            "Unix timestamp in milliseconds of the most recent sampler error.",
            snapshot.health.last_sampler_error_at_ms.unwrap_or_default() as f64,
            None,
        );
        render_gauge(
            &mut out,
            "volt_operations_last_successful_flush_at_ms",
            "Unix timestamp in milliseconds of the most recent successful metrics flush.",
            snapshot
                .health
                .last_successful_flush_at_ms
                .unwrap_or_default() as f64,
            None,
        );

        render_gauge(
            &mut out,
            "volt_playback_active_hls_workers",
            "Current number of active HLS stream workers.",
            snapshot
                .current_gauges
                .get(&MetricKey::ActiveHlsWorkers)
                .copied()
                .unwrap_or_default(),
            None,
        );
        render_gauge(
            &mut out,
            "volt_playback_worker_limit",
            "Configured maximum concurrent HLS stream workers.",
            snapshot
                .current_gauges
                .get(&MetricKey::PlaybackWorkerLimit)
                .copied()
                .unwrap_or_default(),
            None,
        );
        render_gauge(
            &mut out,
            "volt_playback_hls_workspace_usage_bytes",
            "Current HLS workspace usage in bytes.",
            snapshot
                .current_gauges
                .get(&MetricKey::PlaybackHlsWorkspaceUsageBytes)
                .copied()
                .unwrap_or_default(),
            None,
        );
        render_gauge(
            &mut out,
            "volt_playback_hls_workspace_budget_bytes",
            "Configured HLS workspace budget in bytes.",
            snapshot
                .current_gauges
                .get(&MetricKey::PlaybackHlsWorkspaceBudgetBytes)
                .copied()
                .unwrap_or_default(),
            None,
        );
        render_gauge(
            &mut out,
            "volt_playback_worker_ready_latency_ms",
            "Most recent HLS worker ready latency in milliseconds.",
            snapshot
                .current_gauges
                .get(&MetricKey::PlaybackWorkerReadyLatencyMs)
                .copied()
                .unwrap_or_default(),
            None,
        );
        for method in [
            PlaybackMethod::DirectFile,
            PlaybackMethod::HlsRemux,
            PlaybackMethod::HlsTranscode,
        ] {
            let labels = format!("method=\"{}\"", method.as_str());
            render_gauge(
                &mut out,
                "volt_playback_active_sessions",
                "Current active playback sessions by method.",
                snapshot
                    .current_gauges
                    .get(&MetricKey::ActivePlaybackSessions { method })
                    .copied()
                    .unwrap_or_default(),
                Some(&labels),
            );
        }
        for status in [
            crate::operations::registry::SeekArtifactMetricStatus::Ready,
            crate::operations::registry::SeekArtifactMetricStatus::Pending,
            crate::operations::registry::SeekArtifactMetricStatus::Failed,
        ] {
            let labels = format!("status=\"{}\"", status.as_str());
            render_gauge(
                &mut out,
                "volt_playback_seek_artifacts",
                "Current seek artifact counts by status.",
                snapshot
                    .current_gauges
                    .get(&MetricKey::SeekArtifacts { status })
                    .copied()
                    .unwrap_or_default(),
                Some(&labels),
            );
        }

        render_counter_header(
            &mut out,
            "volt_playback_worker_starts_total",
            "Total HLS worker starts by method.",
        );
        render_counter_header(
            &mut out,
            "volt_playback_worker_failures_total",
            "Total HLS worker failures by method.",
        );
        render_counter_header(
            &mut out,
            "volt_playback_worker_startup_ms_sum",
            "Accumulated worker startup latency in milliseconds by method.",
        );
        render_counter_header(
            &mut out,
            "volt_playback_worker_startup_ms_count",
            "Observed worker startup latency samples by method.",
        );
        for method in [PlaybackMethod::HlsRemux, PlaybackMethod::HlsTranscode] {
            let labels = format!("method=\"{}\"", method.as_str());
            render_counter_sample(
                &mut out,
                "volt_playback_worker_starts_total",
                &labels,
                snapshot
                    .lifetime_aggregates
                    .get(&MetricKey::PlaybackWorkerStarts { method })
                    .map(|aggregate| aggregate.sum)
                    .unwrap_or_default(),
            );
            render_counter_sample(
                &mut out,
                "volt_playback_worker_failures_total",
                &labels,
                snapshot
                    .lifetime_aggregates
                    .get(&MetricKey::PlaybackWorkerFailures { method })
                    .map(|aggregate| aggregate.sum)
                    .unwrap_or_default(),
            );
            let startup = snapshot
                .lifetime_aggregates
                .get(&MetricKey::PlaybackWorkerStartupMs { method });
            render_counter_sample(
                &mut out,
                "volt_playback_worker_startup_ms_sum",
                &labels,
                startup.map(|aggregate| aggregate.sum).unwrap_or_default(),
            );
            render_counter_sample(
                &mut out,
                "volt_playback_worker_startup_ms_count",
                &labels,
                startup
                    .map(|aggregate| aggregate.count as f64)
                    .unwrap_or_default(),
            );
        }

        render_counter_header(
            &mut out,
            "volt_playback_worker_capacity_rejections_total",
            "Total playback worker admission rejections.",
        );
        render_counter_sample(
            &mut out,
            "volt_playback_worker_capacity_rejections_total",
            "",
            snapshot
                .lifetime_aggregates
                .get(&MetricKey::PlaybackWorkerCapacityRejections)
                .map(|aggregate| aggregate.sum)
                .unwrap_or_default(),
        );
        render_counter_header(
            &mut out,
            "volt_playback_seek_restarts_total",
            "Total HLS seek restarts.",
        );
        render_counter_sample(
            &mut out,
            "volt_playback_seek_restarts_total",
            "",
            snapshot
                .lifetime_aggregates
                .get(&MetricKey::PlaybackSeekRestarts)
                .map(|aggregate| aggregate.sum)
                .unwrap_or_default(),
        );
        render_counter_header(
            &mut out,
            "volt_playback_seek_artifact_failures_total",
            "Total seek artifact derivation failures.",
        );
        render_counter_sample(
            &mut out,
            "volt_playback_seek_artifact_failures_total",
            "",
            snapshot
                .lifetime_aggregates
                .get(&MetricKey::SeekArtifactFailures)
                .map(|aggregate| aggregate.sum)
                .unwrap_or_default(),
        );
        render_counter_header(
            &mut out,
            "volt_playback_subtitle_artifact_failures_total",
            "Total subtitle artifact derivation failures.",
        );
        render_counter_sample(
            &mut out,
            "volt_playback_subtitle_artifact_failures_total",
            "",
            snapshot
                .lifetime_aggregates
                .get(&MetricKey::SubtitleArtifactFailures)
                .map(|aggregate| aggregate.sum)
                .unwrap_or_default(),
        );
        render_counter_header(
            &mut out,
            "volt_playback_hls_workspace_cleanups_total",
            "Total HLS workspace cleanup removals.",
        );
        render_counter_sample(
            &mut out,
            "volt_playback_hls_workspace_cleanups_total",
            "",
            snapshot
                .lifetime_aggregates
                .get(&MetricKey::PlaybackHlsWorkspaceCleanups)
                .map(|aggregate| aggregate.sum)
                .unwrap_or_default(),
        );

        out
    }
}

fn classify_request_outcome(status_code: u16, execution_error: bool) -> RequestOutcomeClass {
    if execution_error && status_code < 500 {
        return RequestOutcomeClass::ClientError;
    }

    match status_code {
        200..=299 | 101 => RequestOutcomeClass::Success,
        400..=499 => RequestOutcomeClass::ClientError,
        500..=599 => RequestOutcomeClass::ServerError,
        _ => RequestOutcomeClass::Other,
    }
}

fn render_gauge(output: &mut String, name: &str, help: &str, value: f64, labels: Option<&str>) {
    let _ = writeln!(output, "# HELP {name} {help}");
    let _ = writeln!(output, "# TYPE {name} gauge");
    if let Some(labels) = labels.filter(|labels| !labels.is_empty()) {
        let _ = writeln!(output, "{name}{{{labels}}} {value}");
    } else {
        let _ = writeln!(output, "{name} {value}");
    }
}

fn render_counter_header(output: &mut String, name: &str, help: &str) {
    let _ = writeln!(output, "# HELP {name} {help}");
    let _ = writeln!(output, "# TYPE {name} counter");
}

fn render_counter_sample(output: &mut String, name: &str, labels: &str, value: f64) {
    if labels.is_empty() {
        let _ = writeln!(output, "{name} {value}");
    } else {
        let _ = writeln!(output, "{name}{{{labels}}} {value}");
    }
}

fn read_lock<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn read_write_lock<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock.write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use std::panic;
    use std::time::Duration;

    use tempfile::tempdir;
    use volt_model::common::time::TimestampMs;
    use volt_model::playback::model::PlaybackMethod;

    use super::OperationsService;
    use crate::config::AppConfig;
    use crate::operations::model::{
        HostSample, HttpRequestMetric, OperationsHistoryInput, StreamingSnapshot,
    };
    use crate::operations::registry::RouteGroup;
    use crate::persistence::assembly::DatastoreAssembly;
    use crate::persistence::migrations::MigrationMode;

    fn operations_service(config: AppConfig) -> anyhow::Result<OperationsService> {
        let datastore = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(DatastoreAssembly::connect(
                config.datastore_config(MigrationMode::Apply)?,
            ))?;
        let database_location = datastore.config().safe_database_url().to_string();
        OperationsService::new(
            config,
            datastore.datastore_info_store(),
            database_location,
            datastore.datastore(),
        )
    }

    #[test]
    fn request_history_tracks_counter_deltas_across_flushes() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let mut config = AppConfig::default();
        config.database_path = temp.path().join("volt.sqlite3");

        let service = operations_service(config)?;
        service.record_http_request(HttpRequestMetric {
            route: RouteGroup::Graphql,
            status_code: 200,
            duration: Duration::from_millis(12),
            execution_error: false,
        });
        service.flush_dirty_buckets()?;
        service.record_http_request(HttpRequestMetric {
            route: RouteGroup::Graphql,
            status_code: 500,
            duration: Duration::from_millis(22),
            execution_error: false,
        });
        service.flush_dirty_buckets()?;

        let now_ms = TimestampMs::now().0;
        let history = service.request_history(OperationsHistoryInput {
            start_ms: Some(now_ms.saturating_sub(60_000)),
            end_ms: Some(now_ms + 60_000),
        })?;

        assert_eq!(history.points.len(), 1);
        assert_eq!(history.points[0].request_count, 2);
        assert_eq!(history.points[0].error_count, 1);
        Ok(())
    }

    #[test]
    fn dashboard_uses_latest_host_and_request_samples() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let mut config = AppConfig::default();
        config.database_path = temp.path().join("volt.sqlite3");

        let service = operations_service(config)?;
        service.record_host_sample(HostSample {
            observed_at_ms: 1_000,
            volt_cpu_percent: Some(2.5),
            volt_memory_used_bytes: Some(25),
            cpu_percent: 12.5,
            memory_used_bytes: 100,
            memory_total_bytes: 200,
            disk_used_bytes: 300,
            disk_total_bytes: 400,
            network_rx_bytes: 1000,
            network_tx_bytes: 2000,
            database_ok: true,
        });
        service.record_host_sample(HostSample {
            observed_at_ms: 6_000,
            volt_cpu_percent: Some(2.5),
            volt_memory_used_bytes: Some(25),
            cpu_percent: 24.0,
            memory_used_bytes: 110,
            memory_total_bytes: 200,
            disk_used_bytes: 320,
            disk_total_bytes: 400,
            network_rx_bytes: 1600,
            network_tx_bytes: 2600,
            database_ok: true,
        });
        service.record_http_request(HttpRequestMetric {
            route: RouteGroup::Health,
            status_code: 200,
            duration: Duration::from_millis(9),
            execution_error: false,
        });

        let dashboard = service.dashboard();
        assert_eq!(dashboard.resources.cpu_percent, 24.0);
        assert_eq!(dashboard.resources.volt_cpu_percent, Some(2.5));
        assert_eq!(dashboard.resources.volt_memory_used_bytes, Some(25));
        assert_eq!(dashboard.resources.memory_used_bytes, 110);
        assert!(dashboard.resources.rx_bytes_per_sec > 0.0);
        assert!(dashboard.requests.requests_per_minute >= 1.0);
        Ok(())
    }

    #[test]
    fn resource_history_preserves_unknown_process_metrics_and_measured_zero() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let mut config = AppConfig::default();
        config.database_path = temp.path().join("volt.sqlite3");
        let service = operations_service(config)?;
        let mut sample = HostSample {
            observed_at_ms: 10_000, cpu_percent: 40.0,
            volt_cpu_percent: None, volt_memory_used_bytes: None,
            memory_used_bytes: 100, memory_total_bytes: 200,
            disk_used_bytes: 300, disk_total_bytes: 400,
            network_rx_bytes: 1000, network_tx_bytes: 2000, database_ok: true,
        };
        service.record_host_sample(sample.clone());
        sample.observed_at_ms = 70_000;
        sample.volt_cpu_percent = Some(0.0);
        sample.volt_memory_used_bytes = Some(25);
        sample.network_tx_bytes = 602_000;
        service.record_host_sample(sample.clone());
        sample.observed_at_ms = 80_000;
        sample.volt_cpu_percent = Some(10.0);
        service.record_host_sample(sample.clone());
        service.flush_dirty_buckets()?;
        let history = service.resource_history(OperationsHistoryInput { start_ms: Some(0), end_ms: Some(120_000) })?;
        assert_eq!(history.points.len(), 2);
        assert_eq!(history.points[0].volt_cpu_percent, None);
        assert_eq!(history.points[0].volt_memory_used_bytes, None);
        assert_eq!(history.points[1].volt_cpu_percent, Some(5.0));
        assert_eq!(history.points[1].volt_memory_used_bytes, Some(25));
        assert_eq!(history.points[1].tx_bytes_per_sec, 5000.0);
        assert!(service.prometheus_text().contains("volt_process_cpu_percent 10"));
        sample.volt_cpu_percent = None;
        sample.volt_memory_used_bytes = None;
        service.record_host_sample(sample);
        assert_eq!(service.dashboard().resources.volt_cpu_percent, None);
        assert!(!service.prometheus_text().contains("volt_process_cpu_percent"));
        Ok(())
    }

    #[test]
    fn poisoned_collector_lock_does_not_panic_subsequent_reads_or_writes() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let mut config = AppConfig::default();
        config.database_path = temp.path().join("volt.sqlite3");

        let service = operations_service(config)?;
        let _ = panic::catch_unwind(panic::AssertUnwindSafe(|| {
            let _guard = service.inner.collector.write().expect("test write lock");
            panic!("poison the collector lock");
        }));

        service.record_http_request(HttpRequestMetric {
            route: RouteGroup::Graphql,
            status_code: 200,
            duration: Duration::from_millis(4),
            execution_error: false,
        });
        let dashboard = service.dashboard();
        assert!(dashboard.requests.requests_per_minute >= 1.0);
        Ok(())
    }

    #[test]
    fn prometheus_text_emits_help_and_type_once_per_metric_family() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let mut config = AppConfig::default();
        config.database_path = temp.path().join("volt.sqlite3");

        let service = operations_service(config)?;
        service.record_http_request(HttpRequestMetric {
            route: RouteGroup::Graphql,
            status_code: 200,
            duration: Duration::from_millis(12),
            execution_error: false,
        });
        service.record_http_request(HttpRequestMetric {
            route: RouteGroup::Health,
            status_code: 500,
            duration: Duration::from_millis(22),
            execution_error: false,
        });

        let text = service.prometheus_text();
        assert_eq!(text.matches("# HELP volt_api_requests_total ").count(), 1);
        assert_eq!(
            text.matches("# TYPE volt_api_requests_total counter")
                .count(),
            1
        );
        assert_eq!(
            text.matches("# HELP volt_api_request_duration_ms_sum ")
                .count(),
            1
        );
        Ok(())
    }

    #[test]
    fn streaming_metrics_are_reflected_in_dashboard_and_prometheus() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let mut config = AppConfig::default();
        config.database_path = temp.path().join("volt.sqlite3");

        let service = operations_service(config)?;
        service.record_streaming_snapshot(StreamingSnapshot {
            active_direct_file_sessions: 2,
            active_hls_remux_sessions: 1,
            active_hls_transcode_sessions: 1,
            active_hls_workers: 2,
            worker_limit: 4,
            workspace_usage_bytes: 1_024,
            workspace_budget_bytes: 4_096,
            ..StreamingSnapshot::default()
        });
        service.record_stream_worker_started(PlaybackMethod::HlsTranscode, 250.0);
        service.record_stream_worker_failed(PlaybackMethod::HlsTranscode);
        service.record_stream_capacity_rejection();
        service.record_seek_artifact_failure();
        service.record_subtitle_artifact_failure();
        service.record_hls_workspace_cleanup(3);

        let dashboard = service.dashboard();
        assert_eq!(dashboard.streaming.active_hls_workers, 2);
        assert_eq!(dashboard.streaming.transcode_starts_total, 1);
        assert_eq!(dashboard.streaming.transcode_failures_total, 1);
        assert_eq!(dashboard.streaming.worker_capacity_rejections_total, 1);
        assert_eq!(dashboard.streaming.seek_artifact_failures_total, 1);
        assert_eq!(dashboard.streaming.subtitle_artifact_failures_total, 1);
        assert_eq!(dashboard.streaming.hls_workspace_cleanups_total, 3);

        let text = service.prometheus_text();
        assert!(text.contains("volt_playback_active_sessions{method=\"hls_transcode\"} 1"));
        assert!(text.contains("volt_playback_worker_starts_total{method=\"hls_transcode\"} 1"));
        assert!(text.contains("volt_playback_worker_failures_total{method=\"hls_transcode\"} 1"));
        assert!(text.contains("volt_playback_worker_capacity_rejections_total 1"));
        assert!(text.contains("volt_playback_seek_artifact_failures_total 1"));
        assert!(text.contains("volt_playback_subtitle_artifact_failures_total 1"));
        Ok(())
    }
}
