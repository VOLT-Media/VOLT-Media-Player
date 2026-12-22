use std::{future::Future, sync::Arc};

use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::AUTHORIZATION;
use axum::http::{Method, Request, StatusCode};
use serde_json::Value;
use tempfile::tempdir;
use tower::ServiceExt;
use volt_model::identity::access::AssignableRole;
use volt_server_api::build_router;
use volt_server_core::app::App;
use volt_server_core::config::AppConfig;
use volt_server_core::identity::model::{CreateUserCommand, DeviceRegistration, SignInCommand};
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

fn owner_access_token(app: &App, device_id: &str) -> Result<String> {
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    access_token(app, "owner", device_id)
}

fn viewer_access_token(app: &App, device_id: &str) -> Result<String> {
    app.create_user(CreateUserCommand {
        username: "viewer".to_string(),
        display_name: "Viewer".to_string(),
        password: "secret-password".to_string(),
        role: AssignableRole::User,
    })?;
    access_token(app, "viewer", device_id)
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
        serde_json::from_slice(&body)?
    };
    Ok((status, value))
}

#[tokio::test(flavor = "multi_thread")]
async fn activity_log_should_require_authenticated_admin() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        activity_log_should_require_authenticated_admin_case(config, expected_engine).await
    })
    .await
}

async fn activity_log_should_require_authenticated_admin_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let viewer_token = viewer_access_token(&app, "activity-log-viewer")?;
    let router = router(app);

    let (unauthenticated, _body) =
        get_json(router.clone(), "/System/ActivityLog/Entries", None).await?;
    assert_eq!(unauthenticated, StatusCode::UNAUTHORIZED);

    let (viewer, _body) =
        get_json(router, "/System/ActivityLog/Entries", Some(&viewer_token)).await?;
    assert_eq!(viewer, StatusCode::FORBIDDEN);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn activity_log_should_return_jellyfin_query_result_from_volt_audit_log() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        activity_log_should_return_jellyfin_query_result_from_volt_audit_log_case(
            config,
            expected_engine,
        )
        .await
    })
    .await
}

async fn activity_log_should_return_jellyfin_query_result_from_volt_audit_log_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "activity-log-owner")?;
    let router = router(app);

    let (status, body) = get_json(
        router,
        "/System/ActivityLog/Entries?StartIndex=0&Limit=10",
        Some(&token),
    )
    .await?;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["StartIndex"], 0);
    assert!(body["TotalRecordCount"].as_u64().unwrap_or_default() >= 1);
    let items = body["Items"].as_array().context("activity log items")?;
    let bootstrap = items
        .iter()
        .find(|item| item["Name"] == "bootstrap_owner")
        .context("bootstrap audit entry")?;
    assert_eq!(bootstrap["Type"], "Identity");
    assert_eq!(bootstrap["Severity"], "Information");
    assert!(
        bootstrap["Date"]
            .as_str()
            .is_some_and(|date| date.ends_with('Z'))
    );
    assert_eq!(bootstrap["UserPrimaryImageTag"], Value::Null);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn activity_log_should_support_basic_filters_and_validate_query() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        activity_log_should_support_basic_filters_and_validate_query_case(config, expected_engine)
            .await
    })
    .await
}

async fn activity_log_should_support_basic_filters_and_validate_query_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "activity-log-filter-owner")?;
    let router = router(app);

    let (filtered_status, filtered) = get_json(
        router.clone(),
        "/System/ActivityLog/Entries?Name=bootstrap&Type=Identity&Limit=5",
        Some(&token),
    )
    .await?;
    assert_eq!(filtered_status, StatusCode::OK);
    assert!(filtered["TotalRecordCount"].as_u64().unwrap_or_default() >= 1);
    assert!(
        filtered["Items"]
            .as_array()
            .context("filtered items")?
            .iter()
            .all(|item| item["Name"]
                .as_str()
                .is_some_and(|name| name.contains("bootstrap")))
    );

    let (invalid_limit, _body) = get_json(
        router.clone(),
        "/System/ActivityLog/Entries?Limit=0",
        Some(&token),
    )
    .await?;
    assert_eq!(invalid_limit, StatusCode::BAD_REQUEST);

    let (invalid_date, _body) = get_json(
        router,
        "/System/ActivityLog/Entries?MinDate=not-a-date",
        Some(&token),
    )
    .await?;
    assert_eq!(invalid_date, StatusCode::BAD_REQUEST);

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
        eprintln!("skipping PostgreSQL activity log smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_activity_log_{}", uuid::Uuid::now_v7().simple());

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
