use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SearchStateSnapshot {
    Disabled,
    Starting,
    Ready,
    Degraded,
    Rebuilding,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SearchBackendKindSnapshot {
    Meilisearch,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SearchOwnerKindSnapshot {
    FirstParty,
    Plugin,
    Synthetic,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SearchSectionKindSnapshot {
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

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SearchStatusSnapshot {
    pub state: SearchStateSnapshot,
    pub backend_kind: SearchBackendKindSnapshot,
    pub binary_path: Option<String>,
    pub binary_version: Option<String>,
    pub active_generation_id: u64,
    pub schema_version: u32,
    pub last_successful_sync_at_ms: Option<u64>,
    pub last_successful_rebuild_at_ms: Option<u64>,
    pub last_error_code: Option<String>,
    pub last_error_summary: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SearchHitSnapshot {
    pub document_id: String,
    pub owner_kind: SearchOwnerKindSnapshot,
    pub section_kind: SearchSectionKindSnapshot,
    pub resource_id: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub library_ids: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SearchSectionSnapshot {
    pub kind: SearchSectionKindSnapshot,
    pub total_hits: u64,
    pub items: Vec<SearchHitSnapshot>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SearchResultSnapshot {
    pub status: SearchStateSnapshot,
    pub degraded_reason: Option<String>,
    pub top_hits: Vec<SearchHitSnapshot>,
    pub sections: Vec<SearchSectionSnapshot>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct SearchQuerySnapshot {
    pub search: SearchResultSnapshot,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct SearchStatusQuerySnapshot {
    #[serde(rename = "searchStatus")]
    pub search_status: SearchStatusSnapshot,
}

#[derive(Debug, thiserror::Error)]
pub enum SearchDecodeError {
    #[error("GraphQL response did not include `{field}`")]
    MissingField { field: &'static str },
    #[error("invalid search payload: {0}")]
    InvalidPayload(#[source] serde_json::Error),
}

impl SearchQuerySnapshot {
    pub fn from_graphql_data(data: &Value) -> Result<Self, SearchDecodeError> {
        Ok(Self {
            search: decode_search_graphql_field(data, "search")?,
        })
    }

    pub fn graphql_value(data: &Value) -> Result<&Value, SearchDecodeError> {
        decode_search_graphql_field_value(data, "search")
    }
}

impl SearchStatusQuerySnapshot {
    pub fn from_graphql_data(data: &Value) -> Result<Self, SearchDecodeError> {
        Ok(Self {
            search_status: decode_search_graphql_field(data, "searchStatus")?,
        })
    }

    pub fn graphql_value(data: &Value) -> Result<&Value, SearchDecodeError> {
        decode_search_graphql_field_value(data, "searchStatus")
    }
}

fn decode_search_graphql_field<T>(data: &Value, field: &'static str) -> Result<T, SearchDecodeError>
where
    T: DeserializeOwned,
{
    let payload = decode_search_graphql_field_value(data, field)?;

    serde_json::from_value(payload.clone()).map_err(SearchDecodeError::InvalidPayload)
}

fn decode_search_graphql_field_value<'a>(
    data: &'a Value,
    field: &'static str,
) -> Result<&'a Value, SearchDecodeError> {
    data.get(field)
        .filter(|value| !value.is_null())
        .ok_or(SearchDecodeError::MissingField { field })
}
