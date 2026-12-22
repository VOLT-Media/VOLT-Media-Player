use async_graphql::{ComplexObject, Context, Enum, InputObject, Result, SimpleObject};
use volt_model::personalization::{DisplayPreferencesUpdated, UserItemDataUpdated};
use volt_server_core::personalization::model::{
    DisplayPreferences, PersonalizedItemKind, UserItemData,
};

use crate::artwork::types::PrimaryArtworkType;
use crate::context::{app_context, request_actor};
use crate::long::Long;

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum PersonalizedItemKindType {
    Movie,
    Series,
    Episode,
}

impl From<PersonalizedItemKind> for PersonalizedItemKindType {
    fn from(value: PersonalizedItemKind) -> Self {
        match value {
            PersonalizedItemKind::Movie => Self::Movie,
            PersonalizedItemKind::Series => Self::Series,
            PersonalizedItemKind::Episode => Self::Episode,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(complex)]
pub struct UserItemDataType {
    pub item_ref: String,
    pub item_kind: PersonalizedItemKindType,
    pub item_id: String,
    pub is_favorite: bool,
    pub personal_rating: Option<f64>,
    pub played: bool,
    pub play_count: u32,
    pub last_played_at_ms: Option<Long>,
    pub updated_at_ms: Long,
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct UserItemDataEventType {
    pub sequence: Long,
    pub occurred_at_ms: Long,
    pub item_data: UserItemDataType,
}

#[ComplexObject]
impl UserItemDataType {
    async fn primary_artwork(&self, ctx: &Context<'_>) -> Result<Option<PrimaryArtworkType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let artwork = api
            .app
            .library_item_primary_artwork_for_item_ref(actor, &self.item_ref)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(artwork.map(Into::into))
    }
}

impl From<UserItemData> for UserItemDataType {
    fn from(value: UserItemData) -> Self {
        Self {
            item_ref: value.item_ref,
            item_kind: value.item_kind.into(),
            item_id: value.item_id,
            is_favorite: value.is_favorite,
            personal_rating: value.personal_rating,
            played: value.played,
            play_count: value.play_count,
            last_played_at_ms: value.last_played_at_ms.map(Long),
            updated_at_ms: Long(value.updated_at_ms),
        }
    }
}

impl TryFrom<UserItemDataUpdated> for UserItemDataType {
    type Error = ();

    fn try_from(value: UserItemDataUpdated) -> Result<Self, Self::Error> {
        let item_kind = PersonalizedItemKind::parse(&value.item_kind).ok_or(())?;
        Ok(Self {
            item_ref: value.item_ref,
            item_kind: item_kind.into(),
            item_id: value.item_id,
            is_favorite: value.is_favorite,
            personal_rating: value.personal_rating,
            played: value.played,
            play_count: value.play_count,
            last_played_at_ms: value.last_played_at_ms.map(Long),
            updated_at_ms: Long(value.updated_at_ms),
        })
    }
}

#[derive(Debug, Clone, SimpleObject)]
pub struct DisplayPreferenceEntryType {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, InputObject)]
pub struct DisplayPreferenceEntryInputType {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct DisplayPreferencesType {
    pub display_preferences_id: String,
    pub client: String,
    pub view_type: Option<String>,
    pub sort_by: String,
    pub index_by: Option<String>,
    pub remember_indexing: bool,
    pub primary_image_height: u32,
    pub primary_image_width: u32,
    pub custom_prefs: Vec<DisplayPreferenceEntryType>,
    pub scroll_direction: String,
    pub show_backdrop: bool,
    pub remember_sorting: bool,
    pub sort_order: String,
    pub show_sidebar: bool,
    pub updated_at_ms: Long,
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct DisplayPreferencesEventType {
    pub sequence: Long,
    pub occurred_at_ms: Long,
    pub preferences: DisplayPreferencesType,
}

impl From<DisplayPreferences> for DisplayPreferencesType {
    fn from(value: DisplayPreferences) -> Self {
        Self {
            display_preferences_id: value.display_preferences_id,
            client: value.client,
            view_type: value.view_type,
            sort_by: value.sort_by,
            index_by: value.index_by,
            remember_indexing: value.remember_indexing,
            primary_image_height: value.primary_image_height,
            primary_image_width: value.primary_image_width,
            custom_prefs: value
                .custom_prefs
                .into_iter()
                .map(|(key, value)| DisplayPreferenceEntryType { key, value })
                .collect(),
            scroll_direction: value.scroll_direction,
            show_backdrop: value.show_backdrop,
            remember_sorting: value.remember_sorting,
            sort_order: value.sort_order,
            show_sidebar: value.show_sidebar,
            updated_at_ms: Long(value.updated_at_ms),
        }
    }
}

impl From<DisplayPreferencesUpdated> for DisplayPreferencesType {
    fn from(value: DisplayPreferencesUpdated) -> Self {
        Self {
            display_preferences_id: value.display_preferences_id,
            client: value.client,
            view_type: value.view_type,
            sort_by: value.sort_by,
            index_by: value.index_by,
            remember_indexing: value.remember_indexing,
            primary_image_height: value.primary_image_height,
            primary_image_width: value.primary_image_width,
            custom_prefs: value
                .custom_prefs
                .into_iter()
                .map(|(key, value)| DisplayPreferenceEntryType { key, value })
                .collect(),
            scroll_direction: value.scroll_direction,
            show_backdrop: value.show_backdrop,
            remember_sorting: value.remember_sorting,
            sort_order: value.sort_order,
            show_sidebar: value.show_sidebar,
            updated_at_ms: Long(value.updated_at_ms),
        }
    }
}

#[derive(Debug, Clone, InputObject)]
pub struct DisplayPreferencesEventFilterInput {
    pub display_preferences_id: Option<String>,
    pub client: Option<String>,
}

#[derive(Debug, Clone, Default, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct DisplayPreferencesEventHistoryInputType {
    pub after_sequence: Option<Long>,
    pub limit: Option<i32>,
    pub filter: Option<DisplayPreferencesEventFilterInput>,
}

#[derive(Debug, Clone, Default, InputObject)]
pub struct UserItemDataEventFilterInput {
    pub item_ref: Option<String>,
    pub playable_ref: Option<String>,
}

#[derive(Debug, Clone, Default, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct UserItemDataEventHistoryInputType {
    pub after_sequence: Option<Long>,
    pub limit: Option<i32>,
    pub filter: Option<UserItemDataEventFilterInput>,
}

#[derive(Debug, Clone, InputObject)]
pub struct SetUserItemFavoriteInputType {
    pub item_ref: String,
    pub is_favorite: bool,
}

#[derive(Debug, Clone, InputObject)]
pub struct SetUserItemFavoriteForPlayableInputType {
    pub playable_ref: String,
    pub is_favorite: bool,
}

#[derive(Debug, Clone, InputObject)]
pub struct SetUserItemsPlayedInputType {
    pub item_refs: Vec<String>,
    pub played: bool,
}

#[derive(Debug, Clone, InputObject)]
pub struct SetUserItemPlayedInputType {
    pub item_ref: String,
    pub played: bool,
    pub last_played_at_ms: Option<Long>,
}

#[derive(Debug, Clone, InputObject)]
pub struct SetUserItemPlayedForPlayableInputType {
    pub playable_ref: String,
    pub played: bool,
    pub last_played_at_ms: Option<Long>,
}

#[derive(Debug, Clone, InputObject)]
pub struct SetUserItemRatingInputType {
    pub item_ref: String,
    pub personal_rating: Option<f64>,
}

#[derive(Debug, Clone, InputObject)]
pub struct SetUserItemRatingForPlayableInputType {
    pub playable_ref: String,
    pub personal_rating: Option<f64>,
}

#[derive(Debug, Clone, InputObject)]
pub struct SaveDisplayPreferencesInputType {
    pub display_preferences_id: String,
    pub client: String,
    pub view_type: Option<String>,
    pub sort_by: Option<String>,
    pub index_by: Option<String>,
    pub remember_indexing: Option<bool>,
    pub primary_image_height: Option<u32>,
    pub primary_image_width: Option<u32>,
    pub custom_prefs: Option<Vec<DisplayPreferenceEntryInputType>>,
    pub scroll_direction: Option<String>,
    pub show_backdrop: Option<bool>,
    pub remember_sorting: Option<bool>,
    pub sort_order: Option<String>,
    pub show_sidebar: Option<bool>,
}
