use std::str::FromStr;

use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;
use volt_model::common::time::TimestampMs;
use volt_model::events::envelope::EventEnvelope;
use volt_model::events::topic::EventTopic;

use crate::runtime::InvalidationScope;

pub const EVENT_HISTORY_QUERY: &str = r#"
query LoadEventHistory($input: EventHistoryInputType) {
  eventHistory(input: $input) {
    id
    topic
    sequence
    occurredAtMs
    correlationId
    payloadJson
  }
}
"#;

pub const ADMIN_EVENTS_SUBSCRIPTION: &str = r#"
subscription AdminEvents {
  events {
    id
    topic
    sequence
    occurredAtMs
    correlationId
    payloadJson
  }
}
"#;

pub const CLIENT_INVALIDATION_HISTORY_QUERY: &str = r#"
query LoadClientInvalidationHistory($input: EventHistoryInputType) {
  clientInvalidationHistory(input: $input) {
    sequence
    occurredAtMs
    scopes
  }
}
"#;

pub const CLIENT_INVALIDATIONS_SUBSCRIPTION: &str = r#"
subscription ClientInvalidations {
  clientInvalidations {
    sequence
    occurredAtMs
    scopes
  }
}
"#;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventEnvelopeSnapshot {
    pub id: String,
    pub topic: String,
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub correlation_id: Option<String>,
    pub payload_json: String,
}

#[derive(Debug, thiserror::Error)]
pub enum EventEnvelopeSnapshotError {
    #[error("invalid event id `{value}`")]
    InvalidId {
        value: String,
        #[source]
        source: uuid::Error,
    },
    #[error("invalid event correlation id `{value}`")]
    InvalidCorrelationId {
        value: String,
        #[source]
        source: uuid::Error,
    },
    #[error("invalid event payload JSON")]
    InvalidPayload(#[source] serde_json::Error),
}

#[derive(Debug, thiserror::Error)]
pub enum EventHistoryBatchError {
    #[error("GraphQL eventHistory response did not include eventHistory")]
    MissingEventHistory,
    #[error("invalid event history payload: {0}")]
    InvalidPayload(#[source] serde_json::Error),
    #[error("invalid event history envelope: {0}")]
    InvalidEnvelope(#[source] EventEnvelopeSnapshotError),
}

#[derive(Debug, Clone)]
pub struct EventHistoryBatch {
    event_history: Value,
    events: Vec<EventEnvelope>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ClientInvalidationScopeSnapshot {
    Identity,
    Sessions,
    Devices,
    Library,
    LibraryRoots,
    Playback,
    Personalization,
    Collections,
    Playlists,
    Artifacts,
    Artwork,
    Jobs,
    Audit,
    Operations,
    Search,
}

impl From<ClientInvalidationScopeSnapshot> for InvalidationScope {
    fn from(value: ClientInvalidationScopeSnapshot) -> Self {
        match value {
            ClientInvalidationScopeSnapshot::Identity => Self::Identity,
            ClientInvalidationScopeSnapshot::Sessions => Self::Sessions,
            ClientInvalidationScopeSnapshot::Devices => Self::Devices,
            ClientInvalidationScopeSnapshot::Library => Self::Library,
            ClientInvalidationScopeSnapshot::LibraryRoots => Self::LibraryRoots,
            ClientInvalidationScopeSnapshot::Playback => Self::Playback,
            ClientInvalidationScopeSnapshot::Personalization => Self::Personalization,
            ClientInvalidationScopeSnapshot::Collections => Self::Collections,
            ClientInvalidationScopeSnapshot::Playlists => Self::Playlists,
            ClientInvalidationScopeSnapshot::Artifacts => Self::Artifacts,
            ClientInvalidationScopeSnapshot::Artwork => Self::Artwork,
            ClientInvalidationScopeSnapshot::Jobs => Self::Jobs,
            ClientInvalidationScopeSnapshot::Audit => Self::Audit,
            ClientInvalidationScopeSnapshot::Operations => Self::Operations,
            ClientInvalidationScopeSnapshot::Search => Self::Search,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientInvalidationSnapshot {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub scopes: Vec<ClientInvalidationScopeSnapshot>,
}

impl ClientInvalidationSnapshot {
    pub fn scopes(&self) -> impl Iterator<Item = InvalidationScope> + '_ {
        self.scopes.iter().copied().map(InvalidationScope::from)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ClientInvalidationHistoryBatchError {
    #[error("GraphQL clientInvalidationHistory response did not include clientInvalidationHistory")]
    MissingClientInvalidationHistory,
    #[error("invalid client invalidation history payload: {0}")]
    InvalidPayload(#[source] serde_json::Error),
}

#[derive(Debug, Clone)]
pub struct ClientInvalidationHistoryBatch {
    client_invalidation_history: Value,
    invalidations: Vec<ClientInvalidationSnapshot>,
}

impl EventHistoryBatch {
    pub fn from_graphql_data(data: &Value) -> Result<Self, EventHistoryBatchError> {
        let event_history = data
            .get("eventHistory")
            .cloned()
            .ok_or(EventHistoryBatchError::MissingEventHistory)?;
        let snapshots = serde_json::from_value::<Vec<EventEnvelopeSnapshot>>(event_history.clone())
            .map_err(EventHistoryBatchError::InvalidPayload)?;
        let events = snapshots
            .into_iter()
            .map(EventEnvelope::try_from)
            .collect::<Result<Vec<_>, _>>()
            .map_err(EventHistoryBatchError::InvalidEnvelope)?;

        Ok(Self {
            event_history,
            events,
        })
    }

    pub fn into_parts(self) -> (Value, Vec<EventEnvelope>) {
        (self.event_history, self.events)
    }
}

impl ClientInvalidationHistoryBatch {
    pub fn from_graphql_data(data: &Value) -> Result<Self, ClientInvalidationHistoryBatchError> {
        let client_invalidation_history = data
            .get("clientInvalidationHistory")
            .cloned()
            .ok_or(ClientInvalidationHistoryBatchError::MissingClientInvalidationHistory)?;
        let invalidations = serde_json::from_value::<Vec<ClientInvalidationSnapshot>>(
            client_invalidation_history.clone(),
        )
        .map_err(ClientInvalidationHistoryBatchError::InvalidPayload)?;

        Ok(Self {
            client_invalidation_history,
            invalidations,
        })
    }

    pub fn into_parts(self) -> (Value, Vec<ClientInvalidationSnapshot>) {
        (self.client_invalidation_history, self.invalidations)
    }
}

pub fn event_history_variables(after_sequence: u64, limit: Value) -> Value {
    json!({
        "input": {
            "afterSequence": after_sequence,
            "limit": limit,
        }
    })
}

impl TryFrom<EventEnvelopeSnapshot> for EventEnvelope {
    type Error = EventEnvelopeSnapshotError;

    fn try_from(value: EventEnvelopeSnapshot) -> Result<Self, Self::Error> {
        let id = match Uuid::from_str(&value.id) {
            Ok(id) => id,
            Err(source) => {
                return Err(EventEnvelopeSnapshotError::InvalidId {
                    value: value.id,
                    source,
                });
            }
        };
        let correlation_id = match value.correlation_id {
            Some(correlation_id) => Some(match Uuid::from_str(&correlation_id) {
                Ok(id) => id,
                Err(source) => {
                    return Err(EventEnvelopeSnapshotError::InvalidCorrelationId {
                        value: correlation_id,
                        source,
                    });
                }
            }),
            None => None,
        };
        let payload = serde_json::from_str(&value.payload_json)
            .map_err(EventEnvelopeSnapshotError::InvalidPayload)?;

        Ok(EventEnvelope {
            id,
            topic: EventTopic::new(value.topic),
            sequence: value.sequence,
            occurred_at: TimestampMs(value.occurred_at_ms),
            correlation_id,
            payload,
        })
    }
}
