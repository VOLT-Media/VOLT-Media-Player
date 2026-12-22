use std::{future::Future, sync::Arc};

use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::AUTHORIZATION;
use axum::http::{Method, Request, StatusCode};
use serde_json::Value;
use tempfile::tempdir;
use tower::ServiceExt;
use volt_model::library::{MediaSourceTechnicalDetails, MetadataEnrichmentState};
use volt_server_api::build_router;
use volt_server_core::app::App;
use volt_server_core::config::AppConfig;
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::library::persistence::StoreLibraryRepository;
use volt_server_core::library::repository::LibraryRepository;
use volt_server_core::metadata::model::ResolvedMovieMetadata;
use volt_server_core::persistence::datastore::DatastoreEngine;

fn test_config(root: &std::path::Path) -> AppConfig {
    let mut config = AppConfig::default();
    config.database_path = root.join("volt.sqlite3");
    config.search_data_dir = root.join("search-data");
    config
}

fn owner_access_token(app: &App) -> Result<String> {
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let auth = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "item-facets-compat-test".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    Ok(auth.access_token)
}

fn router(app: Arc<App>) -> axum::Router {
    build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        8096,
    ))))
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

fn movie_metadata(
    title: &str,
    release_year: u16,
    studio: &str,
    genres: &[&str],
) -> ResolvedMovieMetadata {
    ResolvedMovieMetadata {
        title: title.to_string(),
        sort_title: None,
        summary: None,
        release_year: Some(release_year),
        poster_url: None,
        runtime_ms: None,
        status: None,
        studio: Some(studio.to_string()),
        genres: genres.iter().map(|genre| genre.to_string()).collect(),
        language: None,
        external_refs: Vec::new(),
        enrichment_state: MetadataEnrichmentState::LocalFallback,
        provider: None,
        enriched_at_ms: 0,
    }
}

fn seed_studio_catalog(app: &Arc<App>, token: &str, root: &std::path::Path) -> Result<String> {
    let actor = app.authenticate_access_token(token, false)?;
    let library_path = root.join("movies");
    create_media_file(&library_path, "Arrival (2016).mp4", b"arrival video bytes")?;
    create_media_file(&library_path, "Dune (2021).mp4", b"dune video bytes")?;
    create_media_file(
        &library_path,
        "Interstellar (2014).mp4",
        b"interstellar video bytes",
    )?;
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
    for candidate in repository.list_ingest_candidates(Some(library.id))? {
        repository.apply_probe_success(candidate.source.id, &stub_technical_details())?;
        let metadata = if candidate.source.display_name.contains("Dune") {
            movie_metadata("Dune", 2021, "Legendary Pictures", &["Science Fiction"])
        } else if candidate.source.display_name.contains("Interstellar") {
            movie_metadata(
                "Interstellar",
                2014,
                "Paramount",
                &["Science Fiction", "Drama"],
            )
        } else {
            movie_metadata("Arrival", 2016, "Paramount", &["Drama"])
        };
        repository.resolve_movie_candidate(candidate.candidate.id, &metadata)?;
    }
    Ok(library.id.to_string())
}

fn seed_secondary_catalog(app: &Arc<App>, token: &str, root: &std::path::Path) -> Result<String> {
    let actor = app.authenticate_access_token(token, false)?;
    let library_path = root.join("comedies");
    create_media_file(
        &library_path,
        "The Farewell (2019).mp4",
        b"farewell video bytes",
    )?;
    let library = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Comedies".to_string(),
            path: library_path.display().to_string(),
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, library.id)?;

    let repository = store_library_repository(app)?;
    for candidate in repository.list_ingest_candidates(Some(library.id))? {
        repository.apply_probe_success(candidate.source.id, &stub_technical_details())?;
        let metadata = movie_metadata("The Farewell", 2019, "A24", &["Comedy"]);
        repository.resolve_movie_candidate(candidate.candidate.id, &metadata)?;
    }
    Ok(library.id.to_string())
}

fn seed_slug_genre_catalog(app: &Arc<App>, token: &str, root: &std::path::Path) -> Result<()> {
    let actor = app.authenticate_access_token(token, false)?;
    let library_path = root.join("slug-genres");
    create_media_file(&library_path, "Soul (2020).mp4", b"soul video bytes")?;
    let library = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Slug Genres".to_string(),
            path: library_path.display().to_string(),
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, library.id)?;

    let repository = store_library_repository(app)?;
    for candidate in repository.list_ingest_candidates(Some(library.id))? {
        repository.apply_probe_success(candidate.source.id, &stub_technical_details())?;
        let metadata = movie_metadata("Soul", 2020, "Pixar", &["R&B"]);
        repository.resolve_movie_candidate(candidate.candidate.id, &metadata)?;
    }
    Ok(())
}

async fn get_json(
    router: axum::Router,
    uri: &str,
    token: Option<&str>,
) -> Result<(StatusCode, Value)> {
    let mut builder = Request::builder().method(Method::GET).uri(uri);
    if let Some(token) = token {
        builder = builder.header(AUTHORIZATION, format!("Bearer {token}"));
    }

    let response = router.oneshot(builder.body(Body::empty())?).await?;
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await?;
    let value = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&body).into_owned()))
    };
    Ok((status, value))
}

#[tokio::test(flavor = "multi_thread")]
async fn item_facets_should_require_authentication() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        item_facets_should_require_authentication_case(config, expected_engine).await
    })
    .await
}

async fn item_facets_should_require_authentication_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        8096,
    ))));

    let response = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Genres")
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn item_facets_should_return_empty_results_for_unsupported_families() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        item_facets_should_return_empty_results_for_unsupported_families_case(
            config,
            expected_engine,
        )
        .await
    })
    .await
}

async fn item_facets_should_return_empty_results_for_unsupported_families_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app)?;
    let router = router(app);

    for uri in [
        "/Artists?Limit=10",
        "/Artists/AlbumArtists?Limit=10",
        "/Persons?Limit=10",
    ] {
        let (status, result) = get_json(router.clone(), uri, Some(&token)).await?;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert_eq!(result["Items"].as_array().map(Vec::len), Some(0), "{uri}");
        assert_eq!(result["TotalRecordCount"], 0, "{uri}");
        assert_eq!(result["StartIndex"], 0, "{uri}");
    }

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn item_facets_should_return_catalog_studios() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        studio_facets_case(config, &root, expected_engine).await
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn item_facets_should_reject_invalid_user_id() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        item_facets_should_reject_invalid_user_id_case(config, expected_engine).await
    })
    .await
}

async fn item_facets_should_reject_invalid_user_id_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app)?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        8096,
    ))));

    let response = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Artists?UserId=not-a-user-id")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn named_item_facets_should_return_catalog_studio() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        named_item_facets_should_return_catalog_studio_case(config, &root, expected_engine).await
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn named_genres_should_resolve_jellyfin_slug_character() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        named_genres_should_resolve_jellyfin_slug_character_case(config, &root, expected_engine)
            .await
    })
    .await
}

async fn named_genres_should_resolve_jellyfin_slug_character_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app)?;
    seed_slug_genre_catalog(&app, &token, root)?;
    let router = router(app);

    let (genre_status, genre_body) = get_json(router.clone(), "/Genres/R-B", Some(&token)).await?;
    assert_eq!(genre_status, StatusCode::OK);
    assert_eq!(genre_body["Name"], "R&B");
    assert_eq!(genre_body["Type"], "Genre");

    let (music_genre_status, music_genre_body) =
        get_json(router, "/MusicGenres/R-B", Some(&token)).await?;
    assert_eq!(music_genre_status, StatusCode::OK);
    assert_eq!(music_genre_body["Name"], "R&B");
    assert_eq!(music_genre_body["Type"], "MusicGenre");

    Ok(())
}

async fn named_item_facets_should_return_catalog_studio_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app)?;
    seed_studio_catalog(&app, &token, root)?;
    let router = router(app);

    let (status, body) = get_json(router.clone(), "/Studios/paramount", Some(&token)).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["Name"], "Paramount");
    assert_eq!(body["Type"], "Studio");
    assert_eq!(body["IsFolder"], true);

    let (missing_status, _body) =
        get_json(router.clone(), "/Studios/Missing", Some(&token)).await?;
    assert_eq!(missing_status, StatusCode::NOT_FOUND);

    let (genre_status, genre_body) =
        get_json(router.clone(), "/Genres/drama", Some(&token)).await?;
    assert_eq!(genre_status, StatusCode::OK);
    assert_eq!(genre_body["Name"], "Drama");
    assert_eq!(genre_body["Type"], "Genre");

    let (missing_genre_status, missing_genre_body) =
        get_json(router.clone(), "/Genres/Missing", Some(&token)).await?;
    assert_eq!(missing_genre_status, StatusCode::OK);
    assert_eq!(missing_genre_body["Name"], "Missing");
    assert_eq!(missing_genre_body["Type"], "Genre");

    let (missing_music_genre_status, _body) =
        get_json(router.clone(), "/MusicGenres/Missing", Some(&token)).await?;
    assert_eq!(missing_music_genre_status, StatusCode::NOT_FOUND);

    let (unsupported_status, _body) = get_json(router, "/Persons/Director", Some(&token)).await?;
    assert_eq!(unsupported_status, StatusCode::NOT_FOUND);

    Ok(())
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
        eprintln!("skipping PostgreSQL item facets smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url).await?;
    let schema = format!("volt_api_item_facets_{}", uuid::Uuid::now_v7().simple());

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

async fn studio_facets_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app)?;
    let primary_root_id = seed_studio_catalog(&app, &token, root)?;
    let router = router(Arc::clone(&app));

    assert_studio_facets(router.clone(), &token).await?;
    let secondary_root_id = seed_secondary_catalog(&app, &token, root)?;
    assert_parent_filtered_facets(router, &token, &primary_root_id, &secondary_root_id).await
}

async fn assert_studio_facets(router: axum::Router, token: &str) -> Result<()> {
    let (status, body) =
        get_json(router.clone(), "/Studios?StartIndex=0&Limit=1", Some(token)).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["TotalRecordCount"], 2);
    assert_eq!(body["Items"].as_array().map(Vec::len), Some(1));
    assert_eq!(body["Items"][0]["Name"], "Legendary Pictures");
    assert_eq!(body["Items"][0]["Type"], "Studio");
    assert_eq!(body["Items"][0]["IsFolder"], true);
    assert!(body["Items"][0]["PremiereDate"].is_null());
    assert_eq!(body["Items"][0].get("RunTimeTicks"), None);
    assert!(
        body["Items"][0]["ImageTags"]
            .as_object()
            .is_some_and(serde_json::Map::is_empty)
    );
    assert_eq!(
        body["Items"][0]["BackdropImageTags"]
            .as_array()
            .map(Vec::len),
        Some(0)
    );
    assert!(
        body["Items"][0]["ProviderIds"]
            .as_object()
            .is_some_and(serde_json::Map::is_empty)
    );
    assert!(body["Items"][0]["OriginalTitle"].is_null());
    assert_eq!(
        body["Items"][0]["ExternalUrls"].as_array().map(Vec::len),
        Some(0)
    );
    assert_eq!(body["Items"][0]["People"].as_array().map(Vec::len), Some(0));
    assert!(
        body["Items"][0]["ImageBlurHashes"]
            .as_object()
            .is_some_and(serde_json::Map::is_empty)
    );

    let (search_status, search_body) =
        get_json(router.clone(), "/Studios?SearchTerm=mount", Some(token)).await?;
    assert_eq!(search_status, StatusCode::OK);
    assert_eq!(search_body["TotalRecordCount"], 1);
    assert_eq!(search_body["Items"][0]["Name"], "Paramount");

    let (descending_status, descending_body) = get_json(
        router.clone(),
        "/Studios?sortOrder=Descending&limit=1",
        Some(token),
    )
    .await?;
    assert_eq!(descending_status, StatusCode::OK);
    assert_eq!(descending_body["TotalRecordCount"], 2);
    assert_eq!(descending_body["Items"].as_array().map(Vec::len), Some(1));
    assert_eq!(descending_body["Items"][0]["Name"], "Paramount");

    let (prefix_status, prefix_body) =
        get_json(router.clone(), "/Studios?NameStartsWith=par", Some(token)).await?;
    assert_eq!(prefix_status, StatusCode::OK);
    assert_eq!(prefix_body["TotalRecordCount"], 1);
    assert_eq!(prefix_body["Items"][0]["Name"], "Paramount");

    let (named_status, named_body) =
        get_json(router.clone(), "/Studios/Paramount", Some(token)).await?;
    assert_eq!(named_status, StatusCode::OK);
    assert_eq!(named_body["Name"], "Paramount");
    assert_eq!(named_body["Id"], "Paramount");
    assert!(named_body["PremiereDate"].is_null());
    assert!(
        named_body["ProviderIds"]
            .as_object()
            .is_some_and(serde_json::Map::is_empty)
    );
    assert!(named_body["OriginalTitle"].is_null());
    assert_eq!(named_body["ExternalUrls"].as_array().map(Vec::len), Some(0));

    let (genre_status, genre_body) =
        get_json(router.clone(), "/Genres?StartIndex=0&Limit=1", Some(token)).await?;
    assert_eq!(genre_status, StatusCode::OK);
    assert_eq!(genre_body["TotalRecordCount"], 2);
    assert_eq!(genre_body["Items"].as_array().map(Vec::len), Some(1));
    assert_eq!(genre_body["Items"][0]["Name"], "Drama");
    assert_eq!(genre_body["Items"][0]["Type"], "Genre");
    assert_eq!(genre_body["Items"][0]["IsFolder"], true);

    let (uncounted_genre_status, uncounted_genre_body) = get_json(
        router.clone(),
        "/Genres?Limit=1&EnableTotalRecordCount=false",
        Some(token),
    )
    .await?;
    assert_eq!(uncounted_genre_status, StatusCode::OK);
    assert_eq!(uncounted_genre_body["TotalRecordCount"], 0);
    assert_eq!(
        uncounted_genre_body["Items"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(uncounted_genre_body["Items"][0]["Name"], "Drama");

    let (camel_case_genre_status, camel_case_genre_body) = get_json(
        router.clone(),
        "/Genres?searchTerm=science&enableTotalRecordCount=false&limit=1",
        Some(token),
    )
    .await?;
    assert_eq!(camel_case_genre_status, StatusCode::OK);
    assert_eq!(camel_case_genre_body["TotalRecordCount"], 0);
    assert_eq!(
        camel_case_genre_body["Items"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(camel_case_genre_body["Items"][0]["Name"], "Science Fiction");

    let (search_genre_status, search_genre_body) =
        get_json(router.clone(), "/Genres?SearchTerm=science", Some(token)).await?;
    assert_eq!(search_genre_status, StatusCode::OK);
    assert_eq!(search_genre_body["TotalRecordCount"], 1);
    assert_eq!(search_genre_body["Items"][0]["Name"], "Science Fiction");

    let (floor_genre_status, floor_genre_body) = get_json(
        router.clone(),
        "/Genres?NameStartsWithOrGreater=science",
        Some(token),
    )
    .await?;
    assert_eq!(floor_genre_status, StatusCode::OK);
    assert_eq!(floor_genre_body["TotalRecordCount"], 1);
    assert_eq!(floor_genre_body["Items"][0]["Name"], "Science Fiction");

    let (named_genre_status, named_genre_body) =
        get_json(router.clone(), "/Genres/Science%20Fiction", Some(token)).await?;
    assert_eq!(named_genre_status, StatusCode::OK);
    assert_eq!(named_genre_body["Name"], "Science Fiction");
    assert_eq!(named_genre_body["Id"], "Science Fiction");

    let (music_genre_status, music_genre_body) = get_json(
        router.clone(),
        "/MusicGenres?StartIndex=0&Limit=1",
        Some(token),
    )
    .await?;
    assert_eq!(music_genre_status, StatusCode::OK);
    assert_eq!(music_genre_body["TotalRecordCount"], 2);
    assert_eq!(music_genre_body["Items"].as_array().map(Vec::len), Some(1));
    assert_eq!(music_genre_body["Items"][0]["Name"], "Drama");
    assert_eq!(music_genre_body["Items"][0]["Type"], "MusicGenre");

    let (search_music_genre_status, search_music_genre_body) = get_json(
        router.clone(),
        "/MusicGenres?SearchTerm=science",
        Some(token),
    )
    .await?;
    assert_eq!(search_music_genre_status, StatusCode::OK);
    assert_eq!(search_music_genre_body["TotalRecordCount"], 1);
    assert_eq!(
        search_music_genre_body["Items"][0]["Name"],
        "Science Fiction"
    );

    let (ceiling_music_genre_status, ceiling_music_genre_body) = get_json(
        router.clone(),
        "/MusicGenres?NameLessThan=science",
        Some(token),
    )
    .await?;
    assert_eq!(ceiling_music_genre_status, StatusCode::OK);
    assert_eq!(ceiling_music_genre_body["TotalRecordCount"], 1);
    assert_eq!(ceiling_music_genre_body["Items"][0]["Name"], "Drama");
    assert_eq!(ceiling_music_genre_body["Items"][0]["Type"], "MusicGenre");

    let (named_music_genre_status, named_music_genre_body) =
        get_json(router, "/MusicGenres/Science%20Fiction", Some(token)).await?;
    assert_eq!(named_music_genre_status, StatusCode::OK);
    assert_eq!(named_music_genre_body["Name"], "Science Fiction");
    assert_eq!(named_music_genre_body["Type"], "MusicGenre");

    Ok(())
}

async fn assert_parent_filtered_facets(
    router: axum::Router,
    token: &str,
    primary_root_id: &str,
    secondary_root_id: &str,
) -> Result<()> {
    let (primary_genres_status, primary_genres_body) = get_json(
        router.clone(),
        &format!("/Genres?ParentId={primary_root_id}"),
        Some(token),
    )
    .await?;
    assert_eq!(primary_genres_status, StatusCode::OK);
    assert_eq!(primary_genres_body["TotalRecordCount"], 2);
    assert_eq!(primary_genres_body["Items"][0]["Name"], "Drama");
    assert_eq!(primary_genres_body["Items"][1]["Name"], "Science Fiction");

    let (secondary_studios_status, secondary_studios_body) = get_json(
        router.clone(),
        &format!("/Studios?ParentId={secondary_root_id}"),
        Some(token),
    )
    .await?;
    assert_eq!(secondary_studios_status, StatusCode::OK);
    assert_eq!(secondary_studios_body["TotalRecordCount"], 1);
    assert_eq!(secondary_studios_body["Items"][0]["Name"], "A24");

    let (secondary_music_genres_status, secondary_music_genres_body) = get_json(
        router.clone(),
        &format!("/MusicGenres?ParentId={secondary_root_id}"),
        Some(token),
    )
    .await?;
    assert_eq!(secondary_music_genres_status, StatusCode::OK);
    assert_eq!(secondary_music_genres_body["TotalRecordCount"], 1);
    assert_eq!(secondary_music_genres_body["Items"][0]["Name"], "Comedy");
    assert_eq!(
        secondary_music_genres_body["Items"][0]["Type"],
        "MusicGenre"
    );

    let (invalid_parent_status, _body) =
        get_json(router, "/Genres?ParentId=not-a-guid", Some(token)).await?;
    assert_eq!(invalid_parent_status, StatusCode::BAD_REQUEST);

    Ok(())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
