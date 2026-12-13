use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use volt_model::common::time::TimestampMs;
use volt_model::library::{MediaSourceTechnicalDetails, MetadataEnrichmentState};

use crate::library::record::IngestCandidateWithSourceRecord;
use crate::library::repository::LibraryRepository;
use crate::metadata::model::{
    EnrichmentOutcome, EpisodeSeed, MetadataResolutionReport, MetadataSeed,
    ResolvedEpisodeMetadata, ResolvedExternalRef, ResolvedMetadata, ResolvedMovieMetadata,
    ResolvedSeriesMetadata,
};

#[derive(Debug, Clone)]
pub struct MetadataService<R, Resolver = LocalMetadataResolver> {
    repository: R,
    resolver: Resolver,
    provider: Option<Arc<dyn MetadataEnrichmentProvider>>,
    local_video: Option<super::local_video::LocalVideoMetadata>,
}

impl<R> MetadataService<R, LocalMetadataResolver>
where
    R: LibraryRepository,
{
    pub fn new(repository: R) -> Self {
        Self {
            repository,
            resolver: LocalMetadataResolver,
            provider: None,
            local_video: None,
        }
    }

    pub fn with_provider(
        repository: R,
        provider: Option<Arc<dyn MetadataEnrichmentProvider>>,
    ) -> Self {
        Self {
            repository,
            resolver: LocalMetadataResolver,
            provider,
            local_video: None,
        }
    }
}

impl<R, Resolver> MetadataService<R, Resolver>
where
    R: LibraryRepository,
    Resolver: MetadataResolver,
{
    pub fn with_resolver_and_provider(
        repository: R,
        resolver: Resolver,
        provider: Option<Arc<dyn MetadataEnrichmentProvider>>,
    ) -> Self {
        Self {
            repository,
            resolver,
            provider,
            local_video: None,
        }
    }

    pub fn with_local_video(mut self, config: &crate::config::AppConfig) -> Self {
        self.local_video = Some(super::local_video::LocalVideoMetadata::new(config));
        self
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
        if self.provider.is_none() {
            return Ok(0);
        }
        self.repository.queue_metadata_hydration()
    }

    pub fn resolve_pending_metadata(&self, limit: u32) -> Result<MetadataResolutionReport> {
        let pending = self
            .repository
            .list_pending_metadata_candidates(limit.max(1))?;
        let mut report = MetadataResolutionReport {
            attempted_candidates: 0,
            resolved_movies: 0,
            resolved_episodes: 0,
            failed_candidates: 0,
            smg_enriched_movies: 0,
            smg_enriched_episodes: 0,
            local_fallback_movies: 0,
            local_fallback_episodes: 0,
            provider_misses: 0,
            provider_ambiguities: 0,
            provider_errors: 0,
            batch_search_requests_sent: 0,
            detail_hydrations_sent: 0,
            last_candidate_id: None,
        };

        let mut movie_pending = Vec::new();
        let mut episode_pending = Vec::new();

        let mut youtube_roots = std::collections::HashMap::new();
        for candidate in pending {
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
                let info = self
                    .local_video
                    .as_ref()
                    .map(|local| local.download_info(&candidate.source.path))
                    .unwrap_or_default();
                let release_date = info.release_date().map(|date| date.to_string());
                let seed = super::model::MovieSeed {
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
                continue;
            }
            match self.resolver.extract_seed(&candidate) {
                Ok(MetadataSeed::Movie(seed)) => movie_pending.push((candidate, seed)),
                Ok(MetadataSeed::Episode(seed)) => episode_pending.push((candidate, seed)),
                Err(_) => {
                    self.repository
                        .mark_metadata_failed(candidate.candidate.id)?;
                    report.failed_candidates += 1;
                }
            }
        }

        let movie_outcomes = self.enrich_movies(&movie_pending, &mut report)?;
        for ((candidate, seed), outcome) in movie_pending.into_iter().zip(movie_outcomes) {
            let mut metadata = match outcome {
                Some(EnrichmentOutcome::Enriched(metadata)) => {
                    report.resolved_movies += 1;
                    report.smg_enriched_movies += 1;
                    metadata
                }
                Some(EnrichmentOutcome::NoMatch) => {
                    report.provider_misses += 1;
                    report.resolved_movies += 1;
                    report.local_fallback_movies += 1;
                    self.resolver.resolve_movie_fallback(&candidate, &seed)?
                }
                Some(EnrichmentOutcome::Ambiguous) => {
                    report.provider_ambiguities += 1;
                    report.resolved_movies += 1;
                    report.local_fallback_movies += 1;
                    self.resolver.resolve_movie_fallback(&candidate, &seed)?
                }
                Some(EnrichmentOutcome::ProviderError(_)) => {
                    report.provider_errors += 1;
                    report.resolved_movies += 1;
                    report.local_fallback_movies += 1;
                    self.resolver.resolve_movie_fallback(&candidate, &seed)?
                }
                None => {
                    report.resolved_movies += 1;
                    report.local_fallback_movies += 1;
                    self.resolver.resolve_movie_fallback(&candidate, &seed)?
                }
            };

            if metadata.poster_url.is_none() {
                metadata.poster_url = self.local_poster(candidate.source);
            }
            if self
                .repository
                .resolve_movie_candidate(candidate.candidate.id, &metadata)
                .is_err()
            {
                self.repository
                    .mark_metadata_failed(candidate.candidate.id)?;
                report.resolved_movies = report.resolved_movies.saturating_sub(1);
                report.failed_candidates += 1;
                if metadata.enrichment_state == MetadataEnrichmentState::SmgEnriched {
                    report.smg_enriched_movies = report.smg_enriched_movies.saturating_sub(1);
                } else {
                    report.local_fallback_movies = report.local_fallback_movies.saturating_sub(1);
                }
            }
        }

        let episode_outcomes = self.enrich_episodes(&episode_pending, &mut report)?;
        for ((candidate, seed), outcome) in episode_pending.into_iter().zip(episode_outcomes) {
            let mut metadata = match outcome {
                Some(EnrichmentOutcome::Enriched(metadata)) => {
                    report.resolved_episodes += 1;
                    report.smg_enriched_episodes += 1;
                    metadata
                }
                Some(EnrichmentOutcome::NoMatch) => {
                    report.provider_misses += 1;
                    report.resolved_episodes += 1;
                    report.local_fallback_episodes += 1;
                    self.resolver.resolve_episode_fallback(&candidate, &seed)?
                }
                Some(EnrichmentOutcome::Ambiguous) => {
                    report.provider_ambiguities += 1;
                    report.resolved_episodes += 1;
                    report.local_fallback_episodes += 1;
                    self.resolver.resolve_episode_fallback(&candidate, &seed)?
                }
                Some(EnrichmentOutcome::ProviderError(_)) => {
                    report.provider_errors += 1;
                    report.resolved_episodes += 1;
                    report.local_fallback_episodes += 1;
                    self.resolver.resolve_episode_fallback(&candidate, &seed)?
                }
                None => {
                    report.resolved_episodes += 1;
                    report.local_fallback_episodes += 1;
                    self.resolver.resolve_episode_fallback(&candidate, &seed)?
                }
            };

            if metadata.series.poster_url.is_none() {
                metadata.series.poster_url = self.local_poster(candidate.source);
            }
            if self
                .repository
                .resolve_episode_candidate(candidate.candidate.id, &metadata)
                .is_err()
            {
                self.repository
                    .mark_metadata_failed(candidate.candidate.id)?;
                report.resolved_episodes = report.resolved_episodes.saturating_sub(1);
                report.failed_candidates += 1;
                if metadata.enrichment_state == MetadataEnrichmentState::SmgEnriched {
                    report.smg_enriched_episodes = report.smg_enriched_episodes.saturating_sub(1);
                } else {
                    report.local_fallback_episodes =
                        report.local_fallback_episodes.saturating_sub(1);
                }
            }
        }

        Ok(report)
    }

    fn enrich_movies(
        &self,
        candidates: &[(
            IngestCandidateWithSourceRecord,
            crate::metadata::model::MovieSeed,
        )],
        report: &mut MetadataResolutionReport,
    ) -> Result<Vec<Option<EnrichmentOutcome<ResolvedMovieMetadata>>>> {
        let Some(provider) = &self.provider else {
            return Ok(vec![None; candidates.len()]);
        };
        if candidates.is_empty() {
            return Ok(Vec::new());
        }

        let mut deduped = Vec::new();
        let mut dedupe = BTreeMap::<(String, Option<u16>), usize>::new();
        let mut positions = Vec::with_capacity(candidates.len());

        for (_, seed) in candidates {
            let key = (seed.title.clone(), seed.release_year);
            let index = *dedupe.entry(key).or_insert_with(|| {
                let next_index = deduped.len();
                deduped.push(seed.clone());
                next_index
            });
            positions.push(index);
        }

        // A provider failure (unconfigured enrollment, SMG outage) must not block the
        // catalogue: fall back to local metadata; periodic hydration retries SMG later.
        let (results, batch_count, detail_count) = match provider.enrich_movies(&deduped) {
            Ok(result) => result,
            Err(error) => {
                tracing::warn!(%error, candidates = candidates.len(), "SMG movie enrichment failed; using local metadata");
                let message = error.to_string();
                return Ok(vec![
                    Some(EnrichmentOutcome::ProviderError(message));
                    candidates.len()
                ]);
            }
        };
        report.batch_search_requests_sent = report
            .batch_search_requests_sent
            .saturating_add(batch_count);
        report.detail_hydrations_sent = report.detail_hydrations_sent.saturating_add(detail_count);

        Ok(positions
            .into_iter()
            .map(|index| results.get(index).cloned())
            .collect())
    }

    fn enrich_episodes(
        &self,
        candidates: &[(IngestCandidateWithSourceRecord, EpisodeSeed)],
        report: &mut MetadataResolutionReport,
    ) -> Result<Vec<Option<EnrichmentOutcome<ResolvedEpisodeMetadata>>>> {
        let Some(provider) = &self.provider else {
            return Ok(vec![None; candidates.len()]);
        };
        if candidates.is_empty() {
            return Ok(Vec::new());
        }

        let mut deduped = Vec::new();
        let mut dedupe = BTreeMap::<(String, u32, u32), usize>::new();
        let mut positions = Vec::with_capacity(candidates.len());

        for (_, seed) in candidates {
            let key = (
                seed.series_title.clone(),
                seed.season_number,
                seed.episode_number,
            );
            let index = *dedupe.entry(key).or_insert_with(|| {
                let next_index = deduped.len();
                deduped.push(seed.clone());
                next_index
            });
            positions.push(index);
        }

        // A provider failure (unconfigured enrollment, SMG outage) must not block the
        // catalogue: fall back to local metadata; periodic hydration retries SMG later.
        let (results, batch_count, detail_count) = match provider.enrich_episodes(&deduped) {
            Ok(result) => result,
            Err(error) => {
                tracing::warn!(%error, candidates = candidates.len(), "SMG episode enrichment failed; using local metadata");
                let message = error.to_string();
                return Ok(vec![
                    Some(EnrichmentOutcome::ProviderError(message));
                    candidates.len()
                ]);
            }
        };
        report.batch_search_requests_sent = report
            .batch_search_requests_sent
            .saturating_add(batch_count);
        report.detail_hydrations_sent = report.detail_hydrations_sent.saturating_add(detail_count);

        Ok(positions
            .into_iter()
            .map(|index| results.get(index).cloned())
            .collect())
    }
}

pub trait MetadataEnrichmentProvider: Send + Sync + std::fmt::Debug {
    fn enrich_movies(
        &self,
        seeds: &[crate::metadata::model::MovieSeed],
    ) -> Result<(Vec<EnrichmentOutcome<ResolvedMovieMetadata>>, u32, u32)>;

    fn enrich_episodes(
        &self,
        seeds: &[EpisodeSeed],
    ) -> Result<(Vec<EnrichmentOutcome<ResolvedEpisodeMetadata>>, u32, u32)>;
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
        let relative_path = candidate.source.relative_path.replace('\\', "/");
        let file_stem = Path::new(&candidate.source.relative_path)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .ok_or_else(|| anyhow!("media source path has no valid file stem"))?;

        if let Some(episode) = parse_episode_seed(&relative_path, file_stem) {
            return Ok(MetadataSeed::Episode(episode));
        }

        Ok(MetadataSeed::Movie(parse_movie_seed(file_stem)?))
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
        Ok(ResolvedEpisodeMetadata {
            series: ResolvedSeriesMetadata {
                title: seed.series_title.clone(),
                sort_title: None,
                summary: None,
                year: None,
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
            aired_on: None,
            is_filler: false,
            is_recap: false,
            external_refs: Vec::new(),
            enrichment_state: MetadataEnrichmentState::LocalFallback,
            provider: None,
            enriched_at_ms: TimestampMs::now().0,
        })
    }
}

fn parse_movie_seed(file_stem: &str) -> Result<crate::metadata::model::MovieSeed> {
    let cleaned = clean_title(file_stem);
    if cleaned.is_empty() {
        bail!("movie title could not be derived from filename");
    }

    let (title, release_year) = split_movie_title_and_year(&cleaned);
    if title.is_empty() {
        bail!("movie title could not be derived from filename");
    }

    Ok(crate::metadata::model::MovieSeed {
        title,
        release_year,
    })
}

fn parse_episode_seed(relative_path: &str, file_stem: &str) -> Option<EpisodeSeed> {
    let segments = relative_path.split('/').collect::<Vec<_>>();
    let marker = parse_sxxexx_marker(file_stem).or_else(|| {
        segments
            .iter()
            .find_map(|segment| parse_sxxexx_marker(segment))
    });
    if let Some(marker) = marker {
        let series_title = infer_series_title(&segments, file_stem, marker.start)?;
        let episode_title = clean_episode_title(file_stem[marker.end..].trim());
        return Some(EpisodeSeed {
            series_title,
            season_number: marker.season_number,
            episode_number: marker.episode_number,
            episode_title: if episode_title.is_empty() {
                format!("Episode {}", marker.episode_number)
            } else {
                episode_title
            },
        });
    }

    let season_number = segments
        .iter()
        .find_map(|segment| parse_number_after_prefix(segment, "season"))?;
    let episode_number = parse_number_after_prefix(file_stem, "episode")
        .or_else(|| parse_leading_number(file_stem))?;
    let series_title = infer_series_title_from_segments(&segments)?;
    Some(EpisodeSeed {
        series_title,
        season_number,
        episode_number,
        episode_title: infer_episode_title_without_marker(file_stem, episode_number),
    })
}

pub fn clean_title(raw: &str) -> String {
    raw.chars()
        .map(|character| match character {
            '.' | '_' => ' ',
            _ => character,
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(|character: char| matches!(character, '-' | ' '))
        .to_string()
}

fn infer_series_title(segments: &[&str], file_stem: &str, marker_start: usize) -> Option<String> {
    infer_series_title_from_segments(segments).or_else(|| {
        let prefix = clean_title(file_stem[..marker_start].trim());
        if prefix.is_empty() {
            None
        } else {
            Some(prefix)
        }
    })
}

fn infer_series_title_from_segments(segments: &[&str]) -> Option<String> {
    let first = segments.first()?;
    if first.is_empty() || is_season_segment(first) {
        return None;
    }
    let title = clean_title(first);
    if title.is_empty() { None } else { Some(title) }
}

fn infer_episode_title_without_marker(file_stem: &str, episode_number: u32) -> String {
    let cleaned = clean_title(file_stem);
    let suffix = cleaned
        .strip_prefix("Episode ")
        .and_then(|rest| rest.split_once(' '))
        .map(|(_, title)| title.trim().to_string())
        .unwrap_or(cleaned);
    if suffix.is_empty() {
        format!("Episode {episode_number}")
    } else {
        suffix
    }
}

fn clean_episode_title(raw: &str) -> String {
    clean_title(raw.trim_matches(|character: char| matches!(character, '-' | '_' | '.' | ' ')))
}

pub fn split_movie_title_and_year(cleaned: &str) -> (String, Option<u16>) {
    if let Some((title, year)) = split_parenthesized_year(cleaned) {
        return (title, Some(year));
    }
    if let Some((title, year)) = split_trailing_year_token(cleaned) {
        return (title, Some(year));
    }
    (cleaned.to_string(), None)
}

fn split_parenthesized_year(value: &str) -> Option<(String, u16)> {
    // Release names can end in a copy number or edition, e.g. Movie (2007) ... (104).
    // Find the first actual year instead of treating the last parentheses as the year.
    for (open, _) in value.match_indices('(') {
        let Some(relative_close) = value[open + 1..].find(')') else {
            continue;
        };
        let close = open + 1 + relative_close;
        let Some(year) = parse_year(&value[open + 1..close]) else {
            continue;
        };
        let title = clean_title(value[..open].trim());
        if !title.is_empty() {
            return Some((title, year));
        }
    }
    None
}

fn split_trailing_year_token(value: &str) -> Option<(String, u16)> {
    let (title, year) = value.rsplit_once(' ')?;
    let year = parse_year(year)?;
    let title = clean_title(title);
    if title.is_empty() {
        None
    } else {
        Some((title, year))
    }
}

fn parse_year(value: &str) -> Option<u16> {
    let year = value.parse::<u16>().ok()?;
    if (1900..=2100).contains(&year) {
        Some(year)
    } else {
        None
    }
}

fn parse_number_after_prefix(value: &str, prefix: &str) -> Option<u32> {
    let lowered = value.to_ascii_lowercase();
    let index = lowered.find(prefix)?;
    parse_digits(&value[index + prefix.len()..])
}

fn parse_leading_number(value: &str) -> Option<u32> {
    parse_digits(value)
}

fn parse_digits(value: &str) -> Option<u32> {
    let digits = value
        .chars()
        .skip_while(|character| !character.is_ascii_digit())
        .take_while(|character| character.is_ascii_digit())
        .collect::<String>();
    if digits.is_empty() {
        None
    } else {
        digits.parse::<u32>().ok()
    }
}

fn is_season_segment(value: &str) -> bool {
    value.to_ascii_lowercase().contains("season")
}

#[derive(Debug, Clone, Copy)]
struct EpisodeMarker {
    start: usize,
    end: usize,
    season_number: u32,
    episode_number: u32,
}

fn parse_sxxexx_marker(value: &str) -> Option<EpisodeMarker> {
    let bytes = value.as_bytes();
    for start in 0..bytes.len() {
        let first = bytes[start];
        if first != b'S' && first != b's' {
            continue;
        }
        let Some(season_digits) = parse_fixed_digits(bytes, start + 1, 2)
            .or_else(|| parse_fixed_digits(bytes, start + 1, 1))
        else {
            continue;
        };
        let e_index = start + 1 + season_digits.1;
        let Some(&e) = bytes.get(e_index) else {
            continue;
        };
        if e != b'E' && e != b'e' {
            continue;
        }
        let Some(episode_digits) = parse_fixed_digits(bytes, e_index + 1, 2)
            .or_else(|| parse_fixed_digits(bytes, e_index + 1, 1))
        else {
            continue;
        };
        return Some(EpisodeMarker {
            start,
            end: e_index + 1 + episode_digits.1,
            season_number: season_digits.0,
            episode_number: episode_digits.0,
        });
    }
    None
}

fn parse_fixed_digits(bytes: &[u8], start: usize, len: usize) -> Option<(u32, usize)> {
    let slice = bytes.get(start..start + len)?;
    if !slice.iter().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let digits = std::str::from_utf8(slice).ok()?;
    Some((digits.parse::<u32>().ok()?, len))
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

    use super::{
        LocalMetadataResolver, MetadataResolver, clean_title, parse_movie_seed,
        split_movie_title_and_year,
    };
    use crate::library::record::{
        IngestCandidateRecord, IngestCandidateWithSourceRecord, MediaSourceRecord,
    };
    use crate::metadata::model::{MetadataSeed, ResolvedMetadata};

    #[test]
    fn clean_title_should_normalize_common_filename_separators() {
        assert_eq!(clean_title("The.Show_S01E02"), "The Show S01E02");
    }

    #[test]
    fn split_movie_title_and_year_should_extract_parenthesized_year() {
        assert_eq!(
            split_movie_title_and_year("The Movie (2024)"),
            ("The Movie".to_string(), Some(2024))
        );
    }

    #[test]
    fn release_suffix_and_copy_number_do_not_hide_the_movie_year() -> Result<()> {
        let seed = parse_movie_seed("The Simpsons Movie (2007) - 1080p - release (104)")?;
        assert_eq!(seed.title, "The Simpsons Movie");
        assert_eq!(seed.release_year, Some(2007));
        assert_eq!(
            split_movie_title_and_year("(500) Days of Summer (2009) (Director's Cut)"),
            ("(500) Days of Summer".into(), Some(2009))
        );
        Ok(())
    }

    #[test]
    fn parse_movie_seed_should_accept_titles_without_a_year() -> Result<()> {
        let parsed = parse_movie_seed("Just A Movie")?;
        assert_eq!(parsed.title, "Just A Movie");
        assert_eq!(parsed.release_year, None);
        Ok(())
    }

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
