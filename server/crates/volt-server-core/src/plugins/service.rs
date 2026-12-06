use volt_plugin_host::PluginHost;

use anyhow::Result;

use crate::persistence::sql::runtime::StoreDatastore;
use crate::plugins::model::PluginRepository;
use crate::plugins::store::PluginRepositoryStore;

#[derive(Debug)]
pub struct PluginService {
    host: PluginHost,
    repositories: PluginRepositoryStore,
}

impl PluginService {
    pub fn new(host: PluginHost, datastore: StoreDatastore) -> Self {
        Self {
            host,
            repositories: PluginRepositoryStore::new(datastore),
        }
    }

    pub fn manifests(&self) -> &[volt_plugin_api::manifest::PluginManifest] {
        self.host.manifests()
    }

    pub fn repositories(&self) -> Result<Vec<PluginRepository>> {
        self.repositories.list_repositories()
    }

    pub fn replace_repositories(
        &self,
        repositories: Vec<PluginRepository>,
    ) -> Result<Vec<PluginRepository>> {
        self.repositories.replace_repositories(repositories)
    }
}
