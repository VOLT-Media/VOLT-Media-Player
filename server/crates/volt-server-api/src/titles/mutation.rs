use async_graphql::{Context, Object, Result};
use volt_server_core::app::TitleDetailsUpdate;

use super::blocking;
use super::types::{
    AdminTitleType, ArtworkSlotType, MetadataSourcesType, TitleReferenceInput,
    UpdateTitleDetailsInput,
};

#[derive(Default)]
pub struct TitlesMutation;

#[Object]
impl TitlesMutation {
    /// Matches a title with a search result, or with nothing when `reference` is null.
    async fn match_title(
        &self,
        ctx: &Context<'_>,
        id: String,
        reference: Option<TitleReferenceInput>,
    ) -> Result<AdminTitleType> {
        blocking(ctx, move |app, action, actor| {
            app.match_title(&action, &actor, &id, reference.map(Into::into))
        })
        .await
        .map(Into::into)
    }

    /// Forgets the chosen match and edits, and matches the title automatically again.
    async fn reset_title_match(&self, ctx: &Context<'_>, id: String) -> Result<AdminTitleType> {
        blocking(ctx, move |app, action, actor| {
            app.reset_title_match(&action, &actor, &id)
        })
        .await
        .map(Into::into)
    }

    /// Uses one of the pictures from `titleArtworkOptions`.
    async fn set_title_artwork(
        &self,
        ctx: &Context<'_>,
        id: String,
        slot: ArtworkSlotType,
        url: String,
    ) -> Result<AdminTitleType> {
        blocking(ctx, move |app, action, actor| {
            app.set_title_artwork(&action, &actor, &id, slot.into(), &url)
        })
        .await
        .map(Into::into)
    }

    async fn reset_title_artwork(&self, ctx: &Context<'_>, id: String) -> Result<AdminTitleType> {
        blocking(ctx, move |app, action, actor| {
            app.reset_title_artwork(&action, &actor, &id)
        })
        .await
        .map(Into::into)
    }

    async fn update_title_details(
        &self,
        ctx: &Context<'_>,
        id: String,
        input: UpdateTitleDetailsInput,
    ) -> Result<AdminTitleType> {
        let update = TitleDetailsUpdate {
            title: input.title,
            sort_title: input.sort_title,
            summary: input.summary,
            year: input.year,
            genres: input.genres,
        };
        blocking(ctx, move |app, action, actor| {
            app.update_title_details(&action, &actor, &id, update)
        })
        .await
        .map(Into::into)
    }

    /// Saves the server's TMDB key after checking it. Null removes it.
    async fn set_tmdb_api_key(
        &self,
        ctx: &Context<'_>,
        key: Option<String>,
    ) -> Result<MetadataSourcesType> {
        blocking(ctx, move |app, action, actor| {
            app.set_tmdb_api_key(&action, &actor, key.as_deref())
        })
        .await
        .map(Into::into)
    }
}
