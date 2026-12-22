use async_graphql::{Context, Object};
use volt_model::identity::ids::{CollectionId, UserId};
use volt_server_core::collections::model::CreateCollectionInput;

use crate::collections::types::{
    CollectionType, CreateCollectionInputType, RenameCollectionInputType,
    UpdateCollectionItemsInputType,
};
use crate::context::{app_context, request_action, request_actor};

#[derive(Default)]
pub struct CollectionsMutation;

#[Object]
impl CollectionsMutation {
    async fn create_collection(
        &self,
        ctx: &Context<'_>,
        input: CreateCollectionInputType,
    ) -> async_graphql::Result<CollectionType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        let owner_user_id = owner_user_id(actor, input.owner_user_id)?;
        let collection = api
            .app
            .create_collection_with_action(
                action,
                actor,
                CreateCollectionInput {
                    name: input.name,
                    owner_user_id,
                    parent_id: input.parent_id,
                    is_locked: input.is_locked.unwrap_or(false),
                    item_ids: input.item_ids,
                },
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(collection.into())
    }

    async fn rename_collection(
        &self,
        ctx: &Context<'_>,
        input: RenameCollectionInputType,
    ) -> async_graphql::Result<CollectionType> {
        let api = app_context(ctx);
        let collection_id = parse_collection_id(&input.collection_id)?;
        let collection = api
            .app
            .rename_collection_with_action(
                request_action(ctx),
                request_actor(ctx),
                collection_id,
                &input.name,
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(collection.into())
    }

    /// Deletes a collection. Its titles stay in the library.
    async fn delete_collection(
        &self,
        ctx: &Context<'_>,
        collection_id: String,
    ) -> async_graphql::Result<bool> {
        let api = app_context(ctx);
        let collection_id = parse_collection_id(&collection_id)?;
        api.app
            .delete_collection_with_action(request_action(ctx), request_actor(ctx), collection_id)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(true)
    }

    async fn add_collection_items(
        &self,
        ctx: &Context<'_>,
        input: UpdateCollectionItemsInputType,
    ) -> async_graphql::Result<CollectionType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        let collection_id = parse_collection_id(&input.collection_id)?;
        let collection = api
            .app
            .add_collection_items_with_action(action, actor, collection_id, input.item_ids)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(collection.into())
    }

    async fn remove_collection_items(
        &self,
        ctx: &Context<'_>,
        input: UpdateCollectionItemsInputType,
    ) -> async_graphql::Result<CollectionType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        let collection_id = parse_collection_id(&input.collection_id)?;
        let collection = api
            .app
            .remove_collection_items_with_action(action, actor, collection_id, input.item_ids)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(collection.into())
    }
}

fn owner_user_id(
    actor: &volt_server_core::authz::model::ActorContext,
    owner_user_id: Option<String>,
) -> async_graphql::Result<UserId> {
    owner_user_id
        .map(|value| {
            value
                .parse::<UserId>()
                .map_err(|error| async_graphql::Error::new(error.to_string()))
        })
        .transpose()?
        .or_else(|| actor.user_id())
        .ok_or_else(|| async_graphql::Error::new("authenticated user required for collections"))
}

fn parse_collection_id(value: &str) -> async_graphql::Result<CollectionId> {
    value
        .parse::<CollectionId>()
        .map_err(|error| async_graphql::Error::new(error.to_string()))
}
