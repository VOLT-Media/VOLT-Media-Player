use anyhow::{Result, anyhow};
use volt_model::common::time::TimestampMs;

use crate::api_keys::model::ApiKey;
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{
    SqlArg, SqlExec, SqlRow, SqlRuntime, SqlTx, StoreDatastore, TxFuture,
};

#[derive(Clone)]
pub(crate) struct ApiKeyStore {
    datastore: StoreDatastore,
}

impl std::fmt::Debug for ApiKeyStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ApiKeyStore")
            .finish_non_exhaustive()
    }
}

impl ApiKeyStore {
    pub fn new(datastore: StoreDatastore) -> Self {
        Self { datastore }
    }

    pub(crate) fn run_in_transaction<T, F>(&self, op_name: &'static str, op: F) -> Result<T>
    where
        T: Send + 'static,
        F: for<'tx, 'db> Fn(&'tx mut SqlTx<'db>) -> TxFuture<'tx, T> + Send + Sync + 'static,
    {
        let datastore = self.datastore.clone();
        wait_for_sql(async move { SqlRuntime::run_in_transaction(&datastore, op_name, op).await })
    }

    pub fn list(&self) -> Result<Vec<ApiKey>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                datastore.read_exec(),
                "
                SELECT id, app_name, access_token, created_at_ms, last_activity_at_ms
                  FROM api_keys
                 ORDER BY app_name ASC, id ASC
                ",
                &[],
            )
            .await?;
            rows.iter().map(row_to_api_key).collect()
        })
    }

    pub fn create(&self, app_name: &str) -> Result<ApiKey> {
        let app_name = app_name.to_string();
        let access_token = uuid::Uuid::now_v7().simple().to_string();
        let now_ms = i64::try_from(TimestampMs::now().0)?;
        self.run_in_transaction("create_api_key", move |tx| {
            let app_name = app_name.clone();
            let access_token = access_token.clone();
            Box::pin(async move {
                SqlRuntime::execute(
                    SqlExec::Tx(tx),
                    "
                    INSERT INTO api_keys (
                        app_name, access_token, created_at_ms, last_activity_at_ms
                    )
                    VALUES ({}, {}, {}, {})
                    ",
                    &[
                        SqlArg::Text(app_name),
                        SqlArg::Text(access_token.clone()),
                        SqlArg::I64(now_ms),
                        SqlArg::I64(now_ms),
                    ],
                )
                .await?;
                let row = SqlRuntime::fetch_optional(
                    SqlExec::Tx(tx),
                    "
                    SELECT id, app_name, access_token, created_at_ms, last_activity_at_ms
                      FROM api_keys
                     WHERE access_token = {}
                    ",
                    &[SqlArg::Text(access_token)],
                )
                .await?
                .ok_or_else(|| anyhow!("created API key was not found"))?;
                row_to_api_key(&row)
            })
        })
    }

    pub fn find_by_access_token(&self, access_token: &str) -> Result<Option<ApiKey>> {
        let datastore = self.datastore.clone();
        let access_token = access_token.to_string();
        wait_for_sql(async move {
            SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "
                SELECT id, app_name, access_token, created_at_ms, last_activity_at_ms
                  FROM api_keys
                 WHERE access_token = {}
                ",
                &[SqlArg::Text(access_token)],
            )
            .await?
            .as_ref()
            .map(row_to_api_key)
            .transpose()
        })
    }

    pub fn delete(&self, access_token: &str) -> Result<()> {
        let access_token = access_token.to_string();
        self.run_in_transaction("delete_api_key", move |tx| {
            let access_token = access_token.clone();
            Box::pin(async move {
                SqlRuntime::execute(
                    SqlExec::Tx(tx),
                    "
                    DELETE FROM api_keys
                     WHERE access_token = {}
                    ",
                    &[SqlArg::Text(access_token)],
                )
                .await?;
                Ok(())
            })
        })
    }
}

fn row_to_api_key(row: &SqlRow) -> Result<ApiKey> {
    Ok(ApiKey {
        id: row.i64("id")?,
        app_name: row.text("app_name")?,
        access_token: row.text("access_token")?,
        created_at: timestamp_ms(row.i64("created_at_ms")?, "created_at_ms")?,
        last_activity_at: timestamp_ms(row.i64("last_activity_at_ms")?, "last_activity_at_ms")?,
    })
}

fn timestamp_ms(value: i64, field: &'static str) -> Result<TimestampMs> {
    u64::try_from(value)
        .map(TimestampMs)
        .map_err(|_| anyhow!("{field} must be non-negative"))
}
