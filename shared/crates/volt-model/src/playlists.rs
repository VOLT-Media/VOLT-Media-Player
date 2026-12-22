use serde::{Deserialize, Serialize};

use crate::common::time::TimestampMs;
use crate::identity::ids::{PlaylistId, PlaylistItemId, UserId};

pub const PLAYLIST_CREATED_TOPIC: &str = "playlists.playlist.created";
pub const PLAYLIST_UPDATED_TOPIC: &str = "playlists.playlist.updated";
pub const PLAYLIST_DELETED_TOPIC: &str = "playlists.playlist.deleted";
pub const PLAYLIST_ITEMS_UPDATED_TOPIC: &str = "playlists.items.updated";
pub const PLAYLIST_SHARING_UPDATED_TOPIC: &str = "playlists.sharing.updated";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlaylistItemSnapshot {
    pub playlist_item_id: PlaylistItemId,
    pub item_id: String,
    pub position: u32,
    pub added_by_user_id: UserId,
    pub added_at: TimestampMs,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlaylistShareSnapshot {
    pub user_id: UserId,
    pub can_edit: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlaylistCreated {
    pub playlist_id: PlaylistId,
    pub name: String,
    pub owner_user_id: UserId,
    pub media_type: Option<String>,
    pub open_access: bool,
    pub items: Vec<PlaylistItemSnapshot>,
    pub shares: Vec<PlaylistShareSnapshot>,
    pub created_at: TimestampMs,
    pub updated_at: TimestampMs,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlaylistUpdated {
    pub playlist_id: PlaylistId,
    pub name: String,
    pub owner_user_id: UserId,
    pub media_type: Option<String>,
    pub open_access: bool,
    pub items: Vec<PlaylistItemSnapshot>,
    pub shares: Vec<PlaylistShareSnapshot>,
    pub updated_at: TimestampMs,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlaylistDeleted {
    pub playlist_id: PlaylistId,
    pub name: String,
    pub owner_user_id: UserId,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlaylistItemsUpdated {
    pub playlist_id: PlaylistId,
    pub owner_user_id: UserId,
    pub items: Vec<PlaylistItemSnapshot>,
    pub updated_at: TimestampMs,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlaylistSharingUpdated {
    pub playlist_id: PlaylistId,
    pub owner_user_id: UserId,
    pub open_access: bool,
    pub shares: Vec<PlaylistShareSnapshot>,
    pub updated_at: TimestampMs,
}
