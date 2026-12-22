use anyhow::{Result, bail};
use volt_model::collections::{
    COLLECTION_CREATED_TOPIC, COLLECTION_DELETED_TOPIC, COLLECTION_ITEMS_UPDATED_TOPIC,
    COLLECTION_UPDATED_TOPIC, CollectionCreated, CollectionDeleted, CollectionItemsUpdated,
    CollectionUpdated,
};
use volt_model::events::envelope::EventEnvelope;
use volt_model::identity::ids::CollectionId;

use crate::audit::model::{
    ActionCommit, ActionContext, AuditActorRef, AuditCategory, AuditInsertRow, AuditOutcome,
    AuditResourceRef, AuditTargetRef,
};
use crate::collections::model::{Collection, CreateCollectionInput};
use crate::collections::store::CollectionStore;
use crate::persistence::event_store::{insert_audit_log_row_tx, insert_event_log_row_tx};
use crate::persistence::sql::runtime::StoreDatastore;

#[derive(Debug, Clone)]
pub struct CollectionService {
    store: CollectionStore,
}

impl CollectionService {
    pub fn new(datastore: StoreDatastore) -> Self {
        Self {
            store: CollectionStore::new(datastore),
        }
    }

    pub fn create(&self, input: CreateCollectionInput) -> Result<Collection> {
        let input = CreateCollectionInput {
            name: Some(normalize_name(input.name.as_deref())?),
            parent_id: normalize_optional_text(input.parent_id.as_deref()),
            item_ids: normalize_item_ids(input.item_ids),
            ..input
        };
        self.store.create(input)
    }

    pub fn create_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        input: CreateCollectionInput,
    ) -> Result<ActionCommit<Collection>> {
        let input = CreateCollectionInput {
            name: Some(normalize_name(input.name.as_deref())?),
            parent_id: normalize_optional_text(input.parent_id.as_deref()),
            item_ids: normalize_item_ids(input.item_ids),
            ..input
        };
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        let store = self.store.clone();
        self.store
            .run_in_transaction("create_collection_with_action", move |tx| {
                let input = input.clone();
                let action_context = action_context.clone();
                let audit_actor = audit_actor.clone();
                let store = store.clone();
                Box::pin(async move {
                    let collection = store.create_in(tx, input).await?;
                    let event =
                        insert_collection_created_event_tx(tx, &action_context, &collection)
                            .await?;
                    insert_collection_audit_tx(
                        tx,
                        &event,
                        action_context.origin,
                        audit_actor,
                        "create_collection",
                        &collection,
                    )
                    .await?;
                    Ok(ActionCommit::new(collection, event))
                })
            })
    }

    pub fn get(&self, collection_id: CollectionId) -> Result<Option<Collection>> {
        self.store.get(collection_id)
    }

    pub fn list_for_user(
        &self,
        owner_user_id: volt_model::identity::ids::UserId,
    ) -> Result<Vec<Collection>> {
        self.store.list_for_user(owner_user_id)
    }

    pub fn list_containing_item(&self, item_id: &str) -> Result<Vec<Collection>> {
        let item_id = item_id.trim();
        if item_id.is_empty() {
            return Ok(Vec::new());
        }
        self.store.list_containing_item(item_id)
    }

    pub fn rename_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        collection_id: CollectionId,
        name: &str,
    ) -> Result<ActionCommit<Collection>> {
        let name = normalize_name(Some(name))?;
        let action_context = action_context.clone();
        let store = self.store.clone();
        self.store
            .run_in_transaction("rename_collection_with_action", move |tx| {
                let name = name.clone();
                let action_context = action_context.clone();
                let audit_actor = audit_actor.clone();
                let store = store.clone();
                Box::pin(async move {
                    let collection = store.rename_in(tx, collection_id, name).await?;
                    let event =
                        insert_collection_updated_event_tx(tx, &action_context, &collection).await?;
                    insert_collection_audit_tx(
                        tx,
                        &event,
                        action_context.origin,
                        audit_actor,
                        "rename_collection",
                        &collection,
                    )
                    .await?;
                    Ok(ActionCommit::new(collection, event))
                })
            })
    }

    pub fn delete_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        collection_id: CollectionId,
    ) -> Result<ActionCommit<Collection>> {
        let action_context = action_context.clone();
        let store = self.store.clone();
        self.store
            .run_in_transaction("delete_collection_with_action", move |tx| {
                let action_context = action_context.clone();
                let audit_actor = audit_actor.clone();
                let store = store.clone();
                Box::pin(async move {
                    let collection = store.delete_in(tx, collection_id).await?;
                    let event =
                        insert_collection_deleted_event_tx(tx, &action_context, &collection).await?;
                    insert_collection_audit_tx(
                        tx,
                        &event,
                        action_context.origin,
                        audit_actor,
                        "delete_collection",
                        &collection,
                    )
                    .await?;
                    Ok(ActionCommit::new(collection, event))
                })
            })
    }

    pub fn add_items(
        &self,
        collection_id: CollectionId,
        item_ids: Vec<String>,
    ) -> Result<Collection> {
        self.store
            .add_items(collection_id, normalize_item_ids(item_ids))
    }

    pub fn add_items_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        collection_id: CollectionId,
        item_ids: Vec<String>,
    ) -> Result<ActionCommit<Collection>> {
        let item_ids = normalize_item_ids(item_ids);
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        let store = self.store.clone();
        self.store
            .run_in_transaction("add_collection_items_with_action", move |tx| {
                let item_ids = item_ids.clone();
                let action_context = action_context.clone();
                let audit_actor = audit_actor.clone();
                let store = store.clone();
                Box::pin(async move {
                    let collection = store.add_items_in(tx, collection_id, item_ids).await?;
                    let event =
                        insert_collection_items_updated_event_tx(tx, &action_context, &collection)
                            .await?;
                    insert_collection_audit_tx(
                        tx,
                        &event,
                        action_context.origin,
                        audit_actor,
                        "add_collection_items",
                        &collection,
                    )
                    .await?;
                    Ok(ActionCommit::new(collection, event))
                })
            })
    }

    pub fn remove_items(
        &self,
        collection_id: CollectionId,
        item_ids: Vec<String>,
    ) -> Result<Collection> {
        self.store
            .remove_items(collection_id, normalize_item_ids(item_ids))
    }

    pub fn remove_items_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        collection_id: CollectionId,
        item_ids: Vec<String>,
    ) -> Result<ActionCommit<Collection>> {
        let item_ids = normalize_item_ids(item_ids);
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        let store = self.store.clone();
        self.store
            .run_in_transaction("remove_collection_items_with_action", move |tx| {
                let item_ids = item_ids.clone();
                let action_context = action_context.clone();
                let audit_actor = audit_actor.clone();
                let store = store.clone();
                Box::pin(async move {
                    let collection = store.remove_items_in(tx, collection_id, item_ids).await?;
                    let event =
                        insert_collection_items_updated_event_tx(tx, &action_context, &collection)
                            .await?;
                    insert_collection_audit_tx(
                        tx,
                        &event,
                        action_context.origin,
                        audit_actor,
                        "remove_collection_items",
                        &collection,
                    )
                    .await?;
                    Ok(ActionCommit::new(collection, event))
                })
            })
    }
}

fn normalize_name(name: Option<&str>) -> Result<String> {
    let name = name.unwrap_or("Collection").trim();
    if name.is_empty() {
        bail!("collection name is required");
    }
    Ok(name.chars().take(128).collect())
}

fn normalize_optional_text(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.chars().take(128).collect())
}

fn normalize_item_ids(item_ids: Vec<String>) -> Vec<String> {
    item_ids
        .into_iter()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .collect()
}

async fn insert_collection_created_event_tx(
    tx: &mut crate::persistence::sql::runtime::SqlTx<'_>,
    action_context: &ActionContext,
    collection: &Collection,
) -> Result<EventEnvelope> {
    insert_event_log_row_tx(
        tx,
        COLLECTION_CREATED_TOPIC.to_string(),
        Some(action_context.correlation_id),
        serde_json::to_value(CollectionCreated {
            collection_id: collection.id,
            name: collection.name.clone(),
            owner_user_id: collection.owner_user_id,
            parent_id: collection.parent_id.clone(),
            is_locked: collection.is_locked,
            item_ids: collection.item_ids.clone(),
            created_at: collection.created_at,
            updated_at: collection.updated_at,
        })?,
    )
    .await
}

async fn insert_collection_updated_event_tx(
    tx: &mut crate::persistence::sql::runtime::SqlTx<'_>,
    action_context: &ActionContext,
    collection: &Collection,
) -> Result<EventEnvelope> {
    insert_event_log_row_tx(
        tx,
        COLLECTION_UPDATED_TOPIC.to_string(),
        Some(action_context.correlation_id),
        serde_json::to_value(CollectionUpdated {
            collection_id: collection.id,
            name: collection.name.clone(),
            owner_user_id: collection.owner_user_id,
            updated_at: collection.updated_at,
        })?,
    )
    .await
}

async fn insert_collection_deleted_event_tx(
    tx: &mut crate::persistence::sql::runtime::SqlTx<'_>,
    action_context: &ActionContext,
    collection: &Collection,
) -> Result<EventEnvelope> {
    insert_event_log_row_tx(
        tx,
        COLLECTION_DELETED_TOPIC.to_string(),
        Some(action_context.correlation_id),
        serde_json::to_value(CollectionDeleted {
            collection_id: collection.id,
            name: collection.name.clone(),
            owner_user_id: collection.owner_user_id,
        })?,
    )
    .await
}

async fn insert_collection_items_updated_event_tx(
    tx: &mut crate::persistence::sql::runtime::SqlTx<'_>,
    action_context: &ActionContext,
    collection: &Collection,
) -> Result<EventEnvelope> {
    insert_event_log_row_tx(
        tx,
        COLLECTION_ITEMS_UPDATED_TOPIC.to_string(),
        Some(action_context.correlation_id),
        serde_json::to_value(CollectionItemsUpdated {
            collection_id: collection.id,
            owner_user_id: collection.owner_user_id,
            item_ids: collection.item_ids.clone(),
            updated_at: collection.updated_at,
        })?,
    )
    .await
}

async fn insert_collection_audit_tx(
    tx: &mut crate::persistence::sql::runtime::SqlTx<'_>,
    event: &EventEnvelope,
    origin: crate::audit::model::AuditOrigin,
    audit_actor: AuditActorRef,
    action: &str,
    collection: &Collection,
) -> Result<()> {
    insert_audit_log_row_tx(
        tx,
        event,
        &AuditInsertRow {
            category: AuditCategory::Library,
            action: action.to_string(),
            outcome: AuditOutcome::Succeeded,
            origin,
            actor: audit_actor,
            resource: Some(AuditResourceRef {
                kind: "collection".to_string(),
                id: collection.id.to_string(),
            }),
            target: Some(AuditTargetRef {
                kind: "user".to_string(),
                id: collection.owner_user_id.to_string(),
            }),
            summary_json: serde_json::json!({
                "collection_id": collection.id,
                "name": collection.name,
                "owner_user_id": collection.owner_user_id,
                "item_count": collection.item_ids.len(),
                "item_ids": collection.item_ids,
            }),
        },
    )
    .await
}
