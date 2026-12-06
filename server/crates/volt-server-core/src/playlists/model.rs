use volt_model::common::time::TimestampMs;
use volt_model::identity::ids::{PlaylistId, PlaylistItemId, UserId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Playlist {
    pub id: PlaylistId,
    pub name: String,
    pub owner_user_id: UserId,
    pub media_type: Option<String>,
    pub open_access: bool,
    pub created_at: TimestampMs,
    pub updated_at: TimestampMs,
    pub items: Vec<PlaylistItem>,
    pub shares: Vec<PlaylistShare>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistItem {
    pub id: PlaylistItemId,
    pub item_id: String,
    pub position: u32,
    pub added_by_user_id: UserId,
    pub added_at: TimestampMs,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistShare {
    pub user_id: UserId,
    pub can_edit: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistShareInput {
    pub user_id: UserId,
    pub can_edit: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatePlaylistInput {
    pub name: Option<String>,
    pub owner_user_id: UserId,
    pub media_type: Option<String>,
    pub open_access: bool,
    pub item_ids: Vec<String>,
    pub shares: Vec<PlaylistShareInput>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdatePlaylistInput {
    pub name: Option<String>,
    pub item_ids: Option<Vec<String>>,
    pub open_access: Option<bool>,
    pub shares: Option<Vec<PlaylistShareInput>>,
}
