use serde::{Deserialize, Serialize};

use crate::media_runtime::HardwareAccelerationStatus;

pub const EVENT_LOG_PRUNED_TOPIC: &str = "operations.event_log_pruned";
pub const REMOTE_ACCESS_CHANGED_TOPIC: &str = "operations.remote_access.changed";
pub const INTEGRATION_CHANGED_TOPIC: &str = "operations.integration.changed";
pub const HARDWARE_ACCELERATION_POLICY_CHANGED_TOPIC: &str =
    "operations.hardware_acceleration.policy_changed";
pub const HARDWARE_ACCELERATION_REVALIDATED_TOPIC: &str =
    "operations.hardware_acceleration.revalidated";

/// Carries only the chosen way in, never the address, because events reach every
/// administrator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteAccessChanged {
    pub mode: String,
}

/// Says which connection to another service changed, never its address or secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntegrationChanged {
    pub integration: String,
    pub change: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventLogPruned {
    pub cutoff_ms: u64,
    pub deleted_event_count: u64,
    pub oldest_retained_sequence: Option<u64>,
    pub oldest_retained_occurred_at_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareAccelerationPolicyChanged {
    pub status: HardwareAccelerationStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareAccelerationRevalidated {
    pub status: HardwareAccelerationStatus,
}
