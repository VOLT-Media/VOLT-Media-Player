use async_graphql::{Context, Object, Result};

use crate::artwork::types::PrimaryArtworkType;
use crate::context::{app_context, request_action, request_actor};

#[derive(Default)]
pub struct ArtworkMutation;

#[Object]
impl ArtworkMutation {
    async fn clear_primary_artwork(
        &self,
        ctx: &Context<'_>,
        item_id: String,
    ) -> Result<Option<PrimaryArtworkType>> {
        let item_id = item_id.trim();
        if item_id.is_empty() {
            return Err(async_graphql::Error::new("item id is required"));
        }
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let Some(()) = api
            .app
            .delete_library_item_primary_image_with_action(request_action(ctx), actor, item_id)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?
        else {
            return Ok(None);
        };
        let artwork = api
            .app
            .library_item_primary_artwork(actor, item_id)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(artwork.map(Into::into))
    }
}
