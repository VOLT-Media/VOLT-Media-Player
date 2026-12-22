use anyhow::{Result, bail};
use volt_model::events::envelope::EventEnvelope;
use volt_model::identity::ids::{PlaylistId, PlaylistItemId, UserId};
use volt_model::playlists::{
    PLAYLIST_CREATED_TOPIC, PLAYLIST_DELETED_TOPIC, PLAYLIST_ITEMS_UPDATED_TOPIC,
    PLAYLIST_SHARING_UPDATED_TOPIC, PLAYLIST_UPDATED_TOPIC, PlaylistCreated, PlaylistDeleted,
    PlaylistItemSnapshot, PlaylistItemsUpdated, PlaylistShareSnapshot, PlaylistSharingUpdated,
    PlaylistUpdated,
};

use crate::audit::model::{
    ActionCommit, ActionContext, AuditActorRef, AuditCategory, AuditInsertRow, AuditOutcome,
    AuditResourceRef, AuditTargetRef,
};
use crate::persistence::event_store::{insert_audit_log_row_tx, insert_event_log_row_tx};
use crate::persistence::sql::runtime::StoreDatastore;
use crate::playlists::model::{
    CreatePlaylistInput, Playlist, PlaylistItem, PlaylistShare, UpdatePlaylistInput,
};
use crate::playlists::store::PlaylistStore;

#[derive(Debug, Clone)]
pub struct PlaylistService {
    store: PlaylistStore,
}

impl PlaylistService {
    pub fn new(datastore: StoreDatastore) -> Self {
        Self {
            store: PlaylistStore::new(datastore),
        }
    }

    pub fn create(&self, input: CreatePlaylistInput) -> Result<Playlist> {
        let input = CreatePlaylistInput {
            name: Some(normalize_name(input.name.as_deref())?),
            media_type: normalize_optional_text(input.media_type.as_deref()),
            item_ids: normalize_item_ids(input.item_ids),
            ..input
        };
        self.store.create(input)
    }

    pub fn create_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        input: CreatePlaylistInput,
    ) -> Result<ActionCommit<Playlist>> {
        let input = CreatePlaylistInput {
            name: Some(normalize_name(input.name.as_deref())?),
            media_type: normalize_optional_text(input.media_type.as_deref()),
            item_ids: normalize_item_ids(input.item_ids),
            ..input
        };
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        let store = self.store.clone();
        self.store
            .run_in_transaction("create_playlist_with_action", move |tx| {
                let input = input.clone();
                let action_context = action_context.clone();
                let audit_actor = audit_actor.clone();
                let store = store.clone();
                Box::pin(async move {
                    let playlist = store.create_in(tx, input).await?;
                    let event =
                        insert_playlist_created_event_tx(tx, &action_context, &playlist).await?;
                    insert_playlist_audit_tx(
                        tx,
                        &event,
                        action_context.origin,
                        audit_actor,
                        "create_playlist",
                        &playlist,
                    )
                    .await?;
                    Ok(ActionCommit::new(playlist, event))
                })
            })
    }

    pub fn get(&self, playlist_id: PlaylistId) -> Result<Option<Playlist>> {
        self.store.get(playlist_id)
    }

    pub fn list_for_user(&self, owner_user_id: UserId) -> Result<Vec<Playlist>> {
        self.store.list_for_user(owner_user_id)
    }

    pub fn update(&self, playlist_id: PlaylistId, input: UpdatePlaylistInput) -> Result<Playlist> {
        let input = UpdatePlaylistInput {
            name: input
                .name
                .as_deref()
                .map(|name| normalize_name(Some(name)))
                .transpose()?,
            item_ids: input.item_ids.map(normalize_item_ids),
            ..input
        };
        self.store.update(playlist_id, input)
    }

    pub fn update_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        playlist_id: PlaylistId,
        input: UpdatePlaylistInput,
    ) -> Result<ActionCommit<Playlist>> {
        let input = UpdatePlaylistInput {
            name: input
                .name
                .as_deref()
                .map(|name| normalize_name(Some(name)))
                .transpose()?,
            item_ids: input.item_ids.map(normalize_item_ids),
            ..input
        };
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        let store = self.store.clone();
        self.store
            .run_in_transaction("update_playlist_with_action", move |tx| {
                let input = input.clone();
                let action_context = action_context.clone();
                let audit_actor = audit_actor.clone();
                let store = store.clone();
                Box::pin(async move {
                    let playlist = store.update_in(tx, playlist_id, input).await?;
                    let event =
                        insert_playlist_updated_event_tx(tx, &action_context, &playlist).await?;
                    insert_playlist_audit_tx(
                        tx,
                        &event,
                        action_context.origin,
                        audit_actor,
                        "update_playlist",
                        &playlist,
                    )
                    .await?;
                    Ok(ActionCommit::new(playlist, event))
                })
            })
    }

    pub fn delete_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        playlist_id: PlaylistId,
    ) -> Result<ActionCommit<Playlist>> {
        let action_context = action_context.clone();
        let store = self.store.clone();
        self.store
            .run_in_transaction("delete_playlist_with_action", move |tx| {
                let action_context = action_context.clone();
                let audit_actor = audit_actor.clone();
                let store = store.clone();
                Box::pin(async move {
                    let playlist = store.delete_in(tx, playlist_id).await?;
                    let event =
                        insert_playlist_deleted_event_tx(tx, &action_context, &playlist).await?;
                    insert_playlist_audit_tx(
                        tx,
                        &event,
                        action_context.origin,
                        audit_actor,
                        "delete_playlist",
                        &playlist,
                    )
                    .await?;
                    Ok(ActionCommit::new(playlist, event))
                })
            })
    }

    pub fn add_items(
        &self,
        playlist_id: PlaylistId,
        item_ids: Vec<String>,
        position: Option<u32>,
        added_by_user_id: UserId,
    ) -> Result<Playlist> {
        self.store.add_items(
            playlist_id,
            normalize_item_ids(item_ids),
            position,
            added_by_user_id,
        )
    }

    pub fn add_items_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        playlist_id: PlaylistId,
        item_ids: Vec<String>,
        position: Option<u32>,
        added_by_user_id: UserId,
    ) -> Result<ActionCommit<Playlist>> {
        let item_ids = normalize_item_ids(item_ids);
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        let store = self.store.clone();
        self.store
            .run_in_transaction("add_playlist_items_with_action", move |tx| {
                let item_ids = item_ids.clone();
                let action_context = action_context.clone();
                let audit_actor = audit_actor.clone();
                let store = store.clone();
                Box::pin(async move {
                    let playlist = store
                        .add_items_in(tx, playlist_id, item_ids, position, added_by_user_id)
                        .await?;
                    let event =
                        insert_playlist_items_updated_event_tx(tx, &action_context, &playlist)
                            .await?;
                    insert_playlist_audit_tx(
                        tx,
                        &event,
                        action_context.origin,
                        audit_actor,
                        "add_playlist_items",
                        &playlist,
                    )
                    .await?;
                    Ok(ActionCommit::new(playlist, event))
                })
            })
    }

    pub fn move_item(
        &self,
        playlist_id: PlaylistId,
        playlist_item_id: PlaylistItemId,
        new_index: u32,
    ) -> Result<Playlist> {
        self.store
            .move_item(playlist_id, playlist_item_id, new_index)
    }

    pub fn move_item_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        playlist_id: PlaylistId,
        playlist_item_id: PlaylistItemId,
        new_index: u32,
    ) -> Result<ActionCommit<Playlist>> {
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        let store = self.store.clone();
        self.store
            .run_in_transaction("move_playlist_item_with_action", move |tx| {
                let action_context = action_context.clone();
                let audit_actor = audit_actor.clone();
                let store = store.clone();
                Box::pin(async move {
                    let playlist = store
                        .move_item_in(tx, playlist_id, playlist_item_id, new_index)
                        .await?;
                    let event =
                        insert_playlist_items_updated_event_tx(tx, &action_context, &playlist)
                            .await?;
                    insert_playlist_audit_tx(
                        tx,
                        &event,
                        action_context.origin,
                        audit_actor,
                        "move_playlist_item",
                        &playlist,
                    )
                    .await?;
                    Ok(ActionCommit::new(playlist, event))
                })
            })
    }

    pub fn remove_items(
        &self,
        playlist_id: PlaylistId,
        entry_ids: Vec<String>,
    ) -> Result<Playlist> {
        let entry_ids = entry_ids
            .into_iter()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>();
        self.store.remove_items(playlist_id, entry_ids)
    }

    pub fn remove_items_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        playlist_id: PlaylistId,
        entry_ids: Vec<String>,
    ) -> Result<ActionCommit<Playlist>> {
        let entry_ids = entry_ids
            .into_iter()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>();
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        let store = self.store.clone();
        self.store
            .run_in_transaction("remove_playlist_items_with_action", move |tx| {
                let entry_ids = entry_ids.clone();
                let action_context = action_context.clone();
                let audit_actor = audit_actor.clone();
                let store = store.clone();
                Box::pin(async move {
                    let playlist = store.remove_items_in(tx, playlist_id, entry_ids).await?;
                    let event =
                        insert_playlist_items_updated_event_tx(tx, &action_context, &playlist)
                            .await?;
                    insert_playlist_audit_tx(
                        tx,
                        &event,
                        action_context.origin,
                        audit_actor,
                        "remove_playlist_items",
                        &playlist,
                    )
                    .await?;
                    Ok(ActionCommit::new(playlist, event))
                })
            })
    }

    pub fn upsert_share(
        &self,
        playlist_id: PlaylistId,
        user_id: UserId,
        can_edit: bool,
    ) -> Result<Playlist> {
        self.store.upsert_share(playlist_id, user_id, can_edit)
    }

    pub fn upsert_share_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        playlist_id: PlaylistId,
        user_id: UserId,
        can_edit: bool,
    ) -> Result<ActionCommit<Playlist>> {
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        let store = self.store.clone();
        self.store
            .run_in_transaction("upsert_playlist_share_with_action", move |tx| {
                let action_context = action_context.clone();
                let audit_actor = audit_actor.clone();
                let store = store.clone();
                Box::pin(async move {
                    let playlist = store
                        .upsert_share_in(tx, playlist_id, user_id, can_edit)
                        .await?;
                    let event =
                        insert_playlist_sharing_updated_event_tx(tx, &action_context, &playlist)
                            .await?;
                    insert_playlist_audit_tx(
                        tx,
                        &event,
                        action_context.origin,
                        audit_actor,
                        "upsert_playlist_share",
                        &playlist,
                    )
                    .await?;
                    Ok(ActionCommit::new(playlist, event))
                })
            })
    }

    pub fn remove_share(&self, playlist_id: PlaylistId, user_id: UserId) -> Result<Playlist> {
        self.store.remove_share(playlist_id, user_id)
    }

    pub fn remove_share_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        playlist_id: PlaylistId,
        user_id: UserId,
    ) -> Result<ActionCommit<Playlist>> {
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        let store = self.store.clone();
        self.store
            .run_in_transaction("remove_playlist_share_with_action", move |tx| {
                let action_context = action_context.clone();
                let audit_actor = audit_actor.clone();
                let store = store.clone();
                Box::pin(async move {
                    let playlist = store.remove_share_in(tx, playlist_id, user_id).await?;
                    let event =
                        insert_playlist_sharing_updated_event_tx(tx, &action_context, &playlist)
                            .await?;
                    insert_playlist_audit_tx(
                        tx,
                        &event,
                        action_context.origin,
                        audit_actor,
                        "remove_playlist_share",
                        &playlist,
                    )
                    .await?;
                    Ok(ActionCommit::new(playlist, event))
                })
            })
    }
}

fn normalize_name(name: Option<&str>) -> Result<String> {
    let name = name.unwrap_or("Playlist").trim();
    if name.is_empty() {
        bail!("playlist name is required");
    }
    Ok(name.chars().take(128).collect())
}

fn normalize_optional_text(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.chars().take(64).collect())
}

fn normalize_item_ids(item_ids: Vec<String>) -> Vec<String> {
    item_ids
        .into_iter()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .collect()
}

async fn insert_playlist_created_event_tx(
    tx: &mut crate::persistence::sql::runtime::SqlTx<'_>,
    action_context: &ActionContext,
    playlist: &Playlist,
) -> Result<EventEnvelope> {
    insert_event_log_row_tx(
        tx,
        PLAYLIST_CREATED_TOPIC.to_string(),
        Some(action_context.correlation_id),
        serde_json::to_value(PlaylistCreated {
            playlist_id: playlist.id,
            name: playlist.name.clone(),
            owner_user_id: playlist.owner_user_id,
            media_type: playlist.media_type.clone(),
            open_access: playlist.open_access,
            items: playlist_item_snapshots(&playlist.items),
            shares: playlist_share_snapshots(&playlist.shares),
            created_at: playlist.created_at,
            updated_at: playlist.updated_at,
        })?,
    )
    .await
}

async fn insert_playlist_updated_event_tx(
    tx: &mut crate::persistence::sql::runtime::SqlTx<'_>,
    action_context: &ActionContext,
    playlist: &Playlist,
) -> Result<EventEnvelope> {
    insert_event_log_row_tx(
        tx,
        PLAYLIST_UPDATED_TOPIC.to_string(),
        Some(action_context.correlation_id),
        serde_json::to_value(PlaylistUpdated {
            playlist_id: playlist.id,
            name: playlist.name.clone(),
            owner_user_id: playlist.owner_user_id,
            media_type: playlist.media_type.clone(),
            open_access: playlist.open_access,
            items: playlist_item_snapshots(&playlist.items),
            shares: playlist_share_snapshots(&playlist.shares),
            updated_at: playlist.updated_at,
        })?,
    )
    .await
}

async fn insert_playlist_deleted_event_tx(
    tx: &mut crate::persistence::sql::runtime::SqlTx<'_>,
    action_context: &ActionContext,
    playlist: &Playlist,
) -> Result<EventEnvelope> {
    insert_event_log_row_tx(
        tx,
        PLAYLIST_DELETED_TOPIC.to_string(),
        Some(action_context.correlation_id),
        serde_json::to_value(PlaylistDeleted {
            playlist_id: playlist.id,
            name: playlist.name.clone(),
            owner_user_id: playlist.owner_user_id,
        })?,
    )
    .await
}

async fn insert_playlist_items_updated_event_tx(
    tx: &mut crate::persistence::sql::runtime::SqlTx<'_>,
    action_context: &ActionContext,
    playlist: &Playlist,
) -> Result<EventEnvelope> {
    insert_event_log_row_tx(
        tx,
        PLAYLIST_ITEMS_UPDATED_TOPIC.to_string(),
        Some(action_context.correlation_id),
        serde_json::to_value(PlaylistItemsUpdated {
            playlist_id: playlist.id,
            owner_user_id: playlist.owner_user_id,
            items: playlist_item_snapshots(&playlist.items),
            updated_at: playlist.updated_at,
        })?,
    )
    .await
}

async fn insert_playlist_sharing_updated_event_tx(
    tx: &mut crate::persistence::sql::runtime::SqlTx<'_>,
    action_context: &ActionContext,
    playlist: &Playlist,
) -> Result<EventEnvelope> {
    insert_event_log_row_tx(
        tx,
        PLAYLIST_SHARING_UPDATED_TOPIC.to_string(),
        Some(action_context.correlation_id),
        serde_json::to_value(PlaylistSharingUpdated {
            playlist_id: playlist.id,
            owner_user_id: playlist.owner_user_id,
            open_access: playlist.open_access,
            shares: playlist_share_snapshots(&playlist.shares),
            updated_at: playlist.updated_at,
        })?,
    )
    .await
}

async fn insert_playlist_audit_tx(
    tx: &mut crate::persistence::sql::runtime::SqlTx<'_>,
    event: &EventEnvelope,
    origin: crate::audit::model::AuditOrigin,
    audit_actor: AuditActorRef,
    action: &str,
    playlist: &Playlist,
) -> Result<()> {
    insert_audit_log_row_tx(
        tx,
        event,
        &AuditInsertRow {
            category: AuditCategory::Library,
            action: action.to_string(),
            outcome: AuditOutcome::Succeeded,
            origin,
            actor: audit_actor,
            resource: Some(AuditResourceRef {
                kind: "playlist".to_string(),
                id: playlist.id.to_string(),
            }),
            target: Some(AuditTargetRef {
                kind: "user".to_string(),
                id: playlist.owner_user_id.to_string(),
            }),
            summary_json: serde_json::json!({
                "playlist_id": playlist.id,
                "name": playlist.name,
                "owner_user_id": playlist.owner_user_id,
                "item_count": playlist.items.len(),
                "share_count": playlist.shares.len(),
                "open_access": playlist.open_access,
            }),
        },
    )
    .await
}

fn playlist_item_snapshots(items: &[PlaylistItem]) -> Vec<PlaylistItemSnapshot> {
    items
        .iter()
        .map(|item| PlaylistItemSnapshot {
            playlist_item_id: item.id,
            item_id: item.item_id.clone(),
            position: item.position,
            added_by_user_id: item.added_by_user_id,
            added_at: item.added_at,
        })
        .collect()
}

fn playlist_share_snapshots(shares: &[PlaylistShare]) -> Vec<PlaylistShareSnapshot> {
    shares
        .iter()
        .map(|share| PlaylistShareSnapshot {
            user_id: share.user_id,
            can_edit: share.can_edit,
        })
        .collect()
}
