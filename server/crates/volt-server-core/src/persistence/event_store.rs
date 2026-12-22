use anyhow::{Context, Result, anyhow};
use serde::Serialize;
use serde_json::Value as JsonValue;
use uuid::Uuid;
use volt_model::common::time::TimestampMs;
use volt_model::events::envelope::EventEnvelope;
use volt_model::events::topic::EventTopic;

use crate::audit::model::AuditInsertRow;
use crate::persistence::datastore::DatastoreEngine;
use crate::persistence::migrations::assets::migration_key_from_version_and_desc;
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{SqlArg, SqlExec, SqlRuntime, SqlTx, StoreDatastore};

/// How often, and how far apart, a reader looks whether earlier events have been saved.
const SETTLE_CHECKS: u32 = 40;
const SETTLE_PAUSE: std::time::Duration = std::time::Duration::from_millis(25);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DatastoreInfo {
    pub engine: DatastoreEngine,
    pub current_migration_key: Option<String>,
}

#[derive(Clone)]
pub struct DatastoreInfoStore {
    datastore: StoreDatastore,
}

impl std::fmt::Debug for DatastoreInfoStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DatastoreInfoStore")
            .finish_non_exhaustive()
    }
}

impl DatastoreInfoStore {
    pub fn new(datastore: StoreDatastore) -> Self {
        Self { datastore }
    }

    pub async fn load(&self) -> Result<DatastoreInfo> {
        let current_migration_key = SqlRuntime::fetch_optional(
            self.datastore.read_exec(),
            "SELECT version, description
               FROM _sqlx_migrations
              WHERE success = {}
              ORDER BY version DESC
              LIMIT 1",
            &[SqlArg::Bool(true)],
        )
        .await?
        .map(|row| {
            let version = row.i64("version")?;
            let description = row.text("description")?;
            Ok::<_, anyhow::Error>(migration_key_from_version_and_desc(version, &description))
        })
        .transpose()?;

        Ok(DatastoreInfo {
            engine: engine_for_datastore(&self.datastore),
            current_migration_key,
        })
    }
}

#[derive(Clone)]
pub struct EventLogStore {
    datastore: StoreDatastore,
}

impl std::fmt::Debug for EventLogStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("EventLogStore")
            .finish_non_exhaustive()
    }
}

impl EventLogStore {
    pub fn new(datastore: StoreDatastore) -> Self {
        Self { datastore }
    }

    pub async fn list_topics(&self) -> Result<Vec<String>> {
        let rows = SqlRuntime::fetch_all(
            self.datastore.read_exec(),
            "SELECT topic FROM event_log ORDER BY sequence ASC",
            &[],
        )
        .await?;
        rows.iter().map(|row| row.text("topic")).collect()
    }

    pub async fn list_events(&self) -> Result<Vec<EventEnvelope>> {
        let rows = SqlRuntime::fetch_all(
            self.datastore.read_exec(),
            "SELECT sequence, event_id, topic, occurred_at_ms, correlation_id, payload_json
               FROM event_log
              ORDER BY sequence ASC",
            &[],
        )
        .await?;
        rows.iter().map(event_from_row).collect()
    }

    pub fn list_events_after(&self, after_sequence: u64, limit: u32) -> Result<Vec<EventEnvelope>> {
        let after_sequence =
            i64::try_from(after_sequence).context("event history cursor is too large")?;
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                datastore.read_exec(),
                "SELECT sequence, event_id, topic, occurred_at_ms, correlation_id, payload_json
                   FROM event_log
                  WHERE sequence > {}
                  ORDER BY sequence ASC
                  LIMIT {}",
                &[SqlArg::I64(after_sequence), SqlArg::I64(i64::from(limit))],
            )
            .await?;
            rows.iter().map(event_from_row).collect()
        })
    }

    pub fn list_events_after_topics(
        &self,
        after_sequence: u64,
        topics: &[&str],
        limit: u32,
    ) -> Result<Vec<EventEnvelope>> {
        self.list_events_between(after_sequence, i64::MAX, topics, limit)
    }

    /// For readers that remember how far they got and never look back. Only returns events
    /// that no earlier event can still join. When another program takes long to save one,
    /// there is nothing to read yet, and the reader has to ask again later.
    pub fn list_settled_events_after_topics(
        &self,
        after_sequence: u64,
        topics: &[&str],
        limit: u32,
    ) -> Result<Vec<EventEnvelope>> {
        match self.settled_sequence()? {
            Some(last) => self.list_events_between(after_sequence, last, topics, limit),
            None => Ok(Vec::new()),
        }
    }

    /// The last number below which no event can appear any more.
    ///
    /// PostgreSQL numbers an event when it is written, but shows it when its transaction
    /// ends, so a later number can show first. The server writes its events one after
    /// another, but the command line writes to the same database. A writer locks the table
    /// before it takes a number and keeps the lock until it ends. Once everyone who held
    /// the lock after a number was handed out is done, every event up to it is there.
    fn settled_sequence(&self) -> Result<Option<i64>> {
        if engine_for_datastore(&self.datastore) == DatastoreEngine::Sqlite {
            // One writer at a time, so events show in the order of their numbers.
            return Ok(Some(i64::MAX));
        }
        let event_log = self.clone();
        // The number has to be read before the writers.
        let last = wait_for_sql(async move { event_log.next_sequence().await })?.saturating_sub(1);
        let last = i64::try_from(last)?;
        let mut waiting_for = self.event_writers()?;
        for _ in 0..SETTLE_CHECKS {
            if waiting_for.is_empty() {
                return Ok(Some(last));
            }
            std::thread::sleep(SETTLE_PAUSE);
            let writing = self.event_writers()?;
            waiting_for.retain(|writer| writing.contains(writer));
        }
        Ok(waiting_for.is_empty().then_some(last))
    }

    /// The transactions that may have written an event and have not ended.
    fn event_writers(&self) -> Result<Vec<String>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::fetch_all(
                datastore.read_exec(),
                "SELECT virtualtransaction
                   FROM pg_locks
                  WHERE locktype = 'relation'
                    AND database = (SELECT oid FROM pg_database WHERE datname = current_database())
                    AND relation = 'event_log'::regclass
                    AND mode = 'RowExclusiveLock'
                    AND granted",
                &[],
            )
            .await?
            .iter()
            .map(|row| row.text("virtualtransaction"))
            .collect()
        })
    }

    fn list_events_between(
        &self,
        after_sequence: u64,
        last_sequence: i64,
        topics: &[&str],
        limit: u32,
    ) -> Result<Vec<EventEnvelope>> {
        if topics.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }

        let after_sequence =
            i64::try_from(after_sequence).context("event history cursor is too large")?;
        let topic_placeholders = (0..topics.len())
            .map(|_| "{}")
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT sequence, event_id, topic, occurred_at_ms, correlation_id, payload_json
               FROM event_log
              WHERE sequence > {{}}
                AND sequence <= {{}}
                AND topic IN ({topic_placeholders})
              ORDER BY sequence ASC
              LIMIT {{}}"
        );
        let mut args = Vec::with_capacity(topics.len() + 3);
        args.push(SqlArg::I64(after_sequence));
        args.push(SqlArg::I64(last_sequence));
        args.extend(
            topics
                .iter()
                .map(|topic| SqlArg::Text((*topic).to_string())),
        );
        args.push(SqlArg::I64(i64::from(limit)));

        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(datastore.read_exec(), &sql, &args).await?;
            rows.iter().map(event_from_row).collect()
        })
    }

    pub async fn latest_sequence(&self) -> Result<u64> {
        let latest_sequence = SqlRuntime::fetch_optional(
            self.datastore.read_exec(),
            "SELECT COALESCE(MAX(sequence), 0) AS latest_sequence FROM event_log",
            &[],
        )
        .await?
        .map(|row| row.i64("latest_sequence"))
        .transpose()?
        .unwrap_or(0);
        u64::try_from(latest_sequence).context("event log sequence is negative")
    }

    pub async fn next_sequence(&self) -> Result<u64> {
        let row = match engine_for_datastore(&self.datastore) {
            DatastoreEngine::Sqlite => {
                SqlRuntime::fetch_optional(
                    self.datastore.read_exec(),
                    "SELECT COALESCE(
                        (SELECT seq FROM sqlite_sequence WHERE name = {}),
                        0
                    ) + 1 AS next_sequence",
                    &[SqlArg::Text("event_log".to_string())],
                )
                .await?
            }
            DatastoreEngine::Postgres => {
                SqlRuntime::fetch_optional(
                    self.datastore.read_exec(),
                    "SELECT CASE
                        WHEN is_called THEN last_value + 1
                        ELSE last_value
                    END AS next_sequence
                    FROM event_log_sequence_seq",
                    &[],
                )
                .await?
            }
        };
        let next_sequence = row
            .map(|row| row.i64("next_sequence"))
            .transpose()?
            .unwrap_or(1);
        u64::try_from(next_sequence).context("event log sequence is negative")
    }

    pub async fn insert_event<T: Serialize + Sync>(
        &self,
        topic: &str,
        correlation_id: Option<Uuid>,
        payload: &T,
    ) -> Result<EventEnvelope> {
        self.insert_event_value(
            topic.to_string(),
            correlation_id,
            serde_json::to_value(payload)?,
        )
        .await
    }

    pub async fn insert_event_value(
        &self,
        topic: String,
        correlation_id: Option<Uuid>,
        payload_value: JsonValue,
    ) -> Result<EventEnvelope> {
        SqlRuntime::run_in_transaction(&self.datastore, "insert_event_log_row", move |tx| {
            let topic = topic.clone();
            let payload_value = payload_value.clone();
            Box::pin(async move {
                insert_event_log_row_tx(tx, topic, correlation_id, payload_value).await
            })
        })
        .await
    }

    pub async fn insert_audited_event<T: Serialize + Sync>(
        &self,
        topic: &str,
        correlation_id: Uuid,
        payload: &T,
        audit_row: &AuditInsertRow,
    ) -> Result<EventEnvelope> {
        self.insert_audited_event_value(
            topic.to_string(),
            correlation_id,
            serde_json::to_value(payload)?,
            audit_row.clone(),
        )
        .await
    }

    pub async fn insert_audited_event_value(
        &self,
        topic: String,
        correlation_id: Uuid,
        payload_value: JsonValue,
        audit_row: AuditInsertRow,
    ) -> Result<EventEnvelope> {
        audit_row.validate()?;
        let sequence = SqlRuntime::run_in_transaction(
            &self.datastore,
            "insert_audited_event_log_row",
            move |tx| {
                let topic = topic.clone();
                let payload_value = payload_value.clone();
                let audit_row = audit_row.clone();
                Box::pin(async move {
                    let event =
                        insert_event_log_row_tx(tx, topic, Some(correlation_id), payload_value)
                            .await?;
                    insert_audit_log_row_tx(tx, &event, &audit_row).await?;
                    Ok(event)
                })
            },
        )
        .await?;

        Ok(sequence)
    }
}

pub(crate) async fn insert_event_log_row_tx(
    tx: &mut SqlTx<'_>,
    topic: String,
    correlation_id: Option<Uuid>,
    payload_value: JsonValue,
) -> Result<EventEnvelope> {
    let occurred_at = TimestampMs::now();
    let occurred_at_ms =
        i64::try_from(occurred_at.0).context("event occurred_at_ms does not fit in SQL integer")?;
    let event_id = Uuid::now_v7();
    let topic = EventTopic::new(topic);
    let row = SqlRuntime::fetch_optional(
        SqlExec::Tx(tx),
        "INSERT INTO event_log (
            event_id,
            topic,
            occurred_at_ms,
            correlation_id,
            payload_json
        )
        VALUES ({}, {}, {}, {}, {})
        RETURNING sequence",
        &[
            SqlArg::Text(event_id.to_string()),
            SqlArg::Text(topic.0.clone()),
            SqlArg::I64(occurred_at_ms),
            SqlArg::OptText(correlation_id.map(|id| id.to_string())),
            SqlArg::Text(serde_json::to_string(&payload_value)?),
        ],
    )
    .await?
    .ok_or_else(|| anyhow!("insert_event_log_row returned no sequence"))?;
    let sequence = row.i64("sequence")?;

    Ok(EventEnvelope {
        id: event_id,
        topic,
        sequence: u64::try_from(sequence).context("event log sequence is negative")?,
        occurred_at,
        correlation_id,
        payload: payload_value,
    })
}

pub(crate) async fn insert_audit_log_row_tx(
    tx: &mut SqlTx<'_>,
    event: &EventEnvelope,
    audit_row: &AuditInsertRow,
) -> Result<()> {
    audit_row.validate()?;
    let occurred_at_ms = i64::try_from(event.occurred_at.0)
        .context("event occurred_at_ms does not fit in SQL integer")?;
    let event_sequence =
        i64::try_from(event.sequence).context("event log sequence does not fit in SQL integer")?;
    let correlation_id = event
        .correlation_id
        .ok_or_else(|| anyhow!("audited event is missing correlation_id"))?;

    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "INSERT INTO audit_log (
            event_sequence,
            event_id,
            event_topic,
            occurred_at_ms,
            correlation_id,
            category,
            action,
            outcome,
            origin,
            actor_user_id,
            actor_session_id,
            actor_device_id,
            actor_role,
            actor_is_system,
            request_is_remote,
            resource_kind,
            resource_id,
            target_kind,
            target_id,
            summary_json
        )
        VALUES ({}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {})",
        &[
            SqlArg::I64(event_sequence),
            SqlArg::Text(event.id.to_string()),
            SqlArg::Text(event.topic.0.clone()),
            SqlArg::I64(occurred_at_ms),
            SqlArg::Text(correlation_id.to_string()),
            SqlArg::Text(audit_row.category.as_str().to_string()),
            SqlArg::Text(audit_row.action.clone()),
            SqlArg::Text(audit_row.outcome.as_str().to_string()),
            SqlArg::Text(audit_row.origin.as_str().to_string()),
            SqlArg::OptText(audit_row.actor.user_id.map(|id| id.to_string())),
            SqlArg::OptText(audit_row.actor.session_id.map(|id| id.to_string())),
            SqlArg::OptText(audit_row.actor.device_id.map(|id| id.to_string())),
            SqlArg::Text(audit_row.actor.role.as_str().to_string()),
            SqlArg::Bool(audit_row.actor.is_system),
            SqlArg::Bool(audit_row.actor.request_is_remote),
            SqlArg::OptText(
                audit_row
                    .resource
                    .as_ref()
                    .map(|resource| resource.kind.as_str().to_string()),
            ),
            SqlArg::OptText(
                audit_row
                    .resource
                    .as_ref()
                    .map(|resource| resource.id.clone()),
            ),
            SqlArg::OptText(
                audit_row
                    .target
                    .as_ref()
                    .map(|target| target.kind.as_str().to_string()),
            ),
            SqlArg::OptText(audit_row.target.as_ref().map(|target| target.id.clone())),
            SqlArg::Text(serde_json::to_string(&audit_row.summary_json)?),
        ],
    )
    .await?;

    Ok(())
}

fn event_from_row(row: &crate::persistence::sql::runtime::SqlRow) -> Result<EventEnvelope> {
    Ok(EventEnvelope {
        id: row.text("event_id")?.parse()?,
        topic: EventTopic::new(row.text("topic")?),
        sequence: u64::try_from(row.i64("sequence")?).context("event log sequence is negative")?,
        occurred_at: TimestampMs(
            u64::try_from(row.i64("occurred_at_ms")?)
                .context("event occurred_at_ms is negative")?,
        ),
        correlation_id: row
            .opt_text("correlation_id")?
            .map(|value| value.parse())
            .transpose()?,
        payload: serde_json::from_str(&row.text("payload_json")?)?,
    })
}

fn engine_for_datastore(datastore: &StoreDatastore) -> DatastoreEngine {
    match datastore {
        StoreDatastore::Sqlite { .. } => DatastoreEngine::Sqlite,
        StoreDatastore::Postgres { .. } => DatastoreEngine::Postgres,
    }
}
