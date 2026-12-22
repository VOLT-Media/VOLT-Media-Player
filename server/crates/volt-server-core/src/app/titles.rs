//! "Titles & artwork": finding the right match, choosing pictures, editing details,
//! and the cast lists.

use std::collections::BTreeSet;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::json;
use volt_model::identity::ids::{EpisodeId, LibraryId, MovieId, SeriesId};
use volt_model::library::{LIBRARY_METADATA_RESOLVED_TOPIC, LibraryItemKind, MetadataExternalRef};

use super::App;
use crate::audit::model::{
    ActionContext, AuditActorRef, AuditCategory, AuditInsertRow, AuditOutcome, AuditResourceRef,
};
use crate::authz::model::ActorContext;
use crate::library::commands::{UpdateMovieMetadata, UpdateSeriesMetadata};
use crate::library::repository::LibraryRepository;
use crate::metadata::artwork_cache::{ArtworkVariant, ProviderArtwork};
use crate::metadata::filename::{is_imdb_id, parse_media_path, split_movie_title_and_year};
use crate::metadata::jobs::RESOLVE_PENDING_METADATA_JOB_ID;
use crate::metadata::model::{
    LockedField, MetadataSeed, TitleKind, TitleMatch, TitleOverride, TitlePin, TitleRef,
};
use crate::metadata::people_search::PersonMatch;
use crate::metadata::people::{PersonPhoto, REFRESH_CREDITS_JOB_ID};
use crate::metadata::smg::{MetadataProviderState, MetadataProviderStatus};
use crate::metadata::title_store::{AdminTitleFilter, AdminTitlePage, PersonRecord, TitleCredit};
use crate::metadata::tmdb::{TmdbKeySource, normalize_key};
use crate::player::service::VisiblePlayerRoots;

/// Files of a show that are matched before the answer is sent. The rest follow in the
/// background, so a long-running show does not keep the admin waiting.
const MATCH_NOW_LIMIT: usize = 1;
const MAX_LISTED_FILES: usize = 50;

/// A film or show as the admin page edits it.
#[derive(Debug, Clone)]
pub struct AdminTitle {
    pub kind: TitleKind,
    pub id: String,
    pub library_id: LibraryId,
    pub title: String,
    pub sort_title: Option<String>,
    pub summary: Option<String>,
    pub year: Option<u16>,
    pub genres: Vec<String>,
    pub poster_url: Option<String>,
    pub provider: Option<String>,
    pub references: Vec<TitleRef>,
    pub fixes: TitleOverride,
    /// Where the files are inside the library.
    pub files: Vec<String>,
    pub file_count: usize,
    /// What the file name suggests to search for.
    pub suggested_search: String,
    pub suggested_year: Option<u16>,
}

/// A change to a title's details. Every field is saved as given.
#[derive(Debug, Clone)]
pub struct TitleDetailsUpdate {
    pub title: String,
    pub sort_title: Option<String>,
    pub summary: Option<String>,
    pub year: Option<u16>,
    /// Only films have editable genres.
    pub genres: Option<Vec<String>>,
}

/// The state of the places posters and descriptions come from.
#[derive(Debug, Clone)]
pub struct MetadataSources {
    pub smg: MetadataProviderStatus,
    pub tmdb_key: Option<TmdbKeySource>,
}

impl MetadataSources {
    pub fn smg_ready(&self) -> bool {
        self.smg.state.is_healthy()
    }

    pub fn smg_configured(&self) -> bool {
        self.smg.state != MetadataProviderState::Unconfigured
    }
}

#[derive(Debug, Clone)]
pub struct PersonDetails {
    pub person: PersonRecord,
    pub titles: Vec<PersonTitleDetails>,
}

/// A title in a person's list, with what a link to it needs.
#[derive(Debug, Clone)]
pub struct PersonTitleDetails {
    pub kind: TitleKind,
    pub id: String,
    pub title: String,
    pub year: Option<u16>,
    pub poster_url: Option<String>,
    pub character: Option<String>,
    pub job: Option<String>,
    pub library_slug: String,
    pub title_slug: String,
}

impl App {
    /// Finds a film or show by its id. An episode's id finds its show.
    fn title_kind(&self, id: &str) -> Result<Option<(TitleKind, String, LibraryId)>> {
        let id = id.rsplit(':').next().unwrap_or(id).trim();
        let repository = self.library.repository();
        let Ok(movie_id) = id.parse::<MovieId>() else {
            return Ok(None);
        };
        if let Some(movie) = repository.get_movie(movie_id)? {
            return Ok(Some((
                TitleKind::Movie,
                movie.id.to_string(),
                movie.library_root_id,
            )));
        }
        let mut series = repository.get_series(id.parse::<SeriesId>()?)?;
        if series.is_none() {
            if let Some(episode) = repository.get_episode(id.parse::<EpisodeId>()?)? {
                series = repository.get_series(episode.series_id)?;
            }
        }
        Ok(series.map(|series| {
            (
                TitleKind::Series,
                series.id.to_string(),
                series.library_root_id,
            )
        }))
    }

    /// Finds a title and checks that `actor` may change it.
    fn managed_title(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        action: &str,
        id: &str,
    ) -> Result<(TitleKind, String, LibraryId)> {
        self.authz
            .ensure_authenticated(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        let title = self
            .title_kind(id)?
            .context("This title is no longer in the library.")?;
        self.ensure_authorized(
            action_context,
            actor,
            action,
            self.authz.can_manage_library_metadata(actor, title.2),
        )?;
        Ok(title)
    }

    pub fn admin_titles(
        &self,
        actor: &ActorContext,
        mut filter: AdminTitleFilter,
    ) -> Result<AdminTitlePage> {
        let managed = self
            .library
            .roots()?
            .into_iter()
            .map(|root| root.id)
            .filter(|id| self.authz.can_manage_library_metadata(actor, *id).is_ok())
            .collect::<Vec<_>>();
        if managed.is_empty() {
            self.authz
                .can_manage_library_roots(actor)
                .map_err(|error| anyhow!(error.to_string()))?;
        }
        filter.library_ids = if filter.library_ids.is_empty() {
            managed
        } else {
            filter
                .library_ids
                .into_iter()
                .filter(|id| managed.contains(id))
                .collect()
        };
        self.people.store().admin_titles(&filter)
    }

    pub fn admin_title(&self, actor: &ActorContext, id: &str) -> Result<AdminTitle> {
        let (kind, id, library_id) =
            self.managed_title(&self.system_action_context(), actor, "view_title", id)?;
        self.load_admin_title(kind, &id, library_id)
    }

    fn load_admin_title(
        &self,
        kind: TitleKind,
        id: &str,
        library_id: LibraryId,
    ) -> Result<AdminTitle> {
        let repository = self.library.repository();
        let owner = LibraryItemKind::from(kind);
        let files = repository
            .list_title_candidates(owner, id)?
            .into_iter()
            .map(|file| file.source.relative_path)
            .collect::<Vec<_>>();
        let missing = "This title is no longer in the library.";
        let mut title = match kind {
            TitleKind::Movie => {
                let movie = repository.get_movie(id.parse()?)?.context(missing)?;
                AdminTitle {
                    kind,
                    id: id.to_string(),
                    library_id,
                    title: movie.title,
                    sort_title: movie.sort_title,
                    summary: movie.summary,
                    year: movie.release_year,
                    genres: self.people.store().movie_genres(id)?,
                    poster_url: movie.poster_url,
                    provider: movie.metadata_provider,
                    references: Vec::new(),
                    fixes: TitleOverride::default(),
                    files: Vec::new(),
                    file_count: files.len(),
                    suggested_search: String::new(),
                    suggested_year: None,
                }
            }
            TitleKind::Series => {
                let series = repository.get_series(id.parse()?)?.context(missing)?;
                AdminTitle {
                    kind,
                    id: id.to_string(),
                    library_id,
                    title: series.title,
                    sort_title: series.sort_title,
                    summary: series.summary,
                    year: series.year,
                    genres: Vec::new(),
                    poster_url: series.poster_url,
                    provider: series.metadata_provider,
                    references: Vec::new(),
                    fixes: TitleOverride::default(),
                    files: Vec::new(),
                    file_count: files.len(),
                    suggested_search: String::new(),
                    suggested_year: None,
                }
            }
        };
        title.poster_url = title.poster_url.filter(|url| !url.is_empty());
        title.references = self.title_references(kind, id)?;
        title.fixes = repository.title_override(owner, id)?;
        (title.suggested_search, title.suggested_year) = files
            .first()
            .and_then(|path| parse_media_path(path).ok())
            .map(|seed| match seed {
                MetadataSeed::Movie(seed) => (seed.title, seed.release_year),
                MetadataSeed::Episode(seed) => split_movie_title_and_year(&seed.series_title),
            })
            .unwrap_or_else(|| (title.title.clone(), title.year));
        title.files = files.into_iter().take(MAX_LISTED_FILES).collect();
        Ok(title)
    }

    fn title_references(&self, kind: TitleKind, id: &str) -> Result<Vec<TitleRef>> {
        Ok(self
            .library
            .repository()
            .list_external_refs_for_owner(kind.into(), id)?
            .into_iter()
            .map(|reference| TitleRef::new(reference.namespace, reference.value))
            .collect())
    }

    /// Searches the metadata sources by name, id, or a TMDB or IMDb address.
    pub fn search_title_matches(
        &self,
        actor: &ActorContext,
        id: &str,
        query: &str,
        year: Option<u16>,
    ) -> Result<Vec<TitleMatch>> {
        let (kind, _, _) =
            self.managed_title(&self.system_action_context(), actor, "search_matches", id)?;
        let query = query.trim();
        if query.is_empty() {
            bail!("Enter a title to search for.");
        }
        if query.chars().count() > 200 {
            bail!("That search is too long.");
        }
        if self.metadata.ready_providers().next().is_none() {
            bail!(
                "No metadata source is set up yet. Add a TMDB key under \"Where posters come from\"."
            );
        }
        if let Some(reference) = reference_from_search(kind, query) {
            return Ok(self
                .metadata
                .first_answer(|provider| provider.title_by_ref(kind, &reference))?
                .into_iter()
                .collect());
        }
        Ok(self
            .metadata
            .first_answer(|provider| {
                let matches = provider.search_titles(kind, query, year)?;
                Ok((!matches.is_empty()).then_some(matches))
            })?
            .unwrap_or_default())
    }

    /// Uses `reference` for a title from now on, or its file details when None.
    pub fn match_title(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        id: &str,
        reference: Option<TitleRef>,
    ) -> Result<AdminTitle> {
        let (kind, id, library_id) =
            self.managed_title(action_context, actor, "match_title", id)?;
        let pin = match reference {
            Some(reference) => {
                // Read the match before changing anything, so a wrong id or a source that
                // is down leaves the title as it was.
                self.metadata
                    .first_answer(|provider| provider.title_by_ref(kind, &reference))?
                    .context("That title was not found. Search again and pick another result.")?;
                TitlePin::Title(reference)
            }
            None => TitlePin::FileDetails,
        };
        let summary = match &pin {
            TitlePin::Title(reference) => {
                json!({"namespace": reference.namespace, "value": reference.value})
            }
            TitlePin::FileDetails => json!({"match": "file_details"}),
        };
        self.apply_match(kind, &id, Some(pin))?;
        self.record_title_action(action_context, actor, "match_title", kind, &id, summary)?;
        self.load_admin_title(kind, &id, library_id)
    }

    /// Forgets an admin's match and edits, and searches for the title again.
    pub fn reset_title_match(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        id: &str,
    ) -> Result<AdminTitle> {
        let (kind, id, library_id) =
            self.managed_title(action_context, actor, "reset_title_match", id)?;
        self.apply_match(kind, &id, None)?;
        self.record_title_action(
            action_context,
            actor,
            "reset_title_match",
            kind,
            &id,
            json!({}),
        )?;
        self.load_admin_title(kind, &id, library_id)
    }

    fn apply_match(&self, kind: TitleKind, id: &str, pin: Option<TitlePin>) -> Result<()> {
        let owner = LibraryItemKind::from(kind);
        let repository = self.library.repository();
        repository.reset_title(owner, id, pin)?;
        self.remove_uploaded_primary_image(id)?;
        let limit = match kind {
            TitleKind::Movie => usize::MAX,
            TitleKind::Series => MATCH_NOW_LIMIT,
        };
        self.metadata.resolve_title(owner, id, limit)?;
        self.queue_metadata_jobs(&[RESOLVE_PENDING_METADATA_JOB_ID, REFRESH_CREDITS_JOB_ID]);
        Ok(())
    }

    /// Starts background work that a change made useful. The change itself is saved, and
    /// the same jobs also run on a schedule, so a failure here is only logged.
    fn queue_metadata_jobs(&self, jobs: &[&str]) {
        for job in jobs {
            if let Err(error) =
                self.jobs
                    .run_job_now(&ActionContext::system(), &ActorContext::system(), job)
            {
                tracing::warn!(job, %error, "metadata job could not be started");
            }
        }
    }

    fn record_title_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        action: &str,
        kind: TitleKind,
        id: &str,
        summary: serde_json::Value,
    ) -> Result<()> {
        // Clients reload their lists on this topic, which also follows a refresh.
        let event = self.audit.record_event(
            action_context,
            LIBRARY_METADATA_RESOLVED_TOPIC,
            &crate::metadata::model::MetadataResolutionReport {
                attempted_candidates: 1,
                ..Default::default()
            },
            AuditInsertRow {
                category: AuditCategory::Library,
                action: action.to_string(),
                outcome: AuditOutcome::Succeeded,
                origin: action_context.origin,
                actor: AuditActorRef::from_actor(actor),
                resource: Some(AuditResourceRef {
                    kind: LibraryItemKind::from(kind).as_str().to_string(),
                    id: id.to_string(),
                }),
                target: None,
                summary_json: summary,
            },
        )?;
        self.event_bus.publish_committed(event)
    }

    /// Pictures of the matched title to choose from.
    pub fn title_artwork_options(
        &self,
        actor: &ActorContext,
        id: &str,
    ) -> Result<Vec<ProviderArtwork>> {
        let (kind, id, _) =
            self.managed_title(&self.system_action_context(), actor, "list_artwork", id)?;
        let references = self.title_references(kind, &id)?;
        if references.is_empty() {
            return Ok(Vec::new());
        }
        let mut options = Vec::new();
        let mut failure = None;
        for provider in self.metadata.ready_providers() {
            match provider.artwork_options(kind, &references) {
                Ok(found) => options.extend(found),
                Err(error) => failure = Some(error),
            }
        }
        match failure {
            Some(error) if options.is_empty() => Err(error),
            _ => {
                let mut seen = BTreeSet::new();
                options.retain(|option| {
                    matches!(option.kind.as_str(), "poster" | "background")
                        && seen.insert(option.url.clone())
                });
                Ok(options)
            }
        }
    }

    /// Uses a picture from a metadata source.
    pub fn set_title_artwork(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        id: &str,
        variant: ArtworkVariant,
        url: &str,
    ) -> Result<AdminTitle> {
        let title = self.managed_title(action_context, actor, "set_title_artwork", id)?;
        let image = self
            .artwork
            .download(url)
            .context("That picture could not be downloaded.")?;
        self.save_title_artwork(action_context, actor, title, variant, image)
    }

    pub fn upload_title_artwork(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        id: &str,
        variant: ArtworkVariant,
        image: Vec<u8>,
    ) -> Result<AdminTitle> {
        let title = self.managed_title(action_context, actor, "upload_title_artwork", id)?;
        self.save_title_artwork(action_context, actor, title, variant, image)
    }

    fn save_title_artwork(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        (kind, id, library_id): (TitleKind, String, LibraryId),
        variant: ArtworkVariant,
        image: Vec<u8>,
    ) -> Result<AdminTitle> {
        let current = self.load_admin_title(kind, &id, library_id)?.poster_url;
        let poster = self.artwork.customize(current.as_deref(), variant, image)?;
        self.save_poster_url(action_context, actor, kind, &id, &poster)?;
        self.remove_uploaded_primary_image(&id)?;
        self.load_admin_title(kind, &id, library_id)
    }

    fn save_poster_url(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        kind: TitleKind,
        id: &str,
        poster: &str,
    ) -> Result<()> {
        let audit_actor = AuditActorRef::from_actor(actor);
        match kind {
            TitleKind::Movie => {
                if let Some(commit) = self.library.update_movie_poster_url_with_action(
                    action_context,
                    audit_actor,
                    id.parse()?,
                    Some(poster),
                )? {
                    self.publish_action_commit(&commit)?;
                }
            }
            TitleKind::Series => {
                if let Some(commit) = self.library.update_series_poster_url_with_action(
                    action_context,
                    audit_actor,
                    id.parse()?,
                    Some(poster),
                )? {
                    self.publish_action_commit(&commit)?;
                }
            }
        }
        Ok(())
    }

    /// Goes back to the pictures of the matched title.
    pub fn reset_title_artwork(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        id: &str,
    ) -> Result<AdminTitle> {
        let (kind, id, library_id) =
            self.managed_title(action_context, actor, "reset_title_artwork", id)?;
        self.delete_library_item_primary_image_with_action(action_context, actor, &id)?;
        self.metadata
            .resolve_title(kind.into(), &id, MATCH_NOW_LIMIT)?;
        self.load_admin_title(kind, &id, library_id)
    }

    pub fn update_title_details(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        id: &str,
        update: TitleDetailsUpdate,
    ) -> Result<AdminTitle> {
        let (kind, id, library_id) =
            self.managed_title(action_context, actor, "update_title_details", id)?;
        let clean = |value: Option<String>| {
            value
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        };
        let title = clean(Some(update.title)).context("Enter a title.")?;
        let (sort_title, summary) = (clean(update.sort_title), clean(update.summary));
        let external_refs = self
            .title_references(kind, &id)?
            .into_iter()
            .map(|reference| MetadataExternalRef {
                namespace: reference.namespace,
                value: reference.value,
            })
            .collect();
        match kind {
            TitleKind::Movie => {
                self.update_movie_metadata_with_action(
                    action_context,
                    actor,
                    id.parse()?,
                    UpdateMovieMetadata {
                        title,
                        sort_title,
                        summary,
                        release_year: update.year,
                        genres: update.genres,
                        external_refs,
                    },
                )?;
            }
            TitleKind::Series => {
                let series = self
                    .library
                    .repository()
                    .get_series(id.parse()?)?
                    .context("This title is no longer in the library.")?;
                self.update_series_metadata_with_action(
                    action_context,
                    actor,
                    id.parse()?,
                    UpdateSeriesMetadata {
                        title,
                        sort_title,
                        summary,
                        release_year: update.year,
                        first_aired_on: series.first_aired_on,
                        image_url: series.poster_url,
                        external_refs,
                    },
                )?;
            }
        }
        self.load_admin_title(kind, &id, library_id)
    }

    pub fn metadata_sources(&self, actor: &ActorContext) -> Result<MetadataSources> {
        self.authz
            .can_manage_library_roots(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        Ok(MetadataSources {
            smg: crate::metadata::smg::smg_provider_status(
                &self.config,
                &self.metadata_status_store,
            )?,
            tmdb_key: self.tmdb.credentials().source(),
        })
    }

    /// Saves the server's own TMDB key after checking it with TMDB, or removes it.
    pub fn set_tmdb_api_key(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        key: Option<&str>,
    ) -> Result<MetadataSources> {
        self.ensure_authorized(
            action_context,
            actor,
            "set_tmdb_api_key",
            self.authz.can_manage_configuration(actor),
        )?;
        let key = key
            .map(str::trim)
            .filter(|key| !key.is_empty())
            .map(normalize_key)
            .transpose()?;
        if let Some(key) = &key {
            self.tmdb.check_key(key)?;
        }
        self.tmdb.credentials().save(key.as_deref())?;
        if key.is_some() {
            self.people.store().queue_unmatched_titles()?;
            self.queue_metadata_jobs(&[RESOLVE_PENDING_METADATA_JOB_ID, REFRESH_CREDITS_JOB_ID]);
        }
        let event = self.audit.record_event(
            action_context,
            "metadata.source_changed",
            &json!({"provider": "tmdb", "key_set": key.is_some()}),
            AuditInsertRow {
                category: AuditCategory::Library,
                action: "set_tmdb_api_key".to_string(),
                outcome: AuditOutcome::Succeeded,
                origin: action_context.origin,
                actor: AuditActorRef::from_actor(actor),
                resource: Some(AuditResourceRef {
                    kind: "metadata_source".to_string(),
                    id: "tmdb".to_string(),
                }),
                target: None,
                summary_json: json!({"key_set": key.is_some()}),
            },
        )?;
        self.event_bus.publish_committed(event)?;
        self.metadata_sources(actor)
    }

    /// Finds a title that `actor` may watch.
    pub(super) fn visible_title(&self, actor: &ActorContext, id: &str) -> Result<Option<(TitleKind, String)>> {
        self.authz
            .ensure_authenticated(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        let Some((kind, id, library_id)) = self.title_kind(id)? else {
            return Ok(None);
        };
        let item_ref = format!("{}:{id}", LibraryItemKind::from(kind).as_str());
        let visible = self.authz.can_browse_library(actor, library_id).is_ok()
            && self.item_allowed_for_actor(actor, &item_ref);
        Ok(visible.then_some((kind, id)))
    }

    /// Fetches the cast of titles that are due, as the daily job does.
    pub fn refresh_credits(&self) -> Result<u32> {
        self.people
            .refresh_credits(crate::metadata::people::CREDITS_PER_RUN)
    }

    /// The cast and crew of a title. Empty when nothing is known or `actor` may not see it.
    pub fn title_credits(&self, actor: &ActorContext, id: &str) -> Result<Vec<TitleCredit>> {
        match self.visible_title(actor, id)? {
            Some((kind, id)) => self.people.store().title_credits(kind, &id),
            None => Ok(Vec::new()),
        }
    }

    /// People in the titles `actor` may watch, by name.
    pub fn search_people(
        &self,
        actor: &ActorContext,
        query: &str,
        limit: usize,
    ) -> Result<Vec<PersonMatch>> {
        let roots = self.library_roots(actor)?;
        let visible = self
            .player_for_actor(actor)?
            .visible_title_ids(VisiblePlayerRoots::new(&roots))?;
        self.people.search(query, &visible, limit)
    }

    /// A person and their titles that `actor` may watch. None when there is no such title.
    pub fn person(&self, actor: &ActorContext, id: &str) -> Result<Option<PersonDetails>> {
        let mut titles = Vec::new();
        let repository = self.library.repository();
        let roots = self.library_roots(actor)?;
        let player = self.player_for_actor(actor)?;
        let links = player.title_links(VisiblePlayerRoots::new(&roots))?;
        for credit in self.people.store().person_titles(id)? {
            let Some((library_slug, title_slug)) = links(credit.kind, &credit.id)? else {
                continue;
            };
            if self.visible_title(actor, &credit.id)?.is_none() {
                continue;
            }
            let found = match credit.kind {
                TitleKind::Movie => repository
                    .get_movie(credit.id.parse()?)?
                    .map(|movie| (movie.title, movie.release_year, movie.poster_url)),
                TitleKind::Series => repository
                    .get_series(credit.id.parse()?)?
                    .map(|series| (series.title, series.year, series.poster_url)),
            };
            if let Some((title, year, poster_url)) = found {
                titles.push(PersonTitleDetails {
                    kind: credit.kind,
                    id: credit.id,
                    title,
                    year,
                    poster_url: poster_url.filter(|url| !url.is_empty()),
                    character: credit.character,
                    job: credit.job,
                    library_slug,
                    title_slug,
                });
            }
        }
        if titles.is_empty() {
            return Ok(None);
        }
        titles.sort_by(|left, right| {
            right
                .year
                .cmp(&left.year)
                .then_with(|| left.title.cmp(&right.title))
        });
        Ok(self
            .people
            .person(id)?
            .map(|person| PersonDetails { person, titles }))
    }

    /// A person's photo. Photos are public pictures, so the caller only has to be a
    /// client this server accepts.
    pub fn person_photo(&self, id: &str) -> Result<Option<PersonPhoto>> {
        self.people.photo(id)
    }
}

/// Reads an id out of the search box: `tt0133093`, `tmdb:603`, or a page address.
pub(crate) fn reference_from_search(kind: TitleKind, query: &str) -> Option<TitleRef> {
    let lower = query.to_ascii_lowercase();
    if is_imdb_id(&lower) {
        return Some(TitleRef::new("imdb", lower));
    }
    for namespace in ["tmdb", "tvdb"] {
        let id = lower
            .strip_prefix(namespace)
            .and_then(|rest| rest.strip_prefix([':', '-']))
            .map(str::trim);
        if let Some(id) = id.filter(|id| is_number(id)) {
            return Some(TitleRef::new(namespace, id));
        }
    }
    let url = reqwest::Url::parse(&lower).ok()?;
    let mut path = url.path_segments()?;
    let host = url.host_str()?;
    let host = host.strip_prefix("www.").unwrap_or(host);
    match host {
        "imdb.com" | "m.imdb.com" => path
            .find(|part| is_imdb_id(part))
            .map(|id| TitleRef::new("imdb", id)),
        "themoviedb.org" => {
            let section = match kind {
                TitleKind::Movie => "movie",
                TitleKind::Series => "tv",
            };
            path.find(|part| *part == section)?;
            let id = path.next()?.split('-').next()?;
            is_number(id).then(|| TitleRef::new("tmdb", id))
        }
        _ => None,
    }
}

fn is_number(value: &str) -> bool {
    !value.is_empty() && value.len() <= 10 && value.bytes().all(|byte| byte.is_ascii_digit())
}

/// The fields an admin changed, as the page names them.
pub fn locked_field_names(fixes: &TitleOverride) -> Vec<String> {
    fixes
        .locked
        .iter()
        .filter(|field| **field != LockedField::ExternalRefs)
        .map(|field| field.as_str().to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_search_box_accepts_ids_and_addresses() {
        let read = |kind, query| {
            reference_from_search(kind, query)
                .map(|reference| format!("{}:{}", reference.namespace, reference.value))
        };
        let movie = |query| read(TitleKind::Movie, query);
        assert_eq!(movie("tt0133093").as_deref(), Some("imdb:tt0133093"));
        assert_eq!(movie("tmdb:603").as_deref(), Some("tmdb:603"));
        assert_eq!(
            movie("https://www.themoviedb.org/movie/603-the-matrix?language=en").as_deref(),
            Some("tmdb:603")
        );
        assert_eq!(
            movie("https://www.imdb.com/title/tt0133093/").as_deref(),
            Some("imdb:tt0133093")
        );
        // A show's address is not a film.
        assert_eq!(movie("https://www.themoviedb.org/tv/1396"), None);
        assert_eq!(
            read(
                TitleKind::Series,
                "https://www.themoviedb.org/tv/1396-breaking-bad"
            )
            .as_deref(),
            Some("tmdb:1396")
        );
        for title in ["The Matrix", "1917", "2012", "Se7en: tmdb"] {
            assert_eq!(movie(title), None, "{title}");
        }
    }
}
