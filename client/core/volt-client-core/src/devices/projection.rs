use std::collections::BTreeMap;

use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DeviceCapabilitySnapshot {
    BrowserPlayback,
    NativePlayback,
    PushNotifications,
    Trickplay,
    OfflineSync,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DeviceEventKindSnapshot {
    Renamed,
    CustomNameUpdated,
    CapabilitiesUpdated,
    Deleted,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DevicePlaybackStateSnapshot {
    Created,
    Starting,
    Ready,
    Active,
    Seeking,
    Idle,
    Ended,
    Failed,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DeviceStreamRouteScopeSnapshot {
    File,
    Hls,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DeviceSessionSnapshot {
    pub id: String,
    pub device_id: String,
    pub revoked: bool,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DeviceClientCapabilitiesSnapshot {
    pub playable_media_types: Vec<String>,
    pub supported_commands: Vec<String>,
    pub supports_media_control: bool,
    pub supports_persistent_identifier: bool,
    pub device_profile: Option<Value>,
    pub app_store_url: Option<String>,
    pub icon_url: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DevicePlaybackSessionSnapshot {
    pub id: String,
    pub device_id: String,
    pub playable_ref: String,
    pub state: DevicePlaybackStateSnapshot,
    pub position_ms: u64,
    pub is_paused: bool,
    pub is_muted: bool,
    pub volume_level: Option<u32>,
    pub updated_at_ms: u64,
    pub last_activity_at_ms: u64,
    pub active_lease_id: Option<String>,
    pub active_lease_expires_at_ms: Option<u64>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DeviceStreamLeaseSnapshot {
    pub id: String,
    pub playback_session_id: String,
    pub route_scope: DeviceStreamRouteScopeSnapshot,
    pub media_time_origin_ms: u64,
    pub requested_position_ms: u64,
    pub expires_at_ms: u64,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DeviceStreamDeliverySnapshot {
    pub file_url: Option<String>,
    pub master_manifest_url: Option<String>,
    pub variant_manifest_url: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DeviceActivePlaybackSessionSnapshot {
    pub session: DevicePlaybackSessionSnapshot,
    pub lease: DeviceStreamLeaseSnapshot,
    pub delivery: DeviceStreamDeliverySnapshot,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DeviceSnapshot {
    pub id: String,
    pub name: String,
    pub custom_name: Option<String>,
    pub platform: String,
    pub capabilities: Vec<DeviceCapabilitySnapshot>,
    pub client_capabilities: Option<DeviceClientCapabilitiesSnapshot>,
    pub sessions: Vec<DeviceSessionSnapshot>,
    #[serde(default)]
    pub active_playback_sessions: Vec<DeviceActivePlaybackSessionSnapshot>,
}

#[derive(Debug, thiserror::Error)]
pub enum DeviceDecodeError {
    #[error("GraphQL response did not include {field}")]
    MissingField { field: &'static str },
    #[error("invalid {field} payload: {source}")]
    InvalidPayload {
        field: &'static str,
        #[source]
        source: serde_json::Error,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct CurrentDeviceSnapshot {
    pub current_device: Option<DeviceSnapshot>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DeviceListSnapshot {
    pub current_device: Option<DeviceSnapshot>,
    pub devices: Vec<DeviceSnapshot>,
}

impl CurrentDeviceSnapshot {
    pub fn graphql_value(data: &Value) -> Result<&Value, DeviceDecodeError> {
        decode_device_graphql_field_value(data, "currentDevice")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, DeviceDecodeError> {
        Ok(Self {
            current_device: decode_optional_device_graphql_field(data, "currentDevice")?,
        })
    }
}

impl DeviceListSnapshot {
    pub fn current_device_graphql_value(data: &Value) -> Result<&Value, DeviceDecodeError> {
        decode_device_graphql_field_value(data, "currentDevice")
    }

    pub fn devices_graphql_value(data: &Value) -> Result<&Value, DeviceDecodeError> {
        decode_device_graphql_field_value(data, "devices")
    }

    pub fn from_graphql_data(data: &Value) -> Result<Self, DeviceDecodeError> {
        Ok(Self {
            current_device: decode_optional_device_graphql_field(data, "currentDevice")?,
            devices: decode_device_graphql_field(data, "devices")?,
        })
    }
}

impl DeviceSnapshot {
    pub fn rename_current_device_graphql_value(data: &Value) -> Result<&Value, DeviceDecodeError> {
        decode_device_graphql_field_value(data, "renameCurrentDevice")
    }

    pub fn register_device_graphql_value(data: &Value) -> Result<&Value, DeviceDecodeError> {
        decode_device_graphql_field_value(data, "registerDevice")
    }

    pub fn set_custom_name_graphql_value(data: &Value) -> Result<&Value, DeviceDecodeError> {
        decode_device_graphql_field_value(data, "setDeviceCustomName")
    }

    pub fn update_capabilities_graphql_value(data: &Value) -> Result<&Value, DeviceDecodeError> {
        decode_device_graphql_field_value(data, "updateDeviceCapabilities")
    }

    pub fn from_register_device_graphql_data(data: &Value) -> Result<Self, DeviceDecodeError> {
        decode_device_graphql_field(data, "registerDevice")
    }

    pub fn from_rename_current_device_graphql_data(
        data: &Value,
    ) -> Result<Self, DeviceDecodeError> {
        decode_device_graphql_field(data, "renameCurrentDevice")
    }

    pub fn from_set_custom_name_graphql_data(data: &Value) -> Result<Self, DeviceDecodeError> {
        decode_device_graphql_field(data, "setDeviceCustomName")
    }

    pub fn from_update_capabilities_graphql_data(data: &Value) -> Result<Self, DeviceDecodeError> {
        decode_device_graphql_field(data, "updateDeviceCapabilities")
    }
}

fn decode_device_graphql_field<T>(data: &Value, field: &'static str) -> Result<T, DeviceDecodeError>
where
    T: DeserializeOwned,
{
    let payload = decode_device_graphql_field_value(data, field)?;

    serde_json::from_value(payload.clone())
        .map_err(|source| DeviceDecodeError::InvalidPayload { field, source })
}

fn decode_optional_device_graphql_field<T>(
    data: &Value,
    field: &'static str,
) -> Result<Option<T>, DeviceDecodeError>
where
    T: DeserializeOwned,
{
    let payload = decode_device_graphql_field_value(data, field)?;

    if payload.is_null() {
        return Ok(None);
    }

    serde_json::from_value(payload.clone())
        .map(Some)
        .map_err(|source| DeviceDecodeError::InvalidPayload { field, source })
}

fn decode_device_graphql_field_value<'a>(
    data: &'a Value,
    field: &'static str,
) -> Result<&'a Value, DeviceDecodeError> {
    data.get(field)
        .ok_or(DeviceDecodeError::MissingField { field })
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DeviceEventSnapshot {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub event_kind: DeviceEventKindSnapshot,
    pub device_id: String,
    pub device: Option<DeviceSnapshot>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedDevice {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub device: DeviceSnapshot,
}

#[derive(Debug, thiserror::Error)]
pub enum DeviceEventHistoryBatchError {
    #[error("GraphQL deviceEventHistory response did not include deviceEventHistory")]
    MissingDeviceEventHistory,
    #[error("invalid device event history payload: {0}")]
    InvalidPayload(#[source] serde_json::Error),
}

#[derive(Debug, Clone)]
pub struct DeviceEventHistoryBatch {
    device_event_history: Value,
    events: Vec<DeviceEventSnapshot>,
}

#[derive(Debug, Default)]
pub struct DeviceProjectionState {
    devices: BTreeMap<String, ProjectedDevice>,
    latest_sequence: Option<u64>,
}

impl DeviceEventHistoryBatch {
    pub fn from_graphql_data(data: &Value) -> Result<Self, DeviceEventHistoryBatchError> {
        let device_event_history = data
            .get("deviceEventHistory")
            .cloned()
            .ok_or(DeviceEventHistoryBatchError::MissingDeviceEventHistory)?;
        let events =
            serde_json::from_value::<Vec<DeviceEventSnapshot>>(device_event_history.clone())
                .map_err(DeviceEventHistoryBatchError::InvalidPayload)?;

        Ok(Self {
            device_event_history,
            events,
        })
    }

    pub fn into_parts(self) -> (Value, Vec<DeviceEventSnapshot>) {
        (self.device_event_history, self.events)
    }
}

impl DeviceProjectionState {
    pub fn replace_devices<I>(&mut self, devices: I)
    where
        I: IntoIterator<Item = DeviceSnapshot>,
    {
        self.devices = devices
            .into_iter()
            .map(|device| {
                (
                    device.id.clone(),
                    ProjectedDevice {
                        sequence: 0,
                        occurred_at_ms: 0,
                        device,
                    },
                )
            })
            .collect();
    }

    pub fn replace_device(&mut self, device: DeviceSnapshot) {
        self.devices.insert(
            device.id.clone(),
            ProjectedDevice {
                sequence: 0,
                occurred_at_ms: 0,
                device,
            },
        );
    }

    pub fn apply_event(&mut self, event: DeviceEventSnapshot) -> bool {
        self.latest_sequence = Some(
            self.latest_sequence
                .map_or(event.sequence, |latest| latest.max(event.sequence)),
        );

        if self
            .devices
            .get(&event.device_id)
            .is_some_and(|existing| existing.sequence > event.sequence)
        {
            return false;
        }

        match event.event_kind {
            DeviceEventKindSnapshot::Deleted => self.devices.remove(&event.device_id).is_some(),
            _ => {
                let Some(device) = event.device else {
                    return false;
                };
                self.devices.insert(
                    event.device_id,
                    ProjectedDevice {
                        sequence: event.sequence,
                        occurred_at_ms: event.occurred_at_ms,
                        device,
                    },
                );
                true
            }
        }
    }

    pub fn apply_events<I>(&mut self, events: I) -> usize
    where
        I: IntoIterator<Item = DeviceEventSnapshot>,
    {
        let mut applied_count = 0;
        for event in events {
            if self.apply_event(event) {
                applied_count += 1;
            }
        }
        applied_count
    }

    pub fn get(&self, device_id: &str) -> Option<&ProjectedDevice> {
        self.devices.get(device_id)
    }

    pub fn devices(&self) -> impl Iterator<Item = &ProjectedDevice> {
        self.devices.values()
    }

    pub fn len(&self) -> usize {
        self.devices.len()
    }

    pub fn is_empty(&self) -> bool {
        self.devices.is_empty()
    }

    pub fn latest_sequence(&self) -> Option<u64> {
        self.latest_sequence
    }
}
