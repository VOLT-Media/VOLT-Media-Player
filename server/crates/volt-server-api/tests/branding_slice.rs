use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{Method, Request, StatusCode};
use serde_json::{Value, json};
use std::{future::Future, sync::Arc};
use tempfile::tempdir;
use tower::ServiceExt;
use volt_server_api::build_router;
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::{App, AppConfig};

fn test_config(root: &std::path::Path) -> AppConfig {
    let mut config = AppConfig::default();
    config.database_path = root.join("volt.sqlite3");
    config.search_data_dir = root.join("search-data");
    config
}

#[tokio::test(flavor = "multi_thread")]
async fn branding_routes_should_return_public_defaults() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        exercise_branding_case(config, expected_engine).await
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
        eprintln!("skipping PostgreSQL branding smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_branding_{}", uuid::Uuid::now_v7().simple());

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

async fn exercise_branding_case(config: AppConfig, expected_engine: DatastoreEngine) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4600,
    ))));

    let configuration = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Branding/Configuration")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(configuration.status(), StatusCode::OK);
    let body = to_bytes(configuration.into_body(), 64 * 1024).await?;
    let json: Value = serde_json::from_slice(&body)?;
    assert_eq!(json["LoginDisclaimer"], Value::Null);
    assert_eq!(json["CustomCss"], Value::Null);
    assert_eq!(json["SplashscreenEnabled"], false);

    for uri in ["/Branding/Css", "/Branding/Css.css"] {
        let css = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri(uri)
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(css.status(), StatusCode::OK);
        assert_eq!(
            css.headers()
                .get(CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some("text/css; charset=utf-8")
        );
        let body = to_bytes(css.into_body(), 64 * 1024).await?;
        assert!(body.is_empty());
    }

    let splashscreen = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Branding/Splashscreen")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(splashscreen.status(), StatusCode::NOT_FOUND);

    let token = owner_access_token(&router).await?;
    let update = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/System/Configuration/Branding")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&json!({
                    "loginDisclaimer": "Welcome to Volt",
                    "customCss": "body { color: #123456; }",
                    "splashscreenEnabled": true
                }))?))?,
        )
        .await?;
    assert_eq!(update.status(), StatusCode::NO_CONTENT);

    let configuration = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Branding/Configuration")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(configuration.status(), StatusCode::OK);
    let body = to_bytes(configuration.into_body(), 64 * 1024).await?;
    let json: Value = serde_json::from_slice(&body)?;
    assert_eq!(json["LoginDisclaimer"], "Welcome to Volt");
    assert_eq!(json["CustomCss"], "body { color: #123456; }");
    assert_eq!(json["SplashscreenEnabled"], true);

    assert!(json.get("SplashscreenLocation").is_none());

    let missing_enabled_splashscreen = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Branding/Splashscreen")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(missing_enabled_splashscreen.status(), StatusCode::NOT_FOUND);

    let unauthenticated_upload = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Branding/Splashscreen")
                .header(CONTENT_TYPE, "image/png")
                .body(Body::from("c3BsYXNoLWltYWdl"))?,
        )
        .await?;
    assert_eq!(unauthenticated_upload.status(), StatusCode::UNAUTHORIZED);

    let invalid_upload = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Branding/Splashscreen")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "text/plain")
                .body(Body::from("c3BsYXNoLWltYWdl"))?,
        )
        .await?;
    assert_eq!(invalid_upload.status(), StatusCode::BAD_REQUEST);

    let upload = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Branding/Splashscreen")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "image/png")
                .body(Body::from("c3BsYXNoLWltYWdl"))?,
        )
        .await?;
    assert_eq!(upload.status(), StatusCode::NO_CONTENT);

    let splashscreen = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Branding/Splashscreen")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(splashscreen.status(), StatusCode::OK);
    assert_eq!(
        splashscreen
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("image/png")
    );
    let body = to_bytes(splashscreen.into_body(), 64 * 1024).await?;
    assert_eq!(&body[..], b"splash-image");

    let delete = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri("/Branding/Splashscreen")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(delete.status(), StatusCode::NO_CONTENT);

    let deleted_splashscreen = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Branding/Splashscreen")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(deleted_splashscreen.status(), StatusCode::NOT_FOUND);

    let css = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Branding/Css.css")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(css.status(), StatusCode::OK);
    let body = to_bytes(css.into_body(), 64 * 1024).await?;
    assert_eq!(&body[..], b"body { color: #123456; }");

    Ok(())
}

async fn owner_access_token(router: &axum::Router) -> Result<String> {
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Startup/User")
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&json!({
                    "Name": "owner",
                    "Password": "secret-password"
                }))?))?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    authenticate_owner(router).await
}

async fn authenticate_owner(router: &axum::Router) -> Result<String> {
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Users/AuthenticateByName")
                .header(CONTENT_TYPE, "application/json")
                .header(
                    AUTHORIZATION,
                    r#"MediaBrowser Client="Jellyfin Web", Device="Firefox", DeviceId="branding", Version="10.10.0""#,
                )
                .body(Body::from(serde_json::to_vec(&json!({
                    "Username": "owner",
                    "Pw": "secret-password"
                }))?))?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 64 * 1024).await?;
    let auth: Value = serde_json::from_slice(&body)?;
    Ok(auth["AccessToken"]
        .as_str()
        .context("missing access token")?
        .to_string())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
