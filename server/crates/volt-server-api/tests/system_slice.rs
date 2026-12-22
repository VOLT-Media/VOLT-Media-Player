use std::future::Future;
use std::sync::Arc;

use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{Method, Request, StatusCode};
use chrono::{DateTime, Utc};
use serde_json::Value;
use tempfile::tempdir;
use tower::ServiceExt;
use volt_model::identity::access::AssignableRole;
use volt_server_api::build_router;
use volt_server_core::identity::model::{CreateUserCommand, DeviceRegistration, SignInCommand};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::{App, AppConfig};

fn test_config(root: &std::path::Path) -> AppConfig {
    let mut config = AppConfig::default();
    config.database_path = root.join("volt.sqlite3");
    config.search_data_dir = root.join("search-data");
    config.playback_hls_root_dir = root.join("playback-hls");
    config
}

fn router_with_config(config: AppConfig) -> Result<(Arc<App>, axum::Router)> {
    let app = Arc::new(App::new(config)?);
    let router = build_router(app.clone()).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4600,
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
    run_postgres_case("volt_api_system", "system API", |config, root| async move {
        case(config, root, DatastoreEngine::Postgres).await
    })
    .await
}

fn owner_access_token(app: &App, client_device_id: &str) -> Result<String> {
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let auth = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: client_device_id.to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    Ok(auth.access_token)
}

fn viewer_access_token(app: &App, client_device_id: &str) -> Result<String> {
    app.create_user(CreateUserCommand {
        username: "viewer".to_string(),
        display_name: "Viewer".to_string(),
        password: "secret-password".to_string(),
        role: AssignableRole::User,
    })?;
    let auth = app.sign_in(SignInCommand {
        username: "viewer".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: client_device_id.to_string(),
            name: "Viewer Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    Ok(auth.access_token)
}

#[tokio::test(flavor = "multi_thread")]
async fn system_ping_should_return_server_name_for_get_and_post() -> Result<()> {
    run_datastore_case(system_ping_should_return_server_name_for_get_and_post_case).await
}

async fn system_ping_should_return_server_name_for_get_and_post_case(
    config: AppConfig,
    _root: std::path::PathBuf,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, router) = router_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);

    for method in [Method::GET, Method::POST] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri("/System/Ping")
                    .body(Body::empty())?,
            )
            .await?;

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response
                .headers()
                .get(CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some("text/plain; charset=utf-8")
        );
        let body = to_bytes(response.into_body(), 16).await?;
        assert_eq!(&body[..], b"Volt");
    }

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn system_process_control_routes_should_authenticate_and_report_unsupported() -> Result<()> {
    run_datastore_case(
        system_process_control_routes_should_authenticate_and_report_unsupported_case,
    )
    .await
}

async fn system_process_control_routes_should_authenticate_and_report_unsupported_case(
    config: AppConfig,
    _root: std::path::PathBuf,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    assert_datastore_engine(&app, expected_engine);
    let owner_token = owner_access_token(&app, "system-process-owner")?;
    let viewer_token = viewer_access_token(&app, "system-process-viewer")?;
    let local_router = build_router(app.clone()).layer(MockConnectInfo(
        std::net::SocketAddr::from(([127, 0, 0, 1], 4600)),
    ));
    let remote_router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [203, 0, 113, 10],
        4600,
    ))));

    let response = local_router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/System/Restart")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    let response = local_router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/System/Shutdown")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let response = local_router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/System/Shutdown")
                .header(AUTHORIZATION, format!("Bearer {viewer_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    let response = local_router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/System/Shutdown")
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    let response = remote_router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/System/Restart")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let response = remote_router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/System/Restart")
                .header(AUTHORIZATION, format!("Bearer {viewer_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    let response = remote_router
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/System/Restart")
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn system_logs_should_require_admin_and_expose_only_log_files() -> Result<()> {
    run_datastore_case(system_logs_should_require_admin_and_expose_only_log_files_case).await
}

async fn system_logs_should_require_admin_and_expose_only_log_files_case(
    config: AppConfig,
    root: std::path::PathBuf,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    std::fs::write(root.join("server.log"), "hello log\n")?;
    std::fs::write(root.join("server.txt"), "text log\n")?;
    std::fs::write(root.join("not-a-log.bin"), "nope\n")?;
    let (app, router) = router_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let token = owner_access_token(&app, "system-logs")?;

    let response = router
        .clone()
        .oneshot(Request::builder().uri("/System/Logs").body(Body::empty())?)
        .await?;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/System/Logs")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 8192).await?;
    let json: Value = serde_json::from_slice(&body)?;
    let files = json
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("system logs should return an array"))?;
    assert_eq!(files.len(), 2);
    assert!(files.iter().any(|file| {
        file["Name"] == "server.log"
            && file["Size"] == 10
            && file["DateCreated"].as_str().is_some()
            && file["DateModified"].as_str().is_some()
    }));
    assert!(files.iter().any(|file| file["Name"] == "server.txt"));
    assert!(!files.iter().any(|file| file["Name"] == "not-a-log.bin"));

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/System/Logs/Log?name=server.log")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("text/plain; charset=utf-8")
    );
    let body = to_bytes(response.into_body(), 8192).await?;
    assert_eq!(&body[..], b"hello log\n");

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/System/Logs/Log?name=not-a-log.bin")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let body = to_bytes(response.into_body(), 1024).await?;
    assert_eq!(&body[..], b"Log file not found.");

    let response = router
        .oneshot(
            Request::builder()
                .uri("/System/Logs/Log")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn system_storage_should_require_admin_and_report_configured_folders() -> Result<()> {
    run_datastore_case(system_storage_should_require_admin_and_report_configured_folders_case).await
}

async fn system_storage_should_require_admin_and_report_configured_folders_case(
    config: AppConfig,
    root: std::path::PathBuf,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, router) = router_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let token = owner_access_token(&app, "system-storage")?;
    let actor = app.authenticate_access_token(&token, false)?;
    let library_path = root.join("library");
    std::fs::create_dir_all(&library_path)?;
    let library = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Movies".to_string(),
            path: library_path.display().to_string(),
            collection_type: None,
        },
    )?;

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/System/Info/Storage")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let response = router
        .oneshot(
            Request::builder()
                .uri("/System/Info/Storage")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 16 * 1024).await?;
    let json: Value = serde_json::from_slice(&body)?;
    assert!(
        json["ProgramDataFolder"]["Path"]
            .as_str()
            .is_some_and(|value| value.contains(root.to_string_lossy().as_ref()))
    );
    assert!(
        json["TranscodingTempFolder"]["Path"]
            .as_str()
            .is_some_and(|value| value.contains("playback-hls"))
    );
    let libraries = json["Libraries"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("storage response should include libraries"))?;
    assert_eq!(libraries.len(), 1);
    assert_eq!(libraries[0]["Id"], library.id.to_string());
    assert_eq!(libraries[0]["Name"], "Movies");
    assert_eq!(libraries[0]["Folders"][0]["Path"], library.path);
    assert!(json["CacheFolder"]["FreeSpace"].as_u64().is_some());
    assert!(json["CacheFolder"]["UsedSpace"].as_u64().is_some());

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn system_info_should_allow_setup_and_require_auth_after_startup() -> Result<()> {
    run_datastore_case(system_info_should_allow_setup_and_require_auth_after_startup_case).await
}

async fn system_info_should_allow_setup_and_require_auth_after_startup_case(
    config: AppConfig,
    root: std::path::PathBuf,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, router) = router_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);

    let response = router
        .clone()
        .oneshot(Request::builder().uri("/System/Info").body(Body::empty())?)
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 8192).await?;
    let setup_json: Value = serde_json::from_slice(&body)?;
    assert_eq!(setup_json["ServerName"], "VOLT");
    assert_eq!(setup_json["StartupWizardCompleted"], false);
    assert_eq!(setup_json["CompletedInstallations"], serde_json::json!([]));
    assert_eq!(
        setup_json["CastReceiverApplications"],
        serde_json::json!([])
    );
    assert_eq!(setup_json["HasPendingRestart"], false);
    assert_eq!(setup_json["CanSelfRestart"], true);
    assert_eq!(setup_json["SystemArchitecture"], std::env::consts::ARCH);

    let token = owner_access_token(&app, "system-info")?;

    let response = router
        .clone()
        .oneshot(Request::builder().uri("/System/Info").body(Body::empty())?)
        .await?;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let response = router
        .oneshot(
            Request::builder()
                .uri("/System/Info")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 8192).await?;
    let json: Value = serde_json::from_slice(&body)?;
    assert_eq!(json["Id"], setup_json["Id"]);
    assert_eq!(json["StartupWizardCompleted"], true);
    assert_eq!(json["WebSocketPortNumber"], 7070);
    assert!(
        json["ProgramDataPath"]
            .as_str()
            .is_some_and(|value| value.contains(root.to_string_lossy().as_ref()))
    );
    assert!(
        json["TranscodingTempPath"]
            .as_str()
            .is_some_and(|value| value.contains(root.to_string_lossy().as_ref()))
    );

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn system_endpoint_should_require_authentication_and_report_local_network() -> Result<()> {
    run_datastore_case(system_endpoint_should_require_authentication_and_report_local_network_case)
        .await
}

async fn system_endpoint_should_require_authentication_and_report_local_network_case(
    config: AppConfig,
    _root: std::path::PathBuf,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, router) = router_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let token = owner_access_token(&app, "system-endpoint")?;
    let private_lan_router = build_router(app.clone()).layer(MockConnectInfo(
        std::net::SocketAddr::from(([192, 168, 1, 25], 4600)),
    ));
    let public_remote_router = build_router(app).layer(MockConnectInfo(
        std::net::SocketAddr::from(([203, 0, 113, 10], 4600)),
    ));

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/System/Endpoint")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let response = router
        .oneshot(
            Request::builder()
                .uri("/System/Endpoint")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 4096).await?;
    let json: Value = serde_json::from_slice(&body)?;
    assert_eq!(json["IsLocal"], true);
    assert_eq!(json["IsInNetwork"], true);

    let response = private_lan_router
        .oneshot(
            Request::builder()
                .uri("/System/Endpoint")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 4096).await?;
    let json: Value = serde_json::from_slice(&body)?;
    assert_eq!(json["IsLocal"], false);
    assert_eq!(json["IsInNetwork"], true);

    let response = public_remote_router
        .oneshot(
            Request::builder()
                .uri("/System/Endpoint")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 4096).await?;
    let json: Value = serde_json::from_slice(&body)?;
    assert_eq!(json["IsLocal"], false);
    assert_eq!(json["IsInNetwork"], false);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn get_utc_time_should_return_parseable_time_sync_payload() -> Result<()> {
    run_datastore_case(get_utc_time_should_return_parseable_time_sync_payload_case).await
}

async fn get_utc_time_should_return_parseable_time_sync_payload_case(
    config: AppConfig,
    _root: std::path::PathBuf,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, router) = router_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);

    let response = router
        .oneshot(Request::builder().uri("/GetUtcTime").body(Body::empty())?)
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 4096).await?;
    let json: Value = serde_json::from_slice(&body)?;
    let request_time = json["RequestReceptionTime"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("time sync response should include request time"))?
        .parse::<DateTime<Utc>>()?;
    let response_time = json["ResponseTransmissionTime"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("time sync response should include response time"))?
        .parse::<DateTime<Utc>>()?;
    assert!(response_time >= request_time);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn public_system_info_should_describe_server_before_and_after_startup() -> Result<()> {
    run_datastore_case(public_system_info_should_describe_server_before_and_after_startup_case)
        .await
}

async fn public_system_info_should_describe_server_before_and_after_startup_case(
    config: AppConfig,
    _root: std::path::PathBuf,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, router) = router_with_config(config.clone())?;
    assert_datastore_engine(&app, expected_engine);

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/System/Info/Public")
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 4096).await?;
    let json: Value = serde_json::from_slice(&body)?;
    assert_eq!(json["ServerName"], "VOLT");
    assert_eq!(json["ProductName"], "Volt");
    assert_eq!(json["Version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(json["OperatingSystem"], "");
    let installation_id = json["Id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("public system info should include an installation id"))?
        .to_string();
    assert!(!installation_id.is_empty());
    assert_eq!(json["StartupWizardCompleted"], false);
    assert!(
        json["LocalAddress"]
            .as_str()
            .is_some_and(|value| value.starts_with("http://"))
    );

    app.bootstrap_owner("owner", "Owner", "secret-password")?;

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/System/Info/Public")
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 4096).await?;
    let json: Value = serde_json::from_slice(&body)?;
    assert_eq!(json["Id"], installation_id);
    assert_eq!(json["StartupWizardCompleted"], true);

    drop(router);
    drop(app);

    let (app, router) = router_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let response = router
        .oneshot(
            Request::builder()
                .uri("/System/Info/Public")
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 4096).await?;
    let json: Value = serde_json::from_slice(&body)?;
    assert_eq!(json["Id"], installation_id);
    assert_eq!(json["StartupWizardCompleted"], true);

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
