use std::sync::Arc;

use anyhow::Result;

use crate::persistence::sql::blocking::wait_for_sql;
use crate::retention::model::{EventLogStats, EventPruneReport};
use crate::retention::store::EventRetentionStore;

const DEFAULT_EVENT_RETENTION_MS: u64 = 90 * 24 * 60 * 60 * 1000;
pub const DEFAULT_EVENT_PRUNE_BATCH_SIZE: u32 = 5_000;

pub fn default_event_prune_cutoff_ms() -> u64 {
    volt_model::common::time::TimestampMs::now()
        .0
        .saturating_sub(DEFAULT_EVENT_RETENTION_MS)
}

#[derive(Clone)]
pub struct EventRetentionService {
    store: Arc<EventRetentionStore>,
}

impl std::fmt::Debug for EventRetentionService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("EventRetentionService")
            .finish_non_exhaustive()
    }
}

impl EventRetentionService {
    pub fn new(store: Arc<EventRetentionStore>) -> Self {
        Self { store }
    }

    pub fn prune_before(&self, cutoff_ms: u64, batch_size: u32) -> Result<EventPruneReport> {
        let store = self.store.clone();
        wait_for_sql(async move { store.prune_before(cutoff_ms, batch_size).await })
    }

    pub fn prune_default(&self) -> Result<EventPruneReport> {
        self.prune_before(
            default_event_prune_cutoff_ms(),
            DEFAULT_EVENT_PRUNE_BATCH_SIZE,
        )
    }

    pub fn stats(&self) -> Result<EventLogStats> {
        let store = self.store.clone();
        wait_for_sql(async move { store.stats().await })
    }
}
