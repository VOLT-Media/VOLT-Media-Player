use async_graphql::{Context, Object, SimpleObject};
use volt_server_core::updates::UpdateStatus;

use crate::context::{app_context, request_actor};
use crate::long::Long;

#[derive(SimpleObject)]
pub struct AvailableReleaseType {
    version: String,
    url: String,
    published_at: Option<String>,
}

#[derive(SimpleObject)]
pub struct ServerUpdateStatusType {
    current_version: String,
    available: Option<AvailableReleaseType>,
    checks_enabled: bool,
    checks_locked_off: bool,
    last_checked_at_ms: Option<Long>,
    last_error: Option<String>,
    package_kind: String,
}

impl From<UpdateStatus> for ServerUpdateStatusType {
    fn from(status: UpdateStatus) -> Self {
        Self {
            current_version: status.current_version.to_string(),
            available: status.available.map(|release| AvailableReleaseType {
                version: release.version,
                url: release.url,
                published_at: release.published_at,
            }),
            checks_enabled: status.checks_enabled,
            checks_locked_off: status.checks_locked_off,
            last_checked_at_ms: status.last_checked_at_ms.map(Long),
            last_error: status.last_error,
            package_kind: status.package_kind,
        }
    }
}

#[derive(Default)]
pub struct UpdatesQuery;

#[Object]
impl UpdatesQuery {
    async fn server_update_status(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<ServerUpdateStatusType> {
        app_context(ctx)
            .app
            .update_status(request_actor(ctx))
            .map(Into::into)
            .map_err(to_graphql_error)
    }
}

#[derive(Default)]
pub struct UpdatesMutation;

#[Object]
impl UpdatesMutation {
    async fn check_for_server_updates(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<ServerUpdateStatusType> {
        app_context(ctx)
            .app
            .check_for_updates(request_actor(ctx))
            .await
            .map(Into::into)
            .map_err(to_graphql_error)
    }

    async fn set_server_update_checks(
        &self,
        ctx: &Context<'_>,
        enabled: bool,
    ) -> async_graphql::Result<ServerUpdateStatusType> {
        app_context(ctx)
            .app
            .set_update_checks_enabled(request_actor(ctx), enabled)
            .map(Into::into)
            .map_err(to_graphql_error)
    }
}

fn to_graphql_error(error: impl std::fmt::Display) -> async_graphql::Error {
    async_graphql::Error::new(error.to_string())
}
