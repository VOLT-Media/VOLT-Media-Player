use std::collections::HashSet;

use anyhow::{Result, anyhow, bail};
use volt_model::common::time::TimestampMs;
use volt_model::identity::ids::{CollectionId, UserId};

use crate::collections::model::{Collection, CreateCollectionInput};
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{
    SqlArg, SqlExec, SqlRow, SqlRuntime, SqlTx, StoreDatastore, TxFuture,
};

#[derive(Clone)]
pub(crate) struct CollectionStore {
    datastore: StoreDatastore,
}

impl std::fmt::Debug for CollectionStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CollectionStore")
            .finish_non_exhaustive()
    }
}

impl CollectionStore {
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

    pub fn create(&self, input: CreateCollectionInput) -> Result<Collection> {
        let store = self.clone();
        self.run_in_transaction("create_collection", move |tx| {
            let input = input.clone();
            let store = store.clone();
            Box::pin(async move { store.create_in(tx, input).await })
        })
    }

    pub fn get(&self, collection_id: CollectionId) -> Result<Option<Collection>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move { load_collection_read(&datastore, collection_id).await })
    }

    pub fn list_containing_item(&self, item_id: &str) -> Result<Vec<Collection>> {
        let datastore = self.datastore.clone();
        let item_id = item_id.trim().to_string();
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                datastore.read_exec(),
                "
                SELECT collections.collection_id,
                       collections.name,
                       collections.owner_user_id,
                       collections.parent_id,
                       collections.is_locked,
                       collections.created_at_ms,
                       collections.updated_at_ms
                  FROM collections
                 WHERE EXISTS (
                       SELECT 1
                         FROM collection_items
                        WHERE collection_items.collection_id = collections.collection_id
                          AND collection_items.item_id = {}
                       )
                 ORDER BY lower(collections.name) ASC,
                          collections.name ASC,
                          collections.collection_id ASC
                ",
                &[SqlArg::Text(item_id)],
            )
            .await?;
            let mut collections = Vec::with_capacity(rows.len());
            for row in &rows {
                let mut collection = collection_from_row(row)?;
                collection.item_ids =
                    load_collection_items(datastore.read_exec(), collection.id).await?;
                collections.push(collection);
            }
            Ok(collections)
        })
    }

    pub fn list_for_user(&self, owner_user_id: UserId) -> Result<Vec<Collection>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move { list_collections_for_user(&datastore, owner_user_id).await })
    }

    pub fn add_items(
        &self,
        collection_id: CollectionId,
        item_ids: Vec<String>,
    ) -> Result<Collection> {
        let store = self.clone();
        self.run_in_transaction("add_collection_items", move |tx| {
            let item_ids = item_ids.clone();
            let store = store.clone();
            Box::pin(async move { store.add_items_in(tx, collection_id, item_ids).await })
        })
    }

    pub fn remove_items(
        &self,
        collection_id: CollectionId,
        item_ids: Vec<String>,
    ) -> Result<Collection> {
        let store = self.clone();
        self.run_in_transaction("remove_collection_items", move |tx| {
            let item_ids = item_ids.clone();
            let store = store.clone();
            Box::pin(async move { store.remove_items_in(tx, collection_id, item_ids).await })
        })
    }

    pub(crate) async fn create_in(
        &self,
        tx: &mut SqlTx<'_>,
        input: CreateCollectionInput,
    ) -> Result<Collection> {
        let now_ms = timestamp_now_i64()?;
        let collection_id = CollectionId::new();
        SqlRuntime::execute(
            SqlExec::Tx(tx),
            "
            INSERT INTO collections (
                collection_id,
                name,
                owner_user_id,
                parent_id,
                is_locked,
                created_at_ms,
                updated_at_ms
            )
            VALUES ({}, {}, {}, {}, {}, {}, {})
            ",
            &[
                SqlArg::Text(collection_id.to_string()),
                SqlArg::Text(input.name.unwrap_or_else(|| "Collection".to_string())),
                SqlArg::Text(input.owner_user_id.to_string()),
                SqlArg::OptText(input.parent_id),
                SqlArg::Bool(input.is_locked),
                SqlArg::I64(now_ms),
                SqlArg::I64(now_ms),
            ],
        )
        .await?;
        insert_collection_items_tx(
            tx,
            collection_id,
            &unique_item_ids(input.item_ids),
            input.owner_user_id,
            now_ms,
        )
        .await?;
        load_collection_tx(tx, collection_id)
            .await?
            .ok_or_else(|| anyhow!("created collection was not found"))
    }

    pub(crate) async fn rename_in(
        &self,
        tx: &mut SqlTx<'_>,
        collection_id: CollectionId,
        name: String,
    ) -> Result<Collection> {
        SqlRuntime::execute(
            SqlExec::Tx(tx),
            "
            UPDATE collections
               SET name = {},
                   updated_at_ms = {}
             WHERE collection_id = {}
            ",
            &[
                SqlArg::Text(name),
                SqlArg::I64(timestamp_now_i64()?),
                SqlArg::Text(collection_id.to_string()),
            ],
        )
        .await?;
        load_collection_tx(tx, collection_id)
            .await?
            .ok_or_else(|| anyhow!("collection not found"))
    }

    /// Removes a collection and its item list. The titles themselves stay in the library.
    pub(crate) async fn delete_in(
        &self,
        tx: &mut SqlTx<'_>,
        collection_id: CollectionId,
    ) -> Result<Collection> {
        let Some(collection) = load_collection_tx(tx, collection_id).await? else {
            bail!("collection not found");
        };
        for statement in [
            "DELETE FROM collection_items WHERE collection_id = {}",
            "DELETE FROM collections WHERE collection_id = {}",
        ] {
            SqlRuntime::execute(
                SqlExec::Tx(tx),
                statement,
                &[SqlArg::Text(collection_id.to_string())],
            )
            .await?;
        }
        Ok(collection)
    }

    pub(crate) async fn add_items_in(
        &self,
        tx: &mut SqlTx<'_>,
        collection_id: CollectionId,
        item_ids: Vec<String>,
    ) -> Result<Collection> {
        let Some(collection) = load_collection_tx(tx, collection_id).await? else {
            bail!("collection not found");
        };
        let now_ms = timestamp_now_i64()?;
        let mut items = collection.item_ids;
        items.extend(item_ids);
        let items = unique_item_ids(items);
        replace_collection_items_tx(tx, collection_id, &items, collection.owner_user_id, now_ms)
            .await?;
        touch_collection_tx(tx, collection_id, now_ms).await?;
        load_collection_tx(tx, collection_id)
            .await?
            .ok_or_else(|| anyhow!("updated collection was not found"))
    }

    pub(crate) async fn remove_items_in(
        &self,
        tx: &mut SqlTx<'_>,
        collection_id: CollectionId,
        item_ids: Vec<String>,
    ) -> Result<Collection> {
        let Some(collection) = load_collection_tx(tx, collection_id).await? else {
            bail!("collection not found");
        };
        let mut items = collection.item_ids;
        items.retain(|item_id| !item_ids.iter().any(|remove| remove == item_id));
        let now_ms = timestamp_now_i64()?;
        replace_collection_items_tx(tx, collection_id, &items, collection.owner_user_id, now_ms)
            .await?;
        touch_collection_tx(tx, collection_id, now_ms).await?;
        load_collection_tx(tx, collection_id)
            .await?
            .ok_or_else(|| anyhow!("updated collection was not found"))
    }
}

/// A collection holds each title once, in the order it was first added.
fn unique_item_ids(item_ids: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    item_ids
        .into_iter()
        .filter(|item_id| seen.insert(item_id.clone()))
        .collect()
}

async fn load_collection_tx(
    tx: &mut SqlTx<'_>,
    collection_id: CollectionId,
) -> Result<Option<Collection>> {
    let Some(mut collection) = load_collection_base(SqlExec::Tx(tx), collection_id).await? else {
        return Ok(None);
    };
    collection.item_ids = load_collection_items(SqlExec::Tx(tx), collection_id).await?;
    Ok(Some(collection))
}

async fn load_collection_read(
    datastore: &StoreDatastore,
    collection_id: CollectionId,
) -> Result<Option<Collection>> {
    let Some(mut collection) = load_collection_base(datastore.read_exec(), collection_id).await?
    else {
        return Ok(None);
    };
    collection.item_ids = load_collection_items(datastore.read_exec(), collection_id).await?;
    Ok(Some(collection))
}

async fn list_collections_for_user(
    datastore: &StoreDatastore,
    owner_user_id: UserId,
) -> Result<Vec<Collection>> {
    let rows = SqlRuntime::fetch_all(
        datastore.read_exec(),
        "
        SELECT collection_id,
               name,
               owner_user_id,
               parent_id,
               is_locked,
               created_at_ms,
               updated_at_ms
          FROM collections
         WHERE owner_user_id = {}
         ORDER BY lower(name) ASC,
                  name ASC,
                  collection_id ASC
        ",
        &[SqlArg::Text(owner_user_id.to_string())],
    )
    .await?;
    let mut collections = Vec::with_capacity(rows.len());
    for row in &rows {
        let mut collection = collection_from_row(row)?;
        collection.item_ids = load_collection_items(datastore.read_exec(), collection.id).await?;
        collections.push(collection);
    }
    Ok(collections)
}

async fn load_collection_base(
    exec: SqlExec<'_, '_>,
    collection_id: CollectionId,
) -> Result<Option<Collection>> {
    let Some(row) = SqlRuntime::fetch_optional(
        exec,
        "
        SELECT collection_id,
               name,
               owner_user_id,
               parent_id,
               is_locked,
               created_at_ms,
               updated_at_ms
          FROM collections
         WHERE collection_id = {}
        ",
        &[SqlArg::Text(collection_id.to_string())],
    )
    .await?
    else {
        return Ok(None);
    };
    collection_from_row(&row).map(Some)
}

async fn load_collection_items(
    exec: SqlExec<'_, '_>,
    collection_id: CollectionId,
) -> Result<Vec<String>> {
    let rows = SqlRuntime::fetch_all(
        exec,
        "
        SELECT item_id
          FROM collection_items
         WHERE collection_id = {}
         ORDER BY position_index ASC, item_id ASC
        ",
        &[SqlArg::Text(collection_id.to_string())],
    )
    .await?;
    rows.iter().map(|row| row.text("item_id")).collect()
}

async fn insert_collection_items_tx(
    tx: &mut SqlTx<'_>,
    collection_id: CollectionId,
    item_ids: &[String],
    added_by_user_id: UserId,
    now_ms: i64,
) -> Result<()> {
    for (index, item_id) in item_ids.iter().enumerate() {
        SqlRuntime::execute(
            SqlExec::Tx(tx),
            "
            INSERT INTO collection_items (
                collection_id,
                item_id,
                position_index,
                added_by_user_id,
                added_at_ms
            )
            VALUES ({}, {}, {}, {}, {})
            ",
            &[
                SqlArg::Text(collection_id.to_string()),
                SqlArg::Text(item_id.clone()),
                SqlArg::I64(i64::try_from(index)?),
                SqlArg::Text(added_by_user_id.to_string()),
                SqlArg::I64(now_ms),
            ],
        )
        .await?;
    }
    Ok(())
}

async fn replace_collection_items_tx(
    tx: &mut SqlTx<'_>,
    collection_id: CollectionId,
    item_ids: &[String],
    added_by_user_id: UserId,
    now_ms: i64,
) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "DELETE FROM collection_items WHERE collection_id = {}",
        &[SqlArg::Text(collection_id.to_string())],
    )
    .await?;
    insert_collection_items_tx(tx, collection_id, item_ids, added_by_user_id, now_ms).await
}

async fn touch_collection_tx(
    tx: &mut SqlTx<'_>,
    collection_id: CollectionId,
    now_ms: i64,
) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        UPDATE collections
           SET updated_at_ms = {}
         WHERE collection_id = {}
        ",
        &[SqlArg::I64(now_ms), SqlArg::Text(collection_id.to_string())],
    )
    .await?;
    Ok(())
}

fn collection_from_row(row: &SqlRow) -> Result<Collection> {
    Ok(Collection {
        id: row.text("collection_id")?.parse()?,
        name: row.text("name")?,
        owner_user_id: row.text("owner_user_id")?.parse()?,
        parent_id: row.opt_text("parent_id")?,
        is_locked: row.bool("is_locked")?,
        created_at: timestamp_ms(row.i64("created_at_ms")?, "created_at_ms")?,
        updated_at: timestamp_ms(row.i64("updated_at_ms")?, "updated_at_ms")?,
        item_ids: Vec::new(),
    })
}

fn timestamp_ms(value: i64, field: &'static str) -> Result<TimestampMs> {
    u64::try_from(value)
        .map(TimestampMs)
        .map_err(|_| anyhow!("{field} must be non-negative"))
}

fn timestamp_now_i64() -> Result<i64> {
    i64::try_from(TimestampMs::now().0).map_err(anyhow::Error::from)
}
