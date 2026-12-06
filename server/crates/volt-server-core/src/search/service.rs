use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use parking_lot::RwLock;
use serde_json::json;
use tokio::sync::Mutex;
use volt_model::common::time::TimestampMs;
use volt_model::search::{SearchInput, SearchResult, SearchState, SearchStatus};

use crate::config::AppConfig;
use crate::event_bus::EventBus;
use crate::jobs::model::{JobExecutionOutcome, JobRegistration};
use crate::jobs::registry::{JobExecutor, RegisteredJob};
use crate::jobs::service::JobRunContext;
use crate::persistence::event_store::EventLogStore;
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::StoreDatastore;
use crate::search::backend::{BackendConnection, MeiliBackend, SearchBackendError};
use crate::search::model::{
    SEARCH_REBUILD_JOB_ID, SearchDocument, SearchGenerationState, SearchSyncState,
    build_search_status, bundled_meili_pin, platform_asset_key,
};
use crate::search::projection::SearchProjection;
use volt_model::jobs::{JobConcurrencyPolicy, JobOwner, JobOwnerKind, JobSchedule};

#[derive(Debug, Clone)]
pub struct SearchService {
    inner: Arc<SearchInner>,
}

#[derive(Debug)]
struct SearchInner {
    projection: SearchProjection,
    event_bus: Arc<EventBus>,
    event_log: EventLogStore,
    enabled: bool,
    configured_binary_path: Option<PathBuf>,
    data_dir: PathBuf,
    preferred_bind_addr: std::net::SocketAddr,
    backend: MeiliBackend,
    status: RwLock<SearchStatus>,
    operation_lock: Mutex<()>,
}

#[derive(Debug, Clone)]
pub struct SearchRebuildExecutor {
    search: SearchService,
}

impl JobExecutor for SearchRebuildExecutor {
    fn execute(&self, _context: &JobRunContext) -> Result<JobExecutionOutcome> {
        let result = tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(self.search.rebuild_now())
        });
        match result {
            Ok(summary) => Ok(JobExecutionOutcome::succeeded(summary)),
            Err(error) => Ok(JobExecutionOutcome::failed(
                "search_rebuild_failed",
                error.to_string(),
                Some(json!({ "message": error.to_string() })),
            )),
        }
    }
}

impl SearchService {
    pub fn new(
        config: &AppConfig,
        event_bus: Arc<EventBus>,
        event_log: EventLogStore,
        datastore: StoreDatastore,
    ) -> Result<Self> {
        let projection = SearchProjection::with_datastore(datastore);
        let generation = projection.generation_state()?;
        let sync = projection.sync_state()?;
        let status = if config.search_enabled {
            build_search_status(SearchState::Starting, None, None, &generation, &sync)
        } else {
            build_search_status(SearchState::Disabled, None, None, &generation, &sync)
        };
        let connection = Arc::new(RwLock::new(BackendConnection::default()));
        Ok(Self {
            inner: Arc::new(SearchInner {
                projection,
                event_bus,
                event_log,
                enabled: config.search_enabled,
                configured_binary_path: config.search_binary_path.clone(),
                data_dir: config.search_data_dir.clone(),
                preferred_bind_addr: config.search_bind_addr,
                backend: MeiliBackend::new(connection)?,
                status: RwLock::new(status),
                operation_lock: Mutex::new(()),
            }),
        })
    }

    pub fn status(&self) -> SearchStatus {
        self.inner.status.read().clone()
    }

    pub fn is_enabled(&self) -> bool {
        self.inner.enabled
    }

    pub fn event_bus(&self) -> Arc<EventBus> {
        Arc::clone(&self.inner.event_bus)
    }

    pub fn preferred_bind_addr(&self) -> std::net::SocketAddr {
        self.inner.preferred_bind_addr
    }

    pub fn data_dir(&self) -> &Path {
        self.inner.data_dir.as_path()
    }

    pub fn expected_meili_version_prefix(&self) -> Result<String> {
        Ok(bundled_meili_pin()?
            .version
            .trim_start_matches('v')
            .to_string())
    }

    pub fn resolve_binary_path(&self) -> Result<Option<PathBuf>> {
        if !self.inner.enabled {
            return Ok(None);
        }

        if let Some(path) = &self.inner.configured_binary_path {
            if path.is_file() {
                return Ok(Some(path.clone()));
            }
        }

        let pin = bundled_meili_pin()?;
        let asset_key = platform_asset_key()?;
        let asset = pin
            .assets
            .get(asset_key)
            .ok_or_else(|| anyhow!("missing meili asset metadata for {asset_key}"))?;

        let mut candidates = Vec::new();
        if let Ok(current_exe) = std::env::current_exe() {
            if let Some(exe_dir) = current_exe.parent() {
                candidates.push(
                    exe_dir
                        .join("tools")
                        .join("meilisearch")
                        .join(&asset.asset_name),
                );
                candidates.push(
                    exe_dir
                        .parent()
                        .unwrap_or(exe_dir)
                        .join("tools")
                        .join("meilisearch")
                        .join(&asset.asset_name),
                );
            }
        }

        let workspace_tools = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../.tools/meilisearch")
            .join(pin.version)
            .join(&asset.asset_name);
        candidates.push(workspace_tools);

        Ok(candidates.into_iter().find(|candidate| candidate.is_file()))
    }

    pub fn clear_backend_connection(&self) {
        self.inner.backend.clear();
    }

    pub fn mark_disabled(&self) {
        self.update_status(SearchState::Disabled, None, None, None, None);
    }

    pub fn mark_starting(&self, binary_path: Option<String>) {
        self.update_status(SearchState::Starting, binary_path, None, None, None);
    }

    pub fn mark_ready(&self, binary_path: String, binary_version: String) {
        self.update_status(
            SearchState::Ready,
            Some(binary_path),
            Some(binary_version),
            None,
            None,
        );
    }

    pub fn mark_degraded(
        &self,
        binary_path: Option<String>,
        binary_version: Option<String>,
        error: &SearchBackendError,
    ) -> Result<()> {
        let last_event_sequence = self.latest_event_sequence().unwrap_or_default();
        self.inner.projection.record_runtime_error(
            last_event_sequence,
            error.code(),
            &error.to_string(),
        )?;
        self.update_status(
            SearchState::Degraded,
            binary_path,
            binary_version,
            Some(error.code().to_string()),
            Some(error.to_string()),
        );
        Ok(())
    }

    pub fn observe_event_sequence(&self, sequence: u64) -> Result<()> {
        self.inner.projection.observe_event_sequence(sequence)?;
        Ok(())
    }

    pub fn synthetic_upsert_document(&self, document: SearchDocument) -> Result<()> {
        self.inner.projection.upsert_document(&document)
    }

    pub fn synthetic_delete_document(&self, document_id: &str) -> Result<()> {
        self.inner.projection.delete_document(document_id)
    }

    pub async fn sync_once(&self) -> Result<()> {
        let _guard = self.inner.operation_lock.lock().await;
        let status = self.status();
        if !matches!(status.state, SearchState::Ready | SearchState::Rebuilding) {
            return Ok(());
        }

        let sync_state = self.inner.projection.sync_state()?;
        let generation = self.inner.projection.generation_state()?;
        let changes = self
            .inner
            .projection
            .list_changes_after(sync_state.last_applied_change_id, 200)?;
        if changes.is_empty() {
            let now_ms = TimestampMs::now().0;
            self.inner.projection.record_sync_success(
                sync_state.last_applied_change_id,
                self.latest_event_sequence()
                    .unwrap_or(sync_state.last_observed_event_sequence),
                now_ms,
            )?;
            self.refresh_status(SearchState::Ready)?;
            return Ok(());
        }

        let mut upserts = Vec::new();
        let mut deletes = Vec::new();
        let mut last_change_id = sync_state.last_applied_change_id;
        for change in &changes {
            last_change_id = change.change_id;
            match change.kind {
                crate::search::model::SearchChangeKind::Upsert => {
                    if let Some(document) =
                        self.inner.projection.get_document(&change.document_id)?
                    {
                        upserts.push(document);
                    }
                }
                crate::search::model::SearchChangeKind::Delete => {
                    deletes.push(change.document_id.clone())
                }
            }
        }

        self.inner
            .backend
            .sync_changes(generation.active_generation_id, &upserts, &deletes)
            .await
            .map_err(|error| anyhow!(error.to_string()))?;
        let now_ms = TimestampMs::now().0;
        self.inner.projection.record_sync_success(
            last_change_id,
            self.latest_event_sequence()
                .unwrap_or(sync_state.last_observed_event_sequence),
            now_ms,
        )?;
        self.refresh_status(SearchState::Ready)?;
        Ok(())
    }

    pub async fn rebuild_now(&self) -> Result<serde_json::Value> {
        let _guard = self.inner.operation_lock.lock().await;
        if !matches!(
            self.status().state,
            SearchState::Ready | SearchState::Degraded
        ) {
            bail!("search backend is not ready for rebuild");
        }

        self.refresh_status(SearchState::Rebuilding)?;
        let sync_state = self.inner.projection.sync_state()?;
        let generation = self.inner.projection.generation_state()?;
        let mut documents = Vec::new();
        let mut offset = 0_u64;
        loop {
            let page = self.inner.projection.list_documents_page(offset, 500)?;
            if page.is_empty() {
                break;
            }
            offset += page.len() as u64;
            documents.extend(page);
        }

        let next_generation_id = generation.active_generation_id.saturating_add(1).max(1);
        self.inner
            .backend
            .rebuild(
                generation.active_generation_id,
                next_generation_id,
                &documents,
            )
            .await
            .map_err(|error| anyhow!(error.to_string()))?;
        let rebuilt_at_ms = TimestampMs::now().0;
        let generation = self.inner.projection.advance_generation(rebuilt_at_ms)?;
        self.inner.projection.record_sync_success(
            sync_state.last_applied_change_id,
            self.latest_event_sequence()
                .unwrap_or(sync_state.last_observed_event_sequence),
            rebuilt_at_ms,
        )?;
        self.refresh_status(SearchState::Ready)?;
        Ok(json!({
            "message": "search index rebuild completed",
            "documentsIndexed": documents.len(),
            "generationId": generation.active_generation_id,
        }))
    }

    pub async fn search(&self, input: SearchInput) -> Result<SearchResult> {
        let status = self.status();
        if !matches!(status.state, SearchState::Ready | SearchState::Rebuilding) {
            return Ok(SearchResult {
                status: status.state,
                degraded_reason: status.last_error_summary.clone(),
                top_hits: Vec::new(),
                sections: Vec::new(),
            });
        }

        let generation = self.inner.projection.generation_state()?;
        self.inner
            .backend
            .search(generation.active_generation_id, input)
            .await
            .map_err(|error| anyhow!(error.to_string()))
    }

    pub fn register_rebuild_job(&self) -> RegisteredJob {
        let mut registration = JobRegistration::new(
            SEARCH_REBUILD_JOB_ID,
            "Search Rebuild",
            JobOwner {
                kind: JobOwnerKind::FirstParty,
                owner_id: "volt-core".to_string(),
                family_key: SEARCH_REBUILD_JOB_ID.to_string(),
            },
            JobSchedule::Manual,
        );
        registration.description = Some(
            "Rebuilds the active Volt Meilisearch index from the durable search projection."
                .to_string(),
        );
        registration.timeout_secs = Some(3600);
        registration.supports_cancellation = false;
        registration.concurrency_policy = JobConcurrencyPolicy::Singleton;

        RegisteredJob {
            registration,
            executor: Arc::new(SearchRebuildExecutor {
                search: self.clone(),
            }),
        }
    }

    pub fn configure_backend_connection(&self, base_url: String, master_key: String) {
        self.inner.backend.configure(base_url, master_key);
    }

    pub async fn validate_backend_version(&self, expected_prefix: &str) -> Result<String> {
        self.inner
            .backend
            .validate_version(expected_prefix)
            .await
            .map_err(|error| anyhow!(error.to_string()))
    }

    pub async fn validate_backend_version_checked(
        &self,
        expected_prefix: &str,
    ) -> std::result::Result<String, SearchBackendError> {
        self.inner.backend.validate_version(expected_prefix).await
    }

    pub fn reset_store(&self) -> Result<()> {
        if self.inner.data_dir.exists() {
            fs::remove_dir_all(&self.inner.data_dir)?;
        }
        self.clear_backend_connection();
        self.mark_starting(None);
        Ok(())
    }

    pub fn latest_event_sequence(&self) -> Result<u64> {
        let event_log = self.inner.event_log.clone();
        wait_for_sql(async move { event_log.latest_sequence().await })
    }

    fn refresh_status(&self, state: SearchState) -> Result<()> {
        let generation = self.inner.projection.generation_state()?;
        let sync = self.inner.projection.sync_state()?;
        let mut status = self.inner.status.write();
        let binary_path = status.binary_path.clone();
        let binary_version = status.binary_version.clone();
        *status = build_search_status(state, binary_path, binary_version, &generation, &sync);
        Ok(())
    }

    fn update_status(
        &self,
        state: SearchState,
        binary_path: Option<String>,
        binary_version: Option<String>,
        error_code: Option<String>,
        error_summary: Option<String>,
    ) {
        let generation = self
            .inner
            .projection
            .generation_state()
            .unwrap_or_else(|_| SearchGenerationState::default());
        let sync = self
            .inner
            .projection
            .sync_state()
            .unwrap_or_else(|_| SearchSyncState::default());
        let mut status =
            build_search_status(state, binary_path, binary_version, &generation, &sync);
        status.last_error_code = error_code.or(status.last_error_code);
        status.last_error_summary = error_summary.or(status.last_error_summary);
        *self.inner.status.write() = status;
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use tempfile::tempdir;

    use super::{SearchService, bundled_meili_pin, platform_asset_key};
    use crate::config::AppConfig;
    use crate::event_bus::EventBus;
    use crate::persistence::assembly::DatastoreAssembly;
    use crate::persistence::event_store::EventLogStore;
    use crate::persistence::migrations::MigrationMode;
    use crate::persistence::sql::runtime::StoreDatastore;

    fn datastore_parts(config: &AppConfig) -> anyhow::Result<(EventLogStore, StoreDatastore)> {
        let datastore = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(DatastoreAssembly::connect(
                config.datastore_config(MigrationMode::Apply)?,
            ))?;
        Ok((
            (*datastore.event_log_store()).clone(),
            datastore.datastore(),
        ))
    }

    fn bundled_workspace_meili_binary_path() -> anyhow::Result<Option<PathBuf>> {
        let pin = bundled_meili_pin()?;
        let asset_key = platform_asset_key()?;
        let Some(asset) = pin.assets.get(asset_key) else {
            return Ok(None);
        };
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../.tools/meilisearch")
            .join(pin.version)
            .join(&asset.asset_name);
        Ok(path.is_file().then_some(path))
    }

    #[test]
    fn resolves_workspace_meili_binary_when_installed() -> anyhow::Result<()> {
        let Some(expected_path) = bundled_workspace_meili_binary_path()? else {
            return Ok(());
        };

        let temp = tempdir()?;
        let mut config = AppConfig::default();
        config.database_path = temp.path().join("volt.sqlite3");
        config.search_data_dir = temp.path().join("search-data");
        config.search_enabled = true;
        config.search_binary_path = None;

        let (event_log, datastore) = datastore_parts(&config)?;
        let service =
            SearchService::new(&config, Arc::new(EventBus::default()), event_log, datastore)?;
        let binary_path = service.resolve_binary_path()?;
        assert!(
            binary_path.as_deref() == Some(expected_path.as_path()),
            "expected resolve_binary_path() to find the installed bundled Meilisearch binary"
        );
        Ok(())
    }
}
