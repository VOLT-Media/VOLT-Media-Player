#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventPruneReport {
    pub cutoff_ms: u64,
    pub deleted_event_count: u64,
    pub oldest_retained_sequence: Option<u64>,
    pub oldest_retained_occurred_at_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventLogStats {
    pub retained_event_count: u64,
    pub oldest_retained_sequence: Option<u64>,
    pub oldest_retained_occurred_at_ms: Option<u64>,
    pub newest_retained_sequence: Option<u64>,
    pub newest_retained_occurred_at_ms: Option<u64>,
    pub next_live_sequence: u64,
    pub database_file_size_bytes: u64,
}
