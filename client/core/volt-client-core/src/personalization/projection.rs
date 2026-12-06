use std::collections::BTreeMap;

use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UserItemDataSnapshot {
    pub item_ref: String,
    pub item_kind: String,
    pub item_id: String,
    pub is_favorite: bool,
    pub personal_rating: Option<f64>,
    pub played: bool,
    pub play_count: u32,
    pub last_played_at_ms: Option<u64>,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UserItemDataEventSnapshot {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub item_data: UserItemDataSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedUserItemData {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub item_data: UserItemDataSnapshot,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DisplayPreferenceEntrySnapshot {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DisplayPreferencesSnapshot {
    pub display_preferences_id: String,
    pub client: String,
    pub view_type: Option<String>,
    pub sort_by: String,
    pub index_by: Option<String>,
    pub remember_indexing: bool,
    pub primary_image_height: u32,
    pub primary_image_width: u32,
    pub custom_prefs: Vec<DisplayPreferenceEntrySnapshot>,
    pub scroll_direction: String,
    pub show_backdrop: bool,
    pub remember_sorting: bool,
    pub sort_order: String,
    pub show_sidebar: bool,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DisplayPreferencesEventSnapshot {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub preferences: DisplayPreferencesSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedDisplayPreferences {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub preferences: DisplayPreferencesSnapshot,
}

#[derive(Debug, thiserror::Error)]
pub enum UserItemDataDecodeError {
    #[error("GraphQL response did not include {field}")]
    MissingField { field: &'static str },
    #[error("invalid {field} payload: {source}")]
    InvalidPayload {
        field: &'static str,
        #[source]
        source: serde_json::Error,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum UserItemDataEventHistoryBatchError {
    #[error("GraphQL userItemDataEventHistory response did not include userItemDataEventHistory")]
    MissingUserItemDataEventHistory,
    #[error("invalid user item data event history payload: {0}")]
    InvalidPayload(#[source] serde_json::Error),
}

#[derive(Debug, thiserror::Error)]
pub enum DisplayPreferencesDecodeError {
    #[error("GraphQL response did not include {field}")]
    MissingField { field: &'static str },
    #[error("invalid {field} payload: {source}")]
    InvalidPayload {
        field: &'static str,
        #[source]
        source: serde_json::Error,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum DisplayPreferencesEventHistoryBatchError {
    #[error(
        "GraphQL displayPreferencesEventHistory response did not include displayPreferencesEventHistory"
    )]
    MissingDisplayPreferencesEventHistory,
    #[error("invalid display preferences event history payload: {0}")]
    InvalidPayload(#[source] serde_json::Error),
}

#[derive(Debug, Clone)]
pub struct UserItemDataEventHistoryBatch {
    user_item_data_event_history: Value,
    events: Vec<UserItemDataEventSnapshot>,
}

#[derive(Debug, Clone)]
pub struct DisplayPreferencesEventHistoryBatch {
    display_preferences_event_history: Value,
    events: Vec<DisplayPreferencesEventSnapshot>,
}

#[derive(Debug, Default)]
pub struct UserItemDataProjectionState {
    items: BTreeMap<String, ProjectedUserItemData>,
    latest_sequence: Option<u64>,
}

#[derive(Debug, Default)]
pub struct DisplayPreferencesProjectionState {
    preferences: BTreeMap<String, BTreeMap<String, ProjectedDisplayPreferences>>,
    latest_sequence: Option<u64>,
}

impl UserItemDataSnapshot {
    pub fn user_item_data_graphql_value(data: &Value) -> Result<&Value, UserItemDataDecodeError> {
        decode_user_item_data_graphql_field_value(data, "userItemData")
    }

    pub fn user_item_data_for_playable_graphql_value(
        data: &Value,
    ) -> Result<&Value, UserItemDataDecodeError> {
        decode_user_item_data_graphql_field_value(data, "userItemDataForPlayable")
    }

    pub fn set_favorite_graphql_value(data: &Value) -> Result<&Value, UserItemDataDecodeError> {
        decode_user_item_data_graphql_field_value(data, "setUserItemFavorite")
    }

    pub fn set_favorite_for_playable_graphql_value(
        data: &Value,
    ) -> Result<&Value, UserItemDataDecodeError> {
        decode_user_item_data_graphql_field_value(data, "setUserItemFavoriteForPlayable")
    }

    pub fn set_played_graphql_value(data: &Value) -> Result<&Value, UserItemDataDecodeError> {
        decode_user_item_data_graphql_field_value(data, "setUserItemPlayed")
    }

    pub fn set_rating_graphql_value(data: &Value) -> Result<&Value, UserItemDataDecodeError> {
        decode_user_item_data_graphql_field_value(data, "setUserItemRating")
    }

    pub fn set_rating_for_playable_graphql_value(
        data: &Value,
    ) -> Result<&Value, UserItemDataDecodeError> {
        decode_user_item_data_graphql_field_value(data, "setUserItemRatingForPlayable")
    }

    pub fn set_played_for_playable_graphql_value(
        data: &Value,
    ) -> Result<&Value, UserItemDataDecodeError> {
        decode_user_item_data_graphql_field_value(data, "setUserItemPlayedForPlayable")
    }

    pub fn from_user_item_data_graphql_data(data: &Value) -> Result<Self, UserItemDataDecodeError> {
        decode_user_item_data_graphql_field(data, "userItemData")
    }

    pub fn from_user_item_data_for_playable_graphql_data(
        data: &Value,
    ) -> Result<Self, UserItemDataDecodeError> {
        decode_user_item_data_graphql_field(data, "userItemDataForPlayable")
    }

    pub fn from_set_favorite_graphql_data(data: &Value) -> Result<Self, UserItemDataDecodeError> {
        decode_user_item_data_graphql_field(data, "setUserItemFavorite")
    }

    pub fn from_set_favorite_for_playable_graphql_data(
        data: &Value,
    ) -> Result<Self, UserItemDataDecodeError> {
        decode_user_item_data_graphql_field(data, "setUserItemFavoriteForPlayable")
    }

    pub fn from_set_played_graphql_data(data: &Value) -> Result<Self, UserItemDataDecodeError> {
        decode_user_item_data_graphql_field(data, "setUserItemPlayed")
    }

    pub fn from_set_rating_graphql_data(data: &Value) -> Result<Self, UserItemDataDecodeError> {
        decode_user_item_data_graphql_field(data, "setUserItemRating")
    }

    pub fn from_set_rating_for_playable_graphql_data(
        data: &Value,
    ) -> Result<Self, UserItemDataDecodeError> {
        decode_user_item_data_graphql_field(data, "setUserItemRatingForPlayable")
    }

    pub fn from_set_played_for_playable_graphql_data(
        data: &Value,
    ) -> Result<Self, UserItemDataDecodeError> {
        decode_user_item_data_graphql_field(data, "setUserItemPlayedForPlayable")
    }
}

impl UserItemDataEventHistoryBatch {
    pub fn from_graphql_data(data: &Value) -> Result<Self, UserItemDataEventHistoryBatchError> {
        let user_item_data_event_history = data
            .get("userItemDataEventHistory")
            .cloned()
            .ok_or(UserItemDataEventHistoryBatchError::MissingUserItemDataEventHistory)?;
        let events = serde_json::from_value::<Vec<UserItemDataEventSnapshot>>(
            user_item_data_event_history.clone(),
        )
        .map_err(UserItemDataEventHistoryBatchError::InvalidPayload)?;

        Ok(Self {
            user_item_data_event_history,
            events,
        })
    }

    pub fn into_parts(self) -> (Value, Vec<UserItemDataEventSnapshot>) {
        (self.user_item_data_event_history, self.events)
    }
}

impl DisplayPreferencesSnapshot {
    pub fn display_preferences_graphql_value(
        data: &Value,
    ) -> Result<&Value, DisplayPreferencesDecodeError> {
        decode_display_preferences_graphql_field_value(data, "displayPreferences")
    }

    pub fn save_graphql_value(data: &Value) -> Result<&Value, DisplayPreferencesDecodeError> {
        decode_display_preferences_graphql_field_value(data, "saveDisplayPreferences")
    }

    pub fn from_display_preferences_graphql_data(
        data: &Value,
    ) -> Result<Self, DisplayPreferencesDecodeError> {
        decode_display_preferences_graphql_field(data, "displayPreferences")
    }

    pub fn from_save_graphql_data(data: &Value) -> Result<Self, DisplayPreferencesDecodeError> {
        decode_display_preferences_graphql_field(data, "saveDisplayPreferences")
    }
}

impl DisplayPreferencesEventHistoryBatch {
    pub fn from_graphql_data(
        data: &Value,
    ) -> Result<Self, DisplayPreferencesEventHistoryBatchError> {
        let display_preferences_event_history =
            data.get("displayPreferencesEventHistory").cloned().ok_or(
                DisplayPreferencesEventHistoryBatchError::MissingDisplayPreferencesEventHistory,
            )?;
        let events = serde_json::from_value::<Vec<DisplayPreferencesEventSnapshot>>(
            display_preferences_event_history.clone(),
        )
        .map_err(DisplayPreferencesEventHistoryBatchError::InvalidPayload)?;

        Ok(Self {
            display_preferences_event_history,
            events,
        })
    }

    pub fn into_parts(self) -> (Value, Vec<DisplayPreferencesEventSnapshot>) {
        (self.display_preferences_event_history, self.events)
    }
}

fn decode_user_item_data_graphql_field<T>(
    data: &Value,
    field: &'static str,
) -> Result<T, UserItemDataDecodeError>
where
    T: DeserializeOwned,
{
    let payload = decode_user_item_data_graphql_field_value(data, field)?;

    serde_json::from_value(payload.clone())
        .map_err(|source| UserItemDataDecodeError::InvalidPayload { field, source })
}

fn decode_user_item_data_graphql_field_value<'a>(
    data: &'a Value,
    field: &'static str,
) -> Result<&'a Value, UserItemDataDecodeError> {
    data.get(field)
        .filter(|value| !value.is_null())
        .ok_or(UserItemDataDecodeError::MissingField { field })
}

fn decode_display_preferences_graphql_field<T>(
    data: &Value,
    field: &'static str,
) -> Result<T, DisplayPreferencesDecodeError>
where
    T: DeserializeOwned,
{
    let payload = decode_display_preferences_graphql_field_value(data, field)?;

    serde_json::from_value(payload.clone())
        .map_err(|source| DisplayPreferencesDecodeError::InvalidPayload { field, source })
}

fn decode_display_preferences_graphql_field_value<'a>(
    data: &'a Value,
    field: &'static str,
) -> Result<&'a Value, DisplayPreferencesDecodeError> {
    data.get(field)
        .filter(|value| !value.is_null())
        .ok_or(DisplayPreferencesDecodeError::MissingField { field })
}

impl UserItemDataProjectionState {
    pub fn replace_item(&mut self, item_data: UserItemDataSnapshot) {
        self.items.insert(
            item_data.item_ref.clone(),
            ProjectedUserItemData {
                sequence: 0,
                occurred_at_ms: item_data.updated_at_ms,
                item_data,
            },
        );
    }

    pub fn apply_event(&mut self, event: UserItemDataEventSnapshot) -> bool {
        self.latest_sequence = Some(
            self.latest_sequence
                .map_or(event.sequence, |latest| latest.max(event.sequence)),
        );
        let item_ref = event.item_data.item_ref.clone();
        if self
            .items
            .get(&item_ref)
            .is_some_and(|existing| existing.sequence > event.sequence)
        {
            return false;
        }
        self.items.insert(
            item_ref,
            ProjectedUserItemData {
                sequence: event.sequence,
                occurred_at_ms: event.occurred_at_ms,
                item_data: event.item_data,
            },
        );
        true
    }

    pub fn apply_events<I>(&mut self, events: I) -> usize
    where
        I: IntoIterator<Item = UserItemDataEventSnapshot>,
    {
        let mut applied_count = 0;
        for event in events {
            if self.apply_event(event) {
                applied_count += 1;
            }
        }
        applied_count
    }

    pub fn get(&self, item_ref: &str) -> Option<&ProjectedUserItemData> {
        self.items.get(item_ref)
    }

    pub fn items(&self) -> impl Iterator<Item = &ProjectedUserItemData> {
        self.items.values()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn latest_sequence(&self) -> Option<u64> {
        self.latest_sequence
    }
}

impl DisplayPreferencesProjectionState {
    pub fn replace_preferences(&mut self, preferences: DisplayPreferencesSnapshot) {
        let display_preferences_id = preferences.display_preferences_id.clone();
        let client = preferences.client.clone();
        self.preferences
            .entry(display_preferences_id)
            .or_default()
            .insert(
                client,
                ProjectedDisplayPreferences {
                    sequence: 0,
                    occurred_at_ms: preferences.updated_at_ms,
                    preferences,
                },
            );
    }

    pub fn apply_event(&mut self, event: DisplayPreferencesEventSnapshot) -> bool {
        self.latest_sequence = Some(
            self.latest_sequence
                .map_or(event.sequence, |latest| latest.max(event.sequence)),
        );
        let display_preferences_id = event.preferences.display_preferences_id.clone();
        let client = event.preferences.client.clone();
        if self
            .preferences
            .get(&display_preferences_id)
            .and_then(|by_client| by_client.get(&client))
            .is_some_and(|existing| existing.sequence > event.sequence)
        {
            return false;
        }
        self.preferences
            .entry(display_preferences_id)
            .or_default()
            .insert(
                client,
                ProjectedDisplayPreferences {
                    sequence: event.sequence,
                    occurred_at_ms: event.occurred_at_ms,
                    preferences: event.preferences,
                },
            );
        true
    }

    pub fn apply_events<I>(&mut self, events: I) -> usize
    where
        I: IntoIterator<Item = DisplayPreferencesEventSnapshot>,
    {
        let mut applied_count = 0;
        for event in events {
            if self.apply_event(event) {
                applied_count += 1;
            }
        }
        applied_count
    }

    pub fn get(
        &self,
        display_preferences_id: &str,
        client: &str,
    ) -> Option<&ProjectedDisplayPreferences> {
        self.preferences
            .get(display_preferences_id)
            .and_then(|by_client| by_client.get(client))
    }

    pub fn preferences(&self) -> impl Iterator<Item = &ProjectedDisplayPreferences> {
        self.preferences
            .values()
            .flat_map(|by_client| by_client.values())
    }

    pub fn len(&self) -> usize {
        self.preferences.values().map(BTreeMap::len).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.preferences.is_empty()
    }

    pub fn latest_sequence(&self) -> Option<u64> {
        self.latest_sequence
    }
}
