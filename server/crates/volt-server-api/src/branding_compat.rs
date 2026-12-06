use std::net::SocketAddr;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::HeaderMap;
use axum::http::StatusCode;
use axum::http::header::CONTENT_TYPE;
use axum::response::{IntoResponse, Response};
use serde_json::Value;
use tracing::warn;
use volt_server_core::BrandingSplashscreenError;
use volt_server_core::authz::model::ActorContext;

use crate::schema::{ApiState, is_remote_request, request_actor};

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct BrandingConfigurationResponse {
    login_disclaimer: Option<String>,
    custom_css: Option<String>,
    splashscreen_enabled: bool,
}

pub(crate) async fn configuration_handler(State(state): State<ApiState>) -> Response {
    let branding = match branding_configuration(&state) {
        Ok(branding) => branding,
        Err(response) => return response,
    };

    (StatusCode::OK, Json(branding)).into_response()
}

pub(crate) async fn css_handler(State(state): State<ApiState>) -> Response {
    let branding = match branding_configuration(&state) {
        Ok(branding) => branding,
        Err(response) => return response,
    };

    (
        StatusCode::OK,
        [(CONTENT_TYPE, "text/css; charset=utf-8")],
        branding.custom_css.unwrap_or_default(),
    )
        .into_response()
}

pub(crate) async fn splashscreen_handler(State(state): State<ApiState>) -> Response {
    match state.app.branding_splashscreen() {
        Ok(Some(asset)) => (
            StatusCode::OK,
            [(CONTENT_TYPE, asset.content_type)],
            asset.contents,
        )
            .into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, "failed to load jellyfin-compatible branding splashscreen");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

pub(crate) async fn upload_splashscreen_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    body: Bytes,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let content_type = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();

    state
        .app
        .save_branding_splashscreen(&actor, content_type, &body)
        .map(|()| StatusCode::NO_CONTENT.into_response())
        .unwrap_or_else(splashscreen_error_response)
}

pub(crate) async fn delete_splashscreen_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    state
        .app
        .delete_branding_splashscreen(&actor)
        .map(|()| StatusCode::NO_CONTENT.into_response())
        .unwrap_or_else(splashscreen_error_response)
}

fn branding_configuration(
    state: &ApiState,
) -> std::result::Result<BrandingConfigurationResponse, Response> {
    let override_value = state
        .app
        .configuration_override(&state.app.system_actor(), "branding")
        .map_err(|error| {
            warn!(%error, "failed to load jellyfin-compatible branding configuration");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        })?;
    let body = match override_value {
        Some(Value::Object(body)) => body,
        _ => serde_json::Map::new(),
    };

    Ok(BrandingConfigurationResponse {
        login_disclaimer: string_field(&body, "LoginDisclaimer"),
        custom_css: string_field(&body, "CustomCss"),
        splashscreen_enabled: body
            .get("SplashscreenEnabled")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

fn string_field(body: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    body.get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

fn elevated_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> std::result::Result<ActorContext, Response> {
    let request_is_remote = is_remote_request(peer_addr);
    let actor = request_actor(&state.app, headers, request_is_remote)?;
    if actor.is_system || (actor.is_authenticated() && actor.is_admin()) {
        return Ok(actor);
    }
    if actor.is_authenticated() {
        return Err(StatusCode::FORBIDDEN.into_response());
    }
    Err(StatusCode::UNAUTHORIZED.into_response())
}

fn splashscreen_error_response(error: BrandingSplashscreenError) -> Response {
    match error {
        BrandingSplashscreenError::InvalidContentType
        | BrandingSplashscreenError::InvalidImageData => (
            StatusCode::BAD_REQUEST,
            [(CONTENT_TYPE, "text/plain; charset=utf-8")],
            error.to_string(),
        )
            .into_response(),
        error => {
            warn!(%error, "failed to update jellyfin-compatible branding splashscreen");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
