use super::model::*;
use crate::persistence::sql::{
    blocking::wait_for_sql,
    runtime::{SqlArg, SqlRow, SqlRuntime, SqlTx, StoreDatastore, TxFuture},
};
use anyhow::Result;
use serde::{Serialize, de::DeserializeOwned};

#[derive(Debug, Clone)]
pub struct RecommendationStore {
    pub(crate) datastore: StoreDatastore,
}
impl RecommendationStore {
    pub fn new(datastore: StoreDatastore) -> Self {
        Self { datastore }
    }
    pub(crate) fn read(&self, sql: impl Into<String>, args: Vec<SqlArg>) -> Result<Vec<SqlRow>> {
        let sql = sql.into();
        let ds = self.datastore.clone();
        wait_for_sql(async move { SqlRuntime::fetch_all(ds.read_exec(), &sql, &args).await })
    }
    pub(crate) fn transaction<T, F>(&self, name: &'static str, action: F) -> Result<T>
    where
        T: Send + 'static,
        F: for<'a, 'db> Fn(&'a mut SqlTx<'db>) -> TxFuture<'a, T> + Send + Sync + 'static,
    {
        let ds = self.datastore.clone();
        wait_for_sql(async move { SqlRuntime::run_in_transaction(&ds, name, action).await })
    }
    pub(crate) fn profile(&self, user: &str) -> Result<PreferenceProfile> {
        self.read(
            "SELECT data_json FROM recommendation_profiles WHERE user_id = {}",
            vec![text(user)],
        )?
        .first()
        .map(decode)
        .transpose()
        .map(Option::unwrap_or_default)
    }
    pub(crate) fn title(&self, item: &str) -> Result<Option<TitleFeatures>> {
        self.read(
            "SELECT data_json FROM recommendation_titles WHERE item_ref = {}",
            vec![text(item)],
        )?
        .first()
        .map(decode)
        .transpose()
    }
    pub(crate) fn model(&self, version: Option<&str>) -> Result<RankingModel> {
        if let Some(version) = version {
            if version == MODEL_VERSION {
                return Ok(RankingModel::default());
            }
            return self
                .read(
                    "SELECT data_json FROM recommendation_models WHERE version = {}",
                    vec![text(version)],
                )?
                .first()
                .map(decode)
                .transpose()?
                .ok_or_else(|| anyhow::anyhow!("unknown recommendation model"));
        }
        let active = self.read("SELECT value_json AS data_json FROM recommendation_state WHERE state_key='active_model'",vec![])?.first().map(decode::<String>).transpose()?;
        if let Some(version)=active {self.model(Some(&version))} else {Ok(RankingModel::default())}
    }
}
pub(crate) fn text(value: impl ToString) -> SqlArg {
    SqlArg::Text(value.to_string())
}
pub(crate) fn number(value: u64) -> SqlArg {
    SqlArg::I64(value.min(i64::MAX as u64) as i64)
}
pub(crate) fn json(value: &impl Serialize) -> Result<SqlArg> {
    Ok(text(serde_json::to_string(value)?))
}
pub(crate) fn decode<T: DeserializeOwned>(row: &SqlRow) -> Result<T> {
    Ok(serde_json::from_str(&row.text("data_json")?)?)
}
pub(crate) async fn fetch_json<T: DeserializeOwned + Default>(
    tx: &mut SqlTx<'_>,
    sql: &str,
    args: &[SqlArg],
) -> Result<T> {
    Ok(
        SqlRuntime::fetch_optional(crate::persistence::sql::runtime::SqlExec::Tx(tx), sql, args)
            .await?
            .as_ref()
            .map(decode)
            .transpose()?
            .unwrap_or_default(),
    )
}
