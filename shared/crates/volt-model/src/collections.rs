use serde::{Deserialize, Serialize};

use crate::common::time::TimestampMs;
use crate::identity::ids::{CollectionId, UserId};

pub const COLLECTION_CREATED_TOPIC: &str = "collections.collection.created";
pub const COLLECTION_UPDATED_TOPIC: &str = "collections.collection.updated";
pub const COLLECTION_DELETED_TOPIC: &str = "collections.collection.deleted";
pub const COLLECTION_ITEMS_UPDATED_TOPIC: &str = "collections.items.updated";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CollectionCreated {
    pub collection_id: CollectionId,
    pub name: String,
    pub owner_user_id: UserId,
    pub parent_id: Option<String>,
    pub is_locked: bool,
    pub item_ids: Vec<String>,
    pub created_at: TimestampMs,
    pub updated_at: TimestampMs,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CollectionUpdated {
    pub collection_id: CollectionId,
    pub name: String,
    pub owner_user_id: UserId,
    pub updated_at: TimestampMs,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CollectionDeleted {
    pub collection_id: CollectionId,
    pub name: String,
    pub owner_user_id: UserId,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CollectionItemsUpdated {
    pub collection_id: CollectionId,
    pub owner_user_id: UserId,
    pub item_ids: Vec<String>,
    pub updated_at: TimestampMs,
}
