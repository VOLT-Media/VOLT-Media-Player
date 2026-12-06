use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::artwork::projection::PrimaryArtworkSnapshot;
use crate::library::player_projection::{
    PlayerBookmarkSnapshot, PlayerLibrarySnapshot, PlayerNextUpEntrySnapshot,
};
use crate::personalization::projection::UserItemDataSnapshot;
use crate::playback::projection::PlaybackItemKindSnapshot;

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlayableForWatchSnapshot {
    pub playable_ref: String,
    pub item_kind: PlaybackItemKindSnapshot,
    pub item_id: String,
    pub media_id: String,
    pub library: PlayerLibrarySnapshot,
    pub title_ref: String,
    pub title_id: String,
    pub title: String,
    pub title_slug: String,
    pub season_slug: Option<String>,
    pub display_title: String,
    pub subtitle: Option<String>,
    pub summary: Option<String>,
    pub poster_url: Option<String>,
    pub primary_artwork: Option<PrimaryArtworkSnapshot>,
    pub user_data: Option<UserItemDataSnapshot>,
    pub runtime_ms: Option<u64>,
    pub chapters: Vec<PlayerChapterSnapshot>,
    pub next_up_entry: Option<PlayerNextUpEntrySnapshot>,
    pub previous_playable: Option<PlayerAdjacentPlayableSnapshot>,
    pub next_playable: Option<PlayerAdjacentPlayableSnapshot>,
    pub previous_playable_ref: Option<String>,
    pub next_playable_ref: Option<String>,
    pub bookmark: Option<PlayerBookmarkSnapshot>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlayerChapterSnapshot {
    pub title: Option<String>,
    pub start_position_ms: u64,
    pub end_position_ms: Option<u64>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlayerAdjacentPlayableSnapshot {
    pub playable_ref: String,
    pub item_kind: PlaybackItemKindSnapshot,
    pub item_id: String,
}

#[derive(Debug, thiserror::Error)]
pub enum PlayableForWatchDecodeError {
    #[error("GraphQL response did not include {field}")]
    MissingField { field: &'static str },
    #[error("invalid {field} payload: {source}")]
    InvalidPayload {
        field: &'static str,
        #[source]
        source: serde_json::Error,
    },
}

impl PlayableForWatchSnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, PlayableForWatchDecodeError> {
        decode_graphql_field_value(data, "playableForWatch")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, PlayableForWatchDecodeError> {
        decode_graphql_field(data, "playableForWatch")
    }
}

fn decode_graphql_field<T>(
    data: &Value,
    field: &'static str,
) -> Result<T, PlayableForWatchDecodeError>
where
    T: DeserializeOwned,
{
    let payload = decode_graphql_field_value(data, field)?;

    serde_json::from_value(payload.clone())
        .map_err(|source| PlayableForWatchDecodeError::InvalidPayload { field, source })
}

fn decode_graphql_field_value<'a>(
    data: &'a Value,
    field: &'static str,
) -> Result<&'a Value, PlayableForWatchDecodeError> {
    data.get(field)
        .filter(|value| !value.is_null())
        .ok_or(PlayableForWatchDecodeError::MissingField { field })
}
