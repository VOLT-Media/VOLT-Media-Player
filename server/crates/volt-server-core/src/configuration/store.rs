use anyhow::Result;
use serde_json::Value;
use volt_model::common::time::TimestampMs;

use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{
    SqlArg, SqlExec, SqlRuntime, SqlTx, StoreDatastore, TxFuture,
};

#[derive(Clone)]
pub(crate) struct ConfigurationOverrideStore {
    datastore: StoreDatastore,
}

impl std::fmt::Debug for ConfigurationOverrideStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ConfigurationOverrideStore")
            .finish_non_exhaustive()
    }
}

impl ConfigurationOverrideStore {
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

    pub fn override_value(&self, section_key: &str) -> Result<Option<Value>> {
        let datastore = self.datastore.clone();
        let section_key = section_key.to_string();
        wait_for_sql(async move {
            SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "
                SELECT value_json
                  FROM configuration_overrides
                 WHERE section_key = {}
                ",
                &[SqlArg::Text(section_key)],
            )
            .await?
            .map(|row| serde_json::from_str(&row.text("value_json")?).map_err(anyhow::Error::from))
            .transpose()
        })
    }

    pub fn save_override(&self, section_key: &str, value: Value) -> Result<Value> {
        let section_key = section_key.to_string();
        let saved = value.clone();
        self.run_in_transaction("save_configuration_override", move |tx| {
            let section_key = section_key.clone();
            let saved = saved.clone();
            let value = value.clone();
            Box::pin(async move {
                SqlRuntime::execute(
                    SqlExec::Tx(tx),
                    "
                INSERT INTO configuration_overrides (section_key, value_json, updated_at_ms)
                VALUES ({}, {}, {})
                ON CONFLICT (section_key) DO UPDATE
                    SET value_json = excluded.value_json,
                        updated_at_ms = excluded.updated_at_ms
                ",
                    &[
                        SqlArg::Text(section_key),
                        SqlArg::Text(serde_json::to_string(&saved)?),
                        SqlArg::I64(i64::try_from(TimestampMs::now().0)?),
                    ],
                )
                .await?;
                Ok(value)
            })
        })
    }
}
