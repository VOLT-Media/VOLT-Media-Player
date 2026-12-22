use std::collections::BTreeMap;

use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;

use crate::projection::playable::PlayerPlayableSnapshot;

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CollectionEventKindSnapshot {
    Created,
    Updated,
    ItemsUpdated,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CollectionSnapshot {
    pub id: String,
    pub name: String,
    pub owner_user_id: String,
    pub parent_id: Option<String>,
    pub is_locked: bool,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
    pub item_ids: Vec<String>,
    #[serde(default)]
    pub items: Vec<CollectionItemSnapshot>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CollectionItemSnapshot {
    pub item_id: String,
    pub position: u32,
    #[serde(default)]
    pub playable: Option<PlayerPlayableSnapshot>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CollectionEventSnapshot {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub event_kind: CollectionEventKindSnapshot,
    pub collection: CollectionSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedCollection {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub collection: CollectionSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CollectionQuerySnapshot {
    pub collection: Option<CollectionSnapshot>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CollectionsQuerySnapshot {
    pub collections: Vec<CollectionSnapshot>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CollectionsContainingItemQuerySnapshot {
    pub collections_containing_item: Vec<CollectionSnapshot>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CreateCollectionSnapshot {
    pub create_collection: CollectionSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AddCollectionItemsSnapshot {
    pub add_collection_items: CollectionSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RemoveCollectionItemsSnapshot {
    pub remove_collection_items: CollectionSnapshot,
}

#[derive(Debug, thiserror::Error)]
pub enum CollectionDecodeError {
    #[error("GraphQL response did not include {field}")]
    MissingField { field: &'static str },
    #[error("invalid {field} payload: {source}")]
    InvalidPayload {
        field: &'static str,
        #[source]
        source: serde_json::Error,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum CollectionEventHistoryBatchError {
    #[error("GraphQL collectionEventHistory response did not include collectionEventHistory")]
    MissingCollectionEventHistory,
    #[error("invalid collection event history payload: {0}")]
    InvalidPayload(#[source] serde_json::Error),
}

#[derive(Debug, Clone)]
pub struct CollectionEventHistoryBatch {
    collection_event_history: Value,
    events: Vec<CollectionEventSnapshot>,
}

#[derive(Debug, Default)]
pub struct CollectionProjectionState {
    collections: BTreeMap<String, ProjectedCollection>,
    latest_sequence: Option<u64>,
}

impl CollectionEventHistoryBatch {
    pub fn graphql_value(data: &Value) -> Result<&Value, CollectionEventHistoryBatchError> {
        data.get("collectionEventHistory")
            .ok_or(CollectionEventHistoryBatchError::MissingCollectionEventHistory)
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, CollectionEventHistoryBatchError> {
        let collection_event_history = Self::graphql_value(data)?.clone();
        let events = serde_json::from_value::<Vec<CollectionEventSnapshot>>(
            collection_event_history.clone(),
        )
        .map_err(CollectionEventHistoryBatchError::InvalidPayload)?;

        Ok(Self {
            collection_event_history,
            events,
        })
    }

    pub fn into_parts(self) -> (Value, Vec<CollectionEventSnapshot>) {
        (self.collection_event_history, self.events)
    }
}

impl CollectionQuerySnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, CollectionDecodeError> {
        decode_collection_graphql_field_value(data, "collection")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, CollectionDecodeError> {
        Ok(Self {
            collection: decode_optional_collection_graphql_field(data, "collection")?,
        })
    }
}

impl CollectionsQuerySnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, CollectionDecodeError> {
        decode_collection_graphql_field_value(data, "collections")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, CollectionDecodeError> {
        Ok(Self {
            collections: decode_collection_graphql_field(data, "collections")?,
        })
    }
}

impl CollectionsContainingItemQuerySnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, CollectionDecodeError> {
        decode_collection_graphql_field_value(data, "collectionsContainingItem")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, CollectionDecodeError> {
        Ok(Self {
            collections_containing_item: decode_collection_graphql_field(
                data,
                "collectionsContainingItem",
            )?,
        })
    }
}

impl CreateCollectionSnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, CollectionDecodeError> {
        decode_collection_graphql_field_value(data, "createCollection")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, CollectionDecodeError> {
        Ok(Self {
            create_collection: decode_collection_graphql_field(data, "createCollection")?,
        })
    }
}

impl AddCollectionItemsSnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, CollectionDecodeError> {
        decode_collection_graphql_field_value(data, "addCollectionItems")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, CollectionDecodeError> {
        Ok(Self {
            add_collection_items: decode_collection_graphql_field(data, "addCollectionItems")?,
        })
    }
}

impl RemoveCollectionItemsSnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, CollectionDecodeError> {
        decode_collection_graphql_field_value(data, "removeCollectionItems")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, CollectionDecodeError> {
        Ok(Self {
            remove_collection_items: decode_collection_graphql_field(
                data,
                "removeCollectionItems",
            )?,
        })
    }
}

impl CollectionProjectionState {
    pub fn replace_collections<I>(&mut self, collections: I)
    where
        I: IntoIterator<Item = CollectionSnapshot>,
    {
        self.collections = collections
            .into_iter()
            .map(|collection| {
                (
                    collection.id.clone(),
                    ProjectedCollection {
                        sequence: 0,
                        occurred_at_ms: collection.updated_at_ms,
                        collection,
                    },
                )
            })
            .collect();
    }

    pub fn replace_collection(&mut self, collection: CollectionSnapshot) {
        self.collections.insert(
            collection.id.clone(),
            ProjectedCollection {
                sequence: 0,
                occurred_at_ms: collection.updated_at_ms,
                collection,
            },
        );
    }

    pub fn apply_event(&mut self, event: CollectionEventSnapshot) -> bool {
        self.latest_sequence = Some(
            self.latest_sequence
                .map_or(event.sequence, |latest| latest.max(event.sequence)),
        );

        if self
            .collections
            .get(&event.collection.id)
            .is_some_and(|existing| existing.sequence > event.sequence)
        {
            return false;
        }

        self.collections.insert(
            event.collection.id.clone(),
            ProjectedCollection {
                sequence: event.sequence,
                occurred_at_ms: event.occurred_at_ms,
                collection: event.collection,
            },
        );
        true
    }

    pub fn apply_events<I>(&mut self, events: I) -> usize
    where
        I: IntoIterator<Item = CollectionEventSnapshot>,
    {
        let mut applied_count = 0;
        for event in events {
            if self.apply_event(event) {
                applied_count += 1;
            }
        }
        applied_count
    }

    pub fn get(&self, collection_id: &str) -> Option<&ProjectedCollection> {
        self.collections.get(collection_id)
    }

    pub fn collections(&self) -> impl Iterator<Item = &ProjectedCollection> {
        self.collections.values()
    }

    pub fn len(&self) -> usize {
        self.collections.len()
    }

    pub fn is_empty(&self) -> bool {
        self.collections.is_empty()
    }

    pub fn latest_sequence(&self) -> Option<u64> {
        self.latest_sequence
    }
}

fn decode_collection_graphql_field<T>(
    data: &Value,
    field: &'static str,
) -> Result<T, CollectionDecodeError>
where
    T: DeserializeOwned,
{
    let payload = decode_collection_graphql_field_value(data, field)?;

    serde_json::from_value(payload.clone())
        .map_err(|source| CollectionDecodeError::InvalidPayload { field, source })
}

fn decode_optional_collection_graphql_field<T>(
    data: &Value,
    field: &'static str,
) -> Result<Option<T>, CollectionDecodeError>
where
    T: DeserializeOwned,
{
    let payload = decode_collection_graphql_field_value(data, field)?;

    if payload.is_null() {
        return Ok(None);
    }

    serde_json::from_value(payload.clone())
        .map(Some)
        .map_err(|source| CollectionDecodeError::InvalidPayload { field, source })
}

fn decode_collection_graphql_field_value<'a>(
    data: &'a Value,
    field: &'static str,
) -> Result<&'a Value, CollectionDecodeError> {
    data.get(field)
        .ok_or(CollectionDecodeError::MissingField { field })
}
