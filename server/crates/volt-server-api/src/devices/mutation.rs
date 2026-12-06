use async_graphql::{Context, Object};
use volt_model::identity::ids::DeviceId;

use crate::context::{app_context, request_action, request_actor};
use crate::devices::types::{
    DeleteDeviceInput, DeleteDevicePayloadType, DeviceType, SetDeviceCustomNameInput,
    UpdateDeviceCapabilitiesInput,
};

#[derive(Default)]
pub struct DevicesMutation;

#[Object]
impl DevicesMutation {
    async fn register_device(
        &self,
        ctx: &Context<'_>,
        name: String,
    ) -> async_graphql::Result<DeviceType> {
        rename_current_device_with_name(ctx, name).await
    }

    async fn rename_current_device(
        &self,
        ctx: &Context<'_>,
        name: String,
    ) -> async_graphql::Result<DeviceType> {
        rename_current_device_with_name(ctx, name).await
    }

    async fn set_device_custom_name(
        &self,
        ctx: &Context<'_>,
        input: SetDeviceCustomNameInput,
    ) -> async_graphql::Result<DeviceType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        let device_id = parse_device_id(&input.device_id)?;
        let device = api
            .app
            .set_device_custom_name_with_action(
                action,
                actor,
                device_id,
                input.custom_name.as_deref(),
            )
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(DeviceType::from(device))
    }

    async fn update_device_capabilities(
        &self,
        ctx: &Context<'_>,
        input: UpdateDeviceCapabilitiesInput,
    ) -> async_graphql::Result<DeviceType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        let device_id = parse_device_id(&input.device_id)?;
        let capabilities = input.capabilities.into();
        let device = api
            .app
            .update_device_capabilities_with_action(action, actor, device_id, &capabilities)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(DeviceType::from(device))
    }

    async fn delete_device(
        &self,
        ctx: &Context<'_>,
        input: DeleteDeviceInput,
    ) -> async_graphql::Result<DeleteDevicePayloadType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        let device_id = parse_device_id(&input.device_id)?;
        let deleted_device_id = api
            .app
            .delete_device_with_action(action, actor, device_id)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(DeleteDevicePayloadType {
            device_id: deleted_device_id.to_string(),
        })
    }
}

fn parse_device_id(value: &str) -> async_graphql::Result<DeviceId> {
    value
        .trim()
        .parse::<DeviceId>()
        .map_err(|error| async_graphql::Error::new(error.to_string()))
}

async fn rename_current_device_with_name(
    ctx: &Context<'_>,
    name: String,
) -> async_graphql::Result<DeviceType> {
    let api = app_context(ctx);
    let actor = request_actor(ctx);
    let action = request_action(ctx);
    let device = api
        .app
        .rename_current_device_with_action(action, actor, &name)
        .map_err(|error| async_graphql::Error::new(error.to_string()))?;
    Ok(DeviceType::from(device))
}
