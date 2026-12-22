use async_graphql::{Context, Object};
use volt_server_core::app::{DEFAULT_EVENT_HISTORY_LIMIT, MAX_EVENT_HISTORY_LIMIT};

use crate::context::{app_context, request_actor};
use crate::personalization::subscription::{
    DisplayPreferencesEventFilter, UserItemDataEventFilter,
    display_preferences_event_from_envelope, user_item_data_event_from_envelope,
};
use crate::personalization::types::{
    DisplayPreferencesEventHistoryInputType, DisplayPreferencesEventType, DisplayPreferencesType,
    UserItemDataEventHistoryInputType, UserItemDataEventType, UserItemDataType,
};

#[derive(Default)]
pub struct PersonalizationQuery;

#[Object]
impl PersonalizationQuery {
    async fn display_preferences(
        &self,
        ctx: &Context<'_>,
        display_preferences_id: String,
        client: String,
    ) -> async_graphql::Result<DisplayPreferencesType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let Some(user_id) = actor.user_id() else {
            return Err(async_graphql::Error::new(
                "authenticated user required for display preferences",
            ));
        };
        let preferences = api
            .app
            .display_preferences(actor, user_id, display_preferences_id.trim(), client.trim())
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(preferences.into())
    }

    async fn user_item_data(
        &self,
        ctx: &Context<'_>,
        item_ref: String,
    ) -> async_graphql::Result<UserItemDataType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let data = api
            .app
            .user_item_data(actor, item_ref.trim())
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(data.into())
    }

    async fn user_item_data_for_playable(
        &self,
        ctx: &Context<'_>,
        playable_ref: String,
    ) -> async_graphql::Result<Option<UserItemDataType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let data = api
            .app
            .user_item_data_for_playable(actor, playable_ref.trim())
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(data.map(Into::into))
    }

    async fn display_preferences_event_history(
        &self,
        ctx: &Context<'_>,
        input: Option<DisplayPreferencesEventHistoryInputType>,
    ) -> async_graphql::Result<Vec<DisplayPreferencesEventType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let Some(user_id) = actor.user_id() else {
            return Err(async_graphql::Error::new(
                "authenticated user required for display preferences events",
            ));
        };
        let (after_sequence, limit, filter) = display_preferences_event_history_parts(input)?;
        let events = api
            .app
            .display_preferences_event_history(actor, user_id, after_sequence, limit)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(events
            .into_iter()
            .filter_map(|event| display_preferences_event_from_envelope(user_id, &filter, event))
            .collect())
    }

    async fn user_item_data_event_history(
        &self,
        ctx: &Context<'_>,
        input: Option<UserItemDataEventHistoryInputType>,
    ) -> async_graphql::Result<Vec<UserItemDataEventType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let Some(user_id) = actor.user_id() else {
            return Err(async_graphql::Error::new(
                "authenticated user required for user item data events",
            ));
        };
        let (after_sequence, limit, filter) =
            user_item_data_event_history_parts(&api.app, actor, input)?;
        let events = api
            .app
            .user_item_data_event_history(actor, after_sequence, limit)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(events
            .into_iter()
            .filter_map(|event| user_item_data_event_from_envelope(user_id, &filter, event))
            .collect())
    }
}

fn display_preferences_event_history_parts(
    input: Option<DisplayPreferencesEventHistoryInputType>,
) -> async_graphql::Result<(u64, u32, DisplayPreferencesEventFilter)> {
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
    Ok((
        input.after_sequence.unwrap_or_default().0,
        limit,
        DisplayPreferencesEventFilter::from_input(input.filter),
    ))
}

fn user_item_data_event_history_parts(
    app: &volt_server_core::App,
    actor: &volt_server_core::authz::model::ActorContext,
    input: Option<UserItemDataEventHistoryInputType>,
) -> async_graphql::Result<(u64, u32, UserItemDataEventFilter)> {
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
    let mut filter = UserItemDataEventFilter::from_inputs(None, None, input.filter)?;
    if let Some(playable_ref) = filter.playable_ref.as_deref() {
        let playable_item_ref = app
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
    Ok((input.after_sequence.unwrap_or_default().0, limit, filter))
}
