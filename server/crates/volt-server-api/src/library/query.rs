use async_graphql::{Context, Object, Result};
use volt_model::identity::ids::{MovieId, SeriesId};
use volt_server_core::app::{DEFAULT_EVENT_HISTORY_LIMIT, MAX_EVENT_HISTORY_LIMIT};

use crate::audit::types::ConnectionPageInput;
use crate::context::{app_context, request_actor};
use crate::library::subscription::{
    LibraryEventFilter, library_event_from_envelope, validate_library_event_filter,
};
use crate::library::types::{
    IngestCandidateConnectionType, LibraryEventHistoryInputType, LibraryEventType,
    LibraryIngestCandidateFilterInput, LibraryRootPipelineSummaryType, LibraryRootType,
    MovieConnectionType, MovieDetailType, PlayerHomeType, PlayerLibraryIndexEntryType,
    PlayerLibraryPageType, PlayerLibraryType, PlayerPlayableType, PlayerSearchResultsType,
    PlayerSeasonDetailType, PlayerTitleCardType, PlayerTitleDetailType,
    SeriesConnectionType, SeriesDetailType, parse_ingest_candidates_page_input,
    parse_library_browse_page_input,
};
use crate::titles::blocking;

/// More than any screen shows, and few enough to answer quickly.
const MAX_LIBRARY_TITLES: usize = 200;

#[derive(Default)]
pub struct LibraryQuery;

#[Object]
impl LibraryQuery {
    async fn library_music_tracks(&self, ctx: &Context<'_>, root_id: String) -> Result<Vec<crate::music::InventoryTrack>> {
        crate::music::inventory(ctx, root_id).await
    }

    async fn music_albums(&self, ctx: &Context<'_>) -> Result<Vec<crate::music::Album>> {
        crate::music::albums(ctx).await
    }

    async fn library_event_history(
        &self,
        ctx: &Context<'_>,
        input: Option<LibraryEventHistoryInputType>,
    ) -> Result<Vec<LibraryEventType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let (after_sequence, limit, filter) = library_history_parts(input)?;
        let visible_root_ids = validate_library_event_filter(&api.app, actor, &filter)?;
        let events = api
            .app
            .library_event_history(actor, after_sequence, limit)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;

        Ok(events
            .into_iter()
            .filter_map(|event| {
                library_event_from_envelope(
                    &api.app,
                    actor,
                    filter,
                    visible_root_ids.as_slice(),
                    event,
                )
            })
            .collect())
    }

    async fn library_external_videos(
        &self,
        ctx: &Context<'_>,
        root_id: String,
    ) -> Result<Vec<crate::library::external_videos::ExternalVideoType>> {
        crate::library::external_videos::list(ctx, &root_id)
    }

    async fn library_roots(&self, ctx: &Context<'_>) -> Result<Vec<LibraryRootType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let roots = api
            .app
            .library_roots(actor)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(roots.into_iter().map(LibraryRootType::from).collect())
    }

    async fn library_ingest_candidates(
        &self,
        ctx: &Context<'_>,
        root_id: Option<String>,
        filter: Option<LibraryIngestCandidateFilterInput>,
        page: Option<ConnectionPageInput>,
    ) -> Result<IngestCandidateConnectionType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let parsed_root_id = root_id
            .as_deref()
            .map(str::parse::<volt_model::identity::ids::LibraryId>)
            .transpose()
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        let candidates = api
            .app
            .library_ingest_candidates_page_filtered(
                actor,
                parsed_root_id,
                &filter.map(Into::into).unwrap_or_default(),
                parse_ingest_candidates_page_input(page)?,
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(candidates.into())
    }

    async fn library_root_pipeline_summaries(
        &self,
        ctx: &Context<'_>,
    ) -> Result<Vec<LibraryRootPipelineSummaryType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let summaries = api
            .app
            .library_root_pipeline_summaries(actor)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(summaries.into_iter().map(Into::into).collect())
    }

    async fn movies(
        &self,
        ctx: &Context<'_>,
        page: Option<ConnectionPageInput>,
    ) -> Result<MovieConnectionType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let movies = api
            .app
            .movies(actor, parse_library_browse_page_input(page)?)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(movies.into())
    }

    async fn movie(&self, ctx: &Context<'_>, id: String) -> Result<Option<MovieDetailType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let movie_id = id
            .parse::<MovieId>()
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        let movie = api
            .app
            .movie(actor, movie_id)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(movie.map(Into::into))
    }

    async fn series_list(
        &self,
        ctx: &Context<'_>,
        page: Option<ConnectionPageInput>,
    ) -> Result<SeriesConnectionType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let series = api
            .app
            .series_list(actor, parse_library_browse_page_input(page)?)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(series.into())
    }

    async fn series_detail(
        &self,
        ctx: &Context<'_>,
        id: String,
    ) -> Result<Option<SeriesDetailType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let series_id = id
            .parse::<SeriesId>()
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        let series = api
            .app
            .series_detail(actor, series_id)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(series.map(Into::into))
    }

    async fn player_libraries(&self, ctx: &Context<'_>) -> Result<Vec<PlayerLibraryType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let libraries = api
            .app
            .player_libraries(actor)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(libraries.into_iter().map(Into::into).collect())
    }

    async fn player_home(&self, ctx: &Context<'_>) -> Result<PlayerHomeType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let home = api
            .app
            .player_home(actor)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(home.into())
    }

    async fn player_library(
        &self,
        ctx: &Context<'_>,
        slug: String,
        page: Option<ConnectionPageInput>,
    ) -> Result<Option<PlayerLibraryPageType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let library = api
            .app
            .player_library(actor, slug.trim(), parse_library_browse_page_input(page)?)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(library.map(Into::into))
    }

    /// Every title of a library with what is needed to sort and filter it. Null when there is
    /// no such library.
    async fn player_library_index(
        &self,
        ctx: &Context<'_>,
        slug: String,
    ) -> Result<Option<Vec<PlayerLibraryIndexEntryType>>> {
        let entries = blocking(ctx, move |app, _, actor| {
            app.player_library_index(&actor, slug.trim())
        })
        .await?;
        Ok(entries.map(|entries| entries.into_iter().map(Into::into).collect()))
    }

    /// The cards of chosen titles of a library, in the order given.
    async fn player_library_titles(
        &self,
        ctx: &Context<'_>,
        slug: String,
        title_refs: Vec<String>,
    ) -> Result<Vec<PlayerTitleCardType>> {
        if title_refs.len() > MAX_LIBRARY_TITLES {
            return Err(async_graphql::Error::new(format!(
                "at most {MAX_LIBRARY_TITLES} titles can be read at once"
            )));
        }
        let cards = blocking(ctx, move |app, _, actor| {
            app.player_library_titles(&actor, slug.trim(), &title_refs)
        })
        .await?;
        Ok(cards.into_iter().map(Into::into).collect())
    }

    async fn player_search(
        &self,
        ctx: &Context<'_>,
        query: String,
        page: Option<ConnectionPageInput>,
        favorites_only: Option<bool>,
    ) -> Result<PlayerSearchResultsType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let results = api
            .app
            .player_search_filtered(actor, query.trim(), parse_library_browse_page_input(page)?, favorites_only.unwrap_or(false))
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(results.into())
    }

    async fn player_title(
        &self,
        ctx: &Context<'_>,
        library_slug: String,
        title_slug: String,
    ) -> Result<Option<PlayerTitleDetailType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let title = api
            .app
            .player_title(actor, library_slug.trim(), title_slug.trim())
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(title.map(|title| {
            let mut metadata = volt_server_core::metadata::artwork_cache::presentation(api.app.config(), title.poster_url.as_deref());
            let expected_year = title.subtitle.as_deref().and_then(|year| year.parse::<u64>().ok());
            if metadata["logoSelection"]["title"].as_str() != Some(title.title.as_str())
                || expected_year.is_some_and(|year| metadata["logoSelection"]["year"].as_u64() != Some(year)) {
                metadata["logoUrl"] = serde_json::Value::Null;
            }
            // In `metadata` so older players and servers keep understanding each other.
            metadata["mediaInfo"] = serde_json::json!(title.media_info);
            let mut result: PlayerTitleDetailType = title.into();
            result.metadata = async_graphql::Json(metadata);
            result
        }))
    }

    async fn player_season(
        &self,
        ctx: &Context<'_>,
        library_slug: String,
        title_slug: String,
        season_slug: String,
    ) -> Result<Option<PlayerSeasonDetailType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let season = api
            .app
            .player_season(
                actor,
                library_slug.trim(),
                title_slug.trim(),
                season_slug.trim(),
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(season.map(|season| {
            let metadata = volt_server_core::metadata::artwork_cache::presentation(api.app.config(), season.poster_url.as_deref());
            let mut result: PlayerSeasonDetailType = season.into();
            for episode in &mut result.episodes {
                episode.image_url = metadata["episodes"][format!("{}:{}", result.season_number, episode.episode_number)]
                    .as_str().map(str::to_string).or_else(|| Some(format!("/artwork/local/episode/{}", episode.episode_id)));
            }
            result
        }))
    }

    async fn playable_for_watch(
        &self,
        ctx: &Context<'_>,
        playable_ref: String,
    ) -> Result<Option<PlayerPlayableType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let playable = api
            .app
            .player_playable(actor, playable_ref.trim())
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(playable.map(Into::into))
    }
}

fn library_history_parts(
    input: Option<LibraryEventHistoryInputType>,
) -> Result<(u64, u32, LibraryEventFilter)> {
    let input = input.unwrap_or_default();
    let limit = input.limit.unwrap_or(DEFAULT_EVENT_HISTORY_LIMIT as i32);
    if limit <= 0 {
        return Err(async_graphql::Error::new(
            "event history limit must be positive",
        ));
    }
    let limit = u32::try_from(limit)
        .map_err(|_| async_graphql::Error::new("event history limit is too large"))?;
    if limit > MAX_EVENT_HISTORY_LIMIT {
        return Err(async_graphql::Error::new(format!(
            "event history limit must be at most {MAX_EVENT_HISTORY_LIMIT}"
        )));
    }
    let filter = LibraryEventFilter::from_input(input.filter)?;
    Ok((input.after_sequence.unwrap_or_default().0, limit, filter))
}
