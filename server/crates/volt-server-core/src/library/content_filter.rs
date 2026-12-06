use crate::{config::AppConfig, identity::profile::ViewingRule};
use parking_lot::Mutex;
use std::{collections::HashMap, sync::Arc};

/// Request-scoped filtering; never changes the shared library repository.
#[derive(Debug, Clone, Default)]
pub struct ContentFilter {
    pub rule: ViewingRule,
    config: Option<AppConfig>,
    checked: Arc<Mutex<HashMap<String, bool>>>,
}
impl ContentFilter {
    pub fn new(rule: impl Into<ViewingRule>, config: &AppConfig) -> Self {
        let rule = rule.into();
        Self {
            rule,
            config: (!rule.unrestricted()).then(|| config.clone()),
            checked: Default::default(),
        }
    }
    pub fn allows(&self, poster: Option<&str>) -> bool {
        if self.rule.unrestricted() {
            return true;
        }
        let Some(config) = &self.config else {
            return false;
        };
        let Some(poster) = poster else {
            return self.rule.allows(None);
        };
        if let Some(allowed) = self.checked.lock().get(poster).copied() {
            return allowed;
        }
        let metadata = crate::metadata::artwork_cache::presentation(config, Some(poster));
        let allowed = self.rule.allows(
            metadata
                .get("officialRating")
                .and_then(serde_json::Value::as_str),
        );
        self.checked.lock().insert(poster.to_owned(), allowed);
        allowed
    }
}
