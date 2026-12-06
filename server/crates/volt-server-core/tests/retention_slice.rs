use std::time::Duration;

use anyhow::{Context, Result};
use tempfile::tempdir;
use volt_model::identity::access::AssignableRole;
use volt_server_core::audit::model::{AuditLogFilter, AuditLogPage};
use volt_server_core::identity::model::CreateUserCommand;
use volt_server_core::persistence::assembly::DatastoreAssembly;
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::persistence::migrations::MigrationMode;
use volt_server_core::retention::service::EventRetentionService;
use volt_server_core::{App, AppConfig};

fn test_config(database_path: std::path::PathBuf) -> AppConfig {
    let mut config = AppConfig::default();
    let root = database_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."));
    config.search_data_dir = root.join("search-data");
    config.database_path = database_path;
    config
}

fn app_for_config(config: AppConfig, expected_engine: DatastoreEngine) -> Result<App> {
    let app = App::new(config)?;
    assert_eq!(app.datastore().engine(), expected_engine);
    Ok(app)
}

fn retention_for_config(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<EventRetentionService> {
    let datastore = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(DatastoreAssembly::connect(
            config.datastore_config(MigrationMode::Apply)?,
        ))?;
    assert_eq!(datastore.engine(), expected_engine);
    Ok(EventRetentionService::new(datastore.retention_store()))
}

fn run_datastore_case<F>(case: F) -> Result<()>
where
    F: Fn(AppConfig, &std::path::Path, DatastoreEngine) -> Result<()>,
{
    run_sqlite_case(|config, root| case(config, root, DatastoreEngine::Sqlite))?;
    run_postgres_case(|config, root| case(config, root, DatastoreEngine::Postgres))
}

fn run_sqlite_case<F>(case: F) -> Result<()>
where
    F: FnOnce(AppConfig, &std::path::Path) -> Result<()>,
{
    let temp = tempdir()?;
    case(test_config(temp.path().join("volt.sqlite3")), temp.path())
}

fn run_postgres_case<F>(case: F) -> Result<()>
where
    F: FnOnce(AppConfig, &std::path::Path) -> Result<()>,
{
    let Some(raw_url) = std::env::var("VOLT_TEST_POSTGRES_URL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    else {
        eprintln!("skipping PostgreSQL retention core smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = run_datastore_future({
        let raw_url = raw_url.clone();
        async move {
            sqlx::PgPool::connect(&raw_url)
                .await
                .context("connect to postgres admin URL")
        }
    })?;
    let schema = format!("volt_core_retention_{}", uuid::Uuid::now_v7().simple());

    run_datastore_future({
        let admin_pool = admin_pool.clone();
        let schema = schema.clone();
        async move {
            sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
                .execute(&admin_pool)
                .await
                .context("create postgres test schema")?;
            Ok(())
        }
    })?;

    let result = (|| {
        let temp = tempdir()?;
        let mut config = test_config(temp.path().join("volt.sqlite3"));
        config.datastore_url = Some(postgres_url_with_search_path(&raw_url, &schema)?);
        case(config, temp.path())
    })();

    run_datastore_future({
        let schema = schema.clone();
        async move {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "DROP SCHEMA IF EXISTS {schema} CASCADE"
            )))
            .execute(&admin_pool)
            .await
            .context("drop postgres test schema")?;
            Ok(())
        }
    })?;

    result
}

async fn run_async_datastore_case<F, Fut>(case: F) -> Result<()>
where
    F: Fn(AppConfig, std::path::PathBuf, DatastoreEngine) -> Fut + Copy,
    Fut: std::future::Future<Output = Result<()>>,
{
    run_sqlite_async_case(|config, root| case(config, root, DatastoreEngine::Sqlite)).await?;
    run_postgres_async_case(|config, root| case(config, root, DatastoreEngine::Postgres)).await
}

async fn run_sqlite_async_case<F, Fut>(case: F) -> Result<()>
where
    F: FnOnce(AppConfig, std::path::PathBuf) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    let temp = tempdir()?;
    let root = temp.path().to_path_buf();
    case(test_config(root.join("volt.sqlite3")), root).await
}

async fn run_postgres_async_case<F, Fut>(case: F) -> Result<()>
where
    F: FnOnce(AppConfig, std::path::PathBuf) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    let Some(raw_url) = std::env::var("VOLT_TEST_POSTGRES_URL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    else {
        eprintln!("skipping PostgreSQL retention core smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_core_retention_{}", uuid::Uuid::now_v7().simple());

    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&admin_pool)
        .await
        .context("create postgres test schema")?;

    let result = {
        let temp = tempdir()?;
        let root = temp.path().to_path_buf();
        let mut config = test_config(root.join("volt.sqlite3"));
        config.datastore_url = Some(postgres_url_with_search_path(&raw_url, &schema)?);
        case(config, root).await
    };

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

fn event_topics(app: &App) -> Result<Vec<String>> {
    let event_log = app.datastore().event_log_store();
    run_datastore_future(async move { event_log.list_topics().await })
}

fn latest_event_sequence(app: &App) -> Result<u64> {
    let event_log = app.datastore().event_log_store();
    run_datastore_future(async move { event_log.latest_sequence().await })
}

fn retained_event_count(app: &App) -> Result<u64> {
    Ok(app
        .event_log_stats(&app.system_actor())?
        .retained_event_count)
}

fn retained_audit_count(app: &App) -> Result<u64> {
    let (_, total_count) = app.audit_log(
        &app.system_actor(),
        AuditLogFilter::default(),
        AuditLogPage::default(),
    )?;
    Ok(total_count)
}

fn set_all_event_times(app: &App, occurred_at_ms: u64) -> Result<()> {
    if let Some(sqlite) = app.datastore().sqlite_services() {
        let pool = sqlite.pool().clone();
        return run_datastore_future(async move {
            sqlx::query("update event_log set occurred_at_ms = ?")
                .bind(i64::try_from(occurred_at_ms)?)
                .execute(&pool)
                .await?;
            sqlx::query("update audit_log set occurred_at_ms = ?")
                .bind(i64::try_from(occurred_at_ms)?)
                .execute(&pool)
                .await?;
            Ok(())
        });
    }
    if let Some(postgres) = app.datastore().postgres_services() {
        let pool = postgres.pool().clone();
        return run_datastore_future(async move {
            sqlx::query("update event_log set occurred_at_ms = $1")
                .bind(i64::try_from(occurred_at_ms)?)
                .execute(&pool)
                .await?;
            sqlx::query("update audit_log set occurred_at_ms = $1")
                .bind(i64::try_from(occurred_at_ms)?)
                .execute(&pool)
                .await?;
            Ok(())
        });
    }
    anyhow::bail!("no active datastore service");
}

fn run_datastore_future<T, Fut>(future: Fut) -> Result<T>
where
    T: Send + 'static,
    Fut: std::future::Future<Output = Result<T>> + Send + 'static,
{
    if tokio::runtime::Handle::try_current().is_ok() {
        let thread = std::thread::Builder::new().name("volt-test-retention-sql".to_string());
        return thread
            .spawn(move || {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?
                    .block_on(future)
            })?
            .join()
            .map_err(|_| anyhow::anyhow!("retention datastore thread panicked"))?;
    }

    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(future)
}

#[test]
fn retention_prunes_old_events_in_batches_and_is_idempotent() -> Result<()> {
    run_datastore_case(retention_prunes_old_events_in_batches_and_is_idempotent_case)
}

fn retention_prunes_old_events_in_batches_and_is_idempotent_case(
    config: AppConfig,
    _root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config.clone(), expected_engine)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    app.create_user(CreateUserCommand {
        username: "viewer".to_string(),
        display_name: "Viewer".to_string(),
        password: "secret-password".to_string(),
        role: AssignableRole::User,
    })?;

    set_all_event_times(&app, 0)?;

    let retention = retention_for_config(config, expected_engine)?;
    let first = retention.prune_before(1, 1)?;
    let second = retention.prune_before(1, 1)?;

    let event_count = retained_event_count(&app)?;
    let audit_count = retained_audit_count(&app)?;

    assert_eq!(first.deleted_event_count, 2);
    assert_eq!(second.deleted_event_count, 0);
    assert_eq!(event_count, 0);
    assert_eq!(audit_count, 0);
    Ok(())
}

#[test]
fn full_prune_preserves_monotonic_live_and_durable_sequences() -> Result<()> {
    run_datastore_case(full_prune_preserves_monotonic_live_and_durable_sequences_case)
}

fn full_prune_preserves_monotonic_live_and_durable_sequences_case(
    config: AppConfig,
    _root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config.clone(), expected_engine)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;

    let previous_max_sequence = latest_event_sequence(&app)?;
    set_all_event_times(&app, 0)?;

    retention_for_config(config.clone(), expected_engine)?.prune_before(1, 5_000)?;

    let reloaded_app = app_for_config(config, expected_engine)?;
    let live = reloaded_app.publish_system_event("system.reloaded")?;
    let created = reloaded_app.create_user(CreateUserCommand {
        username: "viewer".to_string(),
        display_name: "Viewer".to_string(),
        password: "secret-password".to_string(),
        role: AssignableRole::User,
    })?;
    assert_eq!(created.username, "viewer");

    let new_max_sequence = latest_event_sequence(&reloaded_app)?;

    assert!(live.sequence > previous_max_sequence);
    assert!(new_max_sequence > previous_max_sequence);
    Ok(())
}

#[tokio::test]
async fn server_background_tasks_register_event_log_prune_job_without_immediate_prune() -> Result<()>
{
    run_async_datastore_case(
        server_background_tasks_register_event_log_prune_job_without_immediate_prune_case,
    )
    .await
}

async fn server_background_tasks_register_event_log_prune_job_without_immediate_prune_case(
    config: AppConfig,
    _root: std::path::PathBuf,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;

    set_all_event_times(&app, 0)?;

    app.start_server_background_tasks();
    tokio::time::sleep(Duration::from_millis(200)).await;

    let prune_event_count = event_topics(&app)?
        .into_iter()
        .filter(|topic| topic == "operations.event_log_pruned")
        .count();
    let job_exists = app
        .job(&app.system_actor(), "operations.event_log_prune")?
        .is_some();

    assert_eq!(prune_event_count, 0);
    assert!(job_exists);
    Ok(())
}

#[tokio::test]
async fn server_background_tasks_skip_prune_event_when_nothing_is_deleted() -> Result<()> {
    run_async_datastore_case(server_background_tasks_skip_prune_event_when_nothing_is_deleted_case)
        .await
}

async fn server_background_tasks_skip_prune_event_when_nothing_is_deleted_case(
    config: AppConfig,
    _root: std::path::PathBuf,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;

    app.start_server_background_tasks();
    tokio::time::sleep(Duration::from_millis(200)).await;

    let prune_event_count = event_topics(&app)?
        .into_iter()
        .filter(|topic| topic == "operations.event_log_pruned")
        .count();

    assert_eq!(prune_event_count, 0);
    Ok(())
}
