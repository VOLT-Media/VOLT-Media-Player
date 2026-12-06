use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::common::time::TimestampMs;
use crate::events::topic::EventTopic;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventEnvelope {
    pub id: Uuid,
    pub topic: EventTopic,
    pub sequence: u64,
    pub occurred_at: TimestampMs,
    pub correlation_id: Option<Uuid>,
    pub payload: serde_json::Value,
}

impl EventEnvelope {
    pub fn new(topic: EventTopic, sequence: u64, payload: serde_json::Value) -> Self {
        Self {
            id: Uuid::now_v7(),
            topic,
            sequence,
            occurred_at: TimestampMs::now(),
            correlation_id: None,
            payload,
        }
    }
}
