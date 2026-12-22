use async_graphql::{ComplexObject, Context, Enum, InputObject, Json, SimpleObject};
use volt_model::devices::capability::DeviceClientCapabilities;
use volt_model::identity::ids::DeviceId;

use crate::context::{app_context, request_actor};
use crate::identity::types::SessionType;
use crate::long::Long;
use crate::playback::types::ActivePlaybackSessionType;

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum DeviceCapabilityType {
    BrowserPlayback,
    NativePlayback,
    PushNotifications,
    Trickplay,
    OfflineSync,
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(complex)]
pub struct DeviceType {
    pub id: String,
    pub name: String,
    pub custom_name: Option<String>,
    pub platform: String,
    pub capabilities: Vec<DeviceCapabilityType>,
    pub client_capabilities: Option<DeviceClientCapabilitiesType>,
}

#[ComplexObject]
impl DeviceType {
    async fn active_playback_sessions(
        &self,
        ctx: &Context<'_>,
        active_within_ms: Option<u64>,
    ) -> async_graphql::Result<Vec<ActivePlaybackSessionType>> {
        let device_id = parse_device_id(&self.id)?;
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let sessions = api
            .app
            .active_playback_sessions(actor, false, active_within_ms)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?
            .into_iter()
            .filter(|session| session.session.device_id == device_id)
            .map(ActivePlaybackSessionType::from)
            .collect();
        Ok(sessions)
    }

    async fn sessions(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<SessionType>> {
        let device_id = parse_device_id(&self.id)?;
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let sessions = api
            .app
            .sessions(actor)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?
            .into_iter()
            .filter(|session| session.device_id == device_id)
            .map(SessionType::from)
            .collect();
        Ok(sessions)
    }
}

fn parse_device_id(value: &str) -> async_graphql::Result<DeviceId> {
    value
        .trim()
        .parse::<DeviceId>()
        .map_err(|error| async_graphql::Error::new(error.to_string()))
}

impl From<volt_model::devices::capability::DeviceCapability> for DeviceCapabilityType {
    fn from(value: volt_model::devices::capability::DeviceCapability) -> Self {
        match value {
            volt_model::devices::capability::DeviceCapability::BrowserPlayback => {
                Self::BrowserPlayback
            }
            volt_model::devices::capability::DeviceCapability::NativePlayback => {
                Self::NativePlayback
            }
            volt_model::devices::capability::DeviceCapability::PushNotifications => {
                Self::PushNotifications
            }
            volt_model::devices::capability::DeviceCapability::Trickplay => Self::Trickplay,
            volt_model::devices::capability::DeviceCapability::OfflineSync => Self::OfflineSync,
        }
    }
}

impl From<volt_model::devices::device::DeviceProfile> for DeviceType {
    fn from(value: volt_model::devices::device::DeviceProfile) -> Self {
        Self {
            id: value.id.0.to_string(),
            name: value.name,
            custom_name: value.custom_name,
            platform: value.platform,
            capabilities: value
                .capabilities
                .into_iter()
                .map(DeviceCapabilityType::from)
                .collect(),
            client_capabilities: value.client_capabilities.map(Into::into),
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
pub struct DeviceClientCapabilitiesType {
    pub playable_media_types: Vec<String>,
    pub supported_commands: Vec<String>,
    pub supports_media_control: bool,
    pub supports_persistent_identifier: bool,
    pub device_profile: Option<Json<serde_json::Value>>,
    pub app_store_url: Option<String>,
    pub icon_url: Option<String>,
}

impl From<DeviceClientCapabilities> for DeviceClientCapabilitiesType {
    fn from(value: DeviceClientCapabilities) -> Self {
        Self {
            playable_media_types: value.playable_media_types,
            supported_commands: value.supported_commands,
            supports_media_control: value.supports_media_control,
            supports_persistent_identifier: value.supports_persistent_identifier,
            device_profile: value.device_profile.map(Json),
            app_store_url: value.app_store_url,
            icon_url: value.icon_url,
        }
    }
}

#[derive(Debug, Clone, InputObject)]
pub struct SetDeviceCustomNameInput {
    pub device_id: String,
    pub custom_name: Option<String>,
}

#[derive(Debug, Clone, InputObject)]
pub struct UpdateDeviceCapabilitiesInput {
    pub device_id: String,
    pub capabilities: DeviceClientCapabilitiesInput,
}

#[derive(Debug, Clone, InputObject)]
pub struct DeviceClientCapabilitiesInput {
    pub playable_media_types: Vec<String>,
    pub supported_commands: Vec<String>,
    pub supports_media_control: bool,
    pub supports_persistent_identifier: bool,
    pub device_profile: Option<Json<serde_json::Value>>,
    pub app_store_url: Option<String>,
    pub icon_url: Option<String>,
}

impl From<DeviceClientCapabilitiesInput> for DeviceClientCapabilities {
    fn from(value: DeviceClientCapabilitiesInput) -> Self {
        Self {
            playable_media_types: value.playable_media_types,
            supported_commands: value.supported_commands,
            supports_media_control: value.supports_media_control,
            supports_persistent_identifier: value.supports_persistent_identifier,
            device_profile: value.device_profile.map(|json| json.0),
            app_store_url: value.app_store_url,
            icon_url: value.icon_url,
        }
    }
}

#[derive(Debug, Clone, InputObject)]
pub struct DeleteDeviceInput {
    pub device_id: String,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct DeleteDevicePayloadType {
    pub device_id: String,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum DeviceEventKindType {
    Renamed,
    CustomNameUpdated,
    CapabilitiesUpdated,
    Deleted,
}

#[derive(Debug, Clone, SimpleObject)]
pub struct DeviceEventType {
    pub sequence: Long,
    pub occurred_at_ms: Long,
    pub event_kind: DeviceEventKindType,
    pub device_id: String,
    pub device: Option<DeviceType>,
}

#[derive(Debug, Clone, Default, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct DeviceEventFilterInput {
    pub device_id: Option<String>,
    pub current_device_only: Option<bool>,
}

#[derive(Debug, Clone, Default, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct DeviceEventHistoryInputType {
    pub after_sequence: Option<Long>,
    pub limit: Option<i32>,
    pub filter: Option<DeviceEventFilterInput>,
}
