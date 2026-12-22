use async_graphql::{Context, Object};
use volt_server_core::app::{DEFAULT_EVENT_HISTORY_LIMIT, MAX_EVENT_HISTORY_LIMIT};

use crate::context::{app_context, request_actor};
use crate::operations::subscription::{
    OperationsEventFilter, operations_event_from_envelope, operations_event_matches_filter,
};
use crate::operations::types::{
    EventLogStatsType, HardwareAccelerationStatusType, MetadataProviderStatusType, MediaRuntimeStatusType,
    OperationsDashboardType, OperationsEventHistoryInputType, OperationsEventType,
    OperationsHistoryInputType, RequestHistoryType, ResourceHistoryType, UploadSampleType,
    ViewerSummaryType, ViewingSessionPageType, ViewingSessionType,
};

#[derive(Default)]
pub struct OperationsQuery;

#[Object]
impl OperationsQuery {
    #[graphql(deprecation = "Use `viewerSummaries`, which has a typed answer.")]
    async fn viewer_overview(&self, ctx: &Context<'_>) -> async_graphql::Result<async_graphql::Json<Vec<volt_server_core::operations::model::ViewerOverview>>> {
        app_context(ctx).app.viewer_overview(request_actor(ctx)).map(async_graphql::Json)
            .map_err(|error| async_graphql::Error::new(error.to_string()))
    }

    #[graphql(deprecation = "Use `viewerSessions`, which has a typed answer.")]
    async fn viewer_history(&self, ctx: &Context<'_>, user_id: String, cursor: Option<String>, limit: Option<u32>) -> async_graphql::Result<async_graphql::Json<volt_server_core::operations::model::ViewerHistoryPage>> {
        app_context(ctx).app.viewer_history(request_actor(ctx), user_id, cursor, limit.unwrap_or(40)).map(async_graphql::Json)
            .map_err(|error| async_graphql::Error::new(error.to_string()))
    }

    #[graphql(deprecation = "Use `uploadSamples`, which has a typed answer.")]
    async fn upload_history(
        &self,
        ctx: &Context<'_>,
        input: OperationsHistoryInputType,
    ) -> async_graphql::Result<
        async_graphql::Json<Vec<volt_server_core::operations::model::UploadHistoryPoint>>,
    > {
        app_context(ctx)
            .app
            .upload_history(request_actor(ctx), input.into())
            .map(async_graphql::Json)
            .map_err(|error| async_graphql::Error::new(error.to_string()))
    }
    #[graphql(deprecation = "Use `viewingSessions`, which has a typed answer.")]
    async fn viewing_history(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<
        async_graphql::Json<Vec<volt_server_core::operations::model::ViewingSession>>,
    > {
        app_context(ctx)
            .app
            .viewing_history(request_actor(ctx))
            .map(async_graphql::Json)
            .map_err(|error| async_graphql::Error::new(error.to_string()))
    }

    // Each typed field below asks the JSON field it replaces, so both answer from the same
    // code and refuse the same callers.
    /// What each account has played. For administrators.
    async fn viewer_summaries(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<ViewerSummaryType>> {
        let viewers = self.viewer_overview(ctx).await?.0;
        Ok(viewers.into_iter().map(Into::into).collect())
    }

    /// One account's playbacks, newest first. For administrators.
    async fn viewer_sessions(
        &self,
        ctx: &Context<'_>,
        user_id: String,
        cursor: Option<String>,
        limit: Option<u32>,
    ) -> async_graphql::Result<ViewingSessionPageType> {
        Ok(self
            .viewer_history(ctx, user_id, cursor, limit)
            .await?
            .0
            .into())
    }

    /// How fast Volt was sending video. For administrators.
    async fn upload_samples(
        &self,
        ctx: &Context<'_>,
        input: OperationsHistoryInputType,
    ) -> async_graphql::Result<Vec<UploadSampleType>> {
        let samples = self.upload_history(ctx, input).await?.0;
        Ok(samples.into_iter().map(Into::into).collect())
    }

    /// The newest playbacks of every account. For administrators.
    async fn viewing_sessions(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<ViewingSessionType>> {
        let sessions = self.viewing_history(ctx).await?.0;
        Ok(sessions.into_iter().map(Into::into).collect())
    }

    async fn operations_dashboard(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<OperationsDashboardType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        api.app
            .operations_dashboard(actor)
            .map(OperationsDashboardType::from)
            .map_err(|error| async_graphql::Error::new(error.to_string()))
    }

    async fn metadata_provider_status(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<MetadataProviderStatusType> {
        app_context(ctx)
            .app
            .metadata_provider_status(request_actor(ctx))
            .map(MetadataProviderStatusType::from)
            .map_err(|error| async_graphql::Error::new(error.to_string()))
    }

    async fn event_log_stats(&self, ctx: &Context<'_>) -> async_graphql::Result<EventLogStatsType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        api.app
            .event_log_stats(actor)
            .map(EventLogStatsType::from)
            .map_err(|error| async_graphql::Error::new(error.to_string()))
    }

    async fn resource_history(
        &self,
        ctx: &Context<'_>,
        input: OperationsHistoryInputType,
    ) -> async_graphql::Result<ResourceHistoryType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        api.app
            .resource_history(actor, input.into())
            .map(ResourceHistoryType::from)
            .map_err(|error| async_graphql::Error::new(error.to_string()))
    }

    async fn request_history(
        &self,
        ctx: &Context<'_>,
        input: OperationsHistoryInputType,
    ) -> async_graphql::Result<RequestHistoryType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        api.app
            .request_history(actor, input.into())
            .map(RequestHistoryType::from)
            .map_err(|error| async_graphql::Error::new(error.to_string()))
    }

    async fn media_runtime_status(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<MediaRuntimeStatusType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        api.app
            .media_runtime_status(actor)
            .map(MediaRuntimeStatusType::from)
            .map_err(|error| async_graphql::Error::new(error.to_string()))
    }

    async fn hardware_acceleration_status(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<HardwareAccelerationStatusType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        api.app
            .hardware_acceleration_status(actor)
            .map(HardwareAccelerationStatusType::from)
            .map_err(|error| async_graphql::Error::new(error.to_string()))
    }

    async fn operations_event_history(
        &self,
        ctx: &Context<'_>,
        input: Option<OperationsEventHistoryInputType>,
    ) -> async_graphql::Result<Vec<OperationsEventType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let (after_sequence, limit, filter) = operations_event_history_parts(input)?;
        let events = api
            .app
            .operations_event_history(actor, after_sequence, limit)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(events
            .into_iter()
            .filter_map(operations_event_from_envelope)
            .filter(|event| operations_event_matches_filter(event, &filter))
            .collect())
    }
}

fn operations_event_history_parts(
    input: Option<OperationsEventHistoryInputType>,
) -> async_graphql::Result<(u64, u32, OperationsEventFilter)> {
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
    Ok((
        input.after_sequence.unwrap_or_default().0,
        limit,
        OperationsEventFilter::from(input.filter),
    ))
}
