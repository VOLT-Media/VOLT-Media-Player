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

fn owner_access_token(app: &App, device_name: &str) -> Result<String> {
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let auth = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "devices-compat-test".to_string(),
            name: device_name.to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    Ok(auth.access_token)
}

fn user_access_token(
    app: &App,
    username: &str,
    display_name: &str,
    password: &str,
    device_name: &str,
) -> Result<String> {
    app.create_user(CreateUserCommand {
        username: username.to_string(),
        display_name: display_name.to_string(),
        password: password.to_string(),
        role: AssignableRole::User,
    })?;
    let auth = app.sign_in(SignInCommand {
        username: username.to_string(),
        password: password.to_string(),
        device: DeviceRegistration {
            client_device_id: format!("devices-compat-test-{username}"),
            name: device_name.to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    Ok(auth.access_token)
}

fn device_id_named<'a>(devices: &'a Value, name: &str) -> Result<&'a str> {
    devices["Items"]
        .as_array()
        .and_then(|items| {
            items
                .iter()
                .find(|item| item["Name"].as_str() == Some(name))
        })
        .and_then(|item| item["Id"].as_str())
        .with_context(|| format!("missing device named {name}"))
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
async fn devices_should_require_authentication() -> Result<()> {
    run_datastore_case(devices_should_require_authentication_case).await
}

async fn devices_should_require_authentication_case(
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
                .uri("/Devices")
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn device_options_should_authorize_before_parsing_body() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        let app = Arc::new(App::new(config)?);
        assert_eq!(app.datastore().engine(), expected_engine);
        let owner_token = owner_access_token(&app, "Owner Web")?;
        let viewer_token =
            user_access_token(&app, "viewer", "Viewer", "viewer-password", "Viewer Phone")?;
        let owner_device_id = device_id_for_name(&app, "Owner Web")?;
        let uri = format!("/Devices/Options?Id={owner_device_id}");
        let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(
            std::net::SocketAddr::from(([127, 0, 0, 1], 8096)),
        ));

        let unauthenticated_response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(uri.as_str())
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from("{not-json"))?,
            )
            .await?;
        assert_eq!(unauthenticated_response.status(), StatusCode::UNAUTHORIZED);

        let viewer_response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(uri.as_str())
                    .header(AUTHORIZATION, format!("Bearer {viewer_token}"))
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from("{not-json"))?,
            )
            .await?;
        assert_eq!(viewer_response.status(), StatusCode::FORBIDDEN);

        let owner_response = router
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(uri)
                    .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from("{not-json"))?,
            )
            .await?;
        assert_eq!(owner_response.status(), StatusCode::BAD_REQUEST);

        Ok(())
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn devices_should_list_info_and_options() -> Result<()> {
    run_datastore_case(devices_should_list_info_and_options_case).await
}

async fn devices_should_list_info_and_options_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "Owner Web")?;
    let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(std::net::SocketAddr::from(
        ([127, 0, 0, 1], 8096),
    )));

    let list_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Devices")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(list_response.status(), StatusCode::OK);
    let list_body = to_bytes(list_response.into_body(), usize::MAX).await?;
    let list: Value = serde_json::from_slice(&list_body)?;
    assert_eq!(list["TotalRecordCount"].as_u64(), Some(1));
    let device_id = list["Items"][0]["Id"]
        .as_str()
        .expect("device id should be present");
    assert_eq!(list["Items"][0]["Name"].as_str(), Some("Owner Web"));

    let info_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Devices/Info?Id={device_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(info_response.status(), StatusCode::OK);
    let info_body = to_bytes(info_response.into_body(), usize::MAX).await?;
    let info: Value = serde_json::from_slice(&info_body)?;
    assert_eq!(info["Id"].as_str(), Some(device_id));
    assert_eq!(info["Name"].as_str(), Some("Owner Web"));
    assert_eq!(info["CustomName"], Value::Null);

    let options_response = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Devices/Options?Id={device_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(options_response.status(), StatusCode::OK);
    let options_body = to_bytes(options_response.into_body(), usize::MAX).await?;
    let options: Value = serde_json::from_slice(&options_body)?;
    assert_eq!(options["DeviceId"].as_str(), Some(device_id));
    assert_eq!(options["CustomName"], Value::Null);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn device_options_should_update_custom_name() -> Result<()> {
    run_datastore_case(exercise_device_options_write_case).await
}

#[tokio::test(flavor = "multi_thread")]
async fn device_delete_should_allow_empty_id_list() -> Result<()> {
    run_datastore_case(device_delete_should_allow_empty_id_list_case).await
}

async fn device_delete_should_allow_empty_id_list_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "Owner Web")?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        8096,
    ))));

    let response = router
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri("/Devices")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn device_delete_should_accept_repeated_id_query_values() -> Result<()> {
    run_datastore_case(device_delete_should_accept_repeated_id_query_values_case).await
}

async fn device_delete_should_accept_repeated_id_query_values_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let owner_token = owner_access_token(&app, "Owner Web")?;
    let _phone_token = user_access_token(&app, "phone", "Phone", "secret-password", "Phone")?;
    let _tablet_token = user_access_token(&app, "tablet", "Tablet", "secret-password", "Tablet")?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        8096,
    ))));

    let list_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Devices")
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(list_response.status(), StatusCode::OK);
    let list_body = to_bytes(list_response.into_body(), usize::MAX).await?;
    let list: Value = serde_json::from_slice(&list_body)?;
    let phone_id = device_id_named(&list, "Phone")?;
    let tablet_id = device_id_named(&list, "Tablet")?;

    let delete_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/Devices?Id={phone_id}&Id={tablet_id}"))
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(delete_response.status(), StatusCode::NO_CONTENT);

    let remaining_response = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Devices")
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(remaining_response.status(), StatusCode::OK);
    let remaining_body = to_bytes(remaining_response.into_body(), usize::MAX).await?;
    let remaining: Value = serde_json::from_slice(&remaining_body)?;
    assert_eq!(remaining["TotalRecordCount"].as_u64(), Some(1));
    assert_eq!(remaining["Items"][0]["Name"].as_str(), Some("Owner Web"));

    Ok(())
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
        eprintln!("skipping PostgreSQL device options smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_devices_{}", uuid::Uuid::now_v7().simple());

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

async fn exercise_device_options_write_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let token = owner_access_token(&app, "Owner Web")?;
    let router = build_router(Arc::clone(&app)).layer(MockConnectInfo(std::net::SocketAddr::from(
        ([127, 0, 0, 1], 8096),
    )));
    let viewer_token =
        user_access_token(&app, "viewer", "Viewer", "viewer-password", "Viewer Phone")?;
    let viewer_device_id = device_id_for_name(&app, "Viewer Phone")?;
    assert_device_routes_require_elevation(router.clone(), &viewer_token, &viewer_device_id)
        .await?;

    let list_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Devices")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    let list_body = to_bytes(list_response.into_body(), usize::MAX).await?;
    let list: Value = serde_json::from_slice(&list_body)?;
    let device_id = list["Items"][0]["Id"]
        .as_str()
        .expect("device id should be present");

    let unauthenticated_empty_body = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Devices/Options?Id={device_id}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(
        unauthenticated_empty_body.status(),
        StatusCode::UNAUTHORIZED
    );

    let forbidden_empty_body = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Devices/Options?Id={device_id}"))
                .header(AUTHORIZATION, format!("Bearer {viewer_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(forbidden_empty_body.status(), StatusCode::FORBIDDEN);

    let missing_body = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Devices/Options?Id={device_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(missing_body.status(), StatusCode::BAD_REQUEST);

    let update_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Devices/Options?Id={device_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "customName": "Living Room" }).to_string(),
                ))?,
        )
        .await?;
    assert_eq!(update_response.status(), StatusCode::NO_CONTENT);

    let info_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Devices/Info?Id={device_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    let info_body = to_bytes(info_response.into_body(), usize::MAX).await?;
    let info: Value = serde_json::from_slice(&info_body)?;
    assert_eq!(info["Name"].as_str(), Some("Owner Web"));
    assert_eq!(info["CustomName"].as_str(), Some("Living Room"));

    let clear_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Devices/Options?Id={device_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(json!({ "CustomName": null }).to_string()))?,
        )
        .await?;
    assert_eq!(clear_response.status(), StatusCode::NO_CONTENT);

    let options_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Devices/Options?Id={device_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    let options_body = to_bytes(options_response.into_body(), usize::MAX).await?;
    let options: Value = serde_json::from_slice(&options_body)?;
    assert_eq!(options["CustomName"], Value::Null);

    let delete_response = router
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/Devices?Id={device_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(delete_response.status(), StatusCode::NO_CONTENT);
    assert!(
        app.devices(&app.system_actor())?
            .into_iter()
            .all(|device| device.id.to_string() != device_id)
    );

    Ok(())
}

fn device_id_for_name(app: &App, name: &str) -> Result<String> {
    app.devices(&app.system_actor())?
        .into_iter()
        .find(|device| device.name == name)
        .map(|device| device.id.to_string())
        .with_context(|| format!("find device named {name}"))
}

async fn assert_device_routes_require_elevation(
    router: Router,
    token: &str,
    device_id: &str,
) -> Result<()> {
    let list_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Devices")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(list_response.status(), StatusCode::FORBIDDEN);

    let info_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Devices/Info?Id={device_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(info_response.status(), StatusCode::FORBIDDEN);

    let options_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Devices/Options?Id={device_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(options_response.status(), StatusCode::FORBIDDEN);

    let update_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/Devices/Options?Id={device_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "CustomName": "Viewer Room" }).to_string(),
                ))?,
        )
        .await?;
    assert_eq!(update_response.status(), StatusCode::FORBIDDEN);

    let delete_response = router
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/Devices?Id={device_id}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(delete_response.status(), StatusCode::FORBIDDEN);

    Ok(())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
