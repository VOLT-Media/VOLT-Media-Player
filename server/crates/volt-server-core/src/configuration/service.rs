use anyhow::Result;
use serde_json::Value;

use crate::configuration::store::ConfigurationOverrideStore;
use crate::persistence::sql::runtime::StoreDatastore;

#[derive(Debug, Clone)]
pub struct ConfigurationService {
    store: ConfigurationOverrideStore,
}

impl ConfigurationService {
    pub fn new(datastore: StoreDatastore) -> Self {
        Self {
            store: ConfigurationOverrideStore::new(datastore),
        }
    }

    pub fn override_value(&self, section_key: &str) -> Result<Option<Value>> {
        self.store.override_value(section_key)
    }

    pub fn save_override(&self, section_key: &str, value: Value) -> Result<Value> {
        self.store.save_override(section_key, value)
    }
}
