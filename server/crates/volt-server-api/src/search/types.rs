use async_graphql::{Enum, InputObject, SimpleObject};

use volt_model::identity::ids::LibraryId;
use volt_model::search::{
    SearchBackendKind, SearchHit, SearchInput, SearchOwnerKind, SearchResult, SearchSection,
    SearchSectionKind, SearchState, SearchStatus,
};

use crate::long::Long;

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum SearchStateType {
    Disabled,
    Starting,
    Ready,
    Degraded,
    Rebuilding,
}

impl From<SearchState> for SearchStateType {
    fn from(value: SearchState) -> Self {
        match value {
            SearchState::Disabled => Self::Disabled,
            SearchState::Starting => Self::Starting,
            SearchState::Ready => Self::Ready,
            SearchState::Degraded => Self::Degraded,
            SearchState::Rebuilding => Self::Rebuilding,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum SearchBackendKindType {
    Meilisearch,
}

impl From<SearchBackendKind> for SearchBackendKindType {
    fn from(value: SearchBackendKind) -> Self {
        match value {
            SearchBackendKind::Meilisearch => Self::Meilisearch,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum SearchOwnerKindType {
    FirstParty,
    Plugin,
    Synthetic,
}

impl From<SearchOwnerKind> for SearchOwnerKindType {
    fn from(value: SearchOwnerKind) -> Self {
        match value {
            SearchOwnerKind::FirstParty => Self::FirstParty,
            SearchOwnerKind::Plugin => Self::Plugin,
            SearchOwnerKind::Synthetic => Self::Synthetic,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
#[graphql(rename_items = "SCREAMING_SNAKE_CASE")]
pub enum SearchSectionKindType {
    Movies,
    Series,
    Seasons,
    Episodes,
    Artists,
    Albums,
    Tracks,
    Collections,
    People,
}

impl From<SearchSectionKind> for SearchSectionKindType {
    fn from(value: SearchSectionKind) -> Self {
        match value {
            SearchSectionKind::Movies => Self::Movies,
            SearchSectionKind::Series => Self::Series,
            SearchSectionKind::Seasons => Self::Seasons,
            SearchSectionKind::Episodes => Self::Episodes,
            SearchSectionKind::Artists => Self::Artists,
            SearchSectionKind::Albums => Self::Albums,
            SearchSectionKind::Tracks => Self::Tracks,
            SearchSectionKind::Collections => Self::Collections,
            SearchSectionKind::People => Self::People,
        }
    }
}

#[derive(Debug, Clone, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct SearchInputType {
    pub query: String,
    pub library_ids: Option<Vec<String>>,
    pub top_hits_limit: Option<i32>,
    pub section_limit: Option<i32>,
}

impl TryFrom<SearchInputType> for SearchInput {
    type Error = async_graphql::Error;

    fn try_from(value: SearchInputType) -> Result<Self, Self::Error> {
        Ok(Self {
            query: value.query,
            library_ids: parse_library_ids(value.library_ids)?,
            top_hits_limit: optional_positive_u32(value.top_hits_limit, "topHitsLimit")?,
            section_limit: optional_positive_u32(value.section_limit, "sectionLimit")?,
        })
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct SearchHitType {
    pub document_id: String,
    pub owner_kind: SearchOwnerKindType,
    pub section_kind: SearchSectionKindType,
    pub resource_id: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub library_ids: Vec<String>,
}

impl From<SearchHit> for SearchHitType {
    fn from(value: SearchHit) -> Self {
        Self {
            document_id: value.document_id,
            owner_kind: value.owner_kind.into(),
            section_kind: value.section_kind.into(),
            resource_id: value.resource_id,
            title: value.title,
            subtitle: value.subtitle,
            library_ids: value
                .library_ids
                .into_iter()
                .map(|id| id.to_string())
                .collect(),
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct SearchSectionType {
    pub kind: SearchSectionKindType,
    pub total_hits: u64,
    pub items: Vec<SearchHitType>,
}

impl From<SearchSection> for SearchSectionType {
    fn from(value: SearchSection) -> Self {
        Self {
            kind: value.kind.into(),
            total_hits: value.total_hits,
            items: value.items.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct SearchResultType {
    pub status: SearchStateType,
    pub degraded_reason: Option<String>,
    pub top_hits: Vec<SearchHitType>,
    pub sections: Vec<SearchSectionType>,
}

impl From<SearchResult> for SearchResultType {
    fn from(value: SearchResult) -> Self {
        Self {
            status: value.status.into(),
            degraded_reason: value.degraded_reason,
            top_hits: value.top_hits.into_iter().map(Into::into).collect(),
            sections: value.sections.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct SearchStatusType {
    pub state: SearchStateType,
    pub backend_kind: SearchBackendKindType,
    pub binary_path: Option<String>,
    pub binary_version: Option<String>,
    pub active_generation_id: u64,
    pub schema_version: u32,
    pub last_successful_sync_at_ms: Option<Long>,
    pub last_successful_rebuild_at_ms: Option<Long>,
    pub last_error_code: Option<String>,
    pub last_error_summary: Option<String>,
}

impl From<SearchStatus> for SearchStatusType {
    fn from(value: SearchStatus) -> Self {
        Self {
            state: value.state.into(),
            backend_kind: value.backend_kind.into(),
            binary_path: value.binary_path,
            binary_version: value.binary_version,
            active_generation_id: value.active_generation_id,
            schema_version: value.schema_version,
            last_successful_sync_at_ms: value.last_successful_sync_at_ms.map(Long),
            last_successful_rebuild_at_ms: value.last_successful_rebuild_at_ms.map(Long),
            last_error_code: value.last_error_code,
            last_error_summary: value.last_error_summary,
        }
    }
}

fn parse_library_ids(value: Option<Vec<String>>) -> async_graphql::Result<Vec<LibraryId>> {
    value
        .unwrap_or_default()
        .into_iter()
        .map(|value| {
            value
                .parse::<LibraryId>()
                .map_err(|error| async_graphql::Error::new(error.to_string()))
        })
        .collect()
}

fn optional_positive_u32(
    value: Option<i32>,
    field_name: &'static str,
) -> async_graphql::Result<Option<u32>> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value <= 0 {
        return Err(async_graphql::Error::new(format!(
            "{field_name} must be positive"
        )));
    }
    u32::try_from(value)
        .map(Some)
        .map_err(|_| async_graphql::Error::new(format!("{field_name} is too large")))
}
