use std::path::PathBuf;

use anyhow::{Context, Result, bail};

use crate::persistence::datastore::DatastoreEngine;
use crate::persistence::event_store::EventLogStore;
use crate::persistence::sql::runtime::{SqlArg, SqlExec, SqlRow, SqlRuntime, StoreDatastore};
use crate::retention::model::{EventLogStats, EventPruneReport};

#[derive(Clone)]
pub struct EventRetentionStore {
    datastore: StoreDatastore,
    event_log: EventLogStore,
    sqlite_database_path: Option<PathBuf>,
}

impl EventRetentionStore {
    pub fn new(
        datastore: StoreDatastore,
        event_log: EventLogStore,
        sqlite_database_path: Option<PathBuf>,
    ) -> Self {
        Self {
            datastore,
            event_log,
            sqlite_database_path,
        }
    }

    pub async fn prune_before(&self, cutoff_ms: u64, batch_size: u32) -> Result<EventPruneReport> {
        let cutoff_ms = cutoff_ms.min(i64::MAX as u64);
        let cutoff_ms_arg =
            i64::try_from(cutoff_ms).context("event prune cutoff does not fit in SQL integer")?;
        if batch_size == 0 {
            bail!("batch_size must be positive");
        }
        let mut total_deleted = 0_u64;

        loop {
            let batch_size_arg = i64::from(batch_size);
            let datastore = self.datastore.clone();
            let deleted =
                SqlRuntime::run_in_transaction(&datastore, "prune_event_log_batch", move |tx| {
                    Box::pin(async move {
                        SqlRuntime::execute(
                            SqlExec::Tx(tx),
                            "WITH doomed AS (
                                SELECT sequence
                                  FROM event_log
                                 WHERE occurred_at_ms < {}
                                 ORDER BY sequence ASC
                                 LIMIT {}
                            )
                            DELETE FROM event_log
                             WHERE sequence IN (SELECT sequence FROM doomed)",
                            &[SqlArg::I64(cutoff_ms_arg), SqlArg::I64(batch_size_arg)],
                        )
                        .await
                    })
                })
                .await?;
            total_deleted += deleted;

            if deleted == 0 {
                break;
            }
        }

        let stats = self.stats().await?;
        Ok(EventPruneReport {
            cutoff_ms,
            deleted_event_count: total_deleted,
            oldest_retained_sequence: stats.oldest_retained_sequence,
            oldest_retained_occurred_at_ms: stats.oldest_retained_occurred_at_ms,
        })
    }

    pub async fn stats(&self) -> Result<EventLogStats> {
        let retained_event_count = SqlRuntime::fetch_optional(
            self.datastore.read_exec(),
            "SELECT COUNT(*) AS retained_event_count FROM event_log",
            &[],
        )
        .await?
        .map(|row| row.i64("retained_event_count"))
        .transpose()?
        .unwrap_or(0);
        let oldest = event_boundary(&self.datastore, "ASC").await?;
        let newest = event_boundary(&self.datastore, "DESC").await?;
        let next_live_sequence = self.event_log.next_sequence().await?;
        let database_file_size_bytes = database_file_size_bytes(
            engine_for_datastore(&self.datastore),
            self.sqlite_database_path.as_ref(),
        );

        Ok(EventLogStats {
            retained_event_count: u64::try_from(retained_event_count)
                .context("retained event count is negative")?,
            oldest_retained_sequence: oldest.map(|value| value.0),
            oldest_retained_occurred_at_ms: oldest.map(|value| value.1),
            newest_retained_sequence: newest.map(|value| value.0),
            newest_retained_occurred_at_ms: newest.map(|value| value.1),
            next_live_sequence,
            database_file_size_bytes,
        })
    }
}

async fn event_boundary(
    datastore: &StoreDatastore,
    order_direction: &'static str,
) -> Result<Option<(u64, u64)>> {
    let row = SqlRuntime::fetch_optional(
        datastore.read_exec(),
        &format!(
            "SELECT sequence, occurred_at_ms
               FROM event_log
              ORDER BY sequence {order_direction}
              LIMIT 1"
        ),
        &[],
    )
    .await?;
    row.as_ref().map(event_boundary_from_row).transpose()
}

fn event_boundary_from_row(row: &SqlRow) -> Result<(u64, u64)> {
    Ok((
        u64::try_from(row.i64("sequence")?).context("event sequence is negative")?,
        u64::try_from(row.i64("occurred_at_ms")?).context("event occurred_at_ms is negative")?,
    ))
}

fn database_file_size_bytes(
    engine: DatastoreEngine,
    sqlite_database_path: Option<&PathBuf>,
) -> u64 {
    match engine {
        DatastoreEngine::Sqlite => sqlite_database_path
            .and_then(|path| std::fs::metadata(path).ok())
            .map(|metadata| metadata.len())
            .unwrap_or_default(),
        DatastoreEngine::Postgres => 0,
    }
}

fn engine_for_datastore(datastore: &StoreDatastore) -> DatastoreEngine {
    match datastore {
        StoreDatastore::Sqlite { .. } => DatastoreEngine::Sqlite,
        StoreDatastore::Postgres { .. } => DatastoreEngine::Postgres,
    }
}
