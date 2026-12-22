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
    access_token_with_password(app, username, "secret-password", client_device_id)
}

fn access_token_with_password(
    app: &App,
    username: &str,
    password: &str,
    client_device_id: &str,
) -> Result<String> {
    let auth = app.sign_in(SignInCommand {
        username: username.to_string(),
        password: password.to_string(),
        device: DeviceRegistration {
            client_device_id: client_device_id.to_string(),
            name: "Compat Client".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    Ok(auth.access_token)
}

fn viewer_access_token(app: &App) -> Result<String> {
    app.create_user(CreateUserCommand {
        username: "viewer".to_string(),
        display_name: "Viewer".to_string(),
        password: "secret-password".to_string(),
        role: AssignableRole::User,
    })?;
    access_token(app, "viewer", "startup-compat-viewer")
}

async fn complete_status(router: &Router, token: Option<&str>) -> Result<StatusCode> {
    let mut request = Request::builder()
        .method(Method::POST)
        .uri("/Startup/Complete");
    if let Some(token) = token {
        request = request.header(AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = router.clone().oneshot(request.body(Body::empty())?).await?;
    Ok(response.status())
}

async fn post_malformed_json_status(
    router: Router,
    uri: impl AsRef<str>,
    token: Option<&str>,
) -> Result<StatusCode> {
    let mut request = Request::builder()
        .method(Method::POST)
        .uri(uri.as_ref())
        .header(CONTENT_TYPE, "application/json");
    if let Some(token) = token {
        request = request.header(AUTHORIZATION, format!("Bearer {token}"));
    }

    let response = router.oneshot(request.body(Body::from("{"))?).await?;
    Ok(response.status())
}

#[tokio::test(flavor = "multi_thread")]
async fn startup_routes_should_allow_first_time_setup_without_authentication() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        startup_routes_should_allow_first_time_setup_without_authentication_case(
            config,
            expected_engine,
        )
        .await
    })
    .await
}

async fn startup_routes_should_allow_first_time_setup_without_authentication_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        8096,
    ))));

    let configuration = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Startup/Configuration")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(configuration.status(), StatusCode::OK);
    let body = to_bytes(configuration.into_body(), usize::MAX).await?;
    let config: Value = serde_json::from_slice(&body)?;
    assert_eq!(config["ServerName"], "VOLT");
    assert_eq!(config["UICulture"], "en-US");

    let user = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Startup/FirstUser")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(user.status(), StatusCode::OK);
    let body = to_bytes(user.into_body(), usize::MAX).await?;
    let user_body: Value = serde_json::from_slice(&body)?;
    assert_eq!(user_body["Name"], "owner");
    assert_eq!(user_body["Password"], Value::Null);

    for (uri, body) in [
        (
            "/Startup/Configuration",
            json!({
                "ServerName": "Media",
                "UICulture": "en-US",
                "MetadataCountryCode": "US",
                "PreferredMetadataLanguage": "en"
            }),
        ),
        (
            "/Startup/RemoteAccess",
            json!({ "EnableRemoteAccess": true }),
        ),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(uri)
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from(serde_json::to_vec(&body)?))?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::NO_CONTENT, "{uri}");
    }

    for uri in [
        "/Startup/Configuration",
        "/Startup/RemoteAccess",
        "/Startup/User",
    ] {
        let response = post_malformed_json_status(router.clone(), uri, None).await?;
        assert_eq!(response, StatusCode::BAD_REQUEST, "{uri}");
    }

    for (uri, body) in [
        (
            "/Startup/Configuration",
            json!({
                "serverName": "Media Camel",
                "uiCulture": "es-MX",
                "metadataCountryCode": "MX",
                "preferredMetadataLanguage": "es"
            }),
        ),
        (
            "/Startup/RemoteAccess",
            json!({ "enableRemoteAccess": false }),
        ),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(uri)
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from(serde_json::to_vec(&body)?))?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::NO_CONTENT, "{uri}");
    }

    let updated_configuration = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Startup/Configuration")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(updated_configuration.status(), StatusCode::OK);
    let body = to_bytes(updated_configuration.into_body(), usize::MAX).await?;
    let config: Value = serde_json::from_slice(&body)?;
    assert_eq!(config["ServerName"], "Media Camel");
    assert_eq!(config["UICulture"], "es-MX");
    assert_eq!(config["MetadataCountryCode"], "MX");
    assert_eq!(config["PreferredMetadataLanguage"], "es");

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn startup_user_should_bootstrap_volt_owner() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        startup_user_should_bootstrap_volt_owner_case(config, expected_engine).await
    })
    .await
}

async fn startup_user_should_bootstrap_volt_owner_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let router = build_router(app.clone()).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        8096,
    ))));

    assert_eq!(complete_status(&router, None).await?, StatusCode::NO_CONTENT);

    let too_easy = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Startup/User")
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&json!({
                    "name": "admin",
                    "password": "password"
                }))?))?,
        )
        .await?;
    assert_eq!(too_easy.status(), StatusCode::BAD_REQUEST);
    assert!(app.owner_bootstrap_allowed()?);

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Startup/User")
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&json!({
                    "name": "admin",
                    "password": "secret-password"
                }))?))?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert!(!app.owner_bootstrap_allowed()?);

    let auth = app.sign_in(SignInCommand {
        username: "admin".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "startup-compat-owner".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    assert_eq!(auth.viewer.profile.username, "admin");

    assert_eq!(complete_status(&router, None).await?, StatusCode::UNAUTHORIZED);
    assert_eq!(
        complete_status(&router, Some(&auth.access_token)).await?,
        StatusCode::NO_CONTENT
    );

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn startup_routes_should_require_admin_after_setup() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        startup_routes_after_setup_case(config, expected_engine).await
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
        eprintln!("skipping PostgreSQL startup smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url).await?;
    let schema = format!("volt_api_startup_{}", uuid::Uuid::now_v7().simple());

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

async fn startup_routes_after_setup_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let owner_token = access_token(&app, "owner", "startup-compat-owner")?;
    let viewer_token = viewer_access_token(&app)?;
    let router = build_router(app.clone()).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        8096,
    ))));

    let unauthenticated = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Startup/Configuration")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);

    let forbidden = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Startup/Configuration")
                .header(AUTHORIZATION, format!("Bearer {viewer_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);

    assert_eq!(complete_status(&router, None).await?, StatusCode::UNAUTHORIZED);
    assert_eq!(
        complete_status(&router, Some(&viewer_token)).await?,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        complete_status(&router, Some(&owner_token)).await?,
        StatusCode::NO_CONTENT
    );

    for uri in [
        "/Startup/Configuration",
        "/Startup/RemoteAccess",
        "/Startup/User",
    ] {
        let unauthenticated_malformed =
            post_malformed_json_status(router.clone(), uri, None).await?;
        assert_eq!(unauthenticated_malformed, StatusCode::UNAUTHORIZED, "{uri}");

        let forbidden_malformed =
            post_malformed_json_status(router.clone(), uri, Some(&viewer_token)).await?;
        assert_eq!(forbidden_malformed, StatusCode::FORBIDDEN, "{uri}");

        let owner_malformed =
            post_malformed_json_status(router.clone(), uri, Some(&owner_token)).await?;
        assert_eq!(owner_malformed, StatusCode::BAD_REQUEST, "{uri}");
    }

    for (uri, body) in [
        (
            "/Startup/Configuration",
            json!({
                "ServerName": "Volt Lab",
                "UICulture": "fr-FR",
                "MetadataCountryCode": "CA",
                "PreferredMetadataLanguage": "fr"
            }),
        ),
        (
            "/Startup/RemoteAccess",
            json!({ "EnableRemoteAccess": false }),
        ),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(uri)
                    .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from(serde_json::to_vec(&body)?))?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::NO_CONTENT, "{uri}");
    }

    let startup_configuration = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Startup/Configuration")
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(startup_configuration.status(), StatusCode::OK);
    let body = to_bytes(startup_configuration.into_body(), usize::MAX).await?;
    let config: Value = serde_json::from_slice(&body)?;
    assert_eq!(config["ServerName"], "Volt Lab");
    assert_eq!(config["UICulture"], "fr-FR");
    assert_eq!(config["MetadataCountryCode"], "CA");
    assert_eq!(config["PreferredMetadataLanguage"], "fr");

    let system_configuration = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/System/Configuration")
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(system_configuration.status(), StatusCode::OK);
    let body = to_bytes(system_configuration.into_body(), usize::MAX).await?;
    let system_config: Value = serde_json::from_slice(&body)?;
    assert_eq!(system_config["ServerName"], "Volt Lab");
    assert_eq!(system_config["UICulture"], "fr-FR");
    assert_eq!(system_config["MetadataCountryCode"], "CA");
    assert_eq!(system_config["PreferredMetadataLanguage"], "fr");
    assert_eq!(system_config["EnableRemoteAccess"], false);

    let allowed = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Startup/User")
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(allowed.status(), StatusCode::OK);
    let body = to_bytes(allowed.into_body(), usize::MAX).await?;
    let user: Value = serde_json::from_slice(&body)?;
    assert_eq!(user["Name"], "owner");

    let too_easy = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Startup/User")
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&json!({
                    "Name": "owner-renamed",
                    "Password": "owner-renamed"
                }))?))?,
        )
        .await?;
    assert_eq!(too_easy.status(), StatusCode::BAD_REQUEST);
    assert!(
        app.users(&app.system_actor())?
            .iter()
            .any(|user| user.profile.username == "owner"),
        "a refused password must not leave the name changed"
    );

    let update_existing = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Startup/User")
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&json!({
                    "Name": "owner-renamed",
                    "Password": "new-password"
                }))?))?,
        )
        .await?;
    assert_eq!(update_existing.status(), StatusCode::NO_CONTENT);

    let new_owner_token = access_token_with_password(
        &app,
        "owner-renamed",
        "new-password",
        "startup-compat-renamed-owner",
    )?;
    let updated = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Startup/User")
                .header(AUTHORIZATION, format!("Bearer {new_owner_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(updated.status(), StatusCode::OK);
    let body = to_bytes(updated.into_body(), usize::MAX).await?;
    let user: Value = serde_json::from_slice(&body)?;
    assert_eq!(user["Name"], "owner-renamed");

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn startup_user_should_reject_empty_password() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        startup_user_should_reject_empty_password_case(config, expected_engine).await
    })
    .await
}

async fn startup_user_should_reject_empty_password_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let router = build_router(app.clone()).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        8096,
    ))));

    let response = router
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Startup/User")
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&json!({
                    "Name": "owner",
                    "Password": " "
                }))?))?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(app.owner_bootstrap_allowed()?);
    Ok(())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}

#[tokio::test(flavor = "multi_thread")]
async fn startup_user_should_only_accept_the_owner_from_the_server_itself() -> Result<()> {
    let temp = tempdir()?;
    let app = Arc::new(App::new(test_config(temp.path()))?);
    let create_owner = |router: Router, forwarded: bool| async move {
        let mut request = Request::builder()
            .method(Method::POST)
            .uri("/Startup/User")
            .header(CONTENT_TYPE, "application/json");
        if forwarded {
            request = request.header("x-forwarded-for", "203.0.113.9");
        }
        let response = router
            .oneshot(request.body(Body::from(
                json!({ "Name": "intruder", "Password": "secret-password" }).to_string(),
            ))?)
            .await?;
        anyhow::Ok(response.status())
    };

    // Another device on the network, and a request relayed by a local proxy.
    let lan = build_router(app.clone())
        .layer(MockConnectInfo(std::net::SocketAddr::from(([192, 168, 1, 20], 50000))));
    assert_eq!(create_owner(lan, false).await?, StatusCode::FORBIDDEN);
    let proxied = build_router(app.clone())
        .layer(MockConnectInfo(std::net::SocketAddr::from(([127, 0, 0, 1], 50000))));
    assert_eq!(create_owner(proxied, true).await?, StatusCode::FORBIDDEN);
    assert!(app.owner_bootstrap_allowed()?);

    let local = build_router(app.clone())
        .layer(MockConnectInfo(std::net::SocketAddr::from(([127, 0, 0, 1], 50000))));
    assert_eq!(create_owner(local, false).await?, StatusCode::NO_CONTENT);
    assert!(!app.owner_bootstrap_allowed()?);
    Ok(())
}
