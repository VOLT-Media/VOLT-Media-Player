use async_graphql::{Context, Subscription};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::wrappers::errors::BroadcastStreamRecvError;
use tracing::warn;
use volt_model::events::envelope::EventEnvelope;
use volt_model::identity::ids::PlaybackSessionId;
use volt_model::playback::model::PlaybackItemKind;
use volt_model::playback::session::{
    PlaybackBookmarkUpdated, PlaybackEnded, PlaybackProgressReported, PlaybackSeeked,
    PlaybackSession, PlaybackStarted,
};
use volt_model::playback::{
    PLAYBACK_BOOKMARK_UPDATED_TOPIC, PLAYBACK_ENDED_TOPIC, PLAYBACK_PROGRESS_REPORTED_TOPIC,
    PLAYBACK_SEEKED_TOPIC, PLAYBACK_STARTED_TOPIC,
};
use volt_server_core::App;
use volt_server_core::authz::model::ActorContext;

use crate::context::{app_context, request_actor};
use crate::long::Long;
use crate::playback::types::{
    PlaybackBookmarkEventFilterInput, PlaybackBookmarkEventKindType, PlaybackBookmarkEventType,
    PlaybackEventFilterInput, PlaybackSessionEventKindType, PlaybackSessionEventType,
    PlaybackStateType, playback_item_playable_ref,
};

#[derive(Default)]
pub struct PlaybackSubscription;

#[Subscription]
impl PlaybackSubscription {
    async fn playback_events(
        &self,
        ctx: &Context<'_>,
        filter: Option<PlaybackEventFilterInput>,
    ) -> async_graphql::Result<impl tokio_stream::Stream<Item = PlaybackSessionEventType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let filter = PlaybackEventFilter::from_input(&api.app, actor, filter)?;
        validate_playback_event_filter(&api.app, actor, &filter)?;
        Ok(playback_event_stream(
            api.app.clone(),
            actor.clone(),
            filter,
        ))
    }

    async fn playback_bookmark_events(
        &self,
        ctx: &Context<'_>,
        filter: Option<PlaybackBookmarkEventFilterInput>,
    ) -> async_graphql::Result<impl tokio_stream::Stream<Item = PlaybackBookmarkEventType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let filter =
            PlaybackBookmarkEventFilter::from_input(&api.app, actor, filter.unwrap_or_default())?;
        Ok(playback_bookmark_event_stream(
            api.app.clone(),
            actor.clone(),
            filter,
        ))
    }

    async fn playback_session_events(
        &self,
        ctx: &Context<'_>,
        playback_session_id: String,
    ) -> async_graphql::Result<impl tokio_stream::Stream<Item = PlaybackSessionEventType>> {
        let playback_session_id = parse_playback_session_id(&playback_session_id)?;
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let filter = PlaybackEventFilter {
            playback_session_id: Some(playback_session_id),
            playable: None,
            current_device_only: false,
        };
        validate_playback_event_filter(&api.app, actor, &filter)?;
        Ok(playback_event_stream(
            api.app.clone(),
            actor.clone(),
            filter,
        ))
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct PlaybackBookmarkEventFilter {
    pub(super) media_id: Option<String>,
}

impl PlaybackBookmarkEventFilter {
    pub(super) fn from_input(
        app: &App,
        actor: &ActorContext,
        input: PlaybackBookmarkEventFilterInput,
    ) -> async_graphql::Result<Self> {
        app.ensure_playback_event_access(actor, false)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        match (
            input.media_id.as_deref().map(str::trim),
            input.playable_ref.as_deref().map(str::trim),
        ) {
            (Some(media_id), None) => {
                app.playback_bookmark(actor, media_id)
                    .map_err(|error| async_graphql::Error::new(error.to_string()))?;
                Ok(Self {
                    media_id: Some(media_id.to_string()),
                })
            }
            (None, Some(playable_ref)) => {
                let Some(playable) = app
                    .player_playable(actor, playable_ref)
                    .map_err(|error| async_graphql::Error::new(error.to_string()))?
                else {
                    return Err(async_graphql::Error::new("playable not found"));
                };
                Ok(Self {
                    media_id: Some(playable.media_id),
                })
            }
            (None, None) => Ok(Self::default()),
            (Some(_), Some(_)) => Err(async_graphql::Error::new(
                "provide either mediaId or playableRef, not both",
            )),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct PlaybackEventFilter {
    pub(super) playback_session_id: Option<PlaybackSessionId>,
    pub(super) playable: Option<PlaybackEventPlayableFilter>,
    pub(super) current_device_only: bool,
}

#[derive(Debug, Clone)]
pub(super) struct PlaybackEventPlayableFilter {
    pub(super) item_kind: PlaybackItemKind,
    pub(super) media_id: String,
}

impl PlaybackEventFilter {
    pub(super) fn from_input(
        app: &App,
        actor: &ActorContext,
        input: Option<PlaybackEventFilterInput>,
    ) -> async_graphql::Result<Self> {
        let input = input.unwrap_or_default();
        let playable = match input.playable_ref.as_deref().map(str::trim) {
            Some(playable_ref) => {
                let Some(playable) = app
                    .player_playable(actor, playable_ref)
                    .map_err(|error| async_graphql::Error::new(error.to_string()))?
                else {
                    return Err(async_graphql::Error::new("playable not found"));
                };
                Some(PlaybackEventPlayableFilter {
                    item_kind: playable.item_kind,
                    media_id: playable.media_id,
                })
            }
            None => None,
        };
        Ok(Self {
            playback_session_id: input
                .playback_session_id
                .as_deref()
                .map(parse_playback_session_id)
                .transpose()?,
            playable,
            current_device_only: input.current_device_only.unwrap_or(false),
        })
    }
}

pub(super) fn validate_playback_event_filter(
    app: &App,
    actor: &ActorContext,
    filter: &PlaybackEventFilter,
) -> async_graphql::Result<()> {
    app.ensure_playback_event_access(actor, filter.current_device_only)
        .map_err(|error| async_graphql::Error::new(error.to_string()))?;
    if let Some(playback_session_id) = filter.playback_session_id {
        let visible = app
            .can_view_playback_session(actor, playback_session_id, filter.current_device_only)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        if !visible {
            return Err(async_graphql::Error::new("playback session not found"));
        }
    }
    Ok(())
}

fn playback_event_stream(
    app: std::sync::Arc<App>,
    actor: ActorContext,
    filter: PlaybackEventFilter,
) -> impl tokio_stream::Stream<Item = PlaybackSessionEventType> {
    BroadcastStream::new(app.event_bus().subscribe()).filter_map(move |result| {
        let event = match result {
            Ok(event) => event,
            Err(BroadcastStreamRecvError::Lagged(missed)) => {
                warn!(
                    missed_event_count = missed,
                    "playback subscription lagged and dropped events"
                );
                return None;
            }
        };
        playback_event_for_actor(&app, &actor, &filter, event)
    })
}

fn playback_bookmark_event_stream(
    app: std::sync::Arc<App>,
    actor: ActorContext,
    filter: PlaybackBookmarkEventFilter,
) -> impl tokio_stream::Stream<Item = PlaybackBookmarkEventType> {
    BroadcastStream::new(app.event_bus().subscribe()).filter_map(move |result| {
        let event = match result {
            Ok(event) => event,
            Err(BroadcastStreamRecvError::Lagged(missed)) => {
                warn!(
                    missed_event_count = missed,
                    "playback bookmark subscription lagged and dropped events"
                );
                return None;
            }
        };
        playback_bookmark_event_for_actor(&app, &actor, &filter, event)
    })
}

pub(super) fn playback_event_for_actor(
    app: &App,
    actor: &ActorContext,
    filter: &PlaybackEventFilter,
    event: EventEnvelope,
) -> Option<PlaybackSessionEventType> {
    let playback_event = playback_event_from_envelope(event)?;
    let playback_session_id = playback_event
        .playback_session_id
        .parse::<PlaybackSessionId>()
        .ok()?;
    if filter
        .playback_session_id
        .as_ref()
        .is_some_and(|expected| playback_session_id != *expected)
    {
        return None;
    }
    match app.playback_session(actor, playback_session_id, filter.current_device_only) {
        Ok(Some(session)) => {
            if filter.playable.as_ref().is_some_and(|playable| {
                session.item_kind != playable.item_kind || session.item_id != playable.media_id
            }) {
                return None;
            }
            Some(playback_event_with_session(playback_event, &session))
        }
        Ok(None) => None,
        Err(error) => {
            warn!(
                %error,
                %playback_session_id,
                "failed to authorize playback event"
            );
            None
        }
    }
}

pub(super) fn playback_bookmark_event_for_actor(
    app: &App,
    actor: &ActorContext,
    filter: &PlaybackBookmarkEventFilter,
    event: EventEnvelope,
) -> Option<PlaybackBookmarkEventType> {
    let (sequence, occurred_at_ms, payload) = playback_bookmark_payload_from_envelope(event)?;
    let Some(user_id) = actor.user_id() else {
        return None;
    };
    if payload.user_id != user_id {
        return None;
    }
    if filter
        .media_id
        .as_deref()
        .is_some_and(|media_id| payload.item_id != media_id.trim())
    {
        return None;
    }
    match app.playback_bookmark(actor, &payload.item_id) {
        Ok(_) => Some(playback_bookmark_event(sequence, occurred_at_ms, payload)),
        Err(error) => {
            warn!(
                %error,
                item_id = %payload.item_id,
                "failed to authorize playback bookmark event"
            );
            None
        }
    }
}

fn playback_bookmark_payload_from_envelope(
    event: EventEnvelope,
) -> Option<(u64, u64, PlaybackBookmarkUpdated)> {
    if event.topic.0.as_str() != PLAYBACK_BOOKMARK_UPDATED_TOPIC {
        return None;
    }
    let payload = serde_json::from_value::<PlaybackBookmarkUpdated>(event.payload).ok()?;
    Some((event.sequence, event.occurred_at.0, payload))
}

fn playback_bookmark_event(
    sequence: u64,
    occurred_at_ms: u64,
    payload: PlaybackBookmarkUpdated,
) -> PlaybackBookmarkEventType {
    let playable_ref = playback_item_playable_ref(payload.item_kind, &payload.item_id);

    PlaybackBookmarkEventType {
        sequence: Long(sequence),
        occurred_at_ms: Long(occurred_at_ms),
        event_kind: PlaybackBookmarkEventKindType::Updated,
        item_kind: payload.item_kind.into(),
        item_id: payload.item_id,
        playable_ref,
        position_ms: payload.position_ms,
        runtime_ms: payload.runtime_ms,
        resumable: payload.resumable,
    }
}

fn playback_event_from_envelope(event: EventEnvelope) -> Option<PlaybackSessionEventType> {
    match event.topic.0.as_str() {
        PLAYBACK_STARTED_TOPIC => {
            let payload = serde_json::from_value::<PlaybackStarted>(event.payload).ok()?;
            let playable_ref = playback_item_playable_ref(payload.item_kind, &payload.item_id);

            Some(PlaybackSessionEventType {
                sequence: Long(event.sequence),
                occurred_at_ms: Long(event.occurred_at.0),
                event_kind: PlaybackSessionEventKindType::Started,
                playback_session_id: payload.playback_session_id.to_string(),
                item_kind: Some(payload.item_kind.into()),
                item_id: Some(payload.item_id),
                playable_ref: Some(playable_ref),
                media_source_id: Some(payload.media_source_id.to_string()),
                method: Some(payload.method.into()),
                position_ms: None,
                state: None,
                is_paused: None,
                is_muted: None,
                volume_level: None,
            })
        }
        PLAYBACK_PROGRESS_REPORTED_TOPIC => {
            let payload = serde_json::from_value::<PlaybackProgressReported>(event.payload).ok()?;
            playback_position_event(
                event.sequence,
                event.occurred_at.0,
                payload.playback_session_id,
                PlaybackSessionEventKindType::ProgressReported,
                payload.position_ms,
                payload.state.map(Into::into),
                payload.is_paused,
                payload.is_muted,
                payload.volume_level,
            )
        }
        PLAYBACK_SEEKED_TOPIC => {
            let payload = serde_json::from_value::<PlaybackSeeked>(event.payload).ok()?;
            playback_position_event(
                event.sequence,
                event.occurred_at.0,
                payload.playback_session_id,
                PlaybackSessionEventKindType::Seeked,
                payload.position_ms,
                None,
                None,
                None,
                None,
            )
        }
        PLAYBACK_ENDED_TOPIC => {
            let payload = serde_json::from_value::<PlaybackEnded>(event.payload).ok()?;
            playback_position_event(
                event.sequence,
                event.occurred_at.0,
                payload.playback_session_id,
                PlaybackSessionEventKindType::Ended,
                payload.position_ms,
                None,
                None,
                None,
                None,
            )
        }
        _ => None,
    }
}

fn playback_event_with_session(
    mut playback_event: PlaybackSessionEventType,
    session: &PlaybackSession,
) -> PlaybackSessionEventType {
    if playback_event.item_kind.is_none() {
        playback_event.item_kind = Some(session.item_kind.into());
    }
    if playback_event.item_id.is_none() {
        playback_event.item_id = Some(session.item_id.clone());
    }
    if playback_event.playable_ref.is_none() {
        playback_event.playable_ref = Some(playback_item_playable_ref(
            session.item_kind,
            &session.item_id,
        ));
    }
    if playback_event.media_source_id.is_none() {
        playback_event.media_source_id = Some(session.media_source_id.to_string());
    }
    if playback_event.method.is_none() {
        playback_event.method = Some(session.selected_method.into());
    }
    playback_event
}

fn playback_position_event(
    sequence: u64,
    occurred_at_ms: u64,
    payload_session_id: PlaybackSessionId,
    event_kind: PlaybackSessionEventKindType,
    position_ms: u64,
    state: Option<PlaybackStateType>,
    is_paused: Option<bool>,
    is_muted: Option<bool>,
    volume_level: Option<u32>,
) -> Option<PlaybackSessionEventType> {
    Some(PlaybackSessionEventType {
        sequence: Long(sequence),
        occurred_at_ms: Long(occurred_at_ms),
        event_kind,
        playback_session_id: payload_session_id.to_string(),
        item_kind: None,
        item_id: None,
        playable_ref: None,
        media_source_id: None,
        method: None,
        position_ms: Some(position_ms),
        state,
        is_paused,
        is_muted,
        volume_level,
    })
}

fn parse_playback_session_id(
    playback_session_id: &str,
) -> async_graphql::Result<PlaybackSessionId> {
    playback_session_id
        .trim()
        .parse()
        .map_err(|error: uuid::Error| async_graphql::Error::new(error.to_string()))
}
