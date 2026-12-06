#![allow(dead_code)]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use chrono::{DateTime, Utc};
use serde_json::Value as JsonValue;
use sqlx::postgres::{PgArguments, PgPool, PgRow};
use sqlx::query::Query;
use sqlx::sqlite::{SqliteArguments, SqlitePool, SqliteRow};
use sqlx::types::Json;
use sqlx::{Postgres, Row, Sqlite, Transaction};
use tokio::sync::Mutex;

use super::common::parse_utc_datetime;

const SQLITE_BUSY_RETRY_DELAYS: [Duration; 5] = [
    Duration::from_millis(50),
    Duration::from_millis(100),
    Duration::from_millis(250),
    Duration::from_millis(500),
    Duration::from_millis(1000),
];
const SQLITE_BUSY_RETRY_HARD_CAP: Duration = Duration::from_secs(120);

#[derive(Debug, Clone)]
pub enum StoreDatastore {
    Sqlite {
        pool: SqlitePool,
        writer_gate: Arc<Mutex<()>>,
    },
    Postgres {
        pool: PgPool,
    },
}

impl StoreDatastore {
    pub(crate) fn read_exec(&self) -> SqlExec<'_, '_> {
        match self {
            Self::Sqlite { pool, .. } => SqlExec::Target(SqlTarget::Sqlite(pool)),
            Self::Postgres { pool } => SqlExec::Target(SqlTarget::Postgres(pool)),
        }
    }
}

pub(crate) enum SqlTarget<'a> {
    Sqlite(&'a SqlitePool),
    Postgres(&'a PgPool),
}

pub(crate) enum SqlExec<'tx, 'db> {
    Target(SqlTarget<'db>),
    Tx(&'tx mut SqlTx<'db>),
}

pub(crate) type TxFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + Send + 'a>>;

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub(crate) enum SqlArg {
    Text(String),
    OptText(Option<String>),
    I32(i32),
    I64(i64),
    F64(f64),
    OptI32(Option<i32>),
    OptI64(Option<i64>),
    OptF64(Option<f64>),
    Bool(bool),
    OptBool(Option<bool>),
    Timestamp(DateTime<Utc>),
    OptTimestamp(Option<DateTime<Utc>>),
    Json(JsonValue),
    OptJson(Option<JsonValue>),
    OptBytes(Option<Vec<u8>>),
}

#[derive(Clone, Copy, Debug)]
enum PlaceholderDialect {
    Sqlite,
    Postgres,
}

pub(crate) enum SqlRow {
    Sqlite(SqliteRow),
    Postgres(PgRow),
}

pub(crate) enum SqlTx<'db> {
    Sqlite(Transaction<'db, Sqlite>),
    Postgres(Transaction<'db, Postgres>),
}

pub(crate) struct SqlRuntime;

impl SqlRuntime {
    pub(crate) async fn run_serialized_sqlite<T, Op, Fut>(
        datastore: &StoreDatastore,
        op_name: &'static str,
        mut op: Op,
    ) -> Result<T>
    where
        T: Send,
        Op: FnMut(SqlitePool) -> Fut + Send,
        Fut: Future<Output = Result<T>> + Send,
    {
        let StoreDatastore::Sqlite { pool, writer_gate } = datastore else {
            bail!("operation `{op_name}` requires sqlite datastore");
        };

        let _guard = writer_gate.lock().await;
        run_with_sqlite_busy_retries(op_name, || op(pool.clone())).await
    }

    pub(crate) async fn execute(
        exec: SqlExec<'_, '_>,
        template: &str,
        args: &[SqlArg],
    ) -> Result<u64> {
        match exec {
            SqlExec::Target(SqlTarget::Sqlite(pool)) => {
                let sql = render_sql(template, PlaceholderDialect::Sqlite, args.len())?;
                let query = bind_sqlite(sqlx::query(sqlx::AssertSqlSafe(&*sql)), args);
                Ok(query.execute(pool).await?.rows_affected())
            }
            SqlExec::Target(SqlTarget::Postgres(pool)) => {
                let sql = render_sql(template, PlaceholderDialect::Postgres, args.len())?;
                let query = bind_postgres(sqlx::query(sqlx::AssertSqlSafe(&*sql)), args);
                Ok(query.execute(pool).await?.rows_affected())
            }
            SqlExec::Tx(tx) => tx.execute(template, args).await,
        }
    }

    pub(crate) async fn fetch_optional(
        exec: SqlExec<'_, '_>,
        template: &str,
        args: &[SqlArg],
    ) -> Result<Option<SqlRow>> {
        match exec {
            SqlExec::Target(SqlTarget::Sqlite(pool)) => {
                let sql = render_sql(template, PlaceholderDialect::Sqlite, args.len())?;
                let query = bind_sqlite(sqlx::query(sqlx::AssertSqlSafe(&*sql)), args);
                Ok(query.fetch_optional(pool).await?.map(SqlRow::Sqlite))
            }
            SqlExec::Target(SqlTarget::Postgres(pool)) => {
                let sql = render_sql(template, PlaceholderDialect::Postgres, args.len())?;
                let query = bind_postgres(sqlx::query(sqlx::AssertSqlSafe(&*sql)), args);
                Ok(query.fetch_optional(pool).await?.map(SqlRow::Postgres))
            }
            SqlExec::Tx(tx) => tx.fetch_optional(template, args).await,
        }
    }

    pub(crate) async fn fetch_all(
        exec: SqlExec<'_, '_>,
        template: &str,
        args: &[SqlArg],
    ) -> Result<Vec<SqlRow>> {
        match exec {
            SqlExec::Target(SqlTarget::Sqlite(pool)) => {
                let sql = render_sql(template, PlaceholderDialect::Sqlite, args.len())?;
                let query = bind_sqlite(sqlx::query(sqlx::AssertSqlSafe(&*sql)), args);
                Ok(query
                    .fetch_all(pool)
                    .await?
                    .into_iter()
                    .map(SqlRow::Sqlite)
                    .collect())
            }
            SqlExec::Target(SqlTarget::Postgres(pool)) => {
                let sql = render_sql(template, PlaceholderDialect::Postgres, args.len())?;
                let query = bind_postgres(sqlx::query(sqlx::AssertSqlSafe(&*sql)), args);
                Ok(query
                    .fetch_all(pool)
                    .await?
                    .into_iter()
                    .map(SqlRow::Postgres)
                    .collect())
            }
            SqlExec::Tx(tx) => tx.fetch_all(template, args).await,
        }
    }

    pub(crate) async fn run_in_transaction<T, F>(
        datastore: &StoreDatastore,
        op_name: &'static str,
        op: F,
    ) -> Result<T>
    where
        T: Send,
        F: for<'tx, 'db> Fn(&'tx mut SqlTx<'db>) -> TxFuture<'tx, T> + Send + Sync,
    {
        match datastore {
            StoreDatastore::Sqlite { pool, writer_gate } => {
                let _guard = writer_gate.lock().await;
                run_with_sqlite_busy_retries(op_name, || {
                    let pool = pool.clone();
                    let op = &op;
                    async move {
                        let mut tx = SqlTx::Sqlite(pool.begin().await?);
                        let result = {
                            let future = op(&mut tx);
                            future.await?
                        };
                        tx.commit().await?;
                        Ok(result)
                    }
                })
                .await
            }
            StoreDatastore::Postgres { pool } => {
                let mut tx = SqlTx::Postgres(pool.begin().await?);
                let result = {
                    let future = op(&mut tx);
                    future.await?
                };
                tx.commit().await?;
                Ok(result)
            }
        }
    }
}

impl<'db> SqlTx<'db> {
    pub(crate) async fn execute(&mut self, template: &str, args: &[SqlArg]) -> Result<u64> {
        match self {
            SqlTx::Sqlite(tx) => {
                let sql = render_sql(template, PlaceholderDialect::Sqlite, args.len())?;
                let query = bind_sqlite(sqlx::query(sqlx::AssertSqlSafe(&*sql)), args);
                Ok(query.execute(&mut **tx).await?.rows_affected())
            }
            SqlTx::Postgres(tx) => {
                let sql = render_sql(template, PlaceholderDialect::Postgres, args.len())?;
                let query = bind_postgres(sqlx::query(sqlx::AssertSqlSafe(&*sql)), args);
                Ok(query.execute(&mut **tx).await?.rows_affected())
            }
        }
    }

    async fn fetch_optional(&mut self, template: &str, args: &[SqlArg]) -> Result<Option<SqlRow>> {
        match self {
            SqlTx::Sqlite(tx) => {
                let sql = render_sql(template, PlaceholderDialect::Sqlite, args.len())?;
                let query = bind_sqlite(sqlx::query(sqlx::AssertSqlSafe(&*sql)), args);
                Ok(query.fetch_optional(&mut **tx).await?.map(SqlRow::Sqlite))
            }
            SqlTx::Postgres(tx) => {
                let sql = render_sql(template, PlaceholderDialect::Postgres, args.len())?;
                let query = bind_postgres(sqlx::query(sqlx::AssertSqlSafe(&*sql)), args);
                Ok(query.fetch_optional(&mut **tx).await?.map(SqlRow::Postgres))
            }
        }
    }

    async fn fetch_all(&mut self, template: &str, args: &[SqlArg]) -> Result<Vec<SqlRow>> {
        match self {
            SqlTx::Sqlite(tx) => {
                let sql = render_sql(template, PlaceholderDialect::Sqlite, args.len())?;
                let query = bind_sqlite(sqlx::query(sqlx::AssertSqlSafe(&*sql)), args);
                Ok(query
                    .fetch_all(&mut **tx)
                    .await?
                    .into_iter()
                    .map(SqlRow::Sqlite)
                    .collect())
            }
            SqlTx::Postgres(tx) => {
                let sql = render_sql(template, PlaceholderDialect::Postgres, args.len())?;
                let query = bind_postgres(sqlx::query(sqlx::AssertSqlSafe(&*sql)), args);
                Ok(query
                    .fetch_all(&mut **tx)
                    .await?
                    .into_iter()
                    .map(SqlRow::Postgres)
                    .collect())
            }
        }
    }

    pub(crate) async fn commit(self) -> Result<()> {
        match self {
            SqlTx::Sqlite(tx) => tx.commit().await.map_err(anyhow::Error::from),
            SqlTx::Postgres(tx) => tx.commit().await.map_err(anyhow::Error::from),
        }
    }
}

#[allow(dead_code)]
impl SqlRow {
    pub(crate) fn text(&self, column: &str) -> Result<String> {
        match self {
            SqlRow::Sqlite(row) => row.try_get(column).map_err(anyhow::Error::from),
            SqlRow::Postgres(row) => row.try_get(column).map_err(anyhow::Error::from),
        }
    }

    pub(crate) fn opt_text(&self, column: &str) -> Result<Option<String>> {
        match self {
            SqlRow::Sqlite(row) => opt_text_from_sqlite_row(row, column),
            SqlRow::Postgres(row) => opt_text_from_pg_row(row, column),
        }
    }

    pub(crate) fn i64(&self, column: &str) -> Result<i64> {
        match self {
            SqlRow::Sqlite(row) => row.try_get(column).map_err(anyhow::Error::from),
            SqlRow::Postgres(row) => i64_from_pg_row(row, column),
        }
    }

    pub(crate) fn i32(&self, column: &str) -> Result<i32> {
        match self {
            SqlRow::Sqlite(row) => i32_from_sqlite_row(row, column),
            SqlRow::Postgres(row) => i32_from_pg_row(row, column),
        }
    }

    pub(crate) fn opt_i64(&self, column: &str) -> Result<Option<i64>> {
        match self {
            SqlRow::Sqlite(row) => row.try_get(column).map_err(anyhow::Error::from),
            SqlRow::Postgres(row) => opt_i64_from_pg_row(row, column),
        }
    }

    pub(crate) fn opt_i32(&self, column: &str) -> Result<Option<i32>> {
        match self {
            SqlRow::Sqlite(row) => opt_i32_from_sqlite_row(row, column),
            SqlRow::Postgres(row) => opt_i32_from_pg_row(row, column),
        }
    }

    pub(crate) fn opt_f64(&self, column: &str) -> Result<Option<f64>> {
        match self {
            SqlRow::Sqlite(row) => row.try_get(column).map_err(anyhow::Error::from),
            SqlRow::Postgres(row) => row.try_get(column).map_err(anyhow::Error::from),
        }
    }

    pub(crate) fn bool(&self, column: &str) -> Result<bool> {
        match self {
            SqlRow::Sqlite(row) => bool_from_sqlite_row(row, column),
            SqlRow::Postgres(row) => row.try_get(column).map_err(anyhow::Error::from),
        }
    }

    pub(crate) fn opt_bool(&self, column: &str) -> Result<Option<bool>> {
        match self {
            SqlRow::Sqlite(row) => opt_bool_from_sqlite_row(row, column),
            SqlRow::Postgres(row) => row.try_get(column).map_err(anyhow::Error::from),
        }
    }

    pub(crate) fn timestamp(&self, column: &str) -> Result<DateTime<Utc>> {
        match self {
            SqlRow::Sqlite(row) => {
                let raw: String = row.try_get(column)?;
                parse_utc_datetime(&raw)
            }
            SqlRow::Postgres(row) => row.try_get(column).map_err(anyhow::Error::from),
        }
    }

    pub(crate) fn opt_timestamp(&self, column: &str) -> Result<Option<DateTime<Utc>>> {
        match self {
            SqlRow::Sqlite(row) => {
                let raw: Option<String> = row.try_get(column)?;
                raw.filter(|value| !value.trim().is_empty())
                    .map(|value| parse_utc_datetime(&value))
                    .transpose()
            }
            SqlRow::Postgres(row) => row.try_get(column).map_err(anyhow::Error::from),
        }
    }

    pub(crate) fn opt_json(&self, column: &str) -> Result<Option<JsonValue>> {
        match self {
            SqlRow::Sqlite(row) => {
                let raw: Option<String> = row.try_get(column)?;
                raw.filter(|value| !value.trim().is_empty())
                    .map(|value| serde_json::from_str(&value).map_err(anyhow::Error::from))
                    .transpose()
            }
            SqlRow::Postgres(row) => {
                if let Ok(raw) = row.try_get::<Option<Json<JsonValue>>, _>(column) {
                    return Ok(raw.map(|value| value.0));
                }
                let raw: Option<String> = row.try_get(column)?;
                raw.filter(|value| !value.trim().is_empty())
                    .map(|value| serde_json::from_str(&value).map_err(anyhow::Error::from))
                    .transpose()
            }
        }
    }
}

type SqliteQuery<'q> = Query<'q, Sqlite, SqliteArguments>;
type PostgresQuery<'q> = Query<'q, Postgres, PgArguments>;

fn bind_sqlite<'q>(mut query: SqliteQuery<'q>, values: &'q [SqlArg]) -> SqliteQuery<'q> {
    for value in values {
        query = match value {
            SqlArg::Text(value) => query.bind(value),
            SqlArg::OptText(value) => query.bind(value),
            SqlArg::I32(value) => query.bind(i64::from(*value)),
            SqlArg::I64(value) => query.bind(*value),
            SqlArg::F64(value) => query.bind(*value),
            SqlArg::OptI32(value) => query.bind(value.map(i64::from)),
            SqlArg::OptI64(value) => query.bind(*value),
            SqlArg::OptF64(value) => query.bind(*value),
            SqlArg::Bool(value) => query.bind(if *value { 1_i64 } else { 0_i64 }),
            SqlArg::OptBool(value) => {
                query.bind(value.map(|value| if value { 1_i64 } else { 0_i64 }))
            }
            SqlArg::Timestamp(value) => query.bind(value.to_rfc3339()),
            SqlArg::OptTimestamp(value) => query.bind(value.map(|value| value.to_rfc3339())),
            SqlArg::Json(value) => query.bind(value.to_string()),
            SqlArg::OptJson(value) => query.bind(value.as_ref().map(JsonValue::to_string)),
            SqlArg::OptBytes(value) => query.bind(value),
        };
    }
    query
}

fn bind_postgres<'q>(mut query: PostgresQuery<'q>, values: &'q [SqlArg]) -> PostgresQuery<'q> {
    for value in values {
        query = match value {
            SqlArg::Text(value) => query.bind(value),
            SqlArg::OptText(value) => query.bind(value),
            SqlArg::I32(value) => query.bind(*value),
            SqlArg::I64(value) => query.bind(*value),
            SqlArg::F64(value) => query.bind(*value),
            SqlArg::OptI32(value) => query.bind(*value),
            SqlArg::OptI64(value) => query.bind(*value),
            SqlArg::OptF64(value) => query.bind(*value),
            SqlArg::Bool(value) => query.bind(*value),
            SqlArg::OptBool(value) => query.bind(*value),
            SqlArg::Timestamp(value) => query.bind(*value),
            SqlArg::OptTimestamp(value) => query.bind(*value),
            SqlArg::Json(value) => query.bind(Json(value.clone())),
            SqlArg::OptJson(value) => query.bind(value.clone().map(Json)),
            SqlArg::OptBytes(value) => query.bind(value),
        };
    }
    query
}

fn render_sql(template: &str, dialect: PlaceholderDialect, bind_count: usize) -> Result<String> {
    let placeholder_count = template.matches("{}").count();
    if placeholder_count != bind_count {
        bail!(
            "sql placeholder mismatch: expected {placeholder_count} bind(s), received {bind_count}"
        );
    }

    let mut next_index = 1usize;
    let mut rendered = String::with_capacity(template.len() + bind_count * 2);
    let mut parts = template.split("{}").peekable();
    while let Some(part) = parts.next() {
        rendered.push_str(part);
        if parts.peek().is_some() {
            match dialect {
                PlaceholderDialect::Sqlite => rendered.push('?'),
                PlaceholderDialect::Postgres => {
                    rendered.push('$');
                    rendered.push_str(&next_index.to_string());
                    next_index += 1;
                }
            }
        }
    }
    Ok(rendered)
}

fn opt_text_from_sqlite_row(row: &SqliteRow, column: &str) -> Result<Option<String>> {
    row.try_get::<Option<String>, _>(column)
        .or_else(|_| {
            row.try_get::<Option<i64>, _>(column)
                .map(|value| value.map(|value| value.to_string()))
        })
        .map_err(anyhow::Error::from)
}

fn opt_text_from_pg_row(row: &PgRow, column: &str) -> Result<Option<String>> {
    row.try_get::<Option<String>, _>(column)
        .or_else(|_| {
            row.try_get::<Option<i64>, _>(column)
                .map(|value| value.map(|value| value.to_string()))
        })
        .map_err(anyhow::Error::from)
}

fn opt_i64_from_pg_row(row: &PgRow, column: &str) -> Result<Option<i64>> {
    row.try_get::<Option<i64>, _>(column)
        .or_else(|_| {
            row.try_get::<Option<i32>, _>(column)
                .map(|value| value.map(i64::from))
        })
        .map_err(anyhow::Error::from)
}

fn i64_from_pg_row(row: &PgRow, column: &str) -> Result<i64> {
    row.try_get::<i64, _>(column)
        .or_else(|_| row.try_get::<i32, _>(column).map(i64::from))
        .map_err(anyhow::Error::from)
}

fn i32_from_sqlite_row(row: &SqliteRow, column: &str) -> Result<i32> {
    let value: i64 = row.try_get(column)?;
    i32_from_i64(column, value)
}

fn i32_from_pg_row(row: &PgRow, column: &str) -> Result<i32> {
    match row.try_get::<i32, _>(column) {
        Ok(value) => Ok(value),
        Err(_) => {
            let value: i64 = row.try_get(column)?;
            i32_from_i64(column, value)
        }
    }
}

fn opt_i32_from_sqlite_row(row: &SqliteRow, column: &str) -> Result<Option<i32>> {
    row.try_get::<Option<i64>, _>(column)?
        .map(|value| i32_from_i64(column, value))
        .transpose()
}

fn opt_i32_from_pg_row(row: &PgRow, column: &str) -> Result<Option<i32>> {
    match row.try_get::<Option<i32>, _>(column) {
        Ok(value) => Ok(value),
        Err(_) => {
            let value: Option<i64> = row.try_get(column)?;
            value.map(|value| i32_from_i64(column, value)).transpose()
        }
    }
}

fn i32_from_i64(column: &str, value: i64) -> Result<i32> {
    i32::try_from(value).map_err(|_| anyhow!("value out of range for i32 column {column}: {value}"))
}

fn bool_from_sqlite_row(row: &SqliteRow, column: &str) -> Result<bool> {
    let value: i64 = row.try_get(column)?;
    Ok(value != 0)
}

fn opt_bool_from_sqlite_row(row: &SqliteRow, column: &str) -> Result<Option<bool>> {
    let value: Option<i64> = row.try_get(column)?;
    Ok(value.map(|value| value != 0))
}

pub(crate) fn is_transient_sqlite_busy(error: &anyhow::Error) -> bool {
    let normalized = error.to_string().to_ascii_lowercase();
    normalized.contains("sqlite_code=5")
        || normalized.contains("sqlite_code=517")
        || normalized.contains("database is locked")
        || normalized.contains("database table is locked")
        || normalized.contains("database schema is locked")
        || normalized.contains("sqlite_busy")
        || normalized.contains("busy_snapshot")
        || normalized.contains("code: 5")
        || normalized.contains("code: 517")
}

pub(crate) async fn run_with_sqlite_busy_retries<T, Op, Fut>(
    operation_name: &str,
    mut operation: Op,
) -> Result<T>
where
    Op: FnMut() -> Fut,
    Fut: Future<Output = Result<T>>,
{
    run_with_sqlite_busy_retries_with_deadline(
        operation_name,
        SQLITE_BUSY_RETRY_HARD_CAP,
        &mut operation,
    )
    .await
}

pub(crate) async fn run_with_sqlite_busy_retries_with_deadline<T, Op, Fut>(
    operation_name: &str,
    hard_cap: Duration,
    operation: &mut Op,
) -> Result<T>
where
    Op: FnMut() -> Fut,
    Fut: Future<Output = Result<T>>,
{
    let started_at = tokio::time::Instant::now();
    let mut attempt = 0usize;

    loop {
        match operation().await {
            Ok(value) => return Ok(value),
            Err(error) if is_transient_sqlite_busy(&error) => {
                let elapsed = started_at.elapsed();
                if elapsed >= hard_cap {
                    bail!(
                        "serialized sqlite writer: retry deadline exceeded for operation `{operation_name}` after {attempt} attempts over {}ms: {error}",
                        elapsed.as_millis()
                    );
                }

                let scheduled_delay = SQLITE_BUSY_RETRY_DELAYS
                    [attempt.min(SQLITE_BUSY_RETRY_DELAYS.len().saturating_sub(1))];
                let delay = scheduled_delay.min(hard_cap.saturating_sub(elapsed));
                tracing::debug!(
                    attempt = attempt + 1,
                    retry_after_ms = delay.as_millis(),
                    elapsed_ms = elapsed.as_millis(),
                    error = %error,
                    operation = operation_name,
                    "serialized sqlite writer: retrying transient sqlite busy"
                );
                attempt = attempt.saturating_add(1);
                tokio::time::sleep(delay).await;
            }
            Err(error) => return Err(error),
        }
    }
}
