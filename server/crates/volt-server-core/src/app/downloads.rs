use anyhow::{Result, anyhow, bail};
use std::collections::HashSet;
use std::path::PathBuf;
use volt_model::common::time::TimestampMs;
use volt_model::identity::ids::UserId;
use volt_model::library::MediaSourceAvailability;
use volt_model::playback::model::PlaybackProfile;

use super::App;
use super::playback::{WATCHED_COMPLETION_DENOMINATOR, WATCHED_COMPLETION_NUMERATOR};
use crate::audit::model::ActionContext;
use crate::authz::model::ActorContext;
use crate::downloads::{OfflineDownloadRecord, PrepareRequest, PreparedFile};
use crate::identity::profile::ProfileError;
use crate::library::record::MediaSourceRecord;
use crate::library::repository::LibraryRepository;
use crate::personalization::model::{PersonalizedItemKind, PersonalizedItemRef};
use crate::playback::service::{
    OfflineDownloadPlan, OfflineMethod, OfflineQuality, ResolvedPlaybackItem,
    offline_source_details,
};

/// More than the longest season, and few enough to plan in one request.
const MAX_TITLES_PER_REQUEST: usize = 200;
const MAX_DOWNLOADS_PER_PERSON: u64 = 2_000;
/// Long enough for a season over a slow connection, with days when the phone is off.
const DOWNLOAD_TTL_MS: u64 = 30 * 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadOption {
    pub quality: OfflineQuality,
    pub estimated_bytes: u64,
    /// Whether the server makes a new file first, which takes a while.
    pub needs_preparing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadOptions {
    pub options: Vec<DownloadOption>,
    /// Titles of the request that can be downloaded.
    pub available: usize,
    /// Why the others, or all of them, can't be.
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartedDownload {
    pub id: String,
    pub item_ref: String,
    pub title: String,
    pub series_ref: Option<String>,
    pub series_title: Option<String>,
    pub season_number: Option<u32>,
    pub episode_number: Option<u32>,
    pub duration_ms: Option<u64>,
    /// The file name's extension.
    pub container: String,
    pub estimated_bytes: u64,
    pub needs_preparing: bool,
    pub position_ms: u64,
    pub played: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartedDownloads {
    pub downloads: Vec<StartedDownload>,
    /// Why some titles were left out.
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadFile {
    /// `revision` changes whenever the bytes do.
    Ready { path: PathBuf, revision: String },
    Preparing { percent: Option<u8> },
    Failed(String),
    /// The person may no longer download it.
    Denied,
    /// Expired, released, or no longer in the library.
    Gone,
}

/// What a device remembers about a title it played without the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfflineProgress {
    pub item_ref: String,
    /// `None` when it was not opened on the device.
    pub position_ms: Option<u64>,
    pub duration_ms: Option<u64>,
    pub watched_at_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncedProgress {
    pub item_ref: String,
    pub position_ms: u64,
    pub played: bool,
    /// When that was last true, or 0 if the title was never played.
    pub updated_at_ms: u64,
    /// `false` when the person may no longer keep the title on a device.
    pub allowed: bool,
}

enum DownloadSource {
    Found(Box<MediaSourceRecord>),
    Missing,
    Denied(&'static str),
}

const NOT_ALLOWED: &str = "Your account isn't allowed to download this.";
const NOT_AVAILABLE: &str = "This title isn't available on the server right now.";

impl App {
    pub fn download_options(
        &self,
        actor: &ActorContext,
        item_refs: &[String],
        profile: &PlaybackProfile,
    ) -> Result<DownloadOptions> {
        let (_, sources, mut message) = self.requested_download_sources(actor, item_refs)?;
        let mut available = 0;
        let mut options: Vec<DownloadOption> = Vec::new();
        for (index, (_, source)) in sources.iter().enumerate() {
            let plans = match OfflineQuality::ALL
                .iter()
                .map(|quality| {
                    self.playback
                        .offline_download_plan(actor, source, profile, *quality)
                })
                .collect::<Result<Vec<_>>>()
            {
                Ok(plans) => plans,
                Err(error) => {
                    message = Some(error.to_string());
                    continue;
                }
            };
            available += 1;
            if options.is_empty() {
                debug_assert!(index + 1 >= available);
                options = OfflineQuality::ALL
                    .iter()
                    .map(|quality| DownloadOption {
                        quality: *quality,
                        estimated_bytes: 0,
                        needs_preparing: false,
                    })
                    .collect();
            }
            for (option, plan) in options.iter_mut().zip(plans) {
                option.estimated_bytes += plan.estimated_bytes;
                option.needs_preparing |= plan.method != OfflineMethod::Direct;
            }
        }
        // A smaller quality that saves nothing is not a choice.
        let mut smallest = u64::MAX;
        options.retain(|option| {
            let smaller = option.estimated_bytes < smallest;
            smallest = smallest.min(option.estimated_bytes);
            smaller || option.quality == OfflineQuality::Original
        });
        Ok(DownloadOptions {
            options,
            available,
            message,
        })
    }

    pub fn start_downloads(
        &self,
        actor: &ActorContext,
        item_refs: &[String],
        quality: OfflineQuality,
        profile: &PlaybackProfile,
    ) -> Result<StartedDownloads> {
        let (user_id, sources, mut message) = self.requested_download_sources(actor, item_refs)?;
        let session_id = actor
            .session_id()
            .ok_or_else(|| anyhow!("Sign in to download videos."))?;
        let now_ms = TimestampMs::now().0;
        let store = &self.downloads.store;
        if store.count_for_user(user_id, now_ms)? + sources.len() as u64 > MAX_DOWNLOADS_PER_PERSON {
            bail!("You have too many unfinished downloads. Remove some and try again.");
        }
        let mut records = Vec::with_capacity(sources.len());
        let mut downloads = Vec::with_capacity(sources.len());
        for (item, source) in sources {
            let plan = match self
                .playback
                .offline_download_plan(actor, &source, profile, quality)
            {
                Ok(plan) => plan,
                Err(error) => {
                    message = Some(error.to_string());
                    continue;
                }
            };
            let prepared_key = plan.prepared_key(&source)?;
            if let Some(key) = &prepared_key {
                self.downloads.forget_failure(key);
            }
            let id = random_id()?;
            downloads.push(self.started_download(user_id, id.clone(), &item, &source, &plan)?);
            records.push(OfflineDownloadRecord {
                id,
                user_id,
                session_id,
                media_source_id: source.id,
                item_ref: item.item_ref(),
                plan,
                prepared_key,
                created_at_ms: now_ms,
                expires_at_ms: now_ms + DOWNLOAD_TTL_MS,
            });
        }
        if downloads.is_empty() {
            bail!(message.unwrap_or_else(|| NOT_AVAILABLE.to_string()));
        }
        store.insert(records)?;
        Ok(StartedDownloads { downloads, message })
    }

    /// The file behind a download link. The link alone is not enough: the person must still
    /// be signed in on that device and allowed to download the title.
    pub fn download_file(&self, id: &str, request_is_remote: bool) -> Result<DownloadFile> {
        let Some(record) = self.download_record(id)? else {
            return Ok(DownloadFile::Gone);
        };
        let Ok(actor) = self
            .identity
            .actor_for_active_session(record.session_id, request_is_remote)
        else {
            return Ok(DownloadFile::Denied);
        };
        let Some(item) = PersonalizedItemRef::parse(&record.item_ref) else {
            return Ok(DownloadFile::Gone);
        };
        let source = match self.download_source(&actor, &item)? {
            DownloadSource::Found(source) if source.id == record.media_source_id => source,
            DownloadSource::Found(_) | DownloadSource::Missing => return Ok(DownloadFile::Gone),
            DownloadSource::Denied(_) => return Ok(DownloadFile::Denied),
        };
        let current_key = record.plan.prepared_key(&source)?;
        if current_key != record.prepared_key {
            // The film was replaced, and the plan was made for the old one.
            return Ok(DownloadFile::Gone);
        }
        let Some(key) = current_key else {
            return Ok(DownloadFile::Ready {
                path: PathBuf::from(&source.path),
                revision: blake3::hash(source.file_signature.as_bytes()).to_hex()[..32].to_string(),
            });
        };
        let revision = key[..32].to_string();
        let duration_ms = offline_source_details(&source)?.duration_ms;
        Ok(
            match self.downloads.prepared_file(PrepareRequest {
                key,
                source: *source,
                plan: record.plan,
                duration_ms,
                may_convert: actor.transcoding_allowed,
            }) {
                PreparedFile::Ready(path) => DownloadFile::Ready { path, revision },
                PreparedFile::Preparing { percent } => DownloadFile::Preparing { percent },
                PreparedFile::Failed(message) => DownloadFile::Failed(message),
            },
        )
    }

    /// Called once the device has the whole file, or doesn't want it any more. Knowing the
    /// link is enough, so that a device can still tidy up after signing out.
    pub fn release_download(&self, id: &str) -> Result<()> {
        if let Some(record) = self.download_record(id)? {
            self.downloads
                .release(&record.id, record.prepared_key.as_deref())?;
        }
        Ok(())
    }

    fn download_record(&self, id: &str) -> Result<Option<OfflineDownloadRecord>> {
        if id.len() != 64 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Ok(None);
        }
        self.downloads.store.get(id, TimestampMs::now().0)
    }

    /// Brings together what was watched on the device and what was watched elsewhere. The
    /// later one wins, by the server's clock: `device_now_ms` shows how far the device's is off.
    pub fn sync_offline_progress(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        device_now_ms: u64,
        entries: &[OfflineProgress],
    ) -> Result<Vec<SyncedProgress>> {
        self.authz
            .ensure_authenticated(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        let user_id = actor
            .user_id()
            .ok_or_else(|| anyhow!("Sign in to sync downloads."))?;
        if entries.len() > MAX_TITLES_PER_REQUEST {
            bail!("At most {MAX_TITLES_PER_REQUEST} titles can be synced at once.");
        }
        let now_ms = TimestampMs::now().0;
        entries
            .iter()
            .map(|entry| {
                self.sync_offline_title(action_context, actor, user_id, now_ms, device_now_ms, entry)
            })
            .collect()
    }

    fn sync_offline_title(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        user_id: UserId,
        now_ms: u64,
        device_now_ms: u64,
        entry: &OfflineProgress,
    ) -> Result<SyncedProgress> {
        let mut synced = SyncedProgress {
            item_ref: entry.item_ref.clone(),
            position_ms: entry.position_ms.unwrap_or(0),
            played: false,
            updated_at_ms: 0,
            allowed: true,
        };
        let Some(item) = downloadable_item(&entry.item_ref) else {
            bail!("This isn't a title that can be downloaded.");
        };
        // A title that left the library stays on the device: nobody took it away from them.
        let Some(resolved) = self.resolved_download_item(&item)? else {
            return Ok(synced);
        };
        if self.download_denial(actor, &item, &resolved)?.is_some() {
            synced.allowed = false;
            return Ok(synced);
        }

        let item_ref = item.item_ref();
        let bookmark = self.playback.bookmark_for_item(user_id, &resolved)?;
        let watched = self.personalization.user_item_data(user_id, &item)?;
        let known_at_ms = bookmark
            .as_ref()
            .map_or(0, |bookmark| bookmark.updated_at_ms.0)
            .max(watched.last_played_at_ms.unwrap_or(0));
        if let (Some(position_ms), Some(watched_at_ms)) = (entry.position_ms, entry.watched_at_ms) {
            let age_ms = device_now_ms.saturating_sub(watched_at_ms);
            let watched_at_ms = now_ms.saturating_sub(age_ms);
            if watched_at_ms > known_at_ms {
                let finished = entry.duration_ms.is_some_and(|duration_ms| {
                    duration_ms > 0
                        && position_ms.saturating_mul(WATCHED_COMPLETION_DENOMINATOR)
                            >= duration_ms.saturating_mul(WATCHED_COMPLETION_NUMERATOR)
                });
                let position_ms = if finished {
                    self.set_user_item_played_with_action(
                        action_context,
                        actor,
                        &item_ref,
                        true,
                        Some(watched_at_ms),
                    )?;
                    0
                } else {
                    position_ms
                };
                let saved = self.set_playback_bookmark_position_at(
                    action_context,
                    actor,
                    &item.item_id,
                    position_ms,
                    watched_at_ms,
                )?;
                synced.position_ms = saved.map_or(0, |bookmark| bookmark.position_ms);
                synced.played = finished || watched.played;
                synced.updated_at_ms = watched_at_ms;
                return Ok(synced);
            }
        }
        synced.position_ms = bookmark.map_or(0, |bookmark| bookmark.position_ms);
        synced.played = watched.played;
        synced.updated_at_ms = known_at_ms;
        Ok(synced)
    }

    #[allow(clippy::type_complexity)]
    fn requested_download_sources(
        &self,
        actor: &ActorContext,
        item_refs: &[String],
    ) -> Result<(
        UserId,
        Vec<(PersonalizedItemRef, MediaSourceRecord)>,
        Option<String>,
    )> {
        self.authz
            .ensure_authenticated(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        let user_id = actor
            .user_id()
            .ok_or_else(|| anyhow!("Sign in to download videos."))?;
        if item_refs.is_empty() || item_refs.len() > MAX_TITLES_PER_REQUEST {
            bail!("Between 1 and {MAX_TITLES_PER_REQUEST} titles can be downloaded at once.");
        }
        let mut seen = HashSet::new();
        let mut sources = Vec::with_capacity(item_refs.len());
        let mut message = None;
        for item_ref in item_refs.iter().filter(|item_ref| seen.insert(item_ref.trim())) {
            let item = downloadable_item(item_ref)
                .ok_or_else(|| anyhow!("Choose a film, or the episodes of a show."))?;
            match self.download_source(actor, &item)? {
                DownloadSource::Found(source) => sources.push((item, *source)),
                DownloadSource::Missing => message = Some(NOT_AVAILABLE.to_string()),
                DownloadSource::Denied(reason) => message = Some(reason.to_string()),
            }
        }
        Ok((user_id, sources, message))
    }

    fn resolved_download_item(
        &self,
        item: &PersonalizedItemRef,
    ) -> Result<Option<ResolvedPlaybackItem>> {
        match self.playback.resolve_item(&item.item_id) {
            Ok(resolved) => Ok(Some(resolved)),
            Err(error) if error.to_string() == "media item not found" => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Why this person may not have the title on a device. Other failures stay errors, so a
    /// database problem never looks like a reason to delete someone's downloads.
    fn download_denial(
        &self,
        actor: &ActorContext,
        item: &PersonalizedItemRef,
        resolved: &ResolvedPlaybackItem,
    ) -> Result<Option<&'static str>> {
        if self
            .authz
            .can_download_library(actor, resolved.library_root_id)
            .is_err()
        {
            return Ok(Some(NOT_ALLOWED));
        }
        match self.ensure_item_age(actor, &item.item_ref()) {
            Ok(()) => Ok(None),
            Err(error)
                if matches!(
                    error.downcast_ref::<ProfileError>(),
                    Some(ProfileError::ContentRestricted)
                ) =>
            {
                Ok(Some(NOT_ALLOWED))
            }
            Err(error) => Err(error),
        }
    }

    fn download_source(
        &self,
        actor: &ActorContext,
        item: &PersonalizedItemRef,
    ) -> Result<DownloadSource> {
        let Some(resolved) = self.resolved_download_item(item)? else {
            return Ok(DownloadSource::Missing);
        };
        if let Some(reason) = self.download_denial(actor, item, &resolved)? {
            return Ok(DownloadSource::Denied(reason));
        }
        // A merged version may live in a library that this person can't use.
        Ok(resolved
            .media_sources
            .into_iter()
            .filter(|source| source.availability == MediaSourceAvailability::Available)
            .find(|source| {
                source.library_root_id == resolved.library_root_id
                    || self
                        .authz
                        .can_download_library(actor, source.library_root_id)
                        .is_ok()
            })
            .map_or(DownloadSource::Missing, |source| {
                DownloadSource::Found(Box::new(source))
            }))
    }

    fn started_download(
        &self,
        user_id: UserId,
        id: String,
        item: &PersonalizedItemRef,
        source: &MediaSourceRecord,
        plan: &OfflineDownloadPlan,
    ) -> Result<StartedDownload> {
        let repository = self.library.repository();
        let missing = || anyhow!(NOT_AVAILABLE);
        let (title, series, numbers) = match item.kind {
            PersonalizedItemKind::Episode => {
                let episode = repository
                    .get_episode(item.item_id.parse()?)?
                    .ok_or_else(missing)?;
                let season = repository.get_season(episode.season_id)?;
                (
                    episode.title,
                    repository.get_series(episode.series_id)?,
                    Some((season.map(|season| season.season_number), episode.episode_number)),
                )
            }
            PersonalizedItemKind::Movie | PersonalizedItemKind::Series => (
                repository
                    .get_movie(item.item_id.parse()?)?
                    .ok_or_else(missing)?
                    .title,
                None,
                None,
            ),
        };
        let position_ms = match self.resolved_download_item(item)? {
            Some(resolved) => self
                .playback
                .bookmark_for_item(user_id, &resolved)?
                .map_or(0, |bookmark| bookmark.position_ms),
            None => 0,
        };
        let container = match plan.method {
            OfflineMethod::Direct => std::path::Path::new(&source.path)
                .extension()
                .and_then(|extension| extension.to_str())
                .map(str::to_ascii_lowercase)
                .filter(|extension| extension.bytes().all(|byte| byte.is_ascii_alphanumeric()))
                .unwrap_or_else(|| "mp4".to_string()),
            OfflineMethod::Remux | OfflineMethod::Convert => "mp4".to_string(),
        };
        Ok(StartedDownload {
            id,
            item_ref: item.item_ref(),
            title,
            series_ref: series.as_ref().map(|series| format!("series:{}", series.id)),
            series_title: series.map(|series| series.title),
            season_number: numbers.and_then(|(season, _)| season),
            episode_number: numbers.map(|(_, episode)| episode),
            duration_ms: offline_source_details(source)?.duration_ms,
            container,
            estimated_bytes: plan.estimated_bytes,
            needs_preparing: plan.method != OfflineMethod::Direct,
            position_ms,
            played: self.personalization.user_item_data(user_id, item)?.played,
        })
    }
}

fn downloadable_item(item_ref: &str) -> Option<PersonalizedItemRef> {
    PersonalizedItemRef::parse(item_ref.trim())
        .filter(|item| item.kind != PersonalizedItemKind::Series)
}

/// The link is the only key a download needs, so it is as long as a session secret.
fn random_id() -> Result<String> {
    let mut random = [0u8; 32];
    aws_lc_rs::rand::fill(&mut random).map_err(|_| anyhow!("no secure random numbers"))?;
    Ok(random.iter().map(|byte| format!("{byte:02x}")).collect())
}
