use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EventTopic(pub String);

impl EventTopic {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }
}
