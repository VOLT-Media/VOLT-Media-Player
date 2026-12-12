use async_graphql::{Context, Object, Result};
use volt_model::identity::ids::{EpisodeId, LibraryId, MovieId, SeasonId, SeriesId};
use volt_model::library::MetadataExternalRef;
use volt_server_core::library::commands::{
    RemoveLibraryRoot, RenameLibraryRoot, RenameLibraryRootOutcome, UpdateEpisodeMetadata,
    UpdateLibraryRootCollectionType, UpdateLibraryRootCollectionTypeOutcome,
    UpdateLibraryRootEnabled, UpdateLibraryRootEnabledOutcome, UpdateLibraryRootPath,
    UpdateLibraryRootPathOutcome, UpdateMovieMetadata, UpdateSeasonMetadata, UpdateSeriesMetadata,
};

use crate::context::{app_context, request_action, request_actor};
use crate::library::types::{
    AddLibraryRootInput, EpisodeDetailType, LibraryRootType, LibraryScanReportType,
    MediaProbeReportType, MetadataExternalRefInput, MetadataResolutionReportType, MovieDetailType,
    RemoveLibraryRootInput, RenameLibraryRootInput, SeasonDetailType, SeriesDetailType,
    UpdateEpisodeMetadataInput, UpdateLibraryRootCollectionTypeInput,
    UpdateLibraryRootEnabledInput, UpdateLibraryRootPathInput, UpdateMovieMetadataInput,
    UpdateSeasonMetadataInput, UpdateSeriesMetadataInput,
};

#[derive(Default)]
pub struct LibraryMutation;

#[Object]
impl LibraryMutation {
    async fn add_library_youtube_video(
        &self,
        ctx: &Context<'_>,
        root_id: String,
        title: Option<String>,
        url: String,
    ) -> Result<crate::library::external_videos::ExternalVideoType> {
        let root_id = crate::library::external_videos::root_id(&root_id)?;
        app_context(ctx)
            .app
            .add_library_youtube_video(request_actor(ctx), root_id, title.as_deref().unwrap_or_default(), &url)
            .await
            .map(Into::into)
            .map_err(|error| async_graphql::Error::new(error.to_string()))
    }

    async fn remove_library_youtube_video(
        &self,
        ctx: &Context<'_>,
        root_id: String,
        video_id: String,
    ) -> Result<bool> {
        let root_id = crate::library::external_videos::root_id(&root_id)?;
        app_context(ctx).app.remove_library_youtube_video(request_actor(ctx), root_id, &video_id)
            .map_err(|error| async_graphql::Error::new(error.to_string()))
    }

    async fn configure_library_root(
        &self,
        ctx: &Context<'_>,
        input: crate::library::types::ConfigureLibraryRootInput,
    ) -> Result<LibraryRootType> {
        let id = input
            .id
            .as_deref()
            .map(crate::library::external_videos::root_id)
            .transpose()?;
        app_context(ctx)
            .app
            .configure_library_root(
                request_action(ctx),
                request_actor(ctx),
                volt_server_core::library::commands::ConfigureLibraryRoot {
                    id,
                    name: input.name,
                    paths: input.paths,
                    collection_type: input.collection_type,
                },
            )
            .map(Into::into)
            .map_err(|error| async_graphql::Error::new(error.to_string()))
    }

    async fn delete_library_root(&self, ctx: &Context<'_>, id: String) -> Result<bool> {
        let id = crate::library::external_videos::root_id(&id)?;
        app_context(ctx)
            .app
            .remove_library_root_by_id(request_action(ctx), request_actor(ctx), id)
            .map_err(|error| async_graphql::Error::new(error.to_string()))
    }

    async fn add_library_root(
        &self,
        ctx: &Context<'_>,
        input: AddLibraryRootInput,
    ) -> Result<LibraryRootType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let root = api
            .app
            .add_library_root_with_action(
                request_action(ctx),
                actor,
                volt_server_core::library::commands::AddLibraryRoot {
                    name: input.name,
                    path: input.path,
                    collection_type: input.collection_type,
                },
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;

        Ok(LibraryRootType::from(root))
    }

    async fn remove_library_root(
        &self,
        ctx: &Context<'_>,
        input: RemoveLibraryRootInput,
    ) -> Result<Option<LibraryRootType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let root = api
            .app
            .remove_library_root_by_name_with_action(
                request_action(ctx),
                actor,
                RemoveLibraryRoot { name: input.name },
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;

        Ok(root.map(LibraryRootType::from))
    }

    async fn rename_library_root(
        &self,
        ctx: &Context<'_>,
        input: RenameLibraryRootInput,
    ) -> Result<LibraryRootType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let outcome = api
            .app
            .rename_library_root_by_name_with_action(
                request_action(ctx),
                actor,
                RenameLibraryRoot {
                    name: input.name,
                    new_name: input.new_name,
                },
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;

        match outcome {
            RenameLibraryRootOutcome::Renamed(root) => Ok(root.into()),
            RenameLibraryRootOutcome::NotFound => {
                Err(async_graphql::Error::new("library root not found"))
            }
            RenameLibraryRootOutcome::Conflict => Err(async_graphql::Error::new(
                "library root name already exists",
            )),
        }
    }

    async fn update_library_root_path(
        &self,
        ctx: &Context<'_>,
        input: UpdateLibraryRootPathInput,
    ) -> Result<LibraryRootType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let outcome = api
            .app
            .update_library_root_path_by_name_with_action(
                request_action(ctx),
                actor,
                UpdateLibraryRootPath {
                    name: input.name,
                    path: input.path,
                },
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;

        match outcome {
            UpdateLibraryRootPathOutcome::Updated(root) => Ok(root.into()),
            UpdateLibraryRootPathOutcome::NotFound => {
                Err(async_graphql::Error::new("library root not found"))
            }
            UpdateLibraryRootPathOutcome::Conflict => Err(async_graphql::Error::new(
                "library root path already exists",
            )),
        }
    }

    async fn update_library_root_collection_type(
        &self,
        ctx: &Context<'_>,
        input: UpdateLibraryRootCollectionTypeInput,
    ) -> Result<LibraryRootType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let root_id = input
            .root_id
            .parse::<LibraryId>()
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        let outcome = api
            .app
            .update_library_root_collection_type_with_action(
                request_action(ctx),
                actor,
                UpdateLibraryRootCollectionType {
                    root_id,
                    collection_type: input.collection_type,
                },
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;

        match outcome {
            UpdateLibraryRootCollectionTypeOutcome::Updated(root) => Ok(root.into()),
            UpdateLibraryRootCollectionTypeOutcome::NotFound => {
                Err(async_graphql::Error::new("library root not found"))
            }
        }
    }

    async fn update_library_root_enabled(
        &self,
        ctx: &Context<'_>,
        input: UpdateLibraryRootEnabledInput,
    ) -> Result<LibraryRootType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let root_id = input
            .root_id
            .parse::<LibraryId>()
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        let outcome = api
            .app
            .update_library_root_enabled_with_action(
                request_action(ctx),
                actor,
                UpdateLibraryRootEnabled {
                    root_id,
                    enabled: input.enabled,
                },
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;

        match outcome {
            UpdateLibraryRootEnabledOutcome::Updated(root) => Ok(root.into()),
            UpdateLibraryRootEnabledOutcome::NotFound => {
                Err(async_graphql::Error::new("library root not found"))
            }
        }
    }

    async fn scan_library_root(
        &self,
        ctx: &Context<'_>,
        root_id: String,
    ) -> Result<LibraryScanReportType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let root_id = root_id
            .parse::<volt_model::identity::ids::LibraryId>()
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        let report = api
            .app
            .scan_library_root_with_action(request_action(ctx), actor, root_id)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(report.into())
    }

    async fn probe_pending_library_sources(
        &self,
        ctx: &Context<'_>,
        limit: Option<u32>,
    ) -> Result<MediaProbeReportType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let report = api
            .app
            .probe_pending_library_sources_with_action(
                request_action(ctx),
                actor,
                limit.unwrap_or(64),
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(report.into())
    }

    async fn resolve_pending_library_metadata(
        &self,
        ctx: &Context<'_>,
        limit: Option<u32>,
    ) -> Result<MetadataResolutionReportType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let report = api
            .app
            .resolve_pending_library_metadata_with_action(
                request_action(ctx),
                actor,
                limit.unwrap_or(64),
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(report.into())
    }

    async fn update_movie_metadata(
        &self,
        ctx: &Context<'_>,
        movie_id: String,
        input: UpdateMovieMetadataInput,
    ) -> Result<MovieDetailType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let movie_id = movie_id
            .parse::<MovieId>()
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        let detail = api
            .app
            .update_movie_metadata_with_action(
                request_action(ctx),
                actor,
                movie_id,
                UpdateMovieMetadata {
                    title: input.title,
                    sort_title: input.sort_title,
                    summary: input.summary,
                    release_year: input.release_year,
                    genres: input.genres,
                    external_refs: metadata_external_refs(input.external_refs),
                },
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?
            .ok_or_else(|| async_graphql::Error::new("movie not found"))?;
        Ok(detail.into())
    }

    async fn update_series_metadata(
        &self,
        ctx: &Context<'_>,
        series_id: String,
        input: UpdateSeriesMetadataInput,
    ) -> Result<SeriesDetailType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let series_id = series_id
            .parse::<SeriesId>()
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        let detail = api
            .app
            .update_series_metadata_with_action(
                request_action(ctx),
                actor,
                series_id,
                UpdateSeriesMetadata {
                    title: input.title,
                    sort_title: input.sort_title,
                    summary: input.summary,
                    release_year: input.release_year,
                    first_aired_on: input.first_aired_on,
                    image_url: input.image_url,
                    external_refs: metadata_external_refs(input.external_refs),
                },
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?
            .ok_or_else(|| async_graphql::Error::new("series not found"))?;
        Ok(detail.into())
    }

    async fn update_season_metadata(
        &self,
        ctx: &Context<'_>,
        season_id: String,
        input: UpdateSeasonMetadataInput,
    ) -> Result<SeasonDetailType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let season_id = season_id
            .parse::<SeasonId>()
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        let detail = api
            .app
            .update_season_metadata_with_action(
                request_action(ctx),
                actor,
                season_id,
                UpdateSeasonMetadata {
                    title: input.title,
                    season_number: input.season_number,
                    external_refs: metadata_external_refs(input.external_refs),
                },
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?
            .ok_or_else(|| async_graphql::Error::new("season not found"))?;
        Ok(detail.into())
    }

    async fn update_episode_metadata(
        &self,
        ctx: &Context<'_>,
        episode_id: String,
        input: UpdateEpisodeMetadataInput,
    ) -> Result<EpisodeDetailType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let episode_id = episode_id
            .parse::<EpisodeId>()
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        let detail = api
            .app
            .update_episode_metadata_with_action(
                request_action(ctx),
                actor,
                episode_id,
                UpdateEpisodeMetadata {
                    title: input.title,
                    summary: input.summary,
                    season_number: input.season_number,
                    episode_number: input.episode_number,
                    aired_on: input.aired_on,
                    external_refs: metadata_external_refs(input.external_refs),
                },
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?
            .ok_or_else(|| async_graphql::Error::new("episode not found"))?;
        Ok(detail.into())
    }
}

fn metadata_external_refs(input: Vec<MetadataExternalRefInput>) -> Vec<MetadataExternalRef> {
    input
        .into_iter()
        .map(|reference| MetadataExternalRef {
            namespace: reference.namespace,
            value: reference.value,
        })
        .collect()
}
