use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use volt_server_core::authz::model::ActorContext;

use crate::schema::{ApiState, is_remote_request, request_actor};

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConfigurationPagesQuery {
    #[serde(default, alias = "EnableInMainMenu")]
    enable_in_main_menu: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConfigurationPageQuery {
    #[serde(default, alias = "Name")]
    name: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct ConfigurationPageInfoResponse {
    name: String,
    display_name: String,
    plugin_id: String,
    enable_in_main_menu: bool,
    menu_section: String,
    menu_icon: String,
    configuration_page_type: String,
}

pub(crate) async fn configuration_pages_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<ConfigurationPagesQuery>,
) -> Response {
    if let Err(response) = elevated_actor(&state, &headers, peer_addr) {
        return response;
    }
    let _enable_in_main_menu = query.enable_in_main_menu;

    (
        StatusCode::OK,
        Json(Vec::<ConfigurationPageInfoResponse>::new()),
    )
        .into_response()
}

pub(crate) async fn configuration_page_handler(
    Query(query): Query<ConfigurationPageQuery>,
) -> Response {
    let _name = query.name;
    StatusCode::NOT_FOUND.into_response()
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
