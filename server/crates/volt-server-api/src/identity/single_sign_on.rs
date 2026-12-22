use async_graphql::{Context, Enum, InputObject, Object, Result, SimpleObject};
use volt_server_core::app::single_sign_on::{MySingleSignOn, SignOnOutcome, SignOnReturn};
use volt_server_core::identity::model::DeviceRegistration;
use volt_server_core::single_sign_on::{NewPeople, Provider, ProviderInput, Started, Usage};

use super::mutation::{
    push_browser_session_cookies, registered_client_device_id, to_graphql_error,
};
use super::types::DeviceRegistrationInput;
use crate::context::{
    app_context, request_action, request_actor, request_client, request_cookies, request_metadata,
    response_cookies,
};

/// Ties a trip to the provider to the browser that started it.
const BROWSER_COOKIE_NAME: &str = "volt_single_sign_on";
const BROWSER_COOKIE_MAX_AGE_SECS: u32 = 10 * 60;

/// Who gets an account by signing in with the provider for the first time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
#[graphql(name = "SingleSignOnNewPeople")]
pub enum NewPeopleType {
    Nobody,
    /// The email addresses and domains in `allowedEmails`.
    Listed,
    /// Everybody the provider lets in.
    Anyone,
}

/// The provider as the sign-in page shows it.
#[derive(Debug, Clone, SimpleObject)]
#[graphql(name = "SingleSignOn")]
pub struct SingleSignOnType {
    name: String,
    /// The addresses of this server that the provider sends people back to.
    addresses: Vec<String>,
}

impl From<Provider> for SingleSignOnType {
    fn from(provider: Provider) -> Self {
        Self {
            name: provider.name,
            addresses: provider.addresses,
        }
    }
}

/// The signed-in person's own connection.
#[derive(Debug, Clone, SimpleObject)]
#[graphql(name = "MySingleSignOn")]
pub struct MySingleSignOnType {
    /// Null while the owner has it turned off.
    provider: Option<SingleSignOnType>,
    /// The provider account that is connected, as its owner would recognise it.
    connected_as: Option<String>,
    /// False for people who joined through the provider and never set a password.
    has_password: bool,
}

impl From<MySingleSignOn> for MySingleSignOnType {
    fn from(mine: MySingleSignOn) -> Self {
        Self {
            provider: mine.provider.map(Into::into),
            connected_as: mine.account.map(|account| account.label),
            has_password: mine.has_password,
        }
    }
}

/// The owner's setup. The client secret is never sent back.
#[derive(Debug, Clone, SimpleObject)]
#[graphql(name = "SingleSignOnSettings")]
pub struct SingleSignOnSettingsType {
    enabled: bool,
    name: String,
    issuer: String,
    client_id: String,
    has_client_secret: bool,
    allow_home_network: bool,
    addresses: Vec<String>,
    new_people: NewPeopleType,
    allowed_emails: Vec<String>,
    all_libraries: bool,
    library_ids: Vec<String>,
    connected_accounts: i64,
    /// Connected people who have no password to fall back on.
    accounts_without_password: i64,
}

impl From<(Provider, Usage)> for SingleSignOnSettingsType {
    fn from((provider, usage): (Provider, Usage)) -> Self {
        Self {
            enabled: provider.enabled,
            name: provider.name,
            issuer: provider.issuer,
            client_id: provider.client_id,
            has_client_secret: provider.client_secret.is_some(),
            allow_home_network: provider.allow_home_network,
            addresses: provider.addresses,
            new_people: match provider.new_people {
                NewPeople::Nobody => NewPeopleType::Nobody,
                NewPeople::Listed => NewPeopleType::Listed,
                NewPeople::Anyone => NewPeopleType::Anyone,
            },
            allowed_emails: provider.allowed_emails,
            all_libraries: provider.all_libraries,
            library_ids: provider.library_ids,
            connected_accounts: usage.connected,
            accounts_without_password: usage.without_password,
        }
    }
}

#[derive(Clone, InputObject)]
#[graphql(name = "SingleSignOnInput")]
pub struct SingleSignOnInput {
    pub enabled: bool,
    pub name: String,
    pub issuer: String,
    pub client_id: String,
    /// Leave it out to keep the stored one. An empty one removes it.
    pub client_secret: Option<String>,
    /// The provider is a device at home, not a service on the internet.
    #[graphql(default)]
    pub allow_home_network: bool,
    pub addresses: Vec<String>,
    pub new_people: NewPeopleType,
    #[graphql(default)]
    pub allowed_emails: Vec<String>,
    #[graphql(default = true)]
    pub all_libraries: bool,
    #[graphql(default)]
    pub library_ids: Vec<String>,
}

impl From<SingleSignOnInput> for ProviderInput {
    fn from(input: SingleSignOnInput) -> Self {
        Self {
            enabled: input.enabled,
            name: input.name,
            issuer: input.issuer,
            client_id: input.client_id,
            client_secret: input.client_secret,
            allow_home_network: input.allow_home_network,
            addresses: input.addresses,
            new_people: match input.new_people {
                NewPeopleType::Nobody => NewPeople::Nobody,
                NewPeopleType::Listed => NewPeople::Listed,
                NewPeopleType::Anyone => NewPeople::Anyone,
            },
            allowed_emails: input.allowed_emails,
            all_libraries: input.all_libraries,
            library_ids: input.library_ids,
        }
    }
}

#[derive(Clone, InputObject)]
#[graphql(name = "FinishSingleSignOnInput")]
pub struct FinishSingleSignOnInput {
    pub state: String,
    pub code: String,
    /// The provider's `iss`, when it sent one.
    pub issuer: Option<String>,
    pub device: DeviceRegistrationInput,
    pub pin: Option<String>,
    pub two_factor_code: Option<String>,
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(name = "FinishedSingleSignOn")]
pub struct FinishedSingleSignOnType {
    /// The account that is now signed in, or null when the signed-in account was connected.
    user_id: Option<String>,
}

#[derive(Default)]
pub struct SingleSignOnQuery;

#[Object]
impl SingleSignOnQuery {
    /// The other way to sign in, or null when there is only the password.
    async fn single_sign_on(&self, ctx: &Context<'_>) -> Result<Option<SingleSignOnType>> {
        let provider = app_context(ctx)
            .app
            .single_sign_on()
            .map_err(to_graphql_error)?;
        Ok(provider.map(Into::into))
    }

    async fn my_single_sign_on(&self, ctx: &Context<'_>) -> Result<MySingleSignOnType> {
        app_context(ctx)
            .app
            .my_single_sign_on(request_actor(ctx))
            .map(Into::into)
            .map_err(to_graphql_error)
    }

    /// Null until it is set up. Owner only.
    async fn single_sign_on_settings(
        &self,
        ctx: &Context<'_>,
    ) -> Result<Option<SingleSignOnSettingsType>> {
        app_context(ctx)
            .app
            .single_sign_on_settings(request_actor(ctx))
            .map(|settings| settings.map(Into::into))
            .map_err(to_graphql_error)
    }
}

#[derive(Default)]
pub struct SingleSignOnMutation;

#[Object]
impl SingleSignOnMutation {
    /// Checks the setup with the provider, then saves it. Turning it off always works.
    /// Owner only.
    async fn set_single_sign_on(
        &self,
        ctx: &Context<'_>,
        input: SingleSignOnInput,
    ) -> Result<bool> {
        app_context(ctx)
            .app
            .set_single_sign_on(request_action(ctx), request_actor(ctx), input.into())
            .await
            .map(|()| true)
            .map_err(to_graphql_error)
    }

    /// Forgets the provider and everybody's connection to it. Owner only.
    async fn remove_single_sign_on(&self, ctx: &Context<'_>) -> Result<bool> {
        app_context(ctx)
            .app
            .remove_single_sign_on(request_action(ctx), request_actor(ctx))
            .map(|()| true)
            .map_err(to_graphql_error)
    }

    /// Returns the page at the provider to send this browser to. `address` is the
    /// server's address as the browser has it open.
    async fn start_single_sign_on(&self, ctx: &Context<'_>, address: String) -> Result<String> {
        let started = app_context(ctx)
            .app
            .start_single_sign_on(&device_key(ctx), &address, browser_secret(ctx))
            .await
            .map_err(to_graphql_error)?;
        Ok(leave(ctx, started))
    }

    /// The same trip for connecting the signed-in account.
    async fn start_single_sign_on_connection(
        &self,
        ctx: &Context<'_>,
        current_password: String,
        address: String,
    ) -> Result<String> {
        let started = app_context(ctx)
            .app
            .start_single_sign_on_connection(
                request_actor(ctx),
                &current_password,
                &device_key(ctx),
                &address,
                browser_secret(ctx),
            )
            .await
            .map_err(to_graphql_error)?;
        Ok(leave(ctx, started))
    }

    /// Finishes either trip with what the provider sent back. When it asks for a PIN or
    /// a two-step code, call it again with the same `state` and that added.
    async fn finish_single_sign_on(
        &self,
        ctx: &Context<'_>,
        input: FinishSingleSignOnInput,
    ) -> Result<FinishedSingleSignOnType> {
        let outcome = app_context(ctx)
            .app
            .finish_single_sign_on(
                request_action(ctx),
                request_actor(ctx),
                SignOnReturn {
                    state: input.state,
                    code: input.code,
                    issuer: input.issuer,
                    browser: browser_secret(ctx).map(str::to_string),
                    device: DeviceRegistration {
                        client_device_id: registered_client_device_id(
                            ctx,
                            input.device.client_device_id,
                        ),
                        name: input.device.name,
                        platform: input.device.platform,
                    },
                    pin: input.pin,
                    two_factor_code: input.two_factor_code,
                    request_is_remote: request_actor(ctx).request_is_remote,
                },
            )
            .await
            .map_err(to_graphql_error)?;
        Ok(FinishedSingleSignOnType {
            user_id: match outcome {
                SignOnOutcome::Connected => None,
                SignOnOutcome::SignedIn(payload) => {
                    push_browser_session_cookies(ctx, &payload, None);
                    Some(payload.viewer.profile.id.to_string())
                }
            },
        })
    }

    /// Removes the signed-in account's connection. False when there was none.
    async fn disconnect_my_single_sign_on(
        &self,
        ctx: &Context<'_>,
        current_password: String,
    ) -> Result<bool> {
        app_context(ctx)
            .app
            .disconnect_my_single_sign_on(
                request_action(ctx),
                request_actor(ctx),
                &current_password,
            )
            .map_err(to_graphql_error)
    }

    /// Admin: removes somebody else's connection. False when there was none.
    async fn disconnect_user_single_sign_on(
        &self,
        ctx: &Context<'_>,
        user_id: String,
    ) -> Result<bool> {
        app_context(ctx)
            .app
            .disconnect_user_single_sign_on(
                request_action(ctx),
                request_actor(ctx),
                user_id.trim().parse().map_err(to_graphql_error)?,
            )
            .map_err(to_graphql_error)
    }
}

fn device_key(ctx: &Context<'_>) -> String {
    request_client(ctx)
        .client
        .as_ref()
        .map(|client| client.client_device_id.clone())
        .unwrap_or_default()
}

fn browser_secret<'a>(ctx: &'a Context<'a>) -> Option<&'a str> {
    request_cookies(ctx).get(BROWSER_COOKIE_NAME)
}

/// The page that comes back asks for the result itself, so this cookie never has to
/// travel with a request that another site started.
fn leave(ctx: &Context<'_>, started: Started) -> String {
    let secure = if request_metadata(ctx).is_https {
        "; Secure"
    } else {
        ""
    };
    response_cookies(ctx).push(format!(
        "{BROWSER_COOKIE_NAME}={}; HttpOnly; SameSite=Strict; Path=/; Max-Age={BROWSER_COOKIE_MAX_AGE_SECS}{secure}",
        started.browser
    ));
    started.url
}
