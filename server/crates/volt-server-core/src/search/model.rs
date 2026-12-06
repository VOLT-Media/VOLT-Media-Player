use std::collections::BTreeMap;

use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use volt_model::identity::ids::LibraryId;
use volt_model::search::{
    SearchBackendKind, SearchHit, SearchInput, SearchOwnerKind, SearchResult, SearchSection,
    SearchSectionKind, SearchState, SearchStatus,
};

pub const SEARCH_SCHEMA_VERSION: u32 = 1;
pub const SEARCH_REBUILD_JOB_ID: &str = "search.rebuild_global";
pub const DEFAULT_TOP_HITS_LIMIT: u32 = 8;
pub const DEFAULT_SECTION_LIMIT: u32 = 6;
pub const MAX_QUERY_CHARS: usize = 1000;

pub const SECTION_KINDS: [SearchSectionKind; 8] = [
    SearchSectionKind::Movies,
    SearchSectionKind::Series,
    SearchSectionKind::Seasons,
    SearchSectionKind::Episodes,
    SearchSectionKind::Artists,
    SearchSectionKind::Albums,
    SearchSectionKind::Tracks,
    SearchSectionKind::Collections,
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchDocument {
    pub document_id: String,
    pub owner_kind: SearchOwnerKind,
    pub section_kind: SearchSectionKind,
    pub resource_id: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub library_ids: Vec<LibraryId>,
    pub ranking_priority: i64,
    pub payload_json: Value,
    pub updated_at_ms: u64,
}

impl SearchDocument {
    pub fn to_hit(&self) -> SearchHit {
        SearchHit {
            document_id: self.document_id.clone(),
            owner_kind: self.owner_kind,
            section_kind: self.section_kind,
            resource_id: self.resource_id.clone(),
            title: self.title.clone(),
            subtitle: self.subtitle.clone(),
            library_ids: self.library_ids.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchChangeKind {
    Upsert,
    Delete,
}

impl SearchChangeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Upsert => "upsert",
            Self::Delete => "delete",
        }
    }

    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "upsert" => Ok(Self::Upsert),
            "delete" => Ok(Self::Delete),
            other => Err(anyhow!("unsupported search change kind {other}")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchChange {
    pub change_id: u64,
    pub document_id: String,
    pub kind: SearchChangeKind,
    pub occurred_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchSyncState {
    pub last_applied_change_id: u64,
    pub last_observed_event_sequence: u64,
    pub last_successful_sync_at_ms: Option<u64>,
    pub last_error_code: Option<String>,
    pub last_error_summary: Option<String>,
}

impl Default for SearchSyncState {
    fn default() -> Self {
        Self {
            last_applied_change_id: 0,
            last_observed_event_sequence: 0,
            last_successful_sync_at_ms: None,
            last_error_code: None,
            last_error_summary: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchGenerationState {
    pub active_generation_id: u64,
    pub schema_version: u32,
    pub last_successful_rebuild_at_ms: Option<u64>,
}

impl Default for SearchGenerationState {
    fn default() -> Self {
        Self {
            active_generation_id: 0,
            schema_version: SEARCH_SCHEMA_VERSION,
            last_successful_rebuild_at_ms: None,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct MeiliPin {
    pub version: String,
    pub assets: BTreeMap<String, MeiliPinnedAsset>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MeiliPinnedAsset {
    pub asset_name: String,
    pub sha256: String,
}

pub fn bundled_meili_pin() -> Result<MeiliPin> {
    serde_json::from_str(include_str!("../../../../../tools/meilisearch/pin.json"))
        .map_err(|error| anyhow!("invalid bundled meili pin metadata: {error}"))
}

pub fn platform_asset_key() -> Result<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Ok("linux-x86_64"),
        ("linux", "aarch64") => Ok("linux-aarch64"),
        ("macos", "x86_64") => Ok("macos-x86_64"),
        ("macos", "aarch64") => Ok("macos-aarch64"),
        ("windows", "x86_64") => Ok("windows-x86_64"),
        (os, arch) => Err(anyhow!(
            "unsupported platform for bundled meilisearch: {os}/{arch}"
        )),
    }
}

pub fn default_search_result(status: SearchState, degraded_reason: Option<String>) -> SearchResult {
    SearchResult {
        status,
        degraded_reason,
        top_hits: Vec::new(),
        sections: Vec::new(),
    }
}

pub fn normalize_search_input(input: SearchInput) -> SearchInput {
    let normalized_query = input
        .query
        .trim()
        .chars()
        .take(MAX_QUERY_CHARS)
        .collect::<String>();
    SearchInput {
        query: normalized_query,
        library_ids: input.library_ids,
        top_hits_limit: Some(
            input
                .top_hits_limit
                .unwrap_or(DEFAULT_TOP_HITS_LIMIT)
                .clamp(1, 25),
        ),
        section_limit: Some(
            input
                .section_limit
                .unwrap_or(DEFAULT_SECTION_LIMIT)
                .clamp(1, 25),
        ),
    }
}

pub fn build_search_status(
    state: SearchState,
    binary_path: Option<String>,
    binary_version: Option<String>,
    generation: &SearchGenerationState,
    sync: &SearchSyncState,
) -> SearchStatus {
    SearchStatus {
        state,
        backend_kind: SearchBackendKind::Meilisearch,
        binary_path,
        binary_version,
        active_generation_id: generation.active_generation_id,
        schema_version: generation.schema_version,
        last_successful_sync_at_ms: sync.last_successful_sync_at_ms,
        last_successful_rebuild_at_ms: generation.last_successful_rebuild_at_ms,
        last_error_code: sync.last_error_code.clone(),
        last_error_summary: sync.last_error_summary.clone(),
    }
}

pub fn search_section_kind_str(kind: SearchSectionKind) -> &'static str {
    match kind {
        SearchSectionKind::Movies => "movies",
        SearchSectionKind::Series => "series",
        SearchSectionKind::Seasons => "seasons",
        SearchSectionKind::Episodes => "episodes",
        SearchSectionKind::Artists => "artists",
        SearchSectionKind::Albums => "albums",
        SearchSectionKind::Tracks => "tracks",
        SearchSectionKind::Collections => "collections",
        SearchSectionKind::People => "people",
    }
}

pub fn search_owner_kind_str(kind: SearchOwnerKind) -> &'static str {
    match kind {
        SearchOwnerKind::FirstParty => "first_party",
        SearchOwnerKind::Plugin => "plugin",
        SearchOwnerKind::Synthetic => "synthetic",
    }
}

pub fn parse_search_owner_kind(value: &str) -> Result<SearchOwnerKind> {
    match value {
        "first_party" => Ok(SearchOwnerKind::FirstParty),
        "plugin" => Ok(SearchOwnerKind::Plugin),
        "synthetic" => Ok(SearchOwnerKind::Synthetic),
        other => Err(anyhow!("unsupported search owner kind {other}")),
    }
}

pub fn parse_search_section_kind(value: &str) -> Result<SearchSectionKind> {
    match value {
        "movies" => Ok(SearchSectionKind::Movies),
        "series" => Ok(SearchSectionKind::Series),
        "seasons" => Ok(SearchSectionKind::Seasons),
        "episodes" => Ok(SearchSectionKind::Episodes),
        "artists" => Ok(SearchSectionKind::Artists),
        "albums" => Ok(SearchSectionKind::Albums),
        "tracks" => Ok(SearchSectionKind::Tracks),
        "collections" => Ok(SearchSectionKind::Collections),
        "people" => Ok(SearchSectionKind::People),
        other => Err(anyhow!("unsupported search section kind {other}")),
    }
}

pub fn section_results(
    hits_by_kind: BTreeMap<SearchSectionKind, Vec<SearchHit>>,
    totals_by_kind: BTreeMap<SearchSectionKind, u64>,
) -> Vec<SearchSection> {
    SECTION_KINDS
        .into_iter()
        .filter_map(|kind| {
            let items = hits_by_kind.get(&kind).cloned().unwrap_or_default();
            let total_hits = totals_by_kind.get(&kind).copied().unwrap_or_default();
            if items.is_empty() && total_hits == 0 {
                return None;
            }
            Some(SearchSection {
                kind,
                total_hits,
                items,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        DEFAULT_SECTION_LIMIT, DEFAULT_TOP_HITS_LIMIT, MAX_QUERY_CHARS, normalize_search_input,
    };
    use volt_model::search::SearchInput;

    #[test]
    fn normalize_search_input_trims_and_caps_query_and_limits() {
        let input = SearchInput {
            query: format!("  {}  ", "a".repeat(MAX_QUERY_CHARS + 25)),
            library_ids: Vec::new(),
            top_hits_limit: Some(0),
            section_limit: Some(999),
        };

        let normalized = normalize_search_input(input);
        assert_eq!(normalized.query.len(), MAX_QUERY_CHARS);
        assert_eq!(normalized.top_hits_limit, Some(1));
        assert_eq!(normalized.section_limit, Some(25));

        let defaults = normalize_search_input(SearchInput {
            query: " test ".to_string(),
            library_ids: Vec::new(),
            top_hits_limit: None,
            section_limit: None,
        });
        assert_eq!(defaults.query, "test");
        assert_eq!(defaults.top_hits_limit, Some(DEFAULT_TOP_HITS_LIMIT));
        assert_eq!(defaults.section_limit, Some(DEFAULT_SECTION_LIMIT));
    }
}
