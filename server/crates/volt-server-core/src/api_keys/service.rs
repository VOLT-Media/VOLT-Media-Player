use anyhow::{Result, bail};

use crate::api_keys::model::ApiKey;
use crate::api_keys::store::ApiKeyStore;
use crate::persistence::sql::runtime::StoreDatastore;

#[derive(Debug, Clone)]
pub struct ApiKeyService {
    store: ApiKeyStore,
}

impl ApiKeyService {
    pub fn new(datastore: StoreDatastore) -> Self {
        Self {
            store: ApiKeyStore::new(datastore),
        }
    }

    pub fn list(&self) -> Result<Vec<ApiKey>> {
        self.store.list()
    }

    pub fn create(&self, app_name: &str) -> Result<ApiKey> {
        let app_name = normalized_app_name(app_name)?;
        self.store.create(&app_name)
    }

    pub fn delete(&self, access_token: &str) -> Result<()> {
        self.store.delete(access_token.trim())
    }

    pub fn find_by_access_token(&self, access_token: &str) -> Result<Option<ApiKey>> {
        self.store.find_by_access_token(access_token.trim())
    }
}

fn normalized_app_name(app_name: &str) -> Result<String> {
    let app_name = app_name.trim();
    if app_name.is_empty() {
        bail!("API key app name is required");
    }
    Ok(app_name.chars().take(64).collect())
}
