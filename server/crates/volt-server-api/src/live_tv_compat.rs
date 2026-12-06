use std::net::SocketAddr;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path as AxumPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{Duration, SecondsFormat, Utc};
use serde_json::{Value, json};
use tracing::warn;
use volt_server_core::authz::model::ActorContext;

use crate::schema::{ApiState, is_remote_request, request_actor};

#[derive(Debug, Default, serde::Deserialize)]
pub(crate) struct LiveTvQuery {
    #[serde(default, alias = "StartIndex", alias = "startIndex")]
    start_index: Option<i64>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct LiveTvInfoResponse {
    services: Vec<Value>,
    is_enabled: bool,
    enabled_users: Vec<String>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct GuideInfoResponse {
    start_date: String,
    end_date: String,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct QueryResultResponse {
    items: Vec<Value>,
    total_record_count: u32,
    start_index: u32,
}

pub(crate) async fn info_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let _actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    (
        StatusCode::OK,
        Json(LiveTvInfoResponse {
            services: Vec::new(),
            is_enabled: false,
            enabled_users: Vec::new(),
        }),
    )
        .into_response()
}

pub(crate) async fn empty_query_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    axum::extract::Query(query): axum::extract::Query<LiveTvQuery>,
) -> Response {
    let _actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    (StatusCode::OK, Json(empty_query_result(query.start_index))).into_response()
}

pub(crate) async fn programs_post_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    axum::extract::Query(query): axum::extract::Query<LiveTvQuery>,
    body: Bytes,
) -> Response {
    let _actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    if let Err(response) = required_json_body(&body, "live tv programs") {
        return response;
    }

    (StatusCode::OK, Json(empty_query_result(query.start_index))).into_response()
}

pub(crate) async fn item_not_found_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(_id): AxumPath<String>,
) -> Response {
    let _actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    StatusCode::NOT_FOUND.into_response()
}

pub(crate) async fn live_stream_file_by_container_not_found_handler(
    AxumPath((_stream_id, _container)): AxumPath<(String, String)>,
) -> Response {
    StatusCode::NOT_FOUND.into_response()
}

pub(crate) async fn live_recording_stream_not_found_handler(
    AxumPath(_recording_id): AxumPath<String>,
) -> Response {
    StatusCode::NOT_FOUND.into_response()
}

pub(crate) async fn guide_info_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let _actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let now = Utc::now();

    (
        StatusCode::OK,
        Json(GuideInfoResponse {
            start_date: now.to_rfc3339_opts(SecondsFormat::Millis, true),
            end_date: (now + Duration::hours(24)).to_rfc3339_opts(SecondsFormat::Millis, true),
        }),
    )
        .into_response()
}

pub(crate) async fn timer_defaults_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let _actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let server_id = match state.app.installation_id() {
        Ok(server_id) => server_id,
        Err(error) => {
            warn!(%error, "failed to load installation id for jellyfin-compatible timer defaults");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };

    (
        StatusCode::OK,
        Json(json!({
            "Id": null,
            "Type": "SeriesTimer",
            "ServerId": server_id,
            "ExternalId": null,
            "ChannelId": "00000000-0000-0000-0000-000000000000",
            "ExternalChannelId": null,
            "ChannelName": null,
            "ChannelPrimaryImageTag": null,
            "ProgramId": null,
            "ExternalProgramId": null,
            "Name": null,
            "Overview": null,
            "StartDate": "0001-01-01T00:00:00.0000000Z",
            "EndDate": "0001-01-01T00:00:00.0000000Z",
            "ServiceName": "Emby",
            "Priority": 0,
            "PrePaddingSeconds": 0,
            "PostPaddingSeconds": 0,
            "IsPrePaddingRequired": false,
            "ParentBackdropItemId": null,
            "ParentBackdropImageTags": [],
            "IsPostPaddingRequired": false,
            "KeepUntil": "UntilDeleted",
            "RecordAnyTime": true,
            "SkipEpisodesInLibrary": true,
            "RecordAnyChannel": false,
            "KeepUpTo": 0,
            "RecordNewOnly": true,
            "DayPattern": null,
            "Days": [
                "Sunday",
                "Monday",
                "Tuesday",
                "Wednesday",
                "Thursday",
                "Friday",
                "Saturday",
            ],
            "ImageTags": {},
            "ParentThumbItemId": null,
            "ParentThumbImageTag": null,
            "ParentPrimaryImageItemId": null,
            "ParentPrimaryImageTag": null,
        })),
    )
        .into_response()
}

pub(crate) async fn listing_provider_default_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let _actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    (StatusCode::OK, Json(default_listing_provider())).into_response()
}

pub(crate) async fn empty_array_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let _actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    (StatusCode::OK, Json(Vec::<Value>::new())).into_response()
}

pub(crate) async fn admin_empty_array_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let _actor = match admin_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    (StatusCode::OK, Json(Vec::<Value>::new())).into_response()
}

pub(crate) async fn schedules_direct_countries_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let _actor = match admin_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    (StatusCode::OK, Json(Vec::<Value>::new())).into_response()
}

pub(crate) async fn channel_mapping_options_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let _actor = match admin_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    (
        StatusCode::OK,
        Json(json!({
            "TunerChannels": [],
            "ProviderChannels": [],
            "Mappings": [],
            "ProviderName": null,
        })),
    )
        .into_response()
}

pub(crate) async fn management_not_found_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let _actor = match admin_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    StatusCode::NOT_FOUND.into_response()
}

pub(crate) async fn management_no_content_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let _actor = match admin_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    StatusCode::NO_CONTENT.into_response()
}

fn empty_query_result(start_index: Option<i64>) -> QueryResultResponse {
    QueryResultResponse {
        items: Vec::new(),
        total_record_count: 0,
        start_index: start_index
            .and_then(|value| u32::try_from(value).ok())
            .unwrap_or(0),
    }
}

fn required_json_body(body: &[u8], label: &'static str) -> std::result::Result<Value, Response> {
    if body.is_empty() {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    serde_json::from_slice(body).map_err(|error| {
        warn!(%error, label, "failed to parse jellyfin-compatible live tv body");
        StatusCode::BAD_REQUEST.into_response()
    })
}

fn default_listing_provider() -> Value {
    json!({
        "Id": null,
        "Type": null,
        "Username": null,
        "Password": null,
        "ListingsId": null,
        "ZipCode": null,
        "Country": null,
        "Path": null,
        "EnabledTuners": [],
        "EnableAllTuners": true,
        "NewsCategories": ["news", "journalism", "documentary", "current affairs"],
        "SportsCategories": ["sports", "basketball", "baseball", "football"],
        "KidsCategories": ["kids", "family", "children", "childrens", "disney"],
        "MovieCategories": ["movie"],
        "ChannelMappings": [],
        "MoviePrefix": null,
        "PreferredLanguage": null,
        "UserAgent": null,
    })
}

fn authenticated_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> std::result::Result<ActorContext, Response> {
    let request_is_remote = is_remote_request(peer_addr);
    let actor = request_actor(&state.app, headers, request_is_remote)?;
    if !actor.is_authenticated() && !actor.is_system {
        return Err(StatusCode::UNAUTHORIZED.into_response());
    }
    Ok(actor)
}

fn admin_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> std::result::Result<ActorContext, Response> {
    let actor = authenticated_actor(state, headers, peer_addr)?;
    if !actor.is_admin() && !actor.is_system {
        return Err(StatusCode::FORBIDDEN.into_response());
    }
    Ok(actor)
}
