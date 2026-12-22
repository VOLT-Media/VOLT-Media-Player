use std::{future::Future, sync::Arc};

use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{Method, Request, StatusCode};
use serde_json::{Value, json};
use tempfile::tempdir;
use tower::ServiceExt;
use volt_model::identity::ids::{EpisodeId, SeasonId, SeriesId};
use volt_model::library::{LibraryItemKind, MediaSourceTechnicalDetails, MetadataEnrichmentState};
use volt_server_api::build_router;
use volt_server_core::app::App;
use volt_server_core::config::AppConfig;
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::library::persistence::StoreLibraryRepository;
use volt_server_core::library::repository::LibraryRepository;
use volt_server_core::metadata::model::{
    ResolvedEpisodeMetadata, ResolvedExternalRef, ResolvedSeriesMetadata,
};
use volt_server_core::persistence::datastore::DatastoreEngine;

struct SeededMovie {
    library_id: String,
    library_path: std::path::PathBuf,
    movie_id: String,
}

struct SeededSeries {
    episode_id: String,
    season_id: String,
    series_id: String,
}

fn test_config(root: &std::path::Path) -> AppConfig {
    let mut config = AppConfig::default();
    config.database_path = root.join("volt.sqlite3");
    config.search_data_dir = root.join("search-data");
    config
}

fn router(app: Arc<App>) -> axum::Router {
    build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        8096,
    ))))
}

fn owner_access_token(app: &App, client_device_id: &str) -> Result<String> {
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let auth = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: client_device_id.to_string(),
            name: "Compat Client".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    Ok(auth.access_token)
}

fn store_library_repository(app: &Arc<App>) -> Result<StoreLibraryRepository> {
    if let Some(sqlite) = app.datastore().sqlite_services() {
        return Ok(StoreLibraryRepository::new(sqlite.datastore()));
    }
    if let Some(postgres) = app.datastore().postgres_services() {
        return Ok(StoreLibraryRepository::new(postgres.datastore()));
    }
    Err(anyhow::anyhow!("app datastore is not configured"))
}

/// One runtime for all direct database work. A pooled PostgreSQL connection stops answering once
/// the runtime that opened it is gone, so a runtime per call would break the next test step.
fn sql_runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> = std::sync::LazyLock::new(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("test database runtime")
    });
    &RUNTIME
}

fn run_datastore_future<T, Fut>(future: Fut) -> Result<T>
where
    T: Send + 'static,
    Fut: std::future::Future<Output = Result<T>> + Send + 'static,
{
    if tokio::runtime::Handle::try_current().is_ok() {
        let thread = std::thread::Builder::new().name("volt-api-item-metadata-sql".to_string());
        return thread
            .spawn(move || {
                sql_runtime().block_on(future)
            })?
            .join()
            .map_err(|_| anyhow::anyhow!("item metadata datastore thread panicked"))?;
    }

    sql_runtime().block_on(future)
}

fn create_media_file(root: &std::path::Path, relative: &str, bytes: &[u8]) -> Result<()> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, bytes)?;
    Ok(())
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
        audio_tracks: Vec::new(),
        subtitle_tracks: Vec::new(),
        attachment_tracks: Vec::new(),
        chapters: Vec::new(),
    }
}

fn seed_movie(app: &Arc<App>, token: &str, root: &std::path::Path) -> Result<SeededMovie> {
    let actor = app.authenticate_access_token(token, false)?;
    let library_path = root.join("movies");
    create_media_file(&library_path, "Arrival (2016).mp4", b"arrival video bytes")?;
    let library = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Films".to_string(),
            path: library_path.display().to_string(),
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, library.id)?;

    let repository = store_library_repository(app)?;
    for candidate in app.library_ingest_candidates(&actor, Some(library.id))? {
        repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;
    }
    app.resolve_pending_library_metadata(&actor, 10)?;

    let movie = repository
        .list_movies(&[library.id])?
        .into_iter()
        .next()
        .context("resolved movie")?;

    Ok(SeededMovie {
        library_id: library.id.to_string(),
        library_path,
        movie_id: movie.id.to_string(),
    })
}

fn seed_series(app: &Arc<App>, token: &str, root: &std::path::Path) -> Result<SeededSeries> {
    let actor = app.authenticate_access_token(token, false)?;
    let library_path = root.join("series");
    create_media_file(
        &library_path,
        "Station Eleven/Season 01/S01E02 - Hawk from a Handsaw.mkv",
        b"station eleven video bytes",
    )?;
    let library = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Series".to_string(),
            path: library_path.display().to_string(),
            collection_type: Some("tvshows".to_string()),
        },
    )?;
    app.scan_library_root(&actor, library.id)?;

    let repository = store_library_repository(app)?;
    let candidates = app.library_ingest_candidates(&actor, Some(library.id))?;
    for candidate in &candidates {
        repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;
    }
    let episode_candidate = candidates
        .iter()
        .find(|candidate| candidate.media_source.relative_path.contains("S01E02"))
        .context("series episode candidate")?;
    repository.resolve_episode_candidate(episode_candidate.id, &series_episode_metadata())?;

    let series = repository
        .list_series(&[library.id])?
        .into_iter()
        .find(|series| series.title == "Station Eleven")
        .context("resolved series")?;
    let season = repository
        .list_seasons_for_series(series.id)?
        .into_iter()
        .find(|season| season.season_number == 1)
        .context("resolved season")?;
    let episode = repository
        .list_episodes_for_series(series.id)?
        .into_iter()
        .find(|episode| episode.title == "Hawk from a Handsaw")
        .context("resolved episode")?;

    Ok(SeededSeries {
        episode_id: episode.id.to_string(),
        season_id: season.id.to_string(),
        series_id: series.id.to_string(),
    })
}

fn external_ref(namespace: &str, value: &str) -> ResolvedExternalRef {
    ResolvedExternalRef {
        namespace: namespace.to_string(),
        value: value.to_string(),
    }
}

fn series_episode_metadata() -> ResolvedEpisodeMetadata {
    ResolvedEpisodeMetadata {
        series: ResolvedSeriesMetadata {
            title: "Station Eleven".to_string(),
            sort_title: Some("Station Eleven".to_string()),
            summary: Some("Survivors preserve art after a global collapse.".to_string()),
            year: Some(2021),
            first_aired_on: Some("2021-12-16".to_string()),
            poster_url: Some("https://images.example.test/station-eleven/poster.jpg".to_string()),
            runtime_ms: Some(3_000_000),
            status: Some("Ended".to_string()),
            network: Some("HBO Max".to_string()),
            country: Some("US".to_string()),
            language: Some("en".to_string()),
            external_refs: vec![
                external_ref("tvdb", "371884"),
                external_ref("imdb", "tt10574236"),
            ],
            enrichment_state: MetadataEnrichmentState::SmgEnriched,
            provider: Some("fixture".to_string()),
            enriched_at_ms: 1,
        },
        season_number: 1,
        episode_number: 2,
        absolute_number: None,
        title: "Hawk from a Handsaw".to_string(),
        summary: Some("Kirsten learns how fragile the traveling world can be.".to_string()),
        runtime_ms: Some(3_000_000),
        aired_on: Some("2021-12-16".to_string()),
        is_filler: false,
        is_recap: false,
        external_refs: vec![external_ref("tvdb", "8861146")],
        enrichment_state: MetadataEnrichmentState::SmgEnriched,
        provider: Some("fixture".to_string()),
        enriched_at_ms: 1,
    }
}

fn movie_genres(app: &App, movie_id: &str) -> Result<Vec<String>> {
    if let Some(sqlite) = app.datastore().sqlite_services() {
        let pool = sqlite.pool().clone();
        let movie_id = movie_id.to_string();
        return run_datastore_future(async move {
            let rows = sqlx::query_scalar::<_, String>(
                "
                select genre
                  from movie_genres
                 where movie_id = ?1
                 order by position_index asc
                ",
            )
            .bind(movie_id)
            .fetch_all(&pool)
            .await?;
            Ok(rows)
        });
    }
    if let Some(postgres) = app.datastore().postgres_services() {
        let pool = postgres.pool().clone();
        let movie_id = movie_id.to_string();
        return run_datastore_future(async move {
            let rows = sqlx::query_scalar::<_, String>(
                "
                select genre
                  from movie_genres
                 where movie_id = $1
                 order by position_index asc
                ",
            )
            .bind(movie_id)
            .fetch_all(&pool)
            .await?;
            Ok(rows)
        });
    }
    anyhow::bail!("app datastore is not configured")
}

#[tokio::test(flavor = "multi_thread")]
async fn item_metadata_compat_should_refresh_items_and_list_remote_image_providers() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        item_metadata_case(config, &root, expected_engine).await
    })
    .await
}

async fn run_datastore_case<F, Fut>(case: F) -> Result<()>
where
    F: Fn(AppConfig, std::path::PathBuf, DatastoreEngine) -> Fut + Copy,
    Fut: Future<Output = Result<()>>,
{
    let temp = tempdir()?;
    case(
        test_config(temp.path()),
        temp.path().to_path_buf(),
        DatastoreEngine::Sqlite,
    )
    .await?;
    run_postgres_case(case).await
}

async fn run_postgres_case<F, Fut>(case: F) -> Result<()>
where
    F: FnOnce(AppConfig, std::path::PathBuf, DatastoreEngine) -> Fut,
    Fut: Future<Output = Result<()>>,
{
    let Some(raw_url) = std::env::var("VOLT_TEST_POSTGRES_URL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    else {
        eprintln!("skipping PostgreSQL item metadata smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_item_metadata_{}", uuid::Uuid::now_v7().simple());

    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&admin_pool)
        .await
        .context("create postgres test schema")?;

    let result: Result<()> = async {
        let temp = tempdir()?;
        let mut config = test_config(temp.path());
        config.datastore_url = Some(postgres_url_with_search_path(&raw_url, &schema)?);
        case(config, temp.path().to_path_buf(), DatastoreEngine::Postgres).await
    }
    .await;

    sqlx::query(sqlx::AssertSqlSafe(format!(
        "DROP SCHEMA IF EXISTS {schema} CASCADE"
    )))
    .execute(&admin_pool)
    .await
    .context("drop postgres test schema")?;

    result
}

async fn item_metadata_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "item-metadata-owner")?;
    let actor = app.authenticate_access_token(&token, false)?;
    let seeded = seed_movie(&app, &token, root)?;
    let seeded_series = seed_series(&app, &token, root)?;
    let router = router(Arc::clone(&app));

    assert_eq!(
        post_status(
            router.clone(),
            &format!("/Items/{}/ContentType?contentType=movies", seeded.movie_id),
            Some(&token)
        )
        .await?,
        StatusCode::NO_CONTENT
    );
    let content_type_roots = app.library_roots(&actor)?;
    let content_type_root = content_type_roots
        .iter()
        .find(|root| root.id.to_string() == seeded.library_id)
        .context("content type library root")?;
    assert_eq!(content_type_root.collection_type.as_deref(), Some("movies"));
    assert_eq!(
        post_status(
            router.clone(),
            &format!("/Items/{}/ContentType", seeded.movie_id),
            Some(&token)
        )
        .await?,
        StatusCode::NO_CONTENT
    );
    let cleared_content_type_roots = app.library_roots(&actor)?;
    let cleared_content_type_root = cleared_content_type_roots
        .iter()
        .find(|root| root.id.to_string() == seeded.library_id)
        .context("cleared content type library root")?;
    assert!(cleared_content_type_root.collection_type.is_none());
    assert_eq!(
        post_status(
            router.clone(),
            &format!(
                "/Items/{}/ContentType?contentType=movies",
                uuid::Uuid::now_v7()
            ),
            Some(&token)
        )
        .await?,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        post_status(
            router.clone(),
            "/Items/not-a-uuid/ContentType?contentType=movies",
            Some(&token)
        )
        .await?,
        StatusCode::BAD_REQUEST
    );

    assert_eq!(
        post_status(
            router.clone(),
            &format!("/Items/{}/Refresh", seeded.movie_id),
            None
        )
        .await?,
        StatusCode::UNAUTHORIZED
    );
    create_media_file(
        &seeded.library_path,
        "Blade Runner (1982).mp4",
        b"new movie bytes",
    )?;
    assert_eq!(
        post_status(
            router.clone(),
            &format!(
                "/Items/{}/Refresh?MetadataRefreshMode=FullRefresh&ImageRefreshMode=ValidationOnly&ReplaceAllMetadata=true&ReplaceAllImages=false&RegenerateTrickplay=true",
                seeded.movie_id
            ),
            Some(&token)
        )
        .await?,
        StatusCode::NO_CONTENT
    );
    let library_id = seeded
        .library_id
        .parse::<volt_model::identity::ids::LibraryId>()?;
    let candidates = app.library_ingest_candidates(&actor, Some(library_id))?;
    assert!(
        candidates
            .iter()
            .any(|candidate| candidate.media_source.relative_path == "Blade Runner (1982).mp4"),
        "movie refresh should scan the containing library root"
    );
    assert_eq!(
        post_status(
            router.clone(),
            &format!("/Items/{}/Refresh", seeded.library_id),
            Some(&token)
        )
        .await?,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        post_status(router.clone(), "/Items/not-a-uuid/Refresh", Some(&token)).await?,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        post_status(
            router.clone(),
            &format!(
                "/Items/{}/Refresh?MetadataRefreshMode=NotARefreshMode",
                seeded.movie_id
            ),
            Some(&token)
        )
        .await?,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        post_status(
            router.clone(),
            &format!("/Items/{}/Refresh?ReplaceAllImages=yes", seeded.movie_id),
            Some(&token)
        )
        .await?,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        post_status(
            router.clone(),
            &format!(
                "/Items/{}/Refresh?MetadataRefreshMode=NotARefreshMode",
                seeded.movie_id
            ),
            None
        )
        .await?,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        post_status(
            router.clone(),
            &format!("/Items/{}/Refresh", uuid::Uuid::now_v7()),
            Some(&token)
        )
        .await?,
        StatusCode::NOT_FOUND
    );

    let unauth_remote_images = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{}/RemoteImages", seeded.movie_id))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unauth_remote_images.status(), StatusCode::UNAUTHORIZED);

    let images = get_json(
        router.clone(),
        &format!("/Items/{}/RemoteImages", seeded.movie_id),
        &token,
    )
    .await?;
    assert_eq!(images["TotalRecordCount"], 0);
    assert_eq!(images["Images"].as_array().map(Vec::len), Some(0));
    assert_eq!(images["Providers"].as_array().map(Vec::len), Some(1));
    assert_eq!(images["Providers"][0], "Volt");

    let unauthenticated_malformed_update = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Items/{}", seeded.movie_id))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from("{"))?,
        )
        .await?;
    assert_eq!(
        unauthenticated_malformed_update.status(),
        StatusCode::UNAUTHORIZED
    );

    let authenticated_malformed_update = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Items/{}", seeded.movie_id))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from("{"))?,
        )
        .await?;
    assert_eq!(
        authenticated_malformed_update.status(),
        StatusCode::BAD_REQUEST
    );

    let update_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Items/{}", seeded.movie_id))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&serde_json::json!({
                    "Name": "Arrival: Director's Cut",
                    "ForcedSortName": "Arrival Directors Cut",
                    "Overview": "Edited contact.",
                    "ProductionYear": 2017,
                    "Genres": ["Science Fiction", "Drama", "science fiction"],
                    "ProviderIds": {
                        "Imdb": "tt2543164",
                        "Tmdb": "329865",
                        "Empty": ""
                    }
                }))?))?,
        )
        .await?;
    assert_eq!(update_response.status(), StatusCode::NO_CONTENT);

    let updated = get_json(
        router.clone(),
        &format!("/Items/{}", seeded.movie_id),
        &token,
    )
    .await?;
    assert_eq!(updated["Name"], "Arrival: Director's Cut");
    assert_eq!(updated["SortName"], "Arrival Directors Cut");
    assert_eq!(updated["Overview"], "Edited contact.");
    assert_eq!(updated["ProductionYear"], 2017);

    let updated_detail = app
        .movie(
            &actor,
            seeded
                .movie_id
                .parse::<volt_model::identity::ids::MovieId>()?,
        )?
        .context("updated movie detail")?;
    assert_eq!(
        updated_detail.sort_title.as_deref(),
        Some("Arrival Directors Cut")
    );
    assert_eq!(
        movie_genres(&app, &seeded.movie_id)?,
        vec!["Science Fiction".to_string(), "Drama".to_string()]
    );
    assert!(
        updated_detail
            .external_refs
            .iter()
            .any(|reference| reference.namespace == "Imdb" && reference.value == "tt2543164")
    );
    assert!(
        !updated_detail
            .external_refs
            .iter()
            .any(|reference| reference.namespace == "Empty")
    );

    let series_update = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Items/{}", seeded_series.series_id))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&json!({
                    "Name": "Station Eleven Updated",
                    "ForcedSortName": "Station Eleven Sort Updated",
                    "Overview": "Updated series overview.",
                    "ProductionYear": 2022,
                    "PremiereDate": "2022-01-01T00:00:00.0000000Z",
                    "ImageUrl": "https://example.invalid/series.jpg",
                    "ProviderIds": {
                        "Tvdb": "371884-updated",
                        "Imdb": "tt10574236"
                    }
                }))?))?,
        )
        .await?;
    assert_eq!(series_update.status(), StatusCode::NO_CONTENT);
    let series_id = seeded_series.series_id.parse::<SeriesId>()?;
    let updated_series = app
        .series_detail(&actor, series_id)?
        .context("updated series")?;
    assert_eq!(updated_series.title, "Station Eleven Updated");
    assert_eq!(
        updated_series.sort_title.as_deref(),
        Some("Station Eleven Sort Updated")
    );
    assert_eq!(
        updated_series.summary.as_deref(),
        Some("Updated series overview.")
    );
    assert_eq!(updated_series.year, Some(2022));
    assert_eq!(updated_series.first_aired_on.as_deref(), Some("2022-01-01"));
    assert_eq!(
        updated_series.poster_url.as_deref(),
        Some("https://example.invalid/series.jpg")
    );
    let updated_series_item = get_json(
        router.clone(),
        &format!("/Items/{}", seeded_series.series_id),
        &token,
    )
    .await?;
    assert_eq!(updated_series_item["Name"], "Station Eleven Updated");
    assert_eq!(
        updated_series_item["SortName"],
        "Station Eleven Sort Updated"
    );

    let season_update = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Items/{}", seeded_series.season_id))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&json!({
                    "Name": "Season Two",
                    "IndexNumber": 2,
                    "ProviderIds": {
                        "Tvdb": "season-two-tvdb"
                    }
                }))?))?,
        )
        .await?;
    assert_eq!(season_update.status(), StatusCode::NO_CONTENT);
    let season_id = seeded_series.season_id.parse::<SeasonId>()?;
    let series_after_season = app
        .series_detail(&actor, series_id)?
        .context("series after season update")?;
    let updated_season = series_after_season
        .seasons
        .iter()
        .find(|season| season.id == season_id)
        .context("updated season")?;
    assert_eq!(updated_season.title, "Season Two");
    assert_eq!(updated_season.season_number, 2);
    let repository = store_library_repository(&app)?;
    let season_refs = repository
        .list_external_refs_for_owner(LibraryItemKind::Season, &seeded_series.season_id)?;
    assert!(
        season_refs
            .iter()
            .any(|reference| reference.namespace == "Tvdb" && reference.value == "season-two-tvdb")
    );

    let episode_update = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Items/{}", seeded_series.episode_id))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&json!({
                    "Name": "Episode Three",
                    "Overview": "Updated episode overview.",
                    "ParentIndexNumber": 2,
                    "IndexNumber": 3,
                    "PremiereDate": "2022-01-08T00:00:00.0000000Z",
                    "ProviderIds": {
                        "Tvdb": "episode-three-tvdb"
                    }
                }))?))?,
        )
        .await?;
    assert_eq!(episode_update.status(), StatusCode::NO_CONTENT);
    let episode_id = seeded_series.episode_id.parse::<EpisodeId>()?;
    let updated_episode = app
        .episode(&actor, episode_id)?
        .context("updated episode")?;
    assert_eq!(updated_episode.title, "Episode Three");
    assert_eq!(
        updated_episode.summary.as_deref(),
        Some("Updated episode overview.")
    );
    assert_eq!(updated_episode.episode_number, 3);
    assert_eq!(updated_episode.aired_on.as_deref(), Some("2022-01-08"));
    let series_after_episode = app
        .series_detail(&actor, series_id)?
        .context("series after episode update")?;
    let containing_season = series_after_episode
        .seasons
        .iter()
        .find(|season| {
            season
                .episodes
                .iter()
                .any(|episode| episode.id == updated_episode.id)
        })
        .context("updated episode containing season")?;
    assert_eq!(containing_season.season_number, 2);

    let providers = get_json(
        router.clone(),
        &format!("/Items/{}/RemoteImages/Providers", seeded.movie_id),
        &token,
    )
    .await?;
    assert_eq!(providers.as_array().map(Vec::len), Some(1));
    assert_eq!(providers[0]["Name"], "Volt");
    assert_eq!(providers[0]["SupportedImages"][0], "Primary");

    assert_eq!(
        post_status(
            router.clone(),
            &format!(
                "/Items/{}/RemoteImages/Download?type=Primary&imageUrl=https%3A%2F%2Fexample.invalid%2Fposter.jpg",
                seeded.movie_id
            ),
            Some(&token)
        )
        .await?,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get_status(
            router,
            &format!("/Items/{}/RemoteImages", uuid::Uuid::now_v7()),
            &token,
        )
        .await?,
        StatusCode::NOT_FOUND
    );

    Ok(())
}

async fn get_json(router: axum::Router, uri: &str, token: &str) -> Result<Value> {
    let response = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(uri)
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await?;
    Ok(serde_json::from_slice(&body)?)
}

async fn get_status(router: axum::Router, uri: &str, token: &str) -> Result<StatusCode> {
    let response = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(uri)
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    Ok(response.status())
}

async fn post_status(router: axum::Router, uri: &str, token: Option<&str>) -> Result<StatusCode> {
    let mut request = Request::builder().method(Method::POST).uri(uri);
    if let Some(token) = token {
        request = request.header(AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = router.oneshot(request.body(Body::empty())?).await?;
    Ok(response.status())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
