use std::sync::Arc;

use async_graphql::Context;
use parking_lot::Mutex;
use volt_server_core::App;
use volt_server_core::audit::model::ActionContext;
use volt_server_core::authz::model::ActorContext;
use volt_server_core::clients::model::AuthorizedClient;

#[derive(Clone)]
pub struct ApiContext {
    pub app: Arc<App>,
}

#[derive(Clone)]
pub struct RequestActor {
    pub actor: ActorContext,
}

#[derive(Clone)]
pub struct RequestAction {
    pub action: ActionContext,
}

#[derive(Clone, Copy, Default)]
pub struct RequestMetadata {
    pub is_https: bool,
}

/// Client-authorization facts about the current request, established by the HTTP
/// layer before GraphQL runs.
#[derive(Clone, Default)]
pub struct RequestClient {
    /// The approved client behind this request, if it presented a valid token.
    pub client: Option<AuthorizedClient>,
    /// The raw client token the request carried (header or cookie), if any.
    pub presented_token: Option<String>,
    /// Socket peer address, recorded on authorization requests.
    pub remote_address: Option<String>,
    /// Loopback peer without proxy forwarding headers.
    pub request_is_local: bool,
}

#[derive(Clone, Default)]
pub struct RequestCookies {
    cookies: Arc<Vec<(String, String)>>,
}

impl RequestCookies {
    pub fn new(cookies: Vec<(String, String)>) -> Self {
        Self {
            cookies: Arc::new(cookies),
        }
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.cookies
            .iter()
            .find(|(cookie_name, _)| cookie_name == name)
            .map(|(_, value)| value.as_str())
    }
}

#[derive(Clone, Default)]
pub struct ResponseCookies {
    cookies: Arc<Mutex<Vec<String>>>,
}

impl ResponseCookies {
    pub fn push(&self, cookie: String) {
        self.cookies.lock().push(cookie);
    }

    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.cookies.lock())
    }
}

pub fn app_context<'a>(ctx: &'a Context<'a>) -> &'a ApiContext {
    ctx.data_unchecked::<ApiContext>()
}

pub fn request_actor<'a>(ctx: &'a Context<'a>) -> &'a ActorContext {
    &ctx.data_unchecked::<RequestActor>().actor
}

pub fn request_action<'a>(ctx: &'a Context<'a>) -> &'a ActionContext {
    &ctx.data_unchecked::<RequestAction>().action
}

pub fn request_metadata<'a>(ctx: &'a Context<'a>) -> &'a RequestMetadata {
    ctx.data_unchecked::<RequestMetadata>()
}

pub fn request_client<'a>(ctx: &'a Context<'a>) -> &'a RequestClient {
    ctx.data_unchecked::<RequestClient>()
}

pub fn request_cookies<'a>(ctx: &'a Context<'a>) -> &'a RequestCookies {
    ctx.data_unchecked::<RequestCookies>()
}

pub fn response_cookies<'a>(ctx: &'a Context<'a>) -> &'a ResponseCookies {
    ctx.data_unchecked::<ResponseCookies>()
}
