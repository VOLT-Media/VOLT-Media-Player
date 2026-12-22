use anyhow::{Context, Result, anyhow, bail};
use std::collections::{BTreeMap, HashMap};
use volt_model::common::time::TimestampMs;

use crate::operations::collector::MetricDelta;
use crate::operations::model::{
    HistoryResolution, OperationsHistoryInput, RequestHistory, RequestHistoryPoint,
    ResourceHistory, ResourceHistoryPoint,
};
use crate::operations::registry::{MetricKey, all_request_metric_keys};
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{
    SqlArg, SqlExec, SqlRow, SqlRuntime, SqlTx, StoreDatastore,
};

const MINUTE_RETENTION_MS: u64 = 30 * 24 * 60 * 60 * 1000;
mod play_statistics;
mod viewers;
const HOUR_RETENTION_MS: u64 = 365 * 24 * 60 * 60 * 1000;
const HOUR_RESOLUTION_THRESHOLD_MS: u64 = 48 * 60 * 60 * 1000;

#[derive(Debug, Clone)]
pub struct MetricsRepository {
    datastore: StoreDatastore,
}

#[derive(Debug, Clone)]
struct StoredMetricRow {
    metric_key: String,
    bucket_start_ms: u64,
    count: u64,
    sum: f64,
    min: f64,
    max: f64,
    last: f64,
}

impl MetricsRepository {
    pub(crate) fn with_datastore(datastore: StoreDatastore) -> Self {
        Self { datastore }
    }

    pub fn flush_deltas(&self, deltas: &[MetricDelta]) -> Result<()> {
        if deltas.is_empty() {
            return Ok(());
        }

        let datastore = self.datastore.clone();
        let deltas = deltas.to_vec();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "metrics_flush_deltas", move |tx| {
                let deltas = deltas.clone();
                Box::pin(async move {
                    for delta in &deltas {
                        SqlRuntime::execute(
                            SqlExec::Tx(tx),
                            "
                            insert into minute_metrics (
                                metric_key,
                                bucket_start_ms,
                                count,
                                sum,
                                min,
                                max,
                                last
                            )
                            values ({}, {}, {}, {}, {}, {}, {})
                            on conflict(metric_key, bucket_start_ms) do update set
                                count = minute_metrics.count + excluded.count,
                                sum = minute_metrics.sum + excluded.sum,
                                min = case
                                    when minute_metrics.min < excluded.min
                                    then minute_metrics.min
                                    else excluded.min
                                end,
                                max = case
                                    when minute_metrics.max > excluded.max
                                    then minute_metrics.max
                                    else excluded.max
                                end,
                                last = excluded.last
                            ",
                            &[
                                SqlArg::Text(delta.key.render()),
                                SqlArg::I64(i64_from_u64(
                                    delta.bucket_start_ms,
                                    "bucket_start_ms",
                                )?),
                                SqlArg::I64(i64_from_u64(delta.aggregate.count, "count")?),
                                SqlArg::F64(delta.aggregate.sum),
                                SqlArg::F64(delta.aggregate.min),
                                SqlArg::F64(delta.aggregate.max),
                                SqlArg::F64(delta.aggregate.last),
                            ],
                        )
                        .await?;
                    }
                    Ok(())
                })
            })
            .await
        })
    }

    pub fn compact_and_retain(&self, now_ms: u64) -> Result<()> {
        let current_hour_start = hour_bucket_start(now_ms);
        let minute_rows = self.query_rows(
            MetricTable::Minute,
            None,
            None,
            Some(current_hour_start.saturating_sub(1)),
        )?;

        let mut hour_buckets = HashMap::<(String, u64), StoredMetricRow>::new();
        for row in minute_rows {
            let hour_start = hour_bucket_start(row.bucket_start_ms);
            let key = (row.metric_key.clone(), hour_start);
            hour_buckets
                .entry(key)
                .and_modify(|aggregate| {
                    aggregate.count += row.count;
                    aggregate.sum += row.sum;
                    aggregate.min = aggregate.min.min(row.min);
                    aggregate.max = aggregate.max.max(row.max);
                    if row.bucket_start_ms >= aggregate.bucket_start_ms {
                        aggregate.last = row.last;
                    }
                })
                .or_insert(StoredMetricRow {
                    metric_key: row.metric_key,
                    bucket_start_ms: hour_start,
                    count: row.count,
                    sum: row.sum,
                    min: row.min,
                    max: row.max,
                    last: row.last,
                });
        }

        let datastore = self.datastore.clone();
        let hour_rows = hour_buckets.into_values().collect::<Vec<_>>();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "metrics_compact_and_retain", move |tx| {
                let hour_rows = hour_rows.clone();
                Box::pin(async move {
                    for row in &hour_rows {
                        upsert_hour_metric_tx(tx, row).await?;
                    }
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "delete from minute_metrics where bucket_start_ms < {}",
                        &[SqlArg::I64(i64_from_u64(
                            now_ms.saturating_sub(MINUTE_RETENTION_MS),
                            "minute_retention_cutoff",
                        )?)],
                    )
                    .await?;
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "delete from hour_metrics where bucket_start_ms < {}",
                        &[SqlArg::I64(i64_from_u64(
                            now_ms.saturating_sub(HOUR_RETENTION_MS),
                            "hour_retention_cutoff",
                        )?)],
                    )
                    .await?;
                    Ok(())
                })
            })
            .await
        })
    }

    pub fn load_resource_history(&self, input: OperationsHistoryInput) -> Result<ResourceHistory> {
        let window = normalize_window(input)?;
        let metric_keys = resource_metric_keys();
        let rows = self.query_rows(
            window.table,
            Some(metric_keys.as_slice()),
            Some(window.start_ms),
            Some(window.end_ms),
        )?;

        #[derive(Default)]
        struct ResourcePointBuilder {
            cpu_sum: f64,
            cpu_count: u64,
            volt_cpu_sum: f64,
            volt_cpu_count: u64,
            volt_memory_used_bytes: Option<u64>,
            network_tx_rate: Option<f64>,
            memory_used_bytes: Option<u64>,
            memory_total_bytes: Option<u64>,
            disk_used_bytes: Option<u64>,
            disk_total_bytes: Option<u64>,
            network_rx_bytes: Option<u64>,
            network_tx_bytes: Option<u64>,
        }

        let mut points = BTreeMap::<u64, ResourcePointBuilder>::new();
        for row in rows {
            let point = points.entry(row.bucket_start_ms).or_default();
            match row.metric_key.as_str() {
                "host_cpu_percent" => {
                    point.cpu_sum += row.sum;
                    point.cpu_count += row.count;
                }
                "volt_cpu_percent" => {
                    point.volt_cpu_sum += row.sum;
                    point.volt_cpu_count += row.count;
                }
                "volt_memory_used_bytes" => point.volt_memory_used_bytes = Some(row.last.max(0.0) as u64),
                "host_network_tx_bytes_per_second" if row.count > 0 => point.network_tx_rate = Some(row.sum / row.count as f64),
                "host_memory_used_bytes" => {
                    point.memory_used_bytes = Some(row.last.max(0.0) as u64)
                }
                "host_memory_total_bytes" => {
                    point.memory_total_bytes = Some(row.last.max(0.0) as u64)
                }
                "host_disk_used_bytes" => point.disk_used_bytes = Some(row.last.max(0.0) as u64),
                "host_disk_total_bytes" => point.disk_total_bytes = Some(row.last.max(0.0) as u64),
                "host_network_rx_bytes" => point.network_rx_bytes = Some(row.last.max(0.0) as u64),
                "host_network_tx_bytes" => point.network_tx_bytes = Some(row.last.max(0.0) as u64),
                _ => {}
            }
        }

        let mut previous_network: Option<(u64, u64, u64)> = None;
        let mut history_points = Vec::with_capacity(points.len());
        for (occurred_at_ms, point) in points {
            let (rx_bytes_per_sec, tx_bytes_per_sec) = previous_network
                .and_then(|(previous_at_ms, previous_rx, previous_tx)| {
                    let elapsed_ms = occurred_at_ms.saturating_sub(previous_at_ms);
                    if elapsed_ms == 0 {
                        return None;
                    }

                    Some((
                        point
                            .network_rx_bytes
                            .unwrap_or(previous_rx)
                            .saturating_sub(previous_rx) as f64
                            * 1000.0
                            / elapsed_ms as f64,
                        point
                            .network_tx_bytes
                            .unwrap_or(previous_tx)
                            .saturating_sub(previous_tx) as f64
                            * 1000.0
                            / elapsed_ms as f64,
                    ))
                })
                .unwrap_or((0.0, 0.0));

            previous_network = Some((
                occurred_at_ms,
                point.network_rx_bytes.unwrap_or_default(),
                point.network_tx_bytes.unwrap_or_default(),
            ));

            history_points.push(ResourceHistoryPoint {
                occurred_at_ms,
                cpu_percent: if point.cpu_count == 0 {
                    0.0
                } else {
                    point.cpu_sum / point.cpu_count as f64
                },
                volt_cpu_percent: (point.volt_cpu_count > 0).then(|| point.volt_cpu_sum / point.volt_cpu_count as f64),
                volt_memory_used_bytes: point.volt_memory_used_bytes,
                memory_used_bytes: point.memory_used_bytes.unwrap_or_default(),
                memory_total_bytes: point.memory_total_bytes.unwrap_or_default(),
                disk_used_bytes: point.disk_used_bytes.unwrap_or_default(),
                disk_total_bytes: point.disk_total_bytes.unwrap_or_default(),
                rx_bytes_per_sec,
                tx_bytes_per_sec: point.network_tx_rate.unwrap_or(tx_bytes_per_sec),
            });
        }

        Ok(ResourceHistory {
            resolution: window.resolution,
            points: history_points,
        })
    }

    pub fn load_request_history(&self, input: OperationsHistoryInput) -> Result<RequestHistory> {
        let window = normalize_window(input)?;
        let keys = all_request_metric_keys()
            .into_iter()
            .map(MetricKey::render)
            .collect::<Vec<_>>();
        let rows = self.query_rows(
            window.table,
            Some(keys.as_slice()),
            Some(window.start_ms),
            Some(window.end_ms),
        )?;

        #[derive(Default)]
        struct RequestPointBuilder {
            request_count: u64,
            error_count: u64,
            duration_count: u64,
            duration_sum: f64,
            duration_min: Option<f64>,
            duration_max: Option<f64>,
        }

        let mut points = BTreeMap::<u64, RequestPointBuilder>::new();
        for row in rows {
            let point = points.entry(row.bucket_start_ms).or_default();
            if row.metric_key.starts_with("api_request_count|") {
                point.request_count += row.sum.max(0.0) as u64;
            } else if row.metric_key.starts_with("api_request_error_count|") {
                point.error_count += row.sum.max(0.0) as u64;
            } else if row.metric_key.starts_with("api_request_duration_ms|") {
                point.duration_count += row.count;
                point.duration_sum += row.sum;
                point.duration_min = Some(match point.duration_min {
                    Some(current) => current.min(row.min),
                    None => row.min,
                });
                point.duration_max = Some(match point.duration_max {
                    Some(current) => current.max(row.max),
                    None => row.max,
                });
            }
        }

        Ok(RequestHistory {
            resolution: window.resolution,
            points: points
                .into_iter()
                .map(|(occurred_at_ms, point)| RequestHistoryPoint {
                    occurred_at_ms,
                    request_count: point.request_count,
                    error_count: point.error_count,
                    average_duration_ms: if point.duration_count == 0 {
                        0.0
                    } else {
                        point.duration_sum / point.duration_count as f64
                    },
                    min_duration_ms: point.duration_min.unwrap_or_default(),
                    max_duration_ms: point.duration_max.unwrap_or_default(),
                })
                .collect(),
        })
    }

    pub fn load_upload_history(
        &self,
        input: OperationsHistoryInput,
    ) -> Result<Vec<super::model::UploadHistoryPoint>> {
        let window = normalize_window(input)?;
        let keys = vec![
            MetricKey::HttpUploadBytes { remote: false }.render(),
            MetricKey::HttpUploadBytes { remote: true }.render(),
        ];
        let rows = self.query_rows(
            window.table,
            Some(&keys),
            Some(window.start_ms),
            Some(window.end_ms),
        )?;
        let seconds = if window.resolution == HistoryResolution::Hour {
            3600.0
        } else {
            60.0
        };
        let mut points = BTreeMap::new();
        for row in rows {
            let point =
                points
                    .entry(row.bucket_start_ms)
                    .or_insert(super::model::UploadHistoryPoint {
                        occurred_at_ms: row.bucket_start_ms,
                        local_bytes_per_sec: 0.0,
                        remote_bytes_per_sec: 0.0,
                    });
            if row.metric_key == keys[0] {
                point.local_bytes_per_sec = row.sum / seconds;
            } else {
                point.remote_bytes_per_sec = row.sum / seconds;
            }
        }
        Ok(points.into_values().collect())
    }

    pub fn viewing_history(&self) -> Result<Vec<super::model::ViewingSession>> {
        let datastore = self.datastore.clone();
        let now = TimestampMs::now().0;
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(datastore.read_exec(),
                "SELECT p.playback_session_id, p.user_id, u.display_name, d.name AS device_name, d.platform,
                        COALESCE(m.title, e.title, 'Unavailable title') AS title,
                        p.mode, p.state, p.position_ms, p.runtime_ms, p.started_at_ms, p.updated_at_ms,
                        p.last_heartbeat_at_ms, p.stopped_at_ms
                 FROM playback_sessions p
                 JOIN users u ON u.user_id = p.user_id JOIN devices d ON d.device_id = p.device_id
                 LEFT JOIN movies m ON p.item_kind = 'movie' AND m.movie_id = p.item_id
                 LEFT JOIN episodes e ON p.item_kind = 'episode' AND e.episode_id = p.item_id
                 ORDER BY p.updated_at_ms DESC LIMIT 200", &[]).await?;
            rows.iter()
                .map(|row| {
                    Ok(super::model::ViewingSession {
                        id: row.text("playback_session_id")?,
                        user_id: row.text("user_id")?,
                        user_name: row.text("display_name")?,
                        device_name: row.text("device_name")?,
                        platform: row.text("platform")?,
                        title: row.text("title")?,
                        mode: row.text("mode")?,
                        state: row.text("state")?,
                        position_ms: u64_from_i64(row.i64("position_ms")?, "position_ms")?,
                        runtime_ms: row.opt_i64("runtime_ms")?.map(|value| value.max(0) as u64),
                        started_at_ms: row.i64("started_at_ms")?.max(0) as u64,
                        updated_at_ms: row.i64("updated_at_ms")?.max(0) as u64,
                        active: !matches!(
                            row.text("state")?.as_str(),
                            "ended" | "stopped" | "failed" | "idle"
                        ) && row.opt_i64("stopped_at_ms")?.is_none()
                            && row.i64("last_heartbeat_at_ms")?.max(0) as u64
                                > now.saturating_sub(crate::playback::SILENT_AFTER_MS),
                    })
                })
                .collect()
        })
    }

    fn query_rows(
        &self,
        table: MetricTable,
        metric_keys: Option<&[String]>,
        start_ms: Option<u64>,
        end_ms: Option<u64>,
    ) -> Result<Vec<StoredMetricRow>> {
        let datastore = self.datastore.clone();
        // `MetricTable` constrains the SQL identifier to a fixed enum so this
        // interpolation never accepts caller-provided strings.
        let mut sql = format!(
            "
            select metric_key, bucket_start_ms, count, sum, min, max, last
            from {}
            ",
            table.as_sql_identifier(),
        );
        let mut clauses = Vec::new();
        let mut params = Vec::<SqlArg>::new();

        if let Some(metric_keys) = metric_keys {
            if metric_keys.is_empty() {
                return Ok(Vec::new());
            }
            let placeholders = sql_in_clause(metric_keys.len());
            clauses.push(format!("metric_key in ({placeholders})"));
            params.extend(metric_keys.iter().cloned().map(SqlArg::Text));
        }
        if let Some(start_ms) = start_ms {
            clauses.push("bucket_start_ms >= {}".to_string());
            params.push(SqlArg::I64(i64_from_u64(start_ms, "start_ms")?));
        }
        if let Some(end_ms) = end_ms {
            clauses.push("bucket_start_ms <= {}".to_string());
            params.push(SqlArg::I64(i64_from_u64(end_ms, "end_ms")?));
        }
        if !clauses.is_empty() {
            sql.push_str(" where ");
            sql.push_str(&clauses.join(" and "));
        }
        sql.push_str(" order by bucket_start_ms asc, metric_key asc");

        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(datastore.read_exec(), &sql, &params).await?;
            rows.iter().map(map_metric_row).collect()
        })
    }
}

async fn upsert_hour_metric_tx(transaction: &mut SqlTx<'_>, row: &StoredMetricRow) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "
        insert into hour_metrics (
            metric_key,
            bucket_start_ms,
            count,
            sum,
            min,
            max,
            last
        )
        values ({}, {}, {}, {}, {}, {}, {})
        on conflict(metric_key, bucket_start_ms) do update set
            count = excluded.count,
            sum = excluded.sum,
            min = excluded.min,
            max = excluded.max,
            last = excluded.last
        ",
        &[
            SqlArg::Text(row.metric_key.clone()),
            SqlArg::I64(i64_from_u64(row.bucket_start_ms, "bucket_start_ms")?),
            SqlArg::I64(i64_from_u64(row.count, "count")?),
            SqlArg::F64(row.sum),
            SqlArg::F64(row.min),
            SqlArg::F64(row.max),
            SqlArg::F64(row.last),
        ],
    )
    .await?;
    Ok(())
}

fn map_metric_row(row: &SqlRow) -> Result<StoredMetricRow> {
    Ok(StoredMetricRow {
        metric_key: row.text("metric_key")?,
        bucket_start_ms: u64_from_i64(row.i64("bucket_start_ms")?, "bucket_start_ms")?,
        count: u64_from_i64(row.i64("count")?, "count")?,
        sum: f64_col(row, "sum")?,
        min: f64_col(row, "min")?,
        max: f64_col(row, "max")?,
        last: f64_col(row, "last")?,
    })
}

fn f64_col(row: &SqlRow, column: &str) -> Result<f64> {
    row.opt_f64(column)?
        .ok_or_else(|| anyhow!("{column} is null"))
}

fn sql_in_clause(values_len: usize) -> String {
    std::iter::repeat("{}")
        .take(values_len)
        .collect::<Vec<_>>()
        .join(", ")
}

fn i64_from_u64(value: u64, field: &str) -> Result<i64> {
    i64::try_from(value).with_context(|| format!("{field} does not fit in SQL integer"))
}

fn u64_from_i64(value: i64, field: &str) -> Result<u64> {
    u64::try_from(value).with_context(|| format!("{field} is negative"))
}

fn resource_metric_keys() -> Vec<String> {
    vec![
        MetricKey::HostCpuPercent.render(),
        MetricKey::VoltCpuPercent.render(),
        MetricKey::VoltMemoryUsedBytes.render(),
        MetricKey::HostNetworkTxBytesPerSecond.render(),
        MetricKey::HostMemoryUsedBytes.render(),
        MetricKey::HostMemoryTotalBytes.render(),
        MetricKey::HostDiskUsedBytes.render(),
        MetricKey::HostDiskTotalBytes.render(),
        MetricKey::HostNetworkRxBytes.render(),
        MetricKey::HostNetworkTxBytes.render(),
    ]
}

struct HistoryWindow {
    start_ms: u64,
    end_ms: u64,
    resolution: HistoryResolution,
    table: MetricTable,
}

#[derive(Debug, Clone, Copy)]
enum MetricTable {
    Minute,
    Hour,
}

impl MetricTable {
    fn as_sql_identifier(self) -> &'static str {
        match self {
            Self::Minute => "minute_metrics",
            Self::Hour => "hour_metrics",
        }
    }
}

fn normalize_window(input: OperationsHistoryInput) -> Result<HistoryWindow> {
    let end_ms = input.end_ms.unwrap_or_else(|| TimestampMs::now().0);
    let start_ms = input
        .start_ms
        .unwrap_or_else(|| end_ms.saturating_sub(2 * 60 * 60 * 1000));
    if start_ms >= end_ms {
        bail!("history start must be before history end");
    }

    Ok(HistoryWindow {
        start_ms,
        end_ms,
        resolution: if end_ms.saturating_sub(start_ms) > HOUR_RESOLUTION_THRESHOLD_MS {
            HistoryResolution::Hour
        } else {
            HistoryResolution::Minute
        },
        table: if end_ms.saturating_sub(start_ms) > HOUR_RESOLUTION_THRESHOLD_MS {
            MetricTable::Hour
        } else {
            MetricTable::Minute
        },
    })
}

fn hour_bucket_start(timestamp_ms: u64) -> u64 {
    timestamp_ms - (timestamp_ms % (60 * 60 * 1000))
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::{MetricTable, MetricsRepository, hour_bucket_start};
    use crate::config::AppConfig;
    use crate::operations::collector::{BucketAggregate, MetricDelta};
    use crate::operations::model::OperationsHistoryInput;
    use crate::operations::registry::{MetricKey, RequestOutcomeClass, RouteGroup};
    use crate::persistence::assembly::DatastoreAssembly;
    use crate::persistence::migrations::MigrationMode;
    use crate::persistence::sql::blocking::wait_for_sql;

    fn metrics_repository(root: &std::path::Path) -> anyhow::Result<MetricsRepository> {
        let mut config = AppConfig::default();
        config.database_path = root.join("volt.sqlite3");
        let datastore = wait_for_sql(DatastoreAssembly::connect(
            config.datastore_config(MigrationMode::Apply)?,
        ))?;
        Ok(MetricsRepository::with_datastore(datastore.datastore()))
    }

    #[test]
    fn counter_flushes_accumulate_without_overwriting_prior_data() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let repository = metrics_repository(temp.path())?;
        let now_ms = 1_800_000_u64;
        let bucket_start_ms = now_ms - (now_ms % 60_000);

        repository.flush_deltas(&[MetricDelta {
            key: MetricKey::ApiRequestCount {
                route: RouteGroup::Graphql,
                outcome: RequestOutcomeClass::Success,
            },
            bucket_start_ms,
            aggregate: BucketAggregate::from_value(1.0),
        }])?;

        let repository_after_restart = metrics_repository(temp.path())?;
        repository_after_restart.flush_deltas(&[MetricDelta {
            key: MetricKey::ApiRequestCount {
                route: RouteGroup::Graphql,
                outcome: RequestOutcomeClass::Success,
            },
            bucket_start_ms,
            aggregate: BucketAggregate::from_value(1.0),
        }])?;

        let history = repository_after_restart.load_request_history(OperationsHistoryInput {
            start_ms: Some(bucket_start_ms.saturating_sub(60_000)),
            end_ms: Some(bucket_start_ms + 60_000),
        })?;
        assert_eq!(history.points.len(), 1);
        assert_eq!(history.points[0].request_count, 2);
        Ok(())
    }

    #[test]
    fn hourly_compaction_rebuilds_hour_rollups_and_prunes_old_rows() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let repository = metrics_repository(temp.path())?;
        let recent_hour = hour_bucket_start(10 * 60 * 60 * 1000);
        let stale_minute = recent_hour.saturating_sub((31 * 24 * 60 * 60 * 1000) + 60_000);

        repository.flush_deltas(&[
            MetricDelta {
                key: MetricKey::HostCpuPercent,
                bucket_start_ms: recent_hour,
                aggregate: BucketAggregate::from_value(10.0),
            },
            MetricDelta {
                key: MetricKey::HostCpuPercent,
                bucket_start_ms: recent_hour + 60_000,
                aggregate: BucketAggregate::from_value(30.0),
            },
            MetricDelta {
                key: MetricKey::HostCpuPercent,
                bucket_start_ms: stale_minute,
                aggregate: BucketAggregate::from_value(90.0),
            },
        ])?;

        repository.compact_and_retain(recent_hour + (32 * 24 * 60 * 60 * 1000))?;
        let hour_rows = repository.query_rows(MetricTable::Hour, None, None, None)?;
        let minute_rows = repository.query_rows(MetricTable::Minute, None, None, None)?;

        assert!(!hour_rows.is_empty());
        assert_eq!(minute_rows.len(), 0);
        Ok(())
    }
}
