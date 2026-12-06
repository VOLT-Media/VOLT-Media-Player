use std::collections::BTreeMap;

use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;

use crate::projection::playable::PlayerPlayableSnapshot;

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PlaylistEventKindSnapshot {
    Created,
    Updated,
    ItemsUpdated,
    SharingUpdated,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistItemSnapshot {
    pub id: String,
    pub item_id: String,
    pub position: u32,
    pub added_by_user_id: String,
    pub added_at_ms: u64,
    #[serde(default)]
    pub playable: Option<PlayerPlayableSnapshot>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistShareSnapshot {
    pub user_id: String,
    pub can_edit: bool,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistSnapshot {
    pub id: String,
    pub name: String,
    pub owner_user_id: String,
    pub media_type: Option<String>,
    pub open_access: bool,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
    pub item_ids: Vec<String>,
    pub items: Vec<PlaylistItemSnapshot>,
    pub shares: Vec<PlaylistShareSnapshot>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistEventSnapshot {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub event_kind: PlaylistEventKindSnapshot,
    pub playlist: PlaylistSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedPlaylist {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub playlist: PlaylistSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlaylistQuerySnapshot {
    pub playlist: Option<PlaylistSnapshot>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlaylistsQuerySnapshot {
    pub playlists: Vec<PlaylistSnapshot>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CreatePlaylistSnapshot {
    pub create_playlist: PlaylistSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UpdatePlaylistSnapshot {
    pub update_playlist: PlaylistSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AddPlaylistItemsSnapshot {
    pub add_playlist_items: PlaylistSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MovePlaylistItemSnapshot {
    pub move_playlist_item: PlaylistSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RemovePlaylistItemsSnapshot {
    pub remove_playlist_items: PlaylistSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UpdatePlaylistShareSnapshot {
    pub update_playlist_share: PlaylistSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RemovePlaylistShareSnapshot {
    pub remove_playlist_share: PlaylistSnapshot,
}

#[derive(Debug, thiserror::Error)]
pub enum PlaylistDecodeError {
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
pub enum PlaylistEventHistoryBatchError {
    #[error("GraphQL playlistEventHistory response did not include playlistEventHistory")]
    MissingPlaylistEventHistory,
    #[error("invalid playlist event history payload: {0}")]
    InvalidPayload(#[source] serde_json::Error),
}

#[derive(Debug, Clone)]
pub struct PlaylistEventHistoryBatch {
    playlist_event_history: Value,
    events: Vec<PlaylistEventSnapshot>,
}

#[derive(Debug, Default)]
pub struct PlaylistProjectionState {
    playlists: BTreeMap<String, ProjectedPlaylist>,
    latest_sequence: Option<u64>,
}

impl PlaylistEventHistoryBatch {
    pub fn graphql_value(data: &Value) -> Result<&Value, PlaylistEventHistoryBatchError> {
        data.get("playlistEventHistory")
            .ok_or(PlaylistEventHistoryBatchError::MissingPlaylistEventHistory)
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, PlaylistEventHistoryBatchError> {
        let playlist_event_history = Self::graphql_value(data)?.clone();
        let events =
            serde_json::from_value::<Vec<PlaylistEventSnapshot>>(playlist_event_history.clone())
                .map_err(PlaylistEventHistoryBatchError::InvalidPayload)?;

        Ok(Self {
            playlist_event_history,
            events,
        })
    }

    pub fn into_parts(self) -> (Value, Vec<PlaylistEventSnapshot>) {
        (self.playlist_event_history, self.events)
    }
}

impl PlaylistQuerySnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, PlaylistDecodeError> {
        decode_playlist_graphql_field_value(data, "playlist")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, PlaylistDecodeError> {
        Ok(Self {
            playlist: decode_optional_playlist_graphql_field(data, "playlist")?,
        })
    }
}

impl PlaylistsQuerySnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, PlaylistDecodeError> {
        decode_playlist_graphql_field_value(data, "playlists")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, PlaylistDecodeError> {
        Ok(Self {
            playlists: decode_playlist_graphql_field(data, "playlists")?,
        })
    }
}

impl CreatePlaylistSnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, PlaylistDecodeError> {
        decode_playlist_graphql_field_value(data, "createPlaylist")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, PlaylistDecodeError> {
        Ok(Self {
            create_playlist: decode_playlist_graphql_field(data, "createPlaylist")?,
        })
    }
}

impl UpdatePlaylistSnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, PlaylistDecodeError> {
        decode_playlist_graphql_field_value(data, "updatePlaylist")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, PlaylistDecodeError> {
        Ok(Self {
            update_playlist: decode_playlist_graphql_field(data, "updatePlaylist")?,
        })
    }
}

impl AddPlaylistItemsSnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, PlaylistDecodeError> {
        decode_playlist_graphql_field_value(data, "addPlaylistItems")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, PlaylistDecodeError> {
        Ok(Self {
            add_playlist_items: decode_playlist_graphql_field(data, "addPlaylistItems")?,
        })
    }
}

impl MovePlaylistItemSnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, PlaylistDecodeError> {
        decode_playlist_graphql_field_value(data, "movePlaylistItem")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, PlaylistDecodeError> {
        Ok(Self {
            move_playlist_item: decode_playlist_graphql_field(data, "movePlaylistItem")?,
        })
    }
}

impl RemovePlaylistItemsSnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, PlaylistDecodeError> {
        decode_playlist_graphql_field_value(data, "removePlaylistItems")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, PlaylistDecodeError> {
        Ok(Self {
            remove_playlist_items: decode_playlist_graphql_field(data, "removePlaylistItems")?,
        })
    }
}

impl UpdatePlaylistShareSnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, PlaylistDecodeError> {
        decode_playlist_graphql_field_value(data, "updatePlaylistShare")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, PlaylistDecodeError> {
        Ok(Self {
            update_playlist_share: decode_playlist_graphql_field(data, "updatePlaylistShare")?,
        })
    }
}

impl RemovePlaylistShareSnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, PlaylistDecodeError> {
        decode_playlist_graphql_field_value(data, "removePlaylistShare")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, PlaylistDecodeError> {
        Ok(Self {
            remove_playlist_share: decode_playlist_graphql_field(data, "removePlaylistShare")?,
        })
    }
}

impl PlaylistProjectionState {
    pub fn replace_playlists<I>(&mut self, playlists: I)
    where
        I: IntoIterator<Item = PlaylistSnapshot>,
    {
        self.playlists = playlists
            .into_iter()
            .map(|playlist| {
                (
                    playlist.id.clone(),
                    ProjectedPlaylist {
                        sequence: 0,
                        occurred_at_ms: playlist.updated_at_ms,
                        playlist,
                    },
                )
            })
            .collect();
    }

    pub fn replace_playlist(&mut self, playlist: PlaylistSnapshot) {
        self.playlists.insert(
            playlist.id.clone(),
            ProjectedPlaylist {
                sequence: 0,
                occurred_at_ms: playlist.updated_at_ms,
                playlist,
            },
        );
    }

    pub fn apply_event(&mut self, event: PlaylistEventSnapshot) -> bool {
        self.latest_sequence = Some(
            self.latest_sequence
                .map_or(event.sequence, |latest| latest.max(event.sequence)),
        );

        if self
            .playlists
            .get(&event.playlist.id)
            .is_some_and(|existing| existing.sequence > event.sequence)
        {
            return false;
        }

        self.playlists.insert(
            event.playlist.id.clone(),
            ProjectedPlaylist {
                sequence: event.sequence,
                occurred_at_ms: event.occurred_at_ms,
                playlist: event.playlist,
            },
        );
        true
    }

    pub fn apply_events<I>(&mut self, events: I) -> usize
    where
        I: IntoIterator<Item = PlaylistEventSnapshot>,
    {
        let mut applied_count = 0;
        for event in events {
            if self.apply_event(event) {
                applied_count += 1;
            }
        }
        applied_count
    }

    pub fn get(&self, playlist_id: &str) -> Option<&ProjectedPlaylist> {
        self.playlists.get(playlist_id)
    }

    pub fn playlists(&self) -> impl Iterator<Item = &ProjectedPlaylist> {
        self.playlists.values()
    }

    pub fn len(&self) -> usize {
        self.playlists.len()
    }

    pub fn is_empty(&self) -> bool {
        self.playlists.is_empty()
    }

    pub fn latest_sequence(&self) -> Option<u64> {
        self.latest_sequence
    }
}

fn decode_playlist_graphql_field<T>(
    data: &Value,
    field: &'static str,
) -> Result<T, PlaylistDecodeError>
where
    T: DeserializeOwned,
{
    let payload = decode_playlist_graphql_field_value(data, field)?;

    serde_json::from_value(payload.clone())
        .map_err(|source| PlaylistDecodeError::InvalidPayload { field, source })
}

fn decode_optional_playlist_graphql_field<T>(
    data: &Value,
    field: &'static str,
) -> Result<Option<T>, PlaylistDecodeError>
where
    T: DeserializeOwned,
{
    let payload = decode_playlist_graphql_field_value(data, field)?;

    if payload.is_null() {
        return Ok(None);
    }

    serde_json::from_value(payload.clone())
        .map(Some)
        .map_err(|source| PlaylistDecodeError::InvalidPayload { field, source })
}

fn decode_playlist_graphql_field_value<'a>(
    data: &'a Value,
    field: &'static str,
) -> Result<&'a Value, PlaylistDecodeError> {
    data.get(field)
        .ok_or(PlaylistDecodeError::MissingField { field })
}
