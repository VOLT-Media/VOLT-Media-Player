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
use volt_server_core::audit::model::{AuditLogFilter, AuditLogPage, AuditOrigin};
use volt_server_core::config::AppConfig;
use volt_server_core::identity::model::{CreateUserCommand, DeviceRegistration, SignInCommand};
use volt_server_core::persistence::datastore::DatastoreEngine;

const PROBE_PENDING_SOURCES_JOB_ID: &str = "library.probe_pending_sources";
const TICKS_PER_SECOND: u64 = 10_000_000;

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
            client_device_id: "scheduled-task-test".to_string(),
            name: "Owner Web".to_string(),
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
    let auth = app.sign_in(SignInCommand {
        username: "viewer".to_string(),
        password: "secret-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "scheduled-task-viewer-test".to_string(),
            name: "Viewer Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    Ok(auth.access_token)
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

#[tokio::test(flavor = "multi_thread")]
async fn scheduled_tasks_should_require_authentication() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        scheduled_tasks_should_require_authentication_case(config, expected_engine).await
    })
    .await
}

async fn scheduled_tasks_should_require_authentication_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, router) = router_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/ScheduledTasks")
                .body(Body::empty())?,
        )
        .await?;

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let trigger_update = router
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/ScheduledTasks/{PROBE_PENDING_SOURCES_JOB_ID}/Triggers"
                ))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(trigger_update.status(), StatusCode::UNAUTHORIZED);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn scheduled_tasks_should_require_elevation() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        let (app, router) = router_with_config(config)?;
        assert_datastore_engine(&app, expected_engine);
        owner_access_token(&app)?;
        let viewer_token = viewer_access_token(&app)?;

        let response = router
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri("/ScheduledTasks")
                    .header(AUTHORIZATION, format!("Bearer {viewer_token}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);

        Ok(())
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn scheduled_task_trigger_updates_should_authorize_before_parsing_body() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        let (app, router) = router_with_config(config)?;
        assert_datastore_engine(&app, expected_engine);
        let owner_token = owner_access_token(&app)?;
        let viewer_token = viewer_access_token(&app)?;
        let uri = format!("/ScheduledTasks/{PROBE_PENDING_SOURCES_JOB_ID}/Triggers");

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
async fn scheduled_tasks_should_expose_volt_jobs() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        scheduled_tasks_should_expose_volt_jobs_case(config, expected_engine).await
    })
    .await
}

async fn scheduled_tasks_should_expose_volt_jobs_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, router) = router_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let token = owner_access_token(&app)?;

    let list_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/ScheduledTasks")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(list_response.status(), StatusCode::OK);
    let list_body = to_bytes(list_response.into_body(), usize::MAX).await?;
    let tasks: Value = serde_json::from_slice(&list_body)?;
    let probe_task = tasks
        .as_array()
        .and_then(|tasks| {
            tasks.iter().find(|task| {
                task["Id"].as_str() == Some(PROBE_PENDING_SOURCES_JOB_ID)
                    && task["Name"].as_str() == Some("Probe Pending Media Sources")
            })
        })
        .expect("probe pending sources job should be exposed");
    assert_eq!(probe_task["State"].as_str(), Some("Idle"));

    let task_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/ScheduledTasks/{PROBE_PENDING_SOURCES_JOB_ID}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(task_response.status(), StatusCode::OK);
    let task_body = to_bytes(task_response.into_body(), usize::MAX).await?;
    let task: Value = serde_json::from_slice(&task_body)?;
    assert_eq!(task["Id"].as_str(), Some(PROBE_PENDING_SOURCES_JOB_ID));

    let hidden_response = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/ScheduledTasks?IsHidden=true")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(hidden_response.status(), StatusCode::OK);
    let hidden_body = to_bytes(hidden_response.into_body(), usize::MAX).await?;
    let hidden_tasks: Value = serde_json::from_slice(&hidden_body)?;
    assert_eq!(hidden_tasks.as_array().map(Vec::len), Some(0));

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn scheduled_task_actions_should_map_to_volt_jobs() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        scheduled_task_actions_should_map_to_volt_jobs_case(config, expected_engine).await
    })
    .await
}

async fn scheduled_task_actions_should_map_to_volt_jobs_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, router) = router_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let token = owner_access_token(&app)?;

    let start_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/ScheduledTasks/Running/{PROBE_PENDING_SOURCES_JOB_ID}"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(start_response.status(), StatusCode::NO_CONTENT);
    let (audit_entries, _) = app.audit_log(
        &app.system_actor(),
        AuditLogFilter::default(),
        AuditLogPage {
            limit: 500,
            offset: 0,
        },
    )?;
    assert!(audit_entries.iter().any(|entry| {
        entry.action == "run_job_now"
            && entry.origin == AuditOrigin::Http
            && entry.summary_json["job_id"] == PROBE_PENDING_SOURCES_JOB_ID
    }));

    let stop_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!(
                    "/ScheduledTasks/Running/{PROBE_PENDING_SOURCES_JOB_ID}"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(stop_response.status(), StatusCode::NO_CONTENT);

    let triggers_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/ScheduledTasks/{PROBE_PENDING_SOURCES_JOB_ID}/Triggers"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!([{
                        "type": "IntervalTrigger",
                        "intervalTicks": 7200 * TICKS_PER_SECOND
                    }])
                    .to_string(),
                ))?,
        )
        .await?;
    assert_eq!(triggers_response.status(), StatusCode::NO_CONTENT);

    let task_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(format!("/ScheduledTasks/{PROBE_PENDING_SOURCES_JOB_ID}"))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(task_response.status(), StatusCode::OK);
    let task_body = to_bytes(task_response.into_body(), usize::MAX).await?;
    let task: Value = serde_json::from_slice(&task_body)?;
    assert_eq!(task["Triggers"].as_array().map(Vec::len), Some(1));
    assert_eq!(task["Triggers"][0]["Type"], "IntervalTrigger");
    assert_eq!(
        task["Triggers"][0]["IntervalTicks"],
        7200 * TICKS_PER_SECOND
    );

    let missing_body_response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/ScheduledTasks/{PROBE_PENDING_SOURCES_JOB_ID}/Triggers"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(missing_body_response.status(), StatusCode::BAD_REQUEST);

    let missing_response = router
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/ScheduledTasks/missing")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(missing_response.status(), StatusCode::NOT_FOUND);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn scheduled_task_trigger_updates_should_persist_daily_trigger() -> Result<()> {
    run_datastore_case(|config, expected_engine| async move {
        scheduled_task_trigger_updates_should_persist_daily_trigger_case(config, expected_engine)
            .await
    })
    .await
}

async fn scheduled_task_trigger_updates_should_persist_daily_trigger_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, router) = router_with_config(config.clone())?;
    assert_datastore_engine(&app, expected_engine);
    let token = owner_access_token(&app)?;

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!(
                    "/ScheduledTasks/{PROBE_PENDING_SOURCES_JOB_ID}/Triggers"
                ))
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!([{
                        "Type": "DailyTrigger",
                        "TimeOfDayTicks": 6 * 3600 * TICKS_PER_SECOND
                    }])
                    .to_string(),
                ))?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    // The built-in schedule is registered again at every start and must not replace this one.
    drop(app);
    let (_restarted, after_restart) = router_with_config(config)?;
    for router in [router, after_restart] {
        let task_response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri(format!("/ScheduledTasks/{PROBE_PENDING_SOURCES_JOB_ID}"))
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(task_response.status(), StatusCode::OK);
        let task_body = to_bytes(task_response.into_body(), usize::MAX).await?;
        let task: Value = serde_json::from_slice(&task_body)?;
        assert_eq!(task["Triggers"][0]["Type"], "DailyTrigger");
        assert_eq!(
            task["Triggers"][0]["TimeOfDayTicks"],
            6 * 3600 * TICKS_PER_SECOND
        );
    }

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
        eprintln!("skipping PostgreSQL scheduled task smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_api_scheduled_tasks_{}", uuid::Uuid::now_v7().simple());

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
