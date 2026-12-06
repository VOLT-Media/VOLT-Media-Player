use anyhow::{Context, Result};
use tempfile::tempdir;
use volt_model::events::envelope::EventEnvelope;
use volt_model::library::LibraryRootAdded;
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::persistence::datastore::DatastoreEngine;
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

fn app_for_config(config: AppConfig, expected_engine: Option<DatastoreEngine>) -> Result<App> {
    let app = App::new(config)?;
    if let Some(expected_engine) = expected_engine {
        assert_eq!(app.datastore().engine(), expected_engine);
    }
    Ok(app)
}

fn run_sqlite_case<F>(case: F) -> Result<()>
where
    F: FnOnce(AppConfig, &std::path::Path) -> Result<()>,
{
    let temp = tempdir()?;
    case(test_config(temp.path().join("volt.sqlite3")), temp.path())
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

fn run_postgres_case<F>(case: F) -> Result<()>
where
    F: FnOnce(AppConfig, &std::path::Path) -> Result<()>,
{
    let Some(raw_url) = std::env::var("VOLT_TEST_POSTGRES_URL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    else {
        eprintln!("skipping PostgreSQL library root core smoke; VOLT_TEST_POSTGRES_URL is not set");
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
    let schema = format!("volt_core_library_root_{}", uuid::Uuid::now_v7().simple());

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
        eprintln!("skipping PostgreSQL library root core smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_core_library_root_{}", uuid::Uuid::now_v7().simple());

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

fn durable_events(app: &App) -> Result<Vec<EventEnvelope>> {
    let event_log = app.datastore().event_log_store();
    run_datastore_future(async move { event_log.list_events().await })
}

fn run_datastore_future<T, Fut>(future: Fut) -> Result<T>
where
    T: Send + 'static,
    Fut: std::future::Future<Output = Result<T>> + Send + 'static,
{
    if tokio::runtime::Handle::try_current().is_ok() {
        let thread = std::thread::Builder::new().name("volt-test-library-root-sql".to_string());
        return thread
            .spawn(move || {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?
                    .block_on(future)
            })?
            .join()
            .map_err(|_| anyhow::anyhow!("library root datastore thread panicked"))?;
    }

    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(future)
}

fn create_library_path(base: &std::path::Path, name: &str) -> Result<String> {
    let path = base.join("media").join(name);
    std::fs::create_dir_all(&path)?;
    Ok(path.canonicalize()?.to_string_lossy().into_owned())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}

#[test]
fn adding_a_library_root_persists_and_returns_a_stable_id() -> Result<()> {
    run_sqlite_case(|config, root| {
        adding_a_library_root_persists_and_returns_a_stable_id_case(
            config,
            root,
            DatastoreEngine::Sqlite,
        )
    })
}

#[test]
fn adding_a_library_root_persists_and_returns_a_stable_id_with_postgres_when_env_url_is_available()
-> Result<()> {
    run_postgres_case(|config, root| {
        adding_a_library_root_persists_and_returns_a_stable_id_case(
            config,
            root,
            DatastoreEngine::Postgres,
        )
    })
}

fn adding_a_library_root_persists_and_returns_a_stable_id_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, Some(expected_engine))?;
    let actor = app.system_actor();
    let movies_path = create_library_path(root, "movies")?;

    let created = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Movies".to_string(),
            path: movies_path.clone(),
            collection_type: None,
        },
    )?;
    let listed = app.library_roots(&actor)?;

    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0], created);
    Ok(())
}

#[test]
fn listing_roots_after_creation_returns_the_new_root() -> Result<()> {
    run_sqlite_case(|config, root| {
        listing_roots_after_creation_returns_the_new_root_case(
            config,
            root,
            DatastoreEngine::Sqlite,
        )
    })
}

#[test]
fn listing_roots_after_creation_returns_the_new_root_with_postgres_when_env_url_is_available()
-> Result<()> {
    run_postgres_case(|config, root| {
        listing_roots_after_creation_returns_the_new_root_case(
            config,
            root,
            DatastoreEngine::Postgres,
        )
    })
}

fn listing_roots_after_creation_returns_the_new_root_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, Some(expected_engine))?;
    let actor = app.system_actor();
    let tv_path = create_library_path(root, "tv")?;

    let created = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "TV".to_string(),
            path: tv_path,
            collection_type: None,
        },
    )?;

    let roots = app.library_roots(&actor)?;
    assert_eq!(roots, vec![created]);
    Ok(())
}

#[test]
fn restarting_with_the_same_sqlite_file_preserves_the_same_root_id() -> Result<()> {
    run_sqlite_case(|config, root| {
        restarting_with_the_same_datastore_preserves_the_same_root_id_case(
            config,
            root,
            DatastoreEngine::Sqlite,
        )
    })
}

#[test]
fn restarting_with_the_same_postgres_datastore_preserves_the_same_root_id_when_env_url_is_available()
-> Result<()> {
    run_postgres_case(|config, root| {
        restarting_with_the_same_datastore_preserves_the_same_root_id_case(
            config,
            root,
            DatastoreEngine::Postgres,
        )
    })
}

fn restarting_with_the_same_datastore_preserves_the_same_root_id_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let movies_path = create_library_path(root, "movies")?;

    let first = app_for_config(config.clone(), Some(expected_engine))?;
    let first_actor = first.system_actor();
    let created = first.add_library_root(
        &first_actor,
        AddLibraryRoot {
            name: "Movies".to_string(),
            path: movies_path.clone(),
            collection_type: None,
        },
    )?;
    drop(first);

    let second = app_for_config(config, Some(expected_engine))?;
    let second_actor = second.system_actor();
    let roots = second.library_roots(&second_actor)?;

    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0].id, created.id);
    assert_eq!(roots[0].name, created.name);
    assert_eq!(roots[0].path, created.path);
    Ok(())
}

#[test]
fn restarting_with_the_same_sqlite_file_preserves_root_collection_type() -> Result<()> {
    run_sqlite_case(|config, root| {
        restarting_with_the_same_datastore_preserves_root_collection_type_case(
            config,
            root,
            DatastoreEngine::Sqlite,
        )
    })
}

#[test]
fn restarting_with_the_same_postgres_datastore_preserves_root_collection_type_when_env_url_is_available()
-> Result<()> {
    run_postgres_case(|config, root| {
        restarting_with_the_same_datastore_preserves_root_collection_type_case(
            config,
            root,
            DatastoreEngine::Postgres,
        )
    })
}

fn restarting_with_the_same_datastore_preserves_root_collection_type_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let series_path = create_library_path(root, "series")?;

    let first = app_for_config(config.clone(), Some(expected_engine))?;
    let first_actor = first.system_actor();
    first.add_library_root(
        &first_actor,
        AddLibraryRoot {
            name: "Series".to_string(),
            path: series_path.clone(),
            collection_type: Some("tvshows".to_string()),
        },
    )?;
    drop(first);

    let second = app_for_config(config, Some(expected_engine))?;
    let second_actor = second.system_actor();
    let roots = second.library_roots(&second_actor)?;

    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0].name, "Series");
    assert_eq!(roots[0].collection_type.as_deref(), Some("tvshows"));
    Ok(())
}

#[test]
fn duplicate_paths_fail() -> Result<()> {
    run_sqlite_case(|config, root| duplicate_paths_fail_case(config, root, DatastoreEngine::Sqlite))
}

#[test]
fn duplicate_paths_fail_with_postgres_when_env_url_is_available() -> Result<()> {
    run_postgres_case(|config, root| {
        duplicate_paths_fail_case(config, root, DatastoreEngine::Postgres)
    })
}

fn duplicate_paths_fail_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, Some(expected_engine))?;
    let actor = app.system_actor();
    let movies_path = create_library_path(root, "movies")?;

    app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Movies".to_string(),
            path: movies_path.clone(),
            collection_type: None,
        },
    )?;

    let error = app
        .add_library_root(
            &actor,
            AddLibraryRoot {
                name: "Also Movies".to_string(),
                path: format!("   {}   ", movies_path),
                collection_type: None,
            },
        )
        .expect_err("duplicate path should fail");

    assert!(error.to_string().contains("already exists"));
    Ok(())
}

#[test]
fn empty_name_fails() -> Result<()> {
    run_sqlite_case(|config, root| empty_name_fails_case(config, root, DatastoreEngine::Sqlite))
}

#[test]
fn empty_name_fails_with_postgres_when_env_url_is_available() -> Result<()> {
    run_postgres_case(|config, root| empty_name_fails_case(config, root, DatastoreEngine::Postgres))
}

fn empty_name_fails_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, Some(expected_engine))?;
    let actor = app.system_actor();
    let movies_path = create_library_path(root, "movies")?;

    let error = app
        .add_library_root(
            &actor,
            AddLibraryRoot {
                name: "   ".to_string(),
                path: movies_path,
                collection_type: None,
            },
        )
        .expect_err("empty name should fail");

    assert!(error.to_string().contains("name cannot be empty"));
    Ok(())
}

#[test]
fn empty_path_fails() -> Result<()> {
    run_sqlite_case(|config, _root| empty_path_fails_case(config, DatastoreEngine::Sqlite))
}

#[test]
fn empty_path_fails_with_postgres_when_env_url_is_available() -> Result<()> {
    run_postgres_case(|config, _root| empty_path_fails_case(config, DatastoreEngine::Postgres))
}

fn empty_path_fails_case(config: AppConfig, expected_engine: DatastoreEngine) -> Result<()> {
    let app = app_for_config(config, Some(expected_engine))?;
    let actor = app.system_actor();

    let error = app
        .add_library_root(
            &actor,
            AddLibraryRoot {
                name: "Movies".to_string(),
                path: "   ".to_string(),
                collection_type: None,
            },
        )
        .expect_err("empty path should fail");

    assert!(error.to_string().contains("path cannot be empty"));
    Ok(())
}

#[test]
fn relative_path_fails() -> Result<()> {
    run_sqlite_case(|config, root| relative_path_fails_case(config, root, DatastoreEngine::Sqlite))
}

#[test]
fn relative_path_fails_with_postgres_when_env_url_is_available() -> Result<()> {
    run_postgres_case(|config, root| {
        relative_path_fails_case(config, root, DatastoreEngine::Postgres)
    })
}

fn relative_path_fails_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, Some(expected_engine))?;
    let actor = app.system_actor();
    std::fs::create_dir_all(root.join("media").join("movies"))?;

    let error = app
        .add_library_root(
            &actor,
            AddLibraryRoot {
                name: "Movies".to_string(),
                path: "media/movies".to_string(),
                collection_type: None,
            },
        )
        .expect_err("relative path should fail");

    assert!(error.to_string().contains("must be absolute"));
    Ok(())
}

#[test]
fn absolute_paths_are_canonicalized_before_persisting() -> Result<()> {
    run_sqlite_case(|config, root| {
        absolute_paths_are_canonicalized_before_persisting_case(
            config,
            root,
            DatastoreEngine::Sqlite,
        )
    })
}

#[test]
fn absolute_paths_are_canonicalized_before_persisting_with_postgres_when_env_url_is_available()
-> Result<()> {
    run_postgres_case(|config, root| {
        absolute_paths_are_canonicalized_before_persisting_case(
            config,
            root,
            DatastoreEngine::Postgres,
        )
    })
}

fn absolute_paths_are_canonicalized_before_persisting_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, Some(expected_engine))?;
    let actor = app.system_actor();
    let canonical_path = create_library_path(root, "movies")?;
    let traversal_path = root
        .join("media")
        .join("movies")
        .join("..")
        .join("movies")
        .to_string_lossy()
        .into_owned();

    let created = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Movies".to_string(),
            path: traversal_path,
            collection_type: None,
        },
    )?;

    assert_eq!(created.path, canonical_path);
    Ok(())
}

#[test]
fn nonexistent_absolute_path_fails() -> Result<()> {
    run_sqlite_case(|config, root| {
        nonexistent_absolute_path_fails_case(config, root, DatastoreEngine::Sqlite)
    })
}

#[test]
fn nonexistent_absolute_path_fails_with_postgres_when_env_url_is_available() -> Result<()> {
    run_postgres_case(|config, root| {
        nonexistent_absolute_path_fails_case(config, root, DatastoreEngine::Postgres)
    })
}

fn nonexistent_absolute_path_fails_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, Some(expected_engine))?;
    let actor = app.system_actor();
    let missing_path = root.join("media").join("missing");

    let error = app
        .add_library_root(
            &actor,
            AddLibraryRoot {
                name: "Missing".to_string(),
                path: missing_path.to_string_lossy().into_owned(),
                collection_type: None,
            },
        )
        .expect_err("missing path should fail");

    assert!(error.to_string().contains("must exist and be accessible"));
    Ok(())
}

#[test]
fn creating_a_root_writes_one_matching_event_log_row() -> Result<()> {
    run_sqlite_case(|config, root| {
        creating_a_root_writes_one_matching_event_log_row_case(
            config,
            root,
            DatastoreEngine::Sqlite,
        )
    })
}

#[test]
fn creating_a_root_writes_one_matching_event_log_row_with_postgres_when_env_url_is_available()
-> Result<()> {
    run_postgres_case(|config, root| {
        creating_a_root_writes_one_matching_event_log_row_case(
            config,
            root,
            DatastoreEngine::Postgres,
        )
    })
}

fn creating_a_root_writes_one_matching_event_log_row_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, Some(expected_engine))?;
    let actor = app.system_actor();
    let movies_path = create_library_path(root, "movies")?;

    let created = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Movies".to_string(),
            path: movies_path,
            collection_type: None,
        },
    )?;

    let events = durable_events(&app)?;
    let event = events.first().expect("one durable event should be present");

    assert_eq!(events.len(), 1);
    assert_eq!(event.topic.0, volt_model::library::LIBRARY_ROOT_ADDED_TOPIC);

    let payload: LibraryRootAdded = serde_json::from_value(event.payload.clone())?;
    assert_eq!(payload.root, created);
    Ok(())
}

#[tokio::test]
async fn durable_event_sequence_comes_from_the_database_not_the_live_counter() -> Result<()> {
    run_sqlite_async_case(|config, root| async move {
        durable_event_sequence_comes_from_the_database_not_the_live_counter_case(
            config,
            &root,
            DatastoreEngine::Sqlite,
        )
        .await
    })
    .await
}

#[tokio::test]
async fn durable_event_sequence_comes_from_the_database_not_the_live_counter_with_postgres_when_env_url_is_available()
-> Result<()> {
    run_postgres_async_case(|config, root| async move {
        durable_event_sequence_comes_from_the_database_not_the_live_counter_case(
            config,
            &root,
            DatastoreEngine::Postgres,
        )
        .await
    })
    .await
}

async fn durable_event_sequence_comes_from_the_database_not_the_live_counter_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, Some(expected_engine))?;
    let actor = app.system_actor();
    let mut receiver = app.event_bus().subscribe();
    let movies_path = create_library_path(root, "movies")?;

    app.publish_system_event("placeholder.event")?;
    let placeholder = receiver.recv().await?;
    assert_eq!(placeholder.sequence, 1);

    app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Movies".to_string(),
            path: movies_path,
            collection_type: None,
        },
    )?;

    let durable = receiver.recv().await?;
    let sequence = durable_events(&app)?
        .first()
        .expect("one durable event should be present")
        .sequence;

    assert_eq!(sequence, 1);
    assert_eq!(durable.sequence, sequence);
    Ok(())
}

#[tokio::test]
async fn successful_add_emits_the_same_event_live_that_was_recorded_durably() -> Result<()> {
    run_sqlite_async_case(|config, root| async move {
        successful_add_emits_the_same_event_live_that_was_recorded_durably_case(
            config,
            &root,
            DatastoreEngine::Sqlite,
        )
        .await
    })
    .await
}

#[tokio::test]
async fn successful_add_emits_the_same_event_live_that_was_recorded_durably_with_postgres_when_env_url_is_available()
-> Result<()> {
    run_postgres_async_case(|config, root| async move {
        successful_add_emits_the_same_event_live_that_was_recorded_durably_case(
            config,
            &root,
            DatastoreEngine::Postgres,
        )
        .await
    })
    .await
}

async fn successful_add_emits_the_same_event_live_that_was_recorded_durably_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, Some(expected_engine))?;
    let actor = app.system_actor();
    let mut receiver = app.event_bus().subscribe();
    let movies_path = create_library_path(root, "movies")?;

    let created = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Movies".to_string(),
            path: movies_path,
            collection_type: None,
        },
    )?;

    let live = receiver.recv().await?;
    let durable = durable_events(&app)?
        .into_iter()
        .next()
        .expect("one durable event should be present");

    let payload: LibraryRootAdded = serde_json::from_value(durable.payload.clone())?;

    assert_eq!(live.sequence, durable.sequence);
    assert_eq!(live.id, durable.id);
    assert_eq!(live.topic, durable.topic);
    assert_eq!(payload.root, created);
    assert_eq!(live.payload, serde_json::to_value(payload)?);
    Ok(())
}

#[tokio::test]
async fn live_events_advance_past_the_latest_durable_sequence() -> Result<()> {
    run_sqlite_async_case(|config, root| async move {
        live_events_advance_past_the_latest_durable_sequence_case(
            config,
            &root,
            DatastoreEngine::Sqlite,
        )
        .await
    })
    .await
}

#[tokio::test]
async fn live_events_advance_past_the_latest_durable_sequence_with_postgres_when_env_url_is_available()
-> Result<()> {
    run_postgres_async_case(|config, root| async move {
        live_events_advance_past_the_latest_durable_sequence_case(
            config,
            &root,
            DatastoreEngine::Postgres,
        )
        .await
    })
    .await
}

async fn live_events_advance_past_the_latest_durable_sequence_case(
    config: AppConfig,
    root: &std::path::Path,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = app_for_config(config, Some(expected_engine))?;
    let actor = app.system_actor();
    let mut receiver = app.event_bus().subscribe();
    let movies_path = create_library_path(root, "movies")?;

    app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Movies".to_string(),
            path: movies_path,
            collection_type: None,
        },
    )?;
    let durable = receiver.recv().await?;

    app.publish_system_event("placeholder.event")?;
    let live = receiver.recv().await?;

    assert_eq!(durable.sequence, 1);
    assert_eq!(live.sequence, 2);
    Ok(())
}
