use async_graphql::{Context, Subscription};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::wrappers::errors::BroadcastStreamRecvError;
use tracing::warn;
use volt_model::artwork::{PRIMARY_ARTWORK_UPDATED_TOPIC, PrimaryArtworkUpdated};
use volt_model::events::envelope::EventEnvelope;
use volt_server_core::App;
use volt_server_core::authz::model::ActorContext;
use volt_server_core::event_bus::EventBus;

use crate::artwork::types::PrimaryArtworkEventType;
use crate::context::{app_context, request_actor};
use crate::long::Long;

#[derive(Default)]
pub struct ArtworkSubscription;

#[Subscription]
impl ArtworkSubscription {
    async fn primary_artwork_events(
        &self,
        ctx: &Context<'_>,
        item_id: String,
    ) -> async_graphql::Result<impl tokio_stream::Stream<Item = PrimaryArtworkEventType>> {
        let item_id = normalize_artwork_item_id(&item_id)?;
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        match api
            .app
            .library_item_primary_artwork(actor, item_id.as_str())
            .map_err(|error| async_graphql::Error::new(error.to_string()))?
        {
            Some(_) => Ok(primary_artwork_event_stream(
                api.app.clone(),
                actor.clone(),
                item_id,
            )),
            None => Err(async_graphql::Error::new("primary artwork item not found")),
        }
    }
}

fn primary_artwork_event_stream(
    app: std::sync::Arc<App>,
    actor: ActorContext,
    item_id: String,
) -> impl tokio_stream::Stream<Item = PrimaryArtworkEventType> {
    artwork_event_stream(app.event_bus(), app, actor, item_id)
}

fn artwork_event_stream(
    event_bus: std::sync::Arc<EventBus>,
    app: std::sync::Arc<App>,
    actor: ActorContext,
    item_id: String,
) -> impl tokio_stream::Stream<Item = PrimaryArtworkEventType> {
    BroadcastStream::new(event_bus.subscribe()).filter_map(move |result| {
        let event = match result {
            Ok(event) => event,
            Err(BroadcastStreamRecvError::Lagged(missed)) => {
                warn!(
                    missed_event_count = missed,
                    "primary artwork subscription lagged and dropped events"
                );
                return None;
            }
        };
        primary_artwork_event_from_envelope(&app, &actor, &item_id, event)
    })
}

pub(super) fn primary_artwork_event_from_envelope(
    app: &App,
    actor: &ActorContext,
    item_id: &str,
    event: EventEnvelope,
) -> Option<PrimaryArtworkEventType> {
    if event.topic.0 != PRIMARY_ARTWORK_UPDATED_TOPIC {
        return None;
    }
    let payload = serde_json::from_value::<PrimaryArtworkUpdated>(event.payload).ok()?;
    if payload.item_id != item_id {
        return None;
    }
    let artwork = app
        .library_item_primary_artwork(actor, payload.item_id.as_str())
        .ok()
        .flatten()?;
    Some(PrimaryArtworkEventType {
        sequence: Long(event.sequence),
        occurred_at_ms: Long(event.occurred_at.0),
        artwork: artwork.into(),
    })
}

pub(super) fn normalize_artwork_item_id(item_id: &str) -> async_graphql::Result<String> {
    let item_id = item_id.trim();
    if item_id.is_empty() {
        return Err(async_graphql::Error::new("item id is required"));
    }
    uuid::Uuid::parse_str(item_id)
        .map(|id| id.to_string())
        .map_err(|error| async_graphql::Error::new(error.to_string()))
}
