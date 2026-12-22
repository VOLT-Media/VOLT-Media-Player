use async_graphql::{ComplexObject, Context, Enum, InputObject, Result, SimpleObject};
use volt_server_core::collections::model::Collection;

use crate::context::{app_context, request_actor};
use crate::library::types::{PlayerPlayableType, SavedTitleType};
use crate::long::Long;

#[derive(Debug, Clone, SimpleObject)]
#[graphql(complex)]
pub struct CollectionType {
    pub id: String,
    pub name: String,
    pub owner_user_id: String,
    pub parent_id: Option<String>,
    pub is_locked: bool,
    pub created_at_ms: Long,
    pub updated_at_ms: Long,
    pub item_ids: Vec<String>,
}

impl From<Collection> for CollectionType {
    fn from(value: Collection) -> Self {
        Self {
            id: value.id.to_string(),
            name: value.name,
            owner_user_id: value.owner_user_id.to_string(),
            parent_id: value.parent_id,
            is_locked: value.is_locked,
            created_at_ms: Long(value.created_at.0),
            updated_at_ms: Long(value.updated_at.0),
            item_ids: value.item_ids,
        }
    }
}

#[ComplexObject]
impl CollectionType {
    async fn items(&self) -> Result<Vec<CollectionItemType>> {
        self.item_ids
            .iter()
            .enumerate()
            .map(|(position, item_id)| {
                let position = u32::try_from(position).map_err(|_| {
                    async_graphql::Error::new("collection item position is too large")
                })?;
                Ok(CollectionItemType {
                    item_id: item_id.clone(),
                    position,
                })
            })
            .collect()
    }

    /// The titles of this collection that the viewer can open, including shows.
    async fn titles(&self, ctx: &Context<'_>, limit: Option<u32>) -> Result<Vec<SavedTitleType>> {
        SavedTitleType::load(ctx, &self.item_ids, limit)
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(complex)]
pub struct CollectionItemType {
    pub item_id: String,
    pub position: u32,
}

#[ComplexObject]
impl CollectionItemType {
    async fn playable(&self, ctx: &Context<'_>) -> Result<Option<PlayerPlayableType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let playable = api
            .app
            .player_playable(actor, &self.item_id)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(playable.map(Into::into))
    }
}

#[derive(Debug, Clone, InputObject)]
pub struct CreateCollectionInputType {
    pub name: Option<String>,
    pub owner_user_id: Option<String>,
    pub parent_id: Option<String>,
    pub is_locked: Option<bool>,
    pub item_ids: Vec<String>,
}

#[derive(Debug, Clone, InputObject)]
pub struct RenameCollectionInputType {
    pub collection_id: String,
    pub name: String,
}

#[derive(Debug, Clone, InputObject)]
pub struct UpdateCollectionItemsInputType {
    pub collection_id: String,
    pub item_ids: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
pub enum CollectionEventKindType {
    Created,
    Updated,
    ItemsUpdated,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct CollectionEventType {
    pub sequence: Long,
    pub occurred_at_ms: Long,
    pub event_kind: CollectionEventKindType,
    pub collection: CollectionType,
}

#[derive(Debug, Clone, Default, InputObject)]
pub struct CollectionEventFilterInput {
    pub owner_user_id: Option<String>,
    pub collection_id: Option<String>,
}

#[derive(Debug, Clone, Default, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct CollectionEventHistoryInputType {
    pub after_sequence: Option<Long>,
    pub limit: Option<i32>,
    pub filter: Option<CollectionEventFilterInput>,
}
