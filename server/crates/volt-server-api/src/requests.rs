use async_graphql::{Context, Enum, InputObject, Json, Object, Result};
use volt_server_core::app::requests::{MyRequests, RequestDesk, RequestableTitle};
use volt_server_core::requests::{RequestKind, RequestState, ServiceCheck, ServiceInput};

use crate::context::{app_context, request_action, request_actor};
use crate::titles::blocking;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
#[graphql(name = "TitleRequestKind")]
pub enum RequestKindType {
    Movie,
    Series,
}

impl From<RequestKindType> for RequestKind {
    fn from(kind: RequestKindType) -> Self {
        match kind {
            RequestKindType::Movie => Self::Movie,
            RequestKindType::Series => Self::Series,
        }
    }
}

/// A Radarr (movies) or Sonarr (series) of the owner.
#[derive(Debug, Clone, InputObject)]
#[graphql(name = "RequestServiceInput")]
pub struct RequestServiceInput {
    pub kind: RequestKindType,
    pub url: String,
    /// Leave it out to keep the saved key. A new address always needs the key again.
    pub api_key: Option<String>,
    /// The address is a device at home, not a service on the internet.
    #[graphql(default)]
    pub allow_home_network: bool,
    pub quality_profile_id: Option<i64>,
    pub root_folder: Option<String>,
    /// Movies: `released`, `inCinemas` or `announced`. Series: `all`, `future`,
    /// `firstSeason`, `lastSeason` or `pilot`.
    pub monitor: Option<String>,
    #[graphql(default = true)]
    pub search_now: bool,
}

impl From<RequestServiceInput> for ServiceInput {
    fn from(input: RequestServiceInput) -> Self {
        Self {
            kind: input.kind.into(),
            url: input.url,
            api_key: input.api_key,
            allow_home_network: input.allow_home_network,
            quality_profile_id: input.quality_profile_id,
            root_folder: input.root_folder,
            monitor: input.monitor,
            search_now: input.search_now,
        }
    }
}

#[derive(Default)]
pub struct RequestsQuery;

#[Object]
impl RequestsQuery {
    /// What the signed-in person asked for.
    async fn my_title_requests(&self, ctx: &Context<'_>) -> Result<Json<MyRequests>> {
        blocking(ctx, |app, _, actor| app.my_title_requests(&actor))
            .await
            .map(Json)
    }

    /// Movies and shows from outside the libraries, to ask for.
    async fn search_requestable_titles(
        &self,
        ctx: &Context<'_>,
        query: String,
    ) -> Result<Json<Vec<RequestableTitle>>> {
        blocking(ctx, move |app, _, actor| {
            app.search_requestable_titles(&actor, &query)
        })
        .await
        .map(Json)
    }

    /// Everybody's requests and the linked services. Owner only.
    async fn title_request_desk(&self, ctx: &Context<'_>) -> Result<Json<RequestDesk>> {
        blocking(ctx, |app, _, actor| app.title_request_desk(&actor))
            .await
            .map(Json)
    }
}

#[derive(Default)]
pub struct RequestsMutation;

#[Object]
impl RequestsMutation {
    /// `reference` comes from `searchRequestableTitles`. Answers with the request's state.
    async fn request_title(
        &self,
        ctx: &Context<'_>,
        kind: RequestKindType,
        reference: String,
    ) -> Result<Json<RequestState>> {
        blocking(ctx, move |app, action, actor| {
            app.request_title(&action, &actor, kind.into(), &reference)
        })
        .await
        .map(Json)
    }

    /// Only works until the owner has answered.
    async fn withdraw_title_request(&self, ctx: &Context<'_>, id: String) -> Result<bool> {
        blocking(ctx, move |app, _, actor| {
            app.withdraw_title_request(&actor, &id)
        })
        .await
        .map(|()| true)
    }

    /// `send` also passes it to Radarr or Sonarr, if one is linked. Owner only.
    async fn approve_title_request(
        &self,
        ctx: &Context<'_>,
        id: String,
        #[graphql(default = true)] send: bool,
    ) -> Result<bool> {
        blocking(ctx, move |app, action, actor| {
            app.approve_title_request(&action, &actor, &id, send)
        })
        .await
        .map(|()| true)
    }

    async fn decline_title_request(
        &self,
        ctx: &Context<'_>,
        id: String,
        reason: Option<String>,
    ) -> Result<bool> {
        blocking(ctx, move |app, action, actor| {
            app.decline_title_request(&action, &actor, &id, reason)
        })
        .await
        .map(|()| true)
    }

    /// Passes an approved request to Radarr or Sonarr, for the first time or again.
    async fn send_title_request(&self, ctx: &Context<'_>, id: String) -> Result<bool> {
        blocking(ctx, move |app, action, actor| {
            app.send_title_request(&action, &actor, &id)
        })
        .await
        .map(|()| true)
    }

    /// For a title that is here but wasn't recognised: tells everybody who asked for it.
    async fn finish_title_request(&self, ctx: &Context<'_>, id: String) -> Result<bool> {
        blocking(ctx, move |app, action, actor| {
            app.finish_title_request(&action, &actor, &id)
        })
        .await
        .map(|()| true)
    }

    async fn remove_title_request(&self, ctx: &Context<'_>, id: String) -> Result<bool> {
        blocking(ctx, move |app, action, actor| {
            app.remove_title_request(&action, &actor, &id)
        })
        .await
        .map(|()| true)
    }

    async fn set_accepting_title_requests(
        &self,
        ctx: &Context<'_>,
        accepting: bool,
    ) -> Result<bool> {
        blocking(ctx, move |app, action, actor| {
            app.set_accepting_title_requests(&action, &actor, accepting)
        })
        .await
        .map(|()| accepting)
    }

    /// Connects to a Radarr or Sonarr and lists what it offers. Owner only.
    async fn check_request_service(
        &self,
        ctx: &Context<'_>,
        input: RequestServiceInput,
    ) -> Result<Json<ServiceCheck>> {
        app_context(ctx)
            .app
            .check_request_service(request_actor(ctx), &input.into())
            .await
            .map(Json)
            .map_err(plain)
    }

    async fn save_request_service(
        &self,
        ctx: &Context<'_>,
        input: RequestServiceInput,
    ) -> Result<bool> {
        app_context(ctx)
            .app
            .save_request_service(request_action(ctx), request_actor(ctx), &input.into())
            .await
            .map(|()| true)
            .map_err(plain)
    }

    async fn remove_request_service(
        &self,
        ctx: &Context<'_>,
        kind: RequestKindType,
    ) -> Result<bool> {
        blocking(ctx, move |app, action, actor| {
            app.remove_request_service(&action, &actor, kind.into())
        })
        .await
        .map(|()| true)
    }
}

fn plain(error: impl std::fmt::Display) -> async_graphql::Error {
    async_graphql::Error::new(error.to_string())
}
