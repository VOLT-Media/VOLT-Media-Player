use std::collections::HashMap;

use anyhow::{Context, Result, anyhow};
use serde_json::Value as JsonValue;
use uuid::Uuid;
use volt_model::identity::access::Role;

use crate::audit::activity;
use crate::audit::model::{
    ActionContext, AuditActorRef, AuditEntry, AuditInsertRow, AuditLogFilter, AuditLogPage,
    AuditResourceRef, MAX_AUDIT_LOG_LIMIT,
};
use crate::persistence::event_store::EventLogStore;
use crate::persistence::sql::runtime::{SqlArg, SqlRow, SqlRuntime, StoreDatastore};

#[derive(Clone)]
pub struct AuditStore {
    datastore: StoreDatastore,
    event_log: EventLogStore,
}

impl AuditStore {
    pub fn new(datastore: StoreDatastore, event_log: EventLogStore) -> Self {
        Self {
            datastore,
            event_log,
        }
    }

    pub async fn record_event_value(
        &self,
        action_context: ActionContext,
        topic: String,
        payload: JsonValue,
        audit_row: AuditInsertRow,
    ) -> Result<volt_model::events::envelope::EventEnvelope> {
        self.event_log
            .insert_audited_event_value(topic, action_context.correlation_id, payload, audit_row)
            .await
    }

    pub async fn list(
        &self,
        filter: AuditLogFilter,
        page: AuditLogPage,
    ) -> Result<(Vec<AuditEntry>, u64)> {
        page.validate()?;
        let username = self.involved_username(&filter).await?;
        let (where_sql, args) = audit_filter_sql(&filter, username.as_deref())?;

        let count_sql = format!("SELECT COUNT(*) AS total_count FROM audit_log {where_sql}");
        let total_count = SqlRuntime::fetch_optional(self.datastore.read_exec(), &count_sql, &args)
            .await?
            .map(|row| row.i64("total_count"))
            .transpose()?
            .unwrap_or(0);

        let mut page_args = args;
        page_args.push(SqlArg::I64(i64::from(page.limit)));
        page_args.push(SqlArg::I64(i64::from(page.offset)));
        let rows = SqlRuntime::fetch_all(
            self.datastore.read_exec(),
            &format!(
                "SELECT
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
                 FROM audit_log
                 {where_sql}
                 ORDER BY occurred_at_ms DESC, event_sequence DESC
                 LIMIT {{}} OFFSET {{}}"
            ),
            &page_args,
        )
        .await?;
        let entries = rows
            .iter()
            .map(audit_entry_from_row)
            .collect::<Result<Vec<_>>>()?;

        Ok((
            entries,
            u64::try_from(total_count).context("audit log count is negative")?,
        ))
    }

    pub async fn list_after_sequence(
        &self,
        after_sequence: u64,
        limit: u32,
        filter: AuditLogFilter,
    ) -> Result<Vec<AuditEntry>> {
        if limit == 0 {
            return Err(anyhow!("limit must be positive"));
        }
        if limit > MAX_AUDIT_LOG_LIMIT {
            return Err(anyhow!("limit must not exceed {MAX_AUDIT_LOG_LIMIT}"));
        }

        let mut clauses = vec!["event_sequence > {}".to_string()];
        let mut args = vec![SqlArg::I64(
            i64::try_from(after_sequence).context("after_sequence does not fit in SQL integer")?,
        )];
        let username = self.involved_username(&filter).await?;
        push_audit_filter_clauses(&filter, username.as_deref(), &mut clauses, &mut args)?;
        args.push(SqlArg::I64(i64::from(limit)));

        let rows = SqlRuntime::fetch_all(
            self.datastore.read_exec(),
            &format!(
                "SELECT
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
                 FROM audit_log
                 WHERE {}
                 ORDER BY event_sequence ASC
                 LIMIT {{}}",
                clauses.join(" AND ")
            ),
            &args,
        )
        .await?;
        rows.iter().map(audit_entry_from_row).collect()
    }

    /// Names for the people, libraries, titles and devices the entries mention, by id.
    pub async fn names(&self, entries: Vec<AuditEntry>) -> Result<HashMap<String, String>> {
        activity::load_names(&self.datastore, &entries).await
    }

    async fn involved_username(&self, filter: &AuditLogFilter) -> Result<Option<String>> {
        let Some(user_id) = filter.involves_user_id else {
            return Ok(None);
        };
        SqlRuntime::fetch_optional(
            self.datastore.read_exec(),
            "SELECT username FROM users WHERE user_id = {}",
            &[SqlArg::Text(user_id.to_string())],
        )
        .await?
        .map(|row| row.text("username"))
        .transpose()
    }
}

fn audit_filter_sql(
    filter: &AuditLogFilter,
    involved_username: Option<&str>,
) -> Result<(String, Vec<SqlArg>)> {
    let mut clauses = Vec::new();
    let mut args = Vec::new();
    push_audit_filter_clauses(filter, involved_username, &mut clauses, &mut args)?;

    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", clauses.join(" AND "))
    };

    Ok((where_sql, args))
}

fn push_audit_filter_clauses(
    filter: &AuditLogFilter,
    involved_username: Option<&str>,
    clauses: &mut Vec<String>,
    args: &mut Vec<SqlArg>,
) -> Result<()> {
    if let Some(value) = filter.occurred_after_ms {
        clauses.push("occurred_at_ms >= {}".to_string());
        args.push(SqlArg::I64(
            i64::try_from(value).context("occurred_after_ms does not fit in SQL integer")?,
        ));
    }
    if let Some(value) = filter.occurred_before_ms {
        clauses.push("occurred_at_ms <= {}".to_string());
        args.push(SqlArg::I64(
            i64::try_from(value).context("occurred_before_ms does not fit in SQL integer")?,
        ));
    }
    if let Some(value) = filter.category {
        clauses.push("category = {}".to_string());
        args.push(SqlArg::Text(value.as_str().to_string()));
    }
    if let Some(value) = filter.outcome {
        clauses.push("outcome = {}".to_string());
        args.push(SqlArg::Text(value.as_str().to_string()));
    }
    if let Some(value) = filter.origin {
        clauses.push("origin = {}".to_string());
        args.push(SqlArg::Text(value.as_str().to_string()));
    }
    if let Some(value) = filter.actor_user_id {
        clauses.push("actor_user_id = {}".to_string());
        args.push(SqlArg::Text(value.to_string()));
    }
    if let Some(value) = filter.involves_user_id {
        activity::push_involves_clause(&value.to_string(), involved_username, clauses, args)?;
    }
    if let Some(value) = filter.kind {
        clauses.push(activity::kind_clause(value));
    }
    if filter.hide_routine {
        clauses.push(activity::not_routine_clause());
    }
    if let Some(value) = &filter.resource_kind {
        clauses.push("resource_kind = {}".to_string());
        args.push(SqlArg::Text(value.clone()));
    }
    if let Some(value) = &filter.resource_id {
        clauses.push("resource_id = {}".to_string());
        args.push(SqlArg::Text(value.clone()));
    }
    if let Some(value) = filter.correlation_id {
        clauses.push("correlation_id = {}".to_string());
        args.push(SqlArg::Text(value.to_string()));
    }
    Ok(())
}

fn audit_entry_from_row(row: &SqlRow) -> Result<AuditEntry> {
    Ok(AuditEntry {
        event_sequence: u64::try_from(row.i64("event_sequence")?)
            .context("audit event_sequence is negative")?,
        event_id: Uuid::parse_str(&row.text("event_id")?)?,
        event_topic: row.text("event_topic")?,
        occurred_at_ms: u64::try_from(row.i64("occurred_at_ms")?)
            .context("audit occurred_at_ms is negative")?,
        correlation_id: Uuid::parse_str(&row.text("correlation_id")?)?,
        category: row.text("category")?.parse()?,
        action: row.text("action")?,
        outcome: row.text("outcome")?.parse()?,
        origin: row.text("origin")?.parse()?,
        actor: AuditActorRef {
            user_id: parse_optional_id(row.opt_text("actor_user_id")?)?,
            session_id: parse_optional_id(row.opt_text("actor_session_id")?)?,
            device_id: parse_optional_id(row.opt_text("actor_device_id")?)?,
            role: parse_role(&row.text("actor_role")?)?,
            is_system: row.bool("actor_is_system")?,
            request_is_remote: row.bool("request_is_remote")?,
        },
        resource: audit_ref_from_parts(
            row.opt_text("resource_kind")?,
            row.opt_text("resource_id")?,
        ),
        target: audit_ref_from_parts(row.opt_text("target_kind")?, row.opt_text("target_id")?),
        summary_json: serde_json::from_str(&row.text("summary_json")?)?,
    })
}

fn audit_ref_from_parts(kind: Option<String>, id: Option<String>) -> Option<AuditResourceRef> {
    match (kind, id) {
        (Some(kind), Some(id)) => Some(AuditResourceRef { kind, id }),
        _ => None,
    }
}

fn parse_optional_id<T>(value: Option<String>) -> Result<Option<T>>
where
    T: std::str::FromStr,
    T::Err: std::error::Error + Send + Sync + 'static,
{
    value
        .map(|value| value.parse().map_err(anyhow::Error::from))
        .transpose()
}

fn parse_role(value: &str) -> Result<Role> {
    match value {
        "anonymous" => Ok(Role::Anonymous),
        "user" => Ok(Role::User),
        "operator" => Ok(Role::Operator),
        "admin" => Ok(Role::Admin),
        other => Err(anyhow!("unknown role {other}")),
    }
}
