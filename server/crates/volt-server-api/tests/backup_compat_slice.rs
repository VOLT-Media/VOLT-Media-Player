use std::{future::Future, path::Path, sync::Arc};

use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{Method, Request, StatusCode};
use serde_json::Value;
use tempfile::tempdir;
use tower::ServiceExt;
use volt_model::identity::access::AssignableRole;
use volt_server_api::build_router;
use volt_server_core::identity::model::{CreateUserCommand, DeviceRegistration, SignInCommand};
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::{App, AppConfig};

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
            name: "Backup Compat Client".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    Ok(auth.access_token)
}

fn owner_access_token(app: &App) -> Result<String> {
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    access_token(app, "owner", "backup-compat-owner")
}

fn viewer_access_token(app: &App) -> Result<String> {
    app.create_user(CreateUserCommand {
        username: "viewer".to_string(),
        display_name: "Viewer".to_string(),
        password: "secret-password".to_string(),
        role: AssignableRole::User,
    })?;
    access_token(app, "viewer", "backup-compat-viewer")
}

#[tokio::test(flavor = "multi_thread")]
async fn backup_read_routes_should_match_absent_backup_state() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        backup_read_routes_case(config, expected_engine).await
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
        eprintln!("skipping PostgreSQL backup compat smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_backup_{}", uuid::Uuid::now_v7().simple());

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

async fn backup_read_routes_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    if expected_engine == DatastoreEngine::Postgres {
        return postgres_backups_are_refused(config).await;
    }
    let app = Arc::new(App::new(config)?);
    assert_eq!(app.datastore().engine(), expected_engine);
    let owner_token = owner_access_token(&app)?;
    let viewer_token = viewer_access_token(&app)?;
    let api_key = app.create_api_key(&app.system_actor(), "Backup test")?.access_token;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4607,
    ))));

    let unauthenticated = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Backup")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);

    let forbidden = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Backup")
                .header(AUTHORIZATION, format!("Bearer {viewer_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);

    let create_unauthenticated = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Backup/Create")
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from("{}"))?,
        )
        .await?;
    assert_eq!(create_unauthenticated.status(), StatusCode::UNAUTHORIZED);

    let create_forbidden = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Backup/Create")
                .header(AUTHORIZATION, format!("Bearer {viewer_token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from("{}"))?,
        )
        .await?;
    assert_eq!(create_forbidden.status(), StatusCode::FORBIDDEN);

    let backups = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Backup")
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(backups.status(), StatusCode::OK);
    let body = to_bytes(backups.into_body(), 64 * 1024).await?;
    let backups: Value = serde_json::from_slice(&body)?;
    assert_eq!(backups.as_array().map(Vec::len), Some(0));

    let created = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Backup/Create")
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"Metadata":true,"Trickplay":true,"Subtitles":false}"#,
                ))?,
        )
        .await?;
    assert_eq!(created.status(), StatusCode::OK);
    let body = to_bytes(created.into_body(), 64 * 1024).await?;
    let created: Value = serde_json::from_slice(&body)?;
    assert_eq!(
        created.get("ServerVersion").and_then(Value::as_str),
        Some(env!("CARGO_PKG_VERSION"))
    );
    assert_eq!(
        created.get("BackupEngineVersion").and_then(Value::as_str),
        Some("1.0.0")
    );
    let created_path = created
        .get("Path")
        .and_then(Value::as_str)
        .context("created backup path")?;
    assert!(!created_path.is_empty());
    assert!(Path::new(created_path).exists());
    assert!(created.get("DateCreated").and_then(Value::as_str).is_some());
    assert_eq!(
        created
            .pointer("/Options/Metadata")
            .and_then(Value::as_bool),
        Some(true)
    );
    assert_eq!(
        created
            .pointer("/Options/Trickplay")
            .and_then(Value::as_bool),
        Some(false)
    );
    assert_eq!(
        created
            .pointer("/Options/Subtitles")
            .and_then(Value::as_bool),
        Some(false)
    );
    assert_eq!(
        created
            .pointer("/Options/Database")
            .and_then(Value::as_bool),
        Some(true)
    );

    let camel_created = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Backup/Create")
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"metadata":false,"trickplay":false,"subtitles":true,"database":false}"#,
                ))?,
        )
        .await?;
    assert_eq!(camel_created.status(), StatusCode::OK);
    let body = to_bytes(camel_created.into_body(), 64 * 1024).await?;
    let camel_created: Value = serde_json::from_slice(&body)?;
    let camel_created_path = camel_created
        .get("Path")
        .and_then(Value::as_str)
        .context("camel-case created backup path")?;
    assert!(!camel_created_path.is_empty());
    assert!(Path::new(camel_created_path).exists());
    assert_eq!(
        camel_created
            .pointer("/Options/Metadata")
            .and_then(Value::as_bool),
        Some(false)
    );
    assert_eq!(
        camel_created
            .pointer("/Options/Subtitles")
            .and_then(Value::as_bool),
        Some(false)
    );
    assert_eq!(
        camel_created
            .pointer("/Options/Database")
            .and_then(Value::as_bool),
        Some(true)
    );

    let backups_after_create = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Backup")
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(backups_after_create.status(), StatusCode::OK);
    let body = to_bytes(backups_after_create.into_body(), 64 * 1024).await?;
    let backups_after_create: Value = serde_json::from_slice(&body)?;
    let backups_after_create = backups_after_create
        .as_array()
        .context("backups after create")?;
    assert!(!backups_after_create.is_empty());
    assert!(
        backups_after_create
            .iter()
            .any(|backup| backup.get("Path").and_then(Value::as_str) == Some(camel_created_path))
    );
    assert!(
        backups_after_create
            .iter()
            .any(|backup| backup.get("Path").and_then(Value::as_str) == Some(created_path))
    );

    let manifest = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/Backup/Manifest?path={created_path}"))
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(manifest.status(), StatusCode::OK);
    let body = to_bytes(manifest.into_body(), 64 * 1024).await?;
    let manifest: Value = serde_json::from_slice(&body)?;
    assert_eq!(
        manifest.get("Path").and_then(Value::as_str),
        Some(created_path)
    );

    let restore_created_body =
        serde_json::to_vec(&serde_json::json!({ "ArchiveFileName": created_path }))?;
    // Jellyfin's request has no password in it, so a signed-in owner is turned away.
    let restore_without_password = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Backup/Restore")
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(restore_created_body.clone()))?,
        )
        .await?;
    assert_eq!(restore_without_password.status(), StatusCode::FORBIDDEN);

    let restore_created_archive = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Backup/Restore")
                .header(AUTHORIZATION, format!("Bearer {api_key}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(restore_created_body))?,
        )
        .await?;
    assert_eq!(restore_created_archive.status(), StatusCode::NO_CONTENT);

    let missing_path = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Backup/Manifest")
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(missing_path.status(), StatusCode::BAD_REQUEST);

    let restore_missing_archive = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Backup/Restore")
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from("{}"))?,
        )
        .await?;
    assert_eq!(restore_missing_archive.status(), StatusCode::BAD_REQUEST);

    let restore_unknown_archive = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Backup/Restore")
                .header(AUTHORIZATION, format!("Bearer {api_key}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"ArchiveFileName":"missing.zip"}"#))?,
        )
        .await?;
    assert_eq!(restore_unknown_archive.status(), StatusCode::NOT_FOUND);

    let missing_manifest = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/Backup/Manifest?path=backup.zip")
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(missing_manifest.status(), StatusCode::NOT_FOUND);

    Ok(())
}

/// VOLT cannot copy a PostgreSQL database itself, and must say so instead of
/// reporting a backup that does not exist.
async fn postgres_backups_are_refused(config: AppConfig) -> Result<()> {
    let app = Arc::new(App::new(config)?);
    let owner_token = owner_access_token(&app)?;
    let router = build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
        [127, 0, 0, 1],
        4607,
    ))));
    let created = router
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/Backup/Create")
                .header(AUTHORIZATION, format!("Bearer {owner_token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(created.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = to_bytes(created.into_body(), 64 * 1024).await?;
    assert!(String::from_utf8_lossy(&body).contains("pg_dump"));
    Ok(())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
