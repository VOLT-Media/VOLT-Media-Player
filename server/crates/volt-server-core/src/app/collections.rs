use anyhow::{Result, anyhow, bail};
use volt_model::collections::{
    COLLECTION_CREATED_TOPIC, COLLECTION_ITEMS_UPDATED_TOPIC, COLLECTION_UPDATED_TOPIC,
};
use volt_model::events::envelope::EventEnvelope;
use volt_model::identity::ids::{CollectionId, UserId};

use crate::audit::model::{ActionContext, AuditActorRef};
use crate::authz::model::ActorContext;
use crate::collections::model::{Collection, CreateCollectionInput};

use super::{App, MAX_EVENT_HISTORY_LIMIT};

// A deleted collection has no state left to report, so its event only refreshes clients.
const COLLECTION_EVENT_TOPICS: [&str; 3] = [
    COLLECTION_CREATED_TOPIC,
    COLLECTION_UPDATED_TOPIC,
    COLLECTION_ITEMS_UPDATED_TOPIC,
];

impl App {
    pub fn create_collection(
        &self,
        actor: &ActorContext,
        input: CreateCollectionInput,
    ) -> Result<Collection> {
        let action_context = self.system_action_context();
        self.create_collection_with_action(&action_context, actor, input)
    }

    pub fn create_collection_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        input: CreateCollectionInput,
    ) -> Result<Collection> {
        let actor_user_id = self.collection_actor_user_id(actor)?;
        if !actor.is_admin() && input.owner_user_id != actor_user_id {
            bail!("forbidden");
        }
        self.ensure_titles_visible(actor, &input.item_ids)?;
        let commit = self.collections.create_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            input,
        )?;
        self.publish_action_commit(&commit)?;
        let mut collection=commit.value;
        collection.item_ids.retain(|id|self.ensure_catalog_id_age(actor,id).is_ok());
        Ok(collection)
    }

    pub fn collection(
        &self,
        actor: &ActorContext,
        collection_id: CollectionId,
    ) -> Result<Option<Collection>> {
        self.authz
            .ensure_authenticated(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        let Some(mut collection) = self.collections.get(collection_id)? else {
            return Ok(None);
        };
        if !can_manage_collection(actor, &collection) {
            bail!("forbidden");
        }
        collection.item_ids.retain(|id|self.ensure_catalog_id_age(actor,id).is_ok());
        Ok(Some(collection))
    }

    pub fn collections_containing_item(
        &self,
        actor: &ActorContext,
        item_id: &str,
    ) -> Result<Vec<Collection>> {
        self.authz
            .ensure_authenticated(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        Ok(self
            .collections
            .list_containing_item(item_id)?
            .into_iter()
            .filter(|collection| can_manage_collection(actor, collection))
            .map(|mut collection| { collection.item_ids.retain(|id|self.ensure_catalog_id_age(actor,id).is_ok()); collection })
            .collect())
    }

    pub fn collection_event_history(
        &self,
        actor: &ActorContext,
        after_sequence: u64,
        limit: u32,
    ) -> Result<Vec<EventEnvelope>> {
        self.authz
            .ensure_authenticated(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        if limit == 0 {
            bail!("event history limit must be positive");
        }
        if limit > MAX_EVENT_HISTORY_LIMIT {
            bail!("event history limit must be at most {MAX_EVENT_HISTORY_LIMIT}");
        }
        self.datastore.event_log_store().list_events_after_topics(
            after_sequence,
            &COLLECTION_EVENT_TOPICS,
            limit,
        )
    }

    pub fn collections(
        &self,
        actor: &ActorContext,
        owner_user_id: Option<UserId>,
    ) -> Result<Vec<Collection>> {
        let actor_user_id = self.collection_actor_user_id(actor)?;
        let owner_user_id = owner_user_id.unwrap_or(actor_user_id);
        if !actor.is_admin() && owner_user_id != actor_user_id {
            bail!("forbidden");
        }
        Ok(self
            .collections
            .list_for_user(owner_user_id)?
            .into_iter()
            .filter(|collection| can_manage_collection(actor, collection))
            .map(|mut collection| { collection.item_ids.retain(|id|self.ensure_catalog_id_age(actor,id).is_ok()); collection })
            .collect())
    }

    pub fn rename_collection_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        collection_id: CollectionId,
        name: &str,
    ) -> Result<Collection> {
        self.manageable_collection(actor, collection_id)?;
        let commit = self.collections.rename_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            collection_id,
            name,
        )?;
        self.publish_action_commit(&commit)?;
        let mut collection = commit.value;
        collection
            .item_ids
            .retain(|id| self.ensure_catalog_id_age(actor, id).is_ok());
        Ok(collection)
    }

    pub fn delete_collection_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        collection_id: CollectionId,
    ) -> Result<()> {
        self.manageable_collection(actor, collection_id)?;
        let commit = self.collections.delete_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            collection_id,
        )?;
        self.publish_action_commit(&commit)
    }

    pub fn add_collection_items(
        &self,
        actor: &ActorContext,
        collection_id: CollectionId,
        item_ids: Vec<String>,
    ) -> Result<Collection> {
        let action_context = self.system_action_context();
        self.add_collection_items_with_action(&action_context, actor, collection_id, item_ids)
    }

    pub fn add_collection_items_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        collection_id: CollectionId,
        item_ids: Vec<String>,
    ) -> Result<Collection> {
        self.manageable_collection(actor, collection_id)?;
        self.ensure_titles_visible(actor, &item_ids)?;
        let commit = self.collections.add_items_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            collection_id,
            item_ids,
        )?;
        self.publish_action_commit(&commit)?;
        let mut collection=commit.value;
        collection.item_ids.retain(|id|self.ensure_catalog_id_age(actor,id).is_ok());
        Ok(collection)
    }

    pub fn remove_collection_items(
        &self,
        actor: &ActorContext,
        collection_id: CollectionId,
        item_ids: Vec<String>,
    ) -> Result<Collection> {
        let action_context = self.system_action_context();
        self.remove_collection_items_with_action(&action_context, actor, collection_id, item_ids)
    }

    pub fn remove_collection_items_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        collection_id: CollectionId,
        item_ids: Vec<String>,
    ) -> Result<Collection> {
        self.manageable_collection(actor, collection_id)?;
        let commit = self.collections.remove_items_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            collection_id,
            item_ids,
        )?;
        self.publish_action_commit(&commit)?;
        let mut collection=commit.value;
        collection.item_ids.retain(|id|self.ensure_catalog_id_age(actor,id).is_ok());
        Ok(collection)
    }

    fn manageable_collection(
        &self,
        actor: &ActorContext,
        collection_id: CollectionId,
    ) -> Result<Collection> {
        let Some(collection) = self.collection(actor, collection_id)? else {
            bail!("collection not found");
        };
        if !can_manage_collection(actor, &collection) {
            bail!("forbidden");
        }
        Ok(collection)
    }

    fn collection_actor_user_id(&self, actor: &ActorContext) -> Result<UserId> {
        self.authz
            .ensure_authenticated(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        actor
            .user_id()
            .ok_or_else(|| anyhow!("authenticated user required for collections"))
    }
}

fn can_manage_collection(actor: &ActorContext, collection: &Collection) -> bool {
    actor.is_admin()
        || actor
            .user_id()
            .is_some_and(|user_id| collection.owner_user_id == user_id)
}
