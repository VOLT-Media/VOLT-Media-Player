use async_graphql::{ComplexObject, Context, Enum, InputObject, Result, SimpleObject};
use volt_model::identity::ids::UserId;
use volt_server_core::playlists::model::{
    Playlist, PlaylistItem, PlaylistShare, PlaylistShareInput,
};

use crate::context::{app_context, request_actor};
use crate::library::types::{PlayerPlayableType, SavedTitleType};
use crate::long::Long;

#[derive(Debug, Clone, SimpleObject)]
#[graphql(complex)]
pub struct PlaylistType {
    pub id: String,
    pub name: String,
    pub owner_user_id: String,
    pub media_type: Option<String>,
    pub open_access: bool,
    pub created_at_ms: Long,
    pub updated_at_ms: Long,
    pub item_ids: Vec<String>,
    pub items: Vec<PlaylistItemType>,
    pub shares: Vec<PlaylistShareType>,
}

impl From<Playlist> for PlaylistType {
    fn from(value: Playlist) -> Self {
        Self {
            id: value.id.to_string(),
            name: value.name,
            owner_user_id: value.owner_user_id.to_string(),
            media_type: value.media_type,
            open_access: value.open_access,
            created_at_ms: Long(value.created_at.0),
            updated_at_ms: Long(value.updated_at.0),
            item_ids: value
                .items
                .iter()
                .map(|item| item.item_id.clone())
                .collect(),
            items: value.items.into_iter().map(Into::into).collect(),
            shares: value.shares.into_iter().map(Into::into).collect(),
        }
    }
}

#[ComplexObject]
impl PlaylistType {
    /// The titles of this playlist that the viewer can open.
    async fn titles(&self, ctx: &Context<'_>, limit: Option<u32>) -> Result<Vec<SavedTitleType>> {
        SavedTitleType::load(ctx, &self.item_ids, limit)
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(complex)]
pub struct PlaylistItemType {
    pub id: String,
    pub item_id: String,
    pub position: u32,
    pub added_by_user_id: String,
    pub added_at_ms: Long,
}

impl From<PlaylistItem> for PlaylistItemType {
    fn from(value: PlaylistItem) -> Self {
        Self {
            id: value.id.to_string(),
            item_id: value.item_id,
            position: value.position,
            added_by_user_id: value.added_by_user_id.to_string(),
            added_at_ms: Long(value.added_at.0),
        }
    }
}

#[ComplexObject]
impl PlaylistItemType {
    async fn playable(&self, ctx: &Context<'_>) -> Result<Option<PlayerPlayableType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let playable = api
            .app
            .player_playable(actor, &self.item_id)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(playable.map(Into::into))
    }
}

#[derive(Debug, Clone, SimpleObject)]
pub struct PlaylistShareType {
    pub user_id: String,
    pub can_edit: bool,
}

impl From<PlaylistShare> for PlaylistShareType {
    fn from(value: PlaylistShare) -> Self {
        Self {
            user_id: value.user_id.to_string(),
            can_edit: value.can_edit,
        }
    }
}

#[derive(Debug, Clone, InputObject)]
pub struct PlaylistShareInputType {
    pub user_id: String,
    pub can_edit: bool,
}

impl TryFrom<PlaylistShareInputType> for PlaylistShareInput {
    type Error = async_graphql::Error;

    fn try_from(value: PlaylistShareInputType) -> Result<Self, Self::Error> {
        Ok(Self {
            user_id: parse_user_id(&value.user_id)?,
            can_edit: value.can_edit,
        })
    }
}

#[derive(Debug, Clone, InputObject)]
pub struct CreatePlaylistInputType {
    pub name: Option<String>,
    pub owner_user_id: Option<String>,
    pub media_type: Option<String>,
    pub open_access: Option<bool>,
    pub item_ids: Vec<String>,
    pub shares: Option<Vec<PlaylistShareInputType>>,
}

#[derive(Debug, Clone, InputObject)]
pub struct UpdatePlaylistInputType {
    pub playlist_id: String,
    pub name: Option<String>,
    pub item_ids: Option<Vec<String>>,
    pub open_access: Option<bool>,
    pub shares: Option<Vec<PlaylistShareInputType>>,
}

#[derive(Debug, Clone, InputObject)]
pub struct UpdatePlaylistItemsInputType {
    pub playlist_id: String,
    pub item_ids: Vec<String>,
    pub position: Option<u32>,
    pub user_id: Option<String>,
}

#[derive(Debug, Clone, InputObject)]
pub struct MovePlaylistItemInputType {
    pub playlist_id: String,
    pub playlist_item_id: String,
    pub new_index: u32,
}

#[derive(Debug, Clone, InputObject)]
pub struct RemovePlaylistItemsInputType {
    pub playlist_id: String,
    pub entry_ids: Vec<String>,
}

#[derive(Debug, Clone, InputObject)]
pub struct UpdatePlaylistShareInputType {
    pub playlist_id: String,
    pub user_id: String,
    pub can_edit: bool,
}

#[derive(Debug, Clone, InputObject)]
pub struct RemovePlaylistShareInputType {
    pub playlist_id: String,
    pub user_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
pub enum PlaylistEventKindType {
    Created,
    Updated,
    ItemsUpdated,
    SharingUpdated,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct PlaylistEventType {
    pub sequence: Long,
    pub occurred_at_ms: Long,
    pub event_kind: PlaylistEventKindType,
    pub playlist: PlaylistType,
}

#[derive(Debug, Clone, Default, InputObject)]
pub struct PlaylistEventFilterInput {
    pub owner_user_id: Option<String>,
    pub playlist_id: Option<String>,
}

#[derive(Debug, Clone, Default, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct PlaylistEventHistoryInputType {
    pub after_sequence: Option<Long>,
    pub limit: Option<i32>,
    pub filter: Option<PlaylistEventFilterInput>,
}

pub fn parse_user_id(value: &str) -> async_graphql::Result<UserId> {
    value
        .parse::<UserId>()
        .map_err(|error| async_graphql::Error::new(error.to_string()))
}
