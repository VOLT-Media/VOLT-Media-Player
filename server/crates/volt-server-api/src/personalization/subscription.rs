use async_graphql::{Context, Subscription};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::wrappers::errors::BroadcastStreamRecvError;
use tracing::warn;
use volt_model::events::envelope::EventEnvelope;
use volt_model::personalization::{
    DISPLAY_PREFERENCES_UPDATED_TOPIC, DisplayPreferencesUpdated, USER_ITEM_DATA_UPDATED_TOPIC,
    UserItemDataUpdated,
};
use volt_server_core::event_bus::EventBus;

use crate::context::{app_context, request_actor};
use crate::long::Long;
use crate::personalization::types::{
    DisplayPreferencesEventFilterInput, DisplayPreferencesEventType, UserItemDataEventFilterInput,
    UserItemDataEventType, UserItemDataType,
};

#[derive(Default)]
pub struct PersonalizationSubscription;

#[Subscription]
impl PersonalizationSubscription {
    async fn display_preferences_events(
        &self,
        ctx: &Context<'_>,
        filter: Option<DisplayPreferencesEventFilterInput>,
    ) -> async_graphql::Result<impl tokio_stream::Stream<Item = DisplayPreferencesEventType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let Some(user_id) = actor.user_id() else {
            return Err(async_graphql::Error::new(
                "authenticated user required for display preferences events",
            ));
        };
        let filter = DisplayPreferencesEventFilter::from_input(filter);
        if let (Some(display_preferences_id), Some(client)) = (
            filter.display_preferences_id.as_deref(),
            filter.client.as_deref(),
        ) {
            api.app
                .display_preferences(actor, user_id, display_preferences_id, client)
                .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        }
        Ok(display_preferences_event_stream(
            api.app.event_bus(),
            user_id,
            filter,
        ))
    }

    async fn user_item_data_events(
        &self,
        ctx: &Context<'_>,
        item_ref: Option<String>,
        playable_ref: Option<String>,
        filter: Option<UserItemDataEventFilterInput>,
    ) -> async_graphql::Result<impl tokio_stream::Stream<Item = UserItemDataEventType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let Some(user_id) = actor.user_id() else {
            return Err(async_graphql::Error::new(
                "authenticated user required for user item data events",
            ));
        };
        let mut filter = UserItemDataEventFilter::from_inputs(
            item_ref.as_deref(),
            playable_ref.as_deref(),
            filter,
        )?;
        if let Some(playable_ref) = filter.playable_ref.as_deref() {
            let playable_item_ref = api
                .app
                .user_item_ref_for_playable(actor, playable_ref)
                .map_err(|error| async_graphql::Error::new(error.to_string()))?;
            match (filter.item_ref.as_deref(), playable_item_ref) {
                (Some(item_ref), Some(playable_item_ref)) if item_ref != playable_item_ref => {
                    return Err(async_graphql::Error::new(
                        "itemRef does not match playableRef",
                    ));
                }
                (None, Some(playable_item_ref)) => {
                    filter.item_ref = Some(playable_item_ref);
                }
                (_, None) => {
                    filter.match_none = true;
                }
                _ => {}
            }
        }
        if !filter.match_none {
            if let Some(item_ref) = filter.item_ref.as_deref() {
                api.app
                    .user_item_data(actor, item_ref)
                    .map_err(|error| async_graphql::Error::new(error.to_string()))?;
            }
        }
        Ok(user_item_data_event_stream(
            api.app.event_bus(),
            user_id,
            filter,
        ))
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct UserItemDataEventFilter {
    pub(super) item_ref: Option<String>,
    pub(super) playable_ref: Option<String>,
    pub(super) match_none: bool,
}

#[derive(Debug, Clone, Default)]
pub(super) struct DisplayPreferencesEventFilter {
    display_preferences_id: Option<String>,
    client: Option<String>,
}

impl DisplayPreferencesEventFilter {
    pub(super) fn from_input(input: Option<DisplayPreferencesEventFilterInput>) -> Self {
        let input = input.unwrap_or(DisplayPreferencesEventFilterInput {
            display_preferences_id: None,
            client: None,
        });
        Self {
            display_preferences_id: input
                .display_preferences_id
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty()),
            client: input
                .client
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty()),
        }
    }
}

impl UserItemDataEventFilter {
    pub(super) fn from_inputs(
        item_ref: Option<&str>,
        playable_ref: Option<&str>,
        filter: Option<UserItemDataEventFilterInput>,
    ) -> async_graphql::Result<Self> {
        let direct_item_ref = item_ref.map(normalize_item_ref).transpose()?;
        let direct_playable_ref = playable_ref.map(normalize_playable_ref).transpose()?;
        let filter = filter.unwrap_or_default();
        let filter_item_ref = filter
            .item_ref
            .map(|item_ref| normalize_item_ref(&item_ref))
            .transpose()?;
        let filter_playable_ref = filter
            .playable_ref
            .map(|playable_ref| normalize_playable_ref(&playable_ref))
            .transpose()?;
        let item_ref = match (direct_item_ref, filter_item_ref) {
            (Some(direct), Some(filtered)) if direct != filtered => {
                return Err(async_graphql::Error::new(
                    "itemRef does not match filter.itemRef",
                ));
            }
            (Some(direct), _) => Some(direct),
            (None, filtered) => filtered,
        };
        let playable_ref = match (direct_playable_ref, filter_playable_ref) {
            (Some(direct), Some(filtered)) if direct != filtered => {
                return Err(async_graphql::Error::new(
                    "playableRef does not match filter.playableRef",
                ));
            }
            (Some(direct), _) => Some(direct),
            (None, filtered) => filtered,
        };
        Ok(Self {
            item_ref,
            playable_ref,
            match_none: false,
        })
    }
}

fn user_item_data_event_stream(
    event_bus: std::sync::Arc<EventBus>,
    user_id: volt_model::identity::ids::UserId,
    filter: UserItemDataEventFilter,
) -> impl tokio_stream::Stream<Item = UserItemDataEventType> {
    personalization_event_stream(event_bus, user_id, filter)
}

fn display_preferences_event_stream(
    event_bus: std::sync::Arc<EventBus>,
    user_id: volt_model::identity::ids::UserId,
    filter: DisplayPreferencesEventFilter,
) -> impl tokio_stream::Stream<Item = DisplayPreferencesEventType> {
    BroadcastStream::new(event_bus.subscribe()).filter_map(move |result| {
        let event = match result {
            Ok(event) => event,
            Err(BroadcastStreamRecvError::Lagged(missed)) => {
                warn!(
                    missed_event_count = missed,
                    "display preferences subscription lagged and dropped events"
                );
                return None;
            }
        };
        display_preferences_event_from_envelope(user_id, &filter, event)
    })
}

fn personalization_event_stream(
    event_bus: std::sync::Arc<EventBus>,
    user_id: volt_model::identity::ids::UserId,
    filter: UserItemDataEventFilter,
) -> impl tokio_stream::Stream<Item = UserItemDataEventType> {
    BroadcastStream::new(event_bus.subscribe()).filter_map(move |result| {
        let event = match result {
            Ok(event) => event,
            Err(BroadcastStreamRecvError::Lagged(missed)) => {
                warn!(
                    missed_event_count = missed,
                    "user item data subscription lagged and dropped events"
                );
                return None;
            }
        };
        user_item_data_event_from_envelope(user_id, &filter, event)
    })
}

pub(super) fn display_preferences_event_from_envelope(
    user_id: volt_model::identity::ids::UserId,
    filter: &DisplayPreferencesEventFilter,
    event: EventEnvelope,
) -> Option<DisplayPreferencesEventType> {
    if event.topic.0 != DISPLAY_PREFERENCES_UPDATED_TOPIC {
        return None;
    }
    let sequence = event.sequence;
    let occurred_at_ms = event.occurred_at.0;
    let payload = serde_json::from_value::<DisplayPreferencesUpdated>(event.payload).ok()?;
    if payload.user_id != user_id {
        return None;
    }
    if filter
        .display_preferences_id
        .as_ref()
        .is_some_and(|expected| payload.display_preferences_id != *expected)
    {
        return None;
    }
    if filter
        .client
        .as_ref()
        .is_some_and(|expected| payload.client != *expected)
    {
        return None;
    }
    Some(DisplayPreferencesEventType {
        sequence: Long(sequence),
        occurred_at_ms: Long(occurred_at_ms),
        preferences: payload.into(),
    })
}

pub(super) fn user_item_data_event_from_envelope(
    user_id: volt_model::identity::ids::UserId,
    filter: &UserItemDataEventFilter,
    event: EventEnvelope,
) -> Option<UserItemDataEventType> {
    if filter.match_none {
        return None;
    }
    if event.topic.0 != USER_ITEM_DATA_UPDATED_TOPIC {
        return None;
    }
    let sequence = event.sequence;
    let occurred_at_ms = event.occurred_at.0;
    let payload = serde_json::from_value::<UserItemDataUpdated>(event.payload).ok()?;
    if payload.user_id != user_id {
        return None;
    }
    if filter
        .item_ref
        .as_ref()
        .is_some_and(|item_ref| payload.item_ref != *item_ref)
    {
        return None;
    }
    Some(UserItemDataEventType {
        sequence: Long(sequence),
        occurred_at_ms: Long(occurred_at_ms),
        item_data: UserItemDataType::try_from(payload).ok()?,
    })
}

fn normalize_item_ref(item_ref: &str) -> async_graphql::Result<String> {
    let item_ref = item_ref.trim();
    if item_ref.is_empty() {
        return Err(async_graphql::Error::new("item ref is required"));
    }
    Ok(item_ref.to_string())
}

fn normalize_playable_ref(playable_ref: &str) -> async_graphql::Result<String> {
    let playable_ref = playable_ref.trim();
    if playable_ref.is_empty() {
        return Err(async_graphql::Error::new("playable ref is required"));
    }
    Ok(playable_ref.to_string())
}
