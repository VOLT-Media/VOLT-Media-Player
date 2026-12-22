use crate::context::{app_context, request_actor};
use crate::long::Long;
use async_graphql::{Context, InputObject, Json, Object};
use serde_json::Value;
use volt_server_core::recommendations::model::{
    BehaviorEvent, EventKind, RankingModel, RecommendationInput, RecommendationPage, Surface,
};

#[derive(InputObject, Default)]
pub struct RecommendationQueryInput {
    pub surface: Option<String>,
    pub anchor_ref: Option<String>,
    pub limit: Option<i32>,
    pub device: Option<String>,
    pub model_version: Option<String>,
}
#[derive(InputObject)]
pub struct RecommendationInteractionInput {
    pub event_id: String,
    pub kind: String,
    pub item_ref: Option<String>,
    pub query: Option<String>,
    pub request_id: Option<String>,
    pub surface: Option<String>,
    pub position: Option<i32>,
    pub device: Option<String>,
}
fn error(error: impl std::fmt::Display) -> async_graphql::Error {
    async_graphql::Error::new(error.to_string())
}

#[derive(Default)]
pub struct RecommendationQuery;
#[Object]
impl RecommendationQuery {
    async fn discovery_categories(&self, ctx: &Context<'_>, kind: Option<String>) -> async_graphql::Result<Json<Vec<volt_server_core::recommendations::categories::DiscoveryCategory>>> {
        let kind = kind.map(|s| serde_json::from_value(Value::String(s))).transpose().map_err(error)?.unwrap_or_default();
        app_context(ctx).app.discovery_categories(request_actor(ctx), kind).map(Json).map_err(error)
    }
    async fn discovery_category(&self, ctx: &Context<'_>, category_id: String, kind: Option<String>) -> async_graphql::Result<Json<RecommendationPage>> {
        let kind = kind.map(|s| serde_json::from_value(Value::String(s))).transpose().map_err(error)?.unwrap_or_default();
        app_context(ctx).app.discovery_category(request_actor(ctx), kind, &category_id).map(Json).map_err(error)
    }
    async fn discovery_navigation(&self, ctx: &Context<'_>) -> async_graphql::Result<Json<volt_server_core::recommendations::home::DiscoveryNavigation>> {
        app_context(ctx).app.discovery_navigation(request_actor(ctx)).map(Json).map_err(error)
    }
    async fn discovery_catalog(&self, ctx: &Context<'_>, kind: Option<String>, offset: Option<u64>) -> async_graphql::Result<Json<Value>> {
        let kind=kind.map(|s|serde_json::from_value(Value::String(s))).transpose().map_err(error)?.unwrap_or_default();
        app_context(ctx).app.discovery_catalog(request_actor(ctx),kind,offset.unwrap_or(0)).map(Json).map_err(error)
    }
    async fn discovery_home(&self, ctx: &Context<'_>, kind: Option<String>) -> async_graphql::Result<Json<volt_server_core::recommendations::home::DiscoveryHome>> {
        let kind = kind.map(|s|serde_json::from_value(Value::String(s))).transpose().map_err(error)?.unwrap_or_default();
        app_context(ctx).app.discovery_home(request_actor(ctx), kind).map(Json).map_err(error)
    }

    async fn recommendations(
        &self,
        ctx: &Context<'_>,
        input: Option<RecommendationQueryInput>,
    ) -> async_graphql::Result<Json<RecommendationPage>> {
        let input = input.unwrap_or_default();
        let surface = input
            .surface
            .map(|s| serde_json::from_value::<Surface>(Value::String(s)))
            .transpose()
            .map_err(error)?
            .unwrap_or_default();
        let limit = input
            .limit
            .map(|n| usize::try_from(n).map_err(error))
            .transpose()?;
        app_context(ctx)
            .app
            .recommendations(
                request_actor(ctx),
                RecommendationInput {
                    surface,
                    anchor_ref: input.anchor_ref,
                    limit,
                    device: input.device,
                    model_version: input.model_version,
                    session_id: None,
                },
            )
            .map(Json)
            .map_err(error)
    }
    async fn recommendation_insights(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Json<Value>> {
        app_context(ctx)
            .app
            .recommendation_diagnostics(request_actor(ctx))
            .map(Json)
            .map_err(error)
    }
    async fn compare_recommendation_models(
        &self,
        ctx: &Context<'_>,
        left: String,
        right: String,
    ) -> async_graphql::Result<Json<Value>> {
        app_context(ctx)
            .app
            .compare_recommendation_models(request_actor(ctx), &left, &right)
            .map(Json)
            .map_err(error)
    }
    async fn recommendation_target(
        &self,
        ctx: &Context<'_>,
        item_ref: String,
    ) -> async_graphql::Result<Json<Value>> {
        app_context(ctx)
            .app
            .recommendation_target(request_actor(ctx), &item_ref)
            .map(Json)
            .map_err(error)
    }
    async fn evaluate_recommendations(
        &self,
        ctx: &Context<'_>,
        cutoff_at_ms: Long,
        versions: Vec<String>,
    ) -> async_graphql::Result<Json<Value>> {
        app_context(ctx)
            .app
            .evaluate_recommendations(request_actor(ctx), cutoff_at_ms.0, versions)
            .map(Json)
            .map_err(error)
    }
}
#[derive(Default)]
pub struct RecommendationMutation;
#[Object]
impl RecommendationMutation {
    async fn activate_recommendation_model(&self,ctx:&Context<'_>,version:String)->async_graphql::Result<bool> {
        app_context(ctx).app.activate_recommendation_model(request_actor(ctx),&version).map_err(error)
    }
    async fn record_recommendation_interactions(
        &self,
        ctx: &Context<'_>,
        events: Vec<RecommendationInteractionInput>,
    ) -> async_graphql::Result<i32> {
        if events.len() > 50 {
            return Err(error("at most 50 interactions per batch"));
        }
        let events = events
            .into_iter()
            .map(|e| {
                Ok(BehaviorEvent {
                    event_id: e.event_id,
                    user_id: String::new(),
                    kind: serde_json::from_value::<EventKind>(Value::String(e.kind))
                        .map_err(error)?,
                    item_ref: e.item_ref,
                    session_id: String::new(),
                    occurred_at_ms: 0,
                    position_ms: 0,
                    runtime_ms: None,
                    paused: false,
                    query: e.query,
                    request_id: e.request_id,
                    surface: e.surface,
                    position: e
                        .position
                        .map(|p| u32::try_from(p).map_err(error))
                        .transpose()?,
                    device: e.device,
                    rating: None,
                    episode_ref: None,
                    context_session_id: None,
                })
            })
            .collect::<async_graphql::Result<Vec<_>>>()?;
        app_context(ctx)
            .app
            .record_recommendation_interactions(request_actor(ctx), events)
            .map(|n| n as i32)
            .map_err(error)
    }
    async fn register_recommendation_model(
        &self,
        ctx: &Context<'_>,
        model: Json<RankingModel>,
    ) -> async_graphql::Result<bool> {
        app_context(ctx)
            .app
            .register_recommendation_model(request_actor(ctx), model.0)
            .map_err(error)
    }
}
