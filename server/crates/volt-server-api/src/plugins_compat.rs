use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, Path as AxumPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use tracing::warn;
use uuid::Uuid;
use volt_model::plugins::capability::PluginCapability;
use volt_model::plugins::manifest::PluginManifest;
use volt_server_core::authz::model::ActorContext;
use volt_server_core::plugins::model::PluginRepository;

use crate::schema::{ApiState, is_remote_request, request_actor};

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct PluginInfoResponse {
    name: String,
    version: String,
    configuration_file_name: Option<String>,
    description: String,
    id: Uuid,
    can_uninstall: bool,
    has_image: bool,
    status: &'static str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct PackageInfoResponse {}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PluginManifestResponse {
    category: String,
    changelog: String,
    description: String,
    #[serde(rename = "guid")]
    id: Uuid,
    name: String,
    overview: String,
    owner: String,
    target_abi: String,
    timestamp: &'static str,
    version: String,
    status: &'static str,
    auto_update: bool,
    image_path: Option<String>,
    assemblies: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct RepositoryInfoResponse {
    name: Option<String>,
    url: Option<String>,
    enabled: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct RepositoryInfoRequest {
    #[serde(alias = "name")]
    name: Option<String>,
    #[serde(alias = "url")]
    url: Option<String>,
    #[serde(default = "default_true", alias = "enabled")]
    enabled: bool,
}

pub(crate) async fn plugins_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let _actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    let plugins = state
        .app
        .plugin_manifests()
        .iter()
        .map(plugin_response)
        .collect::<Vec<_>>();
    (StatusCode::OK, Json(plugins)).into_response()
}

pub(crate) async fn plugin_not_found_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let _actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    StatusCode::NOT_FOUND.into_response()
}

pub(crate) async fn plugin_no_content_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let _actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    StatusCode::NO_CONTENT.into_response()
}

pub(crate) async fn plugin_manifest_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(plugin_id): AxumPath<String>,
) -> Response {
    let _actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    let Some(manifest) = find_plugin_manifest(state.app.plugin_manifests(), &plugin_id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    (StatusCode::OK, Json(plugin_manifest_response(manifest))).into_response()
}

pub(crate) async fn plugin_image_handler() -> Response {
    StatusCode::NOT_FOUND.into_response()
}

pub(crate) async fn packages_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let _actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    (StatusCode::OK, Json(Vec::<PackageInfoResponse>::new())).into_response()
}

pub(crate) async fn repositories_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    match state.app.plugin_repositories(&actor) {
        Ok(repositories) => (
            StatusCode::OK,
            Json(
                repositories
                    .into_iter()
                    .map(repository_response)
                    .collect::<Vec<_>>(),
            ),
        )
            .into_response(),
        Err(error) => {
            warn!(%error, "failed to list jellyfin-compatible plugin repositories");
            StatusCode::BAD_REQUEST.into_response()
        }
    }
}

pub(crate) async fn repositories_update_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Json(repositories): Json<Vec<RepositoryInfoRequest>>,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    let repositories = repositories
        .into_iter()
        .map(repository_request)
        .collect::<Vec<_>>();
    match state.app.replace_plugin_repositories(&actor, repositories) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            warn!(%error, "failed to update jellyfin-compatible plugin repositories");
            StatusCode::BAD_REQUEST.into_response()
        }
    }
}

fn repository_response(repository: PluginRepository) -> RepositoryInfoResponse {
    RepositoryInfoResponse {
        name: repository.name,
        url: repository.url,
        enabled: repository.enabled,
    }
}

fn repository_request(request: RepositoryInfoRequest) -> PluginRepository {
    PluginRepository {
        name: request.name.and_then(normalized_string),
        url: request.url.and_then(normalized_string),
        enabled: request.enabled,
    }
}

fn plugin_response(manifest: &PluginManifest) -> PluginInfoResponse {
    PluginInfoResponse {
        name: manifest.name.clone(),
        version: manifest.version.clone(),
        configuration_file_name: None,
        description: plugin_description(manifest),
        id: jellyfin_plugin_id(&manifest.id),
        can_uninstall: false,
        has_image: false,
        status: "Active",
    }
}

fn plugin_manifest_response(manifest: &PluginManifest) -> PluginManifestResponse {
    let description = plugin_description(manifest);
    PluginManifestResponse {
        category: String::new(),
        changelog: String::new(),
        description: description.clone(),
        id: jellyfin_plugin_id(&manifest.id),
        name: manifest.name.clone(),
        overview: description,
        owner: String::new(),
        target_abi: String::new(),
        timestamp: "0001-01-01T00:00:00.0000000Z",
        version: manifest.version.clone(),
        status: "Active",
        auto_update: false,
        image_path: None,
        assemblies: Vec::new(),
    }
}

fn find_plugin_manifest<'a>(
    manifests: &'a [PluginManifest],
    plugin_id: &str,
) -> Option<&'a PluginManifest> {
    let plugin_id = plugin_id.trim();
    manifests.iter().find(|manifest| {
        manifest.id.eq_ignore_ascii_case(plugin_id)
            || jellyfin_plugin_id(&manifest.id)
                .to_string()
                .eq_ignore_ascii_case(plugin_id)
    })
}

fn jellyfin_plugin_id(id: &str) -> Uuid {
    Uuid::parse_str(id).unwrap_or_else(|_| Uuid::new_v5(&Uuid::NAMESPACE_OID, id.as_bytes()))
}

fn plugin_description(manifest: &PluginManifest) -> String {
    if manifest.capabilities.is_empty() {
        return String::new();
    }
    let capabilities = manifest
        .capabilities
        .iter()
        .copied()
        .map(plugin_capability_label)
        .collect::<Vec<_>>()
        .join(", ");
    format!("Capabilities: {capabilities}")
}

fn plugin_capability_label(capability: PluginCapability) -> &'static str {
    match capability {
        PluginCapability::MetadataProvider => "metadata provider",
        PluginCapability::EventHook => "event hook",
        PluginCapability::NotificationHook => "notification hook",
        PluginCapability::JobWorker => "job worker",
    }
}

fn normalized_string(value: String) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn default_true() -> bool {
    true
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
