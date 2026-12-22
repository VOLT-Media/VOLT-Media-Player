use std::{future::Future, sync::Arc};

use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CONTENT_LENGTH, CONTENT_TYPE};
use axum::http::{Method, Request, StatusCode};
use serde_json::Value;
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

async fn post_document(
    router: axum::Router,
    token: Option<&str>,
    body: Vec<u8>,
) -> Result<(StatusCode, Vec<u8>)> {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri("/ClientLog/Document")
        .header(CONTENT_TYPE, "text/plain")
        .header(CONTENT_LENGTH, body.len().to_string());
    if let Some(token) = token {
        builder = builder.header(AUTHORIZATION, format!("Bearer {token}"));
    }

    let response = router.oneshot(builder.body(Body::from(body))?).await?;
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await?;
    Ok((status, body.to_vec()))
}

#[tokio::test(flavor = "multi_thread")]
async fn client_log_document_should_require_authentication() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        client_log_document_should_require_authentication_case(config, expected_engine).await
    })
    .await
}

async fn client_log_document_should_require_authentication_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let router = router(app);

    let (status, _body) = post_document(router, None, b"client log".to_vec()).await?;

    assert_eq!(status, StatusCode::UNAUTHORIZED);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn client_log_document_should_write_bounded_text_file() -> Result<()> {
    run_datastore_case(|config, root, expected_engine| async move {
        client_log_document_should_write_bounded_text_file_case(config, &root, expected_engine)
            .await
    })
    .await
}

async fn client_log_document_should_write_bounded_text_file_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "client-log-owner")?;
    let router = router(app);

    let (status, body) =
        post_document(router, Some(&token), b"hello from volt client".to_vec()).await?;

    assert_eq!(status, StatusCode::OK);
    let response: Value = serde_json::from_slice(&body)?;
    let file_name = response["FileName"]
        .as_str()
        .context("client log file name")?;
    assert!(file_name.starts_with("client-log-"));
    assert_eq!(
        std::fs::read_to_string(root.join("client-logs").join(file_name))?,
        "hello from volt client"
    );

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn client_log_document_should_reject_oversized_upload() -> Result<()> {
    run_datastore_case(|config, _root, expected_engine| async move {
        client_log_document_should_reject_oversized_upload_case(config, expected_engine).await
    })
    .await
}

async fn client_log_document_should_reject_oversized_upload_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "client-log-oversized-owner")?;
    let router = router(app);

    let (status, body) = post_document(router, Some(&token), vec![b'x'; 1_000_001]).await?;

    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert!(String::from_utf8(body)?.contains("Payload must be less than"));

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
        eprintln!("skipping PostgreSQL client log smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_client_log_{}", uuid::Uuid::now_v7().simple());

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

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
