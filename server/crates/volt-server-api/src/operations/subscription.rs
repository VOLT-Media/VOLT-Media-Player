use async_graphql::{Context, Subscription};
use serde::de::DeserializeOwned;
use tokio::sync::broadcast;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::wrappers::errors::BroadcastStreamRecvError;
use tracing::warn;
use volt_model::events::envelope::EventEnvelope;
use volt_model::operations::{
    HARDWARE_ACCELERATION_POLICY_CHANGED_TOPIC, HARDWARE_ACCELERATION_REVALIDATED_TOPIC,
    HardwareAccelerationPolicyChanged, HardwareAccelerationRevalidated,
};

use crate::context::{app_context, request_actor};
use crate::long::Long;
use crate::operations::types::{
    OperationsEventFilterInput, OperationsEventKindType, OperationsEventType,
};

#[derive(Default)]
pub struct OperationsSubscription;

#[Subscription]
impl OperationsSubscription {
    async fn operations_events(
        &self,
        ctx: &Context<'_>,
        filter: Option<OperationsEventFilterInput>,
    ) -> async_graphql::Result<impl tokio_stream::Stream<Item = OperationsEventType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        api.app
            .ensure_operations_event_access(actor)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(operations_event_stream(
            api.app.event_bus().subscribe(),
            OperationsEventFilter::from(filter),
        ))
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct OperationsEventFilter {
    event_kinds: Option<Vec<OperationsEventKindType>>,
}

impl From<Option<OperationsEventFilterInput>> for OperationsEventFilter {
    fn from(input: Option<OperationsEventFilterInput>) -> Self {
        let input = input.unwrap_or(OperationsEventFilterInput { event_kinds: None });
        Self {
            event_kinds: input.event_kinds,
        }
    }
}

fn operations_event_stream(
    receiver: broadcast::Receiver<EventEnvelope>,
    filter: OperationsEventFilter,
) -> impl tokio_stream::Stream<Item = OperationsEventType> {
    BroadcastStream::new(receiver).filter_map(move |result| {
        let event = match result {
            Ok(event) => event,
            Err(BroadcastStreamRecvError::Lagged(missed)) => {
                warn!(
                    missed_event_count = missed,
                    "operations event subscription lagged and dropped events"
                );
                return None;
            }
        };
        let operations_event = operations_event_from_envelope(event)?;
        if !operations_event_matches_filter(&operations_event, &filter) {
            return None;
        }
        Some(operations_event)
    })
}

pub(super) fn operations_event_from_envelope(event: EventEnvelope) -> Option<OperationsEventType> {
    match event.topic.0.as_str() {
        HARDWARE_ACCELERATION_POLICY_CHANGED_TOPIC => {
            let payload: HardwareAccelerationPolicyChanged = parse_operations_payload(&event)?;
            Some(OperationsEventType {
                sequence: Long(event.sequence),
                occurred_at_ms: Long(event.occurred_at.0),
                event_kind: OperationsEventKindType::HardwareAccelerationPolicyChanged,
                hardware_acceleration_status: payload.status.into(),
            })
        }
        HARDWARE_ACCELERATION_REVALIDATED_TOPIC => {
            let payload: HardwareAccelerationRevalidated = parse_operations_payload(&event)?;
            Some(OperationsEventType {
                sequence: Long(event.sequence),
                occurred_at_ms: Long(event.occurred_at.0),
                event_kind: OperationsEventKindType::HardwareAccelerationRevalidated,
                hardware_acceleration_status: payload.status.into(),
            })
        }
        _ => None,
    }
}

pub(super) fn operations_event_matches_filter(
    event: &OperationsEventType,
    filter: &OperationsEventFilter,
) -> bool {
    !filter
        .event_kinds
        .as_ref()
        .is_some_and(|kinds| !kinds.contains(&event.event_kind))
}

fn parse_operations_payload<T>(event: &EventEnvelope) -> Option<T>
where
    T: DeserializeOwned,
{
    match serde_json::from_value(event.payload.clone()) {
        Ok(payload) => Some(payload),
        Err(error) => {
            warn!(
                event_id = %event.id,
                topic = %event.topic.0,
                sequence = event.sequence,
                "failed to deserialize operations subscription event payload: {error}"
            );
            None
        }
    }
}
