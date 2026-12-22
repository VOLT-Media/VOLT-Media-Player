//! TMDB as a second source of titles, artwork and cast, for titles SMG does not know
//! and for servers that cannot reach SMG.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use parking_lot::{Mutex, RwLock};
use reqwest::StatusCode;
use reqwest::blocking::Client;
use reqwest::header::RETRY_AFTER;
use serde_json::{Value, json};
use volt_model::common::time::TimestampMs;
use volt_model::library::MetadataEnrichmentState;

use super::artwork_cache::{ArtworkCache, ProviderArtwork};
use super::filename::split_movie_title_and_year;
use super::matching::{MatchCandidate, MatchSelection, pick_match};
use super::model::{
    EnrichmentOutcome, EpisodeSeed, MovieSeed, ResolvedEpisodeMetadata, ResolvedExternalRef,
    ResolvedMovieMetadata, ResolvedSeriesMetadata, TitleKind, TitleMatch, TitleRef, WantedTitle,
};
use super::service::MetadataEnrichmentProvider;
use super::title_store::TitleStore;
use crate::config::AppConfig;
use crate::parallel::map_concurrently;

include!(concat!(env!("OUT_DIR"), "/tmdb_embedded_key.rs"));

pub const TMDB_PROVIDER_KEY: &str = "tmdb";
const API_BASE_URL: &str = "https://api.themoviedb.org/3";
const IMAGE_BASE_URL: &str = "https://image.tmdb.org/t/p";
const REQUEST_ATTEMPTS: u32 = 3;
const MAX_RETRY_WAIT: Duration = Duration::from_secs(10);
/// TMDB allows about 40 requests a second and 20 connections from one address
/// (developer.themoviedb.org/docs/rate-limiting). VOLT sends at most 30 a second.
const REQUEST_INTERVAL: Duration = Duration::from_nanos(1_000_000_000 / 30);
const TITLES_AT_ONCE: usize = 8;
/// The longest pause TMDB can ask for, in case of a nonsensical answer.
const MAX_PAUSE: Duration = Duration::from_secs(5 * 60);
/// TMDB returns at most 20 parts in one `append_to_response` request.
const SEASONS_PER_REQUEST: usize = 15;
const MAX_CAST: usize = 30;
const MAX_CREW: usize = 15;

/// Where the TMDB key in use came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TmdbKeySource {
    /// Entered by an admin.
    Settings,
    /// Set in the server's environment.
    Environment,
    /// Included in this release of VOLT.
    BuiltIn,
}

/// The TMDB key, shared so a change in settings takes effect at once.
#[derive(Clone)]
pub struct TmdbCredentials {
    store: TitleStore,
    settings: Arc<RwLock<Option<String>>>,
    fallback: Option<(String, TmdbKeySource)>,
}

impl fmt::Debug for TmdbCredentials {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TmdbCredentials")
            .field("source", &self.source())
            .finish_non_exhaustive()
    }
}

impl TmdbCredentials {
    pub(crate) fn load(store: TitleStore) -> Result<Self> {
        let settings = store.provider_credential(TMDB_PROVIDER_KEY)?;
        let environment = ["VOLT_TMDB_API_KEY", "VOLT_TMDB_READ_TOKEN"]
            .into_iter()
            .filter_map(|name| std::env::var(name).ok())
            .map(|value| value.trim().to_string())
            .find(|value| !value.is_empty())
            .map(|value| (value, TmdbKeySource::Environment));
        let fallback = environment.or_else(|| Some((embedded_key()?, TmdbKeySource::BuiltIn)));
        Ok(Self {
            store,
            settings: Arc::new(RwLock::new(settings)),
            fallback,
        })
    }

    pub fn source(&self) -> Option<TmdbKeySource> {
        if self.settings.read().is_some() {
            return Some(TmdbKeySource::Settings);
        }
        self.fallback.as_ref().map(|(_, source)| *source)
    }

    pub(crate) fn key(&self) -> Option<String> {
        self.settings
            .read()
            .clone()
            .or_else(|| self.fallback.as_ref().map(|(key, _)| key.clone()))
    }

    /// Saves the key an admin entered, or forgets it.
    pub(crate) fn save(&self, key: Option<&str>) -> Result<()> {
        self.store
            .save_provider_credential(TMDB_PROVIDER_KEY, key)?;
        *self.settings.write() = key.map(str::to_string);
        Ok(())
    }
}

fn embedded_key() -> Option<String> {
    super::smg::reveal_embedded(EMBEDDED_TMDB_API_KEY?)
}

/// Checks the shape of a key: a 32-character API key or a longer read access token.
pub fn normalize_key(value: &str) -> Result<String> {
    let value = value.trim();
    let api_key = value.len() == 32 && value.bytes().all(|byte| byte.is_ascii_hexdigit());
    let read_token = value.len() > 60
        && value.split('.').count() == 3
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'));
    if !api_key && !read_token {
        bail!(
            "That does not look like a TMDB API key. Copy the API key or the read access token from your TMDB account settings."
        );
    }
    Ok(value.to_string())
}

/// Why TMDB could not answer, in words an admin can act on.
#[derive(Debug, thiserror::Error)]
pub enum TmdbError {
    #[error("No TMDB key is set.")]
    MissingKey,
    #[error("TMDB did not accept the key. Check that you copied all of it.")]
    KeyRejected,
    #[error("TMDB is limiting requests. Try again in a minute.")]
    RateLimited,
    #[error("TMDB could not be reached: {0}")]
    Unavailable(String),
}

/// Spreads the requests of all threads out in time.
#[derive(Debug)]
struct Pacer {
    next: Mutex<Instant>,
}

impl Pacer {
    fn new() -> Self {
        Self {
            next: Mutex::new(Instant::now()),
        }
    }

    /// Waits for this request's turn. Fails when TMDB asked for a longer pause than a
    /// request should wait.
    fn wait(&self) -> Result<(), TmdbError> {
        let now = Instant::now();
        let turn = {
            let mut next = self.next.lock();
            let turn = (*next).max(now);
            if turn - now > MAX_RETRY_WAIT {
                return Err(TmdbError::RateLimited);
            }
            *next = turn + REQUEST_INTERVAL;
            turn
        };
        std::thread::sleep(turn - now);
        Ok(())
    }

    /// Holds back every thread's requests.
    fn pause(&self, pause: Duration) {
        let mut next = self.next.lock();
        *next = (*next).max(Instant::now() + pause.min(MAX_PAUSE));
    }
}

pub struct TmdbMetadataProvider {
    credentials: TmdbCredentials,
    http: Client,
    pacer: Pacer,
    base_url: String,
    image_base_url: String,
    language: TmdbLanguage,
    artwork: ArtworkCache,
}

impl fmt::Debug for TmdbMetadataProvider {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TmdbMetadataProvider")
            .field("base_url", &self.base_url)
            .field("credentials", &self.credentials)
            .finish_non_exhaustive()
    }
}

/// The metadata language as TMDB spells it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TmdbLanguage {
    /// `en-US`, sent with every request.
    tag: String,
    /// `en`, used to choose posters and logos.
    code: String,
}

impl TmdbLanguage {
    fn from_config(value: &str) -> Self {
        let value = value.trim().replace('_', "-");
        let lower = value.to_ascii_lowercase();
        let code = match lower.split('-').next().unwrap_or_default() {
            "eng" => "en",
            "fra" | "fre" => "fr",
            "deu" | "ger" => "de",
            "spa" => "es",
            "por" => "pt",
            "ita" => "it",
            "jpn" => "ja",
            "kor" => "ko",
            "zho" | "chi" => "zh",
            "rus" => "ru",
            "nld" | "dut" => "nl",
            "swe" => "sv",
            "dan" => "da",
            "nor" | "nob" => "no",
            "fin" => "fi",
            "pol" => "pl",
            "ces" | "cze" => "cs",
            "tur" => "tr",
            "ara" => "ar",
            "hin" => "hi",
            "ell" | "gre" => "el",
            "heb" => "he",
            "hun" => "hu",
            "ukr" => "uk",
            "tha" => "th",
            other if other.len() == 2 => other,
            _ => "en",
        }
        .to_string();
        let tag = match lower.split_once('-') {
            Some((language, region)) if language.len() == 2 && region.len() == 2 => {
                format!("{language}-{}", region.to_ascii_uppercase())
            }
            _ if code == "en" => "en-US".to_string(),
            _ => code.clone(),
        };
        Self { tag, code }
    }
}

/// A person in a title's cast or crew, as TMDB lists them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TmdbCredit {
    pub tmdb_person_id: i64,
    pub name: String,
    pub profile_path: Option<String>,
    pub cast: bool,
    pub character: Option<String>,
    pub job: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TmdbPerson {
    pub name: String,
    pub biography: Option<String>,
    pub profile_path: Option<String>,
    pub birthday: Option<String>,
    pub deathday: Option<String>,
    pub birthplace: Option<String>,
}

impl TmdbMetadataProvider {
    pub(crate) fn new(
        config: &AppConfig,
        credentials: TmdbCredentials,
        artwork: ArtworkCache,
    ) -> Result<Self> {
        let base = |configured: &Option<String>, default: &str| {
            configured
                .as_deref()
                .unwrap_or(default)
                .trim_end_matches('/')
                .to_string()
        };
        Ok(Self {
            credentials,
            http: Client::builder()
                .timeout(Duration::from_secs(20))
                .redirect(reqwest::redirect::Policy::none())
                .user_agent(concat!("Volt/", env!("CARGO_PKG_VERSION")))
                .build()?,
            pacer: Pacer::new(),
            base_url: base(&config.tmdb_base_url, API_BASE_URL),
            image_base_url: base(&config.tmdb_image_base_url, IMAGE_BASE_URL),
            language: TmdbLanguage::from_config(&config.smg_default_language),
            artwork,
        })
    }

    pub fn credentials(&self) -> &TmdbCredentials {
        &self.credentials
    }

    /// Fails when TMDB does not accept `key`.
    pub fn check_key(&self, key: &str) -> Result<(), TmdbError> {
        self.get_with_key(key, "/configuration", &[]).map(|_| ())
    }

    fn get(&self, path: &str, query: &[(&str, String)]) -> Result<Option<Value>, TmdbError> {
        let key = self.credentials.key().ok_or(TmdbError::MissingKey)?;
        self.get_with_key(&key, path, query)
    }

    /// Reads one TMDB resource. A resource that does not exist is `None`.
    fn get_with_key(
        &self,
        key: &str,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<Option<Value>, TmdbError> {
        // An API key travels in the address, so addresses must never reach a log.
        let unavailable =
            |error: reqwest::Error| TmdbError::Unavailable(error.without_url().to_string());
        for attempt in 1..=REQUEST_ATTEMPTS {
            self.pacer.wait()?;
            let mut request = self
                .http
                .get(format!("{}{path}", self.base_url))
                .query(query);
            request = if key.len() == 32 {
                request.query(&[("api_key", key)])
            } else {
                request.bearer_auth(key)
            };
            let response = request.send().map_err(unavailable)?;
            match response.status() {
                status if status.is_success() => {
                    return response.json().map(Some).map_err(unavailable);
                }
                StatusCode::NOT_FOUND => return Ok(None),
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                    return Err(TmdbError::KeyRejected);
                }
                StatusCode::TOO_MANY_REQUESTS => {
                    let wait = response
                        .headers()
                        .get(RETRY_AFTER)
                        .and_then(|value| value.to_str().ok()?.trim().parse().ok())
                        .map_or(Duration::from_secs(1), Duration::from_secs);
                    self.pacer.pause(wait);
                    if attempt == REQUEST_ATTEMPTS {
                        return Err(TmdbError::RateLimited);
                    }
                }
                status if status.is_server_error() && attempt < REQUEST_ATTEMPTS => {
                    std::thread::sleep(Duration::from_millis(500 * u64::from(attempt)));
                }
                status => return Err(TmdbError::Unavailable(status.to_string())),
            }
        }
        Err(TmdbError::RateLimited)
    }

    fn language_query(&self) -> (&'static str, String) {
        ("language", self.language.tag.clone())
    }

    fn search(
        &self,
        kind: TitleKind,
        query: &str,
        year: Option<u16>,
    ) -> Result<(Vec<Value>, usize)> {
        let mut parameters = vec![
            ("query", query.to_string()),
            ("include_adult", "false".to_string()),
            self.language_query(),
        ];
        if let Some(year) = year {
            // `year` also covers regional release dates; `first_air_date_year` is the pilot.
            let name = match kind {
                TitleKind::Movie => "year",
                TitleKind::Series => "first_air_date_year",
            };
            parameters.push((name, year.to_string()));
        }
        let page = self
            .get(&format!("/search/{}", segment(kind)), &parameters)?
            .unwrap_or_default();
        let results = page["results"].as_array().cloned().unwrap_or_default();
        let total = page["total_results"].as_u64().unwrap_or_default() as usize;
        let total = total.max(results.len());
        Ok((results, total))
    }

    /// Finds the one title that fits a file name.
    fn find(&self, kind: TitleKind, title: &str, year: Option<u16>) -> Result<MatchSelection> {
        let pick = |results: &[Value], total| {
            let candidates = results
                .iter()
                .filter_map(|result| match_candidate(kind, result))
                .collect::<Vec<_>>();
            pick_match(title, year, &candidates, total)
        };
        let (results, total) = self.search(kind, title, year)?;
        let selection = pick(&results, total);
        if selection == MatchSelection::NoMatch && year.is_some() {
            // Release years differ by country, so look again without the year filter.
            let (results, total) = self.search(kind, title, None)?;
            return Ok(pick(&results, total));
        }
        Ok(selection)
    }

    /// Turns an id from TMDB, IMDb or TheTVDB into a TMDB id.
    fn tmdb_id(&self, kind: TitleKind, reference: &TitleRef) -> Result<Option<i64>> {
        let source = match reference.namespace.as_str() {
            "tmdb" => return Ok(reference.value.parse().ok()),
            "imdb" => "imdb_id",
            "tvdb" => "tvdb_id",
            _ => return Ok(None),
        };
        if !reference
            .value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric())
        {
            return Ok(None);
        }
        let found = self
            .get(
                &format!("/find/{}", reference.value),
                &[("external_source", source.to_string())],
            )?
            .unwrap_or_default();
        let list = match kind {
            TitleKind::Movie => "movie_results",
            TitleKind::Series => "tv_results",
        };
        Ok(found[list][0]["id"].as_i64())
    }

    /// Image languages, best first: the metadata language, then textless pictures.
    fn image_languages(&self) -> (&'static str, String) {
        (
            "include_image_language",
            format!("{},null", self.language.code),
        )
    }

    fn movie_details(&self, id: i64) -> Result<Option<Value>> {
        Ok(self.get(
            &format!("/movie/{id}"),
            &[
                self.language_query(),
                self.image_languages(),
                (
                    "append_to_response",
                    "images,release_dates,external_ids,credits,keywords".to_string(),
                ),
            ],
        )?)
    }

    fn series_details(&self, id: i64, seasons: &BTreeSet<u32>) -> Result<Option<Value>> {
        let mut parts = vec![
            "images".to_string(),
            "content_ratings".to_string(),
            "external_ids".to_string(),
            "aggregate_credits".to_string(),
            "keywords".to_string(),
        ];
        let seasons = seasons.iter().copied().collect::<Vec<_>>();
        let mut batches = seasons.chunks(SEASONS_PER_REQUEST);
        let season_part = |season: &u32| format!("season/{season}");
        parts.extend(batches.next().unwrap_or_default().iter().map(season_part));
        let Some(mut details) = self.get(
            &format!("/tv/{id}"),
            &[
                self.language_query(),
                self.image_languages(),
                ("append_to_response", parts.join(",")),
            ],
        )?
        else {
            return Ok(None);
        };
        for batch in batches {
            let parts = batch.iter().map(season_part).collect::<Vec<_>>().join(",");
            let more = self.get(
                &format!("/tv/{id}"),
                &[self.language_query(), ("append_to_response", parts)],
            )?;
            for season in batch {
                let key = season_part(season);
                if let Some(value) = more.as_ref().map(|more| more[&key].clone()) {
                    details[&key] = value;
                }
            }
        }
        Ok(Some(details))
    }

    fn image_url(&self, size: &str, path: &str) -> String {
        format!("{}/{size}{path}", self.image_base_url)
    }

    /// The address of a person's photo.
    pub fn profile_url(&self, path: &str) -> String {
        self.image_url("h632", path)
    }

    fn artworks(&self, details: &Value) -> Vec<ProviderArtwork> {
        let list = |name: &str, kind: &str| {
            details["images"][name]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|image| {
                    let path = image["file_path"].as_str()?;
                    // SVG logos cannot be decoded by the picture encoder.
                    (!path.ends_with(".svg")).then(|| ProviderArtwork {
                        kind: kind.to_string(),
                        url: self.image_url("original", path),
                        language: image["iso_639_1"].as_str().map(str::to_string),
                        width: number(&image["width"]),
                        height: number(&image["height"]),
                    })
                })
                .collect::<Vec<_>>()
        };
        let mut artworks = list("posters", "poster");
        let mut backgrounds = list("backdrops", "background");
        // Backdrops with a language have the title printed on them.
        backgrounds.sort_by_key(|image| image.language.is_some());
        artworks.extend(backgrounds);
        artworks.extend(list("logos", "logo"));
        artworks
    }

    /// Saves the title's pictures and details locally and returns the poster address.
    fn hydrate(&self, kind: TitleKind, details: &Value) -> Option<String> {
        let name = title_name(kind, details)?;
        let id = details["id"].as_i64().unwrap_or_default();
        let mut artworks = self.artworks(details);
        let main_backdrop = text(&details["backdrop_path"]);
        if !artworks.iter().any(|art| art.kind == "background") {
            artworks.extend(main_backdrop.map(|path| ProviderArtwork {
                kind: "background".into(),
                url: self.image_url("original", &path),
                ..Default::default()
            }));
        }
        let poster = text(&details["poster_path"])
            .map(|path| self.image_url("w780", &path))
            .or_else(|| {
                artworks
                    .iter()
                    .find(|art| art.kind == "poster")
                    .map(|art| art.url.clone())
            })?;
        let poster = match self
            .artwork
            .hydrate(&poster, &artworks, kind == TitleKind::Series)
        {
            Ok(poster) => poster?,
            Err(error) => {
                tracing::warn!(tmdb_id = id, %error, "TMDB artwork hydration deferred");
                return None;
            }
        };
        let mut presentation = presentation(kind, details);
        let logo = self.artwork.hydrate_title_logo(
            &artworks,
            &self.language.code,
            segment(kind),
            // Not a TheTVDB id, which is what this argument checks logos against.
            0,
            &name,
        );
        presentation["logoUrl"] = logo["logoUrl"].clone();
        presentation["logoSelection"] = logo["logoSelection"].clone();
        if presentation["logoSelection"].is_object() {
            presentation["logoSelection"]["year"] = json!(title_year(kind, details));
        }
        if let Err(error) = self.artwork.save_presentation(&poster, presentation) {
            tracing::warn!(tmdb_id = id, %error, "TMDB title details were not saved");
        }
        Some(poster)
    }

    fn resolve_movie(&self, id: i64) -> Result<Option<ResolvedMovieMetadata>> {
        let Some(details) = self.movie_details(id)? else {
            return Ok(None);
        };
        let title = title_name(TitleKind::Movie, &details).context("TMDB movie has no title")?;
        Ok(Some(ResolvedMovieMetadata {
            title,
            sort_title: None,
            summary: text(&details["overview"]),
            release_year: title_year(TitleKind::Movie, &details),
            poster_url: self.hydrate(TitleKind::Movie, &details),
            runtime_ms: minutes(&details["runtime"]),
            status: text(&details["status"]),
            studio: text(&details["production_companies"][0]["name"]),
            genres: names(&details["genres"]),
            language: text(&details["original_language"]),
            external_refs: external_refs(id, &details["external_ids"]),
            enrichment_state: MetadataEnrichmentState::SmgEnriched,
            provider: Some(TMDB_PROVIDER_KEY.to_string()),
            enriched_at_ms: TimestampMs::now().0,
        }))
    }

    /// Resolves episodes of one series. An episode TMDB does not list keeps its file
    /// name, but still belongs to the series.
    fn resolve_series(
        &self,
        id: i64,
        seeds: &[&EpisodeSeed],
    ) -> Result<Option<Vec<ResolvedEpisodeMetadata>>> {
        let numbered = seeds.iter().filter(|seed| seed.aired_on.is_none());
        let mut seasons = numbered
            .map(|seed| seed.season_number)
            .collect::<BTreeSet<_>>();
        let dates = seeds
            .iter()
            .filter_map(|seed| seed.aired_on.as_deref())
            .collect::<Vec<_>>();
        if !dates.is_empty() {
            let Some(show) = self.get(&format!("/tv/{id}"), &[self.language_query()])? else {
                return Ok(None);
            };
            seasons.extend(dates.iter().filter_map(|date| season_on(&show, date)));
        }
        let Some(details) = self.series_details(id, &seasons)? else {
            return Ok(None);
        };
        let now = TimestampMs::now().0;
        let poster_url = self.hydrate(TitleKind::Series, &details);
        let runtime_ms = minutes(&details["episode_run_time"][0]);
        let series = ResolvedSeriesMetadata {
            title: title_name(TitleKind::Series, &details).context("TMDB series has no name")?,
            sort_title: None,
            summary: text(&details["overview"]),
            year: title_year(TitleKind::Series, &details),
            first_aired_on: text(&details["first_air_date"]),
            poster_url: poster_url.clone(),
            runtime_ms,
            status: text(&details["status"]),
            network: text(&details["networks"][0]["name"]),
            country: text(&details["origin_country"][0]),
            language: text(&details["original_language"]),
            external_refs: external_refs(id, &details["external_ids"]),
            enrichment_state: MetadataEnrichmentState::SmgEnriched,
            provider: Some(TMDB_PROVIDER_KEY.to_string()),
            enriched_at_ms: now,
        };
        let mut stills = BTreeMap::new();
        let episodes = seeds
            .iter()
            .map(|seed| {
                let season_number = match &seed.aired_on {
                    Some(date) => season_on(&details, date).unwrap_or(seed.season_number),
                    None => seed.season_number,
                };
                let season = &details[format!("season/{season_number}")];
                let episode = season["episodes"].as_array().and_then(|episodes| {
                    episodes.iter().find(|episode| match &seed.aired_on {
                        Some(date) => episode["air_date"] == date.as_str(),
                        None => {
                            episode["episode_number"].as_u64()
                                == Some(u64::from(seed.episode_number))
                        }
                    })
                });
                let (season_number, episode_number) = episode
                    .and_then(|episode| Some((season_number, number(&episode["episode_number"])?)))
                    .unwrap_or((seed.season_number, seed.episode_number));
                if let Some(still) = episode.and_then(|episode| text(&episode["still_path"])) {
                    stills.insert(
                        format!("{season_number}:{episode_number}"),
                        self.image_url("w1280", &still),
                    );
                }
                let known = |field: &str| episode.and_then(|episode| text(&episode[field]));
                ResolvedEpisodeMetadata {
                    series: series.clone(),
                    season_number,
                    episode_number,
                    absolute_number: None,
                    title: known("name").unwrap_or_else(|| seed.episode_title.clone()),
                    summary: known("overview"),
                    runtime_ms: episode.and_then(|episode| minutes(&episode["runtime"])),
                    aired_on: known("air_date").or_else(|| seed.aired_on.clone()),
                    is_filler: false,
                    is_recap: false,
                    external_refs: episode
                        .and_then(|episode| episode["id"].as_i64())
                        .map(|id| vec![reference(TMDB_PROVIDER_KEY, id)])
                        .unwrap_or_default(),
                    enrichment_state: if episode.is_some() {
                        MetadataEnrichmentState::SmgEnriched
                    } else {
                        MetadataEnrichmentState::LocalFallback
                    },
                    provider: episode.map(|_| TMDB_PROVIDER_KEY.to_string()),
                    enriched_at_ms: now,
                }
            })
            .collect();
        if let Some(poster) = &poster_url {
            self.artwork.hydrate_stills(poster, &stills);
        }
        Ok(Some(episodes))
    }

    /// The main cast and crew of a title, most important first.
    pub(crate) fn credits(
        &self,
        kind: TitleKind,
        references: &[TitleRef],
    ) -> Result<Option<Vec<TmdbCredit>>> {
        let Some(id) = self.first_tmdb_id(kind, references)? else {
            return Ok(None);
        };
        let resource = match kind {
            TitleKind::Movie => "credits",
            TitleKind::Series => "aggregate_credits",
        };
        Ok(self
            .get(
                &format!("/{}/{id}/{resource}", segment(kind)),
                &[self.language_query()],
            )?
            .map(|credits| read_credits(&credits)))
    }

    pub(crate) fn person(&self, id: i64) -> Result<Option<TmdbPerson>> {
        let Some(person) = self.get(&format!("/person/{id}"), &[self.language_query()])? else {
            return Ok(None);
        };
        Ok(Some(TmdbPerson {
            name: text(&person["name"]).context("TMDB person has no name")?,
            biography: text(&person["biography"]),
            profile_path: image_path(&person["profile_path"]),
            birthday: text(&person["birthday"]),
            deathday: text(&person["deathday"]),
            birthplace: text(&person["place_of_birth"]),
        }))
    }

    fn first_tmdb_id(&self, kind: TitleKind, references: &[TitleRef]) -> Result<Option<i64>> {
        // A TMDB id needs no lookup, so try it before the others.
        for namespace in [TMDB_PROVIDER_KEY, "imdb", "tvdb"] {
            for reference in references.iter().filter(|item| item.namespace == namespace) {
                if let Some(id) = self.tmdb_id(kind, reference)? {
                    return Ok(Some(id));
                }
            }
        }
        Ok(None)
    }
}

impl MetadataEnrichmentProvider for TmdbMetadataProvider {
    fn key(&self) -> &'static str {
        TMDB_PROVIDER_KEY
    }

    fn is_ready(&self) -> bool {
        self.credentials.source().is_some()
    }

    fn enrich_movies(
        &self,
        seeds: &[MovieSeed],
    ) -> Result<(Vec<EnrichmentOutcome<ResolvedMovieMetadata>>, u32, u32)> {
        let (outcomes, details) = look_up_each(
            seeds,
            |seed| self.find(TitleKind::Movie, &seed.title, seed.release_year),
            |_, id| self.resolve_movie(id),
        )?;
        Ok((outcomes, seeds.len() as u32, details))
    }

    fn enrich_episodes(
        &self,
        seeds: &[EpisodeSeed],
    ) -> Result<(Vec<EnrichmentOutcome<ResolvedEpisodeMetadata>>, u32, u32)> {
        let mut shows = BTreeMap::<&str, Vec<usize>>::new();
        for (index, seed) in seeds.iter().enumerate() {
            shows.entry(&seed.series_title).or_default().push(index);
        }
        let shows = shows.into_iter().collect::<Vec<_>>();
        let mut outcomes = vec![EnrichmentOutcome::NoMatch; seeds.len()];
        let (found, details) = look_up_each(
            &shows,
            |(series_title, _)| {
                let (title, year) = split_movie_title_and_year(series_title);
                self.find(TitleKind::Series, &title, year)
            },
            |(_, indexes), id| {
                let wanted = indexes
                    .iter()
                    .map(|index| &seeds[*index])
                    .collect::<Vec<_>>();
                self.resolve_series(id, &wanted)
            },
        )?;
        let searches = shows.len() as u32;
        for ((_, indexes), outcome) in shows.into_iter().zip(found) {
            match outcome {
                EnrichmentOutcome::Enriched(episodes) => {
                    for (index, episode) in indexes.into_iter().zip(episodes) {
                        outcomes[index] = EnrichmentOutcome::Enriched(episode);
                    }
                }
                EnrichmentOutcome::NoMatch => {}
                EnrichmentOutcome::Ambiguous => {
                    for index in indexes {
                        outcomes[index] = EnrichmentOutcome::Ambiguous;
                    }
                }
                EnrichmentOutcome::ProviderError(message) => {
                    for index in indexes {
                        outcomes[index] = EnrichmentOutcome::ProviderError(message.clone());
                    }
                }
            }
        }
        Ok((outcomes, searches, details))
    }

    fn movie_by_ref(&self, reference: &TitleRef) -> Result<Option<ResolvedMovieMetadata>> {
        match self.tmdb_id(TitleKind::Movie, reference)? {
            Some(id) => self.resolve_movie(id),
            None => Ok(None),
        }
    }

    fn episodes_by_ref(
        &self,
        reference: &TitleRef,
        seeds: &[EpisodeSeed],
    ) -> Result<Option<Vec<ResolvedEpisodeMetadata>>> {
        match self.tmdb_id(TitleKind::Series, reference)? {
            Some(id) => self.resolve_series(id, &seeds.iter().collect::<Vec<_>>()),
            None => Ok(None),
        }
    }

    fn search_titles(
        &self,
        kind: TitleKind,
        query: &str,
        year: Option<u16>,
    ) -> Result<Vec<TitleMatch>> {
        let (mut results, _) = self.search(kind, query, year)?;
        if results.is_empty() && year.is_some() {
            results = self.search(kind, query, None)?.0;
        }
        Ok(results
            .iter()
            .filter_map(|result| self.title_match(kind, result))
            .collect())
    }

    fn title_by_ref(&self, kind: TitleKind, reference: &TitleRef) -> Result<Option<TitleMatch>> {
        let Some(id) = self.tmdb_id(kind, reference)? else {
            return Ok(None);
        };
        Ok(self
            .get(
                &format!("/{}/{id}", segment(kind)),
                &[self.language_query()],
            )?
            .and_then(|details| self.title_match(kind, &details)))
    }

    fn wanted_title(&self, kind: TitleKind, reference: &TitleRef) -> Result<Option<WantedTitle>> {
        let Some(id) = self.tmdb_id(kind, reference)? else {
            return Ok(None);
        };
        let ratings = match kind {
            TitleKind::Movie => "release_dates",
            TitleKind::Series => "content_ratings",
        };
        let details = self.get(
            &format!("/{}/{id}", segment(kind)),
            &[
                self.language_query(),
                ("append_to_response", format!("external_ids,{ratings}")),
            ],
        )?;
        Ok(details
            // Search leaves these out as well.
            .filter(|details| details["adult"] != true)
            .and_then(|details| {
                Some(WantedTitle {
                    details: self.title_match(kind, &details)?,
                    references: external_refs(id, &details["external_ids"])
                        .into_iter()
                        .map(|reference| TitleRef::new(reference.namespace, reference.value))
                        .collect(),
                    certificate: certificate(kind, &details),
                })
            }))
    }

    fn artwork_options(
        &self,
        kind: TitleKind,
        references: &[TitleRef],
    ) -> Result<Vec<ProviderArtwork>> {
        let Some(id) = self.first_tmdb_id(kind, references)? else {
            return Ok(Vec::new());
        };
        let images = self
            .get(&format!("/{}/{id}/images", segment(kind)), &[])?
            .unwrap_or_default();
        let mut artworks = self.artworks(&json!({ "images": images }));
        // The admin's language first, then textless pictures, then the rest.
        artworks.sort_by_key(|image| match image.language.as_deref() {
            Some(code) if code == self.language.code => 0,
            None => 1,
            Some(_) => 2,
        });
        Ok(artworks)
    }
}

impl TmdbMetadataProvider {
    fn title_match(&self, kind: TitleKind, result: &Value) -> Option<TitleMatch> {
        Some(TitleMatch {
            reference: TitleRef::new(TMDB_PROVIDER_KEY, result["id"].as_i64()?.to_string()),
            title: title_name(kind, result)?,
            original_title: text(&result[original_name_field(kind)]),
            year: title_year(kind, result),
            overview: text(&result["overview"]),
            poster_url: text(&result["poster_path"]).map(|path| self.image_url("w342", &path)),
        })
    }
}

/// Finds and reads several titles at once. Also returns how many were read in full.
///
/// A failure of one lookup leaves the other titles alone, but a missing or refused key
/// or a rate limit stops the pass, because every later request would fail as well.
/// Titles that were already read are kept; it is an error only when there are none.
fn look_up_each<Title: Sync, T: Send>(
    titles: &[Title],
    find: impl Fn(&Title) -> Result<MatchSelection> + Sync,
    read: impl Fn(&Title, i64) -> Result<Option<T>> + Sync,
) -> Result<(Vec<EnrichmentOutcome<T>>, u32)> {
    let details = AtomicU32::new(0);
    let stopped = Mutex::new(None::<anyhow::Error>);
    let look_up = |title: &Title| {
        Ok(match find(title)? {
            MatchSelection::Selected(id) => {
                details.fetch_add(1, Ordering::Relaxed);
                read(title, id)?.map_or(EnrichmentOutcome::NoMatch, EnrichmentOutcome::Enriched)
            }
            MatchSelection::NoMatch => EnrichmentOutcome::NoMatch,
            MatchSelection::Ambiguous => EnrichmentOutcome::Ambiguous,
        })
    };
    let outcomes = map_concurrently(titles, TITLES_AT_ONCE, |title| {
        let reason = stopped.lock().as_ref().map(anyhow::Error::to_string);
        if let Some(reason) = reason {
            return EnrichmentOutcome::ProviderError(reason);
        }
        look_up(title).unwrap_or_else(|error: anyhow::Error| {
            let reason = error.to_string();
            if matches!(
                error.downcast_ref::<TmdbError>(),
                Some(TmdbError::MissingKey | TmdbError::KeyRejected | TmdbError::RateLimited)
            ) {
                stopped.lock().get_or_insert(error);
            }
            EnrichmentOutcome::ProviderError(reason)
        })
    });
    if let Some(error) = stopped.into_inner() {
        if !outcomes
            .iter()
            .any(|outcome| matches!(outcome, EnrichmentOutcome::Enriched(_)))
        {
            return Err(error);
        }
        tracing::warn!(%error, "TMDB stopped answering partway through a batch");
    }
    Ok((outcomes, details.into_inner()))
}

/// The season that was on air on a date: the last one that had started by then.
fn season_on(show: &Value, date: &str) -> Option<u32> {
    show["seasons"]
        .as_array()?
        .iter()
        .filter(|season| season["season_number"].as_u64() != Some(0))
        .filter_map(|season| {
            Some((
                season["air_date"].as_str()?,
                number(&season["season_number"])?,
            ))
        })
        .filter(|(started, _)| *started <= date)
        .max()
        .map(|(_, number)| number)
}

fn segment(kind: TitleKind) -> &'static str {
    match kind {
        TitleKind::Movie => "movie",
        TitleKind::Series => "tv",
    }
}

fn name_field(kind: TitleKind) -> &'static str {
    match kind {
        TitleKind::Movie => "title",
        TitleKind::Series => "name",
    }
}

fn original_name_field(kind: TitleKind) -> &'static str {
    match kind {
        TitleKind::Movie => "original_title",
        TitleKind::Series => "original_name",
    }
}

fn title_name(kind: TitleKind, value: &Value) -> Option<String> {
    text(&value[name_field(kind)]).or_else(|| text(&value[original_name_field(kind)]))
}

fn title_year(kind: TitleKind, value: &Value) -> Option<u16> {
    let date = match kind {
        TitleKind::Movie => &value["release_date"],
        TitleKind::Series => &value["first_air_date"],
    };
    date.as_str()?.get(..4)?.parse().ok()
}

fn match_candidate(kind: TitleKind, result: &Value) -> Option<MatchCandidate> {
    Some(MatchCandidate {
        id: result["id"].as_i64()?,
        names: [name_field(kind), original_name_field(kind)]
            .into_iter()
            .filter_map(|field| text(&result[field]))
            .collect(),
        year: title_year(kind, result),
        votes: result["vote_count"].as_u64(),
    })
}

fn text(value: &Value) -> Option<String> {
    let value = value.as_str()?.trim();
    (!value.is_empty()).then(|| value.to_string())
}

fn number(value: &Value) -> Option<u32> {
    value.as_u64().and_then(|value| u32::try_from(value).ok())
}

fn minutes(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .filter(|minutes| *minutes > 0)
        .map(|minutes| minutes * 60_000)
}

fn names(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| text(&item["name"]))
        .collect()
}

/// TMDB picture paths are one file name, such as `/abc123.jpg`.
fn image_path(value: &Value) -> Option<String> {
    text(value).filter(|path| {
        path.starts_with('/')
            && path[1..]
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    })
}

fn reference(namespace: &str, value: impl ToString) -> ResolvedExternalRef {
    ResolvedExternalRef {
        namespace: namespace.to_string(),
        value: value.to_string(),
    }
}

fn external_refs(id: i64, ids: &Value) -> Vec<ResolvedExternalRef> {
    let mut references = vec![reference(TMDB_PROVIDER_KEY, id)];
    references.extend(text(&ids["imdb_id"]).map(|value| reference("imdb", value)));
    references.extend(
        ids["tvdb_id"]
            .as_i64()
            .map(|value| reference("tvdb", value)),
    );
    references
}

/// The certificate shown on a title: the UK one, else the US one.
fn certificate(kind: TitleKind, details: &Value) -> Option<String> {
    let list = match kind {
        TitleKind::Movie => &details["release_dates"]["results"],
        TitleKind::Series => &details["content_ratings"]["results"],
    };
    ["GB", "US"].iter().find_map(|country| {
        let entry = list
            .as_array()?
            .iter()
            .find(|entry| entry["iso_3166_1"] == *country)?;
        match kind {
            TitleKind::Movie => entry["release_dates"]
                .as_array()?
                .iter()
                .find_map(|release| text(&release["certification"])),
            TitleKind::Series => text(&entry["rating"]),
        }
    })
}

/// The details clients and recommendations read, in the same shape SMG titles use.
fn presentation(kind: TitleKind, details: &Value) -> Value {
    let genres = names(&details["genres"]);
    let rating = details["vote_average"].as_f64().filter(|_| {
        details["vote_count"]
            .as_u64()
            .is_some_and(|votes| votes > 0)
    });
    let ratings = rating
        .map(|value| vec![json!({"source": TMDB_PROVIDER_KEY, "normalized": value})])
        .unwrap_or_default();
    let certificate = certificate(kind, details);
    let credits = match kind {
        TitleKind::Movie => &details["credits"],
        TitleKind::Series => &details["aggregate_credits"],
    };
    let credits = read_credits(credits);
    let people = |wanted: &dyn Fn(&TmdbCredit) -> bool| {
        credits
            .iter()
            .filter(|credit| wanted(credit))
            .map(|credit| credit.name.clone())
            .collect::<Vec<_>>()
    };
    let has_job = |credit: &TmdbCredit, jobs: &[&str]| {
        credit
            .job
            .as_deref()
            .is_some_and(|job| job.split(", ").any(|job| jobs.contains(&job)))
    };
    let keywords = ["keywords", "results"]
        .iter()
        .find_map(|field| details["keywords"][field].as_array())
        .map(|list| names(&Value::Array(list.clone())))
        .unwrap_or_default();
    let mut recommendation = json!({
        "genres": &genres,
        "keywords": keywords,
        "cast": people(&|credit| credit.cast),
        "directors": people(&|credit| has_job(credit, &["Director", "Creator"])),
        "writers": people(&|credit| has_job(credit, &["Writer", "Screenplay"])),
        "original_language": details["original_language"],
        "country": details["origin_country"],
        "overview": details["overview"],
        "officialRating": &certificate,
        "external_ratings": &ratings,
        "popularity": details["popularity"],
        "status": details["status"],
    });
    match kind {
        TitleKind::Movie => {
            recommendation["studio"] = json!(names(&details["production_companies"]));
            recommendation["belongs_to_collection"] = details["belongs_to_collection"].clone();
            recommendation["release_date"] = details["release_date"].clone();
        }
        TitleKind::Series => {
            recommendation["network"] = json!(names(&details["networks"]));
            recommendation["first_aired"] = details["first_air_date"].clone();
            recommendation["number_of_episodes"] = details["number_of_episodes"].clone();
            recommendation["type"] = details["type"].clone();
        }
    }
    json!({
        "year": title_year(kind, details),
        "genres": genres,
        "combinedRating": rating,
        "ratings": ratings,
        "officialRating": certificate,
        "recommendationMetadata": recommendation,
    })
}

/// Reads both the movie shape (`character`, `job`) and the series shape (`roles`, `jobs`).
fn read_credits(credits: &Value) -> Vec<TmdbCredit> {
    let list = |name: &str| credits[name].as_array().into_iter().flatten();
    let credit = |person: &Value, cast: bool, character, job| {
        Some(TmdbCredit {
            tmdb_person_id: person["id"].as_i64()?,
            name: text(&person["name"])?,
            profile_path: image_path(&person["profile_path"]),
            cast,
            character,
            job,
        })
    };
    let mut cast = list("cast").collect::<Vec<_>>();
    cast.sort_by_key(|person| person["order"].as_u64().unwrap_or(u64::MAX));
    let mut result = cast
        .into_iter()
        .filter_map(|person| {
            let character =
                text(&person["character"]).or_else(|| text(&person["roles"][0]["character"]));
            credit(person, true, character, None)
        })
        .take(MAX_CAST)
        .collect::<Vec<_>>();

    // One entry per person, with their jobs joined: "Director, Writer".
    let rank = |job: &str| {
        [
            "Creator",
            "Director",
            "Writer",
            "Screenplay",
            "Story",
            "Novel",
            "Executive Producer",
            "Producer",
            "Original Music Composer",
            "Director of Photography",
            "Editor",
        ]
        .iter()
        .position(|known| *known == job)
    };
    let mut crew = Vec::<(TmdbCredit, BTreeSet<(usize, String)>)>::new();
    for person in list("crew") {
        let jobs = text(&person["job"])
            .into_iter()
            .chain(
                person["jobs"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|job| text(&job["job"])),
            )
            .filter_map(|job| Some((rank(&job)?, job)))
            .collect::<BTreeSet<_>>();
        if jobs.is_empty() {
            continue;
        }
        let Some(credit) = credit(person, false, None, None) else {
            continue;
        };
        match crew
            .iter_mut()
            .find(|(known, _)| known.tmdb_person_id == credit.tmdb_person_id)
        {
            Some((_, known)) => known.extend(jobs),
            None => crew.push((credit, jobs)),
        }
    }
    crew.sort_by_key(|(_, jobs)| jobs.first().map(|(rank, _)| *rank));
    result.extend(crew.into_iter().take(MAX_CREW).map(|(mut credit, jobs)| {
        let jobs = jobs.into_iter().map(|(_, job)| job).collect::<Vec<_>>();
        credit.job = Some(jobs.join(", "));
        credit
    }));
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_checked_before_they_are_sent_anywhere() {
        assert!(normalize_key(&"a1".repeat(16)).is_ok());
        assert!(normalize_key(&format!("{0}.{0}.{0}", "aB3_-".repeat(6))).is_ok());
        for bad in ["", "hello", "https://www.themoviedb.org/settings/api"] {
            assert!(normalize_key(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn requests_are_spread_out_and_a_pause_holds_everyone_back() {
        let pacer = Pacer::new();
        let started = Instant::now();
        let turns = map_concurrently(&[(); 13], TITLES_AT_ONCE, |()| pacer.wait().is_ok());
        assert!(turns.into_iter().all(|ok| ok));
        // The first request goes at once and twelve wait for a turn each.
        assert!(started.elapsed() >= REQUEST_INTERVAL * 12);

        pacer.pause(Duration::from_millis(200));
        let paused = Instant::now();
        pacer.wait().unwrap();
        assert!(paused.elapsed() >= Duration::from_millis(190));

        pacer.pause(MAX_RETRY_WAIT * 3);
        assert!(matches!(pacer.wait(), Err(TmdbError::RateLimited)));
    }

    #[test]
    fn a_rate_limit_stops_a_batch_and_keeps_what_was_read() {
        let titles = (1..=60).collect::<Vec<i64>>();
        let asked = AtomicU32::new(0);
        let look_up = |limit_from: i64| {
            look_up_each(
                &titles,
                |id| {
                    asked.fetch_add(1, Ordering::SeqCst);
                    // Give the other threads time to notice.
                    std::thread::sleep(Duration::from_millis(5));
                    if *id >= limit_from {
                        return Err(TmdbError::RateLimited.into());
                    }
                    Ok(MatchSelection::Selected(*id))
                },
                |_, id| Ok(Some(id)),
            )
        };
        let (outcomes, details) = look_up(11).unwrap();
        assert_eq!((outcomes.len(), details), (60, 10));
        assert_eq!(outcomes[9], EnrichmentOutcome::Enriched(10));
        assert!(matches!(outcomes[59], EnrichmentOutcome::ProviderError(_)));
        assert!(asked.load(Ordering::SeqCst) < 40);
        assert!(look_up(0).is_err());
    }

    #[test]
    fn languages_use_tmdb_spelling() {
        let tag = |value| TmdbLanguage::from_config(value).tag;
        assert_eq!(tag("eng"), "en-US");
        assert_eq!(tag("en-GB"), "en-GB");
        assert_eq!(tag("deu"), "de");
        assert_eq!(tag("pt_BR"), "pt-BR");
        assert_eq!(tag("nonsense"), "en-US");
    }

    #[test]
    fn crew_jobs_are_joined_and_ordered() {
        let credits = read_credits(&json!({
            "cast": [
                {"id": 2, "name": "Second", "order": 1, "character": "B"},
                {"id": 1, "name": "First", "order": 0, "character": "A", "profile_path": "/a.jpg"},
                {"id": 9, "name": "Guest", "order": 2, "roles": [{"character": "C"}]}
            ],
            "crew": [
                {"id": 5, "name": "Grip", "job": "Key Grip"},
                {"id": 4, "name": "Pat", "job": "Producer"},
                {"id": 3, "name": "Lee", "job": "Writer"},
                {"id": 3, "name": "Lee", "job": "Director"}
            ]
        }));
        let summary = credits
            .iter()
            .map(|credit| {
                (
                    credit.name.as_str(),
                    credit.character.as_deref().or(credit.job.as_deref()),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            summary,
            [
                ("First", Some("A")),
                ("Second", Some("B")),
                ("Guest", Some("C")),
                ("Lee", Some("Director, Writer")),
                ("Pat", Some("Producer")),
            ]
        );
    }

    #[test]
    fn the_uk_certificate_is_preferred() {
        let details = json!({"release_dates": {"results": [
            {"iso_3166_1": "US", "release_dates": [{"certification": "R"}]},
            {"iso_3166_1": "GB", "release_dates": [{"certification": ""}, {"certification": "15"}]}
        ]}});
        assert_eq!(
            certificate(TitleKind::Movie, &details).as_deref(),
            Some("15")
        );
    }
}
