use volt_client_core::personalization::graphql::{
    DISPLAY_PREFERENCES_EVENT_HISTORY_QUERY, DISPLAY_PREFERENCES_EVENTS_SUBSCRIPTION,
    LOAD_DISPLAY_PREFERENCES_QUERY, LOAD_USER_ITEM_DATA_FOR_PLAYABLE_QUERY,
    LOAD_USER_ITEM_DATA_QUERY, SAVE_DISPLAY_PREFERENCES_MUTATION,
    SET_USER_ITEM_FAVORITE_FOR_PLAYABLE_MUTATION, SET_USER_ITEM_FAVORITE_MUTATION,
    SET_USER_ITEM_PLAYED_FOR_PLAYABLE_MUTATION, SET_USER_ITEM_PLAYED_MUTATION,
    SET_USER_ITEM_RATING_FOR_PLAYABLE_MUTATION, SET_USER_ITEM_RATING_MUTATION,
    USER_ITEM_DATA_EVENT_HISTORY_QUERY, USER_ITEM_DATA_EVENTS_SUBSCRIPTION,
};

#[test]
fn load_display_preferences_query_requests_client_preference_state() {
    assert!(LOAD_DISPLAY_PREFERENCES_QUERY.contains("displayPreferences"));
    assert!(LOAD_DISPLAY_PREFERENCES_QUERY.contains("displayPreferencesId"));
    assert!(LOAD_DISPLAY_PREFERENCES_QUERY.contains("customPrefs"));
}

#[test]
fn save_display_preferences_mutation_returns_merged_preference_state() {
    assert!(SAVE_DISPLAY_PREFERENCES_MUTATION.contains("saveDisplayPreferences"));
    assert!(SAVE_DISPLAY_PREFERENCES_MUTATION.contains("showSidebar"));
    assert!(SAVE_DISPLAY_PREFERENCES_MUTATION.contains("updatedAtMs"));
}

#[test]
fn display_preferences_events_subscription_requests_projectable_state() {
    assert!(DISPLAY_PREFERENCES_EVENTS_SUBSCRIPTION.contains("displayPreferencesEvents"));
    assert!(DISPLAY_PREFERENCES_EVENTS_SUBSCRIPTION.contains("sequence"));
    assert!(DISPLAY_PREFERENCES_EVENTS_SUBSCRIPTION.contains("preferences"));
    assert!(DISPLAY_PREFERENCES_EVENTS_SUBSCRIPTION.contains("sortOrder"));
    assert!(DISPLAY_PREFERENCES_EVENTS_SUBSCRIPTION.contains("customPrefs"));
}

#[test]
fn display_preferences_event_history_query_requests_replayable_event_shape() {
    assert!(DISPLAY_PREFERENCES_EVENT_HISTORY_QUERY.contains("displayPreferencesEventHistory"));
    assert!(DISPLAY_PREFERENCES_EVENT_HISTORY_QUERY.contains("sequence"));
    assert!(DISPLAY_PREFERENCES_EVENT_HISTORY_QUERY.contains("occurredAtMs"));
    assert!(DISPLAY_PREFERENCES_EVENT_HISTORY_QUERY.contains("preferences"));
}

#[test]
fn load_user_item_data_query_requests_user_state_identity() {
    assert!(LOAD_USER_ITEM_DATA_QUERY.contains("userItemData"));
    assert!(LOAD_USER_ITEM_DATA_QUERY.contains("itemKind"));
    assert!(LOAD_USER_ITEM_DATA_QUERY.contains("itemId"));
    assert!(LOAD_USER_ITEM_DATA_QUERY.contains("personalRating"));
}

#[test]
fn load_user_item_data_for_playable_query_uses_playable_ref() {
    assert!(LOAD_USER_ITEM_DATA_FOR_PLAYABLE_QUERY.contains("userItemDataForPlayable"));
    assert!(LOAD_USER_ITEM_DATA_FOR_PLAYABLE_QUERY.contains("playableRef"));
    assert!(LOAD_USER_ITEM_DATA_FOR_PLAYABLE_QUERY.contains("personalRating"));
}

#[test]
fn user_item_data_events_subscription_requests_replayable_event_shape() {
    assert!(USER_ITEM_DATA_EVENTS_SUBSCRIPTION.contains("userItemDataEvents"));
    assert!(USER_ITEM_DATA_EVENTS_SUBSCRIPTION.contains("sequence"));
    assert!(USER_ITEM_DATA_EVENTS_SUBSCRIPTION.contains("itemData"));
}

#[test]
fn user_item_data_event_history_query_requests_replayable_event_shape() {
    assert!(USER_ITEM_DATA_EVENT_HISTORY_QUERY.contains("userItemDataEventHistory"));
    assert!(USER_ITEM_DATA_EVENT_HISTORY_QUERY.contains("occurredAtMs"));
    assert!(USER_ITEM_DATA_EVENT_HISTORY_QUERY.contains("personalRating"));
}

#[test]
fn set_user_item_favorite_mutation_returns_updated_user_state() {
    assert!(SET_USER_ITEM_FAVORITE_MUTATION.contains("setUserItemFavorite"));
    assert!(SET_USER_ITEM_FAVORITE_MUTATION.contains("isFavorite"));
    assert!(SET_USER_ITEM_FAVORITE_MUTATION.contains("personalRating"));
    assert!(SET_USER_ITEM_FAVORITE_MUTATION.contains("updatedAtMs"));
}

#[test]
fn set_user_item_favorite_for_playable_mutation_returns_updated_user_state() {
    assert!(
        SET_USER_ITEM_FAVORITE_FOR_PLAYABLE_MUTATION.contains("setUserItemFavoriteForPlayable")
    );
    assert!(
        SET_USER_ITEM_FAVORITE_FOR_PLAYABLE_MUTATION
            .contains("SetUserItemFavoriteForPlayableInputType")
    );
    assert!(SET_USER_ITEM_FAVORITE_FOR_PLAYABLE_MUTATION.contains("personalRating"));
}

#[test]
fn set_user_item_played_mutation_returns_updated_user_state() {
    assert!(SET_USER_ITEM_PLAYED_MUTATION.contains("setUserItemPlayed"));
    assert!(SET_USER_ITEM_PLAYED_MUTATION.contains("played"));
    assert!(SET_USER_ITEM_PLAYED_MUTATION.contains("personalRating"));
    assert!(SET_USER_ITEM_PLAYED_MUTATION.contains("playCount"));
    assert!(SET_USER_ITEM_PLAYED_MUTATION.contains("lastPlayedAtMs"));
}

#[test]
fn set_user_item_played_for_playable_mutation_returns_updated_user_state() {
    assert!(SET_USER_ITEM_PLAYED_FOR_PLAYABLE_MUTATION.contains("setUserItemPlayedForPlayable"));
    assert!(
        SET_USER_ITEM_PLAYED_FOR_PLAYABLE_MUTATION
            .contains("SetUserItemPlayedForPlayableInputType")
    );
    assert!(SET_USER_ITEM_PLAYED_FOR_PLAYABLE_MUTATION.contains("personalRating"));
    assert!(SET_USER_ITEM_PLAYED_FOR_PLAYABLE_MUTATION.contains("lastPlayedAtMs"));
}

#[test]
fn set_user_item_rating_mutation_returns_updated_user_state() {
    assert!(SET_USER_ITEM_RATING_MUTATION.contains("setUserItemRating"));
    assert!(SET_USER_ITEM_RATING_MUTATION.contains("personalRating"));
    assert!(SET_USER_ITEM_RATING_MUTATION.contains("updatedAtMs"));
}

#[test]
fn set_user_item_rating_for_playable_mutation_returns_updated_user_state() {
    assert!(SET_USER_ITEM_RATING_FOR_PLAYABLE_MUTATION.contains("setUserItemRatingForPlayable"));
    assert!(
        SET_USER_ITEM_RATING_FOR_PLAYABLE_MUTATION
            .contains("SetUserItemRatingForPlayableInputType")
    );
    assert!(SET_USER_ITEM_RATING_FOR_PLAYABLE_MUTATION.contains("personalRating"));
}
