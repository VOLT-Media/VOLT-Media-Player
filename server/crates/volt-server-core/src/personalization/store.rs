use std::collections::BTreeMap;

use anyhow::{Context, Result, anyhow};
use serde_json::Value as JsonValue;
use volt_model::common::time::TimestampMs;
use volt_model::identity::ids::UserId;

use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{
    SqlArg, SqlExec, SqlRow, SqlRuntime, SqlTx, StoreDatastore, TxFuture,
};
use crate::personalization::model::{
    DisplayPreferences, PersonalizedItemKind, PersonalizedItemRef, UserItemData,
};

#[derive(Clone)]
pub struct PersonalizationStore {
    datastore: StoreDatastore,
}

impl std::fmt::Debug for PersonalizationStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PersonalizationStore")
            .finish_non_exhaustive()
    }
}

impl PersonalizationStore {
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

    pub fn display_preferences(
        &self,
        user_id: UserId,
        display_preferences_id: &str,
        client: &str,
    ) -> Result<DisplayPreferences> {
        let datastore = self.datastore.clone();
        let display_preferences_id = display_preferences_id.to_string();
        let client = client.to_string();
        wait_for_sql(async move {
            fetch_display_preferences(
                datastore.read_exec(),
                user_id,
                &display_preferences_id,
                &client,
            )
            .await
            .map(|preferences| {
                preferences.unwrap_or_else(|| {
                    DisplayPreferences::default_for(display_preferences_id, client)
                })
            })
        })
    }

    pub fn save_display_preferences(
        &self,
        user_id: UserId,
        preferences: DisplayPreferences,
    ) -> Result<DisplayPreferences> {
        let mut preferences = preferences;
        preferences.updated_at_ms = TimestampMs::now().0;
        let store = self.clone();
        self.run_in_transaction("save_display_preferences", move |tx| {
            let preferences = preferences.clone();
            let store = store.clone();
            Box::pin(async move {
                store
                    .save_display_preferences_in(tx, user_id, &preferences)
                    .await?;
                store
                    .fetch_display_preferences_in(
                        tx,
                        user_id,
                        &preferences.display_preferences_id,
                        &preferences.client,
                    )
                    .await
            })
        })
    }

    pub(crate) async fn save_display_preferences_in(
        &self,
        tx: &mut SqlTx<'_>,
        user_id: UserId,
        preferences: &DisplayPreferences,
    ) -> Result<()> {
        SqlRuntime::execute(
            SqlExec::Tx(tx),
            "
            INSERT INTO display_preferences (
                user_id,
                display_preferences_id,
                client,
                view_type,
                sort_by,
                index_by,
                remember_indexing,
                primary_image_height,
                primary_image_width,
                custom_prefs,
                scroll_direction,
                show_backdrop,
                remember_sorting,
                sort_order,
                show_sidebar,
                updated_at_ms
            ) VALUES ({}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {})
            ON CONFLICT(user_id, display_preferences_id, client) DO UPDATE SET
                view_type = excluded.view_type,
                sort_by = excluded.sort_by,
                index_by = excluded.index_by,
                remember_indexing = excluded.remember_indexing,
                primary_image_height = excluded.primary_image_height,
                primary_image_width = excluded.primary_image_width,
                custom_prefs = excluded.custom_prefs,
                scroll_direction = excluded.scroll_direction,
                show_backdrop = excluded.show_backdrop,
                remember_sorting = excluded.remember_sorting,
                sort_order = excluded.sort_order,
                show_sidebar = excluded.show_sidebar,
                updated_at_ms = excluded.updated_at_ms
            ",
            &[
                SqlArg::Text(user_id.to_string()),
                SqlArg::Text(preferences.display_preferences_id.clone()),
                SqlArg::Text(preferences.client.clone()),
                SqlArg::OptText(preferences.view_type.clone()),
                SqlArg::Text(preferences.sort_by.clone()),
                SqlArg::OptText(preferences.index_by.clone()),
                SqlArg::Bool(preferences.remember_indexing),
                SqlArg::I64(i64::from(preferences.primary_image_height)),
                SqlArg::I64(i64::from(preferences.primary_image_width)),
                SqlArg::Json(custom_prefs_json(&preferences.custom_prefs)?),
                SqlArg::Text(preferences.scroll_direction.clone()),
                SqlArg::Bool(preferences.show_backdrop),
                SqlArg::Bool(preferences.remember_sorting),
                SqlArg::Text(preferences.sort_order.clone()),
                SqlArg::Bool(preferences.show_sidebar),
                SqlArg::I64(i64_from_u64(preferences.updated_at_ms, "updated_at_ms")?),
            ],
        )
        .await?;
        Ok(())
    }

    pub(crate) async fn fetch_display_preferences_in(
        &self,
        tx: &mut SqlTx<'_>,
        user_id: UserId,
        display_preferences_id: &str,
        client: &str,
    ) -> Result<DisplayPreferences> {
        fetch_display_preferences(SqlExec::Tx(tx), user_id, display_preferences_id, client)
            .await
            .map(|preferences| {
                preferences.unwrap_or_else(|| {
                    DisplayPreferences::default_for(display_preferences_id, client)
                })
            })
    }

    pub(crate) fn user_items(&self, user_id: UserId) -> Result<Vec<UserItemData>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::fetch_all(datastore.read_exec(),
                "SELECT item_kind, item_id, is_favorite, personal_rating, played, play_count,
                        last_played_at_ms, updated_at_ms FROM user_item_data WHERE user_id = {}",
                &[SqlArg::Text(user_id.to_string())]).await?.iter().map(row_to_user_item_data).collect()
        })
    }

    pub fn user_item_data(
        &self,
        user_id: UserId,
        item: &PersonalizedItemRef,
    ) -> Result<UserItemData> {
        let datastore = self.datastore.clone();
        let item = item.clone();
        wait_for_sql(async move {
            fetch_user_item_data(datastore.read_exec(), user_id, &item)
                .await
                .map(|data| data.unwrap_or_else(|| default_user_item_data(&item)))
        })
    }

    pub fn set_favorite(
        &self,
        user_id: UserId,
        item: &PersonalizedItemRef,
        is_favorite: bool,
    ) -> Result<UserItemData> {
        let item = item.clone();
        let updated_at_ms = TimestampMs::now().0;
        let store = self.clone();
        self.run_in_transaction("set_user_item_favorite", move |tx| {
            let item = item.clone();
            let store = store.clone();
            Box::pin(async move {
                store
                    .set_favorite_in(tx, user_id, &item, is_favorite, updated_at_ms)
                    .await?;
                store.fetch_user_item_data_in(tx, user_id, &item).await
            })
        })
    }

    pub fn set_rating(
        &self,
        user_id: UserId,
        item: &PersonalizedItemRef,
        personal_rating: Option<f64>,
    ) -> Result<UserItemData> {
        let item = item.clone();
        let updated_at_ms = TimestampMs::now().0;
        let store = self.clone();
        self.run_in_transaction("set_user_item_rating", move |tx| {
            let item = item.clone();
            let store = store.clone();
            Box::pin(async move {
                store
                    .set_rating_in(tx, user_id, &item, personal_rating, updated_at_ms)
                    .await?;
                store.fetch_user_item_data_in(tx, user_id, &item).await
            })
        })
    }

    pub fn set_played(
        &self,
        user_id: UserId,
        item: &PersonalizedItemRef,
        played: bool,
        last_played_at_ms: Option<u64>,
    ) -> Result<UserItemData> {
        let item = item.clone();
        let updated_at_ms = TimestampMs::now().0;
        let last_played_at_ms = played.then_some(last_played_at_ms.unwrap_or(updated_at_ms));
        let store = self.clone();
        self.run_in_transaction("set_user_item_played", move |tx| {
            let item = item.clone();
            let store = store.clone();
            Box::pin(async move {
                store
                    .set_played_in(tx, user_id, &item, played, last_played_at_ms, updated_at_ms)
                    .await?;
                store.fetch_user_item_data_in(tx, user_id, &item).await
            })
        })
    }

    pub(crate) async fn set_favorite_in(
        &self,
        tx: &mut SqlTx<'_>,
        user_id: UserId,
        item: &PersonalizedItemRef,
        is_favorite: bool,
        updated_at_ms: u64,
    ) -> Result<()> {
        set_favorite_tx(tx, user_id, item, is_favorite, updated_at_ms).await
    }

    pub(crate) async fn set_rating_in(
        &self,
        tx: &mut SqlTx<'_>,
        user_id: UserId,
        item: &PersonalizedItemRef,
        personal_rating: Option<f64>,
        updated_at_ms: u64,
    ) -> Result<()> {
        set_rating_tx(tx, user_id, item, personal_rating, updated_at_ms).await
    }

    pub(crate) async fn set_played_in(
        &self,
        tx: &mut SqlTx<'_>,
        user_id: UserId,
        item: &PersonalizedItemRef,
        played: bool,
        last_played_at_ms: Option<u64>,
        updated_at_ms: u64,
    ) -> Result<()> {
        set_played_tx(tx, user_id, item, played, last_played_at_ms, updated_at_ms).await
    }

    pub(crate) async fn fetch_user_item_data_in(
        &self,
        tx: &mut SqlTx<'_>,
        user_id: UserId,
        item: &PersonalizedItemRef,
    ) -> Result<UserItemData> {
        fetch_user_item_data(SqlExec::Tx(tx), user_id, item)
            .await
            .map(|data| data.unwrap_or_else(|| default_user_item_data(item)))
    }
}

async fn fetch_display_preferences(
    exec: SqlExec<'_, '_>,
    user_id: UserId,
    display_preferences_id: &str,
    client: &str,
) -> Result<Option<DisplayPreferences>> {
    SqlRuntime::fetch_optional(
        exec,
        "
        SELECT display_preferences_id,
               client,
               view_type,
               sort_by,
               index_by,
               remember_indexing,
               primary_image_height,
               primary_image_width,
               custom_prefs,
               scroll_direction,
               show_backdrop,
               remember_sorting,
               sort_order,
               show_sidebar,
               updated_at_ms
          FROM display_preferences
         WHERE user_id = {}
           AND display_preferences_id = {}
           AND client = {}
         LIMIT 1
        ",
        &[
            SqlArg::Text(user_id.to_string()),
            SqlArg::Text(display_preferences_id.to_string()),
            SqlArg::Text(client.to_string()),
        ],
    )
    .await?
    .as_ref()
    .map(row_to_display_preferences)
    .transpose()
}

async fn fetch_user_item_data(
    exec: SqlExec<'_, '_>,
    user_id: UserId,
    item: &PersonalizedItemRef,
) -> Result<Option<UserItemData>> {
    SqlRuntime::fetch_optional(
        exec,
        "
        SELECT item_kind,
               item_id,
               is_favorite,
               personal_rating,
               played,
               play_count,
               last_played_at_ms,
               updated_at_ms
          FROM user_item_data
         WHERE user_id = {}
           AND item_kind = {}
           AND item_id = {}
         LIMIT 1
        ",
        &[
            SqlArg::Text(user_id.to_string()),
            SqlArg::Text(item.kind.as_str().to_string()),
            SqlArg::Text(item.item_id.clone()),
        ],
    )
    .await?
    .as_ref()
    .map(row_to_user_item_data)
    .transpose()
}

async fn set_favorite_tx(
    tx: &mut SqlTx<'_>,
    user_id: UserId,
    item: &PersonalizedItemRef,
    is_favorite: bool,
    updated_at_ms: u64,
) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        INSERT INTO user_item_data (
            user_id,
            item_kind,
            item_id,
            is_favorite,
            played,
            play_count,
            last_played_at_ms,
            updated_at_ms
        ) VALUES ({}, {}, {}, {}, {}, {}, {}, {})
        ON CONFLICT(user_id, item_kind, item_id) DO UPDATE SET
            is_favorite = excluded.is_favorite,
            updated_at_ms = excluded.updated_at_ms
        ",
        &[
            SqlArg::Text(user_id.to_string()),
            SqlArg::Text(item.kind.as_str().to_string()),
            SqlArg::Text(item.item_id.clone()),
            SqlArg::Bool(is_favorite),
            SqlArg::Bool(false),
            SqlArg::I64(0),
            SqlArg::OptI64(None),
            SqlArg::I64(i64_from_u64(updated_at_ms, "updated_at_ms")?),
        ],
    )
    .await
    .map(|_| ())
}

async fn set_rating_tx(
    tx: &mut SqlTx<'_>,
    user_id: UserId,
    item: &PersonalizedItemRef,
    personal_rating: Option<f64>,
    updated_at_ms: u64,
) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        INSERT INTO user_item_data (
            user_id,
            item_kind,
            item_id,
            is_favorite,
            personal_rating,
            played,
            play_count,
            last_played_at_ms,
            updated_at_ms
        ) VALUES ({}, {}, {}, {}, {}, {}, {}, {}, {})
        ON CONFLICT(user_id, item_kind, item_id) DO UPDATE SET
            personal_rating = excluded.personal_rating,
            updated_at_ms = excluded.updated_at_ms
        ",
        &[
            SqlArg::Text(user_id.to_string()),
            SqlArg::Text(item.kind.as_str().to_string()),
            SqlArg::Text(item.item_id.clone()),
            SqlArg::Bool(false),
            SqlArg::OptF64(personal_rating),
            SqlArg::Bool(false),
            SqlArg::I64(0),
            SqlArg::OptI64(None),
            SqlArg::I64(i64_from_u64(updated_at_ms, "updated_at_ms")?),
        ],
    )
    .await
    .map(|_| ())
}

async fn set_played_tx(
    tx: &mut SqlTx<'_>,
    user_id: UserId,
    item: &PersonalizedItemRef,
    played: bool,
    last_played_at_ms: Option<u64>,
    updated_at_ms: u64,
) -> Result<()> {
    // Watched or not watched, it starts from the beginning next time and is no
    // longer something to continue.
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "DELETE FROM playback_bookmarks WHERE user_id = {} AND item_kind = {} AND item_id = {}",
        &[
            SqlArg::Text(user_id.to_string()),
            SqlArg::Text(item.kind.as_str().to_string()),
            SqlArg::Text(item.item_id.clone()),
        ],
    )
    .await?;
    if played {
        SqlRuntime::execute(
            SqlExec::Tx(tx),
            "
            INSERT INTO user_item_data (
                user_id,
                item_kind,
                item_id,
                is_favorite,
                played,
                play_count,
                last_played_at_ms,
                updated_at_ms
            ) VALUES ({}, {}, {}, {}, {}, {}, {}, {})
            ON CONFLICT(user_id, item_kind, item_id) DO UPDATE SET
                played = excluded.played,
                play_count = CASE
                    WHEN user_item_data.played THEN user_item_data.play_count
                    ELSE user_item_data.play_count + 1
                END,
                last_played_at_ms = excluded.last_played_at_ms,
                updated_at_ms = excluded.updated_at_ms
            ",
            &[
                SqlArg::Text(user_id.to_string()),
                SqlArg::Text(item.kind.as_str().to_string()),
                SqlArg::Text(item.item_id.clone()),
                SqlArg::Bool(false),
                SqlArg::Bool(true),
                SqlArg::I64(1),
                SqlArg::OptI64(
                    last_played_at_ms
                        .map(|value| i64_from_u64(value, "last_played_at_ms"))
                        .transpose()?,
                ),
                SqlArg::I64(i64_from_u64(updated_at_ms, "updated_at_ms")?),
            ],
        )
        .await
    } else {
        SqlRuntime::execute(
            SqlExec::Tx(tx),
            "
            INSERT INTO user_item_data (
                user_id,
                item_kind,
                item_id,
                is_favorite,
                played,
                play_count,
                last_played_at_ms,
                updated_at_ms
            ) VALUES ({}, {}, {}, {}, {}, {}, {}, {})
            ON CONFLICT(user_id, item_kind, item_id) DO UPDATE SET
                played = excluded.played,
                play_count = excluded.play_count,
                last_played_at_ms = excluded.last_played_at_ms,
                updated_at_ms = excluded.updated_at_ms
            ",
            &[
                SqlArg::Text(user_id.to_string()),
                SqlArg::Text(item.kind.as_str().to_string()),
                SqlArg::Text(item.item_id.clone()),
                SqlArg::Bool(false),
                SqlArg::Bool(false),
                SqlArg::I64(0),
                SqlArg::OptI64(None),
                SqlArg::I64(i64_from_u64(updated_at_ms, "updated_at_ms")?),
            ],
        )
        .await
    }
    .map(|_| ())
}

fn row_to_display_preferences(row: &SqlRow) -> Result<DisplayPreferences> {
    let custom_prefs = custom_prefs_from_json(
        row.opt_json("custom_prefs")?
            .unwrap_or_else(|| JsonValue::Object(Default::default())),
    )?;
    Ok(DisplayPreferences {
        display_preferences_id: row.text("display_preferences_id")?,
        client: row.text("client")?,
        view_type: row.opt_text("view_type")?,
        sort_by: row.text("sort_by")?,
        index_by: row.opt_text("index_by")?,
        remember_indexing: row.bool("remember_indexing")?,
        primary_image_height: u32_from_i64(
            row.i64("primary_image_height")?,
            "primary_image_height",
        )?,
        primary_image_width: u32_from_i64(row.i64("primary_image_width")?, "primary_image_width")?,
        custom_prefs,
        scroll_direction: row.text("scroll_direction")?,
        show_backdrop: row.bool("show_backdrop")?,
        remember_sorting: row.bool("remember_sorting")?,
        sort_order: row.text("sort_order")?,
        show_sidebar: row.bool("show_sidebar")?,
        updated_at_ms: u64_from_i64(row.i64("updated_at_ms")?, "updated_at_ms")?,
    })
}

fn row_to_user_item_data(row: &SqlRow) -> Result<UserItemData> {
    let kind = row.text("item_kind")?;
    let item_kind = PersonalizedItemKind::parse(&kind)
        .ok_or_else(|| anyhow!("invalid stored personalized item kind {kind}"))?;
    let item_id = row.text("item_id")?;
    let play_count = u32_from_i64(row.i64("play_count")?, "play_count")?;
    let last_played_at_ms = row
        .opt_i64("last_played_at_ms")?
        .map(|value| u64_from_i64(value, "last_played_at_ms"))
        .transpose()?;
    let updated_at_ms = u64_from_i64(row.i64("updated_at_ms")?, "updated_at_ms")?;
    let item = PersonalizedItemRef {
        kind: item_kind,
        item_id,
    };

    Ok(UserItemData {
        item_ref: item.item_ref(),
        item_kind,
        item_id: item.item_id,
        is_favorite: row.bool("is_favorite")?,
        personal_rating: row.opt_f64("personal_rating")?,
        played: row.bool("played")?,
        play_count,
        last_played_at_ms,
        updated_at_ms,
    })
}

pub(crate) fn default_user_item_data(item: &PersonalizedItemRef) -> UserItemData {
    UserItemData {
        item_ref: item.item_ref(),
        item_kind: item.kind,
        item_id: item.item_id.clone(),
        is_favorite: false,
        personal_rating: None,
        played: false,
        play_count: 0,
        last_played_at_ms: None,
        updated_at_ms: 0,
    }
}

fn custom_prefs_json(custom_prefs: &BTreeMap<String, String>) -> Result<JsonValue> {
    serde_json::to_value(custom_prefs).context("encode display preference custom prefs")
}

fn custom_prefs_from_json(value: JsonValue) -> Result<BTreeMap<String, String>> {
    serde_json::from_value(value).context("decode display preference custom prefs")
}

fn i64_from_u64(value: u64, column: &str) -> Result<i64> {
    i64::try_from(value).with_context(|| format!("{column} does not fit in SQL integer"))
}

fn u64_from_i64(value: i64, column: &str) -> Result<u64> {
    u64::try_from(value).with_context(|| format!("{column} is negative"))
}

fn u32_from_i64(value: i64, column: &str) -> Result<u32> {
    u32::try_from(value).with_context(|| format!("{column} is outside u32 range"))
}
