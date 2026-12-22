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
use volt_server_core::persistence::datastore::DatastoreEngine;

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
            client_device_id: "auth-provider-test".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    Ok(auth.access_token)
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

#[tokio::test(flavor = "multi_thread")]
async fn auth_provider_routes_should_require_elevated_auth() -> Result<()> {
    run_datastore_case(auth_provider_routes_should_require_elevated_auth_case).await
}

async fn auth_provider_routes_should_require_elevated_auth_case(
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
                .uri("/Auth/Providers")
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn auth_provider_routes_should_return_jellyfin_default_providers_for_owner() -> Result<()> {
    run_datastore_case(auth_provider_routes_should_return_jellyfin_default_providers_for_owner_case)
        .await
}

async fn auth_provider_routes_should_return_jellyfin_default_providers_for_owner_case(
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

    let providers_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Auth/Providers")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(providers_response.status(), StatusCode::OK);
    let providers_body = to_bytes(providers_response.into_body(), usize::MAX).await?;
    let providers: Value = serde_json::from_slice(&providers_body)?;
    assert_eq!(providers[0]["Name"].as_str(), Some("Default"));
    assert_eq!(
        providers[0]["Id"].as_str(),
        Some("Jellyfin.Server.Implementations.Users.DefaultAuthenticationProvider")
    );

    let password_reset_response = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Auth/PasswordResetProviders")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(password_reset_response.status(), StatusCode::OK);
    let password_reset_body = to_bytes(password_reset_response.into_body(), usize::MAX).await?;
    let password_reset_providers: Value = serde_json::from_slice(&password_reset_body)?;
    assert_eq!(password_reset_providers.as_array().map(Vec::len), Some(1));
    assert_eq!(
        password_reset_providers[0]["Name"].as_str(),
        Some("Default Password Reset Provider")
    );
    assert_eq!(
        password_reset_providers[0]["Id"].as_str(),
        Some("Jellyfin.Server.Implementations.Users.DefaultPasswordResetProvider")
    );

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn api_key_routes_should_create_list_delete_and_authenticate_keys() -> Result<()> {
    run_datastore_case(api_key_routes_case).await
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
        eprintln!("skipping PostgreSQL auth API key smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_auth_keys_{}", uuid::Uuid::now_v7().simple());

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

async fn api_key_routes_case(config: AppConfig, expected_engine: DatastoreEngine) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let owner_token = owner_access_token(&app)?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        8096,
    ))));

    let empty = get_json(router.clone(), "/Auth/Keys", &owner_token).await?;
    assert_eq!(empty["TotalRecordCount"], 0);

    let create = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Auth/Keys?app=Automation")
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(create.status(), StatusCode::NO_CONTENT);

    let listed = get_json(router.clone(), "/Auth/Keys", &owner_token).await?;
    assert_eq!(listed["TotalRecordCount"], 1);
    assert_eq!(listed["Items"][0]["AppName"], "Automation");
    assert_eq!(listed["Items"][0]["IsActive"], true);
    let api_key = listed["Items"][0]["AccessToken"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert_eq!(api_key.len(), 32);

    let api_key_config = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/System/Configuration")
                .header(AUTHORIZATION, format!("Bearer {api_key}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(api_key_config.status(), StatusCode::OK);

    let delete = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/Auth/Keys/{api_key}"))
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(delete.status(), StatusCode::NO_CONTENT);

    let empty_after_delete = get_json(router.clone(), "/Auth/Keys", &owner_token).await?;
    assert_eq!(empty_after_delete["TotalRecordCount"], 0);

    let revoked_key_config = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/System/Configuration")
                .header(AUTHORIZATION, format!("Bearer {api_key}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(revoked_key_config.status(), StatusCode::UNAUTHORIZED);

    Ok(())
}

async fn get_json(router: axum::Router, uri: &str, token: &str) -> Result<Value> {
    let response = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(uri)
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await?;
    Ok(serde_json::from_slice(&body)?)
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
