use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::artwork::projection::PrimaryArtworkSnapshot;
use crate::personalization::projection::UserItemDataSnapshot;
use crate::playback::projection::PlaybackItemKindSnapshot;

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PlayerLibraryKindSnapshot {
    Movies,
    Series,
    Mixed,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PlayerTitleKindSnapshot {
    Movie,
    Series,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlayerLibrarySnapshot {
    pub id: String,
    pub name: String,
    pub slug: String,
    pub kind: PlayerLibraryKindSnapshot,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlayerBookmarkSnapshot {
    pub item_kind: PlaybackItemKindSnapshot,
    pub item_id: String,
    pub playable_ref: Option<String>,
    pub position_ms: u64,
    pub runtime_ms: Option<u64>,
    pub updated_at_ms: u64,
    pub resumable: bool,
    pub primary_artwork: Option<PrimaryArtworkSnapshot>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlayerContinueWatchingEntrySnapshot {
    pub playable_ref: String,
    pub item_kind: PlaybackItemKindSnapshot,
    pub item_id: String,
    pub library_id: String,
    pub library_slug: String,
    pub title_slug: String,
    pub season_slug: Option<String>,
    pub title: String,
    pub playable_title: String,
    pub subtitle: Option<String>,
    pub poster_url: Option<String>,
    pub primary_artwork: Option<PrimaryArtworkSnapshot>,
    pub user_data: Option<UserItemDataSnapshot>,
    pub position_ms: u64,
    pub runtime_ms: Option<u64>,
    pub updated_at_ms: u64,
    pub resumable: bool,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlayerNextUpEntrySnapshot {
    pub playable_ref: String,
    pub item_kind: PlaybackItemKindSnapshot,
    pub item_id: String,
    pub library_id: String,
    pub library_slug: String,
    pub title_slug: String,
    pub season_slug: Option<String>,
    pub title: String,
    pub playable_title: String,
    pub subtitle: Option<String>,
    pub poster_url: Option<String>,
    pub primary_artwork: Option<PrimaryArtworkSnapshot>,
    pub user_data: Option<UserItemDataSnapshot>,
    pub runtime_ms: Option<u64>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlayerTitleCardSnapshot {
    pub title_ref: String,
    pub title_id: String,
    pub kind: PlayerTitleKindSnapshot,
    pub title: String,
    pub sort_title: Option<String>,
    pub title_slug: String,
    pub playable_ref: Option<String>,
    pub runtime_ms: Option<u64>,
    pub bookmark: Option<PlayerBookmarkSnapshot>,
    pub resume_entry: Option<PlayerContinueWatchingEntrySnapshot>,
    pub next_up_entry: Option<PlayerNextUpEntrySnapshot>,
    pub summary: Option<String>,
    pub subtitle: Option<String>,
    pub poster_url: Option<String>,
    pub primary_artwork: Option<PrimaryArtworkSnapshot>,
    pub user_data: Option<UserItemDataSnapshot>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlayerRecentRailSnapshot {
    pub library: PlayerLibrarySnapshot,
    pub items: Vec<PlayerTitleCardSnapshot>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlayerHomeSnapshot {
    pub libraries: Vec<PlayerLibrarySnapshot>,
    pub continue_watching: Vec<PlayerContinueWatchingEntrySnapshot>,
    pub next_up: Vec<PlayerNextUpEntrySnapshot>,
    pub recent_rails: Vec<PlayerRecentRailSnapshot>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlayerLibraryPageSnapshot {
    pub library: PlayerLibrarySnapshot,
    pub items: Vec<PlayerTitleCardSnapshot>,
    pub total_count: u64,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlayerSearchLibraryResultsSnapshot {
    pub library: PlayerLibrarySnapshot,
    pub items: Vec<PlayerTitleCardSnapshot>,
    pub total_count: u64,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlayerSearchResultsSnapshot {
    pub query: String,
    pub libraries: Vec<PlayerSearchLibraryResultsSnapshot>,
    pub total_count: u64,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlayerSeasonSummarySnapshot {
    pub season_id: String,
    pub season_slug: String,
    pub season_number: u32,
    pub title: String,
    pub episode_count: u32,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlayerTitleDetailSnapshot {
    pub library: PlayerLibrarySnapshot,
    pub title_ref: String,
    pub title_id: String,
    pub kind: PlayerTitleKindSnapshot,
    pub title: String,
    pub sort_title: Option<String>,
    pub title_slug: String,
    pub summary: Option<String>,
    pub subtitle: Option<String>,
    pub poster_url: Option<String>,
    pub primary_artwork: Option<PrimaryArtworkSnapshot>,
    pub user_data: Option<UserItemDataSnapshot>,
    pub runtime_ms: Option<u64>,
    pub metadata_complete: bool,
    pub playable_ref: Option<String>,
    pub bookmark: Option<PlayerBookmarkSnapshot>,
    pub resume_entry: Option<PlayerContinueWatchingEntrySnapshot>,
    pub next_up_entry: Option<PlayerNextUpEntrySnapshot>,
    pub seasons: Vec<PlayerSeasonSummarySnapshot>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlayerEpisodeEntrySnapshot {
    pub episode_id: String,
    pub playable_ref: String,
    pub title: String,
    pub episode_number: u32,
    pub summary: Option<String>,
    pub runtime_ms: Option<u64>,
    pub bookmark: Option<PlayerBookmarkSnapshot>,
    pub user_data: Option<UserItemDataSnapshot>,
    pub primary_artwork: Option<PrimaryArtworkSnapshot>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlayerSeasonDetailSnapshot {
    pub library: PlayerLibrarySnapshot,
    pub title_ref: String,
    pub title_id: String,
    pub title: String,
    pub title_slug: String,
    pub summary: Option<String>,
    pub poster_url: Option<String>,
    pub primary_artwork: Option<PrimaryArtworkSnapshot>,
    pub season_id: String,
    pub season_slug: String,
    pub season_number: u32,
    pub season_title: String,
    pub resume_entry: Option<PlayerContinueWatchingEntrySnapshot>,
    pub next_up_entry: Option<PlayerNextUpEntrySnapshot>,
    pub episodes: Vec<PlayerEpisodeEntrySnapshot>,
}

#[derive(Debug, thiserror::Error)]
pub enum PlayerSurfaceDecodeError {
    #[error("GraphQL response did not include {field}")]
    MissingField { field: &'static str },
    #[error("invalid {field} payload: {source}")]
    InvalidPayload {
        field: &'static str,
        #[source]
        source: serde_json::Error,
    },
}

impl PlayerHomeSnapshot {
    pub fn from_graphql_data(data: &Value) -> Result<Self, PlayerSurfaceDecodeError> {
        decode_graphql_field(data, "playerHome")
    }
}

impl PlayerLibraryPageSnapshot {
    pub fn from_graphql_data(data: &Value) -> Result<Self, PlayerSurfaceDecodeError> {
        decode_graphql_field(data, "playerLibrary")
    }
}

impl PlayerSearchResultsSnapshot {
    pub fn from_graphql_data(data: &Value) -> Result<Self, PlayerSurfaceDecodeError> {
        decode_graphql_field(data, "playerSearch")
    }
}

impl PlayerTitleDetailSnapshot {
    pub fn from_graphql_data(data: &Value) -> Result<Self, PlayerSurfaceDecodeError> {
        decode_graphql_field(data, "playerTitle")
    }
}

impl PlayerSeasonDetailSnapshot {
    pub fn from_graphql_data(data: &Value) -> Result<Self, PlayerSurfaceDecodeError> {
        decode_graphql_field(data, "playerSeason")
    }
}

fn decode_graphql_field<T>(data: &Value, field: &'static str) -> Result<T, PlayerSurfaceDecodeError>
where
    T: DeserializeOwned,
{
    let payload = data
        .get(field)
        .cloned()
        .ok_or(PlayerSurfaceDecodeError::MissingField { field })?;

    serde_json::from_value(payload)
        .map_err(|source| PlayerSurfaceDecodeError::InvalidPayload { field, source })
}
