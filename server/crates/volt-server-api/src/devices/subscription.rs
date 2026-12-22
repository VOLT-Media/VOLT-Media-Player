use async_graphql::{Context, Subscription};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::wrappers::errors::BroadcastStreamRecvError;
use tracing::warn;
use volt_model::devices::device::DeviceProfile;
use volt_model::devices::events::{
    DEVICE_CAPABILITIES_UPDATED_TOPIC, DEVICE_CUSTOM_NAME_UPDATED_TOPIC, DEVICE_DELETED_TOPIC,
    DEVICE_RENAMED_TOPIC, DeviceCapabilitiesUpdated, DeviceCustomNameUpdated, DeviceDeleted,
    DeviceRenamed,
};
use volt_model::events::envelope::EventEnvelope;
use volt_model::identity::ids::DeviceId;
use volt_server_core::App;
use volt_server_core::authz::model::ActorContext;
use volt_server_core::event_bus::EventBus;

use crate::context::{app_context, request_actor};
use crate::devices::types::{DeviceEventFilterInput, DeviceEventKindType, DeviceEventType};
use crate::long::Long;

#[derive(Default)]
pub struct DevicesSubscription;

#[Subscription]
impl DevicesSubscription {
    async fn device_events(
        &self,
        ctx: &Context<'_>,
        filter: Option<DeviceEventFilterInput>,
    ) -> async_graphql::Result<impl tokio_stream::Stream<Item = DeviceEventType>> {
        let filter = DeviceEventFilter::from_input(filter)?;
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let initially_visible_device_ids = validate_device_event_filter(&api.app, actor, &filter)?;
        Ok(device_event_stream(
            api.app.clone(),
            actor.clone(),
            filter,
            initially_visible_device_ids,
        ))
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct DeviceEventFilter {
    device_id: Option<DeviceId>,
    current_device_only: bool,
}

impl DeviceEventFilter {
    pub(super) fn from_input(input: Option<DeviceEventFilterInput>) -> async_graphql::Result<Self> {
        let input = input.unwrap_or_default();
        Ok(Self {
            device_id: input
                .device_id
                .as_deref()
                .map(parse_device_id)
                .transpose()?,
            current_device_only: input.current_device_only.unwrap_or(false),
        })
    }
}

pub(super) fn validate_device_event_filter(
    app: &App,
    actor: &ActorContext,
    filter: &DeviceEventFilter,
) -> async_graphql::Result<Vec<DeviceId>> {
    let visible_devices = app
        .devices(actor)
        .map_err(|error| async_graphql::Error::new(error.to_string()))?;
    let visible_device_ids = visible_devices
        .into_iter()
        .map(|device| device.id)
        .collect::<Vec<_>>();
    if filter.current_device_only && actor.device_id().is_none() {
        return Err(async_graphql::Error::new(
            "current device filter requires an authenticated device",
        ));
    }
    if let Some(device_id) = filter.device_id
        && !visible_device_ids.contains(&device_id)
        && !actor.is_admin()
    {
        return Err(async_graphql::Error::new("device not found"));
    }
    Ok(visible_device_ids)
}

fn device_event_stream(
    app: std::sync::Arc<App>,
    actor: ActorContext,
    filter: DeviceEventFilter,
    initially_visible_device_ids: Vec<DeviceId>,
) -> impl tokio_stream::Stream<Item = DeviceEventType> {
    device_event_stream_from_bus(
        app.event_bus(),
        app,
        actor,
        filter,
        initially_visible_device_ids,
    )
}

fn device_event_stream_from_bus(
    event_bus: std::sync::Arc<EventBus>,
    app: std::sync::Arc<App>,
    actor: ActorContext,
    filter: DeviceEventFilter,
    initially_visible_device_ids: Vec<DeviceId>,
) -> impl tokio_stream::Stream<Item = DeviceEventType> {
    BroadcastStream::new(event_bus.subscribe()).filter_map(move |result| {
        let event = match result {
            Ok(event) => event,
            Err(BroadcastStreamRecvError::Lagged(missed)) => {
                warn!(
                    missed_event_count = missed,
                    "device subscription lagged and dropped events"
                );
                return None;
            }
        };
        device_event_from_envelope(
            &app,
            &actor,
            filter,
            initially_visible_device_ids.as_slice(),
            event,
        )
    })
}

pub(super) fn device_event_from_envelope(
    app: &App,
    actor: &ActorContext,
    filter: DeviceEventFilter,
    initially_visible_device_ids: &[DeviceId],
    event: EventEnvelope,
) -> Option<DeviceEventType> {
    let (event_kind, device_id) = match event.topic.0.as_str() {
        DEVICE_RENAMED_TOPIC => {
            let payload = serde_json::from_value::<DeviceRenamed>(event.payload).ok()?;
            (DeviceEventKindType::Renamed, payload.device_id)
        }
        DEVICE_CUSTOM_NAME_UPDATED_TOPIC => {
            let payload = serde_json::from_value::<DeviceCustomNameUpdated>(event.payload).ok()?;
            (DeviceEventKindType::CustomNameUpdated, payload.device_id)
        }
        DEVICE_CAPABILITIES_UPDATED_TOPIC => {
            let payload =
                serde_json::from_value::<DeviceCapabilitiesUpdated>(event.payload).ok()?;
            (DeviceEventKindType::CapabilitiesUpdated, payload.device_id)
        }
        DEVICE_DELETED_TOPIC => {
            let payload = serde_json::from_value::<DeviceDeleted>(event.payload).ok()?;
            (DeviceEventKindType::Deleted, payload.device_id)
        }
        _ => return None,
    };

    if filter
        .device_id
        .is_some_and(|expected| expected != device_id)
    {
        return None;
    }
    if filter
        .current_device_only
        .then(|| actor.device_id())
        .flatten()
        .is_some_and(|expected| expected != device_id)
    {
        return None;
    }

    let device = visible_device(app, actor, device_id);
    let can_replay_deleted_device = event_kind == DeviceEventKindType::Deleted
        && (initially_visible_device_ids.contains(&device_id)
            || actor.is_admin()
            || actor
                .device_id()
                .is_some_and(|current| current == device_id));
    if device.is_none() && !can_replay_deleted_device {
        return None;
    }

    Some(DeviceEventType {
        sequence: Long(event.sequence),
        occurred_at_ms: Long(event.occurred_at.0),
        event_kind,
        device_id: device_id.to_string(),
        device: device.map(Into::into),
    })
}

fn visible_device(app: &App, actor: &ActorContext, device_id: DeviceId) -> Option<DeviceProfile> {
    app.devices(actor)
        .ok()?
        .into_iter()
        .find(|device| device.id == device_id)
}

fn parse_device_id(value: &str) -> async_graphql::Result<DeviceId> {
    value
        .trim()
        .parse::<DeviceId>()
        .map_err(|error| async_graphql::Error::new(error.to_string()))
}
