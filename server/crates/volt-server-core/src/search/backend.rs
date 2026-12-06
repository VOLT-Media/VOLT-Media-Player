use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, anyhow};
use parking_lot::RwLock;
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;
use volt_model::search::{SearchHit, SearchInput, SearchResult, SearchSectionKind, SearchState};

use crate::search::model::{
    SEARCH_SCHEMA_VERSION, SECTION_KINDS, SearchDocument, default_search_result,
    normalize_search_input, parse_search_owner_kind, parse_search_section_kind,
    search_owner_kind_str, search_section_kind_str, section_results,
};

const MEILI_WAIT_ATTEMPTS: usize = 120;
const MEILI_BATCH_SIZE: usize = 250;

#[derive(Debug, Clone, Default)]
pub(crate) struct BackendConnection {
    base_url: Option<String>,
    master_key: Option<String>,
}

#[derive(Debug, Clone)]
pub struct MeiliBackend {
    client: reqwest::Client,
    connection: Arc<RwLock<BackendConnection>>,
}

#[derive(Debug, Error)]
pub enum SearchBackendError {
    #[error("backend connection is not configured")]
    Unconfigured,
    #[error("meilisearch is unreachable: {0}")]
    Unreachable(String),
    #[error("meilisearch rejected the configured key")]
    Unauthorized,
    #[error("meilisearch version mismatch: expected {expected}, got {actual}")]
    VersionMismatch { expected: String, actual: String },
    #[error("meilisearch task failed: {0}")]
    TaskFailed(String),
    #[error("meilisearch store is incompatible: {0}")]
    StoreIncompatible(String),
    #[error("meilisearch request failed: {0}")]
    Request(String),
}

impl SearchBackendError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Unconfigured => "unconfigured",
            Self::Unreachable(_) => "unreachable",
            Self::Unauthorized => "unauthorized",
            Self::VersionMismatch { .. } => "version_mismatch",
            Self::TaskFailed(_) => "task_failed",
            Self::StoreIncompatible(_) => "store_incompatible",
            Self::Request(_) => "request_failed",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeiliVersion {
    pub pkg_version: String,
}

impl MeiliBackend {
    pub(crate) fn new(connection: Arc<RwLock<BackendConnection>>) -> Result<Self> {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(2))
            .timeout(Duration::from_secs(10))
            .build()?;
        Ok(Self { client, connection })
    }

    pub fn configure(&self, base_url: String, master_key: String) {
        *self.connection.write() = BackendConnection {
            base_url: Some(base_url),
            master_key: Some(master_key),
        };
    }

    pub fn clear(&self) {
        *self.connection.write() = BackendConnection::default();
    }

    pub async fn health(&self) -> std::result::Result<MeiliVersion, SearchBackendError> {
        let _: Value = self.get_json("/health").await?;
        self.get_json("/version").await
    }

    pub async fn validate_version(
        &self,
        expected_prefix: &str,
    ) -> std::result::Result<String, SearchBackendError> {
        let version = self.health().await?;
        if version.pkg_version.starts_with(expected_prefix) {
            Ok(version.pkg_version)
        } else {
            Err(SearchBackendError::VersionMismatch {
                expected: expected_prefix.to_string(),
                actual: version.pkg_version,
            })
        }
    }

    pub async fn sync_changes(
        &self,
        active_generation_id: u64,
        upserts: &[SearchDocument],
        deletes: &[String],
    ) -> std::result::Result<(), SearchBackendError> {
        if active_generation_id == 0 {
            return Ok(());
        }
        let active_index = active_index_uid(active_generation_id);
        self.ensure_index_exists(&active_index).await?;
        if !deletes.is_empty() {
            self.delete_documents(&active_index, deletes).await?;
        }
        if !upserts.is_empty() {
            self.upsert_documents(&active_index, upserts).await?;
        }
        Ok(())
    }

    pub async fn rebuild(
        &self,
        current_generation_id: u64,
        next_generation_id: u64,
        documents: &[SearchDocument],
    ) -> std::result::Result<(), SearchBackendError> {
        let next_index = active_index_uid(next_generation_id);
        self.delete_index_if_exists(&next_index).await?;
        self.create_index(&next_index).await?;
        self.apply_index_settings(&next_index).await?;
        for chunk in documents.chunks(MEILI_BATCH_SIZE) {
            self.upsert_documents(&next_index, chunk).await?;
        }

        if current_generation_id != 0 {
            let current_index = active_index_uid(current_generation_id);
            self.swap_indexes(&current_index, &next_index).await?;
            self.delete_index_if_exists(&next_index).await?;
        }
        Ok(())
    }

    pub async fn search(
        &self,
        active_generation_id: u64,
        input: SearchInput,
    ) -> std::result::Result<SearchResult, SearchBackendError> {
        if active_generation_id == 0 {
            return Ok(default_search_result(SearchState::Ready, None));
        }

        let input = normalize_search_input(input);
        if input.query.is_empty() {
            return Ok(default_search_result(SearchState::Ready, None));
        }

        let index_uid = active_index_uid(active_generation_id);
        let top_hits_limit = input.top_hits_limit.unwrap_or(8);
        let section_limit = input.section_limit.unwrap_or(6);
        let library_filter = library_filter_expression(&input.library_ids);

        let mut queries = Vec::with_capacity(SECTION_KINDS.len() + 1);
        queries.push(json!({
            "indexUid": index_uid,
            "q": input.query,
            "limit": top_hits_limit,
            "filter": library_filter.clone(),
            "showRankingScore": false
        }));
        for kind in SECTION_KINDS {
            queries.push(json!({
                "indexUid": index_uid,
                "q": input.query,
                "limit": section_limit,
                "filter": section_filter_expression(kind, &input.library_ids),
                "showRankingScore": false
            }));
        }

        let response: MultiSearchResponse = self
            .post_json("/multi-search", &json!({ "queries": queries }))
            .await?;
        let mut top_hits = Vec::new();
        let mut hits_by_kind = BTreeMap::<SearchSectionKind, Vec<SearchHit>>::new();
        let mut totals_by_kind = BTreeMap::<SearchSectionKind, u64>::new();

        for (index, result) in response.results.into_iter().enumerate() {
            let hits = result
                .hits
                .into_iter()
                .map(TypedHit::into_hit)
                .collect::<Result<Vec<_>>>()
                .map_err(|error| SearchBackendError::Request(error.to_string()))?;
            if index == 0 {
                top_hits = hits;
            } else if let Some(kind) = SECTION_KINDS.get(index - 1).copied() {
                totals_by_kind.insert(
                    kind,
                    result.estimated_total_hits.unwrap_or(hits.len() as u64),
                );
                hits_by_kind.insert(kind, hits);
            }
        }

        Ok(SearchResult {
            status: SearchState::Ready,
            degraded_reason: None,
            top_hits,
            sections: section_results(hits_by_kind, totals_by_kind),
        })
    }

    async fn ensure_index_exists(
        &self,
        index_uid: &str,
    ) -> std::result::Result<(), SearchBackendError> {
        if self.index_exists(index_uid).await? {
            return Ok(());
        }
        self.create_index(index_uid).await?;
        self.apply_index_settings(index_uid).await
    }

    async fn index_exists(&self, index_uid: &str) -> std::result::Result<bool, SearchBackendError> {
        let request = self
            .request(reqwest::Method::GET, &format!("/indexes/{index_uid}"))
            .await?;
        let response = request.send().await.map_err(map_reqwest_error)?;
        match response.status() {
            StatusCode::OK => Ok(true),
            StatusCode::NOT_FOUND => Ok(false),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                Err(SearchBackendError::Unauthorized)
            }
            other => Err(SearchBackendError::Request(format!(
                "unexpected status {other} checking index existence"
            ))),
        }
    }

    async fn delete_index_if_exists(
        &self,
        index_uid: &str,
    ) -> std::result::Result<(), SearchBackendError> {
        if !self.index_exists(index_uid).await? {
            return Ok(());
        }
        let task: TaskEnvelope = self.delete_json(&format!("/indexes/{index_uid}")).await?;
        self.wait_for_task(task.task_uid).await
    }

    async fn create_index(&self, index_uid: &str) -> std::result::Result<(), SearchBackendError> {
        let task: TaskEnvelope = self
            .post_json(
                "/indexes",
                &json!({
                    "uid": index_uid,
                    "primaryKey": "id"
                }),
            )
            .await?;
        self.wait_for_task(task.task_uid).await
    }

    async fn apply_index_settings(
        &self,
        index_uid: &str,
    ) -> std::result::Result<(), SearchBackendError> {
        let task: TaskEnvelope = self
            .patch_json(
                &format!("/indexes/{index_uid}/settings"),
                &json!({
                    "searchableAttributes": ["title", "subtitle"],
                    "filterableAttributes": ["library_ids", "section_kind", "owner_kind"],
                    "sortableAttributes": ["ranking_priority"],
                    "rankingRules": [
                        "words",
                        "typo",
                        "proximity",
                        "attribute",
                        "sort",
                        "exactness"
                    ]
                }),
            )
            .await?;
        self.wait_for_task(task.task_uid).await
    }

    async fn upsert_documents(
        &self,
        index_uid: &str,
        documents: &[SearchDocument],
    ) -> std::result::Result<(), SearchBackendError> {
        let payload = documents
            .iter()
            .map(|document| {
                json!({
                    "id": document.document_id,
                    "document_id": document.document_id,
                    "owner_kind": search_owner_kind_str(document.owner_kind),
                    "section_kind": search_section_kind_str(document.section_kind),
                    "resource_id": document.resource_id,
                    "title": document.title,
                    "subtitle": document.subtitle,
                    "library_ids": document.library_ids.iter().map(|id| id.to_string()).collect::<Vec<_>>(),
                    "ranking_priority": document.ranking_priority,
                    "payload": document.payload_json
                })
            })
            .collect::<Vec<_>>();
        let task: TaskEnvelope = self
            .post_json(&format!("/indexes/{index_uid}/documents"), &payload)
            .await?;
        self.wait_for_task(task.task_uid).await
    }

    async fn delete_documents(
        &self,
        index_uid: &str,
        document_ids: &[String],
    ) -> std::result::Result<(), SearchBackendError> {
        let task: TaskEnvelope = self
            .post_json(
                &format!("/indexes/{index_uid}/documents/delete-batch"),
                &document_ids,
            )
            .await?;
        self.wait_for_task(task.task_uid).await
    }

    async fn swap_indexes(
        &self,
        left: &str,
        right: &str,
    ) -> std::result::Result<(), SearchBackendError> {
        let task: TaskEnvelope = self
            .post_json("/swap-indexes", &json!([{ "indexes": [left, right] }]))
            .await?;
        self.wait_for_task(task.task_uid).await
    }

    async fn wait_for_task(&self, task_uid: u64) -> std::result::Result<(), SearchBackendError> {
        for _ in 0..MEILI_WAIT_ATTEMPTS {
            let task: TaskStatus = self.get_json(&format!("/tasks/{task_uid}")).await?;
            match task.status.as_str() {
                "succeeded" => return Ok(()),
                "failed" | "canceled" => {
                    let message = task
                        .error
                        .and_then(|error| error.message)
                        .unwrap_or_else(|| "task failed".to_string());
                    return Err(SearchBackendError::TaskFailed(message));
                }
                _ => tokio::time::sleep(Duration::from_millis(250)).await,
            }
        }

        Err(SearchBackendError::TaskFailed(
            "timed out waiting for meilisearch task".to_string(),
        ))
    }

    async fn get_json<T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
    ) -> std::result::Result<T, SearchBackendError> {
        let request = self.request(reqwest::Method::GET, path).await?;
        let response = request.send().await.map_err(map_reqwest_error)?;
        decode_response(response).await
    }

    async fn post_json<T: for<'de> Deserialize<'de>, B: Serialize + ?Sized>(
        &self,
        path: &str,
        body: &B,
    ) -> std::result::Result<T, SearchBackendError> {
        let request = self.request(reqwest::Method::POST, path).await?;
        let response = request.json(body).send().await.map_err(map_reqwest_error)?;
        decode_response(response).await
    }

    async fn patch_json<T: for<'de> Deserialize<'de>, B: Serialize + ?Sized>(
        &self,
        path: &str,
        body: &B,
    ) -> std::result::Result<T, SearchBackendError> {
        let request = self.request(reqwest::Method::PATCH, path).await?;
        let response = request.json(body).send().await.map_err(map_reqwest_error)?;
        decode_response(response).await
    }

    async fn delete_json<T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
    ) -> std::result::Result<T, SearchBackendError> {
        let request = self.request(reqwest::Method::DELETE, path).await?;
        let response = request.send().await.map_err(map_reqwest_error)?;
        decode_response(response).await
    }

    async fn request(
        &self,
        method: reqwest::Method,
        path: &str,
    ) -> std::result::Result<reqwest::RequestBuilder, SearchBackendError> {
        let connection = self.connection.read().clone();
        let base_url = connection
            .base_url
            .ok_or(SearchBackendError::Unconfigured)?;
        let master_key = connection
            .master_key
            .ok_or(SearchBackendError::Unconfigured)?;
        let url = format!("{}{}", base_url.trim_end_matches('/'), path);
        Ok(self
            .client
            .request(method, url)
            .bearer_auth(master_key)
            .header("content-type", "application/json"))
    }
}

#[derive(Debug, Deserialize)]
struct TaskEnvelope {
    #[serde(rename = "taskUid")]
    task_uid: u64,
}

#[derive(Debug, Deserialize)]
struct TaskStatus {
    status: String,
    error: Option<TaskError>,
}

#[derive(Debug, Deserialize)]
struct TaskError {
    message: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MeiliErrorResponse {
    code: Option<String>,
    message: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MultiSearchResponse {
    results: Vec<MultiSearchResult>,
}

#[derive(Debug, Deserialize)]
struct MultiSearchResult {
    hits: Vec<TypedHit>,
    #[serde(rename = "estimatedTotalHits")]
    estimated_total_hits: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct TypedHit {
    document_id: String,
    owner_kind: String,
    section_kind: String,
    resource_id: String,
    title: String,
    subtitle: Option<String>,
    library_ids: Vec<String>,
}

impl TypedHit {
    fn into_hit(self) -> Result<SearchHit> {
        Ok(SearchHit {
            document_id: self.document_id,
            owner_kind: parse_search_owner_kind(&self.owner_kind)?,
            section_kind: parse_search_section_kind(&self.section_kind)?,
            resource_id: self.resource_id,
            title: self.title,
            subtitle: self.subtitle,
            library_ids: self
                .library_ids
                .into_iter()
                .map(|value| value.parse())
                .collect::<std::result::Result<Vec<_>, _>>()?,
        })
    }
}

fn library_filter_expression(library_ids: &[volt_model::identity::ids::LibraryId]) -> Value {
    if library_ids.is_empty() {
        Value::Null
    } else {
        let ids = library_ids
            .iter()
            .map(|id| format!("\"{id}\""))
            .collect::<Vec<_>>()
            .join(", ");
        Value::String(format!("library_ids IN [{ids}]"))
    }
}

fn section_filter_expression(
    kind: SearchSectionKind,
    library_ids: &[volt_model::identity::ids::LibraryId],
) -> Value {
    let kind_filter = format!("section_kind = \"{}\"", search_section_kind_str(kind));
    match library_filter_expression(library_ids) {
        Value::String(library_filter) => Value::Array(vec![
            Value::String(kind_filter),
            Value::String(library_filter),
        ]),
        _ => Value::String(kind_filter),
    }
}

fn active_index_uid(generation_id: u64) -> String {
    format!("volt_media_v{}_g{}", SEARCH_SCHEMA_VERSION, generation_id)
}

fn map_reqwest_error(error: reqwest::Error) -> SearchBackendError {
    SearchBackendError::Unreachable(error.to_string())
}

async fn decode_response<T: for<'de> Deserialize<'de>>(
    response: reqwest::Response,
) -> std::result::Result<T, SearchBackendError> {
    let status = response.status();
    if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
        return Err(SearchBackendError::Unauthorized);
    }
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        return Err(classify_error_response(status, &body));
    }
    response
        .json::<T>()
        .await
        .map_err(|error| SearchBackendError::Request(anyhow!(error).to_string()))
}

fn classify_error_response(status: StatusCode, body: &str) -> SearchBackendError {
    if let Ok(parsed) = serde_json::from_str::<MeiliErrorResponse>(body) {
        let message = parsed
            .message
            .unwrap_or_else(|| format!("unexpected status {status}"));
        return match parsed.code.as_deref() {
            Some("invalid_store_file") | Some("invalid_state") => {
                SearchBackendError::StoreIncompatible(message)
            }
            Some(code) => SearchBackendError::Request(format!(
                "unexpected status {status} ({code}): {message}"
            )),
            None => SearchBackendError::Request(format!("unexpected status {status}: {message}")),
        };
    }

    SearchBackendError::Request(format!("unexpected status {status}: {body}"))
}

#[cfg(test)]
mod tests {
    use reqwest::StatusCode;

    use super::{MeiliVersion, SearchBackendError, classify_error_response};

    #[test]
    fn classifies_invalid_store_file_as_store_incompatible() {
        let error = classify_error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            r#"{"code":"invalid_store_file","message":"database version mismatch"}"#,
        );
        assert!(matches!(error, SearchBackendError::StoreIncompatible(_)));
    }

    #[test]
    fn classifies_other_structured_errors_as_generic_requests() {
        let error = classify_error_response(
            StatusCode::BAD_REQUEST,
            r#"{"code":"bad_request","message":"invalid payload"}"#,
        );
        assert!(matches!(error, SearchBackendError::Request(_)));
        assert!(error.to_string().contains("bad_request"));
    }

    #[test]
    fn deserializes_meili_version_response() {
        let version: MeiliVersion =
            serde_json::from_str(r#"{"pkgVersion":"1.41.0","commitSha":"abc"}"#)
                .expect("Meilisearch version payload should deserialize");
        assert_eq!(version.pkg_version, "1.41.0");
    }
}
