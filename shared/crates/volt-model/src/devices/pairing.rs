use serde::{Deserialize, Serialize};

use crate::identity::ids::DeviceId;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingCode {
    pub device_id: DeviceId,
    pub code: String,
}
