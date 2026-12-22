use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};
use sqlx::ConnectOptions;

use crate::persistence::migrations::{self, MigrationMode};
use crate::persistence::sql::runtime::StoreDatastore;

const DEFAULT_SQLITE_MAX_CONNECTIONS: u32 = 16;
const MAX_SQLITE_CONNECTIONS_CAP: u32 = 64;
const SQLITE_SLOW_STATEMENT_WARN_MS: u64 = 1000;

pub type SqliteWriterGate = Arc<tokio::sync::Mutex<()>>;

fn sqlite_max_connections_from_env() -> u32 {
    std::env::var("VOLT_SQLITE_MAX_CONNECTIONS")
        .ok()
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(DEFAULT_SQLITE_MAX_CONNECTIONS)
        .clamp(1, MAX_SQLITE_CONNECTIONS_CAP)
}

#[derive(Clone)]
pub struct SqliteServices {
    pool: sqlx::SqlitePool,
    writer_gate: SqliteWriterGate,
}

impl SqliteServices {
    pub async fn new(database_url: impl AsRef<str>) -> Result<Self> {
        Self::new_with_mode(database_url, MigrationMode::Apply).await
    }

    pub async fn new_with_mode(
        database_url: impl AsRef<str>,
        migration_mode: MigrationMode,
    ) -> Result<Self> {
        let database_url = sqlite_url_with_create(database_url.as_ref());
        let is_memory = database_url.contains(":memory:");

        if !is_memory {
            ensure_sqlite_parent_dir(&database_url)?;
        }

        let pool_options = if is_memory {
            sqlx::sqlite::SqlitePoolOptions::new()
                .max_connections(1)
                .min_connections(1)
                .idle_timeout(None)
                .max_lifetime(None)
        } else {
            sqlx::sqlite::SqlitePoolOptions::new()
                .max_connections(sqlite_max_connections_from_env())
        };

        let mut connect_options: sqlx::sqlite::SqliteConnectOptions =
            database_url.parse().with_context(|| {
                format!(
                    "invalid SQLite database URL '{}'",
                    redact_url(&database_url)
                )
            })?;
        connect_options = connect_options.log_slow_statements(
            tracing::log::LevelFilter::Warn,
            std::time::Duration::from_millis(SQLITE_SLOW_STATEMENT_WARN_MS),
        );
        if !is_memory {
            connect_options = connect_options
                .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
                .busy_timeout(std::time::Duration::from_millis(10_000));
        }

        let pool = pool_options
            .connect_with(connect_options)
            .await
            .with_context(|| {
                format!(
                    "VOLT cannot open its database at {}. Check that the folder exists and that the \
                     account VOLT runs as may write to it (in Docker, that is user 10001)",
                    redact_url(&database_url)
                )
            })?;

        migrations::sqlite::run_migrations(&pool, migration_mode).await?;

        Ok(Self {
            pool,
            writer_gate: Arc::new(tokio::sync::Mutex::new(())),
        })
    }

    pub fn pool(&self) -> &sqlx::SqlitePool {
        &self.pool
    }

    pub fn datastore(&self) -> StoreDatastore {
        StoreDatastore::Sqlite {
            pool: self.pool.clone(),
            writer_gate: self.writer_gate.clone(),
        }
    }
}

pub fn sqlite_url_with_create(path_or_url: &str) -> String {
    if path_or_url.starts_with("sqlite:") {
        if path_or_url.contains('?') {
            format!("{path_or_url}&mode=rwc")
        } else {
            format!("{path_or_url}?mode=rwc")
        }
    } else {
        format!("sqlite://{path_or_url}?mode=rwc")
    }
}

fn ensure_sqlite_parent_dir(database_url: &str) -> Result<()> {
    let Some(file_path) = database_url
        .strip_prefix("sqlite://")
        .or_else(|| database_url.strip_prefix("sqlite:"))
    else {
        return Ok(());
    };
    let file_path = file_path.split('?').next().unwrap_or(file_path);
    let db_file = Path::new(file_path);
    if let Some(parent) = db_file.parent()
        && !parent.as_os_str().is_empty()
        && !parent.exists()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("cannot create database directory {}", parent.display()))?;
    }
    Ok(())
}

fn redact_url(url: &str) -> String {
    url.to_string()
}

#[cfg(test)]
mod tests {
    use anyhow::Result;
    use sqlx::Row;

    use super::*;

    #[tokio::test]
    async fn sqlite_services_apply_catalog_baseline_and_ledger() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let database_url = format!("sqlite://{}", temp.path().join("volt.sqlite3").display());
        let services = SqliteServices::new_with_mode(database_url, MigrationMode::Apply).await?;

        let migration_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations")
            .fetch_one(services.pool())
            .await?;
        assert_eq!(
            migration_count,
            i64::from(migrations::MigrationPlan::default().expected_version)
        );

        let movies_table: i64 = sqlx::query_scalar(
            "SELECT COUNT(*)
               FROM sqlite_master
              WHERE type = 'table'
                AND name = 'movies'",
        )
        .fetch_one(services.pool())
        .await?;
        assert_eq!(movies_table, 1);

        let user_version_row = sqlx::query("PRAGMA user_version")
            .fetch_one(services.pool())
            .await?;
        let user_version: i64 = user_version_row.try_get(0)?;
        assert_eq!(user_version, 10);

        Ok(())
    }
}
