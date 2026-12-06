use serde::{Deserialize, Serialize};

use volt_model::events::envelope::EventEnvelope;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventHookRequest {
    pub event: EventEnvelope,
}
