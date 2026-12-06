use serde::{Deserialize, Serialize};

use crate::identity::ids::LibraryId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchState {
    Disabled,
    Starting,
    Ready,
    Degraded,
    Rebuilding,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchBackendKind {
    Meilisearch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchOwnerKind {
    FirstParty,
    Plugin,
    Synthetic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchSectionKind {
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchStatus {
    pub state: SearchState,
    pub backend_kind: SearchBackendKind,
    pub binary_path: Option<String>,
    pub binary_version: Option<String>,
    pub active_generation_id: u64,
    pub schema_version: u32,
    pub last_successful_sync_at_ms: Option<u64>,
    pub last_successful_rebuild_at_ms: Option<u64>,
    pub last_error_code: Option<String>,
    pub last_error_summary: Option<String>,
}

impl Default for SearchStatus {
    fn default() -> Self {
        Self {
            state: SearchState::Disabled,
            backend_kind: SearchBackendKind::Meilisearch,
            binary_path: None,
            binary_version: None,
            active_generation_id: 0,
            schema_version: 0,
            last_successful_sync_at_ms: None,
            last_successful_rebuild_at_ms: None,
            last_error_code: None,
            last_error_summary: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchInput {
    pub query: String,
    pub library_ids: Vec<LibraryId>,
    pub top_hits_limit: Option<u32>,
    pub section_limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
    pub document_id: String,
    pub owner_kind: SearchOwnerKind,
    pub section_kind: SearchSectionKind,
    pub resource_id: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub library_ids: Vec<LibraryId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchSection {
    pub kind: SearchSectionKind,
    pub total_hits: u64,
    pub items: Vec<SearchHit>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResult {
    pub status: SearchState,
    pub degraded_reason: Option<String>,
    pub top_hits: Vec<SearchHit>,
    pub sections: Vec<SearchSection>,
}
