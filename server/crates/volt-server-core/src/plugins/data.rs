use std::collections::BTreeMap;

use anyhow::{Context, Result, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use volt_plugin_api::package::PackageManifest;

use crate::metadata::model::TitleRef;
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{
    SqlArg, SqlExec, SqlRow, SqlRuntime, SqlTx, StoreDatastore, TxFuture,
};

pub(super) const MAX_KEY_LENGTH: usize = 200;
pub(super) const MAX_VALUE_BYTES: usize = 256 * 1024;
const MAX_KEYS: i64 = 50_000;
const MAX_TOTAL_BYTES: i64 = 32 * 1024 * 1024;
/// Databases accept a limited number of values in one question.
const REFERENCES_PER_READ: usize = 200;

/// What a plugin wrote during one call. `None` deletes.
pub(super) type Changes = BTreeMap<String, Option<String>>;

#[derive(Debug, Clone)]
pub(super) struct StoredPlugin {
    pub manifest: PackageManifest,
    pub code: Vec<u8>,
    pub enabled: bool,
    pub installed_at_ms: i64,
    pub updated_at_ms: i64,
}

/// A title in a library with one of the ids that were asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LibraryMatch {
    pub reference: TitleRef,
    pub item: String,
    pub library: String,
}

#[derive(Clone)]
pub(super) struct PluginStore {
    datastore: StoreDatastore,
}

fn text(value: impl ToString) -> SqlArg {
    SqlArg::Text(value.to_string())
}

impl PluginStore {
    pub fn new(datastore: StoreDatastore) -> Self {
        Self { datastore }
    }

    fn write<T, F>(&self, name: &'static str, op: F) -> Result<T>
    where
        T: Send + 'static,
        F: for<'tx, 'db> Fn(&'tx mut SqlTx<'db>) -> TxFuture<'tx, T> + Send + Sync + 'static,
    {
        let datastore = self.datastore.clone();
        wait_for_sql(async move { SqlRuntime::run_in_transaction(&datastore, name, op).await })
    }

    fn read(&self, sql: String, args: Vec<SqlArg>) -> Result<Vec<SqlRow>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move { SqlRuntime::fetch_all(datastore.read_exec(), &sql, &args).await })
    }

    pub fn list(&self) -> Result<Vec<StoredPlugin>> {
        self.read("SELECT * FROM installed_plugins ORDER BY plugin_id".into(), Vec::new())?
            .iter()
            .map(|row| {
                Ok(StoredPlugin {
                    manifest: serde_json::from_str(&row.text("manifest_json")?)
                        .context("a plugin's description is damaged")?,
                    code: STANDARD
                        .decode(row.text("code")?)
                        .context("a plugin's code is damaged")?,
                    enabled: row.i64("enabled")? != 0,
                    installed_at_ms: row.i64("installed_at_ms")?,
                    updated_at_ms: row.i64("updated_at_ms")?,
                })
            })
            .collect()
    }

    /// Adds a plugin, or replaces the version that is there. What it remembers stays.
    pub fn save(&self, manifest: &PackageManifest, code: &[u8], now_ms: i64) -> Result<()> {
        let args = vec![
            text(&manifest.id),
            text(serde_json::to_string(manifest)?),
            text(STANDARD.encode(code)),
            SqlArg::I64(now_ms),
            SqlArg::I64(now_ms),
        ];
        self.execute(
            "save_plugin",
            "INSERT INTO installed_plugins
                (plugin_id, manifest_json, code, enabled, installed_at_ms, updated_at_ms)
             VALUES ({}, {}, {}, 1, {}, {})
             ON CONFLICT (plugin_id) DO UPDATE SET manifest_json = excluded.manifest_json,
                code = excluded.code, updated_at_ms = excluded.updated_at_ms",
            args,
        )
    }

    pub fn set_enabled(&self, plugin: &str, enabled: bool) -> Result<()> {
        self.execute(
            "switch_plugin",
            "UPDATE installed_plugins SET enabled = {} WHERE plugin_id = {}",
            vec![SqlArg::I64(enabled.into()), text(plugin)],
        )
    }

    pub fn remove(&self, plugin: &str) -> Result<()> {
        self.execute(
            "remove_plugin",
            "DELETE FROM installed_plugins WHERE plugin_id = {}",
            vec![text(plugin)],
        )
    }

    fn execute(&self, name: &'static str, sql: &'static str, args: Vec<SqlArg>) -> Result<()> {
        self.write(name, move |tx| {
            let args = args.clone();
            Box::pin(async move { tx.execute(sql, &args).await.map(drop) })
        })
    }

    pub fn value(&self, plugin: &str, key: &str) -> Result<Option<String>> {
        self.read(
            "SELECT data_value FROM plugin_data WHERE plugin_id = {} AND data_key = {}".into(),
            vec![text(plugin), text(key)],
        )?
        .first()
        .map(|row| row.text("data_value"))
        .transpose()
    }

    /// Everything whose key starts with `prefix`.
    pub fn values(&self, plugin: &str, prefix: &str) -> Result<BTreeMap<String, String>> {
        let length = i64::try_from(prefix.chars().count())?;
        self.read(
            "SELECT data_key, data_value FROM plugin_data
              WHERE plugin_id = {} AND SUBSTR(data_key, 1, CAST({} AS INTEGER)) = {}"
                .into(),
            vec![text(plugin), SqlArg::I64(length), text(prefix)],
        )?
        .iter()
        .map(|row| Ok((row.text("data_key")?, row.text("data_value")?)))
        .collect()
    }

    /// Saves everything one call changed, or nothing.
    pub fn change(&self, plugin: &str, changes: Changes) -> Result<()> {
        let plugin = plugin.to_string();
        self.write("save_plugin_data", move |tx| {
            let (plugin, changes) = (plugin.clone(), changes.clone());
            Box::pin(async move {
                for (key, value) in changes {
                    match value {
                        Some(value) => {
                            tx.execute(
                                "INSERT INTO plugin_data (plugin_id, data_key, data_value)
                                 VALUES ({}, {}, {})
                                 ON CONFLICT (plugin_id, data_key)
                                 DO UPDATE SET data_value = excluded.data_value",
                                &[text(&plugin), text(key), text(value)],
                            )
                            .await?;
                        }
                        None => {
                            tx.execute(
                                "DELETE FROM plugin_data WHERE plugin_id = {} AND data_key = {}",
                                &[text(&plugin), text(key)],
                            )
                            .await?;
                        }
                    }
                }
                let size = SqlRuntime::fetch_optional(
                    SqlExec::Tx(tx),
                    "SELECT COUNT(*) AS entries,
                            CAST(COALESCE(SUM(LENGTH(data_value)), 0) AS BIGINT) AS total
                       FROM plugin_data WHERE plugin_id = {}",
                    &[text(&plugin)],
                )
                .await?
                .context("the size of a plugin's data is missing")?;
                if size.i64("entries")? > MAX_KEYS || size.i64("total")? > MAX_TOTAL_BYTES {
                    bail!("the plugin wants to store too much");
                }
                Ok(())
            })
        })
    }

    /// Titles that can be played now, by their ids in outside databases.
    pub fn in_libraries(&self, kind: &str, references: &[TitleRef]) -> Result<Vec<LibraryMatch>> {
        let mut found = Vec::new();
        for references in references.chunks(REFERENCES_PER_READ) {
            let wanted = vec!["(x.namespace = {} AND x.value = {})"; references.len()].join(" OR ");
            let mut args = vec![text(kind)];
            for reference in references {
                args.extend([text(&reference.namespace), text(&reference.value)]);
            }
            let rows = self.read(
                format!(
                    "SELECT x.namespace, x.value, x.owner_kind, x.owner_id,
                            COALESCE(m.library_root_id, t.library_root_id) AS library_root_id
                       FROM metadata_external_refs x
                       LEFT JOIN movies m ON x.owner_kind = 'movie' AND m.movie_id = x.owner_id
                       LEFT JOIN series t ON x.owner_kind = 'series' AND t.series_id = x.owner_id
                      WHERE x.owner_kind = {{}} AND ({wanted})
                        AND (m.movie_id IS NOT NULL OR t.series_id IS NOT NULL)
                        AND {PLAYABLE}
                      ORDER BY x.owner_id"
                ),
                args,
            )?;
            for row in &rows {
                found.push(LibraryMatch {
                    reference: TitleRef::new(row.text("namespace")?, row.text("value")?),
                    item: format!("{}:{}", row.text("owner_kind")?, row.text("owner_id")?),
                    library: row.text("library_root_id")?,
                });
            }
        }
        Ok(found)
    }
}

/// `x` is the title's row in `metadata_external_refs`.
const PLAYABLE: &str = "((x.owner_kind = 'movie' AND EXISTS (
        SELECT 1 FROM media_sources s WHERE s.owner_kind = 'movie' AND s.owner_id = x.owner_id
           AND s.availability_status = 'available' AND s.probe_status = 'ready'))
    OR (x.owner_kind = 'series' AND EXISTS (
        SELECT 1 FROM episodes e JOIN media_sources s
            ON s.owner_kind = 'episode' AND s.owner_id = e.episode_id
         WHERE e.series_id = x.owner_id
           AND s.availability_status = 'available' AND s.probe_status = 'ready')))";
