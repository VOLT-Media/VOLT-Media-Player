use async_graphql::{Context, Object};

use crate::context::{app_context, request_action, request_actor};
use crate::jobs::types::{DeferJobInputType, JobDefinitionType, JobRunType, RunJobNowResultType};

#[derive(Default)]
pub struct JobsMutation;

#[Object]
impl JobsMutation {
    async fn run_job_now(
        &self,
        ctx: &Context<'_>,
        id: String,
    ) -> async_graphql::Result<RunJobNowResultType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        api.app
            .run_job_now_with_action(action, actor, &id)
            .map(RunJobNowResultType::from)
            .map_err(to_graphql_error)
    }

    async fn defer_job(
        &self,
        ctx: &Context<'_>,
        input: DeferJobInputType,
    ) -> async_graphql::Result<JobDefinitionType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        api.app
            .defer_job_with_action(action, actor, input.into())
            .map(JobDefinitionType::from)
            .map_err(to_graphql_error)
    }

    async fn clear_job_deferral(
        &self,
        ctx: &Context<'_>,
        id: String,
    ) -> async_graphql::Result<JobDefinitionType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        api.app
            .clear_job_deferral_with_action(action, actor, &id)
            .map(JobDefinitionType::from)
            .map_err(to_graphql_error)
    }

    async fn enable_job(
        &self,
        ctx: &Context<'_>,
        id: String,
    ) -> async_graphql::Result<JobDefinitionType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        api.app
            .enable_job_with_action(action, actor, &id)
            .map(JobDefinitionType::from)
            .map_err(to_graphql_error)
    }

    async fn disable_job(
        &self,
        ctx: &Context<'_>,
        id: String,
    ) -> async_graphql::Result<JobDefinitionType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        api.app
            .disable_job_with_action(action, actor, &id)
            .map(JobDefinitionType::from)
            .map_err(to_graphql_error)
    }

    async fn cancel_job_run(
        &self,
        ctx: &Context<'_>,
        id: String,
    ) -> async_graphql::Result<JobRunType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let action = request_action(ctx);
        api.app
            .cancel_job_run_with_action(action, actor, &id)
            .map(JobRunType::from)
            .map_err(to_graphql_error)
    }
}

fn to_graphql_error(error: impl std::fmt::Display) -> async_graphql::Error {
    async_graphql::Error::new(error.to_string())
}
