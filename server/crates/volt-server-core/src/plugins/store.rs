use anyhow::{Context, Result};

use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{
    SqlArg, SqlExec, SqlRow, SqlRuntime, SqlTx, StoreDatastore, TxFuture,
};
use crate::plugins::model::PluginRepository;

#[derive(Clone)]
pub(crate) struct PluginRepositoryStore {
    datastore: StoreDatastore,
}

impl std::fmt::Debug for PluginRepositoryStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PluginRepositoryStore")
            .finish_non_exhaustive()
    }
}

impl PluginRepositoryStore {
    pub fn new(datastore: StoreDatastore) -> Self {
        Self { datastore }
    }

    pub fn list_repositories(&self) -> Result<Vec<PluginRepository>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                datastore.read_exec(),
                "
                SELECT name, url, enabled
                  FROM plugin_repositories
                 ORDER BY repository_position ASC
                ",
                &[],
            )
            .await?;
            rows.iter().map(row_to_repository).collect()
        })
    }

    pub fn replace_repositories(
        &self,
        repositories: Vec<PluginRepository>,
    ) -> Result<Vec<PluginRepository>> {
        self.run_in_transaction("replace_plugin_repositories", move |tx| {
            let repositories = repositories.clone();
            Box::pin(async move {
                SqlRuntime::execute(SqlExec::Tx(tx), "DELETE FROM plugin_repositories", &[])
                    .await?;
                for (index, repository) in repositories.iter().enumerate() {
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "
                        INSERT INTO plugin_repositories (
                            repository_position, name, url, enabled
                        )
                        VALUES ({}, {}, {}, {})
                        ",
                        &[
                            SqlArg::I64(position_arg(index)?),
                            SqlArg::OptText(repository.name.clone()),
                            SqlArg::OptText(repository.url.clone()),
                            SqlArg::Bool(repository.enabled),
                        ],
                    )
                    .await?;
                }
                Ok(repositories)
            })
        })
    }

    fn run_in_transaction<T, F>(&self, op_name: &'static str, op: F) -> Result<T>
    where
        T: Send + 'static,
        F: for<'tx, 'db> Fn(&'tx mut SqlTx<'db>) -> TxFuture<'tx, T> + Send + Sync + 'static,
    {
        let datastore = self.datastore.clone();
        wait_for_sql(async move { SqlRuntime::run_in_transaction(&datastore, op_name, op).await })
    }
}

fn row_to_repository(row: &SqlRow) -> Result<PluginRepository> {
    Ok(PluginRepository {
        name: row.opt_text("name")?,
        url: row.opt_text("url")?,
        enabled: row.bool("enabled")?,
    })
}

fn position_arg(index: usize) -> Result<i64> {
    i64::try_from(index).context("plugin repository position does not fit SQL integer")
}
