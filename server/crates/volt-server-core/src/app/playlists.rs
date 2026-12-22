use anyhow::{Result, anyhow, bail};
use volt_model::events::envelope::EventEnvelope;
use volt_model::identity::ids::{PlaylistId, PlaylistItemId, UserId};
use volt_model::playlists::{
    PLAYLIST_CREATED_TOPIC, PLAYLIST_ITEMS_UPDATED_TOPIC, PLAYLIST_SHARING_UPDATED_TOPIC,
    PLAYLIST_UPDATED_TOPIC,
};

use crate::audit::model::{ActionContext, AuditActorRef};
use crate::authz::model::ActorContext;
use crate::playlists::model::{CreatePlaylistInput, Playlist, PlaylistShare, UpdatePlaylistInput};

use super::{App, MAX_EVENT_HISTORY_LIMIT};

const PLAYLIST_EVENT_TOPICS: [&str; 4] = [
    PLAYLIST_CREATED_TOPIC,
    PLAYLIST_UPDATED_TOPIC,
    PLAYLIST_ITEMS_UPDATED_TOPIC,
    PLAYLIST_SHARING_UPDATED_TOPIC,
];

impl App {
    pub fn create_playlist(
        &self,
        actor: &ActorContext,
        input: CreatePlaylistInput,
    ) -> Result<Playlist> {
        let action_context = self.system_action_context();
        self.create_playlist_with_action(&action_context, actor, input)
    }

    pub fn create_playlist_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        input: CreatePlaylistInput,
    ) -> Result<Playlist> {
        let actor_user_id = self.playlist_actor_user_id(actor)?;
        if !actor.is_admin() && input.owner_user_id != actor_user_id {
            bail!("forbidden");
        }
        self.ensure_titles_visible(actor, &input.item_ids)?;
        let commit = self.playlists.create_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            input,
        )?;
        self.publish_action_commit(&commit)?;
        let mut playlist=commit.value;
        playlist.items.retain(|item|self.ensure_catalog_id_age(actor,item.item_id.as_str()).is_ok());
        Ok(playlist)
    }

    pub fn playlist(
        &self,
        actor: &ActorContext,
        playlist_id: PlaylistId,
    ) -> Result<Option<Playlist>> {
        self.authz
            .ensure_authenticated(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        let Some(mut playlist) = self.playlists.get(playlist_id)? else {
            return Ok(None);
        };
        if !can_view_playlist(actor, &playlist) {
            bail!("forbidden");
        }
        playlist.items.retain(|item|self.ensure_catalog_id_age(actor,item.item_id.as_str()).is_ok());
        Ok(Some(playlist))
    }

    pub fn playlists(
        &self,
        actor: &ActorContext,
        owner_user_id: Option<UserId>,
    ) -> Result<Vec<Playlist>> {
        let actor_user_id = self.playlist_actor_user_id(actor)?;
        let owner_user_id = owner_user_id.unwrap_or(actor_user_id);
        if !actor.is_admin() && owner_user_id != actor_user_id {
            bail!("forbidden");
        }
        Ok(self
            .playlists
            .list_for_user(owner_user_id)?
            .into_iter()
            .filter(|playlist| can_view_playlist(actor, playlist))
            .map(|mut playlist| { playlist.items.retain(|item|self.ensure_catalog_id_age(actor,item.item_id.as_str()).is_ok()); playlist })
            .collect())
    }

    pub fn playlist_event_history(
        &self,
        actor: &ActorContext,
        after_sequence: u64,
        limit: u32,
    ) -> Result<Vec<EventEnvelope>> {
        self.authz
            .ensure_authenticated(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        if limit == 0 {
            bail!("event history limit must be positive");
        }
        if limit > MAX_EVENT_HISTORY_LIMIT {
            bail!("event history limit must be at most {MAX_EVENT_HISTORY_LIMIT}");
        }
        self.datastore.event_log_store().list_events_after_topics(
            after_sequence,
            &PLAYLIST_EVENT_TOPICS,
            limit,
        )
    }

    pub fn update_playlist(
        &self,
        actor: &ActorContext,
        playlist_id: PlaylistId,
        input: UpdatePlaylistInput,
    ) -> Result<Playlist> {
        let action_context = self.system_action_context();
        self.update_playlist_with_action(&action_context, actor, playlist_id, input)
    }

    pub fn update_playlist_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        playlist_id: PlaylistId,
        input: UpdatePlaylistInput,
    ) -> Result<Playlist> {
        let playlist = self.editable_playlist(actor, playlist_id)?;
        if (input.open_access.is_some() || input.shares.is_some())
            && !can_administer_playlist(actor, &playlist)
        {
            bail!("forbidden");
        }
        if let Some(ids) = &input.item_ids {
            let added = ids
                .iter()
                .filter(|id| !playlist.items.iter().any(|item| item.item_id == **id))
                .cloned()
                .collect::<Vec<_>>();
            self.ensure_titles_visible(actor, &added)?;
        }
        let commit = self.playlists.update_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            playlist_id,
            input,
        )?;
        self.publish_action_commit(&commit)?;
        let mut playlist=commit.value;
        playlist.items.retain(|item|self.ensure_catalog_id_age(actor,item.item_id.as_str()).is_ok());
        Ok(playlist)
    }

    /// Only the owner or an administrator can delete a playlist; people it is shared with cannot.
    pub fn delete_playlist_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        playlist_id: PlaylistId,
    ) -> Result<()> {
        self.administerable_playlist(actor, playlist_id)?;
        let commit = self.playlists.delete_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            playlist_id,
        )?;
        self.publish_action_commit(&commit)
    }

    pub fn add_playlist_items(
        &self,
        actor: &ActorContext,
        playlist_id: PlaylistId,
        item_ids: Vec<String>,
        position: Option<u32>,
        user_id: Option<UserId>,
    ) -> Result<Playlist> {
        let action_context = self.system_action_context();
        self.add_playlist_items_with_action(
            &action_context,
            actor,
            playlist_id,
            item_ids,
            position,
            user_id,
        )
    }

    pub fn add_playlist_items_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        playlist_id: PlaylistId,
        item_ids: Vec<String>,
        position: Option<u32>,
        user_id: Option<UserId>,
    ) -> Result<Playlist> {
        let actor_user_id = self.playlist_actor_user_id(actor)?;
        let playlist = self.editable_playlist(actor, playlist_id)?;
        let added_by_user_id = user_id.unwrap_or(actor_user_id);
        if !actor.is_admin() && added_by_user_id != actor_user_id {
            bail!("forbidden");
        }
        if !can_edit_playlist(actor, &playlist) {
            bail!("forbidden");
        }
        self.ensure_titles_visible(actor, &item_ids)?;
        let commit = self.playlists.add_items_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            playlist_id,
            item_ids,
            position,
            added_by_user_id,
        )?;
        self.publish_action_commit(&commit)?;
        let mut playlist=commit.value;
        playlist.items.retain(|item|self.ensure_catalog_id_age(actor,item.item_id.as_str()).is_ok());
        Ok(playlist)
    }

    pub fn move_playlist_item(
        &self,
        actor: &ActorContext,
        playlist_id: PlaylistId,
        playlist_item_id: PlaylistItemId,
        new_index: u32,
    ) -> Result<Playlist> {
        let action_context = self.system_action_context();
        self.move_playlist_item_with_action(
            &action_context,
            actor,
            playlist_id,
            playlist_item_id,
            new_index,
        )
    }

    pub fn move_playlist_item_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        playlist_id: PlaylistId,
        playlist_item_id: PlaylistItemId,
        new_index: u32,
    ) -> Result<Playlist> {
        self.editable_playlist(actor, playlist_id)?;
        let commit = self.playlists.move_item_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            playlist_id,
            playlist_item_id,
            new_index,
        )?;
        self.publish_action_commit(&commit)?;
        let mut playlist=commit.value;
        playlist.items.retain(|item|self.ensure_catalog_id_age(actor,item.item_id.as_str()).is_ok());
        Ok(playlist)
    }

    pub fn remove_playlist_items(
        &self,
        actor: &ActorContext,
        playlist_id: PlaylistId,
        entry_ids: Vec<String>,
    ) -> Result<Playlist> {
        let action_context = self.system_action_context();
        self.remove_playlist_items_with_action(&action_context, actor, playlist_id, entry_ids)
    }

    pub fn remove_playlist_items_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        playlist_id: PlaylistId,
        entry_ids: Vec<String>,
    ) -> Result<Playlist> {
        self.editable_playlist(actor, playlist_id)?;
        let commit = self.playlists.remove_items_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            playlist_id,
            entry_ids,
        )?;
        self.publish_action_commit(&commit)?;
        let mut playlist=commit.value;
        playlist.items.retain(|item|self.ensure_catalog_id_age(actor,item.item_id.as_str()).is_ok());
        Ok(playlist)
    }

    pub fn playlist_users(
        &self,
        actor: &ActorContext,
        playlist_id: PlaylistId,
    ) -> Result<Vec<PlaylistShare>> {
        let Some(playlist) = self.playlist(actor, playlist_id)? else {
            bail!("playlist not found");
        };
        if !can_administer_playlist(actor, &playlist) {
            bail!("forbidden");
        }
        Ok(playlist.shares)
    }

    pub fn playlist_user(
        &self,
        actor: &ActorContext,
        playlist_id: PlaylistId,
        user_id: UserId,
    ) -> Result<Option<PlaylistShare>> {
        let Some(playlist) = self.playlist(actor, playlist_id)? else {
            bail!("playlist not found");
        };
        if !can_administer_playlist(actor, &playlist) && actor.user_id() != Some(user_id) {
            bail!("forbidden");
        }
        if playlist.owner_user_id == user_id {
            return Ok(Some(PlaylistShare {
                user_id,
                can_edit: true,
            }));
        }
        Ok(playlist
            .shares
            .into_iter()
            .find(|share| share.user_id == user_id))
    }

    pub fn update_playlist_user(
        &self,
        actor: &ActorContext,
        playlist_id: PlaylistId,
        user_id: UserId,
        can_edit: bool,
    ) -> Result<Playlist> {
        let action_context = self.system_action_context();
        self.update_playlist_user_with_action(
            &action_context,
            actor,
            playlist_id,
            user_id,
            can_edit,
        )
    }

    pub fn update_playlist_user_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        playlist_id: PlaylistId,
        user_id: UserId,
        can_edit: bool,
    ) -> Result<Playlist> {
        let playlist = self.administerable_playlist(actor, playlist_id)?;
        if playlist.owner_user_id == user_id {
            bail!("forbidden");
        }
        let commit = self.playlists.upsert_share_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            playlist_id,
            user_id,
            can_edit,
        )?;
        self.publish_action_commit(&commit)?;
        let mut playlist=commit.value;
        playlist.items.retain(|item|self.ensure_catalog_id_age(actor,item.item_id.as_str()).is_ok());
        Ok(playlist)
    }

    pub fn remove_playlist_user(
        &self,
        actor: &ActorContext,
        playlist_id: PlaylistId,
        user_id: UserId,
    ) -> Result<Playlist> {
        let action_context = self.system_action_context();
        self.remove_playlist_user_with_action(&action_context, actor, playlist_id, user_id)
    }

    pub fn remove_playlist_user_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        playlist_id: PlaylistId,
        user_id: UserId,
    ) -> Result<Playlist> {
        let playlist = self.administerable_playlist(actor, playlist_id)?;
        if playlist.owner_user_id == user_id {
            bail!("forbidden");
        }
        let commit = self.playlists.remove_share_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            playlist_id,
            user_id,
        )?;
        self.publish_action_commit(&commit)?;
        let mut playlist=commit.value;
        playlist.items.retain(|item|self.ensure_catalog_id_age(actor,item.item_id.as_str()).is_ok());
        Ok(playlist)
    }

    fn editable_playlist(&self, actor: &ActorContext, playlist_id: PlaylistId) -> Result<Playlist> {
        let Some(playlist) = self.playlist(actor, playlist_id)? else {
            bail!("playlist not found");
        };
        if !can_edit_playlist(actor, &playlist) {
            bail!("forbidden");
        }
        Ok(playlist)
    }

    fn administerable_playlist(
        &self,
        actor: &ActorContext,
        playlist_id: PlaylistId,
    ) -> Result<Playlist> {
        let Some(playlist) = self.playlist(actor, playlist_id)? else {
            bail!("playlist not found");
        };
        if !can_administer_playlist(actor, &playlist) {
            bail!("forbidden");
        }
        Ok(playlist)
    }

    fn playlist_actor_user_id(&self, actor: &ActorContext) -> Result<UserId> {
        self.authz
            .ensure_authenticated(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        actor
            .user_id()
            .ok_or_else(|| anyhow!("authenticated user required for playlists"))
    }
}

fn can_view_playlist(actor: &ActorContext, playlist: &Playlist) -> bool {
    actor.is_admin()
        || playlist.open_access
        || actor.user_id().is_some_and(|user_id| {
            playlist.owner_user_id == user_id
                || playlist.shares.iter().any(|share| share.user_id == user_id)
        })
}

fn can_edit_playlist(actor: &ActorContext, playlist: &Playlist) -> bool {
    can_administer_playlist(actor, playlist)
        || actor.user_id().is_some_and(|user_id| {
            playlist
                .shares
                .iter()
                .any(|share| share.user_id == user_id && share.can_edit)
        })
}

fn can_administer_playlist(actor: &ActorContext, playlist: &Playlist) -> bool {
    actor.is_admin()
        || actor
            .user_id()
            .is_some_and(|user_id| playlist.owner_user_id == user_id)
}
