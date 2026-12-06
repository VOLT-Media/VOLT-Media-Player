use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::identity::ids::UserId;

pub const DISPLAY_PREFERENCES_UPDATED_TOPIC: &str = "personalization.display_preferences.updated";
pub const USER_ITEM_DATA_UPDATED_TOPIC: &str = "personalization.user_item_data.updated";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DisplayPreferencesUpdated {
    pub user_id: UserId,
    pub display_preferences_id: String,
    pub client: String,
    pub view_type: Option<String>,
    pub sort_by: String,
    pub index_by: Option<String>,
    pub remember_indexing: bool,
    pub primary_image_height: u32,
    pub primary_image_width: u32,
    pub custom_prefs: BTreeMap<String, String>,
    pub scroll_direction: String,
    pub show_backdrop: bool,
    pub remember_sorting: bool,
    pub sort_order: String,
    pub show_sidebar: bool,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UserItemDataUpdated {
    pub user_id: UserId,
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
