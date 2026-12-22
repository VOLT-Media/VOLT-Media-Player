use std::{future::Future, sync::Arc};

use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{Method, Request, StatusCode};
use serde_json::{Value, json};
use tempfile::tempdir;
use tower::ServiceExt;
use volt_model::identity::access::AssignableRole;
use volt_model::identity::ids::{EpisodeId, MovieId, SeasonId, SeriesId};
use volt_model::library::{LibraryItemKind, MediaSourceTechnicalDetails, MetadataEnrichmentState};
use volt_server_api::build_router;
use volt_server_core::app::App;
use volt_server_core::config::AppConfig;
use volt_server_core::identity::model::{CreateUserCommand, DeviceRegistration, SignInCommand};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::library::persistence::StoreLibraryRepository;
use volt_server_core::library::repository::LibraryRepository;
use volt_server_core::metadata::model::{
    ResolvedEpisodeMetadata, ResolvedExternalRef, ResolvedMovieMetadata, ResolvedSeriesMetadata,
};
use volt_server_core::persistence::datastore::DatastoreEngine;

struct SeededLookupCatalog {
    library_id: String,
    episode_id: String,
    movie_id: String,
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

fn viewer_access_token(app: &App, client_device_id: &str) -> Result<String> {
    app.create_user(CreateUserCommand {
        username: "viewer".to_string(),
        display_name: "Viewer".to_string(),
        password: "secret-password".to_string(),
        role: AssignableRole::User,
    })?;
    let auth = app.sign_in(SignInCommand {
        username: "viewer".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: client_device_id.to_string(),
            name: "Compat Viewer".to_string(),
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

fn seed_lookup_catalog(
    app: &Arc<App>,
    token: &str,
    root: &std::path::Path,
) -> Result<SeededLookupCatalog> {
    let actor = app.authenticate_access_token(token, false)?;
    let library_path = root.join("lookup-media");
    create_media_file(
        &library_path,
        "movies/Arrival (2016).mp4",
        b"arrival video bytes",
    )?;
    create_media_file(
        &library_path,
        "series/Station Eleven/Season 01/S01E02 - Hawk from a Handsaw.mkv",
        b"station eleven video bytes",
    )?;
    let library = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Lookup Media".to_string(),
            path: library_path.display().to_string(),
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, library.id)?;

    let repository = store_library_repository(app)?;
    let candidates = app.library_ingest_candidates(&actor, Some(library.id))?;
    for candidate in &candidates {
        repository.apply_probe_success(candidate.media_source.id, &stub_technical_details())?;
    }

    let movie_candidate = candidates
        .iter()
        .find(|candidate| {
            std::path::Path::new(&candidate.media_source.relative_path)
                .ends_with("movies/Arrival (2016).mp4")
        })
        .context("arrival candidate")?;
    repository.resolve_movie_candidate(movie_candidate.id, &arrival_metadata())?;

    let episode_candidate = candidates
        .iter()
        .find(|candidate| candidate.media_source.relative_path.contains("S01E02"))
        .context("station eleven episode candidate")?;
    repository
        .resolve_episode_candidate(episode_candidate.id, &station_eleven_episode_metadata())?;

    let movie = repository
        .list_movies(&[library.id])?
        .into_iter()
        .find(|movie| movie.title == "Arrival")
        .context("resolved movie")?;
    let series = repository
        .list_series(&[library.id])?
        .into_iter()
        .find(|series| series.title == "Station Eleven")
        .context("resolved series")?;
    let episode = repository
        .list_episodes_for_series(series.id)?
        .into_iter()
        .find(|episode| episode.title == "Hawk from a Handsaw")
        .context("resolved episode")?;
    let season = repository
        .list_seasons_for_series(series.id)?
        .into_iter()
        .find(|season| season.season_number == 1)
        .context("resolved season")?;

    Ok(SeededLookupCatalog {
        library_id: library.id.to_string(),
        episode_id: episode.id.to_string(),
        movie_id: movie.id.to_string(),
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

fn arrival_metadata() -> ResolvedMovieMetadata {
    ResolvedMovieMetadata {
        title: "Arrival".to_string(),
        sort_title: Some("Arrival".to_string()),
        summary: Some(
            "A linguist works to understand visitors before panic takes over.".to_string(),
        ),
        release_year: Some(2016),
        poster_url: Some("https://images.example.test/arrival/poster.jpg".to_string()),
        runtime_ms: Some(6_960_000),
        status: Some("Released".to_string()),
        studio: Some("FilmNation Entertainment".to_string()),
        genres: vec!["Drama".to_string(), "Science Fiction".to_string()],
        language: Some("en".to_string()),
        external_refs: vec![
            external_ref("imdb", "tt2543164"),
            external_ref("tmdb", "329865"),
        ],
        enrichment_state: MetadataEnrichmentState::SmgEnriched,
        provider: Some("fixture".to_string()),
        enriched_at_ms: 1,
    }
}

fn station_eleven_episode_metadata() -> ResolvedEpisodeMetadata {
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

#[tokio::test(flavor = "multi_thread")]
async fn item_lookup_should_return_external_id_infos_and_local_remote_search_matches() -> Result<()>
{
    run_datastore_case(|config, root, expected_engine| async move {
        item_lookup_case(config, &root, expected_engine).await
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
        eprintln!("skipping PostgreSQL item lookup smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_item_lookup_{}", uuid::Uuid::now_v7().simple());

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

async fn item_lookup_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "item-lookup-owner")?;
    let viewer_token = viewer_access_token(&app, "item-lookup-viewer")?;
    let actor = app.authenticate_access_token(&token, false)?;
    let seeded = seed_lookup_catalog(&app, &token, root)?;
    let router = router(Arc::clone(&app));

    let unauth = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{}/ExternalIdInfos", seeded.movie_id))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    for uri in [
        "/Items/RemoteSearch/Movie",
        "/Items/RemoteSearch/Series",
        "/Items/RemoteSearch/Trailer",
        "/Items/RemoteSearch/MusicVideo",
        "/Items/RemoteSearch/BoxSet",
        "/Items/RemoteSearch/MusicArtist",
        "/Items/RemoteSearch/MusicAlbum",
        "/Items/RemoteSearch/Book",
    ] {
        let unauthenticated = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(uri)
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED, "{uri}");

        let unauthenticated_malformed_body = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(uri)
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from("{"))?,
            )
            .await?;
        assert_eq!(
            unauthenticated_malformed_body.status(),
            StatusCode::UNAUTHORIZED,
            "{uri}"
        );

        let missing_body = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(uri)
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(missing_body.status(), StatusCode::BAD_REQUEST, "{uri}");

        let malformed_body = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(uri)
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from("{"))?,
            )
            .await?;
        assert_eq!(malformed_body.status(), StatusCode::BAD_REQUEST, "{uri}");
    }

    for uri in [
        "/Items/RemoteSearch/Person".to_string(),
        format!("/Items/RemoteSearch/Apply/{}", seeded.movie_id),
    ] {
        let unauthenticated = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(uri.as_str())
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED, "{uri}");

        let unauthenticated_malformed_body = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(uri.as_str())
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from("{"))?,
            )
            .await?;
        assert_eq!(
            unauthenticated_malformed_body.status(),
            StatusCode::UNAUTHORIZED,
            "{uri}"
        );

        let forbidden = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(uri.as_str())
                    .header(AUTHORIZATION, format!("Bearer {viewer_token}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(forbidden.status(), StatusCode::FORBIDDEN, "{uri}");

        let forbidden_malformed_body = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(uri.as_str())
                    .header(AUTHORIZATION, format!("Bearer {viewer_token}"))
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from("{"))?,
            )
            .await?;
        assert_eq!(
            forbidden_malformed_body.status(),
            StatusCode::FORBIDDEN,
            "{uri}"
        );

        let missing_body = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(uri.as_str())
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(missing_body.status(), StatusCode::BAD_REQUEST, "{uri}");

        let malformed_body = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(uri.as_str())
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from("{"))?,
            )
            .await?;
        assert_eq!(malformed_body.status(), StatusCode::BAD_REQUEST, "{uri}");
    }

    let infos = get_json(
        router.clone(),
        &format!("/Items/{}/ExternalIdInfos", seeded.movie_id),
        &token,
    )
    .await?;
    assert_eq!(infos.as_array().map(Vec::len), Some(2));
    assert_eq!(infos[0]["Name"], "IMDb");
    assert_eq!(infos[0]["Key"], "imdb");
    assert_eq!(infos[0]["Type"], "Movie");

    let episode_infos = get_json(
        router.clone(),
        &format!("/Items/{}/ExternalIdInfos", seeded.episode_id),
        &token,
    )
    .await?;
    assert_eq!(episode_infos.as_array().map(Vec::len), Some(2));
    assert_eq!(episode_infos[0]["Name"], "IMDb");
    assert_eq!(episode_infos[0]["Key"], "imdb");
    assert_eq!(episode_infos[0]["Type"], "Episode");
    assert_eq!(episode_infos[1]["Name"], "TheMovieDb");
    assert_eq!(episode_infos[1]["Key"], "tmdb");
    assert_eq!(episode_infos[1]["Type"], "Episode");

    let season_infos = get_json(
        router.clone(),
        &format!("/Items/{}/ExternalIdInfos", seeded.season_id),
        &token,
    )
    .await?;
    assert_eq!(season_infos.as_array().map(Vec::len), Some(1));
    assert_eq!(season_infos[0]["Name"], "TheMovieDb");
    assert_eq!(season_infos[0]["Key"], "tmdb");
    assert_eq!(season_infos[0]["Type"], "Season");

    let library_infos = get_json(
        router.clone(),
        &format!("/Items/{}/ExternalIdInfos", seeded.library_id),
        &token,
    )
    .await?;
    assert_eq!(library_infos.as_array().map(Vec::len), Some(0));

    let search = post_json(
        router.clone(),
        "/Items/RemoteSearch/Movie",
        &token,
        &json!({
            "SearchInfo": {
                "Name": "Arrival",
                "Year": 2016
            }
        }),
    )
    .await?;
    assert_eq!(search.status(), StatusCode::OK);
    let search_body = to_bytes(search.into_body(), usize::MAX).await?;
    let search_results: Value = serde_json::from_slice(&search_body)?;
    assert_eq!(search_results.as_array().map(Vec::len), Some(1));
    assert_eq!(search_results[0]["Name"], "Arrival");
    assert_eq!(search_results[0]["ProductionYear"], 2016);
    assert_eq!(search_results[0]["SearchProviderName"], "Volt");
    assert_eq!(
        search_results[0]["Overview"],
        arrival_metadata().summary.unwrap()
    );
    assert_eq!(
        search_results[0]["ImageUrl"],
        "https://images.example.test/arrival/poster.jpg"
    );
    assert_eq!(search_results[0]["ProviderIds"]["Imdb"], "tt2543164");
    assert_eq!(search_results[0]["ProviderIds"]["Tmdb"], "329865");

    let apply_movie = post_json(
        router.clone(),
        &format!("/Items/RemoteSearch/Apply/{}", seeded.movie_id),
        &token,
        &json!({
            "name": "Arrival Applied",
            "providerIds": {
                "Imdb": "tt2543164",
                "Tmdb": "329865",
                "Empty": ""
            },
            "productionYear": 2017,
            "premiereDate": "2017-01-01T00:00:00.0000000Z",
            "overview": "Applied from remote search."
        }),
    )
    .await?;
    assert_eq!(apply_movie.status(), StatusCode::NO_CONTENT);
    let movie_id = seeded.movie_id.parse::<MovieId>()?;
    let applied_movie = app.movie(&actor, movie_id)?.context("applied movie")?;
    assert_eq!(applied_movie.title, "Arrival Applied");
    assert_eq!(
        applied_movie.summary.as_deref(),
        Some("Applied from remote search.")
    );
    assert_eq!(applied_movie.release_year, Some(2017));
    assert!(
        applied_movie
            .external_refs
            .iter()
            .any(|reference| reference.namespace == "Imdb" && reference.value == "tt2543164")
    );
    assert!(
        !applied_movie
            .external_refs
            .iter()
            .any(|reference| reference.namespace == "Empty")
    );

    let provider_search = post_json(
        router.clone(),
        "/Items/RemoteSearch/Movie",
        &token,
        &json!({
            "SearchInfo": {
                "ProviderIds": {
                    "Tmdb": "329865"
                }
            }
        }),
    )
    .await?;
    assert_eq!(provider_search.status(), StatusCode::OK);
    let provider_body = to_bytes(provider_search.into_body(), usize::MAX).await?;
    let provider_results: Value = serde_json::from_slice(&provider_body)?;
    assert_eq!(provider_results.as_array().map(Vec::len), Some(1));
    assert_eq!(provider_results[0]["Name"], "Arrival Applied");

    let series_search = post_json(
        router.clone(),
        "/Items/RemoteSearch/Series",
        &token,
        &json!({
            "SearchInfo": {
                "Name": "Station Eleven",
                "Year": 2021
            }
        }),
    )
    .await?;
    assert_eq!(series_search.status(), StatusCode::OK);
    let series_body = to_bytes(series_search.into_body(), usize::MAX).await?;
    let series_results: Value = serde_json::from_slice(&series_body)?;
    assert_eq!(series_results.as_array().map(Vec::len), Some(1));
    assert_eq!(series_results[0]["Name"], "Station Eleven");
    assert_eq!(series_results[0]["ProductionYear"], 2021);
    assert_eq!(series_results[0]["SearchProviderName"], "Volt");
    assert_eq!(
        series_results[0]["Overview"],
        station_eleven_episode_metadata().series.summary.unwrap()
    );
    assert_eq!(
        series_results[0]["ImageUrl"],
        "https://images.example.test/station-eleven/poster.jpg"
    );
    assert_eq!(series_results[0]["ProviderIds"]["Tvdb"], "371884");
    assert_eq!(series_results[0]["ProviderIds"]["Imdb"], "tt10574236");

    let series_item_search = post_json(
        router.clone(),
        "/Items/RemoteSearch/Series",
        &token,
        &json!({
            "SearchInfo": {
                "ItemId": seeded.series_id
            }
        }),
    )
    .await?;
    assert_eq!(series_item_search.status(), StatusCode::OK);
    let series_item_body = to_bytes(series_item_search.into_body(), usize::MAX).await?;
    let series_item_results: Value = serde_json::from_slice(&series_item_body)?;
    assert_eq!(series_item_results.as_array().map(Vec::len), Some(1));
    assert_eq!(series_item_results[0]["Name"], "Station Eleven");

    let apply_series = post_json(
        router.clone(),
        &format!("/Items/RemoteSearch/Apply/{}", seeded.series_id),
        &token,
        &json!({
            "Name": "Station Eleven Applied",
            "ProviderIds": {
                "Tvdb": "368121",
                "Tmdb": "90970"
            },
            "PremiereDate": "2021-12-16T00:00:00.0000000Z",
            "ImageUrl": "https://example.invalid/station-eleven.jpg",
            "Overview": "Series applied from remote search."
        }),
    )
    .await?;
    assert_eq!(apply_series.status(), StatusCode::NO_CONTENT);
    let series_id = seeded.series_id.parse::<SeriesId>()?;
    let applied_series = app
        .series_detail(&actor, series_id)?
        .context("applied series")?;
    assert_eq!(applied_series.title, "Station Eleven Applied");
    assert_eq!(
        applied_series.summary.as_deref(),
        Some("Series applied from remote search.")
    );
    assert_eq!(applied_series.year, Some(2021));
    assert_eq!(applied_series.first_aired_on.as_deref(), Some("2021-12-16"));
    assert_eq!(
        applied_series.poster_url.as_deref(),
        Some("https://example.invalid/station-eleven.jpg")
    );
    assert!(
        applied_series
            .external_refs
            .iter()
            .any(|reference| reference.namespace == "Tvdb" && reference.value == "368121")
    );

    let apply_season = post_json(
        router.clone(),
        &format!("/Items/RemoteSearch/Apply/{}", seeded.season_id),
        &token,
        &json!({
            "Name": "Season One Applied",
            "ProviderIds": {
                "Tvdb": "season-1-tvdb",
                "Tmdb": "season-1-tmdb"
            },
            "IndexNumber": 1
        }),
    )
    .await?;
    assert_eq!(apply_season.status(), StatusCode::NO_CONTENT);
    let season_id = seeded.season_id.parse::<SeasonId>()?;
    let season_series = app
        .series_detail(&actor, series_id)?
        .context("series after season apply")?;
    let applied_season = season_series
        .seasons
        .iter()
        .find(|season| season.id == season_id)
        .context("applied season")?;
    assert_eq!(applied_season.title, "Season One Applied");
    assert_eq!(applied_season.season_number, 1);
    let repository = store_library_repository(&app)?;
    let season_refs =
        repository.list_external_refs_for_owner(LibraryItemKind::Season, &seeded.season_id)?;
    assert!(
        season_refs
            .iter()
            .any(|reference| reference.namespace == "Tvdb" && reference.value == "season-1-tvdb")
    );

    let apply_episode = post_json(
        router.clone(),
        &format!("/Items/RemoteSearch/Apply/{}", seeded.episode_id),
        &token,
        &json!({
            "Name": "Wheel of Fire Applied",
            "ProviderIds": {
                "Tvdb": "7654321",
                "Tmdb": "112233"
            },
            "ParentIndexNumber": 2,
            "IndexNumber": 3,
            "PremiereDate": "2021-12-23T00:00:00.0000000Z",
            "Overview": "Episode applied from remote search."
        }),
    )
    .await?;
    assert_eq!(apply_episode.status(), StatusCode::NO_CONTENT);
    let episode_id = seeded.episode_id.parse::<EpisodeId>()?;
    let applied_episode = app
        .episode(&actor, episode_id)?
        .context("applied episode")?;
    assert_eq!(applied_episode.title, "Wheel of Fire Applied");
    assert_eq!(
        applied_episode.summary.as_deref(),
        Some("Episode applied from remote search.")
    );
    assert_eq!(applied_episode.episode_number, 3);
    assert_eq!(applied_episode.aired_on.as_deref(), Some("2021-12-23"));
    let updated_series = app
        .series_detail(&actor, series_id)?
        .context("updated series after episode apply")?;
    let containing_season = updated_series
        .seasons
        .iter()
        .find(|season| {
            season
                .episodes
                .iter()
                .any(|episode| episode.id == applied_episode.id)
        })
        .context("applied episode season")?;
    assert_eq!(containing_season.season_number, 2);
    assert!(
        applied_episode
            .external_refs
            .iter()
            .any(|reference| reference.namespace == "Tvdb" && reference.value == "7654321")
    );

    let unmatched_search = post_json(
        router.clone(),
        "/Items/RemoteSearch/Movie",
        &token,
        &json!({
            "SearchInfo": {
                "Name": "Arrival",
                "Year": 1999
            }
        }),
    )
    .await?;
    assert_eq!(unmatched_search.status(), StatusCode::OK);
    let unmatched_body = to_bytes(unmatched_search.into_body(), usize::MAX).await?;
    let unmatched_results: Value = serde_json::from_slice(&unmatched_body)?;
    assert_eq!(unmatched_results.as_array().map(Vec::len), Some(0));

    let unsupported_search = post_json(
        router.clone(),
        "/Items/RemoteSearch/Trailer",
        &token,
        &json!({
            "SearchInfo": {
                "Name": "Arrival",
                "Year": 2016
            }
        }),
    )
    .await?;
    assert_eq!(unsupported_search.status(), StatusCode::OK);
    let unsupported_body = to_bytes(unsupported_search.into_body(), usize::MAX).await?;
    let unsupported_results: Value = serde_json::from_slice(&unsupported_body)?;
    assert_eq!(unsupported_results.as_array().map(Vec::len), Some(0));

    let bad = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Items/not-a-uuid/ExternalIdInfos")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);

    let missing = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Items/{}/ExternalIdInfos", uuid::Uuid::now_v7()))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);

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

async fn post_json(
    router: axum::Router,
    uri: &str,
    token: &str,
    value: &Value,
) -> Result<axum::response::Response> {
    Ok(router
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(uri)
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(value)?))?,
        )
        .await?)
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
