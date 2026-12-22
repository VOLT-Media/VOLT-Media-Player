use async_graphql::{Context, Object, Result};
use volt_model::identity::ids::{CollectionId, UserId};
use volt_server_core::app::{DEFAULT_EVENT_HISTORY_LIMIT, MAX_EVENT_HISTORY_LIMIT};

use crate::collections::subscription::{
    CollectionEventFilter, collection_event_from_envelope, validate_collection_event_filter,
};
use crate::collections::types::{
    CollectionEventHistoryInputType, CollectionEventType, CollectionType,
};
use crate::context::{app_context, request_actor};

#[derive(Default)]
pub struct CollectionsQuery;

#[Object]
impl CollectionsQuery {
    async fn collection_event_history(
        &self,
        ctx: &Context<'_>,
        input: Option<CollectionEventHistoryInputType>,
    ) -> Result<Vec<CollectionEventType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let (after_sequence, limit, filter) = collection_history_parts(input)?;
        validate_collection_event_filter(&api.app, actor, &filter)?;
        let events = api
            .app
            .collection_event_history(actor, after_sequence, limit)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;

        Ok(events
            .into_iter()
            .filter_map(|event| collection_event_from_envelope(&api.app, actor, filter, event))
            .collect())
    }

    async fn collection(
        &self,
        ctx: &Context<'_>,
        id: String,
    ) -> async_graphql::Result<Option<CollectionType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let collection_id = id
            .parse::<CollectionId>()
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        let collection = api
            .app
            .collection(actor, collection_id)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(collection.map(Into::into))
    }

    async fn collections(
        &self,
        ctx: &Context<'_>,
        owner_user_id: Option<String>,
    ) -> async_graphql::Result<Vec<CollectionType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let owner_user_id = owner_user_id
            .map(|value| value.parse::<UserId>())
            .transpose()
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        let collections = api
            .app
            .collections(actor, owner_user_id)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(collections.into_iter().map(Into::into).collect())
    }

    async fn collections_containing_item(
        &self,
        ctx: &Context<'_>,
        item_id: String,
    ) -> async_graphql::Result<Vec<CollectionType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let collections = api
            .app
            .collections_containing_item(actor, item_id.trim())
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(collections.into_iter().map(Into::into).collect())
    }
}

fn collection_history_parts(
    input: Option<CollectionEventHistoryInputType>,
) -> Result<(u64, u32, CollectionEventFilter)> {
    let input = input.unwrap_or_default();
    let limit = input.limit.unwrap_or(DEFAULT_EVENT_HISTORY_LIMIT as i32);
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
    let filter = CollectionEventFilter::from_input(input.filter)?;
    Ok((input.after_sequence.unwrap_or_default().0, limit, filter))
}
