use serde::{Deserialize, Serialize};

use crate::devices::capability::{DeviceCapability, DeviceClientCapabilities};
use crate::identity::ids::DeviceId;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceProfile {
    pub id: DeviceId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_name: Option<String>,
    pub platform: String,
    pub capabilities: Vec<DeviceCapability>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_capabilities: Option<DeviceClientCapabilities>,
}
