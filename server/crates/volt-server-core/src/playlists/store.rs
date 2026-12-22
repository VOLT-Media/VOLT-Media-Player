use anyhow::{Result, anyhow, bail};
use volt_model::common::time::TimestampMs;
use volt_model::identity::ids::{PlaylistId, PlaylistItemId, UserId};

use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{
    SqlArg, SqlExec, SqlRow, SqlRuntime, SqlTx, StoreDatastore, TxFuture,
};
use crate::playlists::model::{
    CreatePlaylistInput, Playlist, PlaylistItem, PlaylistShare, PlaylistShareInput,
    UpdatePlaylistInput,
};

#[derive(Clone)]
pub(crate) struct PlaylistStore {
    datastore: StoreDatastore,
}

impl std::fmt::Debug for PlaylistStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PlaylistStore")
            .finish_non_exhaustive()
    }
}

impl PlaylistStore {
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

    pub fn create(&self, input: CreatePlaylistInput) -> Result<Playlist> {
        let store = self.clone();
        self.run_in_transaction("create_playlist", move |tx| {
            let input = input.clone();
            let store = store.clone();
            Box::pin(async move { store.create_in(tx, input).await })
        })
    }

    pub(crate) async fn create_in(
        &self,
        tx: &mut SqlTx<'_>,
        input: CreatePlaylistInput,
    ) -> Result<Playlist> {
        let now_ms = timestamp_now_i64()?;
        let playlist_id = PlaylistId::new();
        SqlRuntime::execute(
            SqlExec::Tx(tx),
            "
            INSERT INTO playlists (
                playlist_id,
                name,
                owner_user_id,
                media_type,
                open_access,
                created_at_ms,
                updated_at_ms
            )
            VALUES ({}, {}, {}, {}, {}, {}, {})
            ",
            &[
                SqlArg::Text(playlist_id.to_string()),
                SqlArg::Text(input.name.unwrap_or_else(|| "Playlist".to_string())),
                SqlArg::Text(input.owner_user_id.to_string()),
                SqlArg::OptText(input.media_type),
                SqlArg::Bool(input.open_access),
                SqlArg::I64(now_ms),
                SqlArg::I64(now_ms),
            ],
        )
        .await?;
        insert_playlist_items_tx(
            tx,
            playlist_id,
            &input.item_ids,
            input.owner_user_id,
            now_ms,
        )
        .await?;
        replace_shares_tx(tx, playlist_id, &input.shares, now_ms).await?;
        load_playlist_tx(tx, playlist_id)
            .await?
            .ok_or_else(|| anyhow!("created playlist was not found"))
    }

    pub fn get(&self, playlist_id: PlaylistId) -> Result<Option<Playlist>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move { load_playlist_read(&datastore, playlist_id).await })
    }

    pub fn list_for_user(&self, owner_user_id: UserId) -> Result<Vec<Playlist>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move { load_playlists_for_user_read(&datastore, owner_user_id).await })
    }

    pub fn update(&self, playlist_id: PlaylistId, input: UpdatePlaylistInput) -> Result<Playlist> {
        let store = self.clone();
        self.run_in_transaction("update_playlist", move |tx| {
            let input = input.clone();
            let store = store.clone();
            Box::pin(async move { store.update_in(tx, playlist_id, input).await })
        })
    }

    pub(crate) async fn update_in(
        &self,
        tx: &mut SqlTx<'_>,
        playlist_id: PlaylistId,
        input: UpdatePlaylistInput,
    ) -> Result<Playlist> {
        let Some(mut playlist) = load_playlist_tx(tx, playlist_id).await? else {
            bail!("playlist not found");
        };
        let now_ms = timestamp_now_i64()?;
        if let Some(name) = input.name {
            playlist.name = name;
        }
        if let Some(open_access) = input.open_access {
            playlist.open_access = open_access;
        }
        SqlRuntime::execute(
            SqlExec::Tx(tx),
            "
            UPDATE playlists
               SET name = {},
                   open_access = {},
                   updated_at_ms = {}
             WHERE playlist_id = {}
            ",
            &[
                SqlArg::Text(playlist.name),
                SqlArg::Bool(playlist.open_access),
                SqlArg::I64(now_ms),
                SqlArg::Text(playlist_id.to_string()),
            ],
        )
        .await?;
        if let Some(item_ids) = input.item_ids {
            let added_at = TimestampMs(u64::try_from(now_ms)?);
            replace_playlist_items_tx(
                tx,
                playlist_id,
                item_ids
                    .iter()
                    .map(|item_id| PlaylistItem {
                        id: PlaylistItemId::new(),
                        item_id: item_id.clone(),
                        position: 0,
                        added_by_user_id: playlist.owner_user_id,
                        added_at,
                    })
                    .collect(),
            )
            .await?;
        }
        if let Some(shares) = input.shares {
            replace_shares_tx(tx, playlist_id, &shares, now_ms).await?;
        }
        load_playlist_tx(tx, playlist_id)
            .await?
            .ok_or_else(|| anyhow!("updated playlist was not found"))
    }

    /// Removes a playlist with its items and shares. The titles themselves stay in the library.
    pub(crate) async fn delete_in(
        &self,
        tx: &mut SqlTx<'_>,
        playlist_id: PlaylistId,
    ) -> Result<Playlist> {
        let Some(playlist) = load_playlist_tx(tx, playlist_id).await? else {
            bail!("playlist not found");
        };
        for statement in [
            "DELETE FROM playlist_items WHERE playlist_id = {}",
            "DELETE FROM playlist_shares WHERE playlist_id = {}",
            "DELETE FROM playlists WHERE playlist_id = {}",
        ] {
            SqlRuntime::execute(
                SqlExec::Tx(tx),
                statement,
                &[SqlArg::Text(playlist_id.to_string())],
            )
            .await?;
        }
        Ok(playlist)
    }

    pub fn add_items(
        &self,
        playlist_id: PlaylistId,
        item_ids: Vec<String>,
        position: Option<u32>,
        added_by_user_id: UserId,
    ) -> Result<Playlist> {
        let store = self.clone();
        self.run_in_transaction("add_playlist_items", move |tx| {
            let item_ids = item_ids.clone();
            let store = store.clone();
            Box::pin(async move {
                store
                    .add_items_in(tx, playlist_id, item_ids, position, added_by_user_id)
                    .await
            })
        })
    }

    pub(crate) async fn add_items_in(
        &self,
        tx: &mut SqlTx<'_>,
        playlist_id: PlaylistId,
        item_ids: Vec<String>,
        position: Option<u32>,
        added_by_user_id: UserId,
    ) -> Result<Playlist> {
        let Some(_playlist) = load_playlist_tx(tx, playlist_id).await? else {
            bail!("playlist not found");
        };
        let now_ms = timestamp_now_i64()?;
        let mut items = load_playlist_items_tx(tx, playlist_id).await?;
        let insert_at = position
            .map(|value| value as usize)
            .unwrap_or(items.len())
            .min(items.len());
        let added_at = TimestampMs(u64::try_from(now_ms)?);
        let additions = item_ids
            .into_iter()
            .map(|item_id| PlaylistItem {
                id: PlaylistItemId::new(),
                item_id,
                position: 0,
                added_by_user_id,
                added_at,
            })
            .collect::<Vec<_>>();
        items.splice(insert_at..insert_at, additions);
        replace_playlist_items_tx(tx, playlist_id, items).await?;
        touch_playlist_tx(tx, playlist_id, now_ms).await?;
        load_playlist_tx(tx, playlist_id)
            .await?
            .ok_or_else(|| anyhow!("updated playlist was not found"))
    }

    pub fn move_item(
        &self,
        playlist_id: PlaylistId,
        playlist_item_id: PlaylistItemId,
        new_index: u32,
    ) -> Result<Playlist> {
        let store = self.clone();
        self.run_in_transaction("move_playlist_item", move |tx| {
            let store = store.clone();
            Box::pin(async move {
                store
                    .move_item_in(tx, playlist_id, playlist_item_id, new_index)
                    .await
            })
        })
    }

    pub(crate) async fn move_item_in(
        &self,
        tx: &mut SqlTx<'_>,
        playlist_id: PlaylistId,
        playlist_item_id: PlaylistItemId,
        new_index: u32,
    ) -> Result<Playlist> {
        let Some(_playlist) = load_playlist_tx(tx, playlist_id).await? else {
            bail!("playlist not found");
        };
        let mut items = load_playlist_items_tx(tx, playlist_id).await?;
        let Some(current_index) = items.iter().position(|item| item.id == playlist_item_id) else {
            bail!("playlist item not found");
        };
        let item = items.remove(current_index);
        let new_index = (new_index as usize).min(items.len());
        items.insert(new_index, item);
        replace_playlist_items_tx(tx, playlist_id, items).await?;
        touch_playlist_tx(tx, playlist_id, timestamp_now_i64()?).await?;
        load_playlist_tx(tx, playlist_id)
            .await?
            .ok_or_else(|| anyhow!("updated playlist was not found"))
    }

    pub fn remove_items(
        &self,
        playlist_id: PlaylistId,
        entry_ids: Vec<String>,
    ) -> Result<Playlist> {
        let store = self.clone();
        self.run_in_transaction("remove_playlist_items", move |tx| {
            let entry_ids = entry_ids.clone();
            let store = store.clone();
            Box::pin(async move { store.remove_items_in(tx, playlist_id, entry_ids).await })
        })
    }

    pub(crate) async fn remove_items_in(
        &self,
        tx: &mut SqlTx<'_>,
        playlist_id: PlaylistId,
        entry_ids: Vec<String>,
    ) -> Result<Playlist> {
        let Some(_playlist) = load_playlist_tx(tx, playlist_id).await? else {
            bail!("playlist not found");
        };
        let mut items = load_playlist_items_tx(tx, playlist_id).await?;
        items.retain(|item| {
            !entry_ids
                .iter()
                .any(|entry_id| entry_id == &item.id.to_string() || entry_id == &item.item_id)
        });
        replace_playlist_items_tx(tx, playlist_id, items).await?;
        touch_playlist_tx(tx, playlist_id, timestamp_now_i64()?).await?;
        load_playlist_tx(tx, playlist_id)
            .await?
            .ok_or_else(|| anyhow!("updated playlist was not found"))
    }

    pub fn upsert_share(
        &self,
        playlist_id: PlaylistId,
        user_id: UserId,
        can_edit: bool,
    ) -> Result<Playlist> {
        let store = self.clone();
        self.run_in_transaction("upsert_playlist_share", move |tx| {
            let store = store.clone();
            Box::pin(async move {
                store
                    .upsert_share_in(tx, playlist_id, user_id, can_edit)
                    .await
            })
        })
    }

    pub(crate) async fn upsert_share_in(
        &self,
        tx: &mut SqlTx<'_>,
        playlist_id: PlaylistId,
        user_id: UserId,
        can_edit: bool,
    ) -> Result<Playlist> {
        let Some(_playlist) = load_playlist_tx(tx, playlist_id).await? else {
            bail!("playlist not found");
        };
        let now_ms = timestamp_now_i64()?;
        SqlRuntime::execute(
            SqlExec::Tx(tx),
            "
            INSERT INTO playlist_shares (
                playlist_id,
                user_id,
                can_edit,
                created_at_ms,
                updated_at_ms
            )
            VALUES ({}, {}, {}, {}, {})
            ON CONFLICT (playlist_id, user_id) DO UPDATE
                SET can_edit = excluded.can_edit,
                    updated_at_ms = excluded.updated_at_ms
            ",
            &[
                SqlArg::Text(playlist_id.to_string()),
                SqlArg::Text(user_id.to_string()),
                SqlArg::Bool(can_edit),
                SqlArg::I64(now_ms),
                SqlArg::I64(now_ms),
            ],
        )
        .await?;
        touch_playlist_tx(tx, playlist_id, now_ms).await?;
        load_playlist_tx(tx, playlist_id)
            .await?
            .ok_or_else(|| anyhow!("updated playlist was not found"))
    }

    pub fn remove_share(&self, playlist_id: PlaylistId, user_id: UserId) -> Result<Playlist> {
        let store = self.clone();
        self.run_in_transaction("remove_playlist_share", move |tx| {
            let store = store.clone();
            Box::pin(async move { store.remove_share_in(tx, playlist_id, user_id).await })
        })
    }

    pub(crate) async fn remove_share_in(
        &self,
        tx: &mut SqlTx<'_>,
        playlist_id: PlaylistId,
        user_id: UserId,
    ) -> Result<Playlist> {
        let Some(_playlist) = load_playlist_tx(tx, playlist_id).await? else {
            bail!("playlist not found");
        };
        let now_ms = timestamp_now_i64()?;
        SqlRuntime::execute(
            SqlExec::Tx(tx),
            "
            DELETE FROM playlist_shares
             WHERE playlist_id = {}
               AND user_id = {}
            ",
            &[
                SqlArg::Text(playlist_id.to_string()),
                SqlArg::Text(user_id.to_string()),
            ],
        )
        .await?;
        touch_playlist_tx(tx, playlist_id, now_ms).await?;
        load_playlist_tx(tx, playlist_id)
            .await?
            .ok_or_else(|| anyhow!("updated playlist was not found"))
    }
}

async fn load_playlist_tx(tx: &mut SqlTx<'_>, playlist_id: PlaylistId) -> Result<Option<Playlist>> {
    let Some(mut playlist) = load_playlist_base(SqlExec::Tx(tx), playlist_id).await? else {
        return Ok(None);
    };
    playlist.items = load_playlist_items_tx(tx, playlist_id).await?;
    playlist.shares = load_playlist_shares_tx(tx, playlist_id).await?;
    Ok(Some(playlist))
}

async fn load_playlist_read(
    datastore: &StoreDatastore,
    playlist_id: PlaylistId,
) -> Result<Option<Playlist>> {
    let Some(mut playlist) = load_playlist_base(datastore.read_exec(), playlist_id).await? else {
        return Ok(None);
    };
    playlist.items = load_playlist_items(datastore.read_exec(), playlist_id).await?;
    playlist.shares = load_playlist_shares(datastore.read_exec(), playlist_id).await?;
    Ok(Some(playlist))
}

async fn load_playlists_for_user_read(
    datastore: &StoreDatastore,
    owner_user_id: UserId,
) -> Result<Vec<Playlist>> {
    let rows = SqlRuntime::fetch_all(
        datastore.read_exec(),
        "
        SELECT playlist_id
          FROM playlists
         WHERE owner_user_id = {}
         ORDER BY updated_at_ms DESC, name ASC, playlist_id ASC
        ",
        &[SqlArg::Text(owner_user_id.to_string())],
    )
    .await?;
    let mut playlists = Vec::with_capacity(rows.len());
    for row in rows {
        let playlist_id = row.text("playlist_id")?.parse::<PlaylistId>()?;
        if let Some(playlist) = load_playlist_read(datastore, playlist_id).await? {
            playlists.push(playlist);
        }
    }
    Ok(playlists)
}

async fn load_playlist_base(
    exec: SqlExec<'_, '_>,
    playlist_id: PlaylistId,
) -> Result<Option<Playlist>> {
    let Some(row) = SqlRuntime::fetch_optional(
        exec,
        "
        SELECT playlist_id,
               name,
               owner_user_id,
               media_type,
               open_access,
               created_at_ms,
               updated_at_ms
          FROM playlists
         WHERE playlist_id = {}
        ",
        &[SqlArg::Text(playlist_id.to_string())],
    )
    .await?
    else {
        return Ok(None);
    };
    playlist_from_row(&row).map(Some)
}

async fn load_playlist_items_tx(
    tx: &mut SqlTx<'_>,
    playlist_id: PlaylistId,
) -> Result<Vec<PlaylistItem>> {
    load_playlist_items(SqlExec::Tx(tx), playlist_id).await
}

async fn load_playlist_items(
    exec: SqlExec<'_, '_>,
    playlist_id: PlaylistId,
) -> Result<Vec<PlaylistItem>> {
    let rows = SqlRuntime::fetch_all(
        exec,
        "
        SELECT playlist_item_id,
               item_id,
               position_index,
               added_by_user_id,
               added_at_ms
          FROM playlist_items
         WHERE playlist_id = {}
         ORDER BY position_index ASC, added_at_ms ASC, playlist_item_id ASC
        ",
        &[SqlArg::Text(playlist_id.to_string())],
    )
    .await?;
    rows.iter().map(playlist_item_from_row).collect()
}

async fn load_playlist_shares_tx(
    tx: &mut SqlTx<'_>,
    playlist_id: PlaylistId,
) -> Result<Vec<PlaylistShare>> {
    load_playlist_shares(SqlExec::Tx(tx), playlist_id).await
}

async fn load_playlist_shares(
    exec: SqlExec<'_, '_>,
    playlist_id: PlaylistId,
) -> Result<Vec<PlaylistShare>> {
    let rows = SqlRuntime::fetch_all(
        exec,
        "
        SELECT user_id,
               can_edit
          FROM playlist_shares
         WHERE playlist_id = {}
         ORDER BY user_id ASC
        ",
        &[SqlArg::Text(playlist_id.to_string())],
    )
    .await?;
    rows.iter().map(playlist_share_from_row).collect()
}

async fn insert_playlist_items_tx(
    tx: &mut SqlTx<'_>,
    playlist_id: PlaylistId,
    item_ids: &[String],
    added_by_user_id: UserId,
    now_ms: i64,
) -> Result<()> {
    for (index, item_id) in item_ids.iter().enumerate() {
        SqlRuntime::execute(
            SqlExec::Tx(tx),
            "
            INSERT INTO playlist_items (
                playlist_item_id,
                playlist_id,
                item_id,
                position_index,
                added_by_user_id,
                added_at_ms
            )
            VALUES ({}, {}, {}, {}, {}, {})
            ",
            &[
                SqlArg::Text(PlaylistItemId::new().to_string()),
                SqlArg::Text(playlist_id.to_string()),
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

async fn replace_playlist_items_tx(
    tx: &mut SqlTx<'_>,
    playlist_id: PlaylistId,
    items: Vec<PlaylistItem>,
) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "DELETE FROM playlist_items WHERE playlist_id = {}",
        &[SqlArg::Text(playlist_id.to_string())],
    )
    .await?;
    for (index, item) in items.into_iter().enumerate() {
        SqlRuntime::execute(
            SqlExec::Tx(tx),
            "
            INSERT INTO playlist_items (
                playlist_item_id,
                playlist_id,
                item_id,
                position_index,
                added_by_user_id,
                added_at_ms
            )
            VALUES ({}, {}, {}, {}, {}, {})
            ",
            &[
                SqlArg::Text(item.id.to_string()),
                SqlArg::Text(playlist_id.to_string()),
                SqlArg::Text(item.item_id),
                SqlArg::I64(i64::try_from(index)?),
                SqlArg::Text(item.added_by_user_id.to_string()),
                SqlArg::I64(i64::try_from(item.added_at.0)?),
            ],
        )
        .await?;
    }
    Ok(())
}

async fn replace_shares_tx(
    tx: &mut SqlTx<'_>,
    playlist_id: PlaylistId,
    shares: &[PlaylistShareInput],
    now_ms: i64,
) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "DELETE FROM playlist_shares WHERE playlist_id = {}",
        &[SqlArg::Text(playlist_id.to_string())],
    )
    .await?;
    for share in shares {
        SqlRuntime::execute(
            SqlExec::Tx(tx),
            "
            INSERT INTO playlist_shares (
                playlist_id,
                user_id,
                can_edit,
                created_at_ms,
                updated_at_ms
            )
            VALUES ({}, {}, {}, {}, {})
            ",
            &[
                SqlArg::Text(playlist_id.to_string()),
                SqlArg::Text(share.user_id.to_string()),
                SqlArg::Bool(share.can_edit),
                SqlArg::I64(now_ms),
                SqlArg::I64(now_ms),
            ],
        )
        .await?;
    }
    Ok(())
}

async fn touch_playlist_tx(tx: &mut SqlTx<'_>, playlist_id: PlaylistId, now_ms: i64) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        UPDATE playlists
           SET updated_at_ms = {}
         WHERE playlist_id = {}
        ",
        &[SqlArg::I64(now_ms), SqlArg::Text(playlist_id.to_string())],
    )
    .await?;
    Ok(())
}

fn playlist_from_row(row: &SqlRow) -> Result<Playlist> {
    Ok(Playlist {
        id: row.text("playlist_id")?.parse()?,
        name: row.text("name")?,
        owner_user_id: row.text("owner_user_id")?.parse()?,
        media_type: row.opt_text("media_type")?,
        open_access: row.bool("open_access")?,
        created_at: timestamp_ms(row.i64("created_at_ms")?, "created_at_ms")?,
        updated_at: timestamp_ms(row.i64("updated_at_ms")?, "updated_at_ms")?,
        items: Vec::new(),
        shares: Vec::new(),
    })
}

fn playlist_item_from_row(row: &SqlRow) -> Result<PlaylistItem> {
    Ok(PlaylistItem {
        id: row.text("playlist_item_id")?.parse()?,
        item_id: row.text("item_id")?,
        position: u32::try_from(row.i64("position_index")?)?,
        added_by_user_id: row.text("added_by_user_id")?.parse()?,
        added_at: timestamp_ms(row.i64("added_at_ms")?, "added_at_ms")?,
    })
}

fn playlist_share_from_row(row: &SqlRow) -> Result<PlaylistShare> {
    Ok(PlaylistShare {
        user_id: row.text("user_id")?.parse()?,
        can_edit: row.bool("can_edit")?,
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
