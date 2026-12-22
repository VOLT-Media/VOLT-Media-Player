use async_graphql::{Context, Object};
use volt_model::identity::ids::{PlaylistId, PlaylistItemId};
use volt_server_core::playlists::model::{CreatePlaylistInput, UpdatePlaylistInput};

use crate::context::{app_context, request_action, request_actor};
use crate::playlists::types::{
    CreatePlaylistInputType, MovePlaylistItemInputType, PlaylistShareInputType, PlaylistType,
    RemovePlaylistItemsInputType, RemovePlaylistShareInputType, UpdatePlaylistInputType,
    UpdatePlaylistItemsInputType, UpdatePlaylistShareInputType, parse_user_id,
};

#[derive(Default)]
pub struct PlaylistsMutation;

#[Object]
impl PlaylistsMutation {
    async fn create_playlist(
        &self,
        ctx: &Context<'_>,
        input: CreatePlaylistInputType,
    ) -> async_graphql::Result<PlaylistType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        let owner_user_id = input
            .owner_user_id
            .as_deref()
            .map(parse_user_id)
            .transpose()?
            .or_else(|| actor.user_id())
            .ok_or_else(|| {
                async_graphql::Error::new("authenticated user required for playlists")
            })?;
        let playlist = api
            .app
            .create_playlist_with_action(
                action,
                actor,
                CreatePlaylistInput {
                    name: input.name,
                    owner_user_id,
                    media_type: input.media_type,
                    open_access: input.open_access.unwrap_or(false),
                    item_ids: input.item_ids,
                    shares: parse_shares(input.shares)?,
                },
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(playlist.into())
    }

    async fn update_playlist(
        &self,
        ctx: &Context<'_>,
        input: UpdatePlaylistInputType,
    ) -> async_graphql::Result<PlaylistType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        let playlist_id = parse_playlist_id(&input.playlist_id)?;
        let playlist = api
            .app
            .update_playlist_with_action(
                action,
                actor,
                playlist_id,
                UpdatePlaylistInput {
                    name: input.name,
                    item_ids: input.item_ids,
                    open_access: input.open_access,
                    shares: input.shares.map(parse_share_vec).transpose()?,
                },
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(playlist.into())
    }

    /// Deletes a playlist. Its titles stay in the library.
    async fn delete_playlist(
        &self,
        ctx: &Context<'_>,
        playlist_id: String,
    ) -> async_graphql::Result<bool> {
        let api = app_context(ctx);
        let playlist_id = parse_playlist_id(&playlist_id)?;
        api.app
            .delete_playlist_with_action(request_action(ctx), request_actor(ctx), playlist_id)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(true)
    }

    async fn add_playlist_items(
        &self,
        ctx: &Context<'_>,
        input: UpdatePlaylistItemsInputType,
    ) -> async_graphql::Result<PlaylistType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        let playlist_id = parse_playlist_id(&input.playlist_id)?;
        let user_id = input.user_id.as_deref().map(parse_user_id).transpose()?;
        let playlist = api
            .app
            .add_playlist_items_with_action(
                action,
                actor,
                playlist_id,
                input.item_ids,
                input.position,
                user_id,
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(playlist.into())
    }

    async fn move_playlist_item(
        &self,
        ctx: &Context<'_>,
        input: MovePlaylistItemInputType,
    ) -> async_graphql::Result<PlaylistType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        let playlist_id = parse_playlist_id(&input.playlist_id)?;
        let playlist_item_id = input
            .playlist_item_id
            .parse::<PlaylistItemId>()
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        let playlist = api
            .app
            .move_playlist_item_with_action(
                action,
                actor,
                playlist_id,
                playlist_item_id,
                input.new_index,
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(playlist.into())
    }

    async fn remove_playlist_items(
        &self,
        ctx: &Context<'_>,
        input: RemovePlaylistItemsInputType,
    ) -> async_graphql::Result<PlaylistType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        let playlist_id = parse_playlist_id(&input.playlist_id)?;
        let playlist = api
            .app
            .remove_playlist_items_with_action(action, actor, playlist_id, input.entry_ids)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(playlist.into())
    }

    async fn update_playlist_share(
        &self,
        ctx: &Context<'_>,
        input: UpdatePlaylistShareInputType,
    ) -> async_graphql::Result<PlaylistType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        let playlist_id = parse_playlist_id(&input.playlist_id)?;
        let user_id = parse_user_id(&input.user_id)?;
        let playlist = api
            .app
            .update_playlist_user_with_action(action, actor, playlist_id, user_id, input.can_edit)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(playlist.into())
    }

    async fn remove_playlist_share(
        &self,
        ctx: &Context<'_>,
        input: RemovePlaylistShareInputType,
    ) -> async_graphql::Result<PlaylistType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        let playlist_id = parse_playlist_id(&input.playlist_id)?;
        let user_id = parse_user_id(&input.user_id)?;
        let playlist = api
            .app
            .remove_playlist_user_with_action(action, actor, playlist_id, user_id)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(playlist.into())
    }
}

fn parse_playlist_id(value: &str) -> async_graphql::Result<PlaylistId> {
    value
        .parse::<PlaylistId>()
        .map_err(|error| async_graphql::Error::new(error.to_string()))
}

fn parse_shares(
    shares: Option<Vec<PlaylistShareInputType>>,
) -> async_graphql::Result<Vec<volt_server_core::playlists::model::PlaylistShareInput>> {
    shares
        .map(parse_share_vec)
        .transpose()
        .map(Option::unwrap_or_default)
}

fn parse_share_vec(
    shares: Vec<PlaylistShareInputType>,
) -> async_graphql::Result<Vec<volt_server_core::playlists::model::PlaylistShareInput>> {
    shares.into_iter().map(TryInto::try_into).collect()
}
