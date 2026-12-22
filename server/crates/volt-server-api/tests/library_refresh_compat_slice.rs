use std::{future::Future, sync::Arc};

use anyhow::{Context, Result};
use axum::body::Body;
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{Method, Request, StatusCode};
use tempfile::tempdir;
use tower::ServiceExt;
use volt_model::identity::access::AssignableRole;
use volt_model::library::MetadataEnrichmentState;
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

fn access_token(app: &App, username: &str, client_device_id: &str) -> Result<String> {
    let auth = app.sign_in(SignInCommand {
        username: username.to_string(),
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

fn owner_access_token(app: &App, client_device_id: &str) -> Result<String> {
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    access_token(app, "owner", client_device_id)
}

fn viewer_access_token(app: &App, client_device_id: &str) -> Result<String> {
    app.create_user(CreateUserCommand {
        username: "viewer".to_string(),
        display_name: "Viewer".to_string(),
        password: "secret-password".to_string(),
        role: AssignableRole::User,
    })?;
    access_token(app, "viewer", client_device_id)
}

fn create_media_file(root: &std::path::Path, relative: &str, bytes: &[u8]) -> Result<()> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, bytes)?;
    Ok(())
}

fn add_unscanned_movie_root(
    app: &App,
    token: &str,
    root: &std::path::Path,
) -> Result<volt_model::identity::ids::LibraryId> {
    let actor = app.authenticate_access_token(token, false)?;
    let library_path = root.join("movies");
    create_media_file(&library_path, "Arrival (2016).mp4", b"arrival bytes")?;
    let root = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Films".to_string(),
            path: library_path.display().to_string(),
            collection_type: None,
        },
    )?;
    Ok(root.id)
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

fn movie_metadata_with_imdb_ref() -> ResolvedMovieMetadata {
    ResolvedMovieMetadata {
        title: "Arrival".to_string(),
        sort_title: Some("Arrival".to_string()),
        summary: None,
        release_year: Some(2016),
        poster_url: None,
        runtime_ms: None,
        status: Some("Released".to_string()),
        studio: None,
        genres: Vec::new(),
        language: Some("en".to_string()),
        external_refs: vec![ResolvedExternalRef {
            namespace: "imdb".to_string(),
            value: "tt2543164".to_string(),
        }],
        enrichment_state: MetadataEnrichmentState::SmgEnriched,
        provider: Some("fixture".to_string()),
        enriched_at_ms: 1,
    }
}

fn episode_metadata_with_series_tvdb_ref() -> ResolvedEpisodeMetadata {
    ResolvedEpisodeMetadata {
        series: ResolvedSeriesMetadata {
            title: "Station Eleven".to_string(),
            sort_title: Some("Station Eleven".to_string()),
            summary: None,
            year: Some(2021),
            first_aired_on: None,
            poster_url: None,
            runtime_ms: None,
            status: Some("Continuing".to_string()),
            network: None,
            country: None,
            language: Some("en".to_string()),
            external_refs: vec![ResolvedExternalRef {
                namespace: "tvdb".to_string(),
                value: "121361".to_string(),
            }],
            enrichment_state: MetadataEnrichmentState::SmgEnriched,
            provider: Some("fixture".to_string()),
            enriched_at_ms: 1,
        },
        season_number: 1,
        episode_number: 2,
        absolute_number: None,
        title: "Hawk from a Handsaw".to_string(),
        summary: None,
        runtime_ms: None,
        aired_on: None,
        is_filler: false,
        is_recap: false,
        external_refs: Vec::new(),
        enrichment_state: MetadataEnrichmentState::SmgEnriched,
        provider: Some("fixture".to_string()),
        enriched_at_ms: 1,
    }
}

async fn post_status(router: axum::Router, uri: &str, token: Option<&str>) -> Result<StatusCode> {
    let mut builder = Request::builder().method(Method::POST).uri(uri);
    if let Some(token) = token {
        builder = builder.header(AUTHORIZATION, format!("Bearer {token}"));
    }

    let response = router.oneshot(builder.body(Body::empty())?).await?;
    Ok(response.status())
}

async fn post_json_status(
    router: axum::Router,
    uri: &str,
    token: Option<&str>,
    body: serde_json::Value,
) -> Result<StatusCode> {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(CONTENT_TYPE, "application/json");
    if let Some(token) = token {
        builder = builder.header(AUTHORIZATION, format!("Bearer {token}"));
    }

    let response = router
        .oneshot(builder.body(Body::from(serde_json::to_vec(&body)?))?)
        .await?;
    Ok(response.status())
}

#[tokio::test(flavor = "multi_thread")]
async fn library_refresh_should_require_authentication() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        library_refresh_should_require_authentication_case(config, expected_engine).await
    })
    .await
}

async fn library_refresh_should_require_authentication_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    owner_access_token(&app, "library-refresh-auth-owner")?;
    let router = router(app);

    let status = post_status(router, "/Library/Refresh", None).await?;

    assert_eq!(status, StatusCode::UNAUTHORIZED);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn library_refresh_should_require_admin_actor() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        library_refresh_should_require_admin_actor_case(config, expected_engine).await
    })
    .await
}

async fn library_refresh_should_require_admin_actor_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    owner_access_token(&app, "library-refresh-admin-owner")?;
    let token = viewer_access_token(&app, "library-refresh-viewer")?;
    let router = router(app);

    let status = post_status(router, "/Library/Refresh", Some(&token)).await?;

    assert_eq!(status, StatusCode::FORBIDDEN);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn library_refresh_should_scan_configured_roots() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        library_refresh_case(config, &root, "library-refresh-owner", expected_engine).await
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn library_media_updated_should_accept_authenticated_actor() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        library_media_updated_should_accept_authenticated_actor_case(config, expected_engine).await
    })
    .await
}

async fn library_media_updated_should_accept_authenticated_actor_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    owner_access_token(&app, "library-media-updated-admin-owner")?;
    let viewer_token = viewer_access_token(&app, "library-media-updated-viewer")?;
    let router = router(app);
    let body = serde_json::json!({
        "Updates": [
            {
                "Path": "/tmp/volt-media-updated-viewer.mkv"
            }
        ]
    });

    let unauth_status =
        post_json_status(router.clone(), "/Library/Media/Updated", None, body.clone()).await?;
    assert_eq!(unauth_status, StatusCode::UNAUTHORIZED);

    let viewer_status =
        post_json_status(router, "/Library/Media/Updated", Some(&viewer_token), body).await?;
    assert_eq!(viewer_status, StatusCode::NO_CONTENT);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn library_media_updated_should_authorize_before_parsing_body() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        let token = owner_access_token(&app, "library-media-updated-auth-before-body")?;
        let router = router(app);

        let unauthenticated_response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/Library/Media/Updated")
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from("{not-json"))?,
            )
            .await?;
        assert_eq!(unauthenticated_response.status(), StatusCode::UNAUTHORIZED);

        let authenticated_response = router
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/Library/Media/Updated")
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from("{not-json"))?,
            )
            .await?;
        assert_eq!(authenticated_response.status(), StatusCode::BAD_REQUEST);

        Ok(())
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn library_media_updated_should_scan_matching_root() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        library_media_updated_case(config, &root, expected_engine).await
    })
    .await
}

async fn library_media_updated_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "library-media-updated-owner")?;
    let actor = app.authenticate_access_token(&token, false)?;
    let library_path = root.join("movies");
    let relative_path = "Arrival (2016).mp4";
    create_media_file(&library_path, relative_path, b"arrival bytes")?;
    let media_path = library_path.join(relative_path);
    let root = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Films".to_string(),
            path: library_path.display().to_string(),
            collection_type: None,
        },
    )?;
    assert!(
        app.library_ingest_candidates(&actor, Some(root.id))?
            .is_empty()
    );
    let router = router(app.clone());
    let body = serde_json::json!({
        "Updates": [
            {
                "Path": media_path.display().to_string(),
                "UpdateType": "Modified"
            }
        ]
    });

    let status = post_json_status(router, "/Library/Media/Updated", Some(&token), body).await?;

    assert_eq!(status, StatusCode::NO_CONTENT);
    let candidates = app.library_ingest_candidates(&actor, Some(root.id))?;
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].media_source.relative_path, relative_path);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn library_provider_update_notifications_should_accept_authenticated_requests() -> Result<()>
{
    run_datastore_case(|config, root, expected_engine| async move {
        library_provider_update_notifications_case(config, &root, expected_engine).await
    })
    .await
}

async fn library_provider_update_notifications_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let owner_token = owner_access_token(&app, "library-provider-updates-owner")?;
    let viewer_token = viewer_access_token(&app, "library-provider-updates-viewer")?;
    let owner_actor = app.authenticate_access_token(&owner_token, false)?;
    let movie_library_path = root.join("provider-movie-updates");
    let arrival_path = "Arrival (2016).mp4";
    create_media_file(&movie_library_path, arrival_path, b"arrival bytes")?;
    let movie_library = app.add_library_root(
        &owner_actor,
        AddLibraryRoot {
            name: "Provider Movie Updates".to_string(),
            path: movie_library_path.display().to_string(),
            collection_type: None,
        },
    )?;
    app.scan_library_root(&owner_actor, movie_library.id)?;
    let arrival_candidate = app
        .library_ingest_candidates(&owner_actor, Some(movie_library.id))?
        .into_iter()
        .find(|candidate| candidate.media_source.relative_path == arrival_path)
        .context("arrival candidate after initial scan")?;
    store_library_repository(&app)?
        .resolve_movie_candidate(arrival_candidate.id, &movie_metadata_with_imdb_ref())?;
    let sequel_path = "Arrival Sequel (2025).mp4";
    create_media_file(&movie_library_path, sequel_path, b"sequel bytes")?;
    let movie_candidates_before_update =
        app.library_ingest_candidates(&owner_actor, Some(movie_library.id))?;
    assert_eq!(movie_candidates_before_update.len(), 1);

    let series_library_path = root.join("provider-series-updates");
    let episode_path = "Station Eleven/Season 01/S01E02 - Hawk from a Handsaw.mkv";
    create_media_file(&series_library_path, episode_path, b"episode bytes")?;
    let series_library = app.add_library_root(
        &owner_actor,
        AddLibraryRoot {
            name: "Provider Series Updates".to_string(),
            path: series_library_path.display().to_string(),
            collection_type: None,
        },
    )?;
    app.scan_library_root(&owner_actor, series_library.id)?;
    let episode_candidate = app
        .library_ingest_candidates(&owner_actor, Some(series_library.id))?
        .into_iter()
        .find(|candidate| std::path::Path::new(&candidate.media_source.relative_path) == std::path::Path::new(episode_path))
        .context("episode candidate after initial scan")?;
    store_library_repository(&app)?.resolve_episode_candidate(
        episode_candidate.id,
        &episode_metadata_with_series_tvdb_ref(),
    )?;
    let new_episode_path = "Station Eleven/Season 01/S01E03 - Hurricane.mkv";
    create_media_file(&series_library_path, new_episode_path, b"new episode bytes")?;
    let series_candidates_before_update =
        app.library_ingest_candidates(&owner_actor, Some(series_library.id))?;
    assert_eq!(series_candidates_before_update.len(), 1);

    let router = router(app.clone());

    let unauth_status =
        post_status(router.clone(), "/Library/Series/Added?tvdbId=121361", None).await?;
    assert_eq!(unauth_status, StatusCode::UNAUTHORIZED);

    for uri in [
        "/Library/Series/Added?tvdbId=121361",
        "/Library/Series/Updated?tvdbId=121361",
        "/Library/Movies/Added?tmdbId=19995",
        "/Library/Movies/Updated?imdbId=tt0499549",
    ] {
        let status = post_status(router.clone(), uri, Some(&viewer_token)).await?;
        assert_eq!(status, StatusCode::NO_CONTENT);
    }
    let series_candidates_after_viewer_update =
        app.library_ingest_candidates(&owner_actor, Some(series_library.id))?;
    assert_eq!(series_candidates_after_viewer_update.len(), 1);

    let status = post_status(
        router.clone(),
        "/Library/Series/Updated?tvdbId=121361",
        Some(&owner_token),
    )
    .await?;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let series_candidates_after_update =
        app.library_ingest_candidates(&owner_actor, Some(series_library.id))?;
    assert_eq!(series_candidates_after_update.len(), 2);
    assert!(
        series_candidates_after_update
            .iter()
            .any(|candidate| std::path::Path::new(&candidate.media_source.relative_path) == std::path::Path::new(new_episode_path))
    );

    let status = post_status(
        router,
        "/Library/Movies/Updated?imdbId=tt2543164",
        Some(&owner_token),
    )
    .await?;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let candidates_after_update =
        app.library_ingest_candidates(&owner_actor, Some(movie_library.id))?;
    assert_eq!(candidates_after_update.len(), 2);
    assert!(
        candidates_after_update
            .iter()
            .any(|candidate| candidate.media_source.relative_path == sequel_path)
    );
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
        eprintln!("skipping PostgreSQL library refresh smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_library_refresh_{}", uuid::Uuid::now_v7().simple());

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

async fn library_refresh_case(
    config: AppConfig,
    root: &std::path::Path,
    device_id: &str,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, device_id)?;
    let root_id = add_unscanned_movie_root(&app, &token, root)?;
    let actor = app.authenticate_access_token(&token, false)?;
    assert!(
        app.library_ingest_candidates(&actor, Some(root_id))?
            .is_empty()
    );
    let router = router(app.clone());

    let status = post_status(router, "/Library/Refresh", Some(&token)).await?;

    assert_eq!(status, StatusCode::NO_CONTENT);
    let candidates = app.library_ingest_candidates(&actor, Some(root_id))?;
    assert_eq!(candidates.len(), 1);
    assert_eq!(
        candidates[0].media_source.relative_path,
        "Arrival (2016).mp4"
    );

    Ok(())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
