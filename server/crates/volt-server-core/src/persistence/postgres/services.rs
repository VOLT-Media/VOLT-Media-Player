use anyhow::{Context, Result};
use sqlx::ConnectOptions;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use tracing::log::LevelFilter;

use crate::persistence::migrations::MigrationMode;
use crate::persistence::sql::runtime::StoreDatastore;

const DEFAULT_POSTGRES_MAX_CONNECTIONS: u32 = 16;
const MAX_POSTGRES_CONNECTIONS_CAP: u32 = 128;
const POSTGRES_SLOW_STATEMENT_WARN_MS: u64 = 1000;

fn postgres_max_connections_from_env() -> u32 {
    std::env::var("VOLT_POSTGRES_MAX_CONNECTIONS")
        .ok()
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(DEFAULT_POSTGRES_MAX_CONNECTIONS)
        .clamp(1, MAX_POSTGRES_CONNECTIONS_CAP)
}

#[derive(Clone)]
pub struct PostgresServices {
    pool: sqlx::PgPool,
}

impl PostgresServices {
    pub async fn new_with_mode(
        database_url: impl AsRef<str>,
        migration_mode: MigrationMode,
    ) -> Result<Self> {
        let mut connect_options: PgConnectOptions = database_url
            .as_ref()
            .parse()
            .context("invalid PostgreSQL database URL")?;
        connect_options = connect_options.log_slow_statements(
            LevelFilter::Warn,
            std::time::Duration::from_millis(POSTGRES_SLOW_STATEMENT_WARN_MS),
        );

        let pool = PgPoolOptions::new()
            .max_connections(postgres_max_connections_from_env())
            .connect_with(connect_options)
            .await
            .context("cannot open PostgreSQL database")?;

        super::migrations::run_migrations(&pool, migration_mode).await?;

        Ok(Self { pool })
    }

    pub fn pool(&self) -> &sqlx::PgPool {
        &self.pool
    }

    pub fn datastore(&self) -> StoreDatastore {
        StoreDatastore::Postgres {
            pool: self.pool.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use anyhow::{Context, Result};

    use super::*;

    #[tokio::test]
    async fn postgres_blank_install_smoke_from_env_url() -> Result<()> {
        let Some(raw_url) = std::env::var("VOLT_TEST_POSTGRES_URL")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
        else {
            eprintln!("skipping PostgreSQL smoke test; VOLT_TEST_POSTGRES_URL is not set");
            return Ok(());
        };

        let admin_pool = sqlx::PgPool::connect(&raw_url)
            .await
            .context("connect to postgres admin URL")?;
        let schema = format!("volt_test_{}", uuid::Uuid::now_v7().simple());

        sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
            .execute(&admin_pool)
            .await
            .context("create postgres test schema")?;

        let result = async {
            let schema_url = postgres_url_with_search_path(&raw_url, &schema)?;
            let services =
                PostgresServices::new_with_mode(schema_url, MigrationMode::Apply).await?;

            let migration_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations")
                .fetch_one(services.pool())
                .await?;
            assert_eq!(
                migration_count,
                i64::from(
                    crate::persistence::migrations::MigrationPlan::default().expected_version
                )
            );

            let movies_exists: bool = sqlx::query_scalar(
                "SELECT EXISTS (
                    SELECT 1
                      FROM information_schema.tables
                     WHERE table_schema = current_schema()
                       AND table_name = 'movies'
                )",
            )
            .fetch_one(services.pool())
            .await?;
            assert!(movies_exists);

            Ok(())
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
}
