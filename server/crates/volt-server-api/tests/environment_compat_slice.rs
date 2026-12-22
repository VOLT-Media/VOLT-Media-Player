use std::future::Future;
use std::sync::Arc;

use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{Method, Request, StatusCode};
use serde_json::{Value, json};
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

fn router_with_config(config: AppConfig) -> Result<(Arc<App>, axum::Router)> {
    let app = Arc::new(App::new(config)?);
    let router = build_router(app.clone()).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        8096,
    ))));
    Ok((app, router))
}

fn assert_datastore_engine(app: &App, expected_engine: DatastoreEngine) {
    assert_eq!(app.datastore().engine(), expected_engine);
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
    run_postgres_case(
        "volt_api_environment",
        "environment compatibility",
        |config, root| async move { case(config, root, DatastoreEngine::Postgres).await },
    )
    .await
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

fn owner_access_token(app: &App) -> Result<String> {
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    access_token(app, "owner", "environment-compat-owner")
}

fn viewer_access_token(app: &App) -> Result<String> {
    app.create_user(CreateUserCommand {
        username: "viewer".to_string(),
        display_name: "Viewer".to_string(),
        password: "secret-password".to_string(),
        role: AssignableRole::User,
    })?;
    access_token(app, "viewer", "environment-compat-viewer")
}

#[tokio::test(flavor = "multi_thread")]
async fn environment_routes_should_allow_first_time_setup_without_authentication() -> Result<()> {
    run_datastore_case(environment_routes_should_allow_first_time_setup_without_authentication_case)
        .await
}

async fn environment_routes_should_allow_first_time_setup_without_authentication_case(
    config: AppConfig,
    root: std::path::PathBuf,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let media_dir = root.join("media");
    let movies_dir = media_dir.join("Movies");
    std::fs::create_dir_all(&movies_dir)?;
    let (app, router) = router_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);

    let response = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Environment/DirectoryContents?path={}&includeDirectories=true",
                    media_dir.to_string_lossy()
                ))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await?;
    let entries: Value = serde_json::from_slice(&body)?;
    assert_eq!(entries.as_array().map(Vec::len), Some(1));
    assert_eq!(entries[0]["Name"], "Movies");
    assert_eq!(entries[0]["Type"], "Directory");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn environment_routes_should_require_admin_after_setup() -> Result<()> {
    run_datastore_case(environment_routes_should_require_admin_after_setup_case).await
}

async fn environment_routes_should_require_admin_after_setup_case(
    config: AppConfig,
    _root: std::path::PathBuf,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, router) = router_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let viewer_token = viewer_access_token(&app)?;

    let unauthenticated = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Environment/Drives")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);

    let forbidden = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Environment/Drives")
                .header(AUTHORIZATION, format!("Bearer {viewer_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn environment_routes_should_browse_host_paths_for_admins() -> Result<()> {
    run_datastore_case(environment_routes_should_browse_host_paths_for_admins_case).await
}

async fn environment_routes_should_browse_host_paths_for_admins_case(
    config: AppConfig,
    root: std::path::PathBuf,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let media_dir = root.join("media");
    let movies_dir = media_dir.join("Movies");
    let readme_path = media_dir.join("readme.txt");
    std::fs::create_dir_all(&movies_dir)?;
    std::fs::write(&readme_path, "hello")?;
    let (app, router) = router_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let token = owner_access_token(&app)?;

    let contents = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Environment/DirectoryContents?path={}&includeFiles=true&includeDirectories=true",
                    media_dir.to_string_lossy()
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(contents.status(), StatusCode::OK);
    let body = to_bytes(contents.into_body(), usize::MAX).await?;
    let entries: Value = serde_json::from_slice(&body)?;
    assert_eq!(entries.as_array().map(Vec::len), Some(2));
    assert!(
        entries
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| { entry["Name"] == "Movies" && entry["Type"] == "Directory" })
    );
    assert!(
        entries
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| { entry["Name"] == "readme.txt" && entry["Type"] == "File" })
    );

    let parent = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!(
                    "/Environment/ParentPath?path={}",
                    movies_dir.to_string_lossy()
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(parent.status(), StatusCode::OK);
    let body = to_bytes(parent.into_body(), usize::MAX).await?;
    let parent_path: Value = serde_json::from_slice(&body)?;
    assert_eq!(parent_path, media_dir.to_string_lossy().as_ref());

    let unc_parent = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Environment/ParentPath?path=%5C%5Cserver%5Cshare%5Cfolder")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unc_parent.status(), StatusCode::OK);
    let body = to_bytes(unc_parent.into_body(), usize::MAX).await?;
    let unc_parent_path: Value = serde_json::from_slice(&body)?;
    assert_eq!(unc_parent_path.as_str(), Some("\\\\server\\share"));

    let unc_root_parent = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Environment/ParentPath?path=%5C%5Cserver")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unc_root_parent.status(), StatusCode::OK);
    let body = to_bytes(unc_root_parent.into_body(), usize::MAX).await?;
    let unc_root_parent_path: Value = serde_json::from_slice(&body)?;
    assert_eq!(unc_root_parent_path, Value::Null);

    let drives = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Environment/Drives")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(drives.status(), StatusCode::OK);
    let body = to_bytes(drives.into_body(), usize::MAX).await?;
    let drives_body: Value = serde_json::from_slice(&body)?;
    assert!(
        drives_body
            .as_array()
            .is_some_and(|entries| !entries.is_empty())
    );

    let default_browser = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Environment/DefaultDirectoryBrowser")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(default_browser.status(), StatusCode::OK);
    let body = to_bytes(default_browser.into_body(), usize::MAX).await?;
    let default_body: Value = serde_json::from_slice(&body)?;
    assert_eq!(default_body["Path"], Value::Null);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn validate_path_should_check_files_directories_and_writability() -> Result<()> {
    run_datastore_case(validate_path_should_check_files_directories_and_writability_case).await
}

async fn validate_path_should_check_files_directories_and_writability_case(
    config: AppConfig,
    root: std::path::PathBuf,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let media_dir = root.join("media");
    let readme_path = media_dir.join("readme.txt");
    let missing_path = media_dir.join("missing.txt");
    std::fs::create_dir_all(&media_dir)?;
    std::fs::write(&readme_path, "hello")?;
    let (app, router) = router_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let token = owner_access_token(&app)?;

    let unauthenticated_empty_body = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Environment/ValidatePath")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        unauthenticated_empty_body.status(),
        StatusCode::UNAUTHORIZED
    );

    let missing_body = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Environment/ValidatePath")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(missing_body.status(), StatusCode::BAD_REQUEST);

    for body in [
        json!({ "Path": media_dir, "IsFile": false }),
        json!({ "path": readme_path, "isFile": true }),
        json!({ "path": media_dir, "validateWritable": true }),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/Environment/ValidatePath")
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from(serde_json::to_vec(&body)?))?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::NO_CONTENT, "{body}");
    }

    let missing = router
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Environment/ValidatePath")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&json!({
                    "Path": missing_path,
                    "IsFile": true
                }))?))?,
        )
        .await?;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);

    Ok(())
}

async fn run_postgres_case<F, Fut>(schema_prefix: &str, skip_label: &str, run: F) -> Result<()>
where
    F: FnOnce(AppConfig, std::path::PathBuf) -> Fut,
    Fut: Future<Output = Result<()>>,
{
    let Some(raw_url) = std::env::var("VOLT_TEST_POSTGRES_URL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    else {
        eprintln!("skipping PostgreSQL {skip_label} smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("{schema_prefix}_{}", uuid::Uuid::now_v7().simple());

    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&admin_pool)
        .await
        .context("create postgres test schema")?;

    let result: Result<()> = async {
        let temp = tempdir()?;
        let mut config = test_config(temp.path());
        config.datastore_url = Some(postgres_url_with_search_path(&raw_url, &schema)?);
        run(config, temp.path().to_path_buf()).await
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
