use async_graphql::{Context, Subscription};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::wrappers::errors::BroadcastStreamRecvError;
use tracing::warn;
use volt_model::collections::{
    COLLECTION_CREATED_TOPIC, COLLECTION_ITEMS_UPDATED_TOPIC, COLLECTION_UPDATED_TOPIC,
    CollectionCreated, CollectionItemsUpdated, CollectionUpdated,
};
use volt_model::events::envelope::EventEnvelope;
use volt_model::identity::ids::{CollectionId, UserId};
use volt_server_core::App;
use volt_server_core::authz::model::ActorContext;
use volt_server_core::event_bus::EventBus;

use crate::collections::types::{
    CollectionEventFilterInput, CollectionEventKindType, CollectionEventType,
};
use crate::context::{app_context, request_actor};
use crate::long::Long;

#[derive(Default)]
pub struct CollectionsSubscription;

#[Subscription]
impl CollectionsSubscription {
    async fn collection_events(
        &self,
        ctx: &Context<'_>,
        filter: Option<CollectionEventFilterInput>,
    ) -> async_graphql::Result<impl tokio_stream::Stream<Item = CollectionEventType>> {
        let filter = CollectionEventFilter::from_input(filter)?;
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        validate_collection_event_filter(&api.app, actor, &filter)?;
        Ok(collection_event_stream(
            api.app.clone(),
            actor.clone(),
            filter,
        ))
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct CollectionEventFilter {
    owner_user_id: Option<UserId>,
    collection_id: Option<CollectionId>,
}

impl CollectionEventFilter {
    pub(crate) fn from_input(
        input: Option<CollectionEventFilterInput>,
    ) -> async_graphql::Result<Self> {
        let input = input.unwrap_or_default();
        Ok(Self {
            owner_user_id: input
                .owner_user_id
                .as_deref()
                .map(parse_user_id)
                .transpose()?,
            collection_id: input
                .collection_id
                .as_deref()
                .map(parse_collection_id)
                .transpose()?,
        })
    }
}

pub(crate) fn validate_collection_event_filter(
    app: &App,
    actor: &ActorContext,
    filter: &CollectionEventFilter,
) -> async_graphql::Result<()> {
    if let Some(collection_id) = filter.collection_id {
        let Some(collection) = app
            .collection(actor, collection_id)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?
        else {
            return Err(async_graphql::Error::new("collection not found"));
        };
        if filter
            .owner_user_id
            .is_some_and(|owner_user_id| owner_user_id != collection.owner_user_id)
        {
            return Err(async_graphql::Error::new(
                "collection does not match owner filter",
            ));
        }
        return Ok(());
    }

    app.collections(actor, filter.owner_user_id)
        .map(|_| ())
        .map_err(|error| async_graphql::Error::new(error.to_string()))
}

fn collection_event_stream(
    app: std::sync::Arc<App>,
    actor: ActorContext,
    filter: CollectionEventFilter,
) -> impl tokio_stream::Stream<Item = CollectionEventType> {
    collection_event_stream_from_bus(app.event_bus(), app, actor, filter)
}

fn collection_event_stream_from_bus(
    event_bus: std::sync::Arc<EventBus>,
    app: std::sync::Arc<App>,
    actor: ActorContext,
    filter: CollectionEventFilter,
) -> impl tokio_stream::Stream<Item = CollectionEventType> {
    BroadcastStream::new(event_bus.subscribe()).filter_map(move |result| {
        let event = match result {
            Ok(event) => event,
            Err(BroadcastStreamRecvError::Lagged(missed)) => {
                warn!(
                    missed_event_count = missed,
                    "collection subscription lagged and dropped events"
                );
                return None;
            }
        };
        collection_event_from_envelope(&app, &actor, filter, event)
    })
}

pub(crate) fn collection_event_from_envelope(
    app: &App,
    actor: &ActorContext,
    filter: CollectionEventFilter,
    event: EventEnvelope,
) -> Option<CollectionEventType> {
    let (event_kind, collection_id, owner_user_id) = match event.topic.0.as_str() {
        COLLECTION_CREATED_TOPIC => {
            let payload = serde_json::from_value::<CollectionCreated>(event.payload).ok()?;
            (
                CollectionEventKindType::Created,
                payload.collection_id,
                payload.owner_user_id,
            )
        }
        COLLECTION_UPDATED_TOPIC => {
            let payload = serde_json::from_value::<CollectionUpdated>(event.payload).ok()?;
            (
                CollectionEventKindType::Updated,
                payload.collection_id,
                payload.owner_user_id,
            )
        }
        COLLECTION_ITEMS_UPDATED_TOPIC => {
            let payload = serde_json::from_value::<CollectionItemsUpdated>(event.payload).ok()?;
            (
                CollectionEventKindType::ItemsUpdated,
                payload.collection_id,
                payload.owner_user_id,
            )
        }
        _ => return None,
    };

    if filter
        .collection_id
        .is_some_and(|expected| expected != collection_id)
        || filter
            .owner_user_id
            .is_some_and(|expected| expected != owner_user_id)
    {
        return None;
    }

    let collection = app.collection(actor, collection_id).ok().flatten()?;
    Some(CollectionEventType {
        sequence: Long(event.sequence),
        occurred_at_ms: Long(event.occurred_at.0),
        event_kind,
        collection: collection.into(),
    })
}

fn parse_collection_id(value: &str) -> async_graphql::Result<CollectionId> {
    value
        .trim()
        .parse::<CollectionId>()
        .map_err(|error| async_graphql::Error::new(error.to_string()))
}

fn parse_user_id(value: &str) -> async_graphql::Result<UserId> {
    value
        .trim()
        .parse::<UserId>()
        .map_err(|error| async_graphql::Error::new(error.to_string()))
}
