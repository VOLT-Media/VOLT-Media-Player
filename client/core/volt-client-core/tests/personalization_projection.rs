use volt_client_core::personalization::projection::{
    DisplayPreferenceEntrySnapshot, DisplayPreferencesEventHistoryBatch,
    DisplayPreferencesEventSnapshot, DisplayPreferencesProjectionState, DisplayPreferencesSnapshot,
    UserItemDataEventHistoryBatch, UserItemDataEventSnapshot, UserItemDataProjectionState,
    UserItemDataSnapshot,
};

fn item_data(item_ref: &str, is_favorite: bool, played: bool) -> UserItemDataSnapshot {
    UserItemDataSnapshot {
        item_ref: item_ref.to_string(),
        item_kind: "MOVIE".to_string(),
        item_id: item_ref.trim_start_matches("movie:").to_string(),
        is_favorite,
        personal_rating: None,
        played,
        play_count: u32::from(played),
        last_played_at_ms: played.then_some(12_000),
        updated_at_ms: 1_000,
    }
}

fn user_item_data_graphql_data(field: &str) -> serde_json::Value {
    let mut root = serde_json::Map::new();
    root.insert(
        field.to_string(),
        serde_json::json!({
            "itemRef": "movie:arrival",
            "itemKind": "MOVIE",
            "itemId": "arrival",
            "isFavorite": true,
            "personalRating": 4.5,
            "played": false,
            "playCount": 2,
            "lastPlayedAtMs": 12000,
            "updatedAtMs": 34000
        }),
    );
    serde_json::Value::Object(root)
}

fn event(
    sequence: u64,
    item_ref: &str,
    is_favorite: bool,
    played: bool,
) -> UserItemDataEventSnapshot {
    UserItemDataEventSnapshot {
        sequence,
        occurred_at_ms: sequence * 100,
        item_data: item_data(item_ref, is_favorite, played),
    }
}

fn display_preferences(
    display_preferences_id: &str,
    client: &str,
    sort_order: &str,
    show_sidebar: bool,
) -> DisplayPreferencesSnapshot {
    DisplayPreferencesSnapshot {
        display_preferences_id: display_preferences_id.to_string(),
        client: client.to_string(),
        view_type: Some("Poster".to_string()),
        sort_by: "SortName".to_string(),
        index_by: None,
        remember_indexing: false,
        primary_image_height: 260,
        primary_image_width: 180,
        custom_prefs: vec![DisplayPreferenceEntrySnapshot {
            key: "density".to_string(),
            value: "compact".to_string(),
        }],
        scroll_direction: "Vertical".to_string(),
        show_backdrop: true,
        remember_sorting: true,
        sort_order: sort_order.to_string(),
        show_sidebar,
        updated_at_ms: 2_000,
    }
}

fn display_preferences_graphql_data(field: &str) -> serde_json::Value {
    let mut root = serde_json::Map::new();
    root.insert(
        field.to_string(),
        serde_json::json!({
            "displayPreferencesId": "home",
            "client": "volt-web",
            "viewType": "Poster",
            "sortBy": "SortName",
            "indexBy": null,
            "rememberIndexing": false,
            "primaryImageHeight": 260,
            "primaryImageWidth": 180,
            "customPrefs": [{
                "key": "density",
                "value": "compact"
            }],
            "scrollDirection": "Vertical",
            "showBackdrop": true,
            "rememberSorting": true,
            "sortOrder": "Ascending",
            "showSidebar": true,
            "updatedAtMs": 2000
        }),
    );
    serde_json::Value::Object(root)
}

fn display_preferences_event(
    sequence: u64,
    display_preferences_id: &str,
    client: &str,
    sort_order: &str,
    show_sidebar: bool,
) -> DisplayPreferencesEventSnapshot {
    DisplayPreferencesEventSnapshot {
        sequence,
        occurred_at_ms: sequence * 100,
        preferences: display_preferences(display_preferences_id, client, sort_order, show_sidebar),
    }
}

#[test]
fn display_preferences_snapshot_decodes_query_root() {
    let data = display_preferences_graphql_data("displayPreferences");

    let preferences = DisplayPreferencesSnapshot::from_display_preferences_graphql_data(&data)
        .expect("display preferences");
    let root = DisplayPreferencesSnapshot::display_preferences_graphql_value(&data)
        .expect("display preferences root");

    assert_eq!(preferences.client, "volt-web");
    assert_eq!(
        root.pointer("/customPrefs/0/value")
            .and_then(serde_json::Value::as_str),
        Some("compact")
    );
}

#[test]
fn display_preferences_snapshot_decodes_save_mutation_root() {
    let data = display_preferences_graphql_data("saveDisplayPreferences");

    let preferences =
        DisplayPreferencesSnapshot::from_save_graphql_data(&data).expect("saved preferences");
    let root =
        DisplayPreferencesSnapshot::save_graphql_value(&data).expect("saved preferences root");

    assert_eq!(preferences.sort_order, "Ascending");
    assert_eq!(
        root.pointer("/showSidebar")
            .and_then(serde_json::Value::as_bool),
        Some(true)
    );
}

#[test]
fn display_preferences_snapshot_rejects_missing_query_root() {
    let error =
        DisplayPreferencesSnapshot::from_display_preferences_graphql_data(&serde_json::json!({}))
            .expect_err("missing display preferences field should fail");

    assert_eq!(
        error.to_string(),
        "GraphQL response did not include displayPreferences"
    );
}

#[test]
fn user_item_data_snapshot_decodes_item_query_root() {
    let data = user_item_data_graphql_data("userItemData");

    let item_data =
        UserItemDataSnapshot::from_user_item_data_graphql_data(&data).expect("user item data");
    let root =
        UserItemDataSnapshot::user_item_data_graphql_value(&data).expect("user item data root");

    assert_eq!(item_data.item_ref, "movie:arrival");
    assert_eq!(
        root.pointer("/playCount")
            .and_then(serde_json::Value::as_u64),
        Some(2)
    );
}

#[test]
fn user_item_data_snapshot_decodes_playable_query_root() {
    let data = user_item_data_graphql_data("userItemDataForPlayable");

    let item_data = UserItemDataSnapshot::from_user_item_data_for_playable_graphql_data(&data)
        .expect("user item data for playable");

    assert_eq!(item_data.item_id, "arrival");
}

#[test]
fn user_item_data_snapshot_decodes_favorite_mutation_roots() {
    let data = user_item_data_graphql_data("setUserItemFavorite");

    let item_data =
        UserItemDataSnapshot::from_set_favorite_graphql_data(&data).expect("favorite item data");
    let root =
        UserItemDataSnapshot::set_favorite_graphql_value(&data).expect("favorite item data root");

    assert!(item_data.is_favorite);
    assert_eq!(
        root.pointer("/itemKind")
            .and_then(serde_json::Value::as_str),
        Some("MOVIE")
    );
}

#[test]
fn user_item_data_snapshot_decodes_favorite_for_playable_mutation_root() {
    let data = user_item_data_graphql_data("setUserItemFavoriteForPlayable");

    let item_data = UserItemDataSnapshot::from_set_favorite_for_playable_graphql_data(&data)
        .expect("favorite for playable item data");

    assert!(item_data.is_favorite);
}

#[test]
fn user_item_data_snapshot_decodes_played_mutation_roots() {
    let data = user_item_data_graphql_data("setUserItemPlayed");

    let item_data =
        UserItemDataSnapshot::from_set_played_graphql_data(&data).expect("played item data");
    let root =
        UserItemDataSnapshot::set_played_graphql_value(&data).expect("played item data root");

    assert!(!item_data.played);
    assert_eq!(
        root.pointer("/updatedAtMs")
            .and_then(serde_json::Value::as_u64),
        Some(34_000)
    );
}

#[test]
fn user_item_data_snapshot_decodes_rating_mutation_roots() {
    let data = user_item_data_graphql_data("setUserItemRating");

    let item_data =
        UserItemDataSnapshot::from_set_rating_graphql_data(&data).expect("rating item data");
    let root =
        UserItemDataSnapshot::set_rating_graphql_value(&data).expect("rating item data root");

    assert_eq!(item_data.personal_rating, Some(4.5));
    assert_eq!(
        root.pointer("/personalRating")
            .and_then(serde_json::Value::as_f64),
        Some(4.5)
    );
}

#[test]
fn user_item_data_snapshot_decodes_rating_for_playable_mutation_root() {
    let data = user_item_data_graphql_data("setUserItemRatingForPlayable");

    let item_data = UserItemDataSnapshot::from_set_rating_for_playable_graphql_data(&data)
        .expect("rating for playable item data");

    assert_eq!(item_data.personal_rating, Some(4.5));
}

#[test]
fn user_item_data_snapshot_decodes_played_for_playable_mutation_root() {
    let data = user_item_data_graphql_data("setUserItemPlayedForPlayable");

    let item_data = UserItemDataSnapshot::from_set_played_for_playable_graphql_data(&data)
        .expect("played for playable item data");

    assert_eq!(item_data.play_count, 2);
}

#[test]
fn user_item_data_snapshot_rejects_missing_query_root() {
    let error = UserItemDataSnapshot::from_user_item_data_graphql_data(&serde_json::json!({}))
        .expect_err("missing user item data field should fail");

    assert_eq!(
        error.to_string(),
        "GraphQL response did not include userItemData"
    );
}

#[test]
fn user_item_data_projection_applies_events_by_item_ref() {
    let mut projection = UserItemDataProjectionState::default();

    assert!(projection.apply_event(event(1, "movie:arrival", true, false)));

    let projected = projection
        .get("movie:arrival")
        .expect("projected user item data");
    assert_eq!(projected.sequence, 1);
    assert!(projected.item_data.is_favorite);
    assert!(!projected.item_data.played);
    assert_eq!(projection.latest_sequence(), Some(1));
}

#[test]
fn user_item_data_projection_ignores_stale_events_for_existing_items() {
    let mut projection = UserItemDataProjectionState::default();

    assert!(projection.apply_event(event(3, "movie:arrival", true, true)));
    assert!(!projection.apply_event(event(2, "movie:arrival", false, false)));

    let projected = projection
        .get("movie:arrival")
        .expect("projected user item data");
    assert_eq!(projected.sequence, 3);
    assert!(projected.item_data.is_favorite);
    assert!(projected.item_data.played);
    assert_eq!(projection.latest_sequence(), Some(3));
}

#[test]
fn user_item_data_projection_can_bootstrap_from_current_item_state() {
    let mut projection = UserItemDataProjectionState::default();

    projection.replace_item(item_data("movie:arrival", false, false));
    assert!(projection.apply_event(event(1, "movie:arrival", true, false)));

    let projected = projection
        .get("movie:arrival")
        .expect("projected user item data");
    assert_eq!(projected.sequence, 1);
    assert!(projected.item_data.is_favorite);
}

#[test]
fn user_item_data_event_history_batch_decodes_graphql_history() {
    let data = serde_json::json!({
        "userItemDataEventHistory": [{
            "sequence": 7,
            "occurredAtMs": 700,
            "itemData": {
                "itemRef": "movie:arrival",
                "itemKind": "MOVIE",
                "itemId": "arrival",
                "isFavorite": true,
                "personalRating": null,
                "played": false,
                "playCount": 0,
                "lastPlayedAtMs": null,
                "updatedAtMs": 700
            }
        }]
    });

    let (_, events) = UserItemDataEventHistoryBatch::from_graphql_data(&data)
        .expect("history should decode")
        .into_parts();

    assert_eq!(events[0].sequence, 7);
    assert_eq!(events[0].item_data.item_ref, "movie:arrival");
}

#[test]
fn user_item_data_event_history_batch_rejects_missing_field() {
    let error = UserItemDataEventHistoryBatch::from_graphql_data(&serde_json::json!({}))
        .expect_err("missing history field should fail");

    assert_eq!(
        error.to_string(),
        "GraphQL userItemDataEventHistory response did not include userItemDataEventHistory"
    );
}

#[test]
fn display_preferences_projection_applies_events_by_preferences_and_client() {
    let mut projection = DisplayPreferencesProjectionState::default();

    assert!(projection.apply_event(display_preferences_event(
        1,
        "home",
        "volt-web",
        "Ascending",
        true
    )));
    assert!(projection.apply_event(display_preferences_event(
        2,
        "home",
        "volt-tv",
        "Descending",
        false
    )));

    let web_preferences = projection
        .get("home", "volt-web")
        .expect("projected web preferences");
    let tv_preferences = projection
        .get("home", "volt-tv")
        .expect("projected tv preferences");
    assert_eq!(web_preferences.preferences.sort_order, "Ascending");
    assert_eq!(tv_preferences.preferences.sort_order, "Descending");
    assert_eq!(projection.len(), 2);
    assert_eq!(projection.latest_sequence(), Some(2));
}

#[test]
fn display_preferences_projection_ignores_stale_events_for_existing_client_preferences() {
    let mut projection = DisplayPreferencesProjectionState::default();

    assert!(projection.apply_event(display_preferences_event(
        4,
        "home",
        "volt-web",
        "Descending",
        false
    )));
    assert!(!projection.apply_event(display_preferences_event(
        3,
        "home",
        "volt-web",
        "Ascending",
        true
    )));

    let projected = projection
        .get("home", "volt-web")
        .expect("projected display preferences");
    assert_eq!(projected.sequence, 4);
    assert_eq!(projected.preferences.sort_order, "Descending");
    assert!(!projected.preferences.show_sidebar);
    assert_eq!(projection.latest_sequence(), Some(4));
}

#[test]
fn display_preferences_projection_can_bootstrap_from_current_preferences() {
    let mut projection = DisplayPreferencesProjectionState::default();

    projection.replace_preferences(display_preferences("home", "volt-web", "Ascending", true));
    assert!(projection.apply_event(display_preferences_event(
        1,
        "home",
        "volt-web",
        "Descending",
        true
    )));

    let projected = projection
        .get("home", "volt-web")
        .expect("projected display preferences");
    assert_eq!(projected.sequence, 1);
    assert_eq!(projected.preferences.sort_order, "Descending");
}

#[test]
fn display_preferences_event_history_batch_decodes_graphql_history() {
    let data = serde_json::json!({
        "displayPreferencesEventHistory": [{
            "sequence": 5,
            "occurredAtMs": 500,
            "preferences": {
                "displayPreferencesId": "home",
                "client": "volt-web",
                "viewType": "Poster",
                "sortBy": "SortName",
                "indexBy": null,
                "rememberIndexing": false,
                "primaryImageHeight": 260,
                "primaryImageWidth": 180,
                "customPrefs": [{
                    "key": "density",
                    "value": "compact"
                }],
                "scrollDirection": "Vertical",
                "showBackdrop": true,
                "rememberSorting": true,
                "sortOrder": "Descending",
                "showSidebar": false,
                "updatedAtMs": 500
            }
        }]
    });

    let (_, events) = DisplayPreferencesEventHistoryBatch::from_graphql_data(&data)
        .expect("history should decode")
        .into_parts();

    assert_eq!(events[0].sequence, 5);
    assert_eq!(events[0].preferences.client, "volt-web");
    assert_eq!(events[0].preferences.custom_prefs[0].key, "density");
}

#[test]
fn display_preferences_event_history_batch_rejects_missing_field() {
    let error = DisplayPreferencesEventHistoryBatch::from_graphql_data(&serde_json::json!({}))
        .expect_err("missing history field should fail");

    assert_eq!(
        error.to_string(),
        "GraphQL displayPreferencesEventHistory response did not include displayPreferencesEventHistory"
    );
}
