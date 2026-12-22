use std::{future::Future, sync::Arc};

use anyhow::{Context, Result};
use axum::Router;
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
    access_token(app, "owner", "plugins-compat-owner")
}

fn viewer_access_token(app: &App) -> Result<String> {
    app.create_user(CreateUserCommand {
        username: "viewer".to_string(),
        display_name: "Viewer".to_string(),
        password: "secret-password".to_string(),
        role: AssignableRole::User,
    })?;
    access_token(app, "viewer", "plugins-compat-viewer")
}

#[tokio::test(flavor = "multi_thread")]
async fn plugin_discovery_should_require_elevation() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        plugin_discovery_should_require_elevation_case(config, expected_engine).await
    })
    .await
}

async fn plugin_discovery_should_require_elevation_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let viewer_token = viewer_access_token(&app)?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        8096,
    ))));

    let unauthenticated = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Plugins")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);

    let forbidden = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Plugins")
                .header(AUTHORIZATION, format!("Bearer {viewer_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn plugin_discovery_should_return_registered_plugins_and_empty_packages() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        plugin_discovery_should_return_registered_plugins_and_empty_packages_case(
            config,
            expected_engine,
        )
        .await
    })
    .await
}

async fn plugin_discovery_should_return_registered_plugins_and_empty_packages_case(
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

    assert_registered_plugin_list(&router, &token).await?;
    assert_registered_plugin_manifest(&router, &token).await?;

    for uri in ["/Packages", "/Repositories"] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri(uri)
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::OK, "{uri}");
        let body = to_bytes(response.into_body(), usize::MAX).await?;
        let result: Value = serde_json::from_slice(&body)?;
        assert_eq!(result.as_array().map(Vec::len), Some(0), "{uri}");
    }

    let cancel_installation = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri("/Packages/Installing/00000000-0000-0000-0000-000000000000")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(cancel_installation.status(), StatusCode::NO_CONTENT);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn plugin_control_routes_should_return_not_found_for_missing_plugins() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        plugin_control_routes_should_return_not_found_for_missing_plugins_case(
            config,
            expected_engine,
        )
        .await
    })
    .await
}

async fn plugin_control_routes_should_return_not_found_for_missing_plugins_case(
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

    for (method, uri) in [
        (
            Method::GET,
            "/Plugins/00000000-0000-0000-0000-000000000000/Configuration",
        ),
        (
            Method::POST,
            "/Plugins/00000000-0000-0000-0000-000000000000/Configuration",
        ),
        (
            Method::POST,
            "/Plugins/00000000-0000-0000-0000-000000000000/Manifest",
        ),
        (
            Method::POST,
            "/Plugins/00000000-0000-0000-0000-000000000000/1.0.0.0/Enable",
        ),
        (
            Method::POST,
            "/Plugins/00000000-0000-0000-0000-000000000000/1.0.0.0/Disable",
        ),
        (
            Method::DELETE,
            "/Plugins/00000000-0000-0000-0000-000000000000/1.0.0.0",
        ),
        (
            Method::DELETE,
            "/Plugins/00000000-0000-0000-0000-000000000000",
        ),
        (Method::GET, "/Packages/MissingPlugin"),
        (Method::POST, "/Packages/Installed/MissingPlugin"),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(method.clone())
                    .uri(uri)
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{method} {uri}");
    }

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn repository_updates_should_replace_plugin_repositories() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        repository_update_case(config, expected_engine).await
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
        eprintln!("skipping PostgreSQL plugin repository smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url).await?;
    let schema = format!("volt_api_plugins_{}", uuid::Uuid::now_v7().simple());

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

async fn repository_update_case(config: AppConfig, expected_engine: DatastoreEngine) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app)?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        8096,
    ))));

    assert_registered_plugin_list(&router, &token).await?;
    assert_registered_plugin_manifest(&router, &token).await?;

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Repositories")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&json!([
                    {
                        "name": "Jellyfin Stable",
                        "url": "https://repo.jellyfin.org/releases/plugin/manifest-stable.json",
                        "enabled": true
                    },
                    {
                        "name": "Disabled Repo",
                        "url": "https://example.invalid/plugins.json",
                        "enabled": false
                    }
                ]))?))?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    let response = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Repositories")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await?;
    let repositories: Value = serde_json::from_slice(&body)?;
    assert_eq!(repositories.as_array().map(Vec::len), Some(2));
    assert_eq!(repositories[0]["Name"], "Jellyfin Stable");
    assert_eq!(
        repositories[0]["Url"],
        "https://repo.jellyfin.org/releases/plugin/manifest-stable.json"
    );
    assert_eq!(repositories[0]["Enabled"], true);
    assert_eq!(repositories[1]["Name"], "Disabled Repo");
    assert_eq!(repositories[1]["Enabled"], false);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn plugin_images_should_return_not_found_without_authentication() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        plugin_images_should_return_not_found_without_authentication_case(config, expected_engine)
            .await
    })
    .await
}

async fn plugin_images_should_return_not_found_without_authentication_case(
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
                .uri("/Plugins/00000000-0000-0000-0000-000000000000/1.0.0.0/Image")
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    Ok(())
}

async fn assert_registered_plugin_list(router: &Router, token: &str) -> Result<()> {
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Plugins")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await?;
    let plugins: Value = serde_json::from_slice(&body)?;
    assert_eq!(plugins.as_array().map(Vec::len), Some(1));
    assert_eq!(plugins[0]["Name"], "Metadata Demo");
    assert_eq!(plugins[0]["Version"], "0.1.0");
    assert_eq!(plugins[0]["Description"], "Capabilities: metadata provider");
    assert_eq!(plugins[0]["CanUninstall"], false);
    assert_eq!(plugins[0]["HasImage"], false);
    assert_eq!(plugins[0]["Status"], "Active");
    assert_eq!(plugins[0]["Id"], "a36fde60-5e42-50d1-88a2-aad30376d042");
    Ok(())
}

async fn assert_registered_plugin_manifest(router: &Router, token: &str) -> Result<()> {
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Plugins/a36fde60-5e42-50d1-88a2-aad30376d042/Manifest")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await?;
    let manifest: Value = serde_json::from_slice(&body)?;
    assert_eq!(manifest["guid"], "a36fde60-5e42-50d1-88a2-aad30376d042");
    assert_eq!(manifest["name"], "Metadata Demo");
    assert_eq!(manifest["version"], "0.1.0");
    assert_eq!(manifest["description"], "Capabilities: metadata provider");
    assert_eq!(manifest["overview"], "Capabilities: metadata provider");
    assert_eq!(manifest["status"], "Active");
    assert_eq!(manifest["autoUpdate"], false);
    assert_eq!(manifest["imagePath"], Value::Null);
    assert_eq!(manifest["assemblies"].as_array().map(Vec::len), Some(0));
    Ok(())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
