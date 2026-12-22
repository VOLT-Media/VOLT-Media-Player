use std::{future::Future, sync::Arc};

use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{Method, Request, StatusCode};
use serde_json::Value;
use tempfile::tempdir;
use tower::ServiceExt;
use volt_model::library::MetadataEnrichmentState;
use volt_server_api::build_router;
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
use volt_server_core::library::persistence::StoreLibraryRepository;
use volt_server_core::library::repository::LibraryRepository;
use volt_server_core::metadata::model::ResolvedMovieMetadata;
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::{App, AppConfig};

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
            client_device_id: "sync-play-compat-owner".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    Ok(auth.access_token)
}

fn add_movie(app: &App, token: &str) -> Result<String> {
    let actor = app.authenticate_access_token(token, false)?;
    let folder = app
        .config()
        .database_path
        .parent()
        .context("test folder")?
        .join(format!("films-{}", uuid::Uuid::now_v7().simple()));
    std::fs::create_dir_all(&folder)?;
    std::fs::write(folder.join("Arrival (2016).mp4"), b"arrival bytes")?;
    let root = app.add_library_root(
        &actor,
        volt_server_core::library::commands::AddLibraryRoot {
            name: "Films".to_string(),
            path: folder.display().to_string(),
            collection_type: None,
        },
    )?;
    app.scan_library_root(&actor, root.id)?;
    let repository = match (
        app.datastore().sqlite_services(),
        app.datastore().postgres_services(),
    ) {
        (Some(sqlite), _) => StoreLibraryRepository::new(sqlite.datastore()),
        (None, Some(postgres)) => StoreLibraryRepository::new(postgres.datastore()),
        (None, None) => anyhow::bail!("app datastore is not configured"),
    };
    let candidate = app
        .library_ingest_candidates(&actor, Some(root.id))?
        .into_iter()
        .next()
        .context("movie candidate after scan")?;
    repository.resolve_movie_candidate(
        candidate.id,
        &ResolvedMovieMetadata {
            title: "Arrival".to_string(),
            sort_title: None,
            summary: None,
            release_year: Some(2016),
            poster_url: None,
            runtime_ms: Some(6_900_000),
            status: None,
            studio: None,
            genres: Vec::new(),
            language: None,
            external_refs: Vec::new(),
            enrichment_state: MetadataEnrichmentState::SmgEnriched,
            provider: Some("test".to_string()),
            enriched_at_ms: 1,
        },
    )?;
    let movie = repository
        .list_movies(&[root.id])?
        .into_iter()
        .next()
        .context("resolved movie")?;
    Ok(movie.id.to_string())
}

#[tokio::test(flavor = "multi_thread")]
async fn sync_play_read_routes_should_match_empty_group_state() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        sync_play_read_routes_case(config, expected_engine).await
    })
    .await
}

async fn run_datastore_case<F, Fut>(case: F) -> Result<()>
where
    F: Fn(AppConfig, DatastoreEngine) -> Fut + Copy,
    Fut: Future<Output = Result<()>>,
{
    let temp = tempdir()?;
    case(test_config(temp.path()), DatastoreEngine::Sqlite).await?;
    run_postgres_case(case).await
}

async fn run_postgres_case<F, Fut>(case: F) -> Result<()>
where
    F: FnOnce(AppConfig, DatastoreEngine) -> Fut,
    Fut: Future<Output = Result<()>>,
{
    let Some(raw_url) = std::env::var("VOLT_TEST_POSTGRES_URL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    else {
        eprintln!("skipping PostgreSQL sync play compat smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_sync_play_{}", uuid::Uuid::now_v7().simple());

    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&admin_pool)
        .await
        .context("create postgres test schema")?;

    let result: Result<()> = async {
        let temp = tempdir()?;
        let mut config = test_config(temp.path());
        config.datastore_url = Some(postgres_url_with_search_path(&raw_url, &schema)?);
        case(config, DatastoreEngine::Postgres).await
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

async fn sync_play_read_routes_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app)?;
    let router = build_router(app.clone()).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4606,
    ))));

    let unauthenticated = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/SyncPlay/List")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);

    let groups = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/SyncPlay/List")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(groups.status(), StatusCode::OK);
    let body = to_bytes(groups.into_body(), 64 * 1024).await?;
    let groups: Value = serde_json::from_slice(&body)?;
    assert_eq!(groups.as_array().map(Vec::len), Some(0));

    let missing_group = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/SyncPlay/00000000-0000-0000-0000-000000000000")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(missing_group.status(), StatusCode::NOT_FOUND);

    let invalid_group = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/SyncPlay/not-a-guid")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(invalid_group.status(), StatusCode::BAD_REQUEST);

    let unauthenticated_command = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/SyncPlay/Pause")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unauthenticated_command.status(), StatusCode::UNAUTHORIZED);

    let unauthenticated_create_malformed_body = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/SyncPlay/New")
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from("{"))?,
        )
        .await?;
    assert_eq!(
        unauthenticated_create_malformed_body.status(),
        StatusCode::UNAUTHORIZED
    );

    let unauthenticated_required_command_malformed_body = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/SyncPlay/Join")
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from("{"))?,
        )
        .await?;
    assert_eq!(
        unauthenticated_required_command_malformed_body.status(),
        StatusCode::UNAUTHORIZED
    );

    let create_group = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/SyncPlay/New")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&serde_json::json!({
                    "GroupName": "Living Room"
                }))?))?,
        )
        .await?;
    assert_eq!(create_group.status(), StatusCode::OK);
    let body = to_bytes(create_group.into_body(), 64 * 1024).await?;
    let group: Value = serde_json::from_slice(&body)?;
    assert_eq!(group["GroupName"], "Living Room");
    assert_eq!(group["State"], "Idle");
    assert!(
        group["GroupId"]
            .as_str()
            .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
    );
    // The creator is the group's first member.
    assert_eq!(group["Participants"].as_array().map(Vec::len), Some(1));
    assert!(group["LastUpdatedAt"].as_str().is_some());

    let missing_create_body = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/SyncPlay/New")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(missing_create_body.status(), StatusCode::BAD_REQUEST);

    let malformed_create_body = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/SyncPlay/New")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from("{"))?,
        )
        .await?;
    assert_eq!(malformed_create_body.status(), StatusCode::BAD_REQUEST);

    let empty_name_group = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/SyncPlay/New")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from("{}"))?,
        )
        .await?;
    assert_eq!(empty_name_group.status(), StatusCode::OK);
    let body = to_bytes(empty_name_group.into_body(), 64 * 1024).await?;
    let group: Value = serde_json::from_slice(&body)?;
    assert!(group["GroupName"].as_str().is_some_and(|name| name.ends_with("'s group")));

    // An empty body is valid JSON but misses what these commands need.
    for (path, expected) in [
        ("/SyncPlay/Join", StatusCode::BAD_REQUEST),
        ("/SyncPlay/SetNewQueue", StatusCode::BAD_REQUEST),
        ("/SyncPlay/SetPlaylistItem", StatusCode::BAD_REQUEST),
        ("/SyncPlay/RemoveFromPlaylist", StatusCode::NO_CONTENT),
        ("/SyncPlay/MovePlaylistItem", StatusCode::BAD_REQUEST),
        ("/SyncPlay/Queue", StatusCode::BAD_REQUEST),
        ("/SyncPlay/Seek", StatusCode::BAD_REQUEST),
        ("/SyncPlay/Buffering", StatusCode::NO_CONTENT),
        ("/SyncPlay/Ready", StatusCode::NO_CONTENT),
        ("/SyncPlay/SetIgnoreWait", StatusCode::NO_CONTENT),
        ("/SyncPlay/NextItem", StatusCode::NO_CONTENT),
        ("/SyncPlay/PreviousItem", StatusCode::NO_CONTENT),
        ("/SyncPlay/SetRepeatMode", StatusCode::NO_CONTENT),
        ("/SyncPlay/SetShuffleMode", StatusCode::NO_CONTENT),
        ("/SyncPlay/Ping", StatusCode::NO_CONTENT),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(path)
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from("{}"))?,
            )
            .await?;
        assert_eq!(response.status(), expected, "{path}");
    }

    // A queue, then the group is listed with it. Titles nobody has are refused.
    let movie_id = add_movie(&app, &token)?;
    for (item_id, expected) in [
        (uuid::Uuid::from_u128(1).to_string(), StatusCode::NOT_FOUND),
        (movie_id, StatusCode::NO_CONTENT),
    ] {
        let queue = serde_json::json!({
            "PlayingQueue": [item_id],
            "PlayingItemPosition": 0,
            "StartPositionTicks": 0,
        });
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/SyncPlay/SetNewQueue")
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from(queue.to_string()))?,
            )
            .await?;
        assert_eq!(response.status(), expected, "{item_id}");
    }
    let groups = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/SyncPlay/List")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    let body = to_bytes(groups.into_body(), 64 * 1024).await?;
    let groups: Value = serde_json::from_slice(&body)?;
    // Creating the second group left the first, which then closed.
    assert_eq!(groups.as_array().map(Vec::len), Some(1));
    assert_eq!(groups[0]["State"], "Waiting");

    for path in [
        "/SyncPlay/Join",
        "/SyncPlay/SetNewQueue",
        "/SyncPlay/SetPlaylistItem",
        "/SyncPlay/RemoveFromPlaylist",
        "/SyncPlay/MovePlaylistItem",
        "/SyncPlay/Queue",
        "/SyncPlay/Seek",
        "/SyncPlay/Buffering",
        "/SyncPlay/Ready",
        "/SyncPlay/SetIgnoreWait",
        "/SyncPlay/NextItem",
        "/SyncPlay/PreviousItem",
        "/SyncPlay/SetRepeatMode",
        "/SyncPlay/SetShuffleMode",
        "/SyncPlay/Ping",
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(path)
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path}");
    }

    let malformed_required_command = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/SyncPlay/Join")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from("{"))?,
        )
        .await?;
    assert_eq!(malformed_required_command.status(), StatusCode::BAD_REQUEST);

    for path in [
        "/SyncPlay/Leave",
        "/SyncPlay/Unpause",
        "/SyncPlay/Pause",
        "/SyncPlay/Stop",
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(path)
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::NO_CONTENT, "{path}");
    }

    Ok(())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
