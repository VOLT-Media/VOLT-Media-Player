use std::{future::Future, sync::Arc};

use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{Method, Request, StatusCode};
use serde_json::{Value, json};
use tempfile::tempdir;
use tower::ServiceExt;
use volt_server_api::build_router;
use volt_server_core::app::App;
use volt_server_core::config::AppConfig;
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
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

fn owner_access_token(app: &App, device_id: &str) -> Result<String> {
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let auth = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: device_id.to_string(),
            name: "Compat Client".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    Ok(auth.access_token)
}

async fn request(
    router: axum::Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> Result<(StatusCode, String)> {
    let mut builder = Request::builder().method(method).uri(uri);
    let body = if let Some(body) = body {
        builder = builder.header(CONTENT_TYPE, "application/json");
        Body::from(serde_json::to_vec(&body)?)
    } else {
        Body::empty()
    };
    if let Some(token) = token {
        builder = builder.header(AUTHORIZATION, format!("Bearer {token}"));
    }

    let response = router.oneshot(builder.body(body)?).await?;
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await?;
    Ok((status, String::from_utf8(body.to_vec())?))
}

#[tokio::test]
async fn quick_connect_enabled_should_report_false_without_authentication() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        quick_connect_enabled_should_report_false_without_authentication_case(
            config,
            expected_engine,
        )
        .await
    })
    .await
}

async fn quick_connect_enabled_should_report_false_without_authentication_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let router = router(app);

    let (status, body) = request(router, Method::GET, "/QuickConnect/Enabled", None, None).await?;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "false");

    Ok(())
}

#[tokio::test]
async fn quick_connect_disabled_routes_should_return_disabled_status() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        quick_connect_disabled_routes_should_return_disabled_status_case(config, expected_engine)
            .await
    })
    .await
}

async fn quick_connect_disabled_routes_should_return_disabled_status_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let router = router(app);

    for (method, uri, body) in [
        (Method::POST, "/QuickConnect/Initiate", None),
        (Method::GET, "/QuickConnect/Connect?secret=abc123", None),
        (
            Method::POST,
            "/Users/AuthenticateWithQuickConnect",
            Some(json!({ "Secret": "abc123" })),
        ),
        (
            Method::POST,
            "/Users/AuthenticateWithQuickConnect",
            Some(json!({ "secret": "abc123" })),
        ),
    ] {
        let (status, body_text) = request(router.clone(), method, uri, None, body).await?;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri}");
        assert_eq!(body_text, "Quick connect is disabled", "{uri}");
    }

    Ok(())
}

#[tokio::test]
async fn quick_connect_routes_should_validate_required_values() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        quick_connect_routes_should_validate_required_values_case(config, expected_engine).await
    })
    .await
}

async fn quick_connect_routes_should_validate_required_values_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "quick-connect-validation-owner")?;
    let router = router(app);

    let (connect_status, _body) = request(
        router.clone(),
        Method::GET,
        "/QuickConnect/Connect",
        None,
        None,
    )
    .await?;
    assert_eq!(connect_status, StatusCode::BAD_REQUEST);

    let (authorize_status, _body) = request(
        router.clone(),
        Method::POST,
        "/QuickConnect/Authorize",
        Some(&token),
        None,
    )
    .await?;
    assert_eq!(authorize_status, StatusCode::BAD_REQUEST);

    let (auth_status, _body) = request(
        router.clone(),
        Method::POST,
        "/Users/AuthenticateWithQuickConnect",
        None,
        Some(json!({ "Secret": "" })),
    )
    .await?;
    assert_eq!(auth_status, StatusCode::BAD_REQUEST);

    let (camel_auth_status, _body) = request(
        router,
        Method::POST,
        "/Users/AuthenticateWithQuickConnect",
        None,
        Some(json!({ "secret": "" })),
    )
    .await?;
    assert_eq!(camel_auth_status, StatusCode::BAD_REQUEST);

    Ok(())
}

#[tokio::test]
async fn quick_connect_authorize_should_require_authentication_and_remain_disabled() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        quick_connect_authorize_should_require_authentication_and_remain_disabled_case(
            config,
            expected_engine,
        )
        .await
    })
    .await
}

async fn quick_connect_authorize_should_require_authentication_and_remain_disabled_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "quick-connect-owner")?;
    let router = router(app);

    let (unauthenticated, _body) = request(
        router.clone(),
        Method::POST,
        "/QuickConnect/Authorize?code=123456",
        None,
        None,
    )
    .await?;
    assert_eq!(unauthenticated, StatusCode::UNAUTHORIZED);

    let (authenticated, body) = request(
        router,
        Method::POST,
        "/QuickConnect/Authorize?code=123456",
        Some(&token),
        None,
    )
    .await?;
    assert_eq!(authenticated, StatusCode::UNAUTHORIZED);
    assert_eq!(body, "Quick connect is disabled");

    Ok(())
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
        eprintln!("skipping PostgreSQL quick connect smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_quick_connect_{}", uuid::Uuid::now_v7().simple());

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

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
