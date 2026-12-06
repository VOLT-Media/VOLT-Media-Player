use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;

use crate::artifacts::store::ArtifactStore;
use crate::audit::store::AuditStore;
use crate::jobs::store::JobsStore;
use crate::media_runtime::hardware::store::HardwareAccelerationStore;
use crate::metadata::smg::SmgEnrollmentStore;
use crate::persistence::datastore::{DatastoreConfig, DatastoreEngine, DatastoreServices};
use crate::persistence::event_store::{DatastoreInfoStore, EventLogStore};
use crate::persistence::secret_store::ServerSecretStore;
use crate::persistence::sql::runtime::StoreDatastore;
use crate::personalization::store::PersonalizationStore;
use crate::retention::store::EventRetentionStore;

#[derive(Clone)]
pub struct DatastoreAssembly {
    config: DatastoreConfig,
    stores: DatastoreStores,
}

impl std::fmt::Debug for DatastoreAssembly {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DatastoreAssembly")
            .field("engine", &self.config.engine)
            .field("database_url", &self.config.safe_database_url())
            .finish_non_exhaustive()
    }
}

#[derive(Clone)]
enum DatastoreStores {
    Sqlite {
        db: crate::persistence::sqlite::services::SqliteServices,
        datastore_info_store: Arc<DatastoreInfoStore>,
        event_log_store: Arc<EventLogStore>,
        server_secret_store: Arc<ServerSecretStore>,
        audit_store: Arc<AuditStore>,
        retention_store: Arc<EventRetentionStore>,
        jobs_store: Arc<JobsStore>,
        artifact_store: Arc<ArtifactStore>,
        personalization_store: Arc<PersonalizationStore>,
        hardware_acceleration_store: HardwareAccelerationStore,
        smg_enrollment_store: SmgEnrollmentStore,
    },
    Postgres {
        db: crate::persistence::postgres::PostgresServices,
        datastore_info_store: Arc<DatastoreInfoStore>,
        event_log_store: Arc<EventLogStore>,
        server_secret_store: Arc<ServerSecretStore>,
        audit_store: Arc<AuditStore>,
        retention_store: Arc<EventRetentionStore>,
        jobs_store: Arc<JobsStore>,
        artifact_store: Arc<ArtifactStore>,
        personalization_store: Arc<PersonalizationStore>,
        hardware_acceleration_store: HardwareAccelerationStore,
        smg_enrollment_store: SmgEnrollmentStore,
    },
}

impl DatastoreAssembly {
    pub async fn connect(config: DatastoreConfig) -> Result<Self> {
        match config.engine {
            DatastoreEngine::Sqlite => Self::connect_sqlite(config).await,
            DatastoreEngine::Postgres => Self::connect_postgres(config).await,
        }
    }

    async fn connect_sqlite(config: DatastoreConfig) -> Result<Self> {
        let services = match DatastoreServices::new(&config).await? {
            DatastoreServices::Sqlite(services) => services,
            DatastoreServices::Postgres(_) => {
                unreachable!("sqlite config opened postgres services")
            }
        };
        let datastore = services.datastore();
        let datastore_info_store = Arc::new(DatastoreInfoStore::new(datastore.clone()));
        let event_log_store = Arc::new(EventLogStore::new(datastore.clone()));
        let server_secret_store = Arc::new(ServerSecretStore::new(datastore));
        let audit_store = Arc::new(AuditStore::new(
            services.datastore(),
            (*event_log_store).clone(),
        ));
        let retention_store = Arc::new(EventRetentionStore::new(
            services.datastore(),
            (*event_log_store).clone(),
            sqlite_file_path(&config.database_url),
        ));
        let jobs_store = Arc::new(JobsStore::new(services.datastore()));
        let artifact_store = Arc::new(ArtifactStore::new(services.datastore()));
        let personalization_store = Arc::new(PersonalizationStore::new(services.datastore()));
        let hardware_acceleration_store = HardwareAccelerationStore::new(services.datastore());
        let smg_enrollment_store = SmgEnrollmentStore::new(services.datastore());

        Ok(Self {
            config,
            stores: DatastoreStores::Sqlite {
                db: services,
                datastore_info_store,
                event_log_store,
                server_secret_store,
                audit_store,
                retention_store,
                jobs_store,
                artifact_store,
                personalization_store,
                hardware_acceleration_store,
                smg_enrollment_store,
            },
        })
    }

    async fn connect_postgres(config: DatastoreConfig) -> Result<Self> {
        let services = match DatastoreServices::new(&config).await? {
            DatastoreServices::Sqlite(_) => unreachable!("postgres config opened sqlite services"),
            DatastoreServices::Postgres(services) => services,
        };
        let datastore = services.datastore();
        let datastore_info_store = Arc::new(DatastoreInfoStore::new(datastore.clone()));
        let event_log_store = Arc::new(EventLogStore::new(datastore.clone()));
        let server_secret_store = Arc::new(ServerSecretStore::new(datastore));
        let audit_store = Arc::new(AuditStore::new(
            services.datastore(),
            (*event_log_store).clone(),
        ));
        let retention_store = Arc::new(EventRetentionStore::new(
            services.datastore(),
            (*event_log_store).clone(),
            None,
        ));
        let jobs_store = Arc::new(JobsStore::new(services.datastore()));
        let artifact_store = Arc::new(ArtifactStore::new(services.datastore()));
        let personalization_store = Arc::new(PersonalizationStore::new(services.datastore()));
        let hardware_acceleration_store = HardwareAccelerationStore::new(services.datastore());
        let smg_enrollment_store = SmgEnrollmentStore::new(services.datastore());

        Ok(Self {
            config,
            stores: DatastoreStores::Postgres {
                db: services,
                datastore_info_store,
                event_log_store,
                server_secret_store,
                audit_store,
                retention_store,
                jobs_store,
                artifact_store,
                personalization_store,
                hardware_acceleration_store,
                smg_enrollment_store,
            },
        })
    }

    pub fn engine(&self) -> DatastoreEngine {
        self.config.engine
    }

    pub fn config(&self) -> &DatastoreConfig {
        &self.config
    }

    pub(crate) fn datastore(&self) -> StoreDatastore {
        match &self.stores {
            DatastoreStores::Sqlite { db, .. } => db.datastore(),
            DatastoreStores::Postgres { db, .. } => db.datastore(),
        }
    }

    pub fn sqlite_services(&self) -> Option<&crate::persistence::sqlite::services::SqliteServices> {
        match &self.stores {
            DatastoreStores::Sqlite { db, .. } => Some(db),
            DatastoreStores::Postgres { .. } => None,
        }
    }

    pub fn postgres_services(&self) -> Option<&crate::persistence::postgres::PostgresServices> {
        match &self.stores {
            DatastoreStores::Sqlite { .. } => None,
            DatastoreStores::Postgres { db, .. } => Some(db),
        }
    }

    pub fn datastore_info_store(&self) -> Arc<DatastoreInfoStore> {
        match &self.stores {
            DatastoreStores::Sqlite {
                datastore_info_store,
                ..
            }
            | DatastoreStores::Postgres {
                datastore_info_store,
                ..
            } => datastore_info_store.clone(),
        }
    }

    pub fn event_log_store(&self) -> Arc<EventLogStore> {
        match &self.stores {
            DatastoreStores::Sqlite {
                event_log_store, ..
            }
            | DatastoreStores::Postgres {
                event_log_store, ..
            } => event_log_store.clone(),
        }
    }

    pub fn server_secret_store(&self) -> Arc<ServerSecretStore> {
        match &self.stores {
            DatastoreStores::Sqlite {
                server_secret_store,
                ..
            }
            | DatastoreStores::Postgres {
                server_secret_store,
                ..
            } => server_secret_store.clone(),
        }
    }

    pub fn audit_store(&self) -> Arc<AuditStore> {
        match &self.stores {
            DatastoreStores::Sqlite { audit_store, .. }
            | DatastoreStores::Postgres { audit_store, .. } => audit_store.clone(),
        }
    }

    pub fn retention_store(&self) -> Arc<EventRetentionStore> {
        match &self.stores {
            DatastoreStores::Sqlite {
                retention_store, ..
            }
            | DatastoreStores::Postgres {
                retention_store, ..
            } => retention_store.clone(),
        }
    }

    pub fn jobs_store(&self) -> Arc<JobsStore> {
        match &self.stores {
            DatastoreStores::Sqlite { jobs_store, .. }
            | DatastoreStores::Postgres { jobs_store, .. } => jobs_store.clone(),
        }
    }

    pub fn artifact_store(&self) -> Arc<ArtifactStore> {
        match &self.stores {
            DatastoreStores::Sqlite { artifact_store, .. }
            | DatastoreStores::Postgres { artifact_store, .. } => artifact_store.clone(),
        }
    }

    pub fn personalization_store(&self) -> Arc<PersonalizationStore> {
        match &self.stores {
            DatastoreStores::Sqlite {
                personalization_store,
                ..
            }
            | DatastoreStores::Postgres {
                personalization_store,
                ..
            } => personalization_store.clone(),
        }
    }

    pub(crate) fn hardware_acceleration_store(&self) -> HardwareAccelerationStore {
        match &self.stores {
            DatastoreStores::Sqlite {
                hardware_acceleration_store,
                ..
            }
            | DatastoreStores::Postgres {
                hardware_acceleration_store,
                ..
            } => hardware_acceleration_store.clone(),
        }
    }

    pub(crate) fn smg_enrollment_store(&self) -> SmgEnrollmentStore {
        match &self.stores {
            DatastoreStores::Sqlite {
                smg_enrollment_store,
                ..
            }
            | DatastoreStores::Postgres {
                smg_enrollment_store,
                ..
            } => smg_enrollment_store.clone(),
        }
    }
}

fn sqlite_file_path(database_url: &str) -> Option<PathBuf> {
    let path = database_url
        .strip_prefix("sqlite://")
        .or_else(|| database_url.strip_prefix("sqlite:"))?
        .split('?')
        .next()
        .filter(|path| !path.is_empty() && *path != ":memory:")?;
    Some(PathBuf::from(path))
}
