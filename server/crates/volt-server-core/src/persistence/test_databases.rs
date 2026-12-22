//! For tests whose SQL has to work on both databases.

use anyhow::Result;
use uuid::Uuid;

use super::assembly::DatastoreAssembly;
use super::migrations::MigrationMode;
use super::sql::blocking::wait_for_sql;
use super::sql::runtime::StoreDatastore;
use crate::AppConfig;

/// Runs `case` on a new SQLite database and, when `VOLT_TEST_POSTGRES_URL` names a test
/// server, on a new PostgreSQL schema.
pub(crate) fn on_each_database(
    case: impl Fn(AppConfig, StoreDatastore) -> Result<()>,
) -> Result<()> {
    run(None, &case)?;
    let Some(url) = std::env::var("VOLT_TEST_POSTGRES_URL")
        .ok()
        .filter(|url| !url.trim().is_empty())
    else {
        return Ok(());
    };
    let schema = format!("volt_core_{}", Uuid::now_v7().simple());
    administer(&url, format!("CREATE SCHEMA {schema}"))?;
    let mut scoped = url::Url::parse(&url)?;
    scoped
        .query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    let result = run(Some(scoped.to_string()), &case);
    administer(&url, format!("DROP SCHEMA {schema} CASCADE"))?;
    result
}

fn run(
    datastore_url: Option<String>,
    case: &impl Fn(AppConfig, StoreDatastore) -> Result<()>,
) -> Result<()> {
    let root = tempfile::tempdir()?;
    let config = AppConfig {
        database_path: root.path().join("volt.sqlite3"),
        datastore_url,
        ..Default::default()
    };
    let connection = config.datastore_config(MigrationMode::Apply)?;
    let datastore =
        wait_for_sql(async move { Ok(DatastoreAssembly::connect(connection).await?.datastore()) })?;
    case(config, datastore)
}

fn administer(url: &str, statement: String) -> Result<()> {
    let url = url.to_string();
    wait_for_sql(async move {
        let pool = sqlx::PgPool::connect(&url).await?;
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .execute(&pool)
            .await?;
        pool.close().await;
        Ok(())
    })
}
