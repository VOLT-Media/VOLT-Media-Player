use async_graphql::{Context, Error, Object, Result};
use volt_server_core::metadata::title_store::AdminTitleFilter;

use super::blocking;
use super::types::{
    AdminTitlePageType, AdminTitleType, AdminTitlesInput, ArtworkOptionType, MetadataSourcesType,
    PersonMatchType, PersonType, TitleCreditType, TitleMatchType,
};

const MAX_PAGE: u32 = 200;
const MAX_PEOPLE_FOUND: u32 = 20;

#[derive(Default)]
pub struct TitlesQuery;

#[Object]
impl TitlesQuery {
    /// Films and shows in the libraries the caller manages.
    async fn admin_titles(
        &self,
        ctx: &Context<'_>,
        input: AdminTitlesInput,
    ) -> Result<AdminTitlePageType> {
        let library_ids = input
            .library_id
            .map(|id| id.parse())
            .transpose()
            .map_err(|_| Error::new("Unknown library."))?
            .into_iter()
            .collect();
        let filter = AdminTitleFilter {
            search: input.search,
            library_ids,
            kind: input.kind.map(Into::into),
            needs_match: input.needs_match,
            limit: input.limit.clamp(1, MAX_PAGE),
            offset: input.offset,
        };
        blocking(ctx, move |app, _, actor| app.admin_titles(&actor, filter))
            .await
            .map(Into::into)
    }

    async fn admin_title(&self, ctx: &Context<'_>, id: String) -> Result<AdminTitleType> {
        blocking(ctx, move |app, _, actor| app.admin_title(&actor, &id))
            .await
            .map(Into::into)
    }

    /// Search results to match a title with. `query` may also be an id or a page address.
    async fn search_title_matches(
        &self,
        ctx: &Context<'_>,
        id: String,
        query: String,
        year: Option<u16>,
    ) -> Result<Vec<TitleMatchType>> {
        let found = blocking(ctx, move |app, _, actor| {
            app.search_title_matches(&actor, &id, &query, year)
        })
        .await?;
        Ok(found.into_iter().map(Into::into).collect())
    }

    async fn title_artwork_options(
        &self,
        ctx: &Context<'_>,
        id: String,
    ) -> Result<Vec<ArtworkOptionType>> {
        let options = blocking(ctx, move |app, _, actor| {
            app.title_artwork_options(&actor, &id)
        })
        .await?;
        Ok(options.into_iter().map(Into::into).collect())
    }

    async fn metadata_sources(&self, ctx: &Context<'_>) -> Result<MetadataSourcesType> {
        blocking(ctx, |app, _, actor| app.metadata_sources(&actor))
            .await
            .map(Into::into)
    }

    /// The cast and crew of a film or show. An episode's id gives its show's.
    async fn title_credits(
        &self,
        ctx: &Context<'_>,
        item_id: String,
    ) -> Result<Vec<TitleCreditType>> {
        let credits = blocking(ctx, move |app, _, actor| {
            app.title_credits(&actor, &item_id)
        })
        .await?;
        Ok(credits.into_iter().map(Into::into).collect())
    }

    /// Cast and crew of titles the caller may watch, by name.
    async fn search_people(
        &self,
        ctx: &Context<'_>,
        query: String,
        limit: Option<u32>,
    ) -> Result<Vec<PersonMatchType>> {
        let limit = limit.unwrap_or(MAX_PEOPLE_FOUND).min(MAX_PEOPLE_FOUND) as usize;
        let people = blocking(ctx, move |app, _, actor| {
            app.search_people(&actor, &query, limit)
        })
        .await?;
        Ok(people.into_iter().map(Into::into).collect())
    }

    /// A person with their titles the caller may watch.
    async fn person(&self, ctx: &Context<'_>, id: String) -> Result<Option<PersonType>> {
        let person = blocking(ctx, move |app, _, actor| app.person(&actor, &id)).await?;
        Ok(person.map(Into::into))
    }
}
