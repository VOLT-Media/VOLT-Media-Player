use std::{future::Future, sync::Arc};

use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::AUTHORIZATION;
use axum::http::{Method, Request, StatusCode};
use serde_json::Value;
use tempfile::tempdir;
use tower::ServiceExt;
use volt_server_api::build_router;
use volt_server_core::app::App;
use volt_server_core::config::AppConfig;
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
use volt_server_core::library::commands::AddLibraryRoot;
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

fn add_movie_library(app: &App, token: &str, root: &std::path::Path) -> Result<String> {
    let actor = app.authenticate_access_token(token, false)?;
    let library_path = root.join("movies");
    std::fs::create_dir_all(&library_path)?;
    let library = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Films".to_string(),
            path: library_path.display().to_string(),
            collection_type: None,
        },
    )?;
    Ok(library.id.to_string())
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
async fn media_segments_should_require_authentication() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        media_segments_should_require_authentication_case(config, expected_engine).await
    })
    .await
}

async fn media_segments_should_require_authentication_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let router = router(app);

    let (status, _body) = get_json(
        router,
        &format!("/MediaSegments/{}", uuid::Uuid::now_v7()),
        None,
    )
    .await?;

    assert_eq!(status, StatusCode::UNAUTHORIZED);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn media_segments_should_validate_item_and_segment_types() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        media_segments_should_validate_item_and_segment_types_case(config, expected_engine).await
    })
    .await
}

async fn media_segments_should_validate_item_and_segment_types_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "media-segments-validation-owner")?;
    let router = router(app);
    let unknown_id = uuid::Uuid::now_v7();

    let (bad_item_status, _body) =
        get_json(router.clone(), "/MediaSegments/not-a-uuid", Some(&token)).await?;
    assert_eq!(bad_item_status, StatusCode::BAD_REQUEST);

    let (bad_type_status, _body) = get_json(
        router.clone(),
        &format!("/MediaSegments/{unknown_id}?IncludeSegmentTypes=Credits"),
        Some(&token),
    )
    .await?;
    assert_eq!(bad_type_status, StatusCode::BAD_REQUEST);

    let (missing_status, _body) = get_json(
        router,
        &format!("/MediaSegments/{unknown_id}?IncludeSegmentTypes=Intro"),
        Some(&token),
    )
    .await?;
    assert_eq!(missing_status, StatusCode::NOT_FOUND);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn media_segments_should_return_empty_query_result_for_existing_item() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        existing_item_case(config, &root, "media-segments-owner", expected_engine).await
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
        eprintln!("skipping PostgreSQL media segments smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_media_segments_{}", uuid::Uuid::now_v7().simple());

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

async fn existing_item_case(
    config: AppConfig,
    root: &std::path::Path,
    device_id: &str,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, device_id)?;
    let item_id = add_movie_library(&app, &token, root)?;
    let router = router(app);

    assert_empty_segments(router, &token, &item_id).await
}

async fn assert_empty_segments(router: axum::Router, token: &str, item_id: &str) -> Result<()> {
    let (status, body) = get_json(
        router,
        &format!("/MediaSegments/{item_id}?IncludeSegmentTypes=Intro,Outro"),
        Some(token),
    )
    .await?;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["Items"].as_array().map(Vec::len), Some(0));
    assert_eq!(body["TotalRecordCount"], 0);
    assert_eq!(body["StartIndex"], 0);

    Ok(())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}

#[tokio::test(flavor = "multi_thread")]
async fn media_segments_should_return_detected_segments_in_ticks() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        use volt_server_core::media_segments::detect::{DetectedSegment, SegmentType};
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        let token = owner_access_token(&app, "media-segments-detected")?;
        let item_id = add_movie_library(&app, &token, &root)?;
        app.media_segment_service().replace_segments(
            &item_id,
            "test",
            &[
                DetectedSegment { kind: SegmentType::Intro, start_ms: 30_000, end_ms: 75_500 },
                DetectedSegment { kind: SegmentType::Outro, start_ms: 1_250_000, end_ms: 1_320_000 },
            ],
            "test",
        )?;
        let router = router(app);

        let (status, body) = get_json(router.clone(), &format!("/MediaSegments/{item_id}"), Some(&token)).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["TotalRecordCount"], 2);
        let intro = &body["Items"][0];
        assert_eq!(intro["Type"], "Intro");
        assert_eq!(intro["ItemId"], item_id.as_str());
        assert_eq!(intro["StartTicks"], 300_000_000_u64);
        assert_eq!(intro["EndTicks"], 755_000_000_u64);
        assert!(intro["Id"].as_str().is_some_and(|id| !id.is_empty()));
        assert_eq!(body["Items"][1]["Type"], "Outro");

        // Numeric and named filters both work.
        let (status, body) =
            get_json(router.clone(), &format!("/MediaSegments/{item_id}?includeSegmentTypes=4"), Some(&token)).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["TotalRecordCount"], 1);
        assert_eq!(body["Items"][0]["Type"], "Outro");
        let (_, body) =
            get_json(router, &format!("/MediaSegments/{item_id}?IncludeSegmentTypes=Intro"), Some(&token)).await?;
        assert_eq!(body["Items"][0]["Type"], "Intro");
        assert_eq!(body["TotalRecordCount"], 1);
        Ok(())
    })
    .await
}
