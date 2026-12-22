use async_graphql::{Context, Subscription};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::wrappers::errors::BroadcastStreamRecvError;
use tracing::warn;
use volt_model::events::envelope::EventEnvelope;
use volt_model::identity::ids::{PlaylistId, UserId};
use volt_model::playlists::{
    PLAYLIST_CREATED_TOPIC, PLAYLIST_ITEMS_UPDATED_TOPIC, PLAYLIST_SHARING_UPDATED_TOPIC,
    PLAYLIST_UPDATED_TOPIC, PlaylistCreated, PlaylistItemsUpdated, PlaylistSharingUpdated,
    PlaylistUpdated,
};
use volt_server_core::App;
use volt_server_core::authz::model::ActorContext;
use volt_server_core::event_bus::EventBus;

use crate::context::{app_context, request_actor};
use crate::long::Long;
use crate::playlists::types::{PlaylistEventFilterInput, PlaylistEventKindType, PlaylistEventType};

#[derive(Default)]
pub struct PlaylistsSubscription;

#[Subscription]
impl PlaylistsSubscription {
    async fn playlist_events(
        &self,
        ctx: &Context<'_>,
        filter: Option<PlaylistEventFilterInput>,
    ) -> async_graphql::Result<impl tokio_stream::Stream<Item = PlaylistEventType>> {
        let filter = PlaylistEventFilter::from_input(filter)?;
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        validate_playlist_event_filter(&api.app, actor, &filter)?;
        Ok(playlist_event_stream(
            api.app.clone(),
            actor.clone(),
            filter,
        ))
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct PlaylistEventFilter {
    owner_user_id: Option<UserId>,
    playlist_id: Option<PlaylistId>,
}

impl PlaylistEventFilter {
    pub(crate) fn from_input(
        input: Option<PlaylistEventFilterInput>,
    ) -> async_graphql::Result<Self> {
        let input = input.unwrap_or_default();
        Ok(Self {
            owner_user_id: input
                .owner_user_id
                .as_deref()
                .map(parse_user_id)
                .transpose()?,
            playlist_id: input
                .playlist_id
                .as_deref()
                .map(parse_playlist_id)
                .transpose()?,
        })
    }
}

pub(crate) fn validate_playlist_event_filter(
    app: &App,
    actor: &ActorContext,
    filter: &PlaylistEventFilter,
) -> async_graphql::Result<()> {
    if let Some(playlist_id) = filter.playlist_id {
        let Some(playlist) = app
            .playlist(actor, playlist_id)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?
        else {
            return Err(async_graphql::Error::new("playlist not found"));
        };
        if filter
            .owner_user_id
            .is_some_and(|owner_user_id| owner_user_id != playlist.owner_user_id)
        {
            return Err(async_graphql::Error::new(
                "playlist does not match owner filter",
            ));
        }
        return Ok(());
    }

    app.playlists(actor, filter.owner_user_id)
        .map(|_| ())
        .map_err(|error| async_graphql::Error::new(error.to_string()))
}

fn playlist_event_stream(
    app: std::sync::Arc<App>,
    actor: ActorContext,
    filter: PlaylistEventFilter,
) -> impl tokio_stream::Stream<Item = PlaylistEventType> {
    playlist_event_stream_from_bus(app.event_bus(), app, actor, filter)
}

fn playlist_event_stream_from_bus(
    event_bus: std::sync::Arc<EventBus>,
    app: std::sync::Arc<App>,
    actor: ActorContext,
    filter: PlaylistEventFilter,
) -> impl tokio_stream::Stream<Item = PlaylistEventType> {
    BroadcastStream::new(event_bus.subscribe()).filter_map(move |result| {
        let event = match result {
            Ok(event) => event,
            Err(BroadcastStreamRecvError::Lagged(missed)) => {
                warn!(
                    missed_event_count = missed,
                    "playlist subscription lagged and dropped events"
                );
                return None;
            }
        };
        playlist_event_from_envelope(&app, &actor, filter, event)
    })
}

pub(crate) fn playlist_event_from_envelope(
    app: &App,
    actor: &ActorContext,
    filter: PlaylistEventFilter,
    event: EventEnvelope,
) -> Option<PlaylistEventType> {
    let (event_kind, playlist_id, owner_user_id) = match event.topic.0.as_str() {
        PLAYLIST_CREATED_TOPIC => {
            let payload = serde_json::from_value::<PlaylistCreated>(event.payload).ok()?;
            (
                PlaylistEventKindType::Created,
                payload.playlist_id,
                payload.owner_user_id,
            )
        }
        PLAYLIST_UPDATED_TOPIC => {
            let payload = serde_json::from_value::<PlaylistUpdated>(event.payload).ok()?;
            (
                PlaylistEventKindType::Updated,
                payload.playlist_id,
                payload.owner_user_id,
            )
        }
        PLAYLIST_ITEMS_UPDATED_TOPIC => {
            let payload = serde_json::from_value::<PlaylistItemsUpdated>(event.payload).ok()?;
            (
                PlaylistEventKindType::ItemsUpdated,
                payload.playlist_id,
                payload.owner_user_id,
            )
        }
        PLAYLIST_SHARING_UPDATED_TOPIC => {
            let payload = serde_json::from_value::<PlaylistSharingUpdated>(event.payload).ok()?;
            (
                PlaylistEventKindType::SharingUpdated,
                payload.playlist_id,
                payload.owner_user_id,
            )
        }
        _ => return None,
    };

    if filter
        .playlist_id
        .is_some_and(|expected| expected != playlist_id)
        || filter
            .owner_user_id
            .is_some_and(|expected| expected != owner_user_id)
    {
        return None;
    }

    let playlist = app.playlist(actor, playlist_id).ok().flatten()?;
    Some(PlaylistEventType {
        sequence: Long(event.sequence),
        occurred_at_ms: Long(event.occurred_at.0),
        event_kind,
        playlist: playlist.into(),
    })
}

fn parse_playlist_id(value: &str) -> async_graphql::Result<PlaylistId> {
    value
        .trim()
        .parse::<PlaylistId>()
        .map_err(|error| async_graphql::Error::new(error.to_string()))
}

fn parse_user_id(value: &str) -> async_graphql::Result<UserId> {
    value
        .trim()
        .parse::<UserId>()
        .map_err(|error| async_graphql::Error::new(error.to_string()))
}
