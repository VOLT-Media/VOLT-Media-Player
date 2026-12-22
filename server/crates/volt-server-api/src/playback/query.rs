use async_graphql::{Context, Object};
use volt_model::identity::ids::PlaybackSessionId;
use volt_server_core::app::{DEFAULT_EVENT_HISTORY_LIMIT, MAX_EVENT_HISTORY_LIMIT};

use crate::context::{app_context, request_actor};
use crate::playback::subscription::{
    PlaybackBookmarkEventFilter, PlaybackEventFilter, playback_bookmark_event_for_actor,
    playback_event_for_actor, validate_playback_event_filter,
};
use crate::playback::types::{
    ActivePlaybackSessionType, PlaybackBookmarkEventHistoryInputType, PlaybackBookmarkEventType,
    PlayableVersionType, PlaybackBookmarkType, PlaybackCapabilityType, PlaybackDecisionForPlayableInputType,
    PlaybackDecisionInputType, PlaybackDecisionType, PlaybackEventHistoryInputType, PlaybackProfileInputType,
    PlaybackSessionEventType, PlaybackSessionType,
};

#[derive(Default)]
pub struct PlaybackQuery;

#[Object]
impl PlaybackQuery {
    async fn playback_capabilities(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<PlaybackCapabilityType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let capabilities = api
            .app
            .playback_capabilities(actor)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(capabilities
            .into_iter()
            .map(PlaybackCapabilityType::from)
            .collect())
    }

    async fn playback_bookmark(
        &self,
        ctx: &Context<'_>,
        media_id: String,
    ) -> async_graphql::Result<Option<PlaybackBookmarkType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let bookmark = api
            .app
            .playback_bookmark(actor, &media_id)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(bookmark.map(Into::into))
    }

    async fn playback_bookmark_for_playable(
        &self,
        ctx: &Context<'_>,
        playable_ref: String,
    ) -> async_graphql::Result<Option<PlaybackBookmarkType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let bookmark = api
            .app
            .playback_bookmark_for_playable(actor, &playable_ref)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(bookmark.map(Into::into))
    }

    async fn playback_decision(
        &self,
        ctx: &Context<'_>,
        input: PlaybackDecisionInputType,
    ) -> async_graphql::Result<PlaybackDecisionType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let decision = api
            .app
            .playback_decision(actor, &input.try_into()?)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(decision.into())
    }

    async fn playback_decision_for_playable(
        &self,
        ctx: &Context<'_>,
        input: PlaybackDecisionForPlayableInputType,
    ) -> async_graphql::Result<Option<PlaybackDecisionType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let Some(playable) = api
            .app
            .player_playable(actor, input.playable_ref.trim())
            .map_err(|error| async_graphql::Error::new(error.to_string()))?
        else {
            return Ok(None);
        };
        let playable_ref = playable.playable_ref;
        let decision_input = input.into_decision_input(playable.media_id)?;
        let decision = api
            .app
            .playback_decision(actor, &decision_input)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        let mut decision = PlaybackDecisionType::from(decision);
        decision.playable_ref = Some(playable_ref);
        Ok(Some(decision))
    }

    /// The files of a movie or episode this viewer can choose from.
    async fn playable_versions(
        &self,
        ctx: &Context<'_>,
        playable_ref: String,
        playback_profile: PlaybackProfileInputType,
    ) -> async_graphql::Result<Vec<PlayableVersionType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let versions = api
            .app
            .playable_versions(actor, &playable_ref, &playback_profile.into())
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(versions.into_iter().map(Into::into).collect())
    }

    async fn active_playback_sessions(
        &self,
        ctx: &Context<'_>,
        current_device_only: Option<bool>,
        active_within_ms: Option<u64>,
    ) -> async_graphql::Result<Vec<ActivePlaybackSessionType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let sessions = api
            .app
            .active_playback_sessions(
                actor,
                current_device_only.unwrap_or(false),
                active_within_ms,
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(sessions.into_iter().map(Into::into).collect())
    }

    async fn active_playback_sessions_for_playable(
        &self,
        ctx: &Context<'_>,
        playable_ref: String,
        current_device_only: Option<bool>,
        active_within_ms: Option<u64>,
    ) -> async_graphql::Result<Vec<ActivePlaybackSessionType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let sessions = api
            .app
            .active_playback_sessions_for_playable(
                actor,
                &playable_ref,
                current_device_only.unwrap_or(false),
                active_within_ms,
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(sessions.into_iter().map(Into::into).collect())
    }

    async fn playback_session(
        &self,
        ctx: &Context<'_>,
        playback_session_id: String,
        current_device_only: Option<bool>,
    ) -> async_graphql::Result<Option<PlaybackSessionType>> {
        let playback_session_id = parse_playback_session_id(&playback_session_id)?;
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let session = api
            .app
            .playback_session(
                actor,
                playback_session_id,
                current_device_only.unwrap_or(false),
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(session.map(Into::into))
    }

    async fn playback_event_history(
        &self,
        ctx: &Context<'_>,
        input: Option<PlaybackEventHistoryInputType>,
    ) -> async_graphql::Result<Vec<PlaybackSessionEventType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let input = input.unwrap_or_default();
        let (after_sequence, limit) = playback_history_cursor(input.after_sequence.map(|value| value.0), input.limit)?;
        let filter = PlaybackEventFilter::from_input(&api.app, actor, input.filter)?;
        validate_playback_event_filter(&api.app, actor, &filter)?;
        let events = api
            .app
            .playback_event_history(actor, filter.current_device_only, after_sequence, limit)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(events
            .into_iter()
            .filter_map(|event| playback_event_for_actor(&api.app, actor, &filter, event))
            .collect())
    }

    async fn playback_bookmark_event_history(
        &self,
        ctx: &Context<'_>,
        input: Option<PlaybackBookmarkEventHistoryInputType>,
    ) -> async_graphql::Result<Vec<PlaybackBookmarkEventType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let input = input.unwrap_or_default();
        let (after_sequence, limit) = playback_history_cursor(input.after_sequence.map(|value| value.0), input.limit)?;
        let filter = PlaybackBookmarkEventFilter::from_input(
            &api.app,
            actor,
            input.filter.unwrap_or_default(),
        )?;
        let events = api
            .app
            .playback_bookmark_event_history(actor, after_sequence, limit)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(events
            .into_iter()
            .filter_map(|event| playback_bookmark_event_for_actor(&api.app, actor, &filter, event))
            .collect())
    }
}

fn playback_history_cursor(
    after_sequence: Option<u64>,
    limit: Option<i32>,
) -> async_graphql::Result<(u64, u32)> {
    let limit = limit.unwrap_or(DEFAULT_EVENT_HISTORY_LIMIT as i32);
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
    Ok((after_sequence.unwrap_or_default(), limit))
}

fn parse_playback_session_id(
    playback_session_id: &str,
) -> async_graphql::Result<PlaybackSessionId> {
    playback_session_id
        .trim()
        .parse()
        .map_err(|_| async_graphql::Error::new("invalid playback session id"))
}
