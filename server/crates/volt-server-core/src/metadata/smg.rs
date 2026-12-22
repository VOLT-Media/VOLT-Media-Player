use std::collections::BTreeMap;
use std::fmt;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use parking_lot::{Mutex, RwLock};
use reqwest::blocking::Client;
use reqwest::{StatusCode, header::RETRY_AFTER};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;
use volt_model::common::time::TimestampMs;
use volt_model::library::MetadataEnrichmentState;

use crate::config::AppConfig;
use crate::metadata::model::{
    EnrichmentOutcome, EpisodeSeed, MovieSeed, ResolvedEpisodeMetadata, ResolvedMovieMetadata,
    ResolvedSeriesMetadata, TitleKind, TitleMatch, TitleRef, WantedTitle,
};
use crate::metadata::filename::split_movie_title_and_year;
use crate::metadata::matching::{MatchCandidate, MatchSelection, pick_match, same_title};
use crate::metadata::service::{MetadataEnrichmentProvider, smg_ref};
use crate::parallel::map_concurrently;
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{SqlArg, SqlExec, SqlRuntime, StoreDatastore};

pub(crate) const SMG_PROVIDER_KEY: &str = "smg";
const SMG_BATCH_LIMIT: usize = 25;
/// SMG publishes no request limit, so VOLT asks it for one batch at a time. Only the
/// pictures of a batch are fetched and encoded side by side.
const TITLES_AT_ONCE: usize = 8;
const MAX_RETRY_WAIT: Duration = Duration::from_secs(10);
const REENROLLMENT_COOLDOWN: Duration = Duration::from_secs(60);
const GRAPHQL_PATH: &str = "/graphql";
const REGISTRATION_PATH: &str = "/api/register-key";

mod auth;
#[cfg(test)]
mod protocol_tests;
use auth::{CLIENT_FAMILY, PqKey, bootstrap_mac, bootstrap_proof, sign_request};

include!(concat!(env!("OUT_DIR"), "/smg_embedded_secret.rs"));

const REGISTRATION_SECRET_MISSING_CODE: &str = "registration_secret_missing";
const REGISTRATION_SECRET_MISSING_SUMMARY: &str =
    "SMG registration secret is not embedded in this Volt build";

/// Operator-facing state of the SMG metadata provider. Never carries key material.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetadataProviderState {
    /// Local libraries use file metadata and thumbnails when `VOLT_SMG_BASE_URL` is unset.
    Unconfigured,
    /// Not enrolled and this build cannot enroll (no compiled-in registration secret).
    RegistrationSecretMissing,
    /// Configured and able to enroll; enrollment happens on the first SMG request.
    NotEnrolled,
    /// Enrolled with a persisted key.
    Enrolled,
    /// The most recent enrollment attempt failed.
    EnrollmentFailed,
}

impl MetadataProviderState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unconfigured => "unconfigured",
            Self::RegistrationSecretMissing => "registration_secret_missing",
            Self::NotEnrolled => "not_enrolled",
            Self::Enrolled => "enrolled",
            Self::EnrollmentFailed => "enrollment_failed",
        }
    }

    pub fn is_healthy(self) -> bool {
        matches!(self, Self::Enrolled | Self::NotEnrolled)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetadataProviderStatus {
    pub provider: String,
    pub state: MetadataProviderState,
    pub base_url_configured: bool,
    pub registration_secret_embedded: bool,
    pub enrolled: bool,
    pub last_registration_attempt_at_ms: Option<u64>,
    pub last_registration_error_code: Option<String>,
    pub last_registration_error_summary: Option<String>,
    pub message: String,
}

pub(crate) fn smg_provider_status(
    config: &AppConfig,
    store: &SmgEnrollmentStore,
) -> Result<MetadataProviderStatus> {
    provider_status_with(config, store, embedded_registration_secret().is_some())
}

fn provider_status_with(
    config: &AppConfig,
    store: &SmgEnrollmentStore,
    secret_embedded: bool,
) -> Result<MetadataProviderStatus> {
    let base_url = config.smg_base_url.as_deref();
    let row = store.load_status_row()?;
    let enrolled = match base_url {
        Some(base_url) => store
            .load_enrollment(&normalize_graphql_endpoint(base_url))
            .map(|enrollment| enrollment.is_some())
            .unwrap_or(false),
        None => false,
    };
    let (attempt_at, error_code, error_summary) = row.unwrap_or((None, None, None));
    let state = if base_url.is_none() {
        MetadataProviderState::Unconfigured
    } else if enrolled {
        MetadataProviderState::Enrolled
    } else if !secret_embedded {
        MetadataProviderState::RegistrationSecretMissing
    } else if error_code
        .as_deref()
        .is_some_and(|code| code != REGISTRATION_SECRET_MISSING_CODE)
    {
        // A secret-missing error left by an older build is stale once this build embeds one.
        MetadataProviderState::EnrollmentFailed
    } else {
        MetadataProviderState::NotEnrolled
    };
    let message = match state {
        MetadataProviderState::Unconfigured => {
            "SMG metadata is disabled because VOLT_SMG_BASE_URL is not set. Volt uses local titles and video thumbnails. Downloaded YouTube videos can also supply titles and channel names through tags or sidecar files.".to_string()
        }
        MetadataProviderState::RegistrationSecretMissing => {
            "SMG is configured but this database is not enrolled and this Volt build has no embedded registration secret. Rebuild with VOLT_SMG_REGISTRATION_SECRET set.".to_string()
        }
        MetadataProviderState::NotEnrolled => {
            "SMG is configured; enrollment will happen on the first metadata request.".to_string()
        }
        MetadataProviderState::Enrolled => "SMG is configured and enrolled.".to_string(),
        MetadataProviderState::EnrollmentFailed => format!(
            "SMG enrollment failed: {}",
            error_summary.as_deref().unwrap_or("unknown error")
        ),
    };
    Ok(MetadataProviderStatus {
        provider: SMG_PROVIDER_KEY.to_string(),
        state,
        base_url_configured: base_url.is_some(),
        registration_secret_embedded: secret_embedded,
        enrolled,
        last_registration_attempt_at_ms: attempt_at,
        last_registration_error_code: error_code,
        last_registration_error_summary: error_summary,
        message,
    })
}

#[derive(Debug, Clone)]
pub struct SmgProviderConfig {
    pub endpoint: String,
    pub timeout: Duration,
    pub language: String,
}

enum SmgClientAuthState {
    NotAttempted,
    Enrolled { auth: PqKey },
    Failed { retry_after: Instant, attempts: u32 },
}

// Deliberately not Debug: this object contains private key material.
#[derive(Clone, Serialize, Deserialize)]
struct SmgEnrollmentState {
    instance_id: String,
    endpoint: String,
    client_family: String,
    enrollment_generation: u64,
    key: PqKey,
}

#[derive(Clone)]
pub(crate) struct SmgEnrollmentStore {
    datastore: StoreDatastore,
}

impl fmt::Debug for SmgEnrollmentStore {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SmgEnrollmentStore")
            .finish_non_exhaustive()
    }
}

impl SmgEnrollmentStore {
    pub(crate) fn new(datastore: StoreDatastore) -> Self {
        Self { datastore }
    }

    fn ensure_instance_id(&self) -> Result<String> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "ensure_smg_instance_id", move |tx| {
                Box::pin(async move {
                    if let Some(row) = SqlRuntime::fetch_optional(
                        SqlExec::Tx(tx),
                        "SELECT instance_id
                           FROM metadata_provider_state
                          WHERE provider_key = {}",
                        &[SqlArg::Text(SMG_PROVIDER_KEY.to_string())],
                    )
                    .await?
                    {
                        if let Some(instance_id) = row.opt_text("instance_id")? {
                            return Ok(instance_id);
                        }
                    }

                    let instance_id = Uuid::now_v7().to_string();
                    let now_ms = i64::try_from(TimestampMs::now().0)
                        .context("SMG updated_at_ms does not fit in SQL integer")?;
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "INSERT INTO metadata_provider_state (
                            provider_key,
                            instance_id,
                            updated_at_ms
                        )
                        VALUES ({}, {}, {})
                        ON CONFLICT(provider_key) DO UPDATE
                        SET instance_id = excluded.instance_id,
                            updated_at_ms = excluded.updated_at_ms",
                        &[
                            SqlArg::Text(SMG_PROVIDER_KEY.to_string()),
                            SqlArg::Text(instance_id.clone()),
                            SqlArg::I64(now_ms),
                        ],
                    )
                    .await?;
                    Ok(instance_id)
                })
            })
            .await
        })
    }

    #[allow(clippy::type_complexity)]
    fn load_status_row(&self) -> Result<Option<(Option<u64>, Option<String>, Option<String>)>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            let Some(row) = SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "SELECT last_registration_attempt_at_ms, last_registration_error_code,
                        last_registration_error_summary
                   FROM metadata_provider_state WHERE provider_key = {}",
                &[SqlArg::Text(SMG_PROVIDER_KEY.to_string())],
            )
            .await?
            else {
                return Ok(None);
            };
            let attempt_at = row
                .opt_i64("last_registration_attempt_at_ms")?
                .and_then(|value| u64::try_from(value).ok());
            Ok(Some((
                attempt_at,
                row.opt_text("last_registration_error_code")?,
                row.opt_text("last_registration_error_summary")?,
            )))
        })
    }

    fn load_enrollment(&self, endpoint: &str) -> Result<Option<SmgEnrollmentState>> {
        let datastore = self.datastore.clone();
        let endpoint = endpoint.to_string();
        wait_for_sql(async move {
            let Some(row) = SqlRuntime::fetch_optional(datastore.read_exec(),
                "SELECT instance_id, pq_enrollment_json FROM metadata_provider_state WHERE provider_key = {}",
                &[SqlArg::Text(SMG_PROVIDER_KEY.to_string())]).await? else { return Ok(None); };
            let Some(json) = row.opt_text("pq_enrollment_json")? else {
                return Ok(None);
            };
            let enrollment: SmgEnrollmentState =
                serde_json::from_str(&json).context("invalid persisted SMG enrollment")?;
            if row.opt_text("instance_id")?.as_deref() != Some(&enrollment.instance_id) {
                bail!("SMG enrollment installation identity mismatch");
            }
            if enrollment.endpoint != endpoint || enrollment.client_family != CLIENT_FAMILY {
                return Ok(None);
            }
            enrollment.key.validate()?;
            Ok(Some(enrollment))
        })
    }

    fn save_enrollment(&self, enrollment: &SmgEnrollmentState) -> Result<()> {
        let datastore = self.datastore.clone();
        let instance_id = enrollment.instance_id.clone();
        let json = serde_json::to_string(enrollment)?;
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "save_smg_pq_enrollment", move |tx| {
                let json = json.clone();
                let instance_id = instance_id.clone();
                Box::pin(async move {
                    let now_ms = i64::try_from(TimestampMs::now().0)?;
                    SqlRuntime::execute(SqlExec::Tx(tx),
                        "UPDATE metadata_provider_state
                         SET pq_enrollment_json = {}, last_registration_attempt_at_ms = {},
                             last_registration_error_code = NULL, last_registration_error_summary = NULL,
                             updated_at_ms = {}
                         WHERE provider_key = {} AND instance_id = {}",
                        &[SqlArg::Text(json), SqlArg::I64(now_ms), SqlArg::I64(now_ms),
                          SqlArg::Text(SMG_PROVIDER_KEY.to_string()), SqlArg::Text(instance_id)]).await?;
                    Ok(())
                })
            }).await
        })
    }

    fn record_registration_error(&self, code: &str, summary: &str) -> Result<()> {
        let datastore = self.datastore.clone();
        let code = code.to_string();
        let summary = summary.to_string();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "record_smg_registration_error", move |tx| {
                let code = code.clone();
                let summary = summary.clone();
                Box::pin(async move {
                    let now_ms = i64::try_from(TimestampMs::now().0)
                        .context("SMG updated_at_ms does not fit in SQL integer")?;
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "INSERT INTO metadata_provider_state (
                            provider_key,
                            last_registration_attempt_at_ms,
                            last_registration_error_code,
                            last_registration_error_summary,
                            updated_at_ms
                        )
                        VALUES ({}, {}, {}, {}, {})
                        ON CONFLICT(provider_key) DO UPDATE
                        SET last_registration_attempt_at_ms = excluded.last_registration_attempt_at_ms,
                            last_registration_error_code = excluded.last_registration_error_code,
                            last_registration_error_summary = excluded.last_registration_error_summary,
                            updated_at_ms = excluded.updated_at_ms",
                        &[
                            SqlArg::Text(SMG_PROVIDER_KEY.to_string()),
                            SqlArg::I64(now_ms),
                            SqlArg::Text(code),
                            SqlArg::Text(summary),
                            SqlArg::I64(now_ms),
                        ],
                    )
                    .await?;
                    Ok(())
                })
            })
            .await
        })
    }
}

pub struct SmgMetadataProvider {
    config: SmgProviderConfig,
    registration_url: String,
    registration_secret: Option<String>,
    plain_http: Client,
    artwork_cache: super::artwork_cache::ArtworkCache,
    store: SmgEnrollmentStore,
    state: RwLock<SmgClientAuthState>,
    last_reenrollment: Mutex<Option<Instant>>,
}

impl fmt::Debug for SmgMetadataProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SmgMetadataProvider")
            .field("endpoint", &self.config.endpoint)
            .field("registration_url", &self.registration_url)
            .field(
                "has_registration_secret",
                &self
                    .registration_secret
                    .as_ref()
                    .map(|secret| !secret.is_empty()),
            )
            .finish()
    }
}

impl SmgMetadataProvider {
    pub(crate) fn from_config(
        config: &AppConfig,
        store: SmgEnrollmentStore,
    ) -> Result<Option<Self>> {
        let Some(base_url) = config.smg_base_url.as_deref() else {
            return Ok(None);
        };

        let endpoint = normalize_graphql_endpoint(base_url);
        let registration_url = normalize_registration_url(base_url);
        let timeout = config.smg_timeout_secs.max(1);
        let plain_http = Client::builder()
            .timeout(Duration::from_secs(timeout))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;

        Ok(Some(Self {
            config: SmgProviderConfig {
                endpoint,
                timeout: Duration::from_secs(timeout),
                language: config.smg_default_language.trim().to_string(),
            },
            registration_url,
            registration_secret: embedded_registration_secret(),
            plain_http,
            artwork_cache: super::artwork_cache::ArtworkCache::new(config)?,
            store,
            state: RwLock::new(SmgClientAuthState::NotAttempted),
            last_reenrollment: Mutex::new(None),
        }))
    }

    fn get_http_client(&self) -> Result<(Client, PqKey)> {
        let mut state = self.state.write();
        match &*state {
            SmgClientAuthState::Enrolled { auth } => {
                return Ok((self.plain_http.clone(), auth.clone()));
            }
            SmgClientAuthState::Failed { retry_after, .. } if Instant::now() < *retry_after => {
                bail!("SMG enrollment pending retry backoff");
            }
            _ => {}
        }
        // A rejected key is retained on disk until its replacement enrolls
        // successfully. The installation ID and all application data survive.
        if self.last_reenrollment.lock().is_none() {
            if let Some(enrollment) = self.store.load_enrollment(&self.config.endpoint)? {
                *state = SmgClientAuthState::Enrolled {
                    auth: enrollment.key.clone(),
                };
                return Ok((self.plain_http.clone(), enrollment.key));
            }
        }
        let Some(secret) = self.registration_secret.as_deref() else {
            // Record the reason so operators can see it in metadata_provider_state and
            // the admin provider status instead of only in a failed job run.
            self.store.record_registration_error(
                REGISTRATION_SECRET_MISSING_CODE,
                REGISTRATION_SECRET_MISSING_SUMMARY,
            )?;
            bail!("{REGISTRATION_SECRET_MISSING_SUMMARY}");
        };
        match self.enroll(secret) {
            Ok(enrollment) => {
                *state = SmgClientAuthState::Enrolled {
                    auth: enrollment.key.clone(),
                };
                Ok((self.plain_http.clone(), enrollment.key))
            }
            Err(error) => {
                let attempts = match &*state {
                    SmgClientAuthState::Failed { attempts, .. } => attempts.saturating_add(1),
                    _ => 1,
                };
                *state = SmgClientAuthState::Failed {
                    retry_after: Instant::now() + retry_delay_from_error(&error, attempts),
                    attempts,
                };
                self.store
                    .record_registration_error(error.code(), &error.to_string())?;
                Err(anyhow!("SMG enrollment failed: {error}"))
            }
        }
    }

    fn enroll(&self, secret: &str) -> Result<SmgEnrollmentState, EnrollmentError> {
        self.enroll_inner(secret)
            .map_err(|error| match error.downcast::<EnrollmentError>() {
                Ok(error) => error,
                Err(error) => EnrollmentError::Other(error.to_string()),
            })
    }

    fn enroll_inner(&self, secret: &str) -> Result<SmgEnrollmentState> {
        let instance_id = self.store.ensure_instance_id()?;
        let challenge_url = self
            .registration_url
            .trim_end_matches("register-key")
            .to_string()
            + "register-challenge";
        let response = self
            .plain_http
            .post(&challenge_url)
            .json(&json!({
                "client_family": CLIENT_FAMILY, "instance_id": instance_id,
                "version": env!("CARGO_PKG_VERSION"),
            }))
            .send()?;
        let challenge: RegisterChallenge = registration_response(response, "challenge")?;
        if challenge.client_family != CLIENT_FAMILY || challenge.instance_id != instance_id {
            bail!("SMG challenge identity mismatch");
        }
        if challenge.challenge_type != "bootstrap" {
            bail!(
                "unsupported SMG challenge type: {}",
                challenge.challenge_type
            );
        }
        if parse_timestamp_ms(&challenge.expires_at)? <= TimestampMs::now().0 {
            bail!("SMG challenge already expired");
        }
        let key = PqKey::generate()?;
        let proof = bootstrap_proof(
            &challenge.challenge_id,
            &challenge.nonce,
            &instance_id,
            &key,
        )?;
        let response = self
            .plain_http
            .post(&self.registration_url)
            .json(&json!({
                "challenge_id": challenge.challenge_id, "client_family": CLIENT_FAMILY,
                "instance_id": instance_id, "version": env!("CARGO_PKG_VERSION"),
                "public_key": key.public_key, "key_id": key.key_id,
                "proof_signature": key.sign(proof.as_bytes())?,
                "bootstrap_mac": bootstrap_mac(secret, proof.as_bytes()),
            }))
            .send()?;
        let registered: RegisterResponse = registration_response(response, "register-key")?;
        if !matches!(registered.status.as_str(), "registered" | "ok")
            || registered.key_id != key.key_id
            || registered.instance_id != instance_id
            || registered.client_family != CLIENT_FAMILY
            || registered.enrollment_generation < challenge.enrollment_generation
        {
            bail!("SMG registration response does not match the enrolled key and identity");
        }
        let enrollment = SmgEnrollmentState {
            instance_id,
            endpoint: self.config.endpoint.clone(),
            client_family: CLIENT_FAMILY.into(),
            enrollment_generation: registered.enrollment_generation,
            key,
        };
        self.store.save_enrollment(&enrollment)?;
        Ok(enrollment)
    }

    fn invalidate_enrollment(&self) -> Result<bool> {
        // Match get_http_client's lock order to avoid concurrent recovery deadlocks.
        let mut state = self.state.write();
        let mut last = self.last_reenrollment.lock();
        if last.is_some_and(|previous| previous.elapsed() < REENROLLMENT_COOLDOWN) {
            return Ok(false);
        }
        *last = Some(Instant::now());
        *state = SmgClientAuthState::NotAttempted;
        Ok(true)
    }

    fn post_graphql<T: for<'de> Deserialize<'de>>(&self, payload: &Value) -> Result<T> {
        // Serialize once. Every HTTP attempt signs exactly the bytes it sends.
        let body = serde_json::to_vec(payload)?;
        for attempt in 0..2 {
            let (client, key) = self.get_http_client()?;
            let request = client
                .post(&self.config.endpoint)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(body.clone())
                .build()?;
            let response = client.execute(sign_request(request, &key)?)?;
            let status = response.status();
            if attempt == 0 && status == StatusCode::TOO_MANY_REQUESTS {
                let wait = parse_retry_after(response.headers().get(RETRY_AFTER))
                    .unwrap_or(Duration::from_secs(1));
                if wait <= MAX_RETRY_WAIT {
                    std::thread::sleep(wait);
                    continue;
                }
            }
            let text = response.text()?;
            let reason = text.to_ascii_lowercase();
            if attempt == 0
                && status == StatusCode::UNAUTHORIZED
                && reason.contains("unknown")
                && reason.contains("key")
                && self.invalidate_enrollment()?
            {
                continue;
            }
            if !status.is_success() {
                bail!(
                    "SMG GraphQL request failed ({status}): {}",
                    safe_gateway_error(&text)
                );
            }
            return parse_graphql_response(&text);
        }
        bail!("SMG authentication recovery exhausted")
    }

    fn post_graphql_value(&self, payload: &Value) -> Result<Value> {
        self.post_graphql(payload)
    }

    fn search_batch_movies(
        &self,
        seeds: &[MovieSeed],
    ) -> Result<(Vec<SearchBatchItem>, u32)> {
        let mut results = Vec::new();
        let mut request_count = 0;
        for chunk in seeds.chunks(SMG_BATCH_LIMIT) {
            request_count += 1;
            let payload = json!({
                "query": SEARCH_BATCH_QUERY,
                "variables": {
                    "requests": chunk.iter().map(|seed| json!({
                        "query": seed.title,
                        "type": "movie",
                        "limit": 5,
                        "year": seed.release_year,
                    })).collect::<Vec<_>>(),
                    "language": self.config.language,
                }
            });
            let response: SearchBatchEnvelope = self.post_graphql(&payload)?;
            results.extend(response.search_tvdb_batch);
        }
        Ok((results, request_count))
    }

    fn search_batch_series(&self, seeds: &[EpisodeSeed]) -> Result<(Vec<SearchBatchItem>, u32)> {
        let mut results = Vec::new();
        let mut request_count = 0;
        for chunk in seeds.chunks(SMG_BATCH_LIMIT) {
            request_count += 1;
            let payload = json!({
                "query": SEARCH_BATCH_QUERY,
                "variables": {
                    "requests": chunk.iter().map(|seed| {
                        let (title, year) = split_movie_title_and_year(&seed.series_title);
                        json!({ "query": title, "type": "series", "limit": 5, "year": year })
                    }).collect::<Vec<_>>(),
                    "language": self.config.language,
                }
            });
            let response: SearchBatchEnvelope = self.post_graphql(&payload)?;
            results.extend(response.search_tvdb_batch);
        }
        Ok((results, request_count))
    }

    fn fetch_movie_details(&self, ids: &[i32]) -> Result<(BTreeMap<i32, SmgMovie>, u32)> {
        let mut results = BTreeMap::new();
        let mut request_count = 0;
        let language = serde_json::to_string(&self.config.language)?;
        for chunk in ids.chunks(SMG_BATCH_LIMIT) {
            request_count += 1;
            let mut query = String::from("query {");
            for (index, id) in chunk.iter().enumerate() {
                query.push_str(&format!(
                    " m{index}: movie(tvdbId: {id}, language: {language}) {{ movie {{ tvdb_id name slug type year status overview poster_url language runtime_minutes sort_title imdb_id studio tmdb_id genres rating external_ratings {{ source normalized }} content_ratings {{ country age_rating certifications {{ value source }} }} artworks {{ kind url language width height }} }} }}"
                ));
            }
            query.push_str(" }");
            let payload = json!({ "query": query });
            let data = self.post_graphql_value(&payload)?;
            let found = chunk.iter().enumerate().filter_map(|(index, id)| {
                let movie = data.get(format!("m{index}"))?.get("movie")?;
                Some((*id, movie))
            }).collect::<Vec<_>>();
            let movies = map_concurrently(&found, TITLES_AT_ONCE, |(id, movie)| -> Result<(i32, SmgMovie)> {
                    let movie = (*movie).clone();
                    let mut recommendation_metadata = movie.clone();
                    if let Some(object) = recommendation_metadata.as_object_mut() { object.remove("artworks"); object.remove("episodes"); }
                    let mut movie: SmgMovie = serde_json::from_value(movie)?;
                    movie.poster_url = match self
                        .artwork_cache
                        .hydrate(&movie.poster_url, &movie.artworks, false)
                    {
                        Ok(url) => url.unwrap_or_default(),
                        Err(error) => {
                            tracing::warn!(tvdb_id = id, %error, "movie artwork hydration deferred");
                            String::new()
                        }
                    };
                    let mut presentation = title_presentation(movie.year, &movie.genres, &movie.external_ratings, movie.rating, &movie.content_ratings);
                    presentation["recommendationMetadata"] = recommendation_metadata;
                    let logo = self.artwork_cache.hydrate_title_logo(&movie.artworks, &self.config.language, "movie", *id, &movie.name);
                    presentation["logoUrl"] = logo["logoUrl"].clone();
                    presentation["logoSelection"] = logo["logoSelection"].clone();
                    if presentation["logoSelection"].is_object() { presentation["logoSelection"]["year"] = json!(movie.year); }
                    self.artwork_cache.save_presentation(&movie.poster_url, presentation)?;
                    Ok((*id, movie))
            });
            for movie in movies {
                let (id, movie) = movie?;
                results.insert(id, movie);
            }
        }
        Ok((results, request_count))
    }

    fn fetch_series_details(&self, ids: &[i32]) -> Result<(BTreeMap<i32, SmgSeries>, u32)> {
        let mut results = BTreeMap::new();
        let mut request_count = 0;
        let language = serde_json::to_string(&self.config.language)?;
        for chunk in ids.chunks(SMG_BATCH_LIMIT) {
            request_count += 1;
            let mut query = String::from("query {");
            for (index, id) in chunk.iter().enumerate() {
                query.push_str(&format!(
                    " s{index}: series(id: \"{id}\", includeEpisodes: true, language: {language}) {{ series {{ tvdb_id name sort_name status year first_aired overview network runtime_minutes poster_url country genres rating external_ratings {{ source normalized }} content_ratings {{ country age_rating certifications {{ value source }} }} artworks {{ kind url language width height }} tagged_aliases {{ name language }} episodes {{ tvdb_id episode_number season_number name aired runtime_minutes is_filler is_recap overview absolute_number image_url }} }} }}"
                ));
            }
            query.push_str(" }");
            let payload = json!({ "query": query });
            let data = self.post_graphql_value(&payload)?;
            let found = chunk.iter().enumerate().filter_map(|(index, id)| {
                let series = data.get(format!("s{index}"))?.get("series")?;
                Some((*id, series))
            }).collect::<Vec<_>>();
            let shows = map_concurrently(&found, TITLES_AT_ONCE, |(id, series)| -> Result<(i32, SmgSeries)> {
                    let series = (*series).clone();
                    let mut recommendation_metadata = series.clone();
                    if let Some(object) = recommendation_metadata.as_object_mut() { object.remove("artworks"); object.remove("episodes"); }
                    let mut series: SmgSeries = serde_json::from_value(series)?;
                    series.poster_url = match self
                        .artwork_cache
                        .hydrate(&series.poster_url, &series.artworks, true)
                    {
                        Ok(url) => url.unwrap_or_default(),
                        Err(error) => {
                            tracing::warn!(tvdb_id = id, %error, "series artwork hydration deferred");
                            String::new()
                        }
                    };
                    let mut presentation = title_presentation(series.year, &series.genres, &series.external_ratings, series.rating, &series.content_ratings);
                    presentation["recommendationMetadata"] = recommendation_metadata;
                    let logo = self.artwork_cache.hydrate_title_logo(&series.artworks, &self.config.language, "series", *id, &series.name);
                    presentation["logoUrl"] = logo["logoUrl"].clone();
                    presentation["logoSelection"] = logo["logoSelection"].clone();
                    if presentation["logoSelection"].is_object() { presentation["logoSelection"]["year"] = json!(series.year); }
                    self.artwork_cache.save_presentation(&series.poster_url, presentation)?;
                    Ok((*id, series))
            });
            for series in shows {
                let (id, series) = series?;
                results.insert(id, series);
            }
        }
        Ok((results, request_count))
    }
}

impl MetadataEnrichmentProvider for SmgMetadataProvider {
    fn enrich_movies(
        &self,
        seeds: &[MovieSeed],
    ) -> Result<(Vec<EnrichmentOutcome<ResolvedMovieMetadata>>, u32, u32)> {
        if seeds.is_empty() {
            return Ok((Vec::new(), 0, 0));
        }

        let (batch_results, search_requests) = self.search_batch_movies(seeds)?;
        let mut accepted_ids = Vec::new();
        for (seed, batch_item) in seeds.iter().zip(batch_results.iter()) {
            if let MatchSelection::Selected(id) = pick_movie_candidate(seed, batch_item) {
                accepted_ids.push(tvdb_id(id));
            }
        }
        accepted_ids.sort_unstable();
        accepted_ids.dedup();

        let (details, detail_requests) = self.fetch_movie_details(&accepted_ids)?;

        let mut outcomes = Vec::with_capacity(seeds.len());
        for (seed, batch_item) in seeds.iter().zip(batch_results.into_iter()) {
            let outcome = match pick_movie_candidate(seed, &batch_item) {
                MatchSelection::Selected(id) => details
                    .get(&tvdb_id(id))
                    .map(map_movie_detail)
                    .map(EnrichmentOutcome::Enriched)
                    .unwrap_or(EnrichmentOutcome::NoMatch),
                MatchSelection::NoMatch => EnrichmentOutcome::NoMatch,
                MatchSelection::Ambiguous => EnrichmentOutcome::Ambiguous,
            };
            outcomes.push(outcome);
        }

        Ok((outcomes, search_requests, detail_requests))
    }

    fn enrich_episodes(
        &self,
        seeds: &[EpisodeSeed],
    ) -> Result<(Vec<EnrichmentOutcome<ResolvedEpisodeMetadata>>, u32, u32)> {
        if seeds.is_empty() {
            return Ok((Vec::new(), 0, 0));
        }

        let (batch_results, search_requests) = self.search_batch_series(seeds)?;
        let mut accepted_ids = Vec::new();
        for (seed, batch_item) in seeds.iter().zip(batch_results.iter()) {
            if let MatchSelection::Selected(id) = pick_series_candidate(seed, batch_item) {
                accepted_ids.push(tvdb_id(id));
            }
        }
        accepted_ids.sort_unstable();
        accepted_ids.dedup();

        let (details, detail_requests) = self.fetch_series_details(&accepted_ids)?;
        let mut outcomes = Vec::with_capacity(seeds.len());
        let mut matched = Vec::new();
        for (seed, batch_item) in seeds.iter().zip(batch_results.into_iter()) {
            let outcome = match pick_series_candidate(seed, &batch_item) {
                MatchSelection::Selected(id) => match details.get(&tvdb_id(id)) {
                    Some(series) => {
                        let outcome = map_series_episode_detail(seed, series);
                        if matches!(&outcome, EnrichmentOutcome::Enriched(_)) {
                            matched.push((seed, series));
                        }
                        outcome
                    },
                    None => EnrichmentOutcome::NoMatch,
                },
                MatchSelection::NoMatch => EnrichmentOutcome::NoMatch,
                MatchSelection::Ambiguous => EnrichmentOutcome::Ambiguous,
            };
            outcomes.push(outcome);
        }
        self.hydrate_stills(matched);
        Ok((outcomes, search_requests, detail_requests))
    }

    fn movie_by_ref(&self, reference: &TitleRef) -> Result<Option<ResolvedMovieMetadata>> {
        let Some(id) = tvdb_reference(reference) else {
            return Ok(None);
        };
        let (details, _) = self.fetch_movie_details(&[id])?;
        Ok(details.get(&id).map(map_movie_detail))
    }

    fn episodes_by_ref(
        &self,
        reference: &TitleRef,
        seeds: &[EpisodeSeed],
    ) -> Result<Option<Vec<ResolvedEpisodeMetadata>>> {
        let Some(id) = tvdb_reference(reference) else {
            return Ok(None);
        };
        let (details, _) = self.fetch_series_details(&[id])?;
        let Some(series) = details.get(&id) else {
            return Ok(None);
        };
        self.hydrate_stills(seeds.iter().map(|seed| (seed, series)));
        Ok(Some(
            seeds.iter().map(|seed| map_episode(seed, series)).collect(),
        ))
    }

    fn search_titles(
        &self,
        kind: TitleKind,
        query: &str,
        year: Option<u16>,
    ) -> Result<Vec<TitleMatch>> {
        let payload = json!({
            "query": SEARCH_BATCH_QUERY,
            "variables": {
                "requests": [{
                    "query": query, "type": search_type(kind), "limit": 10, "year": year,
                }],
                "language": self.config.language,
            }
        });
        let response: SearchBatchEnvelope = self.post_graphql(&payload)?;
        let ids = response
            .search_tvdb_batch
            .iter()
            .flat_map(|item| item.results.iter().map(|result| result.tvdb_id))
            .collect::<Vec<_>>();
        self.fetch_summaries(kind, &ids)
    }

    fn title_by_ref(&self, kind: TitleKind, reference: &TitleRef) -> Result<Option<TitleMatch>> {
        let Some(id) = tvdb_reference(reference) else {
            return Ok(None);
        };
        Ok(self.fetch_summaries(kind, &[id])?.pop())
    }

    fn wanted_title(&self, kind: TitleKind, reference: &TitleRef) -> Result<Option<WantedTitle>> {
        let Some(id) = tvdb_reference(reference) else {
            return Ok(None);
        };
        // Only movies carry their ids in other databases.
        let other_ids = match kind {
            TitleKind::Movie => "imdb_id tmdb_id",
            TitleKind::Series => "",
        };
        let fields = format!(
            "{SUMMARY_FIELDS} {other_ids} content_ratings {{ country age_rating certifications {{ value source }} }}"
        );
        let Some(title) = self.fetch_title_fields(kind, &[id], &fields)?.pop() else {
            return Ok(None);
        };
        let Some(details) = summary(&title) else {
            return Ok(None);
        };
        let mut references = vec![details.reference.clone()];
        references.extend(
            title["imdb_id"]
                .as_str()
                .and_then(non_empty)
                .map(|value| TitleRef::new("imdb", value)),
        );
        references.extend(
            title["tmdb_id"]
                .as_i64()
                .map(|value| TitleRef::new("tmdb", value.to_string())),
        );
        let ratings: Vec<SmgContentRating> =
            serde_json::from_value(title["content_ratings"].clone()).unwrap_or_default();
        Ok(Some(WantedTitle {
            details,
            references,
            certificate: official_rating(&ratings),
        }))
    }

    fn artwork_options(
        &self,
        kind: TitleKind,
        references: &[TitleRef],
    ) -> Result<Vec<super::artwork_cache::ProviderArtwork>> {
        let Some(id) = references.iter().find_map(tvdb_reference) else {
            return Ok(Vec::new());
        };
        let data = self.fetch_title_fields(kind, &[id], "artworks { kind url language width height }")?;
        let artworks = data.into_iter().next().map(|mut title| title["artworks"].take());
        Ok(artworks
            .map(serde_json::from_value)
            .transpose()?
            .unwrap_or_default())
    }
}

const SUMMARY_FIELDS: &str = "tvdb_id name year overview poster_url";

fn summary(title: &Value) -> Option<TitleMatch> {
    let text = |value: &Value| value.as_str().and_then(non_empty);
    Some(TitleMatch {
        reference: TitleRef::new("tvdb", title["tvdb_id"].as_i64()?.to_string()),
        title: text(&title["name"])?,
        original_title: None,
        year: title["year"].as_u64().and_then(|year| u16::try_from(year).ok()),
        overview: text(&title["overview"]),
        poster_url: text(&title["poster_url"]),
    })
}

fn tvdb_reference(reference: &TitleRef) -> Option<i32> {
    (reference.namespace == "tvdb")
        .then(|| reference.value.parse().ok())
        .flatten()
        .filter(|id| *id > 0)
}

fn search_type(kind: TitleKind) -> &'static str {
    match kind {
        TitleKind::Movie => "movie",
        TitleKind::Series => "series",
    }
}

impl SmgMetadataProvider {
    /// Reads a few fields of several titles without saving artwork.
    fn fetch_title_fields(&self, kind: TitleKind, ids: &[i32], fields: &str) -> Result<Vec<Value>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let language = serde_json::to_string(&self.config.language)?;
        let titles = ids
            .iter()
            .enumerate()
            .map(|(index, id)| match kind {
                TitleKind::Movie => format!(
                    "t{index}: movie(tvdbId: {id}, language: {language}) {{ movie {{ {fields} }} }}"
                ),
                TitleKind::Series => format!(
                    "t{index}: series(id: \"{id}\", includeEpisodes: false, language: {language}) {{ series {{ {fields} }} }}"
                ),
            })
            .collect::<Vec<_>>()
            .join(" ");
        let mut data = self.post_graphql_value(&json!({ "query": format!("query {{ {titles} }}") }))?;
        Ok((0..ids.len())
            .map(|index| data[format!("t{index}")][search_type(kind)].take())
            .filter(Value::is_object)
            .collect())
    }

    fn fetch_summaries(&self, kind: TitleKind, ids: &[i32]) -> Result<Vec<TitleMatch>> {
        Ok(self
            .fetch_title_fields(kind, ids, SUMMARY_FIELDS)?
            .iter()
            .filter_map(summary)
            .collect())
    }

    fn hydrate_stills<'a>(
        &self,
        episodes: impl IntoIterator<Item = (&'a EpisodeSeed, &'a SmgSeries)>,
    ) {
        let mut stills = BTreeMap::<&str, BTreeMap<String, String>>::new();
        for (seed, series) in episodes {
            let episode = find_episode(seed, series).filter(|episode| !episode.image_url.is_empty());
            if let Some(episode) = episode {
                stills.entry(&series.poster_url).or_default().insert(
                    format!("{}:{}", episode.season_number, episode.episode_number),
                    episode.image_url.clone(),
                );
            }
        }
        for (poster, stills) in stills {
            self.artwork_cache.hydrate_stills(poster, &stills);
        }
    }
}

#[derive(Debug)]
enum EnrollmentError {
    VersionIncompatible {
        minimum_version: String,
        your_version: String,
        message: String,
    },
    RateLimited {
        retry_after: Option<Duration>,
        message: String,
    },
    Other(String),
}

impl EnrollmentError {
    fn code(&self) -> &'static str {
        match self {
            Self::VersionIncompatible { .. } => "version_incompatible",
            Self::RateLimited { .. } => "rate_limited",
            Self::Other(_) => "registration_failed",
        }
    }
}

impl fmt::Display for EnrollmentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::VersionIncompatible {
                minimum_version,
                your_version,
                message,
            } => write!(
                f,
                "version incompatible: minimum={minimum_version}, yours={your_version}, message={message}"
            ),
            Self::RateLimited {
                retry_after,
                message,
            } => {
                if let Some(retry_after) = retry_after {
                    write!(
                        f,
                        "rate limited: retry_after={}s, message={message}",
                        retry_after.as_secs()
                    )
                } else {
                    write!(f, "rate limited: message={message}")
                }
            }
            Self::Other(message) => f.write_str(message),
        }
    }
}

#[derive(Deserialize)]
struct RegisterChallenge {
    challenge_id: String,
    challenge_type: String,
    client_family: String,
    instance_id: String,
    nonce: String,
    expires_at: String,
    enrollment_generation: u64,
}

#[derive(Deserialize)]
struct RegisterResponse {
    status: String,
    key_id: String,
    instance_id: String,
    client_family: String,
    enrollment_generation: u64,
}

impl std::error::Error for EnrollmentError {}

fn safe_gateway_error(body: &str) -> String {
    // Only preserve diagnostic fields; never echo optional keys or credentials.
    if let Ok(value) = serde_json::from_str::<Value>(body) {
        return ["error", "message", "minimum_version", "your_version"]
            .iter()
            .filter_map(|key| {
                value
                    .get(key)
                    .and_then(Value::as_str)
                    .map(|text| format!("{key}={}", text.chars().take(512).collect::<String>()))
            })
            .collect::<Vec<_>>()
            .join("; ");
    }
    "non-JSON gateway error".to_string()
}

fn registration_response<T: for<'de> Deserialize<'de>>(
    response: reqwest::blocking::Response,
    phase: &str,
) -> Result<T> {
    let status = response.status();
    let retry_after = parse_retry_after(response.headers().get(RETRY_AFTER));
    let body = response.text()?;
    if status.is_success() {
        return Ok(serde_json::from_str(&body).context("invalid SMG registration response")?);
    }
    let summary = format!("{phase} ({status}): {}", safe_gateway_error(&body));
    if status == StatusCode::TOO_MANY_REQUESTS || retry_after.is_some() {
        return Err(EnrollmentError::RateLimited {
            retry_after,
            message: summary,
        }
        .into());
    }
    let value: Value = serde_json::from_str(&body).unwrap_or_default();
    if status == StatusCode::UNPROCESSABLE_ENTITY && value["error"] == "version_incompatible" {
        return Err(EnrollmentError::VersionIncompatible {
            minimum_version: value["minimum_version"].as_str().unwrap_or_default().into(),
            your_version: value["your_version"].as_str().unwrap_or_default().into(),
            message: summary,
        }
        .into());
    }
    Err(EnrollmentError::Other(summary).into())
}

#[derive(Debug, Deserialize)]
struct SearchBatchEnvelope {
    #[serde(rename = "searchTvdbBatch")]
    search_tvdb_batch: Vec<SearchBatchItem>,
}

#[derive(Debug, Clone, Deserialize)]
struct SearchBatchItem {
    results: Vec<SearchBatchResultItem>,
    total_results: i32,
}

#[derive(Debug, Clone, Deserialize)]
struct SearchBatchResultItem {
    tvdb_id: i32,
    name: String,
    year: Option<u16>,
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
struct SmgRating { source: String, normalized: f64 }
#[derive(Debug, Clone, Deserialize)]
struct SmgContentRating {
    country: String,
    age_rating: Option<u32>,
    #[serde(default)]
    certifications: Vec<SmgCertification>,
}
#[derive(Debug, Clone, Deserialize)]
struct SmgCertification { value: String }

/// Prefers the local UK certificate; never inferred from genre, filename or US age guidance.
fn official_rating(certifications: &[SmgContentRating]) -> Option<String> {
    ["GB", "US"].iter().find_map(|country| {
        let rating = certifications.iter().find(|rating| rating.country == *country)?;
        rating.certifications.iter().find(|entry| !entry.value.trim().is_empty()).map(|entry| entry.value.clone())
            .or_else(|| rating.age_rating.map(|age| age.to_string()))
    })
}

fn title_presentation(year: Option<u16>, genres: &[String], ratings: &[SmgRating], fallback: Option<f64>, certifications: &[SmgContentRating]) -> Value {
    let ratings = ratings.iter().filter(|rating| rating.normalized.is_finite() && (0.0..=10.0).contains(&rating.normalized)).collect::<Vec<_>>();
    let combined = if ratings.is_empty() { fallback } else {
        Some(ratings.iter().map(|rating| rating.normalized).sum::<f64>() / ratings.len() as f64)
    };
    let official = official_rating(certifications);
    json!({"year": year, "genres": genres, "combinedRating": combined, "ratings": ratings, "officialRating": official})
}

#[derive(Debug, Clone, Deserialize)]
struct SmgMovie {
    #[serde(default)]
    rating: Option<f64>,
    #[serde(default)]
    external_ratings: Vec<SmgRating>,
    #[serde(default)]
    content_ratings: Vec<SmgContentRating>,
    tvdb_id: i32,
    name: String,
    year: Option<u16>,
    status: String,
    overview: String,
    poster_url: String,
    #[serde(default)]
    artworks: Vec<super::artwork_cache::ProviderArtwork>,
    language: String,
    runtime_minutes: i32,
    sort_title: String,
    imdb_id: String,
    studio: String,
    tmdb_id: Option<i32>,
    #[serde(default)]
    genres: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct SmgAlias {
    name: String,
}

#[derive(Debug, Clone, Deserialize)]
struct SmgSeries {
    #[serde(default)]
    rating: Option<f64>,
    #[serde(default)]
    external_ratings: Vec<SmgRating>,
    #[serde(default)]
    content_ratings: Vec<SmgContentRating>,
    tvdb_id: i32,
    name: String,
    sort_name: String,
    status: String,
    year: Option<u16>,
    first_aired: String,
    overview: String,
    network: String,
    runtime_minutes: i32,
    poster_url: String,
    #[serde(default)]
    artworks: Vec<super::artwork_cache::ProviderArtwork>,
    #[serde(default)]
    genres: Vec<String>,
    country: String,
    tagged_aliases: Vec<SmgAlias>,
    episodes: Vec<SmgEpisode>,
}

#[derive(Debug, Clone, Deserialize)]
struct SmgEpisode {
    #[serde(default)]
    image_url: String,
    tvdb_id: i32,
    episode_number: u32,
    season_number: u32,
    name: String,
    aired: String,
    runtime_minutes: i32,
    is_filler: bool,
    is_recap: bool,
    overview: String,
    absolute_number: String,
}

const SEARCH_BATCH_QUERY: &str = r#"
query SearchTvdbBatch($requests: [TvdbSearchBatchRequestInput!]!, $language: String! = "eng") {
  searchTvdbBatch(requests: $requests, language: $language) {
    total_results
    results {
      tvdb_id
      name
      year
    }
  }
}
"#;

fn parse_graphql_response<T: for<'de> Deserialize<'de>>(text: &str) -> Result<T> {
    let payload: GraphqlResponse<T> = serde_json::from_str(text)?;
    if let Some(errors) = payload.errors {
        let message = errors
            .first()
            .map(|error| error.message.as_str())
            .unwrap_or("SMG returned GraphQL errors");
        bail!("{message}");
    }
    payload
        .data
        .ok_or_else(|| anyhow!("SMG returned empty GraphQL data"))
}

fn normalize_graphql_endpoint(base_url: &str) -> String {
    let trimmed = base_url.trim_end_matches('/');
    if trimmed.ends_with(GRAPHQL_PATH) {
        trimmed.to_string()
    } else {
        format!("{trimmed}{GRAPHQL_PATH}")
    }
}

fn normalize_registration_url(base_url: &str) -> String {
    let trimmed = base_url.trim_end_matches('/');
    if trimmed.ends_with(GRAPHQL_PATH) {
        format!(
            "{}{REGISTRATION_PATH}",
            trimmed.trim_end_matches(GRAPHQL_PATH)
        )
    } else {
        format!("{trimmed}{REGISTRATION_PATH}")
    }
}

fn parse_timestamp_ms(value: &str) -> Result<u64> {
    Ok(chrono::DateTime::parse_from_rfc3339(value)?
        .timestamp_millis()
        .max(0) as u64)
}

fn retry_delay_from_error(error: &EnrollmentError, attempts: u32) -> Duration {
    match error {
        EnrollmentError::RateLimited {
            retry_after: Some(delay),
            ..
        } => *delay,
        EnrollmentError::RateLimited { .. } => Duration::from_secs(60),
        EnrollmentError::VersionIncompatible { .. } => Duration::from_secs(300),
        EnrollmentError::Other(_) => Duration::from_secs(60 * u64::from(attempts.clamp(1, 30))),
    }
}

fn parse_retry_after(header: Option<&reqwest::header::HeaderValue>) -> Option<Duration> {
    let header = header?.to_str().ok()?.trim().to_string();
    if header.is_empty() {
        return None;
    }
    if let Ok(seconds) = header.parse::<u64>() {
        return Some(Duration::from_secs(seconds));
    }
    let retry_at = chrono::DateTime::parse_from_rfc2822(&header).ok()?;
    let now = chrono::Utc::now();
    let retry_at = retry_at.with_timezone(&chrono::Utc);
    if retry_at <= now {
        return None;
    }
    (retry_at - now).to_std().ok()
}

/// Whether this build can enroll a new server.
pub(crate) fn can_enroll() -> bool {
    embedded_registration_secret().is_some()
}

fn embedded_registration_secret() -> Option<String> {
    reveal_embedded(EMBEDDED_SMG_REGISTRATION_SECRET?)
}

/// Reads a value that `build.rs` hid from a plain search of the program file.
pub(super) fn reveal_embedded(bytes: &[u8]) -> Option<String> {
    const KEY: &[u8] = b"volt-smg-obfuscation-v1";
    let bytes = bytes
        .iter()
        .enumerate()
        .map(|(index, byte)| byte ^ KEY[index % KEY.len()] ^ (index as u8).wrapping_mul(31))
        .collect();
    String::from_utf8(bytes)
        .ok()
        .filter(|value| !value.is_empty())
}

fn pick_movie_candidate(seed: &MovieSeed, item: &SearchBatchItem) -> MatchSelection {
    pick_search_candidate(&seed.title, seed.release_year, item)
}

fn pick_series_candidate(seed: &EpisodeSeed, item: &SearchBatchItem) -> MatchSelection {
    let (title, year) = split_movie_title_and_year(&seed.series_title);
    pick_search_candidate(&title, year, item)
}

fn pick_search_candidate(title: &str, year: Option<u16>, item: &SearchBatchItem) -> MatchSelection {
    let candidates = item
        .results
        .iter()
        .map(|result| MatchCandidate {
            id: i64::from(result.tvdb_id),
            names: vec![result.name.clone()],
            year: result.year,
            votes: None,
        })
        .collect::<Vec<_>>();
    let total = usize::try_from(item.total_results).unwrap_or(candidates.len());
    pick_match(title, year, &candidates, total)
}

fn tvdb_id(id: i64) -> i32 {
    // Candidates are built from i32 ids above.
    i32::try_from(id).unwrap_or_default()
}

fn map_movie_detail(movie: &SmgMovie) -> ResolvedMovieMetadata {
    let mut external_refs = vec![smg_ref("tvdb", movie.tvdb_id.to_string())];
    if !movie.imdb_id.trim().is_empty() {
        external_refs.push(smg_ref("imdb", movie.imdb_id.trim()));
    }
    if let Some(tmdb_id) = movie.tmdb_id {
        external_refs.push(smg_ref("tmdb", tmdb_id.to_string()));
    }
    ResolvedMovieMetadata {
        title: movie.name.clone(),
        sort_title: non_empty(&movie.sort_title),
        summary: non_empty(&movie.overview),
        release_year: movie.year,
        poster_url: non_empty(&movie.poster_url),
        runtime_ms: runtime_minutes_to_ms(movie.runtime_minutes),
        status: non_empty(&movie.status),
        studio: non_empty(&movie.studio),
        genres: movie.genres.clone(),
        language: non_empty(&movie.language),
        external_refs,
        enrichment_state: MetadataEnrichmentState::SmgEnriched,
        provider: Some(SMG_PROVIDER_KEY.to_string()),
        enriched_at_ms: TimestampMs::now().0,
    }
}

fn map_series_episode_detail(
    seed: &EpisodeSeed,
    series: &SmgSeries,
) -> EnrichmentOutcome<ResolvedEpisodeMetadata> {
    if !series_name_matches(seed, series) {
        return EnrichmentOutcome::NoMatch;
    }
    EnrichmentOutcome::Enriched(map_episode(seed, series))
}

fn find_episode<'a>(seed: &EpisodeSeed, series: &'a SmgSeries) -> Option<&'a SmgEpisode> {
    series.episodes.iter().find(|episode| match &seed.aired_on {
        Some(date) => episode.aired == *date,
        None => {
            episode.season_number == seed.season_number
                && episode.episode_number == seed.episode_number
        }
    })
}

/// An episode SMG does not list yet keeps its file name, but still belongs to the series.
fn map_episode(seed: &EpisodeSeed, series: &SmgSeries) -> ResolvedEpisodeMetadata {
    let now = TimestampMs::now().0;
    let resolved_series = ResolvedSeriesMetadata {
        title: series.name.clone(),
        sort_title: non_empty(&series.sort_name),
        summary: non_empty(&series.overview),
        year: series.year,
        first_aired_on: non_empty(&series.first_aired),
        poster_url: non_empty(&series.poster_url),
        runtime_ms: runtime_minutes_to_ms(series.runtime_minutes),
        status: non_empty(&series.status),
        network: non_empty(&series.network),
        country: non_empty(&series.country),
        language: None,
        external_refs: vec![smg_ref("tvdb", series.tvdb_id.to_string())],
        enrichment_state: MetadataEnrichmentState::SmgEnriched,
        provider: Some(SMG_PROVIDER_KEY.to_string()),
        enriched_at_ms: now,
    };
    let Some(episode) = find_episode(seed, series) else {
        return ResolvedEpisodeMetadata {
            series: resolved_series,
            season_number: seed.season_number,
            episode_number: seed.episode_number,
            absolute_number: None,
            title: seed.episode_title.clone(),
            summary: None,
            runtime_ms: None,
            aired_on: seed.aired_on.clone(),
            is_filler: false,
            is_recap: false,
            external_refs: Vec::new(),
            enrichment_state: MetadataEnrichmentState::LocalFallback,
            provider: None,
            enriched_at_ms: now,
        };
    };
    ResolvedEpisodeMetadata {
        series: resolved_series,
        season_number: episode.season_number,
        episode_number: episode.episode_number,
        absolute_number: parse_optional_number(&episode.absolute_number),
        title: non_empty(&episode.name).unwrap_or_else(|| seed.episode_title.clone()),
        summary: non_empty(&episode.overview),
        runtime_ms: runtime_minutes_to_ms(episode.runtime_minutes),
        aired_on: non_empty(&episode.aired),
        is_filler: episode.is_filler,
        is_recap: episode.is_recap,
        external_refs: vec![smg_ref("tvdb", episode.tvdb_id.to_string())],
        enrichment_state: MetadataEnrichmentState::SmgEnriched,
        provider: Some(SMG_PROVIDER_KEY.to_string()),
        enriched_at_ms: now,
    }
}

fn series_name_matches(seed: &EpisodeSeed, series: &SmgSeries) -> bool {
    let title = split_movie_title_and_year(&seed.series_title).0;
    same_title(&series.name, &title)
        || series
            .tagged_aliases
            .iter()
            .any(|alias| same_title(&alias.name, &title))
}

fn parse_optional_number(value: &str) -> Option<u32> {
    value.trim().parse::<u32>().ok()
}

fn non_empty(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn runtime_minutes_to_ms(value: i32) -> Option<u64> {
    (value > 0).then_some(value as u64 * 60_000)
}

#[derive(Debug, Deserialize)]
struct GraphqlError {
    message: String,
}

#[derive(Debug, Deserialize)]
struct GraphqlResponse<T> {
    data: Option<T>,
    errors: Option<Vec<GraphqlError>>,
}

#[cfg(test)]
mod tests {
    use super::parse_retry_after;
    use std::time::Duration;

    #[test]
    fn series_folder_year_matches_and_disambiguates_provider_titles() {
        let seed = super::EpisodeSeed {
            series_title: "Better Call Saul (2015)".into(),
            season_number: 1,
            episode_number: 1,
            episode_title: "Pilot".into(),
            aired_on: None,
        };
        let results: super::SearchBatchItem = serde_json::from_value(serde_json::json!({
            "total_results": 2, "results": [
                {"tvdb_id": 1, "name": "Better Call Saul", "year": 2015},
                {"tvdb_id": 2, "name": "Better Call Saul", "year": 2030}
            ]
        }))
        .unwrap();
        assert!(matches!(
            super::pick_series_candidate(&seed, &results),
            super::MatchSelection::Selected(1)
        ));
    }

    #[test]
    fn retry_after_parser_reads_seconds() {
        let header = reqwest::header::HeaderValue::from_static("12");
        assert_eq!(
            parse_retry_after(Some(&header)),
            Some(Duration::from_secs(12))
        );
    }
}

#[cfg(test)]
mod presentation_tests {
    use super::*;
    #[test]
    fn combines_all_valid_normalized_providers_and_prefers_uk_certificate() {
        let ratings = vec![SmgRating { source: "imdb".into(), normalized: 8.0 }, SmgRating { source: "tomatoes".into(), normalized: 9.0 }, SmgRating { source: "bad".into(), normalized: 90.0 }];
        let certs = vec![SmgContentRating { country: "US".into(), age_rating: Some(17), certifications: vec![] }, SmgContentRating { country: "GB".into(), age_rating: None, certifications: vec![SmgCertification { value: "15".into() }] }];
        let value = title_presentation(Some(2026), &[], &ratings, Some(3.0), &certs);
        assert_eq!(value["combinedRating"], 8.5);
        assert_eq!(value["ratings"].as_array().unwrap().len(), 2);
        assert_eq!(value["officialRating"], "15");
        assert!(title_presentation(None, &[], &[], None, &[])["combinedRating"].is_null());
    }
}
