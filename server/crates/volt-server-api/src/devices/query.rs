use async_graphql::{Context, Object};
use volt_model::identity::ids::DeviceId;
use volt_server_core::app::{DEFAULT_EVENT_HISTORY_LIMIT, MAX_EVENT_HISTORY_LIMIT};

use crate::context::{app_context, request_actor};
use crate::devices::subscription::{
    DeviceEventFilter, device_event_from_envelope, validate_device_event_filter,
};
use crate::devices::types::{DeviceEventHistoryInputType, DeviceEventType, DeviceType};

#[derive(Default)]
pub struct DevicesQuery;

#[Object]
impl DevicesQuery {
    async fn current_device(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<DeviceType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let device = api
            .app
            .current_device(actor)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(device.map(DeviceType::from))
    }

    async fn device(
        &self,
        ctx: &Context<'_>,
        device_id: String,
    ) -> async_graphql::Result<Option<DeviceType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let device_id = parse_device_id(&device_id)?;
        let device = api
            .app
            .device(actor, device_id)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(device.map(DeviceType::from))
    }

    async fn devices(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<DeviceType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let devices = api
            .app
            .devices(actor)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(devices.into_iter().map(DeviceType::from).collect())
    }

    async fn device_event_history(
        &self,
        ctx: &Context<'_>,
        input: Option<DeviceEventHistoryInputType>,
    ) -> async_graphql::Result<Vec<DeviceEventType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let (after_sequence, limit, filter) = device_history_parts(input)?;
        let visible_device_ids = validate_device_event_filter(&api.app, actor, &filter)?;
        let events = api
            .app
            .device_event_history(actor, after_sequence, limit)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(events
            .into_iter()
            .filter_map(|event| {
                device_event_from_envelope(&api.app, actor, filter, &visible_device_ids, event)
            })
            .collect())
    }
}

fn parse_device_id(value: &str) -> async_graphql::Result<DeviceId> {
    value
        .trim()
        .parse::<DeviceId>()
        .map_err(|error| async_graphql::Error::new(error.to_string()))
}

fn device_history_parts(
    input: Option<DeviceEventHistoryInputType>,
) -> async_graphql::Result<(u64, u32, DeviceEventFilter)> {
    let input = input.unwrap_or_default();
    let limit = input.limit.unwrap_or(DEFAULT_EVENT_HISTORY_LIMIT as i32);
    if limit <= 0 {
        return Err(async_graphql::Error::new(
            "event history limit must be positive",
        ));
    }
    let limit = u32::try_from(limit)
        .map_err(|_| async_graphql::Error::new("event history limit is too large"))?;
    if limit > MAX_EVENT_HISTORY_LIMIT {
        return Err(async_graphql::Error::new(format!(
            "event history limit must be at most {MAX_EVENT_HISTORY_LIMIT}"
        )));
    }
    let filter = DeviceEventFilter::from_input(input.filter)?;
    Ok((input.after_sequence.unwrap_or_default().0, limit, filter))
}
