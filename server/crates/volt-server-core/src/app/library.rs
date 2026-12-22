use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use volt_model::artwork::PRIMARY_ARTWORK_UPDATED_TOPIC;
use volt_model::common::time::TimestampMs;
use volt_model::events::envelope::EventEnvelope;
use volt_model::identity::ids::{EpisodeId, LibraryId, MovieId, SeasonId, SeriesId};
use volt_model::library::{
    LIBRARY_EPISODE_METADATA_UPDATED_TOPIC, LIBRARY_METADATA_RESOLVED_TOPIC,
    LIBRARY_MOVIE_METADATA_UPDATED_TOPIC, LIBRARY_ROOT_ADDED_TOPIC,
    LIBRARY_ROOT_COLLECTION_TYPE_UPDATED_TOPIC, LIBRARY_ROOT_ENABLED_UPDATED_TOPIC,
    LIBRARY_ROOT_PATH_UPDATED_TOPIC, LIBRARY_ROOT_REMOVED_TOPIC, LIBRARY_ROOT_RENAMED_TOPIC,
    LIBRARY_ROOT_SCANNED_TOPIC, LIBRARY_SEASON_METADATA_UPDATED_TOPIC,
    LIBRARY_SEEK_ARTIFACTS_DERIVED_TOPIC, LIBRARY_SERIES_METADATA_UPDATED_TOPIC,
    LIBRARY_SOURCES_PROBED_TOPIC, LIBRARY_SUBTITLE_ARTIFACT_DELETED_TOPIC,
    LIBRARY_SUBTITLE_ARTIFACT_UPLOADED_TOPIC, LIBRARY_SUBTITLE_ARTIFACTS_DERIVED_TOPIC,
    LIBRARY_TRICKPLAY_ARTIFACTS_DERIVED_TOPIC, MediaSourceTechnicalDetails,
};

use crate::audit::model::{ActionContext, AuditActorRef};
use crate::authz::model::ActorContext;
use crate::library::commands::{
    UpdateEpisodeMetadata, UpdateMovieMetadata, UpdateSeasonMetadata, UpdateSeriesMetadata,
};
use crate::library::model::{
    EpisodeDetail, LibraryItemPrimaryArtwork, MovieDetail, PrimaryArtworkSource,
    PrimaryArtworkStatus, SeasonDetail, SeriesDetail,
};
use crate::library::repository::LibraryRepository;
use crate::personalization::model::PersonalizedItemKind;

use super::{App, MAX_EVENT_HISTORY_LIMIT};

const LIBRARY_EVENT_TOPICS: [&str; 18] = [
    LIBRARY_ROOT_ADDED_TOPIC,
    LIBRARY_ROOT_REMOVED_TOPIC,
    LIBRARY_ROOT_RENAMED_TOPIC,
    LIBRARY_ROOT_PATH_UPDATED_TOPIC,
    LIBRARY_ROOT_COLLECTION_TYPE_UPDATED_TOPIC,
    LIBRARY_ROOT_ENABLED_UPDATED_TOPIC,
    LIBRARY_ROOT_SCANNED_TOPIC,
    LIBRARY_SOURCES_PROBED_TOPIC,
    LIBRARY_METADATA_RESOLVED_TOPIC,
    LIBRARY_SUBTITLE_ARTIFACTS_DERIVED_TOPIC,
    LIBRARY_SUBTITLE_ARTIFACT_UPLOADED_TOPIC,
    LIBRARY_SUBTITLE_ARTIFACT_DELETED_TOPIC,
    LIBRARY_SEEK_ARTIFACTS_DERIVED_TOPIC,
    LIBRARY_TRICKPLAY_ARTIFACTS_DERIVED_TOPIC,
    LIBRARY_MOVIE_METADATA_UPDATED_TOPIC,
    LIBRARY_SERIES_METADATA_UPDATED_TOPIC,
    LIBRARY_SEASON_METADATA_UPDATED_TOPIC,
    LIBRARY_EPISODE_METADATA_UPDATED_TOPIC,
];

const PRIMARY_ARTWORK_EVENT_TOPICS: [&str; 1] = [PRIMARY_ARTWORK_UPDATED_TOPIC];

#[derive(Debug)]
pub struct LibraryItemPrimaryImageAsset {
    pub contents: Vec<u8>,
    pub content_type: &'static str,
}

impl App {
    pub fn library_event_history(
        &self,
        actor: &ActorContext,
        after_sequence: u64,
        limit: u32,
    ) -> Result<Vec<EventEnvelope>> {
        if !actor.is_system && !actor.is_authenticated() {
            bail!("authenticated actor required for library events");
        }
        if limit == 0 {
            bail!("event history limit must be positive");
        }
        if limit > MAX_EVENT_HISTORY_LIMIT {
            bail!("event history limit must be at most {MAX_EVENT_HISTORY_LIMIT}");
        }
        self.datastore.event_log_store().list_events_after_topics(
            after_sequence,
            &LIBRARY_EVENT_TOPICS,
            limit,
        )
    }

    pub fn primary_artwork_event_history(
        &self,
        actor: &ActorContext,
        after_sequence: u64,
        limit: u32,
    ) -> Result<Vec<EventEnvelope>> {
        if !actor.is_system && !actor.is_authenticated() {
            bail!("authenticated actor required for artwork events");
        }
        if limit == 0 {
            bail!("event history limit must be positive");
        }
        if limit > MAX_EVENT_HISTORY_LIMIT {
            bail!("event history limit must be at most {MAX_EVENT_HISTORY_LIMIT}");
        }
        self.datastore.event_log_store().list_events_after_topics(
            after_sequence,
            &PRIMARY_ARTWORK_EVENT_TOPICS,
            limit,
        )
    }

    pub fn library_studios(&self, actor: &ActorContext) -> Result<Vec<String>> {
        self.library_studios_for_parent(actor, None)
    }

    pub fn library_studios_for_parent(
        &self,
        actor: &ActorContext,
        parent_id: Option<LibraryId>,
    ) -> Result<Vec<String>> {
        let roots = self.library_roots(actor)?;
        let root_ids = roots
            .iter()
            .map(|root| root.id)
            .filter(|root_id| parent_id.is_none_or(|parent_id| parent_id == *root_id))
            .collect::<Vec<_>>();
        // `visible_movies` applies the profile's viewing rule, so restricted titles
        // never contribute facet names.
        let mut studios = self
            .library_for_actor(actor)?
            .visible_movies(&root_ids)?
            .into_iter()
            .filter_map(|movie| movie.studio)
            .filter_map(|studio| {
                let trimmed = studio.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_string())
            })
            .collect::<Vec<_>>();
        studios.sort_by_key(|studio| studio.to_lowercase());
        studios.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
        Ok(studios)
    }

    pub fn library_genres(&self, actor: &ActorContext) -> Result<Vec<String>> {
        self.library_genres_for_parent(actor, None)
    }

    pub fn library_genres_for_parent(
        &self,
        actor: &ActorContext,
        parent_id: Option<LibraryId>,
    ) -> Result<Vec<String>> {
        let roots = self.library_roots(actor)?;
        let root_ids = roots
            .iter()
            .map(|root| root.id)
            .filter(|root_id| parent_id.is_none_or(|parent_id| parent_id == *root_id))
            .collect::<Vec<_>>();
        let library = self.library_for_actor(actor)?;
        let mut genres = if library.is_age_restricted() {
            let repository = self.library.repository();
            let mut genres = Vec::new();
            for movie in library.visible_movies(&root_ids)? {
                if movie.metadata_complete {
                    genres.extend(repository.list_genres_for_movie(movie.id)?);
                }
            }
            genres
        } else {
            self.library.repository().list_movie_genres(&root_ids)?
        };
        genres.sort_by_key(|genre| genre.to_lowercase());
        genres.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
        Ok(genres)
    }

    pub fn library_media_stream_languages(
        &self,
        actor: &ActorContext,
        parent_id: Option<LibraryId>,
    ) -> Result<(Vec<String>, Vec<String>)> {
        let roots = self.library_roots(actor)?;
        let root_ids = roots
            .iter()
            .map(|root| root.id)
            .filter(|root_id| parent_id.is_none_or(|parent_id| parent_id == *root_id))
            .collect::<Vec<_>>();
        let repository = self.library.repository();
        let mut audio_languages = BTreeSet::new();
        let mut subtitle_languages = BTreeSet::new();
        let mut collect_source = |technical_details_json: Option<&str>| -> Result<()> {
            let Some(technical_details_json) = technical_details_json else {
                return Ok(());
            };
            let details =
                serde_json::from_str::<MediaSourceTechnicalDetails>(technical_details_json)?;
            audio_languages.extend(
                details
                    .audio_tracks
                    .iter()
                    .filter_map(|track| normalized_language(track.language.as_deref())),
            );
            subtitle_languages.extend(
                details
                    .subtitle_tracks
                    .iter()
                    .filter_map(|track| normalized_language(track.language.as_deref())),
            );
            Ok(())
        };

        let library = self.library_for_actor(actor)?;
        for movie in library.visible_movies(&root_ids)? {
            for source in repository.list_media_sources_for_movie(movie.id)? {
                collect_source(source.technical_details_json.as_deref())?;
            }
        }
        for series in library.visible_series(&root_ids)? {
            for episode in repository.list_episodes_for_series(series.id)? {
                for source in repository.list_media_sources_for_episode(episode.id)? {
                    collect_source(source.technical_details_json.as_deref())?;
                }
            }
        }

        Ok((
            audio_languages.into_iter().collect(),
            subtitle_languages.into_iter().collect(),
        ))
    }

    pub fn update_movie_metadata(
        &self,
        actor: &ActorContext,
        movie_id: MovieId,
        update: UpdateMovieMetadata,
    ) -> Result<Option<MovieDetail>> {
        let action_context = self.system_action_context();
        self.update_movie_metadata_with_action(&action_context, actor, movie_id, update)
    }

    pub fn update_movie_metadata_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        movie_id: MovieId,
        update: UpdateMovieMetadata,
    ) -> Result<Option<MovieDetail>> {
        let Some(movie) = self.library.repository().get_movie(movie_id)? else {
            return Ok(None);
        };
        self.ensure_authorized(
            action_context,
            actor,
            "update_movie_metadata",
            self.authz
                .can_manage_library_metadata(actor, movie.library_root_id),
        )?;
        let Some(commit) = self.library.update_movie_metadata_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            movie_id,
            update,
        )?
        else {
            return Ok(None);
        };
        self.publish_action_commit(&commit)?;
        Ok(Some(commit.value))
    }

    pub fn update_series_metadata(
        &self,
        actor: &ActorContext,
        series_id: SeriesId,
        update: UpdateSeriesMetadata,
    ) -> Result<Option<SeriesDetail>> {
        let action_context = self.system_action_context();
        self.update_series_metadata_with_action(&action_context, actor, series_id, update)
    }

    pub fn update_series_metadata_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        series_id: SeriesId,
        update: UpdateSeriesMetadata,
    ) -> Result<Option<SeriesDetail>> {
        let Some(series) = self.library.repository().get_series(series_id)? else {
            return Ok(None);
        };
        self.ensure_authorized(
            action_context,
            actor,
            "update_series_metadata",
            self.authz
                .can_manage_library_metadata(actor, series.library_root_id),
        )?;
        let Some(commit) = self.library.update_series_metadata_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            series_id,
            update,
        )?
        else {
            return Ok(None);
        };
        self.publish_action_commit(&commit)?;
        Ok(Some(commit.value))
    }

    pub fn update_season_metadata(
        &self,
        actor: &ActorContext,
        season_id: SeasonId,
        update: UpdateSeasonMetadata,
    ) -> Result<Option<SeriesDetail>> {
        let action_context = self.system_action_context();
        let Some(season) =
            self.update_season_metadata_with_action(&action_context, actor, season_id, update)?
        else {
            return Ok(None);
        };
        self.library.series_detail(season.series_id)
    }

    pub fn update_season_metadata_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        season_id: SeasonId,
        update: UpdateSeasonMetadata,
    ) -> Result<Option<SeasonDetail>> {
        let Some(season) = self.library.repository().get_season(season_id)? else {
            return Ok(None);
        };
        let Some(series) = self.library.repository().get_series(season.series_id)? else {
            return Ok(None);
        };
        self.ensure_authorized(
            action_context,
            actor,
            "update_season_metadata",
            self.authz
                .can_manage_library_metadata(actor, series.library_root_id),
        )?;
        let Some(commit) = self.library.update_season_metadata_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            season_id,
            update,
        )?
        else {
            return Ok(None);
        };
        self.publish_action_commit(&commit)?;
        Ok(Some(commit.value))
    }

    pub fn update_episode_metadata(
        &self,
        actor: &ActorContext,
        episode_id: EpisodeId,
        update: UpdateEpisodeMetadata,
    ) -> Result<Option<EpisodeDetail>> {
        let action_context = self.system_action_context();
        self.update_episode_metadata_with_action(&action_context, actor, episode_id, update)
    }

    pub fn update_episode_metadata_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        episode_id: EpisodeId,
        update: UpdateEpisodeMetadata,
    ) -> Result<Option<EpisodeDetail>> {
        let Some(episode) = self.library.repository().get_episode(episode_id)? else {
            return Ok(None);
        };
        let Some(series) = self.library.repository().get_series(episode.series_id)? else {
            return Ok(None);
        };
        self.ensure_authorized(
            action_context,
            actor,
            "update_episode_metadata",
            self.authz
                .can_manage_library_metadata(actor, series.library_root_id),
        )?;
        let Some(commit) = self.library.update_episode_metadata_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            episode_id,
            update,
        )?
        else {
            return Ok(None);
        };
        self.publish_action_commit(&commit)?;
        Ok(Some(commit.value))
    }

    pub fn save_library_item_primary_image(
        &self,
        actor: &ActorContext,
        item_id: &str,
        content_type: &str,
        encoded_contents: &[u8],
    ) -> Result<Option<()>> {
        let action_context = self.system_action_context();
        self.save_library_item_primary_image_with_action(
            &action_context,
            actor,
            item_id,
            content_type,
            encoded_contents,
        )
    }

    pub fn save_library_item_primary_image_bytes(
        &self,
        actor: &ActorContext,
        item_id: &str,
        content_type: &str,
        contents: &[u8],
    ) -> Result<Option<()>> {
        let action_context = self.system_action_context();
        self.save_library_item_primary_image_bytes_with_action(
            &action_context,
            actor,
            item_id,
            content_type,
            contents,
        )
    }

    pub fn save_library_item_primary_image_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        item_id: &str,
        content_type: &str,
        encoded_contents: &[u8],
    ) -> Result<Option<()>> {
        let contents = decode_base64_image(encoded_contents)
            .ok_or_else(|| anyhow::anyhow!("invalid base64 image data"))?;
        self.save_library_item_primary_image_bytes_with_action(
            action_context,
            actor,
            item_id,
            content_type,
            &contents,
        )
    }

    pub fn save_library_item_primary_image_bytes_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        item_id: &str,
        content_type: &str,
        contents: &[u8],
    ) -> Result<Option<()>> {
        let extension = image_extension_from_content_type(content_type)
            .ok_or_else(|| anyhow::anyhow!("incorrect ContentType"))?;
        let Some(target) = self.primary_image_update_target(
            action_context,
            actor,
            item_id,
            "set_primary_artwork",
        )?
        else {
            return Ok(None);
        };

        let directory = self.item_primary_image_dir(item_id);
        fs::create_dir_all(&directory)?;
        let path = directory.join(format!("primary.{extension}"));
        remove_existing_primary_image_files(&directory, &path)?;
        fs::write(&path, contents)?;
        let tag = TimestampMs::now().0;
        let url = primary_artwork_url(item_id, tag);
        self.update_primary_image_url(action_context, actor, target, Some(url.as_str()))?;
        Ok(Some(()))
    }

    pub fn delete_library_item_primary_image(
        &self,
        actor: &ActorContext,
        item_id: &str,
    ) -> Result<Option<()>> {
        let action_context = self.system_action_context();
        self.delete_library_item_primary_image_with_action(&action_context, actor, item_id)
    }

    pub fn delete_library_item_primary_image_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        item_id: &str,
    ) -> Result<Option<()>> {
        let Some(target) = self.primary_image_update_target(
            action_context,
            actor,
            item_id,
            "delete_primary_artwork",
        )?
        else {
            return Ok(None);
        };
        let directory = self.item_primary_image_dir(item_id);
        if directory.exists() {
            remove_existing_primary_image_files(&directory, Path::new(""))?;
        }
        self.update_primary_image_url(action_context, actor, target, None)?;
        Ok(Some(()))
    }

    pub fn library_item_primary_image_asset(
        &self,
        actor: &ActorContext,
        item_id: &str,
    ) -> Result<Option<LibraryItemPrimaryImageAsset>> {
        if self.primary_image_read_target(actor, item_id)?.is_none() {
            return Ok(None);
        }
        let Some(path) = primary_image_file(&self.item_primary_image_dir(item_id))? else {
            return Ok(None);
        };
        let Some(content_type) = image_content_type_from_path(&path) else {
            return Ok(None);
        };
        Ok(Some(LibraryItemPrimaryImageAsset {
            contents: fs::read(path)?,
            content_type,
        }))
    }

    pub fn library_item_primary_artwork(
        &self,
        actor: &ActorContext,
        item_id: &str,
    ) -> Result<Option<LibraryItemPrimaryArtwork>> {
        let Some(target) = self.primary_image_read_target(actor, item_id)? else {
            return Ok(None);
        };
        let uploaded = primary_image_file_info(&self.item_primary_image_dir(item_id))?;
        match target {
            PrimaryImageUpdateTarget::Movie(movie_id) => {
                let Some(movie) = self.library.repository().get_movie(movie_id)? else {
                    return Ok(None);
                };
                Ok(Some(primary_artwork_descriptor(
                    volt_model::library::LibraryItemKind::Movie,
                    movie.id.to_string(),
                    movie.library_root_id,
                    movie.poster_url,
                    uploaded,
                )))
            }
            PrimaryImageUpdateTarget::Series(series_id) => {
                let Some(series) = self.library.repository().get_series(series_id)? else {
                    return Ok(None);
                };
                Ok(Some(primary_artwork_descriptor(
                    volt_model::library::LibraryItemKind::Series,
                    series.id.to_string(),
                    series.library_root_id,
                    series.poster_url,
                    uploaded,
                )))
            }
        }
    }

    pub fn library_item_primary_artwork_for_item_ref(
        &self,
        actor: &ActorContext,
        item_ref: &str,
    ) -> Result<Option<LibraryItemPrimaryArtwork>> {
        let Some(item_id) = self.primary_artwork_item_id_for_item_ref(actor, item_ref)? else {
            return Ok(None);
        };
        self.library_item_primary_artwork(actor, &item_id)
    }

    pub fn library_item_primary_artwork_for_playable(
        &self,
        actor: &ActorContext,
        playable_ref: &str,
    ) -> Result<Option<LibraryItemPrimaryArtwork>> {
        let Some(item_ref) = self.user_item_ref_for_playable(actor, playable_ref)? else {
            return Ok(None);
        };
        self.library_item_primary_artwork_for_item_ref(actor, &item_ref)
    }

    fn primary_image_update_target(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        item_id: &str,
        attempted_action: &str,
    ) -> Result<Option<PrimaryImageUpdateTarget>> {
        let Ok(movie_id) = item_id.parse::<MovieId>() else {
            bail!("invalid item id");
        };
        if let Some(movie) = self.library.repository().get_movie(movie_id)? {
            self.ensure_authorized(
                action_context,
                actor,
                attempted_action,
                self.authz
                    .can_manage_library_metadata(actor, movie.library_root_id),
            )?;
            return Ok(Some(PrimaryImageUpdateTarget::Movie(movie_id)));
        }
        let series_id = item_id.parse::<SeriesId>()?;
        if let Some(series) = self.library.repository().get_series(series_id)? {
            self.ensure_authorized(
                action_context,
                actor,
                attempted_action,
                self.authz
                    .can_manage_library_metadata(actor, series.library_root_id),
            )?;
            return Ok(Some(PrimaryImageUpdateTarget::Series(series_id)));
        }
        Ok(None)
    }

    fn primary_artwork_item_id_for_item_ref(
        &self,
        actor: &ActorContext,
        item_ref: &str,
    ) -> Result<Option<String>> {
        self.ensure_item_age(actor,item_ref)?;
        let item = self.authorized_personalized_item(actor, item_ref)?;
        match item.kind {
            PersonalizedItemKind::Movie | PersonalizedItemKind::Series => Ok(Some(item.item_id)),
            PersonalizedItemKind::Episode => {
                let episode_id = item.item_id.parse::<EpisodeId>()?;
                Ok(self
                    .library
                    .repository()
                    .get_episode(episode_id)?
                    .map(|episode| episode.series_id.to_string()))
            }
        }
    }

    fn primary_image_read_target(
        &self,
        actor: &ActorContext,
        item_id: &str,
    ) -> Result<Option<PrimaryImageUpdateTarget>> {
        self.ensure_catalog_id_age(actor,item_id)?;
        let Ok(movie_id) = item_id.parse::<MovieId>() else {
            bail!("invalid item id");
        };
        if let Some(movie) = self.library.repository().get_movie(movie_id)? {
            if !movie.metadata_complete { return Ok(None); }
            self.authz.can_browse_library(actor, movie.library_root_id).map_err(|error| anyhow::anyhow!(error.to_string()))?;
            return Ok(Some(PrimaryImageUpdateTarget::Movie(movie_id)));
        }
        let series_id = item_id.parse::<SeriesId>()?;
        if let Some(series) = self.library.repository().get_series(series_id)? {
            if !series.metadata_complete { return Ok(None); }
            self.authz.can_browse_library(actor, series.library_root_id).map_err(|error| anyhow::anyhow!(error.to_string()))?;
            return Ok(Some(PrimaryImageUpdateTarget::Series(series_id)));
        }
        Ok(None)
    }

    fn update_primary_image_url(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        target: PrimaryImageUpdateTarget,
        poster_url: Option<&str>,
    ) -> Result<()> {
        match target {
            PrimaryImageUpdateTarget::Movie(movie_id) => {
                if let Some(commit) = self.library.update_movie_poster_url_with_action(
                    action_context,
                    AuditActorRef::from_actor(actor),
                    movie_id,
                    poster_url,
                )? {
                    self.publish_action_commit(&commit)?;
                }
            }
            PrimaryImageUpdateTarget::Series(series_id) => {
                if let Some(commit) = self.library.update_series_poster_url_with_action(
                    action_context,
                    AuditActorRef::from_actor(actor),
                    series_id,
                    poster_url,
                )? {
                    self.publish_action_commit(&commit)?;
                }
            }
        }
        Ok(())
    }

    /// Deletes the picture file an app uploaded, once another picture replaces it.
    pub(super) fn remove_uploaded_primary_image(&self, item_id: &str) -> Result<()> {
        let directory = self.item_primary_image_dir(item_id);
        if directory.exists() {
            remove_existing_primary_image_files(&directory, Path::new(""))?;
        }
        Ok(())
    }

    fn item_primary_image_dir(&self, item_id: &str) -> PathBuf {
        let item_dir = uuid::Uuid::parse_str(item_id)
            .map(|id| id.to_string())
            .unwrap_or_else(|_| item_id.to_string());
        self.config
            .database_path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .join("item-images")
            .join(item_dir)
    }

    pub fn merge_movie_versions(
        &self,
        actor: &ActorContext,
        movie_ids: &[MovieId],
    ) -> Result<Option<MovieId>> {
        let candidates = self.merge_movie_candidates(movie_ids)?;
        if candidates.len() < 2 {
            return Ok(None);
        }

        let mut authorized_root_ids = Vec::new();
        for candidate in &candidates {
            if authorized_root_ids.contains(&candidate.library_root_id) {
                continue;
            }
            self.authz
                .can_manage_library_metadata(actor, candidate.library_root_id)
                .map_err(|error| anyhow::anyhow!(error.to_string()))?;
            authorized_root_ids.push(candidate.library_root_id);
        }

        let Some(primary) = select_merge_primary_candidate(&candidates) else {
            return Ok(None);
        };
        let secondary_ids = candidates
            .iter()
            .filter(|candidate| candidate.id != primary.id)
            .map(|candidate| candidate.id)
            .collect::<Vec<_>>();

        self.library
            .repository()
            .merge_movie_versions(primary.id, &secondary_ids)?;
        Ok(Some(primary.id))
    }

    pub fn delete_alternate_movie_sources(
        &self,
        actor: &ActorContext,
        movie_id: MovieId,
    ) -> Result<Option<u64>> {
        let Some(movie) = self.library.repository().get_movie(movie_id)? else {
            return Ok(None);
        };
        self.authz
            .can_manage_library_metadata(actor, movie.library_root_id)
            .map_err(|error| anyhow::anyhow!(error.to_string()))?;
        self.library
            .repository()
            .delete_alternate_movie_sources(movie_id)
            .map(Some)
    }

    fn merge_movie_candidates(&self, movie_ids: &[MovieId]) -> Result<Vec<MergeMovieCandidate>> {
        let mut seen_ids = BTreeSet::new();
        let mut candidates = Vec::new();
        for movie_id in movie_ids {
            if !seen_ids.insert(movie_id.to_string()) {
                continue;
            }
            let Some(movie) = self.library.repository().get_movie(*movie_id)? else {
                continue;
            };
            if !movie.metadata_complete {
                continue;
            }
            let source_count = self
                .library
                .repository()
                .list_media_sources_for_movie(*movie_id)?
                .len();
            if source_count == 0 {
                continue;
            }
            candidates.push(MergeMovieCandidate {
                id: movie.id,
                library_root_id: movie.library_root_id,
                media_source_count: source_count,
            });
        }
        Ok(candidates)
    }

    /// Fails unless `path` (resolved through any symlinks) sits inside the library
    /// root's folder. Guards file writes and deletes next to media sources. A path
    /// that does not exist yet is checked through its parent folder.
    pub fn ensure_path_in_library_root(&self, root_id: LibraryId, path: &Path) -> Result<()> {
        let root = self
            .library
            .repository()
            .get_root(root_id)?
            .ok_or_else(|| anyhow::anyhow!("library not found"))?;
        let root = fs::canonicalize(&root.path)?;
        let resolved = match fs::canonicalize(path) {
            Ok(resolved) => resolved,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let parent = path
                    .parent()
                    .ok_or_else(|| anyhow::anyhow!("path has no parent folder"))?;
                let name = path
                    .file_name()
                    .ok_or_else(|| anyhow::anyhow!("path has no file name"))?;
                fs::canonicalize(parent)?.join(name)
            }
            Err(error) => return Err(error.into()),
        };
        if !resolved.starts_with(&root) {
            bail!("path is outside the library folder");
        }
        Ok(())
    }

    pub fn delete_library_media_item(&self, actor: &ActorContext, item_id: &str) -> Result<()> {
        let sources = self.library.media_sources_for_item_id(item_id)?;
        if sources.is_empty() {
            bail!("item not found");
        }

        let mut root_ids = Vec::new();
        for source in &sources {
            self.authz
                .can_delete_library_content(actor, source.library_root_id)
                .map_err(|error| anyhow::anyhow!(error.to_string()))?;
            self.ensure_path_in_library_root(source.library_root_id, Path::new(&source.path))?;
            if let Err(error) = fs::remove_file(&source.path)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                return Err(error.into());
            }
            if !root_ids.contains(&source.library_root_id) {
                root_ids.push(source.library_root_id);
            }
        }

        for root_id in root_ids {
            self.library.scan_root(root_id)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy)]
struct MergeMovieCandidate {
    id: MovieId,
    library_root_id: LibraryId,
    media_source_count: usize,
}

fn select_merge_primary_candidate(
    candidates: &[MergeMovieCandidate],
) -> Option<MergeMovieCandidate> {
    let mut ordered = candidates.to_vec();
    ordered.sort_by_key(|candidate| candidate.id.to_string());
    ordered
        .iter()
        .find(|candidate| candidate.media_source_count > 1)
        .copied()
        .or_else(|| ordered.first().copied())
}

#[derive(Debug, Clone, Copy)]
enum PrimaryImageUpdateTarget {
    Movie(MovieId),
    Series(SeriesId),
}

#[derive(Debug, Clone)]
struct PrimaryImageFileInfo {
    content_type: &'static str,
    content_length_bytes: u64,
}

fn image_extension_from_content_type(content_type: &str) -> Option<&'static str> {
    match content_type
        .split(';')
        .next()
        .map(str::trim)
        .filter(|value| !value.is_empty())?
        .to_ascii_lowercase()
        .as_str()
    {
        "image/bmp" => Some("bmp"),
        "image/gif" => Some("gif"),
        "image/jpeg" | "image/jpg" => Some("jpg"),
        "image/png" => Some("png"),
        // SVG can carry script, so uploaded images must be raster formats.
        "image/webp" => Some("webp"),
        "image/x-icon" | "image/vnd.microsoft.icon" => Some("ico"),
        _ => None,
    }
}

fn image_content_type_from_path(path: &Path) -> Option<&'static str> {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)?
        .as_str()
    {
        "bmp" => Some("image/bmp"),
        "gif" => Some("image/gif"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "png" => Some("image/png"),
        "webp" => Some("image/webp"),
        "ico" => Some("image/x-icon"),
        _ => None,
    }
}

fn decode_base64_image(encoded_contents: &[u8]) -> Option<Vec<u8>> {
    let compact = encoded_contents
        .iter()
        .copied()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect::<Vec<_>>();
    STANDARD.decode(compact).ok()
}

fn primary_artwork_url(item_id: &str, tag: u64) -> String {
    format!("/artwork/items/{item_id}/primary?tag={tag}")
}

fn primary_artwork_descriptor(
    item_kind: volt_model::library::LibraryItemKind,
    item_id: String,
    library_root_id: LibraryId,
    poster_url: Option<String>,
    uploaded: Option<PrimaryImageFileInfo>,
) -> LibraryItemPrimaryArtwork {
    let uploaded_url = uploaded.is_some().then(|| {
        poster_url
            .as_deref()
            .filter(|url| url.starts_with("/artwork/"))
            .map(str::to_string)
            .unwrap_or_else(|| format!("/artwork/items/{item_id}/primary"))
    });
    let url = uploaded_url.or(poster_url);
    let status = if url.is_some() {
        PrimaryArtworkStatus::Available
    } else {
        PrimaryArtworkStatus::Missing
    };
    let source = if uploaded.is_some() {
        Some(PrimaryArtworkSource::Uploaded)
    } else if url.is_some() {
        Some(PrimaryArtworkSource::Remote)
    } else {
        None
    };
    LibraryItemPrimaryArtwork {
        item_kind,
        item_id,
        library_root_id,
        image_type: "primary".to_string(),
        status,
        source,
        url,
        content_type: uploaded.as_ref().map(|info| info.content_type.to_string()),
        content_length_bytes: uploaded.map(|info| info.content_length_bytes),
    }
}

fn primary_image_file_info(directory: &Path) -> Result<Option<PrimaryImageFileInfo>> {
    let Some(path) = primary_image_file(directory)? else {
        return Ok(None);
    };
    let Some(content_type) = image_content_type_from_path(&path) else {
        return Ok(None);
    };
    Ok(Some(PrimaryImageFileInfo {
        content_type,
        content_length_bytes: fs::metadata(path)?.len(),
    }))
}

fn primary_image_file(directory: &Path) -> Result<Option<PathBuf>> {
    if !directory.is_dir() {
        return Ok(None);
    }
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        let Some(file_name) = path.file_name().and_then(|value| value.to_str()) else {
            continue;
        };
        if file_name.starts_with("primary.") && image_content_type_from_path(&path).is_some() {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

fn remove_existing_primary_image_files(directory: &Path, keep_path: &Path) -> Result<()> {
    if !directory.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        if path == keep_path {
            continue;
        }
        let Some(file_name) = path.file_name().and_then(|value| value.to_str()) else {
            continue;
        };
        if file_name.starts_with("primary.") {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

fn normalized_language(language: Option<&str>) -> Option<String> {
    language
        .map(str::trim)
        .filter(|language| !language.is_empty())
        .map(str::to_ascii_lowercase)
}
