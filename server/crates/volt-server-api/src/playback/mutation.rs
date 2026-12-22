use async_graphql::{Context, Object};

use crate::context::{app_context, request_action, request_actor};
use crate::playback::types::{
    EndPlaybackSessionInputType, PingPlaybackSessionInputType, PlaybackBookmarkType,
    PlaybackProgressInputType, PlaybackSeekPayloadType, PlaybackSessionType,
    PlaybackStartPayloadType, SeekPlaybackInputType,
    SetPlaybackBookmarkPositionForPlayableInputType, SetPlaybackBookmarkPositionInputType,
    StartPlaybackForPlayableInputType, StartPlaybackInputType, version_id,
};

#[derive(Default)]
pub struct PlaybackMutation;

#[Object]
impl PlaybackMutation {
    async fn start_playback(
        &self,
        ctx: &Context<'_>,
        input: StartPlaybackInputType,
    ) -> async_graphql::Result<PlaybackStartPayloadType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        let payload = api
            .app
            .start_playback_with_action(action, actor, &input.try_into()?)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(payload.into())
    }

    async fn start_playback_for_playable(
        &self,
        ctx: &Context<'_>,
        input: StartPlaybackForPlayableInputType,
    ) -> async_graphql::Result<Option<PlaybackStartPayloadType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        let payload = api
            .app
            .start_playback_for_playable_with_action(action, actor, input.try_into()?)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(payload.map(Into::into))
    }

    /// Remembers the version to play. Without `mediaSourceId` the best one plays again.
    async fn set_playable_version(
        &self,
        ctx: &Context<'_>,
        playable_ref: String,
        media_source_id: Option<String>,
    ) -> async_graphql::Result<bool> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        api.app
            .set_playable_version(action, actor, &playable_ref, version_id(media_source_id)?)
            .map_err(|error| async_graphql::Error::new(error.to_string()))
    }

    async fn set_playback_bookmark_position(
        &self,
        ctx: &Context<'_>,
        input: SetPlaybackBookmarkPositionInputType,
    ) -> async_graphql::Result<Option<PlaybackBookmarkType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        let bookmark = api
            .app
            .set_playback_bookmark_position_with_action(
                action,
                actor,
                &input.media_id,
                input.position_ms,
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(bookmark.map(Into::into))
    }

    async fn set_playback_bookmark_position_for_playable(
        &self,
        ctx: &Context<'_>,
        input: SetPlaybackBookmarkPositionForPlayableInputType,
    ) -> async_graphql::Result<Option<PlaybackBookmarkType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        let bookmark = api
            .app
            .set_playback_bookmark_position_for_playable_with_action(
                action,
                actor,
                &input.playable_ref,
                input.position_ms,
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(bookmark.map(Into::into))
    }

    async fn seek_playback_session(
        &self,
        ctx: &Context<'_>,
        input: SeekPlaybackInputType,
    ) -> async_graphql::Result<PlaybackSeekPayloadType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        let payload = api
            .app
            .seek_playback_session_with_action(action, actor, &input.try_into()?)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(payload.into())
    }

    async fn report_playback_progress(
        &self,
        ctx: &Context<'_>,
        input: PlaybackProgressInputType,
    ) -> async_graphql::Result<PlaybackSessionType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        let session = api
            .app
            .report_playback_progress_with_action(action, actor, &input.try_into()?)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(session.into())
    }

    async fn ping_playback_session(
        &self,
        ctx: &Context<'_>,
        input: PingPlaybackSessionInputType,
    ) -> async_graphql::Result<PlaybackSessionType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        let session = api
            .app
            .ping_playback_session_with_action(action, actor, &input.try_into()?)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(session.into())
    }

    async fn end_playback_session(
        &self,
        ctx: &Context<'_>,
        input: EndPlaybackSessionInputType,
    ) -> async_graphql::Result<PlaybackSessionType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        let session = api
            .app
            .end_playback_session_with_action(action, actor, &input.try_into()?)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(session.into())
    }
}
