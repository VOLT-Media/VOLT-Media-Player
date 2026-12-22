use std::collections::HashMap;
use std::sync::Arc;

use anyhow::Result;
use serde::Serialize;

use crate::audit::model::{
    ActionContext, AuditEntry, AuditInsertRow, AuditLogFilter, AuditLogPage,
};
use crate::audit::store::AuditStore;
use crate::persistence::sql::blocking::wait_for_sql;

#[derive(Clone)]
pub struct AuditService {
    store: Arc<AuditStore>,
}

impl std::fmt::Debug for AuditService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AuditService")
            .finish_non_exhaustive()
    }
}

impl AuditService {
    pub fn new(store: Arc<AuditStore>) -> Self {
        Self { store }
    }

    pub fn record_event<T: Serialize>(
        &self,
        action_context: &ActionContext,
        topic: &str,
        payload: &T,
        audit_row: AuditInsertRow,
    ) -> Result<volt_model::events::envelope::EventEnvelope> {
        let store = self.store.clone();
        let action_context = action_context.clone();
        let topic = topic.to_string();
        let payload = serde_json::to_value(payload)?;
        wait_for_sql(async move {
            store
                .record_event_value(action_context, topic, payload, audit_row)
                .await
        })
    }

    pub fn list(
        &self,
        filter: &AuditLogFilter,
        page: AuditLogPage,
    ) -> Result<(Vec<AuditEntry>, u64)> {
        let store = self.store.clone();
        let filter = filter.clone();
        wait_for_sql(async move { store.list(filter, page).await })
    }

    pub fn names(&self, entries: &[AuditEntry]) -> Result<HashMap<String, String>> {
        let store = self.store.clone();
        let entries = entries.to_vec();
        wait_for_sql(async move { store.names(entries).await })
    }

    pub fn list_after_sequence(
        &self,
        after_sequence: u64,
        limit: u32,
        filter: &AuditLogFilter,
    ) -> Result<Vec<AuditEntry>> {
        let store = self.store.clone();
        let filter = filter.clone();
        wait_for_sql(async move {
            store
                .list_after_sequence(after_sequence, limit, filter)
                .await
        })
    }
}
