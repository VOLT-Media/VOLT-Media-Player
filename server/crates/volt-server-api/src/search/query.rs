use async_graphql::{Context, Object};

use crate::context::{app_context, request_actor};
use crate::search::types::{SearchInputType, SearchResultType, SearchStatusType};

#[derive(Default)]
pub struct SearchQuery;

#[Object]
impl SearchQuery {
    async fn search(
        &self,
        ctx: &Context<'_>,
        input: SearchInputType,
    ) -> async_graphql::Result<SearchResultType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        api.app
            .search(actor, input.try_into()?)
            .await
            .map(SearchResultType::from)
            .map_err(|error| async_graphql::Error::new(error.to_string()))
    }

    async fn search_status(&self, ctx: &Context<'_>) -> async_graphql::Result<SearchStatusType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        api.app
            .search_status(actor)
            .map(SearchStatusType::from)
            .map_err(|error| async_graphql::Error::new(error.to_string()))
    }
}
