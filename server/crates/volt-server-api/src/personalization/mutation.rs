use async_graphql::{Context, Object};
use volt_server_core::personalization::model::DisplayPreferences;

use crate::context::{app_context, request_action, request_actor};
use crate::personalization::types::{
    DisplayPreferencesType, SaveDisplayPreferencesInputType,
    SetUserItemFavoriteForPlayableInputType, SetUserItemFavoriteInputType,
    SetUserItemPlayedForPlayableInputType, SetUserItemPlayedInputType,
    SetUserItemRatingForPlayableInputType, SetUserItemRatingInputType, SetUserItemsPlayedInputType, UserItemDataType,
};

#[derive(Default)]
pub struct PersonalizationMutation;

#[Object]
impl PersonalizationMutation {
    async fn save_display_preferences(
        &self,
        ctx: &Context<'_>,
        input: SaveDisplayPreferencesInputType,
    ) -> async_graphql::Result<DisplayPreferencesType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        let Some(user_id) = actor.user_id() else {
            return Err(async_graphql::Error::new(
                "authenticated user required for display preferences",
            ));
        };
        let existing = api
            .app
            .display_preferences(
                actor,
                user_id,
                input.display_preferences_id.trim(),
                input.client.trim(),
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        let preferences = merge_display_preferences(existing, input);
        let saved = api
            .app
            .save_display_preferences_with_action(action, actor, user_id, preferences)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(saved.into())
    }

    async fn set_user_item_favorite(
        &self,
        ctx: &Context<'_>,
        input: SetUserItemFavoriteInputType,
    ) -> async_graphql::Result<UserItemDataType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        let data = api
            .app
            .set_user_item_favorite_with_action(
                action,
                actor,
                input.item_ref.trim(),
                input.is_favorite,
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(data.into())
    }

    async fn set_user_item_favorite_for_playable(
        &self,
        ctx: &Context<'_>,
        input: SetUserItemFavoriteForPlayableInputType,
    ) -> async_graphql::Result<Option<UserItemDataType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        let data = api
            .app
            .set_user_item_favorite_for_playable_with_action(
                action,
                actor,
                input.playable_ref.trim(),
                input.is_favorite,
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(data.map(Into::into))
    }

    async fn set_user_item_played(
        &self,
        ctx: &Context<'_>,
        input: SetUserItemPlayedInputType,
    ) -> async_graphql::Result<UserItemDataType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        let data = api
            .app
            .set_user_item_played_with_action(
                action,
                actor,
                input.item_ref.trim(),
                input.played,
                input.last_played_at_ms.map(|value| value.0),
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(data.into())
    }

    /// Marks a group of movies or episodes, such as a season, in one step.
    async fn set_user_items_played(
        &self,
        ctx: &Context<'_>,
        input: SetUserItemsPlayedInputType,
    ) -> async_graphql::Result<Vec<UserItemDataType>> {
        let api = app_context(ctx);
        let data = api
            .app
            .set_user_items_played_with_action(
                request_action(ctx),
                request_actor(ctx),
                &input.item_refs,
                input.played,
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(data.into_iter().map(Into::into).collect())
    }

    async fn set_user_item_played_for_playable(
        &self,
        ctx: &Context<'_>,
        input: SetUserItemPlayedForPlayableInputType,
    ) -> async_graphql::Result<Option<UserItemDataType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        let data = api
            .app
            .set_user_item_played_for_playable_with_action(
                action,
                actor,
                input.playable_ref.trim(),
                input.played,
                input.last_played_at_ms.map(|value| value.0),
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(data.map(Into::into))
    }

    async fn set_user_item_rating(
        &self,
        ctx: &Context<'_>,
        input: SetUserItemRatingInputType,
    ) -> async_graphql::Result<UserItemDataType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        let data = api
            .app
            .set_user_item_rating_with_action(
                action,
                actor,
                input.item_ref.trim(),
                input.personal_rating,
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(data.into())
    }

    async fn set_user_item_rating_for_playable(
        &self,
        ctx: &Context<'_>,
        input: SetUserItemRatingForPlayableInputType,
    ) -> async_graphql::Result<Option<UserItemDataType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        let data = api
            .app
            .set_user_item_rating_for_playable_with_action(
                action,
                actor,
                input.playable_ref.trim(),
                input.personal_rating,
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(data.map(Into::into))
    }
}

fn merge_display_preferences(
    mut preferences: DisplayPreferences,
    input: SaveDisplayPreferencesInputType,
) -> DisplayPreferences {
    if let Some(view_type) = input.view_type {
        preferences.view_type = Some(view_type);
    }
    if let Some(sort_by) = input.sort_by {
        preferences.sort_by = sort_by;
    }
    if let Some(index_by) = input.index_by {
        preferences.index_by = Some(index_by);
    }
    if let Some(remember_indexing) = input.remember_indexing {
        preferences.remember_indexing = remember_indexing;
    }
    if let Some(primary_image_height) = input.primary_image_height {
        preferences.primary_image_height = primary_image_height;
    }
    if let Some(primary_image_width) = input.primary_image_width {
        preferences.primary_image_width = primary_image_width;
    }
    if let Some(custom_prefs) = input.custom_prefs {
        for entry in custom_prefs {
            preferences.custom_prefs.insert(entry.key, entry.value);
        }
    }
    if let Some(scroll_direction) = input.scroll_direction {
        preferences.scroll_direction = scroll_direction;
    }
    if let Some(show_backdrop) = input.show_backdrop {
        preferences.show_backdrop = show_backdrop;
    }
    if let Some(remember_sorting) = input.remember_sorting {
        preferences.remember_sorting = remember_sorting;
    }
    if let Some(sort_order) = input.sort_order {
        preferences.sort_order = sort_order;
    }
    if let Some(show_sidebar) = input.show_sidebar {
        preferences.show_sidebar = show_sidebar;
    }
    preferences
}
