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

fn owner_access(app: &App, device_id: &str) -> Result<(String, String)> {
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
    Ok((auth.access_token, auth.viewer.profile.id.to_string()))
}

fn viewer_access(app: &App, device_id: &str) -> Result<(String, String)> {
    let user = app.create_user(CreateUserCommand {
        username: "viewer".to_string(),
        display_name: "Viewer".to_string(),
        password: "secret-password".to_string(),
        role: AssignableRole::User,
    })?;
    let token = access_token(app, "viewer", device_id)?;
    Ok((token, user.id.to_string()))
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
async fn trailers_should_require_authentication() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        trailers_should_require_authentication_case(config, expected_engine).await
    })
    .await
}

async fn trailers_should_require_authentication_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let router = router(app);

    let (status, _body) = get_json(router, "/Trailers", None).await?;

    assert_eq!(status, StatusCode::UNAUTHORIZED);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn trailers_should_return_empty_jellyfin_query_result() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        trailers_empty_query_result_case(config, expected_engine).await
    })
    .await
}

async fn trailers_empty_query_result_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let (token, user_id) = owner_access(&app, "trailers-owner")?;
    let router = router(app);

    let (status, body) = get_json(
        router,
        &format!("/Trailers?userId={user_id}&startIndex=3&limit=10&enableTotalRecordCount=true"),
        Some(&token),
    )
    .await?;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["Items"].as_array().map(Vec::len), Some(0));
    assert_eq!(body["TotalRecordCount"], 0);
    assert_eq!(body["StartIndex"], 3);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn trailers_should_validate_query_and_user_visibility() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        trailers_validate_query_and_user_visibility_case(config, expected_engine).await
    })
    .await
}

async fn trailers_validate_query_and_user_visibility_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let (_owner_token, owner_id) = owner_access(&app, "trailers-owner-validation")?;
    let (viewer_token, _viewer_id) = viewer_access(&app, "trailers-viewer-validation")?;
    let router = router(app);

    let (invalid_start_index, _body) = get_json(
        router.clone(),
        "/Trailers?StartIndex=-1",
        Some(&viewer_token),
    )
    .await?;
    assert_eq!(invalid_start_index, StatusCode::BAD_REQUEST);

    let (invalid_user, _body) = get_json(
        router.clone(),
        "/Trailers?UserId=not-a-user",
        Some(&viewer_token),
    )
    .await?;
    assert_eq!(invalid_user, StatusCode::BAD_REQUEST);

    let (forbidden, _body) = get_json(
        router,
        &format!("/Trailers?UserId={owner_id}"),
        Some(&viewer_token),
    )
    .await?;
    assert_eq!(forbidden, StatusCode::FORBIDDEN);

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
        eprintln!("skipping PostgreSQL trailers compat smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_trailers_compat_{}", uuid::Uuid::now_v7().simple());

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
