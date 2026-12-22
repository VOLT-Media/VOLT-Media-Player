use anyhow::{Result, anyhow};
use volt_model::identity::ids::{MediaSourceId, SessionId, UserId};

use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{
    SqlArg, SqlExec, SqlRow, SqlRuntime, SqlTx, StoreDatastore, TxFuture,
};
use crate::playback::service::OfflineDownloadPlan;

/// One file that a person may fetch until it expires.
#[derive(Debug, Clone)]
pub(crate) struct OfflineDownloadRecord {
    pub id: String,
    pub user_id: UserId,
    pub session_id: SessionId,
    pub media_source_id: MediaSourceId,
    pub item_ref: String,
    pub plan: OfflineDownloadPlan,
    pub prepared_key: Option<String>,
    pub created_at_ms: u64,
    pub expires_at_ms: u64,
}

#[derive(Clone)]
pub(crate) struct OfflineDownloadStore {
    datastore: StoreDatastore,
}

impl std::fmt::Debug for OfflineDownloadStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("OfflineDownloadStore")
            .finish_non_exhaustive()
    }
}

impl OfflineDownloadStore {
    pub(crate) fn new(datastore: StoreDatastore) -> Self {
        Self { datastore }
    }

    fn run_in_transaction<T, F>(&self, op_name: &'static str, op: F) -> Result<T>
    where
        T: Send + 'static,
        F: for<'tx, 'db> Fn(&'tx mut SqlTx<'db>) -> TxFuture<'tx, T> + Send + Sync + 'static,
    {
        let datastore = self.datastore.clone();
        wait_for_sql(async move { SqlRuntime::run_in_transaction(&datastore, op_name, op).await })
    }

    pub(crate) fn insert(&self, records: Vec<OfflineDownloadRecord>) -> Result<()> {
        self.run_in_transaction("insert_offline_downloads", move |tx| {
            let records = records.clone();
            Box::pin(async move {
                for record in records {
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "
                        INSERT INTO offline_downloads (
                            download_id, user_id, session_id, media_source_id, item_ref,
                            plan_json, prepared_key, created_at_ms, expires_at_ms
                        ) VALUES ({}, {}, {}, {}, {}, {}, {}, {}, {})
                        ",
                        &[
                            SqlArg::Text(record.id),
                            SqlArg::Text(record.user_id.to_string()),
                            SqlArg::Text(record.session_id.to_string()),
                            SqlArg::Text(record.media_source_id.to_string()),
                            SqlArg::Text(record.item_ref),
                            SqlArg::Text(serde_json::to_string(&record.plan)?),
                            SqlArg::OptText(record.prepared_key),
                            SqlArg::I64(i64::try_from(record.created_at_ms)?),
                            SqlArg::I64(i64::try_from(record.expires_at_ms)?),
                        ],
                    )
                    .await?;
                }
                Ok(())
            })
        })
    }

    pub(crate) fn get(&self, id: &str, now_ms: u64) -> Result<Option<OfflineDownloadRecord>> {
        let datastore = self.datastore.clone();
        let args = [SqlArg::Text(id.to_string()), SqlArg::I64(i64::try_from(now_ms)?)];
        wait_for_sql(async move {
            SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "
                SELECT download_id, user_id, session_id, media_source_id, item_ref,
                       plan_json, prepared_key, created_at_ms, expires_at_ms
                  FROM offline_downloads
                 WHERE download_id = {}
                   AND expires_at_ms > {}
                ",
                &args,
            )
            .await?
            .as_ref()
            .map(row_to_record)
            .transpose()
        })
    }

    pub(crate) fn count_for_user(&self, user_id: UserId, now_ms: u64) -> Result<u64> {
        let datastore = self.datastore.clone();
        let args = [SqlArg::Text(user_id.to_string()), SqlArg::I64(i64::try_from(now_ms)?)];
        wait_for_sql(async move {
            let row = SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "
                SELECT COUNT(*) AS downloads
                  FROM offline_downloads
                 WHERE user_id = {}
                   AND expires_at_ms > {}
                ",
                &args,
            )
            .await?
            .ok_or_else(|| anyhow!("counting downloads returned nothing"))?;
            Ok(u64::try_from(row.i64("downloads")?)?)
        })
    }

    pub(crate) fn delete(&self, id: &str) -> Result<()> {
        let id = id.to_string();
        self.run_in_transaction("delete_offline_download", move |tx| {
            let id = id.clone();
            Box::pin(async move {
                SqlRuntime::execute(
                    SqlExec::Tx(tx),
                    "DELETE FROM offline_downloads WHERE download_id = {}",
                    &[SqlArg::Text(id)],
                )
                .await?;
                Ok(())
            })
        })
    }

    pub(crate) fn delete_expired(&self, now_ms: u64) -> Result<()> {
        let now_ms = i64::try_from(now_ms)?;
        self.run_in_transaction("delete_expired_offline_downloads", move |tx| {
            Box::pin(async move {
                SqlRuntime::execute(
                    SqlExec::Tx(tx),
                    "DELETE FROM offline_downloads WHERE expires_at_ms <= {}",
                    &[SqlArg::I64(now_ms)],
                )
                .await?;
                Ok(())
            })
        })
    }

    /// Whether someone can still fetch this prepared file.
    pub(crate) fn is_prepared_key_used(&self, key: &str) -> Result<bool> {
        let datastore = self.datastore.clone();
        let key = key.to_string();
        wait_for_sql(async move {
            Ok(SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "SELECT download_id FROM offline_downloads WHERE prepared_key = {} LIMIT 1",
                &[SqlArg::Text(key)],
            )
            .await?
            .is_some())
        })
    }
}

fn row_to_record(row: &SqlRow) -> Result<OfflineDownloadRecord> {
    Ok(OfflineDownloadRecord {
        id: row.text("download_id")?,
        user_id: row.text("user_id")?.parse()?,
        session_id: row.text("session_id")?.parse()?,
        media_source_id: row.text("media_source_id")?.parse()?,
        item_ref: row.text("item_ref")?,
        plan: serde_json::from_str(&row.text("plan_json")?)?,
        prepared_key: row.opt_text("prepared_key")?,
        created_at_ms: u64::try_from(row.i64("created_at_ms")?)?,
        expires_at_ms: u64::try_from(row.i64("expires_at_ms")?)?,
    })
}
