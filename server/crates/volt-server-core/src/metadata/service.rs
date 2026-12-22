use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use volt_model::common::time::TimestampMs;
use volt_model::library::{
    LibraryItemKind, MediaSourceTechnicalDetails, MetadataEnrichmentState,
};

use super::artwork_cache::{ArtworkCache, ProviderArtwork};
use super::filename::{parse_media_path, split_movie_title_and_year, tagged_id};
use crate::library::record::IngestCandidateWithSourceRecord;
use crate::library::repository::LibraryRepository;
use crate::metadata::model::{
    CandidateContext, EnrichmentOutcome, EpisodeSeed, MetadataResolutionReport, MetadataSeed,
    MovieSeed, ResolvedEpisodeMetadata, ResolvedExternalRef, ResolvedMetadata,
    ResolvedMovieMetadata, ResolvedSeriesMetadata, TitleKind, TitleMatch, TitlePin, TitleRef, WantedTitle,
};

/// Titles from TMDB are refreshed weekly. They change rarely and TMDB asks clients to
/// keep request numbers down.
const TMDB_REFRESH_AFTER: Duration = Duration::from_secs(7 * 24 * 60 * 60);

type Provider = Arc<dyn MetadataEnrichmentProvider>;

#[derive(Debug, Clone)]
pub struct MetadataService<R, Resolver = LocalMetadataResolver> {
    repository: R,
    resolver: Resolver,
    /// Metadata sources, the preferred one first.
    providers: Vec<Provider>,
    local_video: Option<super::local_video::LocalVideoMetadata>,
    artwork: Option<ArtworkCache>,
}

impl<R> MetadataService<R, LocalMetadataResolver>
where
    R: LibraryRepository,
{
    pub fn new(repository: R) -> Self {
        Self::with_providers(repository, Vec::new())
    }

    pub fn with_provider(repository: R, provider: Option<Provider>) -> Self {
        Self::with_providers(repository, provider.into_iter().collect())
    }

    /// Looks titles up in `providers`, trying the next one when a source does not know
    /// the title.
    pub fn with_providers(repository: R, providers: Vec<Provider>) -> Self {
        Self {
            repository,
            resolver: LocalMetadataResolver,
            providers,
            local_video: None,
            artwork: None,
        }
    }
}

/// A file waiting for its title, with what is known about it.
struct PendingFile<Seed> {
    candidate: IngestCandidateWithSourceRecord,
    seed: Seed,
    context: CandidateContext,
    /// An id written in the file or folder name.
    tagged: Option<TitleRef>,
}

type PendingMovie = PendingFile<MovieSeed>;
type PendingEpisode = PendingFile<EpisodeSeed>;

impl<R, Resolver> MetadataService<R, Resolver>
where
    R: LibraryRepository,
    Resolver: MetadataResolver,
{
    pub fn with_resolver_and_provider(
        repository: R,
        resolver: Resolver,
        provider: Option<Provider>,
    ) -> Self {
        Self {
            repository,
            resolver,
            providers: provider.into_iter().collect(),
            local_video: None,
            artwork: None,
        }
    }

    pub fn with_local_video(mut self, config: &crate::config::AppConfig) -> Self {
        self.local_video = Some(super::local_video::LocalVideoMetadata::new(config));
        self
    }

    /// Keeps pictures an admin chose when a refresh brings new artwork.
    pub fn with_artwork(mut self, artwork: ArtworkCache) -> Self {
        self.artwork = Some(artwork);
        self
    }

    pub fn repository(&self) -> &R {
        &self.repository
    }

    /// The sources that can answer now, the preferred one first.
    pub fn ready_providers(&self) -> impl Iterator<Item = &Provider> {
        self.providers.iter().filter(|provider| provider.is_ready())
    }

    fn local_poster(&self, source: crate::library::record::MediaSourceRecord) -> Option<String> {
        let local = self.local_video.as_ref()?;
        let source = crate::library::service::media_source_summary_from_record(source);
        local
            .thumbnail(&source)
            .inspect_err(|error| {
                tracing::debug!(source_id = %source.id, %error, "local video artwork unavailable");
            })
            .ok()
            .map(|_| format!("/artwork/local/source/{}", source.id))
    }

    pub fn queue_periodic_hydration(&self) -> Result<u64> {
        if self.ready_providers().next().is_none() {
            return Ok(0);
        }
        let fresh_since = TimestampMs::now()
            .0
            .saturating_sub(TMDB_REFRESH_AFTER.as_millis() as u64);
        self.repository
            .queue_metadata_hydration(super::tmdb::TMDB_PROVIDER_KEY, fresh_since)
    }

    pub fn resolve_pending_metadata(&self, limit: u32) -> Result<MetadataResolutionReport> {
        let pending = self
            .repository
            .list_pending_metadata_candidates(limit.max(1))?;
        self.resolve_candidates(pending)
    }

    /// Resolves up to `limit` files of one title now.
    pub fn resolve_title(
        &self,
        kind: LibraryItemKind,
        id: &str,
        limit: usize,
    ) -> Result<MetadataResolutionReport> {
        let mut candidates = self.repository.list_title_candidates(kind, id)?;
        candidates.truncate(limit);
        self.resolve_candidates(candidates)
    }

    fn resolve_candidates(
        &self,
        pending: Vec<IngestCandidateWithSourceRecord>,
    ) -> Result<MetadataResolutionReport> {
        let mut report = MetadataResolutionReport::default();
        let mut movies = Vec::<PendingMovie>::new();
        let mut episodes = Vec::<PendingEpisode>::new();
        let mut youtube_roots = std::collections::HashMap::new();
        let contexts = self.repository.candidate_contexts(&pending)?;
        for (candidate, context) in pending.into_iter().zip(contexts) {
            report.attempted_candidates += 1;
            report.last_candidate_id = Some(candidate.candidate.id);

            let id = candidate.source.library_root_id;
            let youtube = match youtube_roots.entry(id) {
                std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
                std::collections::hash_map::Entry::Vacant(entry) => *entry.insert(
                    self.repository
                        .get_root(id)?
                        .is_some_and(|root| root.collection_type.as_deref() == Some("youtube")),
                ),
            };
            if youtube {
                self.resolve_youtube(candidate, &mut report)?;
                continue;
            }
            let path = candidate.source.relative_path.clone();
            match self.resolver.extract_seed(&candidate) {
                Ok(MetadataSeed::Movie(seed)) => movies.push(PendingFile {
                    candidate,
                    seed,
                    context,
                    tagged: tagged_id(&path, false),
                }),
                Ok(MetadataSeed::Episode(mut seed)) => {
                    if let Some((season, episode)) = context.episode_number {
                        seed.season_number = season;
                        seed.episode_number = episode;
                        seed.aired_on = None;
                    }
                    episodes.push(PendingFile {
                        candidate,
                        seed,
                        context,
                        tagged: tagged_id(&path, true),
                    });
                }
                Err(_) => {
                    self.repository
                        .mark_metadata_failed(candidate.candidate.id)?;
                    report.failed_candidates += 1;
                }
            }
        }

        let outcomes = self.enrich_movies(&movies, &mut report);
        for (file, outcome) in movies.into_iter().zip(outcomes) {
            self.save_movie(file, outcome, &mut report)?;
        }
        let outcomes = self.enrich_episodes(&episodes, &mut report);
        for (file, outcome) in episodes.into_iter().zip(outcomes) {
            self.save_episode(file, outcome, &mut report)?;
        }
        Ok(report)
    }

    fn resolve_youtube(
        &self,
        candidate: IngestCandidateWithSourceRecord,
        report: &mut MetadataResolutionReport,
    ) -> Result<()> {
        let info = self
            .local_video
            .as_ref()
            .map(|local| local.download_info(&candidate.source.path))
            .unwrap_or_default();
        let release_date = info.release_date().map(|date| date.to_string());
        let seed = MovieSeed {
            release_year: info.release_year(),
            title: info
                .title
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| candidate.source.display_name.clone()),
        };
        let mut metadata = self.resolver.resolve_movie_fallback(&candidate, &seed)?;
        metadata.studio = info.channel;
        metadata.summary = info.description;
        metadata.provider = Some("local-youtube".into());
        metadata.poster_url = self.local_poster(candidate.source);
        if let Ok(movie) = self
            .repository
            .resolve_movie_candidate(candidate.candidate.id, &metadata)
        {
            self.repository
                .set_movie_release_date(movie.id, release_date)?;
            report.resolved_movies += 1;
            report.local_fallback_movies += 1;
        } else {
            self.repository
                .mark_metadata_failed(candidate.candidate.id)?;
            report.failed_candidates += 1;
        }
        Ok(())
    }

    fn save_movie(
        &self,
        file: PendingMovie,
        outcome: Option<EnrichmentOutcome<ResolvedMovieMetadata>>,
        report: &mut MetadataResolutionReport,
    ) -> Result<()> {
        let mut metadata = match count_outcome(outcome, report) {
            Some(metadata) => metadata,
            None => self
                .resolver
                .resolve_movie_fallback(&file.candidate, &file.seed)?,
        };
        if metadata.poster_url.is_none() {
            metadata.poster_url = self.local_poster(file.candidate.source);
        }
        let candidate_id = file.candidate.candidate.id;
        let title = file.context.title_id.and_then(|id| id.parse().ok());
        match self
            .repository
            .resolve_movie_candidate_into(candidate_id, &metadata, title)
        {
            Ok(movie) => {
                report.resolved_movies += 1;
                if metadata.enrichment_state == MetadataEnrichmentState::SmgEnriched {
                    report.smg_enriched_movies += 1;
                } else {
                    report.local_fallback_movies += 1;
                }
                if let Some(poster) =
                    self.rebased_poster(movie.poster_url.as_deref(), metadata.poster_url.as_deref())
                {
                    self.repository
                        .update_movie_poster_url(movie.id, Some(&poster))?;
                }
            }
            Err(error) => {
                tracing::warn!(%candidate_id, %error, "movie metadata could not be saved");
                self.repository.mark_metadata_failed(candidate_id)?;
                report.failed_candidates += 1;
            }
        }
        Ok(())
    }

    fn save_episode(
        &self,
        file: PendingEpisode,
        outcome: Option<EnrichmentOutcome<ResolvedEpisodeMetadata>>,
        report: &mut MetadataResolutionReport,
    ) -> Result<()> {
        let mut metadata = match count_outcome(outcome, report) {
            Some(metadata) => metadata,
            None => self
                .resolver
                .resolve_episode_fallback(&file.candidate, &file.seed)?,
        };
        if metadata.series.poster_url.is_none() {
            metadata.series.poster_url = self.local_poster(file.candidate.source);
        }
        let candidate_id = file.candidate.candidate.id;
        let series = file.context.title_id.and_then(|id| id.parse().ok());
        match self
            .repository
            .resolve_episode_candidate_into(candidate_id, &metadata, series)
        {
            Ok(episode) => {
                report.resolved_episodes += 1;
                if metadata.series.enrichment_state == MetadataEnrichmentState::SmgEnriched {
                    report.smg_enriched_episodes += 1;
                } else {
                    report.local_fallback_episodes += 1;
                }
                let incoming = metadata.series.poster_url.as_deref();
                if self.artwork.is_some() && incoming.is_some() {
                    let current = self
                        .repository
                        .get_series(episode.series_id)?
                        .and_then(|series| series.poster_url);
                    if let Some(poster) = self.rebased_poster(current.as_deref(), incoming) {
                        self.repository
                            .update_series_poster_url(episode.series_id, Some(&poster))?;
                    }
                }
            }
            Err(error) => {
                tracing::warn!(%candidate_id, %error, "episode metadata could not be saved");
                self.repository.mark_metadata_failed(candidate_id)?;
                report.failed_candidates += 1;
            }
        }
        Ok(())
    }

    /// The new address of a title whose picture an admin chose, after a refresh brought
    /// other artwork and details. None when nothing changed.
    fn rebased_poster(&self, current: Option<&str>, incoming: Option<&str>) -> Option<String> {
        let (current, incoming) = (current?, incoming?);
        if current == incoming {
            return None;
        }
        self.artwork
            .as_ref()?
            .rebase_custom(current, incoming)
            .inspect_err(|error| tracing::warn!(%error, "chosen artwork could not be refreshed"))
            .ok()
            .flatten()
            .filter(|poster| poster != current)
    }

    /// Looks one title up by its id, in every source that knows that kind of id.
    pub fn movie_by_ref(&self, reference: &TitleRef) -> Result<Option<ResolvedMovieMetadata>> {
        self.first_answer(|provider| provider.movie_by_ref(reference))
    }

    pub fn episodes_by_ref(
        &self,
        reference: &TitleRef,
        seeds: &[EpisodeSeed],
    ) -> Result<Option<Vec<ResolvedEpisodeMetadata>>> {
        self.first_answer(|provider| provider.episodes_by_ref(reference, seeds))
    }

    /// The first source with an answer. A failure counts only when no source has one.
    pub fn first_answer<T>(
        &self,
        ask: impl Fn(&dyn MetadataEnrichmentProvider) -> Result<Option<T>>,
    ) -> Result<Option<T>> {
        let mut failure = None;
        for provider in self.ready_providers() {
            match ask(provider.as_ref()) {
                Ok(Some(answer)) => return Ok(Some(answer)),
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(provider = provider.key(), %error, "metadata lookup failed");
                    failure = Some(error);
                }
            }
        }
        failure.map_or(Ok(None), Err)
    }

    fn enrich_movies(
        &self,
        files: &[PendingMovie],
        report: &mut MetadataResolutionReport,
    ) -> Vec<Option<EnrichmentOutcome<ResolvedMovieMetadata>>> {
        self.enrich(
            files,
            report,
            |seed| (seed.title.clone(), seed.release_year),
            |reference, seeds| {
                Ok(self
                    .movie_by_ref(reference)?
                    .map(|movie| vec![movie; seeds.len()]))
            },
            |provider, seeds| provider.enrich_movies(seeds),
        )
    }

    fn enrich_episodes(
        &self,
        files: &[PendingEpisode],
        report: &mut MetadataResolutionReport,
    ) -> Vec<Option<EnrichmentOutcome<ResolvedEpisodeMetadata>>> {
        self.enrich(
            files,
            report,
            |seed| {
                (
                    seed.series_title.clone(),
                    seed.season_number,
                    seed.episode_number,
                )
            },
            |reference, seeds| self.episodes_by_ref(reference, seeds),
            |provider, seeds| provider.enrich_episodes(seeds),
        )
    }

    /// Finds each file's title: by the match an admin chose, by an id in the file name,
    /// then by name in each source. None means no source was asked.
    fn enrich<Seed: Clone, Key: Ord, T: Clone>(
        &self,
        files: &[PendingFile<Seed>],
        report: &mut MetadataResolutionReport,
        key: impl Fn(&Seed) -> Key,
        by_ref: impl Fn(&TitleRef, &[Seed]) -> Result<Option<Vec<T>>>,
        by_name: impl Fn(
            &dyn MetadataEnrichmentProvider,
            &[Seed],
        ) -> Result<(Vec<EnrichmentOutcome<T>>, u32, u32)>,
    ) -> Vec<Option<EnrichmentOutcome<T>>> {
        let mut outcomes = vec![None; files.len()];
        let mut open = vec![true; files.len()];

        let mut known = BTreeMap::<(TitleRef, bool), Vec<usize>>::new();
        for (index, file) in files.iter().enumerate() {
            match (&file.context.pin, &file.tagged) {
                (Some(TitlePin::FileDetails), _) => open[index] = false,
                (Some(TitlePin::Title(reference)), _) => {
                    // A chosen match is final. When it cannot be read now, the title keeps
                    // what it has instead of being searched by name again.
                    open[index] = false;
                    known
                        .entry((reference.clone(), true))
                        .or_default()
                        .push(index);
                }
                (None, Some(reference)) => known
                    .entry((reference.clone(), false))
                    .or_default()
                    .push(index),
                (None, None) => {}
            }
        }
        for ((reference, chosen), indexes) in known {
            let seeds = indexes
                .iter()
                .map(|index| files[*index].seed.clone())
                .collect::<Vec<_>>();
            report.detail_hydrations_sent = report.detail_hydrations_sent.saturating_add(1);
            match by_ref(&reference, &seeds) {
                Ok(Some(values)) => {
                    for (index, value) in indexes.into_iter().zip(values) {
                        outcomes[index] = Some(EnrichmentOutcome::Enriched(value));
                        open[index] = false;
                    }
                }
                Ok(None) if chosen => {
                    for index in indexes {
                        outcomes[index] = Some(EnrichmentOutcome::NoMatch);
                    }
                }
                Err(error) if chosen => {
                    for index in indexes {
                        outcomes[index] = Some(EnrichmentOutcome::ProviderError(error.to_string()));
                    }
                }
                Ok(None) | Err(_) => {}
            }
        }

        for provider in self.ready_providers() {
            let asked = (0..files.len())
                .filter(|index| open[*index])
                .collect::<Vec<_>>();
            if asked.is_empty() {
                break;
            }
            let mut seeds = Vec::new();
            let mut unique = BTreeMap::new();
            let positions = asked
                .iter()
                .map(|index| {
                    let seed = &files[*index].seed;
                    *unique.entry(key(seed)).or_insert_with(|| {
                        seeds.push(seed.clone());
                        seeds.len() - 1
                    })
                })
                .collect::<Vec<_>>();
            // A source that is down must not block the catalogue: the next source or the
            // file's own details are used, and periodic hydration tries again later.
            let results = match by_name(provider.as_ref(), &seeds) {
                Ok((results, searches, details)) => {
                    report.batch_search_requests_sent =
                        report.batch_search_requests_sent.saturating_add(searches);
                    report.detail_hydrations_sent =
                        report.detail_hydrations_sent.saturating_add(details);
                    results
                }
                Err(error) => {
                    tracing::warn!(
                        provider = provider.key(), %error, titles = seeds.len(),
                        "metadata source failed"
                    );
                    vec![EnrichmentOutcome::ProviderError(error.to_string()); seeds.len()]
                }
            };
            for (index, position) in asked.into_iter().zip(positions) {
                let Some(outcome) = results.get(position).cloned() else {
                    continue;
                };
                open[index] = match &outcome {
                    EnrichmentOutcome::Enriched(_) => false,
                    // An outage must not swap a title over to another source.
                    EnrichmentOutcome::ProviderError(_) => {
                        files[index].context.provider.as_deref() != Some(provider.key())
                    }
                    EnrichmentOutcome::NoMatch | EnrichmentOutcome::Ambiguous => true,
                };
                outcomes[index] = Some(outcome);
            }
        }
        outcomes
    }
}

/// Counts a lookup result and returns the details it found.
fn count_outcome<T>(
    outcome: Option<EnrichmentOutcome<T>>,
    report: &mut MetadataResolutionReport,
) -> Option<T> {
    match outcome {
        Some(EnrichmentOutcome::Enriched(value)) => return Some(value),
        Some(EnrichmentOutcome::NoMatch) => report.provider_misses += 1,
        Some(EnrichmentOutcome::Ambiguous) => report.provider_ambiguities += 1,
        Some(EnrichmentOutcome::ProviderError(_)) => report.provider_errors += 1,
        None => {}
    }
    None
}

/// A database of films and shows. Only the two `enrich` functions are required.
pub trait MetadataEnrichmentProvider: Send + Sync + std::fmt::Debug {
    /// The name saved with every title this source supplied.
    fn key(&self) -> &'static str {
        super::smg::SMG_PROVIDER_KEY
    }

    /// False when the source has no key or address and need not be asked.
    fn is_ready(&self) -> bool {
        true
    }

    fn enrich_movies(
        &self,
        seeds: &[MovieSeed],
    ) -> Result<(Vec<EnrichmentOutcome<ResolvedMovieMetadata>>, u32, u32)>;

    fn enrich_episodes(
        &self,
        seeds: &[EpisodeSeed],
    ) -> Result<(Vec<EnrichmentOutcome<ResolvedEpisodeMetadata>>, u32, u32)>;

    /// None when this source does not know the id.
    fn movie_by_ref(&self, _reference: &TitleRef) -> Result<Option<ResolvedMovieMetadata>> {
        Ok(None)
    }

    /// One entry for each seed. Episodes the source does not list keep their file name.
    fn episodes_by_ref(
        &self,
        _reference: &TitleRef,
        _seeds: &[EpisodeSeed],
    ) -> Result<Option<Vec<ResolvedEpisodeMetadata>>> {
        Ok(None)
    }

    /// Search results for an admin to choose from.
    fn search_titles(
        &self,
        _kind: TitleKind,
        _query: &str,
        _year: Option<u16>,
    ) -> Result<Vec<TitleMatch>> {
        Ok(Vec::new())
    }

    fn title_by_ref(&self, _kind: TitleKind, _reference: &TitleRef) -> Result<Option<TitleMatch>> {
        Ok(None)
    }

    /// A title that need not be in any library. Saves nothing.
    fn wanted_title(&self, _kind: TitleKind, _reference: &TitleRef) -> Result<Option<WantedTitle>> {
        Ok(None)
    }

    /// Pictures of a title for an admin to choose from.
    fn artwork_options(
        &self,
        _kind: TitleKind,
        _references: &[TitleRef],
    ) -> Result<Vec<ProviderArtwork>> {
        Ok(Vec::new())
    }
}

pub trait MetadataResolver: Send + Sync + Clone + std::fmt::Debug {
    fn extract_seed(&self, candidate: &IngestCandidateWithSourceRecord) -> Result<MetadataSeed>;

    fn resolve_movie_fallback(
        &self,
        candidate: &IngestCandidateWithSourceRecord,
        seed: &crate::metadata::model::MovieSeed,
    ) -> Result<ResolvedMovieMetadata>;

    fn resolve_episode_fallback(
        &self,
        candidate: &IngestCandidateWithSourceRecord,
        seed: &EpisodeSeed,
    ) -> Result<ResolvedEpisodeMetadata>;

    fn resolve(&self, candidate: &IngestCandidateWithSourceRecord) -> Result<ResolvedMetadata> {
        match self.extract_seed(candidate)? {
            MetadataSeed::Movie(seed) => Ok(ResolvedMetadata::Movie(
                self.resolve_movie_fallback(candidate, &seed)?,
            )),
            MetadataSeed::Episode(seed) => Ok(ResolvedMetadata::Episode(
                self.resolve_episode_fallback(candidate, &seed)?,
            )),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct LocalMetadataResolver;

impl MetadataResolver for LocalMetadataResolver {
    fn extract_seed(&self, candidate: &IngestCandidateWithSourceRecord) -> Result<MetadataSeed> {
        parse_media_path(&candidate.source.relative_path)
    }

    fn resolve_movie_fallback(
        &self,
        _candidate: &IngestCandidateWithSourceRecord,
        seed: &crate::metadata::model::MovieSeed,
    ) -> Result<ResolvedMovieMetadata> {
        Ok(ResolvedMovieMetadata {
            title: seed.title.clone(),
            sort_title: None,
            summary: None,
            release_year: seed.release_year,
            poster_url: None,
            runtime_ms: None,
            status: None,
            studio: None,
            genres: Vec::new(),
            language: None,
            external_refs: Vec::new(),
            enrichment_state: MetadataEnrichmentState::LocalFallback,
            provider: None,
            enriched_at_ms: TimestampMs::now().0,
        })
    }

    fn resolve_episode_fallback(
        &self,
        candidate: &IngestCandidateWithSourceRecord,
        seed: &EpisodeSeed,
    ) -> Result<ResolvedEpisodeMetadata> {
        let (title, year) = split_movie_title_and_year(&seed.series_title);
        Ok(ResolvedEpisodeMetadata {
            series: ResolvedSeriesMetadata {
                title,
                sort_title: None,
                summary: None,
                year,
                first_aired_on: None,
                poster_url: None,
                runtime_ms: None,
                status: None,
                network: None,
                country: None,
                language: None,
                external_refs: Vec::new(),
                enrichment_state: MetadataEnrichmentState::LocalFallback,
                provider: None,
                enriched_at_ms: TimestampMs::now().0,
            },
            season_number: seed.season_number,
            episode_number: seed.episode_number,
            absolute_number: None,
            title: seed.episode_title.clone(),
            summary: None,
            runtime_ms: source_runtime_ms(candidate),
            aired_on: seed.aired_on.clone(),
            is_filler: false,
            is_recap: false,
            external_refs: Vec::new(),
            enrichment_state: MetadataEnrichmentState::LocalFallback,
            provider: None,
            enriched_at_ms: TimestampMs::now().0,
        })
    }
}

fn source_runtime_ms(candidate: &IngestCandidateWithSourceRecord) -> Option<u64> {
    candidate
        .source
        .technical_details_json
        .as_deref()
        .and_then(|json| serde_json::from_str::<MediaSourceTechnicalDetails>(json).ok())
        .and_then(|details| details.duration_ms)
}

pub fn smg_ref(namespace: impl Into<String>, value: impl Into<String>) -> ResolvedExternalRef {
    ResolvedExternalRef {
        namespace: namespace.into(),
        value: value.into(),
    }
}

#[cfg(test)]
mod tests {
    use anyhow::Result;
    use volt_model::identity::ids::{IngestCandidateId, LibraryId, MediaSourceId};
    use volt_model::library::{
        IngestStatus, MediaSourceAvailability, MediaSourceProbeStatus, MetadataEnrichmentState,
        MetadataStatus,
    };

    use super::{LocalMetadataResolver, MetadataResolver};
    use crate::library::record::{
        IngestCandidateRecord, IngestCandidateWithSourceRecord, MediaSourceRecord,
    };
    use crate::metadata::model::{MetadataSeed, ResolvedMetadata};

    #[test]
    fn resolver_should_classify_sxxexx_paths_as_episodes() -> Result<()> {
        let candidate = candidate("Show Name/Season 01/Show Name - S01E02 - Pilot.mkv");
        let seed = LocalMetadataResolver.extract_seed(&candidate)?;

        assert_eq!(
            seed,
            MetadataSeed::Episode(super::EpisodeSeed {
                series_title: "Show Name".to_string(),
                season_number: 1,
                episode_number: 2,
                episode_title: "Pilot".to_string(),
                aired_on: None,
            })
        );
        Ok(())
    }

    #[test]
    fn resolver_should_classify_plain_video_files_as_movies() -> Result<()> {
        let candidate = candidate("Movies/The Movie (2024).mp4");
        let resolved = LocalMetadataResolver.resolve(&candidate)?;

        assert_eq!(
            resolved,
            ResolvedMetadata::Movie(super::ResolvedMovieMetadata {
                title: "The Movie".to_string(),
                sort_title: None,
                summary: None,
                release_year: Some(2024),
                poster_url: None,
                runtime_ms: None,
                status: None,
                studio: None,
                genres: Vec::new(),
                language: None,
                external_refs: Vec::new(),
                enrichment_state: MetadataEnrichmentState::LocalFallback,
                provider: None,
                enriched_at_ms: resolved_enriched_at_ms(&resolved),
            })
        );
        Ok(())
    }

    fn resolved_enriched_at_ms(resolved: &ResolvedMetadata) -> u64 {
        match resolved {
            ResolvedMetadata::Movie(metadata) => metadata.enriched_at_ms,
            ResolvedMetadata::Episode(metadata) => metadata.enriched_at_ms,
        }
    }

    fn candidate(relative_path: &str) -> IngestCandidateWithSourceRecord {
        let library_root_id = LibraryId::new();
        let media_source_id = MediaSourceId::new();
        IngestCandidateWithSourceRecord {
            candidate: IngestCandidateRecord {
                id: IngestCandidateId::new(),
                library_root_id,
                media_source_id,
                ingest_status: IngestStatus::Discovered,
                metadata_status: MetadataStatus::Pending,
                discovered_at_ms: 0,
                updated_at_ms: 0,
                unavailable_at_ms: None,
            },
            source: MediaSourceRecord {
                id: media_source_id,
                library_root_id,
                owner_kind: None,
                owner_id: None,
                path: format!("/tmp/{relative_path}"),
                relative_path: relative_path.to_string(),
                display_name: relative_path.to_string(),
                file_size_bytes: 1,
                modified_at_ms: 0,
                source_signature_scheme: "test".to_string(),
                source_signature_value: "sig".to_string(),
                file_signature: "fingerprint".to_string(),
                availability: MediaSourceAvailability::Available,
                probe_status: MediaSourceProbeStatus::Ready,
                probe_error: None,
                technical_details_json: None,
                created_at_ms: 0,
                updated_at_ms: 0,
                last_seen_at_ms: 0,
                unavailable_at_ms: None,
            },
        }
    }
}
