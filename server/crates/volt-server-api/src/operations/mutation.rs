use async_graphql::{Context, Object};

use crate::context::{app_context, request_action, request_actor};
use crate::operations::types::{
    HardwareAccelerationStatusType, SetHardwareAccelerationPolicyInputType,
};

#[derive(Default)]
pub struct OperationsMutation;

#[Object]
impl OperationsMutation {
    async fn revalidate_hardware_acceleration(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<HardwareAccelerationStatusType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        api.app
            .revalidate_hardware_acceleration_with_action(action, actor)
            .map(HardwareAccelerationStatusType::from)
            .map_err(to_graphql_error)
    }

    async fn set_hardware_acceleration_policy(
        &self,
        ctx: &Context<'_>,
        input: SetHardwareAccelerationPolicyInputType,
    ) -> async_graphql::Result<HardwareAccelerationStatusType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        api.app
            .set_playback_encoding_settings_with_action(
                action,
                actor,
                input.policy_mode.into(),
                input.forced_stack_kind.map(Into::into),
                input.decode_policy.map(Into::into),
                input.encoding_profile.map(Into::into),
            )
            .map(HardwareAccelerationStatusType::from)
            .map_err(to_graphql_error)
    }
}

fn to_graphql_error(error: impl std::fmt::Display) -> async_graphql::Error {
    async_graphql::Error::new(error.to_string())
}
