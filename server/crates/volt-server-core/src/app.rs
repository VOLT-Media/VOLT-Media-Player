use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use serde_json::json;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use volt_model::audit::{AUTHORIZATION_DENIED_TOPIC, AuthorizationDenied};
use volt_model::events::envelope::EventEnvelope;
use volt_model::events::topic::EventTopic;
use volt_model::identity::ids::{EpisodeId, LibraryId, MovieId, SeriesId, SessionId, UserId};
use volt_model::identity::user::UserProfile;
use volt_model::jobs::{
    JOB_REGISTERED_TOPIC, JOB_RUN_CANCELLED_TOPIC, JOB_RUN_COMPLETED_TOPIC, JOB_RUN_FAILED_TOPIC,
    JOB_RUN_PROGRESS_TOPIC, JOB_RUN_QUEUED_TOPIC, JOB_RUN_STARTED_TOPIC, JOB_UPDATED_TOPIC,
    JobDefinition, JobRun, JobSchedule,
};
use volt_model::library::{
    IngestCandidateSummary, LibraryItemKind, LibraryMetadataResolved, LibraryRootScanned,
    LibraryRootSummary, LibrarySeekArtifactsDerived, LibrarySourcesProbed,
    LibrarySubtitleArtifactsDerived,
};
use volt_model::media_runtime::{
    HardwareAccelerationDecodePolicy, HardwareAccelerationPolicyMode,
    HardwareAccelerationStackKind, HardwareAccelerationStatus, MediaRuntimeState,
};
use volt_model::operations::{
    HARDWARE_ACCELERATION_POLICY_CHANGED_TOPIC, HARDWARE_ACCELERATION_REVALIDATED_TOPIC,
    HardwareAccelerationPolicyChanged, HardwareAccelerationRevalidated,
};
use volt_model::personalization::{
    DISPLAY_PREFERENCES_UPDATED_TOPIC, DisplayPreferencesUpdated, USER_ITEM_DATA_UPDATED_TOPIC,
    UserItemDataUpdated,
};
use volt_model::playback::model::PlaybackItemKind;
use volt_model::player::{
    PlayerHome, PlayerLibrary, PlayerLibraryIndexEntry, PlayerLibraryPage, PlayerPlayable, PlayerSavedTitle,
    PlayerSearchResults, PlayerSeasonDetail, PlayerTitleCard, PlayerTitleDetail, PlayerTitleKind,
};
use volt_model::search::{
    SearchHit, SearchInput, SearchOwnerKind, SearchResult, SearchSection, SearchSectionKind,
    SearchState,
};
use volt_plugin_host::PluginHost;

use crate::api_keys::service::ApiKeyService;
use crate::artifacts::jobs::{
    register_derive_pending_seek_artifacts_job, register_derive_pending_subtitles_job,
    register_derive_pending_trickplay_artifacts_job,
};
use crate::artifacts::model::{
    SeekArtifactCounts, SeekArtifactDeriveReport, SubtitleArtifactDeriveReport,
};
use crate::artifacts::service::ArtifactService;
use crate::audit::model::{
    ActionCommit, ActionContext, AuditActorRef, AuditCategory, AuditInsertRow, AuditLogFilter,
    AuditLogPage, AuditOutcome, AuditResourceRef, AuditTargetRef,
};
use crate::audit::service::AuditService;
use crate::authz::model::ActorContext;
use crate::authz::service::AuthorizationService;
use crate::collections::service::CollectionService;
use crate::config::AppConfig;
use crate::configuration::service::ConfigurationService;
use crate::devices::service::DeviceService;
use crate::event_bus::EventBus;
use crate::identity::model::{
    CreateUserCommand, GrantGlobalEntitlementCommand, GrantScopedEntitlementCommand,
};
use crate::identity::service::IdentityService;
use crate::jobs::model::{
    DeferJobInput, JobConnection, JobEventFilter, JobRunConnection, JobRunFilter, JobsPage,
    RunJobNowResult,
};
use crate::jobs::runtime::JobsRuntime;
use crate::jobs::service::JobsService;
use crate::library::commands::{
    AddLibraryRoot, AddLibraryRootPath, AddLibraryRootPathOutcome, RemoveLibraryRoot,
    RemoveLibraryRootPath, RemoveLibraryRootPathOutcome, RenameLibraryRoot,
    RenameLibraryRootOutcome, UpdateLibraryRootCollectionType,
    UpdateLibraryRootCollectionTypeOutcome, UpdateLibraryRootEnabled,
    UpdateLibraryRootEnabledOutcome, UpdateLibraryRootPath, UpdateLibraryRootPathOutcome,
};
use crate::library::events::{LIBRARY_ROOT_SCANNED_TOPIC, LIBRARY_SOURCES_PROBED_TOPIC};
use crate::library::jobs::{register_probe_pending_job, register_scan_root_job};
use crate::library::model::{
    EpisodeDetail, IngestCandidateConnection, IngestCandidateFilter, IngestCandidatesPage,
    IngestCounts, LibraryBrowsePage, LibraryRootPipelineSummary, LibraryScanReport,
    MAX_LIBRARY_BROWSE_PAGE_LIMIT, MediaProbeReport, MetadataCounts, MovieConnection, MovieDetail,
    ProbeCounts, SeriesConnection, SeriesDetail,
};
use crate::library::persistence::StoreLibraryRepository;
use crate::library::repository::LibraryRepository;
use crate::library::service::{DefaultLibraryService, LibraryService};
use crate::media_runtime::hardware::HardwareAccelerationService;
use crate::media_runtime::service::MediaRuntimeService;
use crate::metadata::service::MetadataService;
use crate::metadata::{
    events::LIBRARY_METADATA_RESOLVED_TOPIC, jobs::register_resolve_pending_metadata_job,
    model::MetadataResolutionReport, smg::SmgMetadataProvider,
};
use crate::notifications::service::NotificationService;
use crate::operations::model::{
    HttpRequestMetric, OperationsDashboard, OperationsHistoryInput, RequestHistory,
    ResourceHistory, StreamingSnapshot,
};
use crate::operations::registry::RouteGroup;
use crate::operations::runtime::OperationsRuntime;
use crate::operations::service::OperationsService;
use crate::persistence::assembly::DatastoreAssembly;
use crate::persistence::migrations::MigrationMode;
use crate::persistence::sql::blocking::wait_for_sql;
use crate::personalization::model::{
    DisplayPreferences, PersonalizedItemKind, PersonalizedItemRef, UserItemData,
};
use crate::personalization::service::PersonalizationService;
use crate::playback::runtime::PlaybackRuntime;
use crate::playback::service::PlaybackService;
use crate::playback::store::PlaybackStore;
use crate::player::service::{PlayerService, VisiblePlayerRoots};
use crate::playlists::service::PlaylistService;
use crate::plugins::model::PluginRepository;
use crate::plugins::service::PluginService;
use crate::retention::events::publish_event_log_pruned;
use crate::retention::model::{EventLogStats, EventPruneReport};
use crate::retention::service::EventRetentionService;
use crate::search::runtime::SearchRuntime;
use crate::search::service::SearchService;
use crate::transcode::service::TranscodeService;

mod account_links;
mod account_security;
mod administration;
mod setup_guide;
pub use administration::{ServerLink, StoppedPlayback};
pub use setup_guide::{SetupGuide, SetupStep};
mod api_keys;
mod artifacts;
mod backups;
pub mod books;
mod clients;
mod collections;
mod configuration;
pub mod downloads;
mod identity;
mod profiles;
mod external_videos;
pub use external_videos::ExternalVideo;
mod library;
mod notifications;
mod playback;
mod playlists;
pub(crate) mod media_grants;
pub mod music;
mod recommendations;
mod remote_access;
mod integrations;
pub mod single_sign_on;
mod plugins;
mod updates;

pub use configuration::{BrandingSplashscreenAsset, BrandingSplashscreenError};
pub use playback::UploadSubtitleInput;

pub const DEFAULT_EVENT_HISTORY_LIMIT: u32 = 100;
pub const MAX_EVENT_HISTORY_LIMIT: u32 = 500;

const JOB_EVENT_TOPICS: [&str; 8] = [
    JOB_REGISTERED_TOPIC,
    JOB_UPDATED_TOPIC,
    JOB_RUN_QUEUED_TOPIC,
    JOB_RUN_STARTED_TOPIC,
    JOB_RUN_PROGRESS_TOPIC,
    JOB_RUN_COMPLETED_TOPIC,
    JOB_RUN_FAILED_TOPIC,
    JOB_RUN_CANCELLED_TOPIC,
];

const OPERATIONS_EVENT_TOPICS: [&str; 2] = [
    HARDWARE_ACCELERATION_POLICY_CHANGED_TOPIC,
    HARDWARE_ACCELERATION_REVALIDATED_TOPIC,
];

const DISPLAY_PREFERENCES_EVENT_TOPICS: [&str; 1] = [DISPLAY_PREFERENCES_UPDATED_TOPIC];
const USER_ITEM_DATA_EVENT_TOPICS: [&str; 1] = [USER_ITEM_DATA_UPDATED_TOPIC];

fn display_preferences_event_belongs_to_user(event: &EventEnvelope, user_id: UserId) -> bool {
    match serde_json::from_value::<DisplayPreferencesUpdated>(event.payload.clone()) {
        Ok(payload) => payload.user_id == user_id,
        Err(_) => false,
    }
}

fn ensure_personal_rating(rating: Option<f64>) -> Result<()> {
    if rating.is_some_and(|value| !(0.0..=10.0).contains(&value)) {
        bail!("a personal rating must be between 0 and 10");
    }
    Ok(())
}

fn user_item_data_event_belongs_to_user(event: &EventEnvelope, user_id: UserId) -> bool {
    match serde_json::from_value::<UserItemDataUpdated>(event.payload.clone()) {
        Ok(payload) => payload.user_id == user_id,
        Err(_) => false,
    }
}

#[derive(Debug)]
pub struct App {
    abuse_limits: crate::rate_limit::AbuseLimits,
    config: AppConfig,
    datastore: DatastoreAssembly,
    event_bus: Arc<EventBus>,
    audit: AuditService,
    retention: EventRetentionService,
    authz: AuthorizationService,
    identity: IdentityService,
    devices: DeviceService,
    clients: crate::clients::service::ClientAuthorizationService,
    library: DefaultLibraryService<StoreLibraryRepository>,
    player: PlayerService<StoreLibraryRepository>,
    #[allow(dead_code)]
    metadata: MetadataService<StoreLibraryRepository>,
    #[allow(dead_code)]
    personalization: PersonalizationService,
    recommendations: crate::recommendations::service::RecommendationService,
    notifications: NotificationService,
    playback: PlaybackService<StoreLibraryRepository>,
    #[allow(dead_code)]
    transcode: TranscodeService,
    #[allow(dead_code)]
    artifacts: ArtifactService,
    media_runtime: MediaRuntimeService,
    operations: OperationsService,
    jobs: JobsService,
    search: SearchService,
    plugins: PluginService,
    plugin_runtime: crate::plugins::installed::PluginRuntime,
    configuration: ConfigurationService,
    remote_access: crate::remote_access::RemoteAccessService,
    api_keys: ApiKeyService,
    collections: CollectionService,
    playlists: PlaylistService,
    metadata_status_store: crate::metadata::smg::SmgEnrollmentStore,
    backups: crate::backups::BackupService,
    restart: watch::Sender<bool>,
    tmdb: Arc<crate::metadata::tmdb::TmdbMetadataProvider>,
    people: crate::metadata::people::PeopleService,
    artwork: crate::metadata::artwork_cache::ArtworkCache,
    updates: crate::updates::UpdateService,
    downloads: crate::downloads::OfflineDownloadService,
    book_progress: crate::books::store::BookProgressStore,
    integrations: crate::integrations::IntegrationRuntime,
    single_sign_on: crate::single_sign_on::SingleSignOnService,
    server_events: crate::server_events::ServerEventsService,
}

fn log_metadata_provider_status(
    config: &AppConfig,
    store: &crate::metadata::smg::SmgEnrollmentStore,
) {
    match crate::metadata::smg::smg_provider_status(config, store) {
        Ok(status) if status.state.is_healthy() => tracing::info!(
            provider = %status.provider,
            state = status.state.as_str(),
            "{}",
            status.message
        ),
        Ok(status) => {
            tracing::warn!(
                provider = %status.provider,
                state = status.state.as_str(),
                base_url_configured = status.base_url_configured,
                registration_secret_embedded = status.registration_secret_embedded,
                "{}",
                status.message
            )
        }
        Err(error) => tracing::warn!(%error, "could not determine SMG metadata provider status"),
    }
}

#[derive(Debug)]
pub struct ServerBackgroundTasks {
    handles: Vec<JoinHandle<()>>,
}

impl ServerBackgroundTasks {
    pub async fn wait(self) {
        for handle in self.handles {
            let _ = handle.await;
        }
    }
}

fn app_bootstrap_runtime() -> Result<&'static tokio::runtime::Runtime> {
    static APP_BOOTSTRAP_RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();

    if let Some(runtime) = APP_BOOTSTRAP_RUNTIME.get() {
        return Ok(runtime);
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .thread_name("volt-app-bootstrap")
        .enable_all()
        .build()?;

    Ok(APP_BOOTSTRAP_RUNTIME.get_or_init(|| runtime))
}

impl App {
    pub fn new(config: AppConfig) -> Result<Self> {
        if tokio::runtime::Handle::try_current().is_ok() {
            let thread =
                std::thread::Builder::new().name("volt-app-bootstrap-block-on".to_string());
            return thread
                .spawn(move || app_bootstrap_runtime()?.block_on(Self::connect(config)))?
                .join()
                .map_err(|_| anyhow!("app bootstrap thread panicked"))?;
        }

        app_bootstrap_runtime()?.block_on(Self::connect(config))
    }

    pub async fn connect(config: AppConfig) -> Result<Self> {
        let datastore_config = config.datastore_config(MigrationMode::Apply)?;
        let datastore = DatastoreAssembly::connect(datastore_config).await?;
        let datastore_info = datastore.datastore_info_store().load().await?;
        tracing::info!(
            engine = datastore_info.engine.as_str(),
            migration_key = ?datastore_info.current_migration_key,
            database_url = datastore.config().safe_database_url(),
            "database initialized"
        );
        datastore
            .server_secret_store()
            .ensure_bootstrap_secrets()
            .await?;

        let next_event_sequence = datastore.event_log_store().next_sequence().await?;

        let mut plugin_host = PluginHost::default();
        plugin_host.register_manifest(volt_plugin_api::manifest::PluginManifest {
            id: "metadata-demo".to_string(),
            name: "Metadata Demo".to_string(),
            version: "0.1.0".to_string(),
            capabilities: vec![volt_model::plugins::capability::PluginCapability::MetadataProvider],
        });
        let event_bus = Arc::new(EventBus::new(next_event_sequence));
        let audit = AuditService::new(datastore.audit_store());
        let retention = EventRetentionService::new(datastore.retention_store());
        let operations = OperationsService::new(
            config.clone(),
            datastore.datastore_info_store(),
            datastore.config().safe_database_url().to_string(),
            datastore.datastore(),
        )?;
        let jobs = JobsService::new(
            datastore.jobs_store(),
            audit.clone(),
            Arc::clone(&event_bus),
            retention.clone(),
            config.jobs_max_concurrent_runs,
        )?;
        let search = SearchService::new(
            &config,
            Arc::clone(&event_bus),
            (*datastore.event_log_store()).clone(),
            datastore.datastore(),
        )?;
        jobs.register_job(search.register_rebuild_job(), None)?;

        let library_repository = StoreLibraryRepository::new(datastore.datastore());
        let provider_config = config.clone();
        let enrollment_store = datastore.smg_enrollment_store();
        let metadata_status_store = enrollment_store.clone();
        log_metadata_provider_status(&config, &metadata_status_store);
        // The metadata provider owns blocking HTTP clients; construct them outside
        // Tokio's async context (also required by reqwest's debug runtime checks).
        let title_store = crate::metadata::title_store::TitleStore::new(datastore.datastore());
        let credential_store = title_store.clone();
        let (smg, tmdb, artwork) = tokio::task::spawn_blocking(move || {
            let artwork = crate::metadata::artwork_cache::ArtworkCache::new(&provider_config)?;
            let tmdb = crate::metadata::tmdb::TmdbMetadataProvider::new(
                &provider_config,
                crate::metadata::tmdb::TmdbCredentials::load(credential_store)?,
                artwork.clone(),
            )?;
            let smg = SmgMetadataProvider::from_config(&provider_config, enrollment_store)?;
            anyhow::Ok((smg, Arc::new(tmdb), artwork))
        })
        .await??;
        let mut providers = Vec::<Arc<dyn crate::metadata::service::MetadataEnrichmentProvider>>::new();
        if let Some(smg) = smg {
            providers.push(Arc::new(smg));
        }
        providers.push(tmdb.clone());
        let people = crate::metadata::people::PeopleService::new(
            &config,
            title_store,
            tmdb.clone(),
            artwork.clone(),
        );
        let hardware_acceleration = HardwareAccelerationService::from_config_with_store(
            &config,
            datastore.hardware_acceleration_store(),
        )?;
        let media_runtime = MediaRuntimeService::builder(&config)
            .with_hardware_acceleration(hardware_acceleration)
            .build();
        let transcode = TranscodeService::with_media_runtime(&media_runtime);
        let artifacts = ArtifactService::with_media_runtime(
            &config,
            &media_runtime,
            datastore.artifact_store(),
        )?
        .with_operations(operations.clone());
        let library =
            LibraryService::with_media_runtime(library_repository.clone(), &media_runtime);
        let playback = PlaybackService::new(
            library_repository.clone(),
            PlaybackStore::new(datastore.datastore()),
            transcode.clone(),
            artifacts.clone(),
            &config,
        )?
        .with_operations(operations.clone());
        let identity = IdentityService::new(datastore.datastore());
        let devices = DeviceService::new(datastore.datastore());
        let clients = crate::clients::service::ClientAuthorizationService::new(datastore.datastore());
        let personalization =
            PersonalizationService::new((*datastore.personalization_store()).clone());
        let player = PlayerService::new(library.clone(), playback.clone(), personalization.clone());
        let plugin_datastore = datastore.datastore();
        let configuration = ConfigurationService::new(datastore.datastore());
        let backups = crate::backups::BackupService::new(
            crate::backups::sqlite_database_path(&config)?,
            configuration.clone(),
        );
        if backups.unsupported_reason().is_none() {
            // A damaged setting must not keep the server from starting.
            let schedule = backups
                .settings()
                .inspect_err(|error| tracing::warn!(%error, "using the default backup schedule"))
                .unwrap_or_default()
                .schedule();
            jobs.register_job(
                crate::backups::jobs::register_backup_job(backups.clone(), schedule),
                None,
            )?;
        }
        let updates = crate::updates::UpdateService::new(configuration.clone());
        let downloads = crate::downloads::OfflineDownloadService::new(
            datastore.datastore(),
            // Beside the folder for live conversions, which is emptied on every start.
            config.playback_hls_root_dir.with_file_name("offline-downloads"),
            playback.clone(),
            transcode.clone(),
        );
        let book_progress = crate::books::store::BookProgressStore::new(datastore.datastore());
        let api_keys = ApiKeyService::new(datastore.datastore());
        let collections = CollectionService::new(datastore.datastore());
        let playlists = PlaylistService::new(datastore.datastore());
        let recommendations = crate::recommendations::service::RecommendationService::new(crate::recommendations::store::RecommendationStore::new(datastore.datastore()), config.clone(), event_bus.clone());
        let server_events = crate::server_events::ServerEventsService::new(datastore.datastore(), event_bus.clone());
        let integrations = crate::integrations::IntegrationRuntime::new(
            datastore.datastore(),
            event_bus.clone(),
            crate::integrations::webhooks::WebhookService::new(
                datastore.datastore(),
                configuration.clone(),
                config.listen_addr.port(),
            ),
            crate::integrations::trakt::TraktService::new(
                &config,
                datastore.datastore(),
                configuration.clone(),
                (*datastore.personalization_store()).clone(),
                event_bus.clone(),
            )?,
        );
        let single_sign_on = crate::single_sign_on::SingleSignOnService::new(
            datastore.datastore(),
            config.listen_addr.port(),
        );
        let notifications = NotificationService::new(datastore.datastore(), identity.clone(), Arc::new(library_repository.clone()), config.clone())?;
        let metadata = MetadataService::with_providers(library_repository.clone(), providers)
            .with_local_video(&config)
            .with_artwork(artwork.clone());
        let plugin_runtime = crate::plugins::installed::PluginRuntime::new(
            datastore.datastore(),
            identity.clone(),
            notifications.clone(),
            metadata.clone(),
            config.listen_addr.port(),
        )?;
        let app = Self {
            abuse_limits: Default::default(),
            recommendations,
            audit,
            retention,
            authz: AuthorizationService::new()?,
            library,
            player,
            config: config.clone(),
            datastore,
            event_bus,
            identity,
            devices,
            clients,
            metadata,
            personalization,
            notifications,
            playback,
            transcode,
            artifacts,
            media_runtime,
            operations,
            jobs,
            search,
            plugins: PluginService::new(plugin_host, plugin_datastore),
            plugin_runtime,
            configuration,
            remote_access: crate::remote_access::RemoteAccessService::new(&config),
            api_keys,
            collections,
            playlists,
            metadata_status_store,
            backups,
            restart: watch::Sender::new(false),
            tmdb,
            people,
            artwork,
            updates,
            downloads,
            book_progress,
            integrations,
            single_sign_on,
            server_events,
        };
        app.register_library_jobs()?;
        Ok(app)
    }

    pub fn config(&self) -> &AppConfig {
        &self.config
    }

    pub fn installation_id(&self) -> Result<String> {
        let store = self.datastore.server_secret_store();
        wait_for_sql(async move { store.ensure_installation_id().await })
    }

    pub fn datastore(&self) -> &DatastoreAssembly {
        &self.datastore
    }

    pub fn event_bus(&self) -> Arc<EventBus> {
        Arc::clone(&self.event_bus)
    }

    /// Asks the running server to stop and start again in the same process.
    pub fn request_restart(&self) {
        self.restart.send_replace(true);
    }

    pub async fn restart_requested(&self) {
        let _ = self
            .restart
            .subscribe()
            .wait_for(|requested| *requested)
            .await;
    }

    /// Closes every database connection, so that the file can be replaced.
    pub async fn close_datastore(&self) {
        if let Some(services) = self.datastore.sqlite_services() {
            services.pool().close().await;
        }
    }

    pub fn start_server_background_tasks(&self) {
        let (_shutdown_tx, shutdown_rx) = watch::channel(false);
        let _ = self.spawn_server_background_tasks(shutdown_rx);
    }

    pub fn spawn_server_background_tasks(
        &self,
        shutdown: watch::Receiver<bool>,
    ) -> ServerBackgroundTasks {
        let mut handles = Vec::new();
        handles.push(self.updates.spawn(shutdown.clone()));
        handles.push(self.downloads.spawn(shutdown.clone()));
        handles.extend(self.integrations.spawn(shutdown.clone()));
        handles.extend(self.spawn_server_events(shutdown.clone()));
        handles.extend(self.notifications.spawn(shutdown.clone()));
        handles.push(self.plugin_runtime.spawn(shutdown.clone()));
        handles.push(crate::live_tv::dvr::spawn(self.configuration.clone(), self.identity.clone(), self.server_events.clone(), self.config.database_path.clone(), shutdown.clone()));
        handles.push(crate::live_tv::spawn(self.configuration.clone(), self.config.database_path.clone(), shutdown.clone()));
        handles.push(crate::library::monitor::spawn(self.library.clone(), self.jobs.clone(), shutdown.clone()));
        handles.push(self.remote_access.spawn_maintenance(shutdown.clone()));
        handles.push(crate::trailers::spawn(self.config.clone(), self.library.repository().clone(), shutdown.clone()));
        handles.extend(JobsRuntime::spawn(self.jobs.clone(), shutdown.clone()).into_handles());
        self.probe_waiting_sources();
        handles.extend(SearchRuntime::spawn(self.search.clone(), shutdown.clone()).into_handles());
        handles.extend(
            OperationsRuntime::spawn(self.operations.clone(), shutdown.clone()).into_handles(),
        );
        handles.extend(self.media_runtime.spawn_background_tasks(shutdown.clone()));
        handles.extend(PlaybackRuntime::spawn(self.playback.clone(), shutdown).into_handles());
        ServerBackgroundTasks { handles }
    }

    /// Starts reading files that a scan found and nothing has read yet, for instance
    /// because the server stopped halfway or FFmpeg was missing.
    fn probe_waiting_sources(&self) {
        let started = self.library.has_pending_probe_sources().and_then(|waiting| {
            if waiting {
                self.jobs.run_job_now(
                    &ActionContext::system(),
                    &ActorContext::system(),
                    crate::library::jobs::PROBE_PENDING_SOURCES_JOB_ID,
                )?;
            }
            Ok(())
        });
        if let Err(error) = started {
            tracing::warn!(%error, "files waiting to be read could not be started");
        }
    }

    pub fn graphql_action_context(&self, request_is_remote: bool) -> ActionContext {
        ActionContext::graphql(request_is_remote)
    }

    pub fn http_action_context(&self, request_is_remote: bool) -> ActionContext {
        ActionContext::http(request_is_remote)
    }

    pub fn cli_action_context(&self) -> ActionContext {
        ActionContext::cli()
    }

    pub fn system_action_context(&self) -> ActionContext {
        ActionContext::system()
    }

    fn publish_action_commit<T>(&self, commit: &ActionCommit<T>) -> Result<()> {
        self.event_bus
            .publish_committed(commit.primary_event.clone())?;
        for event in &commit.secondary_events {
            self.event_bus.publish_committed(event.clone())?;
        }
        Ok(())
    }

    fn authorization_denied(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        attempted_action: &str,
    ) -> Result<EventEnvelope> {
        self.audit.record_event(
            action_context,
            AUTHORIZATION_DENIED_TOPIC,
            &AuthorizationDenied {
                reason_code: "forbidden".to_string(),
                attempted_action: attempted_action.to_string(),
            },
            AuditInsertRow {
                category: AuditCategory::Authorization,
                action: "authorization_denied".to_string(),
                outcome: AuditOutcome::Denied,
                origin: action_context.origin,
                actor: AuditActorRef::from_actor(actor),
                resource: None,
                target: None,
                summary_json: json!({
                    "reason_code": "forbidden",
                    "attempted_action": attempted_action,
                }),
            },
        )
    }

    fn ensure_authorized(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        attempted_action: &str,
        result: std::result::Result<(), crate::authz::model::AuthorizationError>,
    ) -> Result<()> {
        match result {
            Ok(()) => Ok(()),
            Err(error) => {
                let denial = self.authorization_denied(action_context, actor, attempted_action)?;
                self.event_bus.publish_committed(denial)?;
                Err(anyhow!(error.to_string()))
            }
        }
    }

    pub fn library_roots(&self, actor: &ActorContext) -> Result<Vec<LibraryRootSummary>> {
        let mut visible = Vec::new();
        for root in self.library.roots()? {
            if self.authz.can_browse_library(actor, root.id).is_ok() {
                visible.push(root);
            }
        }
        Ok(visible)
    }

    pub fn library_root_paths(
        &self,
        actor: &ActorContext,
        root_id: LibraryId,
    ) -> Result<Vec<String>> {
        self.authz
            .can_browse_library(actor, root_id)
            .map_err(|error| anyhow!(error.to_string()))?;
        self.library.root_paths(root_id)
    }

    fn browseable_library_ids(&self, actor: &ActorContext) -> Result<Vec<LibraryId>> {
        let mut visible = Vec::new();
        for root_id in self.library.root_ids()? {
            if self.authz.can_browse_library(actor, root_id).is_ok() {
                visible.push(root_id);
            }
        }
        Ok(visible)
    }

    pub fn movies(&self, actor: &ActorContext, page: LibraryBrowsePage) -> Result<MovieConnection> {
        let root_ids = self.browseable_library_ids(actor)?;
        self.library_for_actor(actor)?.movies(&root_ids, page)
    }

    pub fn movie(&self, actor: &ActorContext, movie_id: MovieId) -> Result<Option<MovieDetail>> {
        let Some(movie) = self.library_for_actor(actor)?.movie(movie_id)? else {
            return Ok(None);
        };
        self.authz
            .can_browse_library(actor, movie.library_root_id)
            .map_err(|error| anyhow!(error.to_string()))?;
        Ok(Some(movie))
    }

    pub fn series_list(
        &self,
        actor: &ActorContext,
        page: LibraryBrowsePage,
    ) -> Result<SeriesConnection> {
        let root_ids = self.browseable_library_ids(actor)?;
        self.library_for_actor(actor)?.series(&root_ids, page)
    }

    /// The series a season belongs to, looked up directly by the season's id. The
    /// caller still has to authorize the series.
    pub fn season_series_id(
        &self,
        season_id: volt_model::identity::ids::SeasonId,
    ) -> Result<Option<volt_model::identity::ids::SeriesId>> {
        Ok(self
            .library
            .repository()
            .get_season(season_id)?
            .map(|season| season.series_id))
    }

    pub fn series_detail(
        &self,
        actor: &ActorContext,
        series_id: SeriesId,
    ) -> Result<Option<SeriesDetail>> {
        let Some(series) = self.library_for_actor(actor)?.series_detail(series_id)? else {
            return Ok(None);
        };
        self.authz
            .can_browse_library(actor, series.library_root_id)
            .map_err(|error| anyhow!(error.to_string()))?;
        Ok(Some(series))
    }

    pub fn episode(
        &self,
        actor: &ActorContext,
        episode_id: EpisodeId,
    ) -> Result<Option<EpisodeDetail>> {
        let Some(episode) = self.library.repository().get_episode(episode_id)? else {
            return Ok(None);
        };
        let Some(series) = self.library.repository().get_series(episode.series_id)? else {
            return Ok(None);
        };
        self.authz
            .can_browse_library(actor, series.library_root_id)
            .map_err(|error| anyhow!(error.to_string()))?;
        Ok(self
            .library
            .series_detail(episode.series_id)?
            .and_then(|series| {
                series
                    .seasons
                    .into_iter()
                    .flat_map(|season| season.episodes)
                    .find(|episode| episode.id == episode_id)
            }))
    }

    pub fn display_preferences(
        &self,
        actor: &ActorContext,
        user_id: UserId,
        display_preferences_id: &str,
        client: &str,
    ) -> Result<DisplayPreferences> {
        self.ensure_display_preferences_user_access(actor, user_id)?;
        self.personalization
            .display_preferences(user_id, display_preferences_id, client)
    }

    pub fn display_preferences_event_history(
        &self,
        actor: &ActorContext,
        user_id: UserId,
        after_sequence: u64,
        limit: u32,
    ) -> Result<Vec<EventEnvelope>> {
        self.ensure_display_preferences_user_access(actor, user_id)?;
        if limit == 0 {
            bail!("event history limit must be positive");
        }
        if limit > MAX_EVENT_HISTORY_LIMIT {
            bail!("event history limit must be at most {MAX_EVENT_HISTORY_LIMIT}");
        }
        let events = self.datastore.event_log_store().list_events_after_topics(
            after_sequence,
            &DISPLAY_PREFERENCES_EVENT_TOPICS,
            limit,
        )?;
        Ok(events
            .into_iter()
            .filter(|event| display_preferences_event_belongs_to_user(event, user_id))
            .collect())
    }

    pub fn save_display_preferences(
        &self,
        actor: &ActorContext,
        user_id: UserId,
        preferences: DisplayPreferences,
    ) -> Result<DisplayPreferences> {
        let action_context = self.system_action_context();
        self.save_display_preferences_with_action(&action_context, actor, user_id, preferences)
    }

    pub fn save_display_preferences_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        user_id: UserId,
        preferences: DisplayPreferences,
    ) -> Result<DisplayPreferences> {
        self.ensure_display_preferences_write_access(actor, user_id)?;
        let commit = self.personalization.save_display_preferences_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            user_id,
            preferences,
        )?;
        self.publish_action_commit(&commit)?;
        Ok(commit.value)
    }

    pub fn user_item_data(&self, actor: &ActorContext, item_ref: &str) -> Result<UserItemData> {
        let Some(user_id) = actor.user_id() else {
            bail!("authenticated user required for user item data");
        };
        let item = self.authorized_personalized_item(actor, item_ref)?;
        self.personalization.user_item_data(user_id, &item)
    }

    pub fn user_item_data_event_history(
        &self,
        actor: &ActorContext,
        after_sequence: u64,
        limit: u32,
    ) -> Result<Vec<EventEnvelope>> {
        let Some(user_id) = actor.user_id() else {
            bail!("authenticated user required for user item data events");
        };
        if limit == 0 {
            bail!("event history limit must be positive");
        }
        if limit > MAX_EVENT_HISTORY_LIMIT {
            bail!("event history limit must be at most {MAX_EVENT_HISTORY_LIMIT}");
        }
        let events = self.datastore.event_log_store().list_events_after_topics(
            after_sequence,
            &USER_ITEM_DATA_EVENT_TOPICS,
            limit,
        )?;
        Ok(events
            .into_iter()
            .filter(|event| user_item_data_event_belongs_to_user(event, user_id))
            .collect())
    }

    pub fn user_item_data_for_playable(
        &self,
        actor: &ActorContext,
        playable_ref: &str,
    ) -> Result<Option<UserItemData>> {
        let Some(user_id) = actor.user_id() else {
            bail!("authenticated user required for user item data");
        };
        let Some(item) = self.personalized_item_for_playable(actor, playable_ref)? else {
            return Ok(None);
        };
        self.personalization
            .user_item_data(user_id, &item)
            .map(Some)
    }

    pub fn user_item_ref_for_playable(
        &self,
        actor: &ActorContext,
        playable_ref: &str,
    ) -> Result<Option<String>> {
        let Some(item) = self.personalized_item_for_playable(actor, playable_ref)? else {
            return Ok(None);
        };
        Ok(Some(item.item_ref()))
    }

    pub fn set_user_item_favorite(
        &self,
        actor: &ActorContext,
        item_ref: &str,
        is_favorite: bool,
    ) -> Result<UserItemData> {
        let action_context = self.system_action_context();
        self.set_user_item_favorite_with_action(&action_context, actor, item_ref, is_favorite)
    }

    pub fn set_user_item_favorite_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        item_ref: &str,
        is_favorite: bool,
    ) -> Result<UserItemData> {
        let Some(user_id) = actor.user_id() else {
            bail!("authenticated user required for user item data");
        };
        let item = self.authorized_personalized_item(actor, item_ref)?;
        let commit = self.personalization.set_favorite_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            user_id,
            &item,
            is_favorite,
        )?;
        self.publish_action_commit(&commit)?;
        Ok(commit.value)
    }

    pub fn set_user_item_favorite_for_playable_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        playable_ref: &str,
        is_favorite: bool,
    ) -> Result<Option<UserItemData>> {
        let Some(user_id) = actor.user_id() else {
            bail!("authenticated user required for user item data");
        };
        let Some(item) = self.personalized_item_for_playable(actor, playable_ref)? else {
            return Ok(None);
        };
        let commit = self.personalization.set_favorite_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            user_id,
            &item,
            is_favorite,
        )?;
        self.publish_action_commit(&commit)?;
        Ok(Some(commit.value))
    }

    pub fn set_user_item_played(
        &self,
        actor: &ActorContext,
        item_ref: &str,
        played: bool,
        last_played_at_ms: Option<u64>,
    ) -> Result<UserItemData> {
        let action_context = self.system_action_context();
        self.set_user_item_played_with_action(
            &action_context,
            actor,
            item_ref,
            played,
            last_played_at_ms,
        )
    }

    pub fn set_user_item_played_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        item_ref: &str,
        played: bool,
        last_played_at_ms: Option<u64>,
    ) -> Result<UserItemData> {
        let Some(user_id) = actor.user_id() else {
            bail!("authenticated user required for user item data");
        };
        let item = self.authorized_personalized_item(actor, item_ref)?;
        if item.kind == PersonalizedItemKind::Series {
            // Watching a show means watching its episodes: next up, resume and the
            // unwatched filter all read them, not the show's own record.
            let episodes = self
                .library
                .repository()
                .list_episodes_for_series(item.item_id.parse::<SeriesId>()?)?;
            let mut items = vec![item];
            items.extend(episodes.into_iter().map(|episode| PersonalizedItemRef {
                kind: PersonalizedItemKind::Episode,
                item_id: episode.id.to_string(),
            }));
            let mut commit = self.personalization.set_played_many_with_action(
                action_context,
                AuditActorRef::from_actor(actor),
                user_id,
                items,
                played,
                last_played_at_ms,
            )?;
            self.publish_action_commit(&commit)?;
            return Ok(commit.value.swap_remove(0));
        }
        let commit = self.personalization.set_played_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            user_id,
            &item,
            played,
            last_played_at_ms,
        )?;
        self.publish_action_commit(&commit)?;
        Ok(commit.value)
    }

    /// The episodes of the season an item id names. None when it names something else.
    pub fn season_episode_refs(
        &self,
        actor: &ActorContext,
        item_id: &str,
    ) -> Result<Option<Vec<String>>> {
        let Some(place) = self.player_item_place(actor, item_id)? else {
            return Ok(None);
        };
        let (Some(season_id), None) = (place.season_id, place.episode_id) else {
            return Ok(None);
        };
        let episodes = self
            .library
            .repository()
            .list_episodes_for_series(place.card.title_id.parse::<SeriesId>()?)?;
        Ok(Some(
            episodes
                .into_iter()
                .filter(|episode| episode.season_id == season_id)
                .map(|episode| format!("episode:{}", episode.id))
                .collect(),
        ))
    }

    /// Marks a group of items, such as every episode of a season, all or nothing.
    pub fn set_user_items_played_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        item_refs: &[String],
        played: bool,
    ) -> Result<Vec<UserItemData>> {
        const MAX_ITEMS: usize = 1_000;
        let Some(user_id) = actor.user_id() else {
            bail!("authenticated user required for user item data");
        };
        if item_refs.is_empty() || item_refs.len() > MAX_ITEMS {
            bail!("between 1 and {MAX_ITEMS} items can be marked at once");
        }
        let items = item_refs
            .iter()
            .map(|item_ref| self.authorized_personalized_item(actor, item_ref.trim()))
            .collect::<Result<Vec<_>>>()?;
        if items.iter().any(|item| item.kind == PersonalizedItemKind::Series) {
            bail!("mark a series on its own");
        }
        let commit = self.personalization.set_played_many_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            user_id,
            items,
            played,
            None,
        )?;
        self.publish_action_commit(&commit)?;
        Ok(commit.value)
    }

    pub fn set_user_item_played_for_playable_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        playable_ref: &str,
        played: bool,
        last_played_at_ms: Option<u64>,
    ) -> Result<Option<UserItemData>> {
        let Some(user_id) = actor.user_id() else {
            bail!("authenticated user required for user item data");
        };
        let Some(item) = self.personalized_item_for_playable(actor, playable_ref)? else {
            return Ok(None);
        };
        let commit = self.personalization.set_played_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            user_id,
            &item,
            played,
            last_played_at_ms,
        )?;
        self.publish_action_commit(&commit)?;
        Ok(Some(commit.value))
    }

    pub fn set_user_item_rating(
        &self,
        actor: &ActorContext,
        item_ref: &str,
        personal_rating: Option<f64>,
    ) -> Result<UserItemData> {
        let action_context = self.system_action_context();
        self.set_user_item_rating_with_action(&action_context, actor, item_ref, personal_rating)
    }

    pub fn set_user_item_rating_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        item_ref: &str,
        personal_rating: Option<f64>,
    ) -> Result<UserItemData> {
        ensure_personal_rating(personal_rating)?;
        let Some(user_id) = actor.user_id() else {
            bail!("authenticated user required for user item data");
        };
        let item = self.authorized_personalized_item(actor, item_ref)?;
        let commit = self.personalization.set_rating_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            user_id,
            &item,
            personal_rating,
        )?;
        self.publish_action_commit(&commit)?;
        Ok(commit.value)
    }

    pub fn set_user_item_rating_for_playable_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        playable_ref: &str,
        personal_rating: Option<f64>,
    ) -> Result<Option<UserItemData>> {
        ensure_personal_rating(personal_rating)?;
        let Some(user_id) = actor.user_id() else {
            bail!("authenticated user required for user item data");
        };
        let Some(item) = self.personalized_item_for_playable(actor, playable_ref)? else {
            return Ok(None);
        };
        let commit = self.personalization.set_rating_with_action(
            action_context,
            AuditActorRef::from_actor(actor),
            user_id,
            &item,
            personal_rating,
        )?;
        self.publish_action_commit(&commit)?;
        Ok(Some(commit.value))
    }

    /// Saving another account's preferences needs user-management authority;
    /// reading them only needs read access.
    fn ensure_display_preferences_write_access(
        &self,
        actor: &ActorContext,
        user_id: UserId,
    ) -> Result<()> {
        if actor.is_system || actor.user_id() == Some(user_id) {
            return Ok(());
        }
        self.authz
            .can_manage_users(actor)
            .map_err(|error| anyhow!(error.to_string()))
    }

    fn ensure_display_preferences_user_access(
        &self,
        actor: &ActorContext,
        user_id: UserId,
    ) -> Result<()> {
        if actor.is_system || actor.user_id() == Some(user_id) {
            return Ok(());
        }
        self.authz
            .can_read_users(actor)
            .map_err(|error| anyhow!(error.to_string()))
    }

    fn authorized_personalized_item(
        &self,
        actor: &ActorContext,
        item_ref: &str,
    ) -> Result<PersonalizedItemRef> {
        self.ensure_item_age(actor,item_ref)?;
        let item = PersonalizedItemRef::parse(item_ref)
            .ok_or_else(|| anyhow!("invalid item ref `{item_ref}`"))?;
        let library_root_id = match item.kind {
            PersonalizedItemKind::Movie => {
                let movie_id = item.item_id.parse::<MovieId>()?;
                self.library
                    .repository()
                    .get_movie(movie_id)?
                    .map(|movie| movie.library_root_id)
            }
            PersonalizedItemKind::Series => {
                let series_id = item.item_id.parse::<SeriesId>()?;
                self.library
                    .repository()
                    .get_series(series_id)?
                    .map(|series| series.library_root_id)
            }
            PersonalizedItemKind::Episode => {
                let episode_id = item.item_id.parse::<EpisodeId>()?;
                let Some(episode) = self.library.repository().get_episode(episode_id)? else {
                    return Err(anyhow!("item not found"));
                };
                self.library
                    .repository()
                    .get_series(episode.series_id)?
                    .map(|series| series.library_root_id)
            }
        }
        .ok_or_else(|| anyhow!("item not found"))?;
        self.authz
            .can_browse_library(actor, library_root_id)
            .map_err(|error| anyhow!(error.to_string()))?;
        Ok(item)
    }

    fn personalized_item_for_playable(
        &self,
        actor: &ActorContext,
        playable_ref: &str,
    ) -> Result<Option<PersonalizedItemRef>> {
        let Some(playable) = self.player_playable(actor, playable_ref.trim())? else {
            return Ok(None);
        };
        let kind = match playable.item_kind {
            PlaybackItemKind::Movie => PersonalizedItemKind::Movie,
            PlaybackItemKind::Episode => PersonalizedItemKind::Episode,
        };
        Ok(Some(PersonalizedItemRef {
            kind,
            item_id: playable.media_id,
        }))
    }

    pub fn player_libraries(&self, actor: &ActorContext) -> Result<Vec<PlayerLibrary>> {
        let roots = self.library_roots(actor)?;
        self.player_for_actor(actor)?.libraries(VisiblePlayerRoots::new(&roots))
    }

    /// A token for an app that cannot renew its sign-in. See
    /// [`IdentityService::issue_lasting_access_token`].
    pub fn lasting_access_token(
        &self,
        auth: &volt_model::identity::session::SessionAuthenticationPayload,
    ) -> Result<String> {
        self.identity
            .issue_lasting_access_token(&auth.viewer.profile, &auth.session)
    }

    /// Reads for `actor` that share what they load. For one request that opens many titles.
    pub fn player_reading(
        &self,
        actor: &ActorContext,
    ) -> Result<crate::player::service::PlayerReading<StoreLibraryRepository>> {
        let Some(user_id) = actor.user_id() else {
            bail!("authenticated user required for player titles");
        };
        let roots = self.library_roots(actor)?;
        self.player_for_actor(actor)?.reading(roots, user_id)
    }

    /// The title, season or episode an item id names, if `actor` may see it.
    pub fn player_item_place(
        &self,
        actor: &ActorContext,
        item_id: &str,
    ) -> Result<Option<crate::player::service::PlayerItemPlace>> {
        let roots = self.library_roots(actor)?;
        self.player_for_actor(actor)?.item_place(
            VisiblePlayerRoots::new(&roots),
            item_id,
            actor.user_id(),
        )
    }

    pub fn player_home(&self, actor: &ActorContext) -> Result<PlayerHome> {
        let Some(user_id) = actor.user_id() else {
            bail!("authenticated user required for player home");
        };
        let roots = self.library_roots(actor)?;
        self.player_for_actor(actor)?.home(VisiblePlayerRoots::new(&roots), user_id)
    }

    pub fn player_library(
        &self,
        actor: &ActorContext,
        library_slug: &str,
        page: LibraryBrowsePage,
    ) -> Result<Option<PlayerLibraryPage>> {
        let roots = self.library_roots(actor)?;
        self.player_for_actor(actor)?.library_page(
            VisiblePlayerRoots::new(&roots),
            library_slug,
            page,
            actor.user_id(),
        )
    }

    /// The titles of a library with what is needed to sort and filter them.
    pub fn player_library_index(
        &self,
        actor: &ActorContext,
        library_slug: &str,
    ) -> Result<Option<Vec<PlayerLibraryIndexEntry>>> {
        let roots = self.library_roots(actor)?;
        self.player_for_actor(actor)?.library_index(
            VisiblePlayerRoots::new(&roots),
            library_slug,
            actor.user_id(),
            |poster| crate::metadata::artwork_cache::presentation(&self.config, poster),
        )
    }

    /// The cards of chosen titles of a library, in the order they were asked for.
    pub fn player_library_titles(
        &self,
        actor: &ActorContext,
        library_slug: &str,
        title_refs: &[String],
    ) -> Result<Vec<PlayerTitleCard>> {
        let roots = self.library_roots(actor)?;
        self.player_for_actor(actor)?.library_titles(
            VisiblePlayerRoots::new(&roots),
            library_slug,
            title_refs,
            actor.user_id(),
        )
    }

    pub fn player_search(
        &self,
        actor: &ActorContext,
        query: &str,
        page: LibraryBrowsePage,
    ) -> Result<PlayerSearchResults> {
        let roots = self.library_roots(actor)?;
        self.player_for_actor(actor)?.search(
            VisiblePlayerRoots::new(&roots),
            query,
            page,
            actor.user_id(),
        )
    }

    pub fn player_search_filtered(
        &self, actor: &ActorContext, query: &str,
        page: LibraryBrowsePage, favorites_only: bool,
    ) -> Result<PlayerSearchResults> {
        let roots = self.library_roots(actor)?;
        self.player_for_actor(actor)?.search_filtered(
            VisiblePlayerRoots::new(&roots), query, page, actor.user_id(), favorites_only,
        )
    }

    pub fn player_title(
        &self,
        actor: &ActorContext,
        library_slug: &str,
        title_slug: &str,
    ) -> Result<Option<PlayerTitleDetail>> {
        let Some(user_id) = actor.user_id() else {
            bail!("authenticated user required for player title");
        };
        let roots = self.library_roots(actor)?;
        self.player_for_actor(actor)?.title_detail(
            VisiblePlayerRoots::new(&roots),
            library_slug,
            title_slug,
            user_id,
        )
    }

    pub fn player_season(
        &self,
        actor: &ActorContext,
        library_slug: &str,
        title_slug: &str,
        season_slug: &str,
    ) -> Result<Option<PlayerSeasonDetail>> {
        let Some(user_id) = actor.user_id() else {
            bail!("authenticated user required for player season");
        };
        let roots = self.library_roots(actor)?;
        self.player_for_actor(actor)?.season_detail(
            VisiblePlayerRoots::new(&roots),
            library_slug,
            title_slug,
            season_slug,
            user_id,
        )
    }

    pub fn player_playable(
        &self,
        actor: &ActorContext,
        playable_ref: &str,
    ) -> Result<Option<PlayerPlayable>> {
        let Some(user_id) = actor.user_id() else {
            bail!("authenticated user required for player playback");
        };
        let roots = self.library_roots(actor)?;
        self.player_for_actor(actor)?
            .playable_for_watch(VisiblePlayerRoots::new(&roots), playable_ref, user_id)
    }

    /// Titles of a collection or playlist that `actor` can open, at most `limit` of them.
    pub fn player_saved_titles(
        &self,
        actor: &ActorContext,
        item_ids: &[String],
        limit: usize,
    ) -> Result<Vec<PlayerSavedTitle>> {
        let roots = self.library_roots(actor)?;
        self.player_for_actor(actor)?
            .saved_titles(VisiblePlayerRoots::new(&roots), item_ids, limit)
    }

    /// Where files are kept on the server is for the people who look after its libraries.
    pub fn may_see_file_locations(&self, actor: &ActorContext) -> bool {
        self.authz.can_manage_library_roots(actor).is_ok()
    }

    pub fn managed_library_root_paths(
        &self,
        actor: &ActorContext,
        id: LibraryId,
    ) -> Result<Vec<String>> {
        self.authz
            .can_manage_library_roots(actor)
            .map_err(|e| anyhow!(e.to_string()))?;
        self.library.root_paths(id)
    }

    pub fn configure_library_root(
        &self,
        action: &ActionContext,
        actor: &ActorContext,
        command: crate::library::commands::ConfigureLibraryRoot,
    ) -> Result<LibraryRootSummary> {
        self.ensure_authorized(
            action,
            actor,
            "configure_library_root",
            self.authz.can_manage_library_roots(actor),
        )?;
        let commit =
            self.library
                .configure_root(action, AuditActorRef::from_actor(actor), command)?;
        self.publish_action_commit(&commit)?;
        self.register_library_scan_job(&commit.value)?;
        Ok(commit.value)
    }

    pub fn remove_library_root_by_id(
        &self,
        action: &ActionContext,
        actor: &ActorContext,
        id: LibraryId,
    ) -> Result<bool> {
        self.ensure_authorized(
            action,
            actor,
            "remove_library_root",
            self.authz.can_manage_library_roots(actor),
        )?;
        if let Some(commit) =
            self.library
                .remove_root_by_id(action, AuditActorRef::from_actor(actor), id)?
        {
            self.publish_action_commit(&commit)?;
            return Ok(true);
        }
        Ok(false)
    }

    pub fn add_library_root(
        &self,
        actor: &ActorContext,
        command: AddLibraryRoot,
    ) -> Result<LibraryRootSummary> {
        let action_context = self.system_action_context();
        self.add_library_root_with_action(&action_context, actor, command)
    }

    pub fn add_library_root_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        command: AddLibraryRoot,
    ) -> Result<LibraryRootSummary> {
        self.ensure_authorized(
            action_context,
            actor,
            "add_library_root",
            self.authz.can_manage_library_roots(actor),
        )?;
        let commit =
            self.library
                .add_root(action_context, AuditActorRef::from_actor(actor), command)?;
        self.publish_action_commit(&commit)?;
        let root = commit.value;
        self.register_library_scan_job(&root)?;
        Ok(root)
    }

    pub fn remove_library_root_by_name(
        &self,
        actor: &ActorContext,
        command: RemoveLibraryRoot,
    ) -> Result<Option<LibraryRootSummary>> {
        let action_context = self.system_action_context();
        self.remove_library_root_by_name_with_action(&action_context, actor, command)
    }

    pub fn remove_library_root_by_name_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        command: RemoveLibraryRoot,
    ) -> Result<Option<LibraryRootSummary>> {
        self.ensure_authorized(
            action_context,
            actor,
            "remove_library_root",
            self.authz.can_manage_library_roots(actor),
        )?;
        let Some(commit) = self.library.remove_root_by_name(
            action_context,
            AuditActorRef::from_actor(actor),
            command,
        )?
        else {
            return Ok(None);
        };
        self.publish_action_commit(&commit)?;
        Ok(Some(commit.value))
    }

    pub fn remove_library_root_path_by_name(
        &self,
        actor: &ActorContext,
        command: RemoveLibraryRootPath,
    ) -> Result<RemoveLibraryRootPathOutcome<LibraryRootSummary>> {
        let action_context = self.system_action_context();
        self.remove_library_root_path_by_name_with_action(&action_context, actor, command)
    }

    pub fn add_library_root_path_by_name(
        &self,
        actor: &ActorContext,
        command: AddLibraryRootPath,
    ) -> Result<AddLibraryRootPathOutcome> {
        let action_context = self.system_action_context();
        self.add_library_root_path_by_name_with_action(&action_context, actor, command)
    }

    pub fn add_library_root_path_by_name_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        command: AddLibraryRootPath,
    ) -> Result<AddLibraryRootPathOutcome> {
        self.ensure_authorized(
            action_context,
            actor,
            "add_library_root_path",
            self.authz.can_manage_library_roots(actor),
        )?;
        self.library.add_root_path_by_name(command)
    }

    pub fn remove_library_root_path_by_name_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        command: RemoveLibraryRootPath,
    ) -> Result<RemoveLibraryRootPathOutcome<LibraryRootSummary>> {
        self.ensure_authorized(
            action_context,
            actor,
            "remove_library_root_path",
            self.authz.can_manage_library_roots(actor),
        )?;
        let outcome = self.library.remove_root_path_by_name(
            action_context,
            AuditActorRef::from_actor(actor),
            command,
        )?;
        match outcome {
            RemoveLibraryRootPathOutcome::Removed(commit) => {
                self.publish_action_commit(&commit)?;
                Ok(RemoveLibraryRootPathOutcome::Removed(commit.value))
            }
            RemoveLibraryRootPathOutcome::NotFound => Ok(RemoveLibraryRootPathOutcome::NotFound),
            RemoveLibraryRootPathOutcome::NotPresent => {
                Ok(RemoveLibraryRootPathOutcome::NotPresent)
            }
        }
    }

    pub fn rename_library_root_by_name(
        &self,
        actor: &ActorContext,
        command: RenameLibraryRoot,
    ) -> Result<RenameLibraryRootOutcome<LibraryRootSummary>> {
        let action_context = self.system_action_context();
        self.rename_library_root_by_name_with_action(&action_context, actor, command)
    }

    pub fn rename_library_root_by_name_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        command: RenameLibraryRoot,
    ) -> Result<RenameLibraryRootOutcome<LibraryRootSummary>> {
        self.ensure_authorized(
            action_context,
            actor,
            "rename_library_root",
            self.authz.can_manage_library_roots(actor),
        )?;
        let outcome = self.library.rename_root_by_name(
            action_context,
            AuditActorRef::from_actor(actor),
            command,
        )?;
        match outcome {
            RenameLibraryRootOutcome::Renamed(commit) => {
                self.publish_action_commit(&commit)?;
                let root = commit.value;
                self.register_library_scan_job(&root)?;
                Ok(RenameLibraryRootOutcome::Renamed(root))
            }
            RenameLibraryRootOutcome::NotFound => Ok(RenameLibraryRootOutcome::NotFound),
            RenameLibraryRootOutcome::Conflict => Ok(RenameLibraryRootOutcome::Conflict),
        }
    }

    pub fn update_library_root_path_by_name(
        &self,
        actor: &ActorContext,
        command: UpdateLibraryRootPath,
    ) -> Result<UpdateLibraryRootPathOutcome<LibraryRootSummary>> {
        let action_context = self.system_action_context();
        self.update_library_root_path_by_name_with_action(&action_context, actor, command)
    }

    pub fn update_library_root_path_by_name_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        command: UpdateLibraryRootPath,
    ) -> Result<UpdateLibraryRootPathOutcome<LibraryRootSummary>> {
        self.ensure_authorized(
            action_context,
            actor,
            "update_library_root_path",
            self.authz.can_manage_library_roots(actor),
        )?;
        let outcome = self.library.update_root_path_by_name(
            action_context,
            AuditActorRef::from_actor(actor),
            command,
        )?;
        match outcome {
            UpdateLibraryRootPathOutcome::Updated(commit) => {
                self.publish_action_commit(&commit)?;
                let root = commit.value;
                self.register_library_scan_job(&root)?;
                Ok(UpdateLibraryRootPathOutcome::Updated(root))
            }
            UpdateLibraryRootPathOutcome::NotFound => Ok(UpdateLibraryRootPathOutcome::NotFound),
            UpdateLibraryRootPathOutcome::Conflict => Ok(UpdateLibraryRootPathOutcome::Conflict),
        }
    }

    pub fn update_library_root_collection_type(
        &self,
        actor: &ActorContext,
        command: UpdateLibraryRootCollectionType,
    ) -> Result<UpdateLibraryRootCollectionTypeOutcome<LibraryRootSummary>> {
        let action_context = self.system_action_context();
        self.update_library_root_collection_type_with_action(&action_context, actor, command)
    }

    pub fn update_library_root_collection_type_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        command: UpdateLibraryRootCollectionType,
    ) -> Result<UpdateLibraryRootCollectionTypeOutcome<LibraryRootSummary>> {
        self.ensure_authorized(
            action_context,
            actor,
            "update_library_root_collection_type",
            self.authz.can_manage_library_roots(actor),
        )?;
        let outcome = self.library.update_root_collection_type(
            action_context,
            AuditActorRef::from_actor(actor),
            command,
        )?;
        match outcome {
            UpdateLibraryRootCollectionTypeOutcome::Updated(commit) => {
                self.publish_action_commit(&commit)?;
                Ok(UpdateLibraryRootCollectionTypeOutcome::Updated(
                    commit.value,
                ))
            }
            UpdateLibraryRootCollectionTypeOutcome::NotFound => {
                Ok(UpdateLibraryRootCollectionTypeOutcome::NotFound)
            }
        }
    }

    pub fn update_library_root_enabled(
        &self,
        actor: &ActorContext,
        command: UpdateLibraryRootEnabled,
    ) -> Result<UpdateLibraryRootEnabledOutcome<LibraryRootSummary>> {
        let action_context = self.system_action_context();
        self.update_library_root_enabled_with_action(&action_context, actor, command)
    }

    pub fn update_library_root_enabled_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        command: UpdateLibraryRootEnabled,
    ) -> Result<UpdateLibraryRootEnabledOutcome<LibraryRootSummary>> {
        self.ensure_authorized(
            action_context,
            actor,
            "update_library_root_enabled",
            self.authz.can_manage_library_roots(actor),
        )?;
        let outcome = self.library.update_root_enabled(
            action_context,
            AuditActorRef::from_actor(actor),
            command,
        )?;
        match outcome {
            UpdateLibraryRootEnabledOutcome::Updated(commit) => {
                self.publish_action_commit(&commit)?;
                Ok(UpdateLibraryRootEnabledOutcome::Updated(commit.value))
            }
            UpdateLibraryRootEnabledOutcome::NotFound => {
                Ok(UpdateLibraryRootEnabledOutcome::NotFound)
            }
        }
    }

    pub fn library_ingest_candidates(
        &self,
        actor: &ActorContext,
        root_id: Option<LibraryId>,
    ) -> Result<Vec<IngestCandidateSummary>> {
        self.library_ingest_candidates_filtered(actor, root_id, &IngestCandidateFilter::default())
    }

    pub fn library_ingest_candidates_filtered(
        &self,
        actor: &ActorContext,
        root_id: Option<LibraryId>,
        filter: &IngestCandidateFilter,
    ) -> Result<Vec<IngestCandidateSummary>> {
        self.authz
            .can_manage_library_roots(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        self.library.ingest_candidates_filtered(root_id, filter)
    }

    pub fn library_ingest_candidates_page(
        &self,
        actor: &ActorContext,
        root_id: Option<LibraryId>,
        page: IngestCandidatesPage,
    ) -> Result<IngestCandidateConnection> {
        self.library_ingest_candidates_page_filtered(
            actor,
            root_id,
            &IngestCandidateFilter::default(),
            page,
        )
    }

    pub fn library_ingest_candidates_page_filtered(
        &self,
        actor: &ActorContext,
        root_id: Option<LibraryId>,
        filter: &IngestCandidateFilter,
        page: IngestCandidatesPage,
    ) -> Result<IngestCandidateConnection> {
        self.authz
            .can_manage_library_roots(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        self.library
            .ingest_candidates_page_filtered(root_id, filter, page)
    }

    pub fn library_root_pipeline_summaries(
        &self,
        actor: &ActorContext,
    ) -> Result<Vec<LibraryRootPipelineSummary>> {
        self.authz
            .can_manage_library_roots(actor)
            .map_err(|error| anyhow!(error.to_string()))?;

        let roots = self.library.roots()?;
        let candidates = self
            .library
            .ingest_candidates_filtered(None, &IngestCandidateFilter::default())?;

        let mut counts_by_root = std::collections::HashMap::new();
        for candidate in candidates {
            let counts = counts_by_root.entry(candidate.library_root_id).or_insert((
                IngestCounts::default(),
                MetadataCounts::default(),
                ProbeCounts::default(),
            ));
            counts.0.total += 1;
            match candidate.ingest_status {
                volt_model::library::IngestStatus::Discovered => counts.0.discovered += 1,
                volt_model::library::IngestStatus::Resolved => counts.0.resolved += 1,
                volt_model::library::IngestStatus::Unavailable => counts.0.unavailable += 1,
            }
            match candidate.metadata_status {
                volt_model::library::MetadataStatus::Pending => counts.1.pending += 1,
                volt_model::library::MetadataStatus::Complete => counts.1.complete += 1,
                volt_model::library::MetadataStatus::Failed => counts.1.failed += 1,
            }
            match candidate.media_source.probe_status {
                volt_model::library::MediaSourceProbeStatus::Pending => counts.2.pending += 1,
                volt_model::library::MediaSourceProbeStatus::Ready => counts.2.ready += 1,
                volt_model::library::MediaSourceProbeStatus::Failed => counts.2.failed += 1,
            }
        }

        roots
            .into_iter()
            .map(|root| {
                let (ingest_counts, metadata_counts, probe_counts) =
                    counts_by_root.remove(&root.id).unwrap_or((
                        IngestCounts::default(),
                        MetadataCounts::default(),
                        ProbeCounts::default(),
                    ));
                let seek_artifact_counts = self.artifacts.seek_artifact_counts(Some(root.id))?;
                Ok(LibraryRootPipelineSummary {
                    root,
                    ingest_counts,
                    metadata_counts,
                    probe_counts,
                    seek_artifact_counts,
                })
            })
            .collect()
    }

    pub fn scan_library_root(
        &self,
        actor: &ActorContext,
        root_id: LibraryId,
    ) -> Result<LibraryScanReport> {
        let action_context = self.system_action_context();
        self.scan_library_root_with_action(&action_context, actor, root_id)
    }

    pub fn scan_library_roots_for_external_ref(
        &self,
        actor: &ActorContext,
        owner_kind: LibraryItemKind,
        namespace: &str,
        value: &str,
    ) -> Result<Vec<LibraryScanReport>> {
        let action_context = self.system_action_context();
        self.scan_library_roots_for_external_ref_with_action(
            &action_context,
            actor,
            owner_kind,
            namespace,
            value,
        )
    }

    pub fn scan_library_roots_for_external_ref_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        owner_kind: LibraryItemKind,
        namespace: &str,
        value: &str,
    ) -> Result<Vec<LibraryScanReport>> {
        self.ensure_authorized(
            action_context,
            actor,
            "scan_library_roots_for_external_ref",
            self.authz.can_manage_library_roots(actor),
        )?;
        let root_ids = self
            .library
            .root_ids_for_external_ref(owner_kind, namespace, value)?;
        let mut reports = Vec::with_capacity(root_ids.len());
        for root_id in root_ids {
            reports.push(self.scan_library_root_with_action(action_context, actor, root_id)?);
        }
        Ok(reports)
    }

    pub fn scan_library_root_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        root_id: LibraryId,
    ) -> Result<LibraryScanReport> {
        self.ensure_authorized(
            action_context,
            actor,
            "scan_library_root",
            self.authz.can_manage_library_roots(actor),
        )?;
        let report = self.library.scan_root(root_id)?;
        let event = self.audit.record_event(
            action_context,
            LIBRARY_ROOT_SCANNED_TOPIC,
            &LibraryRootScanned {
                root_id: report.root_id,
                discovered_sources: report.discovered_sources,
                moved_sources: report.moved_sources,
                changed_sources: report.changed_sources,
                unavailable_sources: report.unavailable_sources,
                unchanged_sources: report.unchanged_sources,
                pending_probe_sources: report.pending_probe_sources,
            },
            AuditInsertRow {
                category: AuditCategory::Library,
                action: "scan_library_root".to_string(),
                outcome: AuditOutcome::Succeeded,
                origin: action_context.origin,
                actor: AuditActorRef::from_actor(actor),
                resource: Some(AuditResourceRef {
                    kind: "library_root".to_string(),
                    id: root_id.to_string(),
                }),
                target: actor.session_id().map(|session_id| AuditTargetRef {
                    kind: "session".to_string(),
                    id: session_id.to_string(),
                }),
                summary_json: json!({
                    "root_id": report.root_id,
                    "discovered_sources": report.discovered_sources,
                    "moved_sources": report.moved_sources,
                    "changed_sources": report.changed_sources,
                    "unavailable_sources": report.unavailable_sources,
                    "unchanged_sources": report.unchanged_sources,
                    "pending_probe_sources": report.pending_probe_sources,
                }),
            },
        )?;
        self.event_bus.publish_committed(event)?;
        Ok(report)
    }

    pub fn probe_pending_library_sources(
        &self,
        actor: &ActorContext,
        limit: u32,
    ) -> Result<MediaProbeReport> {
        let action_context = self.system_action_context();
        self.probe_pending_library_sources_with_action(&action_context, actor, limit)
    }

    pub fn probe_pending_library_sources_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        limit: u32,
    ) -> Result<MediaProbeReport> {
        self.ensure_authorized(
            action_context,
            actor,
            "probe_pending_library_sources",
            self.authz.can_manage_library_roots(actor),
        )?;
        let report = self.library.probe_pending_sources(limit)?;
        let event = self.audit.record_event(
            action_context,
            LIBRARY_SOURCES_PROBED_TOPIC,
            &LibrarySourcesProbed {
                attempted_sources: report.attempted_sources,
                succeeded_sources: report.succeeded_sources,
                failed_sources: report.failed_sources,
                last_probed_source_id: report.last_probed_source_id,
            },
            AuditInsertRow {
                category: AuditCategory::Library,
                action: "probe_pending_library_sources".to_string(),
                outcome: AuditOutcome::Succeeded,
                origin: action_context.origin,
                actor: AuditActorRef::from_actor(actor),
                resource: Some(AuditResourceRef {
                    kind: "library_sources".to_string(),
                    id: "pending_probe".to_string(),
                }),
                target: actor.session_id().map(|session_id| AuditTargetRef {
                    kind: "session".to_string(),
                    id: session_id.to_string(),
                }),
                summary_json: json!({
                    "limit": limit,
                    "attempted_sources": report.attempted_sources,
                    "succeeded_sources": report.succeeded_sources,
                    "failed_sources": report.failed_sources,
                    "last_probed_source_id": report.last_probed_source_id.map(|id| id.to_string()),
                }),
            },
        )?;
        self.event_bus.publish_committed(event)?;
        Ok(report)
    }

    pub fn resolve_pending_library_metadata(
        &self,
        actor: &ActorContext,
        limit: u32,
    ) -> Result<MetadataResolutionReport> {
        let action_context = self.system_action_context();
        self.resolve_pending_library_metadata_with_action(&action_context, actor, limit)
    }

    pub fn resolve_pending_library_metadata_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        limit: u32,
    ) -> Result<MetadataResolutionReport> {
        self.ensure_authorized(
            action_context,
            actor,
            "resolve_pending_library_metadata",
            self.authz.can_manage_library_roots(actor),
        )?;
        let report = self.metadata.resolve_pending_metadata(limit)?;
        let event = self.audit.record_event(
            action_context,
            LIBRARY_METADATA_RESOLVED_TOPIC,
            &LibraryMetadataResolved {
                attempted_candidates: report.attempted_candidates,
                resolved_movies: report.resolved_movies,
                resolved_episodes: report.resolved_episodes,
                failed_candidates: report.failed_candidates,
                smg_enriched_movies: report.smg_enriched_movies,
                smg_enriched_episodes: report.smg_enriched_episodes,
                local_fallback_movies: report.local_fallback_movies,
                local_fallback_episodes: report.local_fallback_episodes,
                provider_misses: report.provider_misses,
                provider_ambiguities: report.provider_ambiguities,
                provider_errors: report.provider_errors,
                batch_search_requests_sent: report.batch_search_requests_sent,
                detail_hydrations_sent: report.detail_hydrations_sent,
                last_candidate_id: report.last_candidate_id,
            },
            AuditInsertRow {
                category: AuditCategory::Library,
                action: "resolve_pending_library_metadata".to_string(),
                outcome: AuditOutcome::Succeeded,
                origin: action_context.origin,
                actor: AuditActorRef::from_actor(actor),
                resource: Some(AuditResourceRef {
                    kind: "library_sources".to_string(),
                    id: "pending_metadata".to_string(),
                }),
                target: actor.session_id().map(|session_id| AuditTargetRef {
                    kind: "session".to_string(),
                    id: session_id.to_string(),
                }),
                summary_json: json!({
                    "limit": limit.max(1),
                    "attempted_candidates": report.attempted_candidates,
                    "resolved_movies": report.resolved_movies,
                    "resolved_episodes": report.resolved_episodes,
                    "failed_candidates": report.failed_candidates,
                    "smg_enriched_movies": report.smg_enriched_movies,
                    "smg_enriched_episodes": report.smg_enriched_episodes,
                    "local_fallback_movies": report.local_fallback_movies,
                    "local_fallback_episodes": report.local_fallback_episodes,
                    "provider_misses": report.provider_misses,
                    "provider_ambiguities": report.provider_ambiguities,
                    "provider_errors": report.provider_errors,
                    "batch_search_requests_sent": report.batch_search_requests_sent,
                    "detail_hydrations_sent": report.detail_hydrations_sent,
                    "last_candidate_id": report.last_candidate_id.map(|id| id.to_string()),
                }),
            },
        )?;
        self.event_bus.publish_committed(event)?;
        Ok(report)
    }

    pub fn derive_pending_subtitle_artifacts(
        &self,
        actor: &ActorContext,
        limit: u32,
    ) -> Result<SubtitleArtifactDeriveReport> {
        let action_context = self.system_action_context();
        self.derive_pending_subtitle_artifacts_with_action(&action_context, actor, limit)
    }

    pub fn derive_pending_subtitle_artifacts_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        limit: u32,
    ) -> Result<SubtitleArtifactDeriveReport> {
        self.ensure_authorized(
            action_context,
            actor,
            "derive_pending_subtitle_artifacts",
            self.authz.can_manage_library_roots(actor),
        )?;
        let report = self.artifacts.derive_pending_subtitles(limit)?;
        let event = self.audit.record_event(
            action_context,
            volt_model::library::LIBRARY_SUBTITLE_ARTIFACTS_DERIVED_TOPIC,
            &LibrarySubtitleArtifactsDerived {
                attempted_tracks: report.attempted_tracks,
                ready_tracks: report.ready_tracks,
                failed_tracks: report.failed_tracks,
                last_media_source_id: report.last_media_source_id,
            },
            AuditInsertRow {
                category: AuditCategory::Library,
                action: "derive_pending_subtitle_artifacts".to_string(),
                outcome: AuditOutcome::Succeeded,
                origin: action_context.origin,
                actor: AuditActorRef::from_actor(actor),
                resource: Some(AuditResourceRef {
                    kind: "subtitle_artifacts".to_string(),
                    id: "pending".to_string(),
                }),
                target: actor.session_id().map(|session_id| AuditTargetRef {
                    kind: "session".to_string(),
                    id: session_id.to_string(),
                }),
                summary_json: json!({
                    "limit": limit.max(1),
                    "attempted_tracks": report.attempted_tracks,
                    "ready_tracks": report.ready_tracks,
                    "failed_tracks": report.failed_tracks,
                    "last_media_source_id": report.last_media_source_id.map(|id| id.to_string()),
                }),
            },
        )?;
        self.event_bus.publish_committed(event)?;
        Ok(report)
    }

    pub fn derive_pending_seek_artifacts(
        &self,
        actor: &ActorContext,
        limit: u32,
    ) -> Result<SeekArtifactDeriveReport> {
        let action_context = self.system_action_context();
        self.derive_pending_seek_artifacts_with_action(&action_context, actor, limit)
    }

    pub fn derive_pending_seek_artifacts_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        limit: u32,
    ) -> Result<SeekArtifactDeriveReport> {
        self.ensure_authorized(
            action_context,
            actor,
            "derive_pending_seek_artifacts",
            self.authz.can_manage_library_roots(actor),
        )?;
        let report = self.artifacts.derive_pending_seek_artifacts(limit)?;
        let event = self.audit.record_event(
            action_context,
            volt_model::library::LIBRARY_SEEK_ARTIFACTS_DERIVED_TOPIC,
            &LibrarySeekArtifactsDerived {
                attempted_sources: report.attempted_sources,
                ready_sources: report.ready_sources,
                failed_sources: report.failed_sources,
                last_media_source_id: report.last_media_source_id,
            },
            AuditInsertRow {
                category: AuditCategory::Library,
                action: "derive_pending_seek_artifacts".to_string(),
                outcome: AuditOutcome::Succeeded,
                origin: action_context.origin,
                actor: AuditActorRef::from_actor(actor),
                resource: Some(AuditResourceRef {
                    kind: "seek_artifacts".to_string(),
                    id: "pending".to_string(),
                }),
                target: actor.session_id().map(|session_id| AuditTargetRef {
                    kind: "session".to_string(),
                    id: session_id.to_string(),
                }),
                summary_json: json!({
                    "limit": limit.max(1),
                    "attempted_sources": report.attempted_sources,
                    "ready_sources": report.ready_sources,
                    "failed_sources": report.failed_sources,
                    "last_media_source_id": report.last_media_source_id.map(|id| id.to_string()),
                }),
            },
        )?;
        self.event_bus.publish_committed(event)?;
        Ok(report)
    }

    pub fn seek_artifact_counts(
        &self,
        actor: &ActorContext,
        root_id: Option<LibraryId>,
    ) -> Result<SeekArtifactCounts> {
        let action_context = self.system_action_context();
        self.seek_artifact_counts_with_action(&action_context, actor, root_id)
    }

    pub fn seek_artifact_counts_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        root_id: Option<LibraryId>,
    ) -> Result<SeekArtifactCounts> {
        self.ensure_authorized(
            action_context,
            actor,
            "seek_artifact_counts",
            self.authz.can_manage_library_roots(actor),
        )?;
        self.artifacts.seek_artifact_counts(root_id)
    }

    pub fn plugin_manifests(&self) -> &[volt_plugin_api::manifest::PluginManifest] {
        self.plugins.manifests()
    }

    pub fn plugin_repositories(&self, actor: &ActorContext) -> Result<Vec<PluginRepository>> {
        self.ensure_authorized(
            &self.system_action_context(),
            actor,
            "plugin_repositories",
            self.authz.can_manage_plugins(actor),
        )?;
        self.plugins.repositories()
    }

    pub fn replace_plugin_repositories(
        &self,
        actor: &ActorContext,
        repositories: Vec<PluginRepository>,
    ) -> Result<Vec<PluginRepository>> {
        self.ensure_authorized(
            &self.system_action_context(),
            actor,
            "replace_plugin_repositories",
            self.authz.can_manage_plugins(actor),
        )?;
        self.plugins.replace_repositories(repositories)
    }

    pub fn bootstrap_owner(
        &self,
        username: &str,
        display_name: &str,
        password: &str,
    ) -> Result<UserProfile> {
        let action_context = self.system_action_context();
        self.bootstrap_owner_with_action(&action_context, username, display_name, password)
    }

    pub fn bootstrap_owner_with_action(
        &self,
        action_context: &ActionContext,
        username: &str,
        display_name: &str,
        password: &str,
    ) -> Result<UserProfile> {
        let commit = self.identity.bootstrap_owner_with_action(
            action_context,
            AuditActorRef::system(action_context.request_is_remote),
            username,
            display_name,
            password,
        )?;
        self.publish_action_commit(&commit)?;
        Ok(commit.value)
    }

    pub fn create_user(&self, command: CreateUserCommand) -> Result<UserProfile> {
        let action_context = self.system_action_context();
        self.create_user_with_action(&action_context, command)
    }

    pub fn create_user_with_action(
        &self,
        action_context: &ActionContext,
        command: CreateUserCommand,
    ) -> Result<UserProfile> {
        let commit = self.identity.create_user_with_action(
            action_context,
            AuditActorRef::system(action_context.request_is_remote),
            command,
        )?;
        self.publish_action_commit(&commit)?;
        Ok(commit.value)
    }

    pub fn grant_global_entitlement(&self, command: GrantGlobalEntitlementCommand) -> Result<()> {
        let action_context = self.system_action_context();
        self.grant_global_entitlement_with_action(&action_context, command)?;
        Ok(())
    }

    pub fn grant_global_entitlement_with_action(
        &self,
        action_context: &ActionContext,
        command: GrantGlobalEntitlementCommand,
    ) -> Result<()> {
        let commit = self.identity.grant_global_entitlement_with_action(
            action_context,
            AuditActorRef::system(action_context.request_is_remote),
            command,
        )?;
        self.publish_action_commit(&commit)?;
        Ok(())
    }

    pub fn grant_scoped_entitlement(&self, command: GrantScopedEntitlementCommand) -> Result<()> {
        let action_context = self.system_action_context();
        self.grant_scoped_entitlement_with_action(&action_context, command)?;
        Ok(())
    }

    pub fn grant_scoped_entitlement_with_action(
        &self,
        action_context: &ActionContext,
        command: GrantScopedEntitlementCommand,
    ) -> Result<()> {
        let commit = self.identity.grant_scoped_entitlement_with_action(
            action_context,
            AuditActorRef::system(action_context.request_is_remote),
            command,
        )?;
        self.publish_action_commit(&commit)?;
        Ok(())
    }

    pub fn revoke_session(&self, session_id: SessionId) -> Result<()> {
        let action_context = self.system_action_context();
        self.revoke_session_with_action(&action_context, session_id)
    }

    pub fn revoke_session_with_action(
        &self,
        action_context: &ActionContext,
        session_id: SessionId,
    ) -> Result<()> {
        let session = self
            .identity
            .find_session(session_id)?
            .ok_or_else(|| anyhow!("session not found"))?;
        let commit = self.identity.sign_out_with_action(
            action_context,
            AuditActorRef::system(action_context.request_is_remote),
            session,
        )?;
        self.publish_action_commit(&commit)?;
        Ok(())
    }

    pub fn health(&self) -> crate::operations::model::ServerHealth {
        self.operations.health()
    }

    pub fn operations_service(&self) -> OperationsService {
        self.operations.clone()
    }

    pub fn jobs_service(&self) -> JobsService {
        self.jobs.clone()
    }

    pub fn search_service(&self) -> SearchService {
        self.search.clone()
    }

    pub fn record_http_request(
        &self,
        route: RouteGroup,
        status_code: u16,
        duration: Duration,
        execution_error: bool,
    ) {
        self.operations.record_http_request(HttpRequestMetric {
            route,
            status_code,
            duration,
            execution_error,
        });
    }

    pub fn operations_dashboard(&self, actor: &ActorContext) -> Result<OperationsDashboard> {
        self.authz
            .can_read_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        let mut dashboard = self.operations.dashboard();
        if let Ok(live_streaming) = self.playback.runtime_snapshot() {
            dashboard.streaming =
                merge_live_streaming_snapshot(dashboard.streaming, live_streaming);
        }
        Ok(dashboard)
    }

    pub fn resource_history(
        &self,
        actor: &ActorContext,
        input: OperationsHistoryInput,
    ) -> Result<ResourceHistory> {
        self.authz
            .can_read_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        self.operations.resource_history(input)
    }

    pub fn request_history(
        &self,
        actor: &ActorContext,
        input: OperationsHistoryInput,
    ) -> Result<RequestHistory> {
        self.authz
            .can_read_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        self.operations.request_history(input)
    }

    pub fn record_upload(&self, remote: bool, bytes: u64) { self.operations.record_upload(remote, bytes); }

    pub fn upload_history(&self, actor: &ActorContext, input: OperationsHistoryInput) -> Result<Vec<crate::operations::model::UploadHistoryPoint>> {
        self.authz.can_read_operations(actor).map_err(|error| anyhow!(error.to_string()))?;
        self.operations.upload_history(input)
    }

    pub fn viewing_history(&self, actor: &ActorContext) -> Result<Vec<crate::operations::model::ViewingSession>> {
        self.authz.can_read_operations(actor).map_err(|error| anyhow!(error.to_string()))?;
        self.operations.viewing_history()
    }

    pub fn viewer_overview(&self, actor: &ActorContext) -> Result<Vec<crate::operations::model::ViewerOverview>> {
        self.authz.can_read_operations(actor).map_err(|error| anyhow!(error.to_string()))?;
        self.operations.viewer_overview()
    }

    pub fn viewer_history(&self, actor: &ActorContext, user_id: String, cursor: Option<String>, limit: u32) -> Result<crate::operations::model::ViewerHistoryPage> {
        self.authz.can_read_operations(actor).map_err(|error| anyhow!(error.to_string()))?;
        uuid::Uuid::parse_str(&user_id).map_err(|_| anyhow!("invalid user id"))?;
        self.operations.viewer_history(user_id, cursor, limit)
    }

    pub fn prometheus_metrics(&self) -> String {
        self.operations.prometheus_text()
    }

    pub fn metadata_provider_status(
        &self,
        actor: &ActorContext,
    ) -> Result<crate::metadata::smg::MetadataProviderStatus> {
        self.authz
            .can_read_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        crate::metadata::smg::smg_provider_status(&self.config, &self.metadata_status_store)
    }

    pub fn search_status(&self, actor: &ActorContext) -> Result<volt_model::search::SearchStatus> {
        self.authz
            .can_read_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        Ok(self.search.status())
    }

    pub async fn search(
        &self,
        actor: &ActorContext,
        mut input: SearchInput,
    ) -> Result<SearchResult> {
        self.authz
            .ensure_authenticated(actor)
            .map_err(|error| anyhow!(error.to_string()))?;

        if input.library_ids.is_empty() {
            input.library_ids = self.browseable_library_ids(actor)?;
        } else {
            for library_id in &input.library_ids {
                self.authz
                    .can_browse_library(actor, *library_id)
                    .map_err(|error| anyhow!(error.to_string()))?;
            }
        }

        if input.library_ids.is_empty() {
            let status = self.search.status();
            return Ok(SearchResult {
                status: status.state,
                degraded_reason: status.last_error_summary,
                top_hits: Vec::new(),
                sections: Vec::new(),
            });
        }

        if !self.account_age_group(actor)?.unrestricted() {
            return self.catalog_search_fallback(actor,&input,SearchState::Ready,None);
        }
        let backend_result = self.search.search(input.clone()).await?;
        if matches!(
            backend_result.status,
            SearchState::Ready | SearchState::Rebuilding
        ) {
            return Ok(backend_result);
        }

        let fallback_result = self.catalog_search_fallback(
            actor,
            &input,
            backend_result.status,
            backend_result.degraded_reason.clone(),
        )?;
        if fallback_result.top_hits.is_empty() && fallback_result.sections.is_empty() {
            Ok(backend_result)
        } else {
            Ok(fallback_result)
        }
    }

    fn catalog_search_fallback(
        &self,
        actor: &ActorContext,
        input: &SearchInput,
        backend_status: SearchState,
        degraded_reason: Option<String>,
    ) -> Result<SearchResult> {
        let roots = self
            .library_roots(actor)?
            .into_iter()
            .filter(|root| input.library_ids.contains(&root.id))
            .collect::<Vec<_>>();
        let results = self.player_for_actor(actor)?.search(
            VisiblePlayerRoots::new(&roots),
            &input.query,
            LibraryBrowsePage {
                limit: MAX_LIBRARY_BROWSE_PAGE_LIMIT,
                offset: 0,
            },
            actor.user_id(),
        )?;

        let top_hits_limit = input
            .top_hits_limit
            .unwrap_or(10)
            .min(MAX_LIBRARY_BROWSE_PAGE_LIMIT) as usize;
        let section_limit = input
            .section_limit
            .unwrap_or(10)
            .min(MAX_LIBRARY_BROWSE_PAGE_LIMIT) as usize;
        let mut hits = Vec::new();
        let mut section_totals = BTreeMap::<SearchSectionKind, u64>::new();
        let mut section_items = BTreeMap::<SearchSectionKind, Vec<SearchHit>>::new();

        for library_results in results.libraries {
            let library_id = library_results.library.id;
            for item in library_results.items {
                let section_kind = search_section_kind_for_title(item.kind);
                let hit = search_hit_for_title_card(library_id, item);
                *section_totals.entry(section_kind).or_default() += 1;
                let items = section_items.entry(section_kind).or_default();
                if items.len() < section_limit {
                    items.push(hit.clone());
                }
                hits.push(hit);
            }
        }

        hits.sort_by(|left, right| {
            left.title
                .cmp(&right.title)
                .then(left.resource_id.cmp(&right.resource_id))
        });
        let top_hits = hits.into_iter().take(top_hits_limit).collect();
        let sections = section_items
            .into_iter()
            .map(|(kind, items)| SearchSection {
                kind,
                total_hits: section_totals.get(&kind).copied().unwrap_or_default(),
                items,
            })
            .collect();

        Ok(SearchResult {
            status: if matches!(backend_status, SearchState::Disabled) {
                SearchState::Degraded
            } else {
                backend_status
            },
            degraded_reason: Some(degraded_reason.unwrap_or_else(|| {
                "serving bounded catalog results without the external search index".to_string()
            })),
            top_hits,
            sections,
        })
    }

    pub fn media_runtime_status(
        &self,
        actor: &ActorContext,
    ) -> Result<volt_model::media_runtime::MediaRuntimeStatus> {
        self.authz
            .can_read_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        let status = self.media_runtime.status();
        if status.probe.state == MediaRuntimeState::Ready
            && status.stream_worker.state == MediaRuntimeState::Ready
        {
            return Ok(status);
        }
        // Someone may have installed FFmpeg since: look again, and read the files
        // that were waiting for it.
        let status = self.media_runtime.validate();
        if status.probe.state == MediaRuntimeState::Ready {
            self.probe_waiting_sources();
        }
        Ok(status)
    }

    pub fn hardware_acceleration_status(
        &self,
        actor: &ActorContext,
    ) -> Result<HardwareAccelerationStatus> {
        self.authz
            .can_read_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        Ok(self.media_runtime.hardware_acceleration_status())
    }

    pub fn validate_media_runtime_status(
        &self,
        actor: &ActorContext,
    ) -> Result<volt_model::media_runtime::MediaRuntimeStatus> {
        self.authz
            .can_read_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        Ok(self.media_runtime.validate())
    }

    pub fn reset_search_store(&self, actor: &ActorContext) -> Result<()> {
        self.authz
            .can_manage_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        self.search.reset_store()
    }

    pub fn cleanup_playback_runtime(
        &self,
        actor: &ActorContext,
    ) -> Result<crate::playback::service::PlaybackCleanupReport> {
        self.authz
            .can_manage_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        self.playback.cleanup_runtime_state_now()
    }

    pub fn reset_playback_hls_workdir(
        &self,
        actor: &ActorContext,
    ) -> Result<crate::playback::service::PlaybackCleanupReport> {
        self.authz
            .can_manage_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        self.playback.reset_hls_workdir()
    }

    pub fn revalidate_hardware_acceleration_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
    ) -> Result<HardwareAccelerationStatus> {
        self.authz
            .can_manage_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        let hardware = self.media_runtime.hardware_acceleration();
        hardware.trigger_revalidation();
        let status = hardware.status();
        let event = self.audit.record_event(
            action_context,
            HARDWARE_ACCELERATION_REVALIDATED_TOPIC,
            &HardwareAccelerationRevalidated {
                status: status.clone(),
            },
            AuditInsertRow {
                category: AuditCategory::Operations,
                action: "revalidate_hardware_acceleration".to_string(),
                outcome: AuditOutcome::Succeeded,
                origin: action_context.origin,
                actor: AuditActorRef::from_actor(actor),
                resource: Some(AuditResourceRef {
                    kind: "media_runtime".to_string(),
                    id: "hardware_acceleration".to_string(),
                }),
                target: None,
                summary_json: json!({
                    "policy_mode": status.policy_mode.as_str(),
                    "encoding_profile": status.encoding_profile.as_str(),
                    "forced_stack_kind": status.forced_stack_kind.map(|value| value.as_str()),
                    "validation_in_progress": status.validation_in_progress,
                }),
            },
        )?;
        self.event_bus.publish_committed(event)?;
        Ok(status)
    }

    pub fn set_hardware_acceleration_policy_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        policy_mode: HardwareAccelerationPolicyMode,
        forced_stack_kind: Option<HardwareAccelerationStackKind>,
        decode_policy: Option<HardwareAccelerationDecodePolicy>,
    ) -> Result<HardwareAccelerationStatus> {
        self.set_playback_encoding_settings_with_action(action_context, actor, policy_mode, forced_stack_kind, decode_policy, None)
    }

    pub fn set_playback_encoding_settings_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        policy_mode: HardwareAccelerationPolicyMode,
        forced_stack_kind: Option<HardwareAccelerationStackKind>,
        decode_policy: Option<HardwareAccelerationDecodePolicy>,
        encoding_profile: Option<volt_model::media_runtime::EncodingProfile>,
    ) -> Result<HardwareAccelerationStatus> {
        self.authz
            .can_manage_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        let status = self.media_runtime.hardware_acceleration().set_policy_with_profile(
            policy_mode,
            forced_stack_kind,
            decode_policy,
            encoding_profile,
        )?;
        let event = self.audit.record_event(
            action_context,
            HARDWARE_ACCELERATION_POLICY_CHANGED_TOPIC,
            &HardwareAccelerationPolicyChanged {
                status: status.clone(),
            },
            AuditInsertRow {
                category: AuditCategory::Operations,
                action: "set_hardware_acceleration_policy".to_string(),
                outcome: AuditOutcome::Succeeded,
                origin: action_context.origin,
                actor: AuditActorRef::from_actor(actor),
                resource: Some(AuditResourceRef {
                    kind: "media_runtime".to_string(),
                    id: "hardware_acceleration".to_string(),
                }),
                target: None,
                summary_json: json!({
                    "policy_mode": status.policy_mode.as_str(),
                    "encoding_profile": status.encoding_profile.as_str(),
                    "forced_stack_kind": status.forced_stack_kind.map(|value| value.as_str()),
                    "hardware_decoding_codecs": &status.decode_policy.hardware_decoding_codecs,
                    "enable_decoding_color_depth_10_hevc": status.decode_policy.enable_decoding_color_depth_10_hevc,
                    "enable_decoding_color_depth_10_vp9": status.decode_policy.enable_decoding_color_depth_10_vp9,
                    "enable_decoding_color_depth_10_hevc_rext": status.decode_policy.enable_decoding_color_depth_10_hevc_rext,
                    "enable_decoding_color_depth_12_hevc_rext": status.decode_policy.enable_decoding_color_depth_12_hevc_rext,
                }),
            },
        )?;
        self.event_bus.publish_committed(event)?;
        Ok(status)
    }

    pub fn ensure_operations_event_access(&self, actor: &ActorContext) -> Result<()> {
        self.authz
            .can_read_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        Ok(())
    }

    pub fn operations_event_history(
        &self,
        actor: &ActorContext,
        after_sequence: u64,
        limit: u32,
    ) -> Result<Vec<EventEnvelope>> {
        self.ensure_operations_event_access(actor)?;
        if limit == 0 {
            bail!("event history limit must be positive");
        }
        if limit > MAX_EVENT_HISTORY_LIMIT {
            bail!("event history limit must be at most {MAX_EVENT_HISTORY_LIMIT}");
        }
        self.datastore.event_log_store().list_events_after_topics(
            after_sequence,
            &OPERATIONS_EVENT_TOPICS,
            limit,
        )
    }

    pub fn jobs(
        &self,
        actor: &ActorContext,
        filter: crate::jobs::model::JobFilter,
        page: JobsPage,
    ) -> Result<JobConnection> {
        self.authz
            .can_read_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        self.jobs.list_jobs(filter, page)
    }

    pub fn job(&self, actor: &ActorContext, job_id: &str) -> Result<Option<JobDefinition>> {
        self.authz
            .can_read_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        self.jobs.get_job(job_id)
    }

    pub fn job_runs(
        &self,
        actor: &ActorContext,
        filter: JobRunFilter,
        page: JobsPage,
    ) -> Result<JobRunConnection> {
        self.authz
            .can_read_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        self.jobs.list_runs(filter, page)
    }

    pub fn job_run(&self, actor: &ActorContext, run_id: &str) -> Result<Option<JobRun>> {
        if self.authz.can_read_operations(actor).is_ok() {
            return self.jobs.get_run(run_id);
        }
        if self.jobs.can_actor_view_run(actor, run_id)? {
            return self.jobs.get_run(run_id);
        }
        bail!("forbidden");
    }

    pub fn ensure_job_event_access(
        &self,
        actor: &ActorContext,
        filter: &JobEventFilter,
    ) -> Result<()> {
        if self.authz.can_read_operations(actor).is_ok() {
            return Ok(());
        }
        let Some(run_id) = filter.job_run_id.as_deref() else {
            bail!("job event subscriptions require operator access or a specific job run filter");
        };
        if self.jobs.can_actor_view_run(actor, run_id)? {
            return Ok(());
        }
        bail!("forbidden");
    }

    pub fn job_event_history(
        &self,
        actor: &ActorContext,
        filter: &JobEventFilter,
        after_sequence: u64,
        limit: u32,
    ) -> Result<Vec<EventEnvelope>> {
        self.ensure_job_event_access(actor, filter)?;
        if limit == 0 {
            bail!("event history limit must be positive");
        }
        if limit > MAX_EVENT_HISTORY_LIMIT {
            bail!("event history limit must be at most {MAX_EVENT_HISTORY_LIMIT}");
        }
        self.datastore.event_log_store().list_events_after_topics(
            after_sequence,
            &JOB_EVENT_TOPICS,
            limit,
        )
    }

    pub fn run_job_now_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        job_id: &str,
    ) -> Result<RunJobNowResult> {
        self.authz
            .can_manage_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        self.jobs.run_job_now(action_context, actor, job_id)
    }

    pub fn defer_job_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        input: DeferJobInput,
    ) -> Result<JobDefinition> {
        self.authz
            .can_manage_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        self.jobs.defer_job(action_context, actor, input)
    }

    pub fn clear_job_deferral_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        job_id: &str,
    ) -> Result<JobDefinition> {
        self.authz
            .can_manage_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        self.jobs.clear_job_deferral(action_context, actor, job_id)
    }

    pub fn set_job_schedule_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        job_id: &str,
        schedule: JobSchedule,
    ) -> Result<JobDefinition> {
        self.authz
            .can_manage_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        if job_id == crate::backups::jobs::SERVER_BACKUP_JOB_ID {
            self.sync_backup_schedule(&schedule)?;
        }
        self.jobs
            .set_job_schedule(action_context, actor, job_id, schedule)
    }

    pub fn enable_job_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        job_id: &str,
    ) -> Result<JobDefinition> {
        self.authz
            .can_manage_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        self.jobs.enable_job(action_context, actor, job_id)
    }

    pub fn disable_job_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        job_id: &str,
    ) -> Result<JobDefinition> {
        self.authz
            .can_manage_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        self.jobs.disable_job(action_context, actor, job_id)
    }

    pub fn cancel_job_run_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        run_id: &str,
    ) -> Result<JobRun> {
        if self.authz.can_manage_operations(actor).is_err()
            && !self.jobs.can_actor_view_run(actor, run_id)?
        {
            bail!("forbidden");
        }
        self.jobs.cancel_job_run(action_context, actor, run_id)
    }

    pub fn audit_log(
        &self,
        actor: &ActorContext,
        filter: AuditLogFilter,
        page: AuditLogPage,
    ) -> Result<(Vec<crate::audit::model::AuditEntry>, u64)> {
        self.authz
            .can_read_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        self.audit.list(&filter, page)
    }

    /// Names for the ids that audit entries mention, for showing them as sentences.
    pub fn audit_log_names(
        &self,
        actor: &ActorContext,
        entries: &[crate::audit::model::AuditEntry],
    ) -> Result<HashMap<String, String>> {
        self.authz
            .can_read_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        self.audit.names(entries)
    }

    pub fn audit_log_history(
        &self,
        actor: &ActorContext,
        after_sequence: u64,
        limit: u32,
        filter: AuditLogFilter,
    ) -> Result<Vec<crate::audit::model::AuditEntry>> {
        self.authz
            .can_read_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        self.audit
            .list_after_sequence(after_sequence, limit, &filter)
    }

    pub fn event_log_stats(&self, actor: &ActorContext) -> Result<EventLogStats> {
        self.authz
            .can_read_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        let mut stats = self.retention.stats()?;
        stats.next_live_sequence = stats.next_live_sequence.max(self.event_bus.next_sequence());
        Ok(stats)
    }

    pub fn event_history(
        &self,
        actor: &ActorContext,
        after_sequence: u64,
        limit: u32,
    ) -> Result<Vec<EventEnvelope>> {
        self.authz
            .can_read_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        // Raw events carry every user's private playlists, collections and shares,
        // so the unfiltered history is for administrators only.
        if !actor.is_admin() && !actor.is_system {
            return Err(anyhow!("event history requires an administrator"));
        }
        if limit == 0 {
            return Err(anyhow!("event history limit must be positive"));
        }
        if limit > MAX_EVENT_HISTORY_LIMIT {
            return Err(anyhow!(
                "event history limit must be at most {MAX_EVENT_HISTORY_LIMIT}"
            ));
        }
        self.datastore
            .event_log_store()
            .list_events_after(after_sequence, limit)
    }

    pub fn client_invalidation_history(
        &self,
        actor: &ActorContext,
        after_sequence: u64,
        limit: u32,
    ) -> Result<Vec<EventEnvelope>> {
        self.ensure_client_invalidation_access(actor)?;
        if limit == 0 {
            return Err(anyhow!("event history limit must be positive"));
        }
        if limit > MAX_EVENT_HISTORY_LIMIT {
            return Err(anyhow!(
                "event history limit must be at most {MAX_EVENT_HISTORY_LIMIT}"
            ));
        }
        self.datastore
            .event_log_store()
            .list_events_after(after_sequence, limit)
    }

    pub fn ensure_client_invalidation_access(&self, actor: &ActorContext) -> Result<()> {
        self.authz
            .ensure_authenticated(actor)
            .map_err(|error| anyhow!(error.to_string()))
    }

    pub fn prune_event_log_before(
        &self,
        actor: &ActorContext,
        cutoff_ms: u64,
        batch_size: u32,
    ) -> Result<EventPruneReport> {
        let action_context = self.system_action_context();
        self.prune_event_log_before_with_action(&action_context, actor, cutoff_ms, batch_size)
    }

    pub fn prune_event_log_before_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        cutoff_ms: u64,
        batch_size: u32,
    ) -> Result<EventPruneReport> {
        self.authz
            .can_manage_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        let report = self.retention.prune_before(cutoff_ms, batch_size)?;
        publish_event_log_pruned(
            &self.audit,
            &self.event_bus,
            action_context,
            AuditActorRef::from_actor(actor),
            &report,
            false,
        )?;
        Ok(report)
    }

    pub fn prune_event_log_default(&self, actor: &ActorContext) -> Result<EventPruneReport> {
        let action_context = self.system_action_context();
        self.prune_event_log_default_with_action(&action_context, actor)
    }

    pub fn prune_event_log_default_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
    ) -> Result<EventPruneReport> {
        self.authz
            .can_manage_operations(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        let report = self.retention.prune_default()?;
        publish_event_log_pruned(
            &self.audit,
            &self.event_bus,
            action_context,
            AuditActorRef::from_actor(actor),
            &report,
            false,
        )?;
        Ok(report)
    }

    pub fn publish_system_event(&self, topic: &str) -> Result<EventEnvelope> {
        self.event_bus
            .publish(EventTopic::new(topic), json!({ "source": "volt-server" }))
    }

    fn register_library_jobs(&self) -> Result<()> {
        self.jobs.register_job(crate::recommendations::jobs::register(self.recommendations.clone()), None)?;
        self.jobs.register_job(
            register_derive_pending_subtitles_job(self.artifacts.clone()),
            None,
        )?;
        self.jobs.register_job(
            register_derive_pending_seek_artifacts_job(self.artifacts.clone()),
            None,
        )?;
        self.jobs.register_job(
            register_derive_pending_trickplay_artifacts_job(self.artifacts.clone()),
            None,
        )?;
        self.jobs.register_job(
            register_probe_pending_job(self.library.clone(), self.jobs.clone()),
            None,
        )?;
        self.jobs.register_job(
            register_resolve_pending_metadata_job(self.metadata.clone(), self.event_bus.clone(), self.jobs.clone()),
            None,
        )?;
        self.jobs.register_job(crate::metadata::jobs::register_metadata_hydration_job(self.metadata.clone(), self.jobs.clone()), None)?;
        self.jobs.register_job(
            crate::metadata::people::register_refresh_credits_job(self.people.clone(), self.jobs.clone()),
            None,
        )?;
        for root in self.library.roots()? {
            self.register_library_scan_job(&root)?;
        }
        Ok(())
    }

    fn register_library_scan_job(&self, root: &LibraryRootSummary) -> Result<()> {
        self.jobs.register_job(
            register_scan_root_job(self.library.clone(), self.jobs.clone(), root.id, &root.name),
            None,
        )
    }

    pub fn describe_domains(&self) -> Vec<&'static str> {
        vec![
            "identity",
            "devices",
            "library",
            "media_runtime",
            "metadata",
            "personalization",
            "notifications",
            "playback",
            "transcode",
            "artifacts",
            "operations",
            "jobs",
            "plugins",
        ]
    }
}

fn search_section_kind_for_title(kind: PlayerTitleKind) -> SearchSectionKind {
    match kind {
        PlayerTitleKind::Movie => SearchSectionKind::Movies,
        PlayerTitleKind::Series => SearchSectionKind::Series,
    }
}

fn search_hit_for_title_card(library_id: LibraryId, item: PlayerTitleCard) -> SearchHit {
    let section_kind = search_section_kind_for_title(item.kind);
    SearchHit {
        document_id: format!(
            "{}:{}",
            search_section_document_prefix(section_kind),
            item.title_id
        ),
        owner_kind: SearchOwnerKind::FirstParty,
        section_kind,
        resource_id: item.title_ref,
        title: item.title,
        subtitle: item.subtitle,
        library_ids: vec![library_id],
    }
}

fn search_section_document_prefix(kind: SearchSectionKind) -> &'static str {
    match kind {
        SearchSectionKind::Movies => "movie",
        SearchSectionKind::Series => "series",
        SearchSectionKind::Seasons => "season",
        SearchSectionKind::Episodes => "episode",
        SearchSectionKind::Artists => "artist",
        SearchSectionKind::Albums => "album",
        SearchSectionKind::Tracks => "track",
        SearchSectionKind::Collections => "collection",
        SearchSectionKind::People => "person",
    }
}

fn merge_live_streaming_snapshot(
    recorded: StreamingSnapshot,
    live: StreamingSnapshot,
) -> StreamingSnapshot {
    StreamingSnapshot {
        active_direct_file_sessions: live.active_direct_file_sessions,
        active_hls_remux_sessions: live.active_hls_remux_sessions,
        active_hls_transcode_sessions: live.active_hls_transcode_sessions,
        active_hls_workers: live.active_hls_workers,
        worker_limit: live.worker_limit,
        workspace_usage_bytes: live.workspace_usage_bytes,
        workspace_budget_bytes: live.workspace_budget_bytes,
        hls_worker_ready_latency_ms: recorded.hls_worker_ready_latency_ms,
        transcode_starts_total: recorded.transcode_starts_total,
        transcode_failures_total: recorded.transcode_failures_total,
        seek_restarts_total: recorded.seek_restarts_total,
        seek_artifacts_ready: live.seek_artifacts_ready,
        seek_artifacts_pending: live.seek_artifacts_pending,
        seek_artifacts_failed: live.seek_artifacts_failed,
        seek_artifact_failures_total: recorded.seek_artifact_failures_total,
        worker_capacity_rejections_total: recorded.worker_capacity_rejections_total,
        subtitle_artifact_failures_total: recorded.subtitle_artifact_failures_total,
        hls_workspace_cleanups_total: recorded.hls_workspace_cleanups_total,
    }
}

pub(crate) mod titles;
pub use titles::{
    AdminTitle, MetadataSources, PersonDetails, PersonTitleDetails, TitleDetailsUpdate,
    locked_field_names,
};
mod trailers;

pub(crate) mod live_tv;
