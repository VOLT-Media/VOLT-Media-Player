use serde::{Deserialize, Serialize};

use crate::devices::capability::DeviceClientCapabilities;
use crate::identity::ids::DeviceId;

pub const DEVICE_RENAMED_TOPIC: &str = "device.renamed";
pub const DEVICE_CUSTOM_NAME_UPDATED_TOPIC: &str = "device.custom_name.updated";
pub const DEVICE_CAPABILITIES_UPDATED_TOPIC: &str = "device.capabilities.updated";
pub const DEVICE_DELETED_TOPIC: &str = "device.deleted";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeviceRenamed {
    pub device_id: DeviceId,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeviceCustomNameUpdated {
    pub device_id: DeviceId,
    pub custom_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeviceCapabilitiesUpdated {
    pub device_id: DeviceId,
    pub capabilities: DeviceClientCapabilities,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeviceDeleted {
    pub device_id: DeviceId,
}
