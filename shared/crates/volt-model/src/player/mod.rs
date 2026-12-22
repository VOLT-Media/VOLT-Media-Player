use serde::{Deserialize, Serialize};

use crate::identity::ids::{EpisodeId, LibraryId, SeasonId};
use crate::library::MediaChapter;
use crate::playback::model::{PlaybackBookmark, PlaybackItemKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayerLibraryKind {
    Movies,
    Series,
    Mixed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayerUserItemKind {
    Movie,
    Series,
    Episode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayerTitleKind {
    Movie,
    Series,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerLibrary {
    pub id: LibraryId,
    pub name: String,
    pub slug: String,
    pub kind: PlayerLibraryKind,
    /// Music libraries report `Mixed` as their title kind; clients open these in
    /// the music player instead of a title grid.
    #[serde(default)]
    pub is_music: bool,
    #[serde(default)]
    pub collection_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerUserItemData {
    pub item_ref: String,
    pub item_kind: PlayerUserItemKind,
    pub item_id: String,
    pub is_favorite: bool,
    pub personal_rating: Option<f64>,
    pub played: bool,
    pub play_count: u32,
    pub last_played_at_ms: Option<u64>,
    pub updated_at_ms: u64,
}

/// What a collection or playlist shows for one saved movie, show or episode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerSavedTitle {
    /// The reference as it was saved, which can lack its `movie:` style prefix.
    pub item_id: String,
    pub kind: PlayerUserItemKind,
    /// The movie or show. For an episode, `episode_title` names the episode.
    pub title: String,
    pub episode_title: Option<String>,
    pub subtitle: Option<String>,
    pub poster_url: Option<String>,
    pub library_slug: String,
    pub title_slug: String,
    pub season_slug: Option<String>,
    /// Absent for a show, which opens instead of playing.
    pub playable_ref: Option<String>,
}

/// What sorting and filtering a library needs to know about one of its titles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerLibraryIndexEntry {
    pub title_ref: String,
    pub title: String,
    pub sort_title: Option<String>,
    /// The release year, or the channel of a downloaded video.
    pub subtitle: Option<String>,
    pub poster_url: Option<String>,
    pub year: Option<u16>,
    /// Exact upload date (YYYY-MM-DD) for downloaded videos.
    pub release_date: Option<String>,
    pub added_at_ms: u64,
    /// The critics' and viewers' score out of 10.
    pub rating: Option<f64>,
    /// A show's is the length of one episode.
    pub runtime_ms: Option<u64>,
    /// The best version there is: `4K`, `1080p`, `720p` or `SD`.
    pub resolution: Option<String>,
    pub genres: Vec<String>,
    pub played: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerTitleCard {
    pub title_ref: String,
    pub title_id: String,
    pub kind: PlayerTitleKind,
    pub title: String,
    pub sort_title: Option<String>,
    pub title_slug: String,
    pub playable_ref: Option<String>,
    pub runtime_ms: Option<u64>,
    pub bookmark: Option<PlaybackBookmark>,
    pub resume_entry: Option<ContinueWatchingEntry>,
    pub next_up_entry: Option<PlayerNextUpEntry>,
    pub summary: Option<String>,
    pub subtitle: Option<String>,
    pub poster_url: Option<String>,
    /// Exact upload date (YYYY-MM-DD) for downloaded videos.
    #[serde(default)]
    pub release_date: Option<String>,
    pub user_data: Option<PlayerUserItemData>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContinueWatchingEntry {
    pub playable_ref: String,
    pub item_kind: PlaybackItemKind,
    pub item_id: String,
    pub library_id: LibraryId,
    pub library_slug: String,
    pub title_slug: String,
    pub season_slug: Option<String>,
    pub title: String,
    pub playable_title: String,
    pub subtitle: Option<String>,
    pub poster_url: Option<String>,
    pub user_data: Option<PlayerUserItemData>,
    pub position_ms: u64,
    pub runtime_ms: Option<u64>,
    pub updated_at_ms: u64,
    pub resumable: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerNextUpEntry {
    pub playable_ref: String,
    pub item_kind: PlaybackItemKind,
    pub item_id: String,
    pub library_id: LibraryId,
    pub library_slug: String,
    pub title_slug: String,
    pub season_slug: Option<String>,
    pub title: String,
    pub playable_title: String,
    pub subtitle: Option<String>,
    pub poster_url: Option<String>,
    pub user_data: Option<PlayerUserItemData>,
    pub runtime_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerRecentRail {
    pub library: PlayerLibrary,
    pub items: Vec<PlayerTitleCard>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerSearchLibraryResults {
    pub library: PlayerLibrary,
    pub items: Vec<PlayerTitleCard>,
    pub total_count: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerSearchResults {
    pub query: String,
    pub libraries: Vec<PlayerSearchLibraryResults>,
    pub total_count: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerHome {
    pub libraries: Vec<PlayerLibrary>,
    pub continue_watching: Vec<ContinueWatchingEntry>,
    pub next_up: Vec<PlayerNextUpEntry>,
    pub recent_rails: Vec<PlayerRecentRail>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerLibraryPage {
    pub library: PlayerLibrary,
    pub items: Vec<PlayerTitleCard>,
    pub total_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerSeasonSummary {
    pub season_id: SeasonId,
    pub season_slug: String,
    pub season_number: u32,
    pub title: String,
    pub episode_count: u32,
    /// Whether the person reading has watched every episode.
    #[serde(default)]
    pub played: bool,
}

/// What the file behind a title contains, for the title page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerMediaInfo {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub video_codec: Option<String>,
    pub video_bit_depth: Option<u32>,
    pub frame_rate: Option<f64>,
    pub bitrate_bps: Option<u64>,
    pub audio: Vec<PlayerMediaAudio>,
    pub subtitles: Vec<PlayerMediaSubtitle>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerMediaAudio {
    pub language: Option<String>,
    pub codec: Option<String>,
    pub profile: Option<String>,
    pub channels: Option<u32>,
    pub title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerMediaSubtitle {
    pub language: Option<String>,
    pub title: Option<String>,
    pub is_forced: bool,
    pub is_sdh: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerTitleDetail {
    #[serde(default)]
    pub media_features: Vec<String>,
    #[serde(default)]
    pub media_info: Option<PlayerMediaInfo>,
    pub library: PlayerLibrary,
    pub title_ref: String,
    pub title_id: String,
    pub kind: PlayerTitleKind,
    pub title: String,
    pub sort_title: Option<String>,
    pub title_slug: String,
    pub summary: Option<String>,
    pub subtitle: Option<String>,
    pub poster_url: Option<String>,
    pub user_data: Option<PlayerUserItemData>,
    pub runtime_ms: Option<u64>,
    pub metadata_complete: bool,
    pub playable_ref: Option<String>,
    pub bookmark: Option<PlaybackBookmark>,
    pub resume_entry: Option<ContinueWatchingEntry>,
    pub next_up_entry: Option<PlayerNextUpEntry>,
    pub seasons: Vec<PlayerSeasonSummary>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerEpisodeEntry {
    pub episode_id: EpisodeId,
    pub playable_ref: String,
    pub title: String,
    pub episode_number: u32,
    pub summary: Option<String>,
    pub runtime_ms: Option<u64>,
    pub bookmark: Option<PlaybackBookmark>,
    pub user_data: Option<PlayerUserItemData>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerSeasonDetail {
    pub library: PlayerLibrary,
    pub title_ref: String,
    pub title_id: String,
    pub title: String,
    pub title_slug: String,
    pub summary: Option<String>,
    pub poster_url: Option<String>,
    pub season_id: SeasonId,
    pub season_slug: String,
    pub season_number: u32,
    pub season_title: String,
    pub resume_entry: Option<ContinueWatchingEntry>,
    pub next_up_entry: Option<PlayerNextUpEntry>,
    pub episodes: Vec<PlayerEpisodeEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerChapter {
    pub title: Option<String>,
    pub start_position_ms: u64,
    pub end_position_ms: Option<u64>,
}

impl From<MediaChapter> for PlayerChapter {
    fn from(value: MediaChapter) -> Self {
        Self {
            title: value.title,
            start_position_ms: value.start_position_ms,
            end_position_ms: value.end_position_ms,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerAdjacentPlayable {
    pub playable_ref: String,
    pub item_kind: PlaybackItemKind,
    pub item_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerPlayable {
    pub playable_ref: String,
    pub item_kind: PlaybackItemKind,
    pub item_id: String,
    pub media_id: String,
    pub library: PlayerLibrary,
    pub title_ref: String,
    pub title_id: String,
    pub title: String,
    pub title_slug: String,
    pub season_slug: Option<String>,
    pub display_title: String,
    pub subtitle: Option<String>,
    pub summary: Option<String>,
    pub poster_url: Option<String>,
    pub user_data: Option<PlayerUserItemData>,
    pub bookmark: Option<PlaybackBookmark>,
    pub runtime_ms: Option<u64>,
    pub chapters: Vec<PlayerChapter>,
    pub next_up_entry: Option<PlayerNextUpEntry>,
    pub previous_playable: Option<PlayerAdjacentPlayable>,
    pub next_playable: Option<PlayerAdjacentPlayable>,
    pub previous_playable_ref: Option<String>,
    pub next_playable_ref: Option<String>,
}
