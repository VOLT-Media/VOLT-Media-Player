use volt_model::common::time::TimestampMs;
use volt_model::identity::ids::{CollectionId, UserId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collection {
    pub id: CollectionId,
    pub name: String,
    pub owner_user_id: UserId,
    pub parent_id: Option<String>,
    pub is_locked: bool,
    pub created_at: TimestampMs,
    pub updated_at: TimestampMs,
    pub item_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateCollectionInput {
    pub name: Option<String>,
    pub owner_user_id: UserId,
    pub parent_id: Option<String>,
    pub is_locked: bool,
    pub item_ids: Vec<String>,
}
