use serde::Deserialize;

use crate::artwork::projection::PrimaryArtworkSnapshot;
use crate::personalization::projection::UserItemDataSnapshot;
use crate::playback::projection::PlaybackItemKindSnapshot;

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlayerPlayableSnapshot {
    pub playable_ref: String,
    pub item_kind: PlaybackItemKindSnapshot,
    pub item_id: String,
    pub media_id: String,
    pub title_ref: String,
    pub title_id: String,
    pub title: String,
    pub title_slug: String,
    pub season_slug: Option<String>,
    pub display_title: String,
    pub subtitle: Option<String>,
    pub summary: Option<String>,
    pub poster_url: Option<String>,
    pub user_data: Option<UserItemDataSnapshot>,
    pub runtime_ms: Option<u64>,
    pub primary_artwork: Option<PrimaryArtworkSnapshot>,
}
