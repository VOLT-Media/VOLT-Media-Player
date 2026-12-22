use async_graphql::{Context, InputObject, Object};
use volt_server_core::app::{DEFAULT_EVENT_HISTORY_LIMIT, MAX_EVENT_HISTORY_LIMIT};

use crate::context::{app_context, request_actor};
use crate::events::types::{ClientInvalidationType, EventEnvelopeType};
use crate::long::Long;

#[derive(Default)]
pub struct EventsQuery;

#[derive(Debug, Clone, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct EventHistoryInputType {
    pub after_sequence: Option<Long>,
    pub limit: Option<i32>,
}

impl EventHistoryInputType {
    fn into_parts(self) -> async_graphql::Result<(u64, u32)> {
        let limit = self.limit.unwrap_or(DEFAULT_EVENT_HISTORY_LIMIT as i32);
        if limit <= 0 {
            return Err(async_graphql::Error::new(
                "event history limit must be positive",
            ));
        }
        let limit = u32::try_from(limit)
            .map_err(|_| async_graphql::Error::new("event history limit is too large"))?;
        if limit > MAX_EVENT_HISTORY_LIMIT {
            return Err(async_graphql::Error::new(format!(
                "event history limit must be at most {MAX_EVENT_HISTORY_LIMIT}"
            )));
        }
        Ok((self.after_sequence.unwrap_or_default().0, limit))
    }
}

#[Object]
impl EventsQuery {
    async fn event_history(
        &self,
        ctx: &Context<'_>,
        input: Option<EventHistoryInputType>,
    ) -> async_graphql::Result<Vec<EventEnvelopeType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let (after_sequence, limit) = input
            .unwrap_or(EventHistoryInputType {
                after_sequence: None,
                limit: None,
            })
            .into_parts()?;

        api.app
            .event_history(actor, after_sequence, limit)
            .map(|events| events.into_iter().map(EventEnvelopeType::from).collect())
            .map_err(|error| async_graphql::Error::new(error.to_string()))
    }

    async fn client_invalidation_history(
        &self,
        ctx: &Context<'_>,
        input: Option<EventHistoryInputType>,
    ) -> async_graphql::Result<Vec<ClientInvalidationType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let (after_sequence, limit) = input
            .unwrap_or(EventHistoryInputType {
                after_sequence: None,
                limit: None,
            })
            .into_parts()?;

        api.app
            .client_invalidation_history(actor, after_sequence, limit)
            .map(|events| {
                events
                    .into_iter()
                    .filter_map(|event| ClientInvalidationType::from_event(event, actor))
                    .collect()
            })
            .map_err(|error| async_graphql::Error::new(error.to_string()))
    }
}
