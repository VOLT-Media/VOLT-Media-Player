//! Cast and crew: who is in a title, what else they are in, and their photos.

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::json;
use sha2::{Digest, Sha256};
use volt_model::common::time::TimestampMs;
use volt_model::jobs::{JobConcurrencyPolicy, JobOwner, JobOwnerKind, JobSchedule};

use super::artwork_cache::{ArtworkCache, raster_image_type};
use super::model::TitleRef;
use super::people_search::{PeopleSearch, PersonMatch};
use super::service::MetadataEnrichmentProvider;
use super::title_store::{PersonRecord, TitleStore};
use super::tmdb::TmdbMetadataProvider;
use crate::config::AppConfig;
use crate::jobs::model::{JobExecutionOutcome, JobRegistration};
use crate::jobs::registry::{JobExecutor, RegisteredJob};
use crate::jobs::service::{JobRunContext, JobsService};

const MAX_FAILURES: u32 = 3;
pub const REFRESH_CREDITS_JOB_ID: &str = "library.refresh_credits";
pub(crate) const CREDITS_PER_RUN: u32 = 50;
const REFRESH_AFTER: Duration = Duration::from_secs(90 * 24 * 60 * 60);

#[derive(Debug, Clone)]
pub struct PeopleService {
    store: TitleStore,
    tmdb: Arc<TmdbMetadataProvider>,
    artwork: ArtworkCache,
    photo_dir: PathBuf,
    search: PeopleSearch,
}

/// A person's photo and its MIME type.
pub struct PersonPhoto {
    pub bytes: Vec<u8>,
    pub content_type: &'static str,
}

impl PeopleService {
    pub(crate) fn new(
        config: &AppConfig,
        store: TitleStore,
        tmdb: Arc<TmdbMetadataProvider>,
        artwork: ArtworkCache,
    ) -> Self {
        Self {
            store,
            tmdb,
            photo_dir: ArtworkCache::root(config).join("people"),
            artwork,
            search: PeopleSearch::default(),
        }
    }

    pub fn store(&self) -> &TitleStore {
        &self.store
    }

    /// Fetches the cast of titles that have none yet or an old one. Returns how many
    /// titles were due.
    pub(crate) fn refresh_credits(&self, limit: u32) -> Result<u32> {
        if !self.tmdb.is_ready() {
            return Ok(0);
        }
        let stale = TimestampMs::now()
            .0
            .saturating_sub(REFRESH_AFTER.as_millis() as u64);
        let mut targets = self.store.titles_needing_credits(stale, limit)?;
        let mut failures = 0;
        for target in &mut targets {
            target.references.sort_by_key(|reference| rank(reference));
            let credits = match self.tmdb.credits(target.kind, &target.references) {
                Ok(credits) => credits,
                Err(error) => {
                    // One odd title must not hold up the rest, but stop when TMDB is down.
                    failures += 1;
                    if failures >= MAX_FAILURES {
                        return Err(error);
                    }
                    tracing::warn!(title = %target.id, %error, "cast could not be read");
                    continue;
                }
            };
            self.store
                .save_credits(target, &credits.unwrap_or_default())?;
        }
        Ok(targets.len() as u32)
    }

    /// People by name, limited to those in `visible_titles`.
    pub fn search(
        &self,
        query: &str,
        visible_titles: &HashSet<String>,
        limit: usize,
    ) -> Result<Vec<PersonMatch>> {
        self.search.find(&self.store, query, visible_titles, limit)
    }

    /// A person with their biography, which is fetched the first time someone looks.
    pub fn person(&self, id: &str) -> Result<Option<PersonRecord>> {
        let Some(person) = self.store.person(id)? else {
            return Ok(None);
        };
        let fresh = person.details_fetched_at_ms.is_some_and(|fetched| {
            TimestampMs::now().0.saturating_sub(fetched) < REFRESH_AFTER.as_millis() as u64
        });
        if fresh || !self.tmdb.is_ready() {
            return Ok(Some(person));
        }
        match self.tmdb.person(person.tmdb_id) {
            Ok(details) => {
                self.store.save_person_details(id, details.as_ref())?;
                self.store.person(id)
            }
            Err(error) => {
                // The name and titles are still worth showing.
                tracing::warn!(person = %id, %error, "person details not available");
                Ok(Some(person))
            }
        }
    }

    /// A person's photo, downloaded on first use.
    pub fn photo(&self, id: &str) -> Result<Option<PersonPhoto>> {
        let Some(path) = self
            .store
            .person(id)?
            .and_then(|person| person.profile_path)
        else {
            return Ok(None);
        };
        let file = self
            .photo_dir
            .join(format!("{:x}.img", Sha256::digest(path.as_bytes())));
        let bytes = match fs::read(&file) {
            Ok(bytes) => bytes,
            Err(_) => {
                let bytes = self.artwork.download(&self.tmdb.profile_url(&path))?;
                raster_image_type(&bytes).context("person photo is not a picture")?;
                fs::create_dir_all(&self.photo_dir)?;
                let temporary = self.photo_dir.join(format!(".{}", uuid::Uuid::now_v7()));
                fs::write(&temporary, &bytes)?;
                fs::rename(&temporary, &file)?;
                bytes
            }
        };
        Ok(raster_image_type(&bytes).map(|content_type| PersonPhoto {
            content_type,
            bytes,
        }))
    }
}

/// A TMDB id needs no extra lookup, so it is tried first.
fn rank(reference: &TitleRef) -> usize {
    ["tmdb", "imdb", "tvdb"]
        .iter()
        .position(|namespace| *namespace == reference.namespace)
        .unwrap_or(usize::MAX)
}

pub fn register_refresh_credits_job(people: PeopleService, jobs: JobsService) -> RegisteredJob {
    let mut registration = JobRegistration::new(
        REFRESH_CREDITS_JOB_ID,
        "Refresh cast and crew",
        JobOwner {
            kind: JobOwnerKind::FirstParty,
            owner_id: "volt-core".into(),
            family_key: REFRESH_CREDITS_JOB_ID.into(),
        },
        JobSchedule::Interval {
            anchor_at_ms: TimestampMs::now().0 + 60_000,
            interval_secs: 24 * 60 * 60,
        },
    );
    registration.description =
        Some("Fetches the cast and crew of matched films and shows from TMDB.".into());
    registration.timeout_secs = Some(3600);
    registration.concurrency_policy = JobConcurrencyPolicy::Singleton;
    RegisteredJob {
        registration,
        executor: Arc::new(RefreshCreditsExecutor { people, jobs }),
    }
}

#[derive(Debug)]
struct RefreshCreditsExecutor {
    people: PeopleService,
    jobs: JobsService,
}

impl JobExecutor for RefreshCreditsExecutor {
    fn execute(&self, _context: &JobRunContext) -> Result<JobExecutionOutcome> {
        let titles = self.people.refresh_credits(CREDITS_PER_RUN)?;
        if titles >= CREDITS_PER_RUN {
            self.jobs.run_job_now(
                &crate::audit::model::ActionContext::system(),
                &crate::authz::model::ActorContext::system(),
                REFRESH_CREDITS_JOB_ID,
            )?;
        }
        Ok(JobExecutionOutcome::succeeded(json!({ "titles": titles })))
    }
}
