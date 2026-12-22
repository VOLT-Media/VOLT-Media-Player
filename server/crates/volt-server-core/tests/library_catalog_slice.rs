#[path = "support/datastore.rs"]
mod datastore;

use datastore::run_datastore_future;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use tempfile::tempdir;
use volt_model::identity::ids::{IngestCandidateId, LibraryId, MediaSourceId, MovieId, SeriesId};
use volt_model::jobs::JobRunState;
use volt_model::library::{
    IngestStatus, MediaAudioTrack, MediaSourceAvailability, MediaSourceProbeStatus,
    MediaSourceTechnicalDetails, MediaSubtitleTrack, MetadataEnrichmentState, MetadataStatus,
    SubtitleDeliveryKind,
};
use volt_server_core::App;
use volt_server_core::audit::model::{ActionContext, AuditActorRef, AuditLogFilter, AuditLogPage};
use volt_server_core::config::AppConfig;
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::library::jobs::scan_root_job_id;
use volt_server_core::library::model::ScannedMediaFile;
use volt_server_core::library::persistence::StoreLibraryRepository;
use volt_server_core::library::probe::ffprobe::FfprobeMediaSourceProber;
use volt_server_core::library::probe::port::MediaSourceProber;
use volt_server_core::library::repository::LibraryRepository;
use volt_server_core::library::scanner::filesystem::LocalFilesystemScanner;
use volt_server_core::library::service::LibraryService;
use volt_server_core::metadata::model::{ResolvedExternalRef, ResolvedMovieMetadata};
use volt_server_core::persistence::datastore::DatastoreEngine;

fn test_config(database_path: std::path::PathBuf) -> AppConfig {
    let mut config = AppConfig::default();
    let root = database_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."));
    config.search_data_dir = root.join("search-data");
    config.database_path = database_path;
    config.smg_base_url = None;
    config
}

fn app_for_config(config: AppConfig, expected_engine: DatastoreEngine) -> Result<App> {
    let app = App::new(config)?;
    assert_eq!(app.datastore().engine(), expected_engine);
    Ok(app)
}

fn run_datastore_case<F>(case: F) -> Result<()>
where
    F: Fn(AppConfig, &Path, DatastoreEngine) -> Result<()>,
{
    run_sqlite_case(|config, root| case(config, root, DatastoreEngine::Sqlite))?;
    run_postgres_case(|config, root| case(config, root, DatastoreEngine::Postgres))
}

fn run_sqlite_case<F>(case: F) -> Result<()>
where
    F: FnOnce(AppConfig, &Path) -> Result<()>,
{
    let temp = tempdir()?;
    case(test_config(temp.path().join("volt.sqlite3")), temp.path())
}

fn run_postgres_case<F>(case: F) -> Result<()>
where
    F: FnOnce(AppConfig, &Path) -> Result<()>,
{
    let Some(raw_url) = std::env::var("VOLT_TEST_POSTGRES_URL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    else {
        eprintln!(
            "skipping PostgreSQL library catalog core smoke; VOLT_TEST_POSTGRES_URL is not set"
        );
        return Ok(());
    };

    let admin_pool = run_datastore_future({
        let raw_url = raw_url.clone();
        async move {
            sqlx::PgPool::connect(&raw_url)
                .await
                .context("connect to postgres admin URL")
        }
    })?;
    let schema = format!(
        "volt_core_library_catalog_{}",
        uuid::Uuid::now_v7().simple()
    );

    run_datastore_future({
        let admin_pool = admin_pool.clone();
        let schema = schema.clone();
        async move {
            sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
                .execute(&admin_pool)
                .await
                .context("create postgres test schema")?;
            Ok(())
        }
    })?;

    let result = (|| {
        let temp = tempdir()?;
        let mut config = test_config(temp.path().join("volt.sqlite3"));
        config.datastore_url = Some(postgres_url_with_search_path(&raw_url, &schema)?);
        case(config, temp.path())
    })();

    run_datastore_future({
        let schema = schema.clone();
        async move {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "DROP SCHEMA IF EXISTS {schema} CASCADE"
            )))
            .execute(&admin_pool)
            .await
            .context("drop postgres test schema")?;
            Ok(())
        }
    })?;

    result
}

async fn run_async_datastore_case<F, Fut>(case: F) -> Result<()>
where
    F: Fn(AppConfig, std::path::PathBuf, DatastoreEngine) -> Fut + Copy,
    Fut: std::future::Future<Output = Result<()>>,
{
    run_sqlite_async_case(|config, root| case(config, root, DatastoreEngine::Sqlite)).await?;
    run_postgres_async_case(|config, root| case(config, root, DatastoreEngine::Postgres)).await
}

async fn run_sqlite_async_case<F, Fut>(case: F) -> Result<()>
where
    F: FnOnce(AppConfig, std::path::PathBuf) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    let temp = tempdir()?;
    let root = temp.path().to_path_buf();
    case(test_config(root.join("volt.sqlite3")), root).await
}

async fn run_postgres_async_case<F, Fut>(case: F) -> Result<()>
where
    F: FnOnce(AppConfig, std::path::PathBuf) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    let Some(raw_url) = std::env::var("VOLT_TEST_POSTGRES_URL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    else {
        eprintln!(
            "skipping PostgreSQL library catalog core smoke; VOLT_TEST_POSTGRES_URL is not set"
        );
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!(
        "volt_core_library_catalog_{}",
        uuid::Uuid::now_v7().simple()
    );

    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&admin_pool)
        .await
        .context("create postgres test schema")?;

    let result = {
        let temp = tempdir()?;
        let root = temp.path().to_path_buf();
        let mut config = test_config(root.join("volt.sqlite3"));
        config.datastore_url = Some(postgres_url_with_search_path(&raw_url, &schema)?);
        case(config, root).await
    };

    sqlx::query(sqlx::AssertSqlSafe(format!(
        "DROP SCHEMA IF EXISTS {schema} CASCADE"
    )))
    .execute(&admin_pool)
    .await
    .context("drop postgres test schema")?;

    result
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}

fn store_library_repository(app: &App) -> Result<StoreLibraryRepository> {
    if let Some(sqlite) = app.datastore().sqlite_services() {
        return Ok(StoreLibraryRepository::new(sqlite.datastore()));
    }
    if let Some(postgres) = app.datastore().postgres_services() {
        return Ok(StoreLibraryRepository::new(postgres.datastore()));
    }
    Err(anyhow::anyhow!("app datastore is not configured"))
}

fn create_media_file(root: &Path, relative_path: &str, bytes: &[u8]) -> Result<()> {
    let path = root.join(relative_path);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, bytes)?;
    Ok(())
}

fn create_library_root_path(base: &Path, name: &str) -> Result<String> {
    let path = base.join("media").join(name);
    std::fs::create_dir_all(&path)?;
    Ok(path.canonicalize()?.to_string_lossy().into_owned())
}

fn compute_deep_fingerprint(path: &Path) -> Result<String> {
    const SAMPLE_BYTES: usize = 64 * 1024;

    let mut file = std::fs::File::open(path)?;
    let file_size_bytes = file.metadata()?.len();
    let mut hasher = Sha256::new();
    hasher.update(file_size_bytes.to_le_bytes());

    let mut prefix = vec![0_u8; SAMPLE_BYTES.min(file_size_bytes as usize)];
    let prefix_read = file.read(&mut prefix)?;
    hasher.update(&prefix[..prefix_read]);

    if file_size_bytes > SAMPLE_BYTES as u64 {
        let suffix_size = SAMPLE_BYTES.min(file_size_bytes as usize);
        file.seek(SeekFrom::End(-(suffix_size as i64)))?;
        let mut suffix = vec![0_u8; suffix_size];
        let suffix_read = file.read(&mut suffix)?;
        hasher.update(&suffix[..suffix_read]);
    }

    Ok(format!("{:x}", hasher.finalize()))
}

fn seed_existing_source(
    app: &App,
    root_id: LibraryId,
    absolute_path: &Path,
    relative_path: &str,
    source_signature_scheme: &str,
    source_signature_value: &str,
    now_ms: u64,
) -> Result<MediaSourceId> {
    let media_source_id = MediaSourceId::new();
    let candidate_id = IngestCandidateId::new();
    let file_signature = compute_deep_fingerprint(absolute_path)?;
    let media_source_id_text = media_source_id.to_string();
    let candidate_id_text = candidate_id.to_string();
    let root_id_text = root_id.to_string();
    let absolute_path_text = absolute_path.canonicalize()?.to_string_lossy().into_owned();
    let relative_path_text = relative_path.to_string();
    let display_name = absolute_path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("unknown")
        .to_string();
    let file_size_bytes = i64::try_from(std::fs::metadata(absolute_path)?.len())?;
    let now_ms = i64::try_from(now_ms)?;
    let source_signature_scheme = source_signature_scheme.to_string();
    let source_signature_value = source_signature_value.to_string();

    if let Some(sqlite) = app.datastore().sqlite_services() {
        let pool = sqlite.pool().clone();
        let media_source_id_text_for_candidate = media_source_id_text.clone();
        let root_id_text_for_candidate = root_id_text.clone();
        run_datastore_future(async move {
            sqlx::query(
                "insert into media_sources (
                    media_source_id, library_root_id, owner_kind, owner_id, absolute_path, relative_path,
                    display_name, file_size_bytes, modified_at_ms, source_signature_scheme,
                    source_signature_value, file_signature, availability_status,
                    probe_status, probe_error, technical_details_json, duration_ms, container,
                    video_codec, video_profile, video_level, video_bit_depth, video_chroma_subsampling,
                    width, height, frame_rate, bitrate_bps, audio_tracks_json, subtitle_tracks_json,
                    created_at_ms, updated_at_ms, last_seen_at_ms, unavailable_at_ms
                ) values (
                    ?1, ?2, null, null, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'available', 'pending', null,
                    null, null, null, null, null, null, null, null, null, null, null, null, '[]', '[]',
                    ?11, ?11, ?11, null
                )",
            )
            .bind(media_source_id_text)
            .bind(root_id_text)
            .bind(absolute_path_text)
            .bind(relative_path_text)
            .bind(display_name)
            .bind(file_size_bytes)
            .bind(now_ms)
            .bind(source_signature_scheme)
            .bind(source_signature_value)
            .bind(file_signature)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            sqlx::query(
                "insert into ingest_candidates (
                    ingest_candidate_id, library_root_id, media_source_id, ingest_status,
                    metadata_status, discovered_at_ms, updated_at_ms, unavailable_at_ms
                ) values (?1, ?2, ?3, 'discovered', 'pending', ?4, ?4, null)",
            )
            .bind(candidate_id_text)
            .bind(root_id_text_for_candidate)
            .bind(media_source_id_text_for_candidate)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            Ok(())
        })?;
    } else if let Some(postgres) = app.datastore().postgres_services() {
        let pool = postgres.pool().clone();
        let media_source_id_text_for_candidate = media_source_id_text.clone();
        let root_id_text_for_candidate = root_id_text.clone();
        run_datastore_future(async move {
            sqlx::query(
                "insert into media_sources (
                    media_source_id, library_root_id, owner_kind, owner_id, absolute_path, relative_path,
                    display_name, file_size_bytes, modified_at_ms, source_signature_scheme,
                    source_signature_value, file_signature, availability_status,
                    probe_status, probe_error, technical_details_json, duration_ms, container,
                    video_codec, video_profile, video_level, video_bit_depth, video_chroma_subsampling,
                    width, height, frame_rate, bitrate_bps, audio_tracks_json, subtitle_tracks_json,
                    created_at_ms, updated_at_ms, last_seen_at_ms, unavailable_at_ms
                ) values (
                    $1, $2, null, null, $3, $4, $5, $6, $7, $8, $9, $10, 'available', 'pending', null,
                    null, null, null, null, null, null, null, null, null, null, null, null, '[]', '[]',
                    $11, $11, $11, null
                )",
            )
            .bind(media_source_id_text)
            .bind(root_id_text)
            .bind(absolute_path_text)
            .bind(relative_path_text)
            .bind(display_name)
            .bind(file_size_bytes)
            .bind(now_ms)
            .bind(source_signature_scheme)
            .bind(source_signature_value)
            .bind(file_signature)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            sqlx::query(
                "insert into ingest_candidates (
                    ingest_candidate_id, library_root_id, media_source_id, ingest_status,
                    metadata_status, discovered_at_ms, updated_at_ms, unavailable_at_ms
                ) values ($1, $2, $3, 'discovered', 'pending', $4, $4, null)",
            )
            .bind(candidate_id_text)
            .bind(root_id_text_for_candidate)
            .bind(media_source_id_text_for_candidate)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            Ok(())
        })?;
    } else {
        return Err(anyhow::anyhow!("app datastore is not configured"));
    }

    Ok(media_source_id)
}

fn scanned_file(
    path: &Path,
    root_path: &Path,
    source_signature_value: &str,
) -> Result<ScannedMediaFile> {
    let metadata = std::fs::metadata(path)?;
    Ok(ScannedMediaFile {
        absolute_path: path.canonicalize()?.to_string_lossy().into_owned(),
        relative_path: path.strip_prefix(root_path)?.to_string_lossy().into_owned(),
        display_name: path
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or("unknown")
            .to_string(),
        file_size_bytes: metadata.len(),
        modified_at_ms: 1,
        source_signature_scheme: "unix_size_mtime_nsec_v1".to_string(),
        source_signature_value: source_signature_value.to_string(),
    })
}

fn seed_incomplete_movie_and_series(
    app: &App,
    database_path: &std::path::Path,
    root_name: &str,
) -> Result<(MovieId, SeriesId)> {
    let actor = app.system_actor();
    let root_path = create_library_root_path(
        database_path
            .parent()
            .unwrap_or_else(|| std::path::Path::new(".")),
        root_name,
    )?;
    let root = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: root_name.to_string(),
            path: root_path,
            collection_type: None,
        },
    )?;
    let movie_id = MovieId::new();
    let series_id = SeriesId::new();
    let movie_id_text = movie_id.to_string();
    let series_id_text = series_id.to_string();
    let root_id_text = root.id.to_string();
    let now_ms = 1_i64;

    if let Some(sqlite) = app.datastore().sqlite_services() {
        let pool = sqlite.pool().clone();
        let root_id_text_for_series = root_id_text.clone();
        run_datastore_future(async move {
            sqlx::query(
                "insert into movies (
                    movie_id, library_root_id, title, summary, release_year, metadata_complete, created_at_ms, updated_at_ms
                ) values (?1, ?2, 'Hidden Movie', null, 2024, 0, ?3, ?3)",
            )
            .bind(movie_id_text)
            .bind(root_id_text)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            sqlx::query(
                "insert into series (
                    series_id, library_root_id, title, summary, metadata_complete, created_at_ms, updated_at_ms
                ) values (?1, ?2, 'Hidden Series', null, 0, ?3, ?3)",
            )
            .bind(series_id_text)
            .bind(root_id_text_for_series)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            Ok(())
        })?;
    } else if let Some(postgres) = app.datastore().postgres_services() {
        let pool = postgres.pool().clone();
        let root_id_text_for_series = root_id_text.clone();
        run_datastore_future(async move {
            sqlx::query(
                "insert into movies (
                    movie_id, library_root_id, title, summary, release_year, metadata_complete, created_at_ms, updated_at_ms
                ) values ($1, $2, 'Hidden Movie', null, 2024, false, $3, $3)",
            )
            .bind(movie_id_text)
            .bind(root_id_text)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            sqlx::query(
                "insert into series (
                    series_id, library_root_id, title, summary, metadata_complete, created_at_ms, updated_at_ms
                ) values ($1, $2, 'Hidden Series', null, false, $3, $3)",
            )
            .bind(series_id_text)
            .bind(root_id_text_for_series)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            Ok(())
        })?;
    } else {
        return Err(anyhow::anyhow!("app datastore is not configured"));
    }

    Ok((movie_id, series_id))
}

fn insert_episode_with_mismatched_season(app: &App, root_id: LibraryId) -> Result<String> {
    let series_a = volt_model::identity::ids::SeriesId::new();
    let series_b = volt_model::identity::ids::SeriesId::new();
    let season = volt_model::identity::ids::SeasonId::new();
    let episode = volt_model::identity::ids::EpisodeId::new();
    let root_id_text = root_id.to_string();
    let series_a_text = series_a.to_string();
    let series_b_text = series_b.to_string();
    let season_text = season.to_string();
    let episode_text = episode.to_string();
    let now_ms = 1_i64;

    if let Some(sqlite) = app.datastore().sqlite_services() {
        let pool = sqlite.pool().clone();
        run_datastore_future(async move {
            sqlx::query(
                "insert into series (series_id, library_root_id, title, summary, metadata_complete, created_at_ms, updated_at_ms) values (?1, ?2, 'Series A', null, 1, ?3, ?3)",
            )
            .bind(series_a_text.clone())
            .bind(root_id_text.clone())
            .bind(now_ms)
            .execute(&pool)
            .await?;
            sqlx::query(
                "insert into series (series_id, library_root_id, title, summary, metadata_complete, created_at_ms, updated_at_ms) values (?1, ?2, 'Series B', null, 1, ?3, ?3)",
            )
            .bind(series_b_text.clone())
            .bind(root_id_text)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            sqlx::query(
                "insert into seasons (season_id, series_id, season_number, title, created_at_ms, updated_at_ms) values (?1, ?2, 1, 'Season 1', ?3, ?3)",
            )
            .bind(season_text.clone())
            .bind(series_a_text)
            .bind(now_ms)
            .execute(&pool)
            .await?;

            match sqlx::query(
                "insert into episodes (episode_id, series_id, season_id, title, episode_number, summary, runtime_ms, metadata_complete, created_at_ms, updated_at_ms) values (?1, ?2, ?3, 'Episode 1', 1, null, null, 1, ?4, ?4)",
            )
            .bind(episode_text)
            .bind(series_b_text)
            .bind(season_text)
            .bind(now_ms)
            .execute(&pool)
            .await
            {
                Ok(_) => anyhow::bail!("episode insert should be rejected"),
                Err(error) => Ok(error.to_string()),
            }
        })
    } else if let Some(postgres) = app.datastore().postgres_services() {
        let pool = postgres.pool().clone();
        run_datastore_future(async move {
            sqlx::query(
                "insert into series (series_id, library_root_id, title, summary, metadata_complete, created_at_ms, updated_at_ms) values ($1, $2, 'Series A', null, true, $3, $3)",
            )
            .bind(series_a_text.clone())
            .bind(root_id_text.clone())
            .bind(now_ms)
            .execute(&pool)
            .await?;
            sqlx::query(
                "insert into series (series_id, library_root_id, title, summary, metadata_complete, created_at_ms, updated_at_ms) values ($1, $2, 'Series B', null, true, $3, $3)",
            )
            .bind(series_b_text.clone())
            .bind(root_id_text)
            .bind(now_ms)
            .execute(&pool)
            .await?;
            sqlx::query(
                "insert into seasons (season_id, series_id, season_number, title, created_at_ms, updated_at_ms) values ($1, $2, 1, 'Season 1', $3, $3)",
            )
            .bind(season_text.clone())
            .bind(series_a_text)
            .bind(now_ms)
            .execute(&pool)
            .await?;

            match sqlx::query(
                "insert into episodes (episode_id, series_id, season_id, title, episode_number, summary, runtime_ms, metadata_complete, created_at_ms, updated_at_ms) values ($1, $2, $3, 'Episode 1', 1, null, null, true, $4, $4)",
            )
            .bind(episode_text)
            .bind(series_b_text)
            .bind(season_text)
            .bind(now_ms)
            .execute(&pool)
            .await
            {
                Ok(_) => anyhow::bail!("episode insert should be rejected"),
                Err(error) => Ok(error.to_string()),
            }
        })
    } else {
        Err(anyhow::anyhow!("app datastore is not configured"))
    }
}

fn insert_media_source_with_missing_movie_owner(app: &App, root_id: LibraryId) -> Result<String> {
    let media_source_id = volt_model::identity::ids::MediaSourceId::new();
    let missing_movie_id = volt_model::identity::ids::MovieId::new();
    let media_source_id_text = media_source_id.to_string();
    let root_id_text = root_id.to_string();
    let missing_movie_id_text = missing_movie_id.to_string();
    let now_ms = 1_i64;

    if let Some(sqlite) = app.datastore().sqlite_services() {
        let pool = sqlite.pool().clone();
        run_datastore_future(async move {
            match sqlx::query(
                "insert into media_sources (
                    media_source_id, library_root_id, owner_kind, owner_id, absolute_path, relative_path,
                    display_name, file_size_bytes, modified_at_ms, source_signature_scheme,
                    source_signature_value, file_signature, availability_status,
                    probe_status, probe_error, technical_details_json, duration_ms, container,
                    video_codec, video_profile, video_level, video_bit_depth, video_chroma_subsampling,
                    width, height, frame_rate, bitrate_bps, audio_tracks_json, subtitle_tracks_json,
                    created_at_ms, updated_at_ms, last_seen_at_ms, unavailable_at_ms
                ) values (
                    ?1, ?2, 'movie', ?3, '/tmp/missing.mp4', 'missing.mp4', 'Missing', 12, ?4, 'test', 'sig', 'sig',
                    'available', 'pending', null, null, null, null, null, null, null, null, null,
                    null, null, null, null, '[]', '[]', ?4, ?4, ?4, null
                )",
            )
            .bind(media_source_id_text)
            .bind(root_id_text)
            .bind(missing_movie_id_text)
            .bind(now_ms)
            .execute(&pool)
            .await
            {
                Ok(_) => anyhow::bail!("media source insert should be rejected"),
                Err(error) => Ok(error.to_string()),
            }
        })
    } else if let Some(postgres) = app.datastore().postgres_services() {
        let pool = postgres.pool().clone();
        run_datastore_future(async move {
            match sqlx::query(
                "insert into media_sources (
                    media_source_id, library_root_id, owner_kind, owner_id, absolute_path, relative_path,
                    display_name, file_size_bytes, modified_at_ms, source_signature_scheme,
                    source_signature_value, file_signature, availability_status,
                    probe_status, probe_error, technical_details_json, duration_ms, container,
                    video_codec, video_profile, video_level, video_bit_depth, video_chroma_subsampling,
                    width, height, frame_rate, bitrate_bps, audio_tracks_json, subtitle_tracks_json,
                    created_at_ms, updated_at_ms, last_seen_at_ms, unavailable_at_ms
                ) values (
                    $1, $2, 'movie', $3, '/tmp/missing.mp4', 'missing.mp4', 'Missing', 12, $4, 'test', 'sig', 'sig',
                    'available', 'pending', null, null, null, null, null, null, null, null, null,
                    null, null, null, null, '[]', '[]', $4, $4, $4, null
                )",
            )
            .bind(media_source_id_text)
            .bind(root_id_text)
            .bind(missing_movie_id_text)
            .bind(now_ms)
            .execute(&pool)
            .await
            {
                Ok(_) => anyhow::bail!("media source insert should be rejected"),
                Err(error) => Ok(error.to_string()),
            }
        })
    } else {
        Err(anyhow::anyhow!("app datastore is not configured"))
    }
}

fn smg_movie_metadata(title: &str, release_year: Option<u16>) -> ResolvedMovieMetadata {
    ResolvedMovieMetadata {
        title: title.to_string(),
        sort_title: Some(format!("{title}, The")),
        summary: Some("Enriched summary".to_string()),
        release_year,
        poster_url: Some("https://images.example.test/arrival.jpg".to_string()),
        runtime_ms: Some(6_900_000),
        status: Some("released".to_string()),
        studio: Some("Paramount".to_string()),
        genres: Vec::new(),
        language: Some("eng".to_string()),
        external_refs: vec![ResolvedExternalRef {
            namespace: "tvdb".to_string(),
            value: "123".to_string(),
        }],
        enrichment_state: MetadataEnrichmentState::SmgEnriched,
        provider: Some("smg".to_string()),
        enriched_at_ms: 1_700_000_000_000,
    }
}

#[test]
fn scan_root_discovers_video_files_and_creates_ingest_candidates() -> Result<()> {
    run_datastore_case(scan_root_discovers_video_files_and_creates_ingest_candidates_case)
}

fn scan_root_discovers_video_files_and_creates_ingest_candidates_case(
    config: AppConfig,
    base: &Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    let actor = app.system_actor();
    let root_path = create_library_root_path(base, "movies")?;
    create_media_file(
        Path::new(&root_path),
        "The Movie (2024).mp4",
        b"video payload",
    )?;
    create_media_file(Path::new(&root_path), "readme.txt", b"ignore me")?;

    let root = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Movies".to_string(),
            path: root_path,
            collection_type: None,
        },
    )?;
    let report = app.scan_library_root(&actor, root.id)?;
    let candidates = app.library_ingest_candidates(&actor, Some(root.id))?;

    assert_eq!(report.discovered_sources, 1);
    assert_eq!(report.pending_probe_sources, 1);
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].ingest_status, IngestStatus::Discovered);
    assert_eq!(candidates[0].metadata_status, MetadataStatus::Pending);
    assert_eq!(
        candidates[0].media_source.probe_status,
        MediaSourceProbeStatus::Pending
    );
    assert!(
        candidates[0]
            .media_source
            .path
            .ends_with("The Movie (2024).mp4")
    );
    Ok(())
}

#[test]
fn rescan_preserves_source_identity_when_a_file_moves_inside_the_same_root() -> Result<()> {
    run_datastore_case(rescan_preserves_source_identity_when_a_file_moves_inside_the_same_root_case)
}

fn rescan_preserves_source_identity_when_a_file_moves_inside_the_same_root_case(
    config: AppConfig,
    base: &Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    let actor = app.system_actor();
    let root_path = create_library_root_path(base, "tv")?;
    create_media_file(
        Path::new(&root_path),
        "Season 01/Episode 01.mkv",
        b"episode payload",
    )?;

    let root = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "TV".to_string(),
            path: root_path.clone(),
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, root.id)?;
    let before = app
        .library_ingest_candidates(&actor, Some(root.id))?
        .into_iter()
        .next()
        .expect("candidate before move");

    let old_path = Path::new(&root_path)
        .join("Season 01")
        .join("Episode 01.mkv");
    let new_path = Path::new(&root_path)
        .join("Season 01")
        .join("Episode 01 - moved.mkv");
    std::fs::rename(old_path, new_path)?;

    let report = app.scan_library_root(&actor, root.id)?;
    let after = app
        .library_ingest_candidates(&actor, Some(root.id))?
        .into_iter()
        .next()
        .expect("candidate after move");

    assert_eq!(report.moved_sources, 1);
    assert_eq!(after.id, before.id);
    assert_eq!(after.media_source.id, before.media_source.id);
    assert!(after.media_source.path.ends_with("Episode 01 - moved.mkv"));
    Ok(())
}

#[test]
fn reconcile_uses_deep_fingerprint_fallback_for_ambiguous_moves() -> Result<()> {
    run_datastore_case(reconcile_uses_deep_fingerprint_fallback_for_ambiguous_moves_case)
}

fn reconcile_uses_deep_fingerprint_fallback_for_ambiguous_moves_case(
    config: AppConfig,
    base: &Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    let actor = app.system_actor();
    let root_path = create_library_root_path(base, "tv")?;
    let root_path_ref = Path::new(&root_path);
    create_media_file(
        root_path_ref,
        "Season 01/Episode 01.mkv",
        b"episode one payload",
    )?;
    create_media_file(
        root_path_ref,
        "Season 01/Episode 02.mkv",
        b"episode two payload",
    )?;

    let root = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "TV".to_string(),
            path: root_path.clone(),
            collection_type: None,
        },
    )?;
    let moved_source_id = seed_existing_source(
        &app,
        root.id,
        &root_path_ref.join("Season 01").join("Episode 01.mkv"),
        "Season 01/Episode 01.mkv",
        "unix_size_mtime_nsec_v1",
        "collision",
        1,
    )?;
    let unchanged_source_id = seed_existing_source(
        &app,
        root.id,
        &root_path_ref.join("Season 01").join("Episode 02.mkv"),
        "Season 01/Episode 02.mkv",
        "unix_size_mtime_nsec_v1",
        "collision",
        1,
    )?;

    let old_path = root_path_ref.join("Season 01").join("Episode 01.mkv");
    let new_path = root_path_ref
        .join("Season 01")
        .join("Episode 01 - moved.mkv");
    std::fs::rename(&old_path, &new_path)?;

    let repository = store_library_repository(&app)?;
    let root_record = repository
        .get_root(root.id)?
        .expect("library root should exist");
    let scanned_files = vec![
        scanned_file(&new_path, root_path_ref, "collision")?,
        scanned_file(
            &root_path_ref.join("Season 01").join("Episode 02.mkv"),
            root_path_ref,
            "collision",
        )?,
    ];
    let report = repository.reconcile_root_scan(&root_record, &scanned_files, true)?;
    let candidates = repository.list_ingest_candidates(Some(root.id))?;
    let moved = candidates
        .iter()
        .find(|candidate| candidate.source.id == moved_source_id)
        .expect("moved source should still exist");
    let unchanged = candidates
        .iter()
        .find(|candidate| candidate.source.id == unchanged_source_id)
        .expect("unchanged source should still exist");

    assert_eq!(report.moved_sources, 1);
    assert_eq!(report.unchanged_sources, 1);
    assert_eq!(report.discovered_sources, 0);
    assert_eq!(report.unavailable_sources, 0);
    assert_eq!(report.ambiguous_move_fallbacks_attempted, 1);
    assert_eq!(report.ambiguous_move_fallbacks_resolved, 1);
    assert!(moved.source.path.ends_with("Episode 01 - moved.mkv"));
    assert_eq!(
        moved.source.availability,
        MediaSourceAvailability::Available
    );
    assert_eq!(
        unchanged.source.availability,
        MediaSourceAvailability::Available
    );
    Ok(())
}

#[test]
fn reconcile_marks_ambiguous_moves_as_new_when_fallback_cannot_resolve() -> Result<()> {
    run_datastore_case(reconcile_marks_ambiguous_moves_as_new_when_fallback_cannot_resolve_case)
}

fn reconcile_marks_ambiguous_moves_as_new_when_fallback_cannot_resolve_case(
    config: AppConfig,
    base: &Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    let actor = app.system_actor();
    let root_path = create_library_root_path(base, "tv")?;
    let root_path_ref = Path::new(&root_path);
    create_media_file(root_path_ref, "Season 01/Episode 01.mkv", b"episode one")?;
    create_media_file(root_path_ref, "Season 01/Episode 02.mkv", b"episode two")?;

    let root = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "TV".to_string(),
            path: root_path.clone(),
            collection_type: None,
        },
    )?;
    let missing_source_id = seed_existing_source(
        &app,
        root.id,
        &root_path_ref.join("Season 01").join("Episode 01.mkv"),
        "Season 01/Episode 01.mkv",
        "unix_size_mtime_nsec_v1",
        "collision",
        1,
    )?;
    let unchanged_source_id = seed_existing_source(
        &app,
        root.id,
        &root_path_ref.join("Season 01").join("Episode 02.mkv"),
        "Season 01/Episode 02.mkv",
        "unix_size_mtime_nsec_v1",
        "collision",
        1,
    )?;

    std::fs::remove_file(root_path_ref.join("Season 01").join("Episode 01.mkv"))?;
    create_media_file(
        root_path_ref,
        "Season 01/Replacement.mkv",
        b"brand new content",
    )?;

    let repository = store_library_repository(&app)?;
    let root_record = repository
        .get_root(root.id)?
        .expect("library root should exist");
    let scanned_files = vec![
        scanned_file(
            &root_path_ref.join("Season 01").join("Replacement.mkv"),
            root_path_ref,
            "collision",
        )?,
        scanned_file(
            &root_path_ref.join("Season 01").join("Episode 02.mkv"),
            root_path_ref,
            "collision",
        )?,
    ];
    let report = repository.reconcile_root_scan(&root_record, &scanned_files, true)?;
    let candidates = repository.list_ingest_candidates(Some(root.id))?;
    let missing = candidates
        .iter()
        .find(|candidate| candidate.source.id == missing_source_id)
        .expect("missing source should still exist");
    let unchanged = candidates
        .iter()
        .find(|candidate| candidate.source.id == unchanged_source_id)
        .expect("unchanged source should still exist");
    let replacement = candidates
        .iter()
        .find(|candidate| candidate.source.path.ends_with("Replacement.mkv"))
        .expect("replacement source should be inserted");

    assert_eq!(report.discovered_sources, 1);
    assert_eq!(report.moved_sources, 0);
    assert_eq!(report.unchanged_sources, 1);
    assert_eq!(report.unavailable_sources, 1);
    assert_eq!(report.ambiguous_move_fallbacks_attempted, 1);
    assert_eq!(report.ambiguous_move_fallbacks_resolved, 0);
    assert_eq!(
        missing.source.availability,
        MediaSourceAvailability::Unavailable
    );
    assert_eq!(
        replacement.source.availability,
        MediaSourceAvailability::Available
    );
    assert_eq!(
        unchanged.source.availability,
        MediaSourceAvailability::Available
    );
    Ok(())
}

#[test]
fn rescan_marks_missing_sources_unavailable() -> Result<()> {
    run_datastore_case(rescan_marks_missing_sources_unavailable_case)
}

fn rescan_marks_missing_sources_unavailable_case(
    config: AppConfig,
    base: &Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    let actor = app.system_actor();
    let root_path = create_library_root_path(base, "movies")?;
    let movie_path = Path::new(&root_path).join("Gone.mp4");
    create_media_file(Path::new(&root_path), "Gone.mp4", b"gone soon")?;

    let root = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Movies".to_string(),
            path: root_path,
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, root.id)?;
    std::fs::remove_file(movie_path)?;

    let report = app.scan_library_root(&actor, root.id)?;
    let candidate = app
        .library_ingest_candidates(&actor, Some(root.id))?
        .into_iter()
        .next()
        .expect("candidate after delete");

    assert_eq!(report.unavailable_sources, 1);
    assert_eq!(candidate.ingest_status, IngestStatus::Unavailable);
    assert_eq!(
        candidate.media_source.availability,
        MediaSourceAvailability::Unavailable
    );
    Ok(())
}

#[test]
fn probe_pending_sources_persists_technical_details_from_the_prober() -> Result<()> {
    run_datastore_case(probe_pending_sources_persists_technical_details_from_the_prober_case)
}

fn probe_pending_sources_persists_technical_details_from_the_prober_case(
    config: AppConfig,
    base: &Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    let repository = store_library_repository(&app)?;
    let service = LibraryService::new(repository, LocalFilesystemScanner, StubProber);
    let root_path = create_library_root_path(base, "movies")?;
    create_media_file(Path::new(&root_path), "Probed.mp4", b"probe me")?;

    let root = service
        .add_root(
            &ActionContext::system(),
            AuditActorRef::system(false),
            AddLibraryRoot {
                name: "Movies".to_string(),
                path: root_path,
                collection_type: None,
            },
        )?
        .value;
    service.scan_root(root.id)?;

    let report = service.probe_pending_sources(10)?;
    let candidate = service
        .ingest_candidates(Some(root.id))?
        .into_iter()
        .next()
        .expect("candidate after probe");

    assert_eq!(report.attempted_sources, 1);
    assert_eq!(report.succeeded_sources, 1);
    assert_eq!(
        candidate.media_source.probe_status,
        MediaSourceProbeStatus::Ready
    );
    let details = candidate
        .media_source
        .technical_details
        .expect("technical details should be stored");
    assert_eq!(details.container.as_deref(), Some("mp4"));
    assert_eq!(details.video_codec.as_deref(), Some("h264"));
    assert_eq!(details.audio_tracks.len(), 1);
    assert_eq!(details.subtitle_tracks.len(), 1);
    Ok(())
}

#[test]
fn files_should_wait_for_ffmpeg_instead_of_being_marked_unreadable() -> Result<()> {
    run_datastore_case(files_should_wait_for_ffmpeg_instead_of_being_marked_unreadable_case)
}

fn files_should_wait_for_ffmpeg_instead_of_being_marked_unreadable_case(
    config: AppConfig,
    base: &Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    let repository = store_library_repository(&app)?;
    let without_ffmpeg = LibraryService::new(
        repository.clone(),
        LocalFilesystemScanner,
        FfprobeMediaSourceProber::new(Some(base.join("not-installed"))),
    );
    let root_path = create_library_root_path(base, "movies")?;
    create_media_file(Path::new(&root_path), "Waiting.mp4", b"read me later")?;
    let root = without_ffmpeg
        .add_root(
            &ActionContext::system(),
            AuditActorRef::system(false),
            AddLibraryRoot {
                name: "Movies".to_string(),
                path: root_path,
                collection_type: None,
            },
        )?
        .value;
    without_ffmpeg.scan_root(root.id)?;

    let report = without_ffmpeg.probe_pending_sources(10)?;
    assert!(report.tool_missing);
    assert_eq!((report.attempted_sources, report.failed_sources), (0, 0));
    assert!(without_ffmpeg.has_pending_probe_sources()?);

    let installed = LibraryService::new(repository, LocalFilesystemScanner, StubProber);
    let report = installed.probe_pending_sources(10)?;
    assert!(!report.tool_missing);
    assert_eq!(report.succeeded_sources, 1);
    assert!(!installed.has_pending_probe_sources()?);
    Ok(())
}

#[test]
fn scan_and_probe_with_action_should_record_library_audit_entries() -> Result<()> {
    run_datastore_case(scan_and_probe_with_action_should_record_library_audit_entries_case)
}

fn scan_and_probe_with_action_should_record_library_audit_entries_case(
    config: AppConfig,
    base: &Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    let actor = app.system_actor();
    let action_context = app.cli_action_context();
    let root_path = create_library_root_path(base, "movies")?;
    let root = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Movies".to_string(),
            path: root_path,
            collection_type: None,
        },
    )?;

    let _ = app.scan_library_root_with_action(&action_context, &actor, root.id)?;
    let _ = app.probe_pending_library_sources_with_action(&action_context, &actor, 10)?;

    let (entries, _) = app.audit_log(&actor, AuditLogFilter::default(), AuditLogPage::default())?;
    let actions: Vec<_> = entries.into_iter().map(|entry| entry.action).collect();

    assert!(actions.iter().any(|action| action == "scan_library_root"));
    assert!(
        actions
            .iter()
            .any(|action| action == "probe_pending_library_sources")
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn scan_root_job_emits_walk_summary_and_supports_cancellation() -> Result<()> {
    run_async_datastore_case(scan_root_job_emits_walk_summary_and_supports_cancellation_case).await
}

async fn scan_root_job_emits_walk_summary_and_supports_cancellation_case(
    config: AppConfig,
    base: std::path::PathBuf,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    let actor = app.system_actor();
    let action_context = app.system_action_context();
    let root_path = create_library_root_path(&base, "movies")?;
    create_media_file(
        Path::new(&root_path),
        "Arrival (2016).mp4",
        b"arrival payload",
    )?;

    let root = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Movies".to_string(),
            path: root_path,
            collection_type: None,
        },
    )?;
    let job_id = scan_root_job_id(root.id);
    let job = app
        .job(&actor, &job_id)?
        .expect("scan root job should be registered");
    assert!(job.supports_cancellation);

    let started = app.run_job_now_with_action(&action_context, &actor, &job_id)?;
    let (_shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    app.jobs_service().dispatcher_tick(shutdown_rx)?;

    let mut final_run = None;
    for _ in 0..40 {
        if let Some(run) = app.job_run(&actor, &started.run.id)? {
            if matches!(
                run.state,
                JobRunState::Succeeded | JobRunState::Failed | JobRunState::Cancelled
            ) {
                final_run = Some(run);
                break;
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    let run = final_run.expect("scan root run should reach a terminal state");
    let root_id = root.id.to_string();
    assert_eq!(run.state, JobRunState::Succeeded);
    assert_eq!(run.progress_percent, Some(100.0));
    let summary = run
        .result_summary_json
        .as_ref()
        .expect("completed run should record a summary");
    assert_eq!(summary["phase"].as_str(), Some("finalizing"));
    assert_eq!(summary["rootId"].as_str(), Some(root_id.as_str()));
    assert_eq!(summary["discoveredSources"].as_u64(), Some(1));
    assert_eq!(summary["pendingProbeSources"].as_u64(), Some(1));
    assert_eq!(summary["ambiguousMoveFallbacksAttempted"].as_u64(), Some(0));
    assert_eq!(summary["ambiguousMoveFallbacksResolved"].as_u64(), Some(0));
    assert_eq!(summary["walk"]["candidates_accepted"].as_u64(), Some(1));
    assert!(
        summary["walk"]["files_examined"]
            .as_u64()
            .unwrap_or_default()
            >= 1
    );
    assert_eq!(run.progress_detail_json, run.result_summary_json);
    Ok(())
}

#[test]
fn schema_should_reject_episode_rows_with_mismatched_series_and_season() -> Result<()> {
    run_datastore_case(schema_should_reject_episode_rows_with_mismatched_series_and_season_case)
}

fn schema_should_reject_episode_rows_with_mismatched_series_and_season_case(
    config: AppConfig,
    base: &Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    let actor = app.system_actor();
    let root_path = create_library_root_path(base, "tv")?;
    let root = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "TV".to_string(),
            path: root_path,
            collection_type: None,
        },
    )?;
    let error = insert_episode_with_mismatched_season(&app, root.id)?;

    assert!(
        error.contains("episode season_id must belong to series_id"),
        "unexpected error: {error}"
    );
    Ok(())
}

#[test]
fn schema_should_reject_media_sources_with_missing_polymorphic_owner() -> Result<()> {
    run_datastore_case(schema_should_reject_media_sources_with_missing_polymorphic_owner_case)
}

fn schema_should_reject_media_sources_with_missing_polymorphic_owner_case(
    config: AppConfig,
    base: &Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    let actor = app.system_actor();
    let root_path = create_library_root_path(base, "movies")?;
    let root = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Movies".to_string(),
            path: root_path,
            collection_type: None,
        },
    )?;
    let error = insert_media_source_with_missing_movie_owner(&app, root.id)?;

    assert!(
        error.contains("media source owner movie does not exist"),
        "unexpected error: {error}"
    );
    Ok(())
}

#[test]
fn resolve_pending_metadata_should_promote_movies_into_browse_surfaces() -> Result<()> {
    run_datastore_case(resolve_pending_metadata_should_promote_movies_into_browse_surfaces_case)
}

fn resolve_pending_metadata_should_promote_movies_into_browse_surfaces_case(
    config: AppConfig,
    base: &Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    let actor = app.system_actor();
    let root_path = create_library_root_path(base, "movies")?;
    create_media_file(
        Path::new(&root_path),
        "Arrival (2016).mp4",
        b"arrival payload",
    )?;

    let root = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Movies".to_string(),
            path: root_path,
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, root.id)?;

    let candidate = app
        .library_ingest_candidates(&actor, Some(root.id))?
        .into_iter()
        .next()
        .expect("candidate after scan");
    let repository = store_library_repository(&app)?;
    repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;

    let report = app.resolve_pending_library_metadata(&actor, 10)?;
    let movies = app.movies(
        &actor,
        volt_server_core::library::model::LibraryBrowsePage::default(),
    )?;
    let movie = app
        .movie(&actor, movies.nodes[0].id)?
        .expect("movie detail after metadata resolution");

    assert_eq!(report.resolved_movies, 1);
    assert_eq!(report.resolved_episodes, 0);
    assert_eq!(movies.total_count, 1);
    assert_eq!(movies.nodes[0].title, "Arrival");
    assert_eq!(movie.release_year, Some(2016));
    assert_eq!(movie.media_sources.len(), 1);
    assert_eq!(
        movie.media_sources[0].probe_status,
        MediaSourceProbeStatus::Ready
    );
    Ok(())
}

#[test]
fn local_fallback_should_not_overwrite_existing_smg_enrichment() -> Result<()> {
    run_datastore_case(local_fallback_should_not_overwrite_existing_smg_enrichment_case)
}

fn local_fallback_should_not_overwrite_existing_smg_enrichment_case(
    config: AppConfig,
    base: &Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    let actor = app.system_actor();
    let root_path = create_library_root_path(base, "movies")?;
    create_media_file(
        Path::new(&root_path),
        "Arrival (2016).mp4",
        b"arrival payload",
    )?;

    let root = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Movies".to_string(),
            path: root_path,
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, root.id)?;

    let candidate = app
        .library_ingest_candidates(&actor, Some(root.id))?
        .into_iter()
        .next()
        .expect("candidate after scan");
    let repository = store_library_repository(&app)?;
    repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;

    repository.resolve_movie_candidate(candidate.id, &smg_movie_metadata("Arrival", Some(2016)))?;
    let downgraded = ResolvedMovieMetadata {
        title: "Arrival".to_string(),
        sort_title: None,
        summary: None,
        release_year: Some(2016),
        poster_url: None,
        runtime_ms: None,
        status: None,
        studio: None,
        genres: Vec::new(),
        language: None,
        external_refs: Vec::new(),
        enrichment_state: MetadataEnrichmentState::LocalFallback,
        provider: None,
        enriched_at_ms: 0,
    };
    let movie = repository.resolve_movie_candidate(candidate.id, &downgraded)?;
    let detail = app.movie(&actor, movie.id)?.expect("movie detail");

    assert_eq!(
        movie.metadata_enrichment_state,
        Some(MetadataEnrichmentState::SmgEnriched)
    );
    assert_eq!(detail.sort_title.as_deref(), Some("Arrival, The"));
    assert_eq!(
        detail.poster_url.as_deref(),
        Some("https://images.example.test/arrival.jpg")
    );
    assert_eq!(detail.metadata_provider.as_deref(), Some("smg"));
    assert_eq!(detail.external_refs.len(), 1);
    assert_eq!(detail.external_refs[0].namespace, "tvdb");
    assert_eq!(detail.external_refs[0].value, "123");
    Ok(())
}

#[test]
fn resolve_pending_metadata_should_promote_episodes_into_series_detail_surface() -> Result<()> {
    run_datastore_case(
        resolve_pending_metadata_should_promote_episodes_into_series_detail_surface_case,
    )
}

fn resolve_pending_metadata_should_promote_episodes_into_series_detail_surface_case(
    config: AppConfig,
    base: &Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    let actor = app.system_actor();
    let root_path = create_library_root_path(base, "tv")?;
    create_media_file(
        Path::new(&root_path),
        "Station Eleven/Season 01/S01E02 - Hawk from a Handsaw.mkv",
        b"episode payload",
    )?;

    let root = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "TV".to_string(),
            path: root_path,
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, root.id)?;

    let candidate = app
        .library_ingest_candidates(&actor, Some(root.id))?
        .into_iter()
        .next()
        .expect("candidate after scan");
    let repository = store_library_repository(&app)?;
    repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;

    let report = app.resolve_pending_library_metadata(&actor, 10)?;
    let series = app.series_list(
        &actor,
        volt_server_core::library::model::LibraryBrowsePage::default(),
    )?;
    let detail = app
        .series_detail(&actor, series.nodes[0].id)?
        .expect("series detail after metadata resolution");

    assert_eq!(report.resolved_movies, 0);
    assert_eq!(report.resolved_episodes, 1);
    assert_eq!(series.total_count, 1);
    assert_eq!(series.nodes[0].title, "Station Eleven");
    assert_eq!(detail.seasons.len(), 1);
    assert_eq!(detail.seasons[0].episodes.len(), 1);
    assert_eq!(detail.seasons[0].episodes[0].title, "Hawk from a Handsaw");
    assert_eq!(detail.seasons[0].episodes[0].episode_number, 2);
    let episode = &detail.seasons[0].episodes[0];
    let batch = repository.list_media_sources_for_series(detail.id)?;
    let individual = repository.list_media_sources_for_episode(episode.id)?;
    assert_eq!(batch.len(), individual.len());
    assert_eq!(batch[0].id, individual[0].id);
    assert_eq!(episode.media_sources.len(), 1);
    assert_eq!(episode.media_sources[0].technical_details, Some(stub_technical_details()));
    let batch_refs = repository.list_episode_external_refs_for_series(detail.id)?;
    let individual_refs = repository.list_external_refs_for_owner(volt_model::library::LibraryItemKind::Episode, &episode.id.to_string())?;
    assert_eq!(batch_refs, individual_refs);

    Ok(())
}

#[test]
fn watched_state_should_agree_between_a_show_and_its_episodes() -> Result<()> {
    run_datastore_case(watched_state_should_agree_between_a_show_and_its_episodes_case)
}

fn watched_state_should_agree_between_a_show_and_its_episodes_case(
    config: AppConfig,
    base: &Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    let system = app.system_actor();
    let root_path = create_library_root_path(base, "tv")?;
    for name in ["S01E01 - One", "S01E02 - Two"] {
        create_media_file(
            Path::new(&root_path),
            &format!("Station Eleven/Season 01/{name}.mkv"),
            name.as_bytes(),
        )?;
    }
    let root = app.add_library_root(
        &system,
        AddLibraryRoot {
            name: "TV".to_string(),
            path: root_path,
            collection_type: None,
        },
    )?;
    app.scan_library_root(&system, root.id)?;
    let repository = store_library_repository(&app)?;
    for candidate in app.library_ingest_candidates(&system, Some(root.id))? {
        repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;
    }
    app.resolve_pending_library_metadata(&system, 10)?;

    let owner = app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let mut actor = system.clone();
    actor.user = Some(owner);
    let library = app.player_libraries(&actor)?.remove(0);
    let title = app
        .player_library(&actor, &library.slug, Default::default())?
        .expect("library")
        .items
        .remove(0);
    let action = app.system_action_context();
    let state = || -> Result<(bool, Vec<String>, Vec<bool>)> {
        let detail = app
            .player_title(&actor, &library.slug, &title.title_slug)?
            .expect("title");
        let season = app
            .player_season(&actor, &library.slug, &title.title_slug, &detail.seasons[0].season_slug)?
            .expect("season");
        Ok((
            detail.user_data.is_some_and(|data| data.played),
            season.episodes.iter().map(|episode| format!("episode:{}", episode.episode_id)).collect(),
            season
                .episodes
                .iter()
                .map(|episode| episode.user_data.as_ref().is_some_and(|data| data.played))
                .collect(),
        ))
    };
    let (played, episodes, watched) = state()?;
    assert_eq!((played, watched), (false, vec![false, false]));

    // A show passes its state on to every episode, both ways.
    app.set_user_item_played(&actor, &title.title_ref, true, None)?;
    assert_eq!(state()?.2, vec![true, true]);
    app.set_user_item_played(&actor, &title.title_ref, false, None)?;
    assert_eq!(state()?.2, vec![false, false]);

    // A show counts as watched only once all of its episodes are.
    app.set_user_item_played(&actor, &episodes[0], true, None)?;
    assert!(!state()?.0);
    app.set_user_items_played_with_action(&action, &actor, &episodes, true)?;
    assert!(state()?.0);

    // A group is all or nothing, and never holds a whole show.
    let mixed = [episodes[0].clone(), title.title_ref.clone()];
    assert!(app.set_user_items_played_with_action(&action, &actor, &mixed, false).is_err());
    assert!(app.set_user_items_played_with_action(&action, &actor, &[], false).is_err());
    assert_eq!(state()?.2, vec![true, true]);

    for rating in [-1.0, 10.5, f64::NAN] {
        assert!(app.set_user_item_rating(&actor, &title.title_ref, Some(rating)).is_err());
    }
    app.set_user_item_rating(&actor, &title.title_ref, Some(8.0))?;
    assert_eq!(app.user_item_data(&actor, &title.title_ref)?.personal_rating, Some(8.0));
    Ok(())
}

#[test]
fn incomplete_movie_and_series_are_hidden_from_detail_surfaces() -> Result<()> {
    run_datastore_case(incomplete_movie_and_series_are_hidden_from_detail_surfaces_case)
}

fn incomplete_movie_and_series_are_hidden_from_detail_surfaces_case(
    config: AppConfig,
    base: &Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let database_path = base.join("volt.sqlite3");
    let app = app_for_config(config, expected_engine)?;
    let actor = app.system_actor();
    let (movie_id, series_id) = seed_incomplete_movie_and_series(&app, &database_path, "hidden")?;

    assert!(app.movie(&actor, movie_id)?.is_none());
    assert!(app.series_detail(&actor, series_id)?.is_none());
    Ok(())
}

#[test]
fn resolve_pending_metadata_with_action_should_record_library_audit_entries() -> Result<()> {
    run_datastore_case(
        resolve_pending_metadata_with_action_should_record_library_audit_entries_case,
    )
}

fn resolve_pending_metadata_with_action_should_record_library_audit_entries_case(
    config: AppConfig,
    base: &Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    let actor = app.system_actor();
    let action_context = app.cli_action_context();
    let root_path = create_library_root_path(base, "movies")?;
    create_media_file(Path::new(&root_path), "Heat (1995).mp4", b"heat payload")?;

    let root = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Movies".to_string(),
            path: root_path,
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, root.id)?;

    let candidate = app
        .library_ingest_candidates(&actor, Some(root.id))?
        .into_iter()
        .next()
        .expect("candidate after scan");
    let repository = store_library_repository(&app)?;
    repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;

    let report = app.resolve_pending_library_metadata_with_action(&action_context, &actor, 10)?;
    let (entries, _) = app.audit_log(&actor, AuditLogFilter::default(), AuditLogPage::default())?;
    let actions: Vec<_> = entries.into_iter().map(|entry| entry.action).collect();

    assert_eq!(report.resolved_movies, 1);
    assert!(
        actions
            .iter()
            .any(|action| action == "resolve_pending_library_metadata")
    );
    Ok(())
}

#[derive(Debug, Clone)]
struct StubProber;

impl MediaSourceProber for StubProber {
    fn probe(&self, _path: &str) -> Result<MediaSourceTechnicalDetails> {
        Ok(stub_technical_details())
    }
}

fn stub_technical_details() -> MediaSourceTechnicalDetails {
    MediaSourceTechnicalDetails {
        duration_ms: Some(90_000),
        container: Some("mp4".to_string()),
        video_codec: Some("h264".to_string()),
        video_profile: Some("High".to_string()),
        video_level: Some("4.1".to_string()),
        video_bit_depth: Some(8),
        video_ref_frames: Some(4),
        video_is_interlaced: Some(false),
        video_rotation_degrees: None,
        video_sample_aspect_ratio: Some("1:1".to_string()),
        video_display_aspect_ratio: Some("16:9".to_string()),
        video_is_anamorphic: Some(false),
        video_chroma_subsampling: Some("4:2:0".to_string()),
        video_color_range: None,
        video_color_range_type: None,
        video_color_space: None,
        video_color_transfer: None,
        video_color_primaries: None,
        video_dovi_profile: None,
        video_dovi_level: None,
        video_dovi_bl_signal_compatibility_id: None,
        width: Some(1920),
        height: Some(1080),
        frame_rate: Some(23.976),
        bitrate_bps: Some(2_500_000),
        audio_tracks: vec![MediaAudioTrack {
            stream_index: 1,
            codec: Some("aac".to_string()),
            profile: None,
            language: Some("eng".to_string()),
            channels: Some(2),
            bitrate_bps: Some(192_000),
            sample_rate_hz: Some(48_000),
            bit_depth: Some(16),
            channel_layout: Some("stereo".to_string()),
            is_default: true,
            title: Some("Stereo".to_string()),
        }],
        subtitle_tracks: vec![MediaSubtitleTrack {
            stream_index: 2,
            codec: Some("subrip".to_string()),
            language: Some("eng".to_string()),
            is_default: true,
            is_forced: false,
            is_sdh: false,
            title: Some("English".to_string()),
            delivery_kind: SubtitleDeliveryKind::EmbeddedText,
        }],
        attachment_tracks: Vec::new(),
        chapters: vec![],
    }
}

#[test]
fn periodic_hydration_preserves_movie_identity_when_provider_title_changes() -> Result<()> {
    run_datastore_case(|config, base, engine| {
        let app = app_for_config(config, engine)?;
        let actor = app.system_actor();
        let path = create_library_root_path(base, "refresh-movies")?;
        create_media_file(Path::new(&path), "Original (2026).mp4", b"fixture")?;
        let root = app.add_library_root(
            &actor,
            AddLibraryRoot {
                name: "Refresh".into(),
                path,
                collection_type: Some("movies".into()),
            },
        )?;
        app.scan_library_root(&actor, root.id)?;
        let candidate = app
            .library_ingest_candidates(&actor, Some(root.id))?
            .remove(0);
        let repository = store_library_repository(&app)?;
        repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;
        let original = repository
            .resolve_movie_candidate(candidate.id, &smg_movie_metadata("Original", Some(2026)))?;
        assert_eq!(repository.queue_metadata_hydration("", 0)?, 1);
        assert_eq!(repository.list_pending_metadata_candidates(10)?.len(), 1);
        let updated = repository.resolve_movie_candidate(
            candidate.id,
            &smg_movie_metadata("Corrected Title", Some(2026)),
        )?;
        assert_eq!(original.id, updated.id);
        assert_eq!(repository.count_movies(&[root.id])?, 1);
        assert_eq!(updated.title, "Corrected Title");
        assert_eq!(repository.list_pending_metadata_candidates(10)?.len(), 0);
        Ok(())
    })
}

#[test]
fn copied_media_cannot_steal_the_existing_sources_identity() -> Result<()> {
    check_copy_identity(true)
}

#[test]
fn incomplete_scans_preserve_unseen_sources_and_copy_identity() -> Result<()> {
    check_copy_identity(false)
}

fn check_copy_identity(scan_complete: bool) -> Result<()> {
    run_datastore_case(|config, base, engine| {
        let app = app_for_config(config, engine)?;
        let actor = app.system_actor();
        let root_path = create_library_root_path(base, "copies")?;
        let folder = Path::new(&root_path);
        create_media_file(folder, "Z Original (2020).mkv", b"identical movie payload")?;
        create_media_file(folder, "A Copy (2020).mkv", b"identical movie payload")?;
        let original = folder.join("Z Original (2020).mkv");
        let copy = folder.join("A Copy (2020).mkv");
        let root = app.add_library_root(
            &actor,
            AddLibraryRoot {
                name: "Copies".into(),
                path: root_path.clone(),
                collection_type: None,
            },
        )?;
        let original_id = seed_existing_source(
            &app,
            root.id,
            &original,
            "Z Original (2020).mkv",
            "unix_size_mtime_nsec_v1",
            "same-signature",
            1,
        )?;
        let repository = store_library_repository(&app)?;
        let record = repository.get_root(root.id)?.unwrap();
        let mut files = vec![
            scanned_file(&copy, folder, "same-signature")?,
            scanned_file(&original, folder, "same-signature")?,
        ];
        if !scan_complete {
            let gone = folder.with_file_name("temporarily-offline");
            std::fs::rename(folder, &gone)?;
            assert!(app.scan_library_root(&actor, root.id).is_err());
            std::fs::rename(gone, folder)?;
        }
        let visible = if scan_complete { &files[..] } else { &files[..1] };
        let report = repository.reconcile_root_scan(&record, visible, scan_complete)?;
        assert_eq!(report.unavailable_sources, 0);
        assert_eq!(report.moved_sources, 0);
        assert_eq!(report.discovered_sources, 1);
        let sources = repository.list_ingest_candidates(Some(root.id))?;
        assert_eq!(sources.len(), 2);
        let original = &sources.iter().find(|item| item.source.id == original_id).unwrap().source;
        assert!(original.path.ends_with("Z Original (2020).mkv"));
        assert_eq!(original.availability, MediaSourceAvailability::Available);
        files.reverse();
        let next = repository.reconcile_root_scan(&record, &files, true)?;
        assert_eq!(next.unchanged_sources, 2);
        assert_eq!(next.discovered_sources + next.moved_sources, 0);
        Ok(())
    })
}

#[test]
fn smg_enabled_app_bootstraps_without_blocking_client_runtime_panic() -> Result<()> {
    let temp = tempdir()?;
    let mut config = test_config(temp.path().join("volt.sqlite3"));
    // No jobs are started and no enrollment or metadata requests should be sent.
    config.smg_base_url = Some("http://127.0.0.1:9".into());
    let app = App::new(config)?;
    assert_eq!(app.datastore().engine(), DatastoreEngine::Sqlite);
    Ok(())
}

#[test]
fn rescan_requeues_probe_for_unchanged_sources_still_pending_probe() -> Result<()> {
    // A probe pass interrupted by a restart leaves unchanged files at probe_status=pending.
    // The next scan must still report them so the scan job re-queues the probe job.
    run_datastore_case(|config, base, engine| {
        let app = app_for_config(config, engine)?;
        let actor = app.system_actor();
        let root_path = create_library_root_path(base, "interrupted")?;
        create_media_file(Path::new(&root_path), "Arrival (2016).mp4", b"arrival")?;
        create_media_file(Path::new(&root_path), "Heat (1995).mp4", b"heat")?;
        let root = app.add_library_root(
            &actor,
            AddLibraryRoot {
                name: "Interrupted".into(),
                path: root_path,
                collection_type: None,
            },
        )?;
        assert_eq!(app.scan_library_root(&actor, root.id)?.pending_probe_sources, 2);
        let candidates = app.library_ingest_candidates(&actor, Some(root.id))?;
        let repository = store_library_repository(&app)?;
        repository.apply_probe_success(candidates[0].media_source.id, &stub_technical_details())?;

        let rescan = app.scan_library_root(&actor, root.id)?;
        assert_eq!(rescan.discovered_sources, 0);
        assert_eq!(rescan.unchanged_sources, 2);
        assert_eq!(rescan.pending_probe_sources, 1);
        Ok(())
    })
}

#[test]
fn smg_provider_failure_falls_back_to_local_metadata_instead_of_stalling() -> Result<()> {
    run_sqlite_case(|mut config, base| {
        // Unreachable gateway and (in test builds) no embedded registration secret:
        // every SMG call fails. Items must still enter the catalogue via local metadata.
        config.smg_base_url = Some("http://127.0.0.1:9".into());
        let app = app_for_config(config, DatastoreEngine::Sqlite)?;
        let actor = app.system_actor();
        let root_path = create_library_root_path(base, "offline")?;
        create_media_file(Path::new(&root_path), "Arrival (2016).mp4", b"arrival")?;
        let root = app.add_library_root(
            &actor,
            AddLibraryRoot {
                name: "Offline".into(),
                path: root_path,
                collection_type: None,
            },
        )?;
        app.scan_library_root(&actor, root.id)?;
        let candidate = app.library_ingest_candidates(&actor, Some(root.id))?.remove(0);
        let repository = store_library_repository(&app)?;
        repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;

        let report = app.resolve_pending_library_metadata(&actor, 10)?;
        assert_eq!(report.provider_errors, 1);
        assert_eq!(report.resolved_movies, 1);
        assert_eq!(report.local_fallback_movies, 1);
        assert_eq!(repository.list_pending_metadata_candidates(10)?.len(), 0);

        let status = app.metadata_provider_status(&actor)?;
        assert!(status.base_url_configured);
        assert!(!status.enrolled);
        assert!(!status.state.is_healthy());
        Ok(())
    })
}
