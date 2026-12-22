use async_graphql::{Context, Object, Result};
use volt_server_core::app::{DEFAULT_EVENT_HISTORY_LIMIT, MAX_EVENT_HISTORY_LIMIT};

use crate::artwork::subscription::{
    normalize_artwork_item_id, primary_artwork_event_from_envelope,
};
use crate::artwork::types::{
    PrimaryArtworkEventHistoryInputType, PrimaryArtworkEventType, PrimaryArtworkType,
};
use crate::context::{app_context, request_actor};

#[derive(Default)]
pub struct ArtworkQuery;

#[Object]
impl ArtworkQuery {
    async fn primary_artwork(
        &self,
        ctx: &Context<'_>,
        item_id: String,
    ) -> Result<Option<PrimaryArtworkType>> {
        let item_id = item_id.trim();
        if item_id.is_empty() {
            return Err(async_graphql::Error::new("item id is required"));
        }
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let artwork = api
            .app
            .library_item_primary_artwork(actor, item_id)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(artwork.map(Into::into))
    }

    async fn primary_artwork_event_history(
        &self,
        ctx: &Context<'_>,
        input: PrimaryArtworkEventHistoryInputType,
    ) -> Result<Vec<PrimaryArtworkEventType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let (item_id, after_sequence, limit) = primary_artwork_history_parts(input)?;
        if api
            .app
            .library_item_primary_artwork(actor, item_id.as_str())
            .map_err(|error| async_graphql::Error::new(error.to_string()))?
            .is_none()
        {
            return Err(async_graphql::Error::new("primary artwork item not found"));
        }
        let events = api
            .app
            .primary_artwork_event_history(actor, after_sequence, limit)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(events
            .into_iter()
            .filter_map(|event| {
                primary_artwork_event_from_envelope(&api.app, actor, &item_id, event)
            })
            .collect())
    }

    async fn primary_artwork_for_item(
        &self,
        ctx: &Context<'_>,
        item_ref: String,
    ) -> Result<Option<PrimaryArtworkType>> {
        let item_ref = item_ref.trim();
        if item_ref.is_empty() {
            return Err(async_graphql::Error::new("item ref is required"));
        }
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let artwork = api
            .app
            .library_item_primary_artwork_for_item_ref(actor, item_ref)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(artwork.map(Into::into))
    }

    async fn primary_artwork_for_playable(
        &self,
        ctx: &Context<'_>,
        playable_ref: String,
    ) -> Result<Option<PrimaryArtworkType>> {
        let playable_ref = playable_ref.trim();
        if playable_ref.is_empty() {
            return Err(async_graphql::Error::new("playable ref is required"));
        }
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let artwork = api
            .app
            .library_item_primary_artwork_for_playable(actor, playable_ref)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(artwork.map(Into::into))
    }
}

fn primary_artwork_history_parts(
    input: PrimaryArtworkEventHistoryInputType,
) -> Result<(String, u64, u32)> {
    let item_id = normalize_artwork_item_id(&input.item_id)?;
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
    Ok((item_id, input.after_sequence.unwrap_or_default().0, limit))
}
