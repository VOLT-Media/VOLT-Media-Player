use async_graphql::{Enum, InputObject, SimpleObject};
use volt_server_core::library::model::{
    LibraryItemPrimaryArtwork, PrimaryArtworkSource, PrimaryArtworkStatus,
};

use crate::library::types::LibraryItemKindType;
use crate::long::Long;

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum PrimaryArtworkStatusType {
    Missing,
    Available,
}

impl From<PrimaryArtworkStatus> for PrimaryArtworkStatusType {
    fn from(value: PrimaryArtworkStatus) -> Self {
        match value {
            PrimaryArtworkStatus::Missing => Self::Missing,
            PrimaryArtworkStatus::Available => Self::Available,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum PrimaryArtworkSourceType {
    Uploaded,
    Remote,
}

impl From<PrimaryArtworkSource> for PrimaryArtworkSourceType {
    fn from(value: PrimaryArtworkSource) -> Self {
        match value {
            PrimaryArtworkSource::Uploaded => Self::Uploaded,
            PrimaryArtworkSource::Remote => Self::Remote,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct PrimaryArtworkType {
    pub item_kind: LibraryItemKindType,
    pub item_id: String,
    pub library_root_id: String,
    pub image_type: String,
    pub status: PrimaryArtworkStatusType,
    pub source: Option<PrimaryArtworkSourceType>,
    pub url: Option<String>,
    pub content_type: Option<String>,
    pub content_length_bytes: Option<Long>,
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct PrimaryArtworkEventType {
    pub sequence: Long,
    pub occurred_at_ms: Long,
    pub artwork: PrimaryArtworkType,
}

#[derive(Debug, Clone, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct PrimaryArtworkEventHistoryInputType {
    pub item_id: String,
    pub after_sequence: Option<Long>,
    pub limit: Option<i32>,
}

impl From<LibraryItemPrimaryArtwork> for PrimaryArtworkType {
    fn from(value: LibraryItemPrimaryArtwork) -> Self {
        Self {
            item_kind: value.item_kind.into(),
            item_id: value.item_id,
            library_root_id: value.library_root_id.to_string(),
            image_type: value.image_type,
            status: value.status.into(),
            source: value.source.map(Into::into),
            url: value.url,
            content_type: value.content_type,
            content_length_bytes: value.content_length_bytes.map(Long),
        }
    }
}
