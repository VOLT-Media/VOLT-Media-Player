use async_graphql::{Context, Object, Result};
use volt_model::identity::ids::{PlaylistId, UserId};
use volt_server_core::app::{DEFAULT_EVENT_HISTORY_LIMIT, MAX_EVENT_HISTORY_LIMIT};

use crate::context::{app_context, request_actor};
use crate::playlists::subscription::{
    PlaylistEventFilter, playlist_event_from_envelope, validate_playlist_event_filter,
};
use crate::playlists::types::{PlaylistEventHistoryInputType, PlaylistEventType, PlaylistType};

#[derive(Default)]
pub struct PlaylistsQuery;

#[Object]
impl PlaylistsQuery {
    async fn playlist_event_history(
        &self,
        ctx: &Context<'_>,
        input: Option<PlaylistEventHistoryInputType>,
    ) -> Result<Vec<PlaylistEventType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let (after_sequence, limit, filter) = playlist_history_parts(input)?;
        validate_playlist_event_filter(&api.app, actor, &filter)?;
        let events = api
            .app
            .playlist_event_history(actor, after_sequence, limit)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;

        Ok(events
            .into_iter()
            .filter_map(|event| playlist_event_from_envelope(&api.app, actor, filter, event))
            .collect())
    }

    async fn playlist(
        &self,
        ctx: &Context<'_>,
        id: String,
    ) -> async_graphql::Result<Option<PlaylistType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let playlist_id = id
            .parse::<PlaylistId>()
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        let playlist = api
            .app
            .playlist(actor, playlist_id)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(playlist.map(Into::into))
    }

    async fn playlists(
        &self,
        ctx: &Context<'_>,
        owner_user_id: Option<String>,
    ) -> async_graphql::Result<Vec<PlaylistType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let owner_user_id = owner_user_id
            .map(|value| value.parse::<UserId>())
            .transpose()
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        let playlists = api
            .app
            .playlists(actor, owner_user_id)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(playlists.into_iter().map(Into::into).collect())
    }
}

fn playlist_history_parts(
    input: Option<PlaylistEventHistoryInputType>,
) -> Result<(u64, u32, PlaylistEventFilter)> {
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
    let filter = PlaylistEventFilter::from_input(input.filter)?;
    Ok((input.after_sequence.unwrap_or_default().0, limit, filter))
}
