use async_graphql::{Context, Object};
use volt_server_core::app::{DEFAULT_EVENT_HISTORY_LIMIT, MAX_EVENT_HISTORY_LIMIT};

use crate::audit::types::ConnectionPageInput;
use crate::context::{app_context, request_actor};
use crate::jobs::subscription::{job_event_from_envelope, job_event_matches_filter};
use crate::jobs::types::{
    JobConnectionType, JobDefinitionType, JobEventFilterInput, JobEventHistoryInputType,
    JobEventType, JobFilterInput, JobRunConnectionType, JobRunFilterInput, JobRunType,
    parse_jobs_page_input,
};
use volt_server_core::jobs::model::JobEventFilter;

#[derive(Default)]
pub struct JobsQuery;

#[Object]
impl JobsQuery {
    async fn jobs(
        &self,
        ctx: &Context<'_>,
        filter: Option<JobFilterInput>,
        page: Option<ConnectionPageInput>,
    ) -> async_graphql::Result<JobConnectionType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        api.app
            .jobs(
                actor,
                filter.map(Into::into).unwrap_or_default(),
                parse_jobs_page_input(page)?,
            )
            .map(JobConnectionType::from)
            .map_err(to_graphql_error)
    }

    async fn job(
        &self,
        ctx: &Context<'_>,
        id: String,
    ) -> async_graphql::Result<Option<JobDefinitionType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        api.app
            .job(actor, &id)
            .map(|job| job.map(JobDefinitionType::from))
            .map_err(to_graphql_error)
    }

    async fn job_runs(
        &self,
        ctx: &Context<'_>,
        filter: Option<JobRunFilterInput>,
        page: Option<ConnectionPageInput>,
    ) -> async_graphql::Result<JobRunConnectionType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        api.app
            .job_runs(
                actor,
                filter.map(Into::into).unwrap_or_default(),
                parse_jobs_page_input(page)?,
            )
            .map(JobRunConnectionType::from)
            .map_err(to_graphql_error)
    }

    async fn job_run(
        &self,
        ctx: &Context<'_>,
        id: String,
    ) -> async_graphql::Result<Option<JobRunType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        api.app
            .job_run(actor, &id)
            .map(|run| run.map(JobRunType::from))
            .map_err(to_graphql_error)
    }

    async fn job_event_history(
        &self,
        ctx: &Context<'_>,
        input: Option<JobEventHistoryInputType>,
    ) -> async_graphql::Result<Vec<JobEventType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let (after_sequence, limit, filter) = job_event_history_parts(input)?;
        let events = api
            .app
            .job_event_history(actor, &filter, after_sequence, limit)
            .map_err(to_graphql_error)?;
        Ok(events
            .into_iter()
            .filter_map(job_event_from_envelope)
            .filter(|event| job_event_matches_filter(event, &filter))
            .collect())
    }
}

fn to_graphql_error(error: impl std::fmt::Display) -> async_graphql::Error {
    async_graphql::Error::new(error.to_string())
}

fn job_event_history_parts(
    input: Option<JobEventHistoryInputType>,
) -> async_graphql::Result<(u64, u32, JobEventFilter)> {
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
        input
            .filter
            .map(JobEventFilterInput::into)
            .unwrap_or_default(),
    ))
}
