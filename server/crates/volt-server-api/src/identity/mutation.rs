use std::str::FromStr;

use anyhow::Error as AnyhowError;
use async_graphql::{Context, ErrorExtensions, Object};
use volt_model::identity::ids::SessionId;
use volt_model::identity::ids::UserId;
use volt_model::identity::policy::UserPolicy;
use volt_server_core::authz::model::AuthorizationError;
use volt_server_core::clients::model::ClientAuthorizationError;
use volt_server_core::identity::service::library_access::UserLibraryAccess;
use volt_server_core::identity::model::{
    AccountValidationError, AdminGuardError, CreateAccountCommand, CreateUserCommand,
    IdentityAuthError, REFRESH_TOKEN_TTL_MS,
};

use crate::context::{
    app_context, request_action, request_actor, request_cookies, request_metadata, response_cookies, RequestClient,
};
use crate::identity::types::{
    AssignableRoleType, BootstrapOwnerInput, BrowserSessionPayloadType, ChangeMyPasswordInput,
    CreateAccountInput, CreateUserInput,
    RefreshSessionInput, SessionAuthenticationPayloadType, SetUserPasswordInput,
    SetUserPolicyInput, SignInInput, UserType,
};
use volt_model::identity::session::SessionAuthenticationPayload;
use volt_server_core::identity::model::{DeviceRegistration, RefreshSessionCommand, SignInCommand};

// Session ownership follows the authenticated install, not a caller-supplied
// device label. Otherwise revoking that install could leave its sessions alive.
pub(crate) fn registered_client_device_id(ctx: &Context<'_>, submitted: String) -> String {
    ctx.data_opt::<RequestClient>()
        .and_then(|request| request.client.as_ref())
        .map_or(submitted, |client| client.client_device_id.clone())
}

const BROWSER_REFRESH_COOKIE_NAME: &str = "volt_refresh_token";

#[derive(Default)]
pub struct IdentityMutation;

#[Object]
impl IdentityMutation {
    async fn begin_authenticator(&self,ctx:&Context<'_>,current_password:String)->async_graphql::Result<async_graphql::Json<serde_json::Value>> {
        let setup=app_context(ctx).app.begin_authenticator(request_actor(ctx),&current_password).map_err(to_graphql_error)?;
        Ok(async_graphql::Json(serde_json::to_value(setup).map_err(to_graphql_error)?))
    }
    async fn confirm_authenticator(&self,ctx:&Context<'_>,current_password:String,code:String)->async_graphql::Result<bool>{
        app_context(ctx).app.confirm_authenticator_with_action(request_action(ctx),request_actor(ctx),&current_password,code).map_err(to_graphql_error)?;Ok(true)
    }
    async fn disable_authenticator(&self,ctx:&Context<'_>,current_password:String,code:String)->async_graphql::Result<bool>{
        app_context(ctx).app.disable_authenticator_with_action(request_action(ctx),request_actor(ctx),&current_password,code).map_err(to_graphql_error)?;Ok(true)
    }
    /// Turns two-step verification off for someone who lost their authenticator and
    /// recovery codes. False when it was not on.
    async fn reset_authenticator(
        &self,
        ctx: &Context<'_>,
        user_id: String,
    ) -> async_graphql::Result<bool> {
        app_context(ctx)
            .app
            .reset_authenticator_with_action(
                request_action(ctx),
                request_actor(ctx),
                UserId::from_str(user_id.trim()).map_err(to_graphql_error)?,
            )
            .map_err(to_graphql_error)
    }

    /// Sets the signed-in account's own PIN, or removes it when `newPin` is null.
    async fn set_my_pin(
        &self,
        ctx: &Context<'_>,
        current_password: String,
        new_pin: Option<String>,
    ) -> async_graphql::Result<crate::identity::types::AccountProfileSettingsType> {
        use volt_server_core::identity::profile::PinChange;
        app_context(ctx)
            .app
            .set_my_pin_with_action(
                request_action(ctx),
                request_actor(ctx),
                &current_password,
                new_pin.map_or(PinChange::Remove, PinChange::Set),
            )
            .map(Into::into)
            .map_err(to_graphql_error)
    }
    async fn set_account_profile(&self,ctx:&Context<'_>,input:crate::identity::types::SetAccountProfileInput)->async_graphql::Result<crate::identity::types::AccountProfileSettingsType> {
        use volt_server_core::identity::profile::PinChange;
        if input.remove_pin==Some(true) && input.new_pin.is_some() {return Err(async_graphql::Error::new("Choose either a new PIN or Remove PIN."));}
        let pin=if input.remove_pin==Some(true) {PinChange::Remove} else if let Some(pin)=input.new_pin {PinChange::Set(pin)} else {PinChange::Keep};
        if input.max_uk_age.is_some() && input.hide_unrated.is_none() { return Err(async_graphql::Error::new("Include the unrated preference with the certification limit.")); }
        let maximum = input.max_uk_age.map(u8::try_from).transpose().map_err(to_graphql_error)?;
        let rule = input.hide_unrated.map(|hide_unrated| volt_server_core::identity::profile::ViewingRule { maximum, hide_unrated });
        app_context(ctx).app.set_account_viewing_with_action(request_action(ctx),request_actor(ctx),input.user_id.parse().map_err(to_graphql_error)?,input.age_group.into(),pin,rule).map(Into::into).map_err(to_graphql_error)
    }
    async fn lock_profile(&self,ctx:&Context<'_>)->async_graphql::Result<bool> {
        app_context(ctx).app.lock_account_profile(request_actor(ctx)).map_err(to_graphql_error)
    }

    async fn sign_in(
        &self,
        ctx: &Context<'_>,
        input: SignInInput,
    ) -> async_graphql::Result<SessionAuthenticationPayloadType> {
        let api = app_context(ctx);
        api.app
            .sign_in_with_factors(
                request_action(ctx),
                SignInCommand {
                    username: input.username,
                    password: input.password,
                    device: DeviceRegistration {
                        client_device_id: registered_client_device_id(ctx, input.device.client_device_id),
                        name: input.device.name,
                        platform: input.device.platform,
                    },
                    request_is_remote: request_actor(ctx).request_is_remote,
                },
                input.pin.as_deref(),
                input.two_factor_code.as_deref(),
            )
            .map(SessionAuthenticationPayloadType::from)
            .map_err(to_graphql_error)
    }

    async fn sign_in_browser(
        &self,
        ctx: &Context<'_>,
        input: SignInInput,
    ) -> async_graphql::Result<BrowserSessionPayloadType> {
        let api = app_context(ctx);
        let payload = api
            .app
            .sign_in_with_factors(
                request_action(ctx),
                SignInCommand {
                    username: input.username,
                    password: input.password,
                    device: DeviceRegistration {
                        client_device_id: registered_client_device_id(ctx, input.device.client_device_id),
                        name: input.device.name,
                        platform: input.device.platform,
                    },
                    request_is_remote: request_actor(ctx).request_is_remote,
                },
                input.pin.as_deref(),
                input.two_factor_code.as_deref(),
            )
            .map_err(to_graphql_error)?;
        push_browser_session_cookies(ctx, &payload, None);
        Ok(BrowserSessionPayloadType::from(payload))
    }

    /// Signs this browser in with a Quick Connect request that a signed-in user
    /// approved (QR / code pairing on TVs) and sets the browser session cookies.
    async fn sign_in_browser_with_quick_connect(
        &self,
        ctx: &Context<'_>,
        secret: String,
        device: crate::identity::types::DeviceRegistrationInput,
    ) -> async_graphql::Result<BrowserSessionPayloadType> {
        let payload = quick_connect_session(ctx, &secret, device)?;
        push_browser_session_cookies(ctx, &payload, None);
        Ok(BrowserSessionPayloadType::from(payload))
    }

    /// The same exchange for native apps, which keep their own refresh token.
    async fn sign_in_with_quick_connect(
        &self,
        ctx: &Context<'_>,
        secret: String,
        device: crate::identity::types::DeviceRegistrationInput,
    ) -> async_graphql::Result<SessionAuthenticationPayloadType> {
        quick_connect_session(ctx, &secret, device).map(SessionAuthenticationPayloadType::from)
    }

    async fn bootstrap_owner_browser(
        &self,
        ctx: &Context<'_>,
        input: BootstrapOwnerInput,
    ) -> async_graphql::Result<BrowserSessionPayloadType> {
        let payload = bootstrap_owner_session(ctx, input).await?;
        push_browser_session_cookies(ctx, &payload, None);
        Ok(BrowserSessionPayloadType::from(payload))
    }

    async fn bootstrap_owner(
        &self,
        ctx: &Context<'_>,
        input: BootstrapOwnerInput,
    ) -> async_graphql::Result<SessionAuthenticationPayloadType> {
        bootstrap_owner_session(ctx, input)
            .await
            .map(SessionAuthenticationPayloadType::from)
    }

    async fn refresh_session(
        &self,
        ctx: &Context<'_>,
        input: RefreshSessionInput,
    ) -> async_graphql::Result<SessionAuthenticationPayloadType> {
        let api = app_context(ctx);
        api.app
            .refresh_session_with_pin_with_action(
                request_action(ctx),
                RefreshSessionCommand {
                    refresh_token: input.refresh_token,
                    request_is_remote: request_actor(ctx).request_is_remote,
                },
                input.pin.as_deref(),
            )
            .map(SessionAuthenticationPayloadType::from)
            .map_err(to_graphql_error)
    }

    /// Refreshes a browser session from its HttpOnly cookie. With `userId`, the
    /// per-account cookie `volt_refresh_token.<userId>` is used, so several accounts
    /// can stay signed in on one browser; without it, the legacy single cookie.
    async fn refresh_browser_session(
        &self,
        ctx: &Context<'_>,
        user_id: Option<String>,
        pin: Option<String>,
    ) -> async_graphql::Result<BrowserSessionPayloadType> {
        let api = app_context(ctx);
        let cookie_name = match user_id.as_deref() {
            Some(user_id) => account_refresh_cookie_name(
                UserId::from_str(user_id.trim()).map_err(to_graphql_error)?,
            ),
            None => BROWSER_REFRESH_COOKIE_NAME.to_string(),
        };
        let refresh_token = request_cookies(ctx)
            .get(&cookie_name)
            .ok_or_else(|| {
                auth_graphql_error("browser refresh cookie is missing", "UNAUTHENTICATED")
            })?
            .to_string();
        let payload = api
            .app
            .refresh_session_with_pin_with_action(
                request_action(ctx),
                RefreshSessionCommand {
                    refresh_token: refresh_token.clone(),
                    request_is_remote: request_actor(ctx).request_is_remote,
                },
                pin.as_deref(),
            )
            .map_err(to_graphql_error)?;
        push_browser_session_cookies(ctx, &payload, Some(&refresh_token));
        Ok(BrowserSessionPayloadType::from(payload))
    }

    async fn sign_out(
        &self,
        ctx: &Context<'_>,
        session_id: Option<String>,
    ) -> async_graphql::Result<bool> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let parsed_session = session_id
            .map(|session_id| SessionId::from_str(&session_id))
            .transpose()
            .map_err(to_graphql_error)?;
        api.app
            .sign_out_with_action(request_action(ctx), actor, parsed_session)
            .map_err(to_graphql_error)
    }

    async fn sign_out_browser(
        &self,
        ctx: &Context<'_>,
        session_id: Option<String>,
    ) -> async_graphql::Result<bool> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let parsed_session = session_id
            .map(|session_id| SessionId::from_str(&session_id))
            .transpose()
            .map_err(to_graphql_error)?;
        let signs_out_current_session =
            parsed_session.is_none() || parsed_session == actor.session_id();
        let signed_out_user = actor.user_id();
        let result = api
            .app
            .sign_out_with_action(request_action(ctx), actor, parsed_session)
            .map_err(to_graphql_error)?;
        let is_https = request_metadata(ctx).is_https;
        response_cookies(ctx).push(clear_refresh_cookie(BROWSER_REFRESH_COOKIE_NAME, is_https));
        if signs_out_current_session && let Some(user_id) = signed_out_user {
            response_cookies(ctx).push(clear_refresh_cookie(
                &account_refresh_cookie_name(user_id),
                is_https,
            ));
        }
        Ok(result)
    }

    /// Signs a saved account out of this browser using its own HttpOnly cookie. The
    /// account in use stays as it is, and an account locked with a PIN stays locked.
    async fn sign_out_saved_account(
        &self,
        ctx: &Context<'_>,
        user_id: String,
    ) -> async_graphql::Result<bool> {
        let user_id = UserId::from_str(user_id.trim()).map_err(to_graphql_error)?;
        let cookie_name = account_refresh_cookie_name(user_id);
        let cookies = request_cookies(ctx);
        let Some(refresh_token) = cookies.get(&cookie_name) else {
            return Ok(false);
        };
        let ended = app_context(ctx)
            .app
            .sign_out_saved_session_with_action(
                request_action(ctx),
                request_actor(ctx),
                user_id,
                refresh_token,
            )
            .map_err(to_graphql_error)?;
        let is_https = request_metadata(ctx).is_https;
        if cookies.get(BROWSER_REFRESH_COOKIE_NAME) == Some(refresh_token) {
            response_cookies(ctx).push(clear_refresh_cookie(BROWSER_REFRESH_COOKIE_NAME, is_https));
        }
        response_cookies(ctx).push(clear_refresh_cookie(&cookie_name, is_https));
        Ok(ended)
    }

    /// Self-service account creation (only when the owner allows it). Returns a
    /// signed-in session for the new, non-admin account.
    async fn create_account(
        &self,
        ctx: &Context<'_>,
        input: CreateAccountInput,
    ) -> async_graphql::Result<SessionAuthenticationPayloadType> {
        create_account_session(ctx, input)
            .map(SessionAuthenticationPayloadType::from)
    }

    async fn create_account_browser(
        &self,
        ctx: &Context<'_>,
        input: CreateAccountInput,
    ) -> async_graphql::Result<BrowserSessionPayloadType> {
        let payload = create_account_session(ctx, input)?;
        push_browser_session_cookies(ctx, &payload, None);
        Ok(BrowserSessionPayloadType::from(payload))
    }

    async fn set_user_display_name(
        &self,
        ctx: &Context<'_>,
        user_id: String,
        display_name: String,
    ) -> async_graphql::Result<UserType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        api.app
            .set_user_display_name_with_action(
                request_action(ctx),
                actor,
                UserId::from_str(&user_id).map_err(to_graphql_error)?,
                &display_name,
            )
            .map(UserType::from)
            .map_err(to_graphql_error)
    }

    /// Admin: creates an account. Returns the new user; the caller stays signed in.
    async fn create_user(
        &self,
        ctx: &Context<'_>,
        input: CreateUserInput,
    ) -> async_graphql::Result<UserType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let is_admin = input.role == Some(AssignableRoleType::Admin);
        let access = match input.library_access {
            Some(access) => access.parse()?,
            None => UserLibraryAccess::All,
        };
        // Checked first, so a stale choice never leaves a half-made account behind.
        api.app
            .validate_library_selection(&access)
            .map_err(to_graphql_error)?;
        let user = api
            .app
            .create_user_as_with_action(
                request_action(ctx),
                actor,
                CreateUserCommand {
                    username: input.username,
                    display_name: input.display_name,
                    password: input.password,
                    role: input.role.unwrap_or(AssignableRoleType::User).into(),
                },
            )
            .map_err(to_graphql_error)?;
        if !is_admin {
            api.app
                .set_user_library_access_with_action(
                    request_action(ctx),
                    actor,
                    user.profile.id,
                    access,
                )
                .map_err(to_graphql_error)?;
        }
        Ok(UserType::from(user))
    }

    async fn set_user_role(
        &self,
        ctx: &Context<'_>,
        user_id: String,
        role: AssignableRoleType,
    ) -> async_graphql::Result<UserType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        api.app
            .set_user_role_with_action(
                request_action(ctx),
                actor,
                UserId::from_str(&user_id).map_err(to_graphql_error)?,
                role.into(),
            )
            .map(UserType::from)
            .map_err(to_graphql_error)
    }

    async fn set_user_disabled(
        &self,
        ctx: &Context<'_>,
        user_id: String,
        disabled: bool,
    ) -> async_graphql::Result<UserType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        api.app
            .set_user_disabled_with_action(
                request_action(ctx),
                actor,
                UserId::from_str(&user_id).map_err(to_graphql_error)?,
                disabled,
            )
            .map(UserType::from)
            .map_err(to_graphql_error)
    }

    async fn set_user_policy(
        &self,
        ctx: &Context<'_>,
        input: SetUserPolicyInput,
    ) -> async_graphql::Result<UserType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let max_active_sessions = input
            .max_active_sessions
            .map(u32::try_from)
            .transpose()
            .map_err(|_| async_graphql::Error::new("maxActiveSessions must be non-negative"))?;
        api.app
            .set_user_policy_with_action(
                request_action(ctx),
                actor,
                UserId::from_str(&input.user_id).map_err(to_graphql_error)?,
                UserPolicy {
                    remote_access_allowed: input.remote_access_allowed,
                    playback_allowed: input.playback_allowed,
                    download_allowed: input.download_allowed,
                    transcoding_allowed: input.transcoding_allowed,
                    max_active_sessions,
                },
            )
            .map(UserType::from)
            .map_err(to_graphql_error)
    }

    async fn change_my_password(
        &self,
        ctx: &Context<'_>,
        input: ChangeMyPasswordInput,
    ) -> async_graphql::Result<SessionAuthenticationPayloadType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let payload = api
            .app
            .change_my_password_with_action(
                request_action(ctx),
                actor,
                &input.current_password,
                &input.new_password,
            )
            .map_err(to_graphql_error)?;
        let is_https = request_metadata(ctx).is_https;
        if request_cookies(ctx)
            .get(BROWSER_REFRESH_COOKIE_NAME)
            .is_some()
        {
            response_cookies(ctx).push(refresh_cookie(
                BROWSER_REFRESH_COOKIE_NAME,
                &payload.refresh_token,
                is_https,
            ));
        }
        let account_cookie = account_refresh_cookie_name(payload.viewer.profile.id);
        if request_cookies(ctx).get(&account_cookie).is_some() {
            response_cookies(ctx).push(refresh_cookie(
                &account_cookie,
                &payload.refresh_token,
                is_https,
            ));
        }
        Ok(SessionAuthenticationPayloadType::from(payload))
    }

    async fn complete_required_password_change(&self, ctx: &Context<'_>, username: String, current_password: String, new_password: String, authenticator_code: Option<String>) -> async_graphql::Result<bool> {
        app_context(ctx).app.complete_required_password_change(request_action(ctx), &username, &current_password, &new_password, authenticator_code, request_actor(ctx).request_is_remote).map_err(to_graphql_error)
    }

    async fn set_user_password(
        &self,
        ctx: &Context<'_>,
        input: SetUserPasswordInput,
    ) -> async_graphql::Result<bool> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        api.app
            .reset_password_with_action(
                request_action(ctx),
                actor,
                UserId::from_str(&input.user_id).map_err(to_graphql_error)?,
                &input.new_password,
                input.require_password_change.unwrap_or(false),
            )
            .map_err(to_graphql_error)
    }

    async fn revoke_user_sessions(
        &self,
        ctx: &Context<'_>,
        user_id: String,
    ) -> async_graphql::Result<i32> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        api.app
            .revoke_user_sessions_with_action(
                request_action(ctx),
                actor,
                UserId::from_str(&user_id).map_err(to_graphql_error)?,
            )
            .map(|count| count as i32)
            .map_err(to_graphql_error)
    }

    async fn transfer_ownership(
        &self,
        ctx: &Context<'_>,
        recipient_id: String,
        current_password: String,
    ) -> async_graphql::Result<bool> {
        app_context(ctx)
            .app
            .transfer_ownership_with_action(
                request_action(ctx),
                request_actor(ctx),
                UserId::from_str(&recipient_id).map_err(to_graphql_error)?,
                &current_password,
            )
            .map_err(to_graphql_error)
    }

    async fn rotate_server_credentials(
        &self,
        ctx: &Context<'_>,
        current_password: String,
    ) -> async_graphql::Result<bool> {
        app_context(ctx)
            .app
            .rotate_server_credentials_with_action(
                request_action(ctx),
                request_actor(ctx),
                &current_password,
            )
            .map_err(to_graphql_error)
    }

    async fn rotate_jwt_signing_key(&self, ctx: &Context<'_>) -> async_graphql::Result<bool> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        api.app
            .rotate_jwt_signing_key_with_action(request_action(ctx), actor)
            .map_err(to_graphql_error)
    }
}

async fn bootstrap_owner_session(
    ctx: &Context<'_>,
    input: BootstrapOwnerInput,
) -> async_graphql::Result<SessionAuthenticationPayload> {
    let api = app_context(ctx);
    if !api
        .app
        .owner_bootstrap_allowed()
        .map_err(to_graphql_error)?
    {
        return Err(auth_graphql_error(
            "owner bootstrap is no longer available",
            "FORBIDDEN",
        ));
    }
    if request_action(ctx).request_is_remote {
        return Err(auth_graphql_error(
            "create the server owner from the server computer itself",
            "FORBIDDEN",
        ));
    }

    api.app
        .bootstrap_owner_with_action(
            request_action(ctx),
            &input.username,
            &input.display_name,
            &input.password,
        )
        .map_err(to_graphql_error)?;

    api.app
        .sign_in_with_action(
            request_action(ctx),
            SignInCommand {
                username: input.username,
                password: input.password,
                device: DeviceRegistration {
                    client_device_id: registered_client_device_id(ctx, input.device.client_device_id),
                    name: input.device.name,
                    platform: input.device.platform,
                },
                request_is_remote: request_actor(ctx).request_is_remote,
            },
        )
        .map_err(to_graphql_error)
}

/// Turns an approved Quick Connect request into a session. A secret works once.
fn quick_connect_session(
    ctx: &Context<'_>,
    secret: &str,
    device: crate::identity::types::DeviceRegistrationInput,
) -> async_graphql::Result<SessionAuthenticationPayload> {
    let registry = ctx.data_unchecked::<std::sync::Arc<crate::quick_connect_compat::QuickConnectRegistry>>();
    let user_id = registry
        .take_approved_user(secret.trim())
        .ok_or_else(|| async_graphql::Error::new("This sign-in code is not approved yet or has expired."))?;
    let api = app_context(ctx);
    api.app
        .sign_in_approved_device(
            request_action(ctx),
            user_id,
            DeviceRegistration {
                client_device_id: registered_client_device_id(ctx, device.client_device_id),
                name: device.name,
                platform: device.platform,
            },
            request_actor(ctx).request_is_remote,
        )
        .map_err(to_graphql_error)
}

pub(crate) fn to_graphql_error(error: impl Into<AnyhowError>) -> async_graphql::Error {
    let error = error.into();
    let graphql_error = async_graphql::Error::new(error.to_string());
    match graphql_error_code(&error) {
        Some(code) => graphql_error.extend_with(|_, extensions| extensions.set("code", code)),
        None => graphql_error,
    }
}

fn graphql_error_code(error: &AnyhowError) -> Option<&'static str> {
    if error.is::<volt_server_core::identity::service::PasswordChangeRequired>() { return Some("PASSWORD_CHANGE_REQUIRED"); }
    if let Some(error)=error.downcast_ref::<volt_server_core::identity::service::authenticator::FactorError>() {return Some(error.code());}
    if let Some(error)=error.downcast_ref::<volt_server_core::identity::profile::ProfileError>() {return Some(error.code());}
    if let Some(error) = error.downcast_ref::<IdentityAuthError>() {
        return match error {
            IdentityAuthError::InvalidCredentials
            | IdentityAuthError::InvalidRefreshToken
            | IdentityAuthError::RefreshTokenRevokedOrExpired
            | IdentityAuthError::SessionRefreshWindowExpired
            | IdentityAuthError::SessionRevoked
            | IdentityAuthError::UserDisabled
            | IdentityAuthError::RemoteAccessDenied
            | IdentityAuthError::MaxActiveSessionsExceeded
            | IdentityAuthError::AccessTokenNoLongerValid => Some("UNAUTHENTICATED"),
        };
    }

    if let Some(error) = error.downcast_ref::<AccountValidationError>() {
        return Some(error.code());
    }

    if let Some(error) = error.downcast_ref::<AdminGuardError>() {
        return Some(error.code());
    }

    if let Some(error) = error.downcast_ref::<ClientAuthorizationError>() {
        return Some(match error {
            ClientAuthorizationError::NotAuthorized => "CLIENT_NOT_AUTHORIZED",
            ClientAuthorizationError::NotFound => "NOT_FOUND",
            ClientAuthorizationError::InvalidTransition { .. } | ClientAuthorizationError::StateChanged => "CLIENT_STATE_CONFLICT",
            ClientAuthorizationError::MissingSelector
            | ClientAuthorizationError::InvalidClientDeviceId => "BAD_USER_INPUT",
        });
    }

    if let Some(error) = error.downcast_ref::<volt_server_core::identity::links::AccountLinkError>() {
        return Some(error.code());
    }

    if let Some(error) =
        error.downcast_ref::<volt_server_core::single_sign_on::SingleSignOnError>()
    {
        return Some(error.code());
    }

    match error.downcast_ref::<AuthorizationError>() {
        Some(AuthorizationError::Forbidden) => return Some("FORBIDDEN"),
        Some(AuthorizationError::AuthenticationRequired) => return Some("UNAUTHENTICATED"),
        Some(_) => return Some("FORBIDDEN"),
        None => {}
    }

    None
}

fn auth_graphql_error(message: impl Into<String>, code: &'static str) -> async_graphql::Error {
    async_graphql::Error::new(message.into())
        .extend_with(|_, extensions| extensions.set("code", code))
}

fn create_account_session(
    ctx: &Context<'_>,
    input: CreateAccountInput,
) -> async_graphql::Result<SessionAuthenticationPayload> {
    let api = app_context(ctx);
    api.app
        .create_account_with_action(
            request_action(ctx),
            CreateAccountCommand {
                username: input.username,
                display_name: input.display_name,
                password: input.password,
                device: DeviceRegistration {
                    client_device_id: registered_client_device_id(ctx, input.device.client_device_id),
                    name: input.device.name,
                    platform: input.device.platform,
                },
                request_is_remote: request_actor(ctx).request_is_remote,
            },
        )
        .map_err(to_graphql_error)
}

/// Per-account browser refresh cookie, so several accounts stay signed in.
pub(crate) fn account_refresh_cookie_name(user_id: UserId) -> String {
    format!("{BROWSER_REFRESH_COOKIE_NAME}.{user_id}")
}

/// Writes the refresh cookies for a new or refreshed browser session: the
/// per-account cookie always, and the legacy single cookie for sign-in or when the
/// legacy cookie held the token that was just rotated.
pub(crate) fn push_browser_session_cookies(
    ctx: &Context<'_>,
    payload: &SessionAuthenticationPayload,
    consumed_refresh_token: Option<&str>,
) {
    let is_https = request_metadata(ctx).is_https;
    let legacy_is_current = match consumed_refresh_token {
        None => true,
        Some(consumed) => request_cookies(ctx)
            .get(BROWSER_REFRESH_COOKIE_NAME)
            .is_some_and(|legacy| legacy == consumed),
    };
    if legacy_is_current {
        response_cookies(ctx).push(refresh_cookie(
            BROWSER_REFRESH_COOKIE_NAME,
            &payload.refresh_token,
            is_https,
        ));
    }
    response_cookies(ctx).push(refresh_cookie(
        &account_refresh_cookie_name(payload.viewer.profile.id),
        &payload.refresh_token,
        is_https,
    ));
}

/// Lives as long as the refresh token itself, so closing the browser does not
/// sign the viewer out of a session the server still honours.
fn refresh_cookie(name: &str, refresh_token: &str, is_https: bool) -> String {
    let secure = if is_https { "; Secure" } else { "" };
    let max_age = REFRESH_TOKEN_TTL_MS / 1000;
    format!("{name}={refresh_token}; HttpOnly; SameSite=Strict; Path=/; Max-Age={max_age}{secure}")
}

fn clear_refresh_cookie(name: &str, is_https: bool) -> String {
    let secure = if is_https { "; Secure" } else { "" };
    format!("{name}=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0{secure}")
}
