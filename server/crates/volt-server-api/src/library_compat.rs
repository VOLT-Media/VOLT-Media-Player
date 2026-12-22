use axum::Json;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path as AxumPath, Query, RawQuery, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::SocketAddr;
use std::path::Path;
use tracing::warn;
use volt_model::identity::ids::{LibraryId, UserId};
use volt_model::library::{LibraryItemKind, LibraryRootSummary};
use volt_model::player::{PlayerLibrary, PlayerLibraryKind};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::library::commands::{
    AddLibraryRoot, AddLibraryRootPath, AddLibraryRootPathOutcome, RemoveLibraryRoot,
    RemoveLibraryRootPath, RemoveLibraryRootPathOutcome, RenameLibraryRoot,
    RenameLibraryRootOutcome, UpdateLibraryRootEnabled, UpdateLibraryRootEnabledOutcome,
    UpdateLibraryRootPath, UpdateLibraryRootPathOutcome,
};

use crate::base_item_dto::BaseItemDtoDefaultFields;
use crate::schema::{ApiState, is_away_from_home, is_remote_request, request_actor};

mod available_options;

pub(crate) use available_options::available_library_options_handler;

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MediaFoldersQuery {
    #[serde(default, alias = "IsHidden")]
    is_hidden: Option<bool>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UpdatedSeriesQuery {
    #[serde(default, alias = "TvdbId")]
    tvdb_id: Option<String>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UpdatedMoviesQuery {
    #[serde(default, alias = "TmdbId")]
    tmdb_id: Option<String>,
    #[serde(default, alias = "ImdbId")]
    imdb_id: Option<String>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AddVirtualFolderQuery {
    #[serde(default, alias = "Name")]
    name: Option<String>,
    #[serde(default, alias = "collectionType", alias = "CollectionType")]
    collection_type: Option<String>,
    #[serde(default, alias = "refreshLibrary", alias = "RefreshLibrary")]
    refresh_library: Option<bool>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RefreshLibraryQuery {
    #[serde(default, alias = "refreshLibrary", alias = "RefreshLibrary")]
    refresh_library: Option<bool>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoveVirtualFolderQuery {
    #[serde(default, alias = "Name")]
    name: Option<String>,
    #[serde(default, alias = "refreshLibrary", alias = "RefreshLibrary")]
    refresh_library: Option<bool>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoveMediaPathQuery {
    #[serde(default, alias = "Name")]
    name: Option<String>,
    #[serde(default, alias = "Path")]
    path: Option<String>,
    #[serde(default, alias = "refreshLibrary", alias = "RefreshLibrary")]
    refresh_library: Option<bool>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct AddMediaPathRequest {
    #[serde(default, alias = "name", alias = "Name")]
    name: Option<String>,
    #[serde(default, alias = "path", alias = "Path")]
    path: Option<String>,
    #[serde(default, alias = "pathInfo", alias = "PathInfo")]
    path_info: Option<MediaPathInfoRequest>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RenameVirtualFolderQuery {
    #[serde(default, alias = "Name")]
    name: Option<String>,
    #[serde(default, alias = "newName", alias = "NewName")]
    new_name: Option<String>,
    #[serde(default, alias = "refreshLibrary", alias = "RefreshLibrary")]
    refresh_library: Option<bool>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct UpdateMediaPathRequest {
    #[serde(default, alias = "name", alias = "Name")]
    name: Option<String>,
    #[serde(default, alias = "pathInfo", alias = "PathInfo")]
    path_info: Option<MediaPathInfoRequest>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct MediaUpdateInfoRequest {
    #[serde(default, alias = "updates")]
    updates: Vec<MediaUpdatePathRequest>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
struct MediaUpdatePathRequest {
    #[serde(default, alias = "path", alias = "Path")]
    path: Option<String>,
    #[serde(default, alias = "updateType", alias = "UpdateType")]
    update_type: Option<String>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UserViewsQuery {
    #[serde(default, alias = "UserId")]
    user_id: Option<String>,
    #[serde(default, alias = "IncludeExternalContent")]
    include_external_content: Option<bool>,
    #[serde(default, alias = "IncludeHidden")]
    include_hidden: Option<bool>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct VirtualFolderInfoResponse {
    name: String,
    locations: Vec<String>,
    collection_type: Option<String>,
    library_options: LibraryOptionsResponse,
    item_id: String,
    primary_image_item_id: Option<String>,
    refresh_progress: Option<f64>,
    refresh_status: Option<String>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct LibraryOptionsResponse {
    enabled: bool,
    enable_photos: bool,
    enable_realtime_monitor: bool,
    #[serde(rename = "EnableLUFSScan")]
    enable_lufs_scan: bool,
    enable_chapter_image_extraction: bool,
    extract_chapter_images_during_library_scan: bool,
    enable_trickplay_image_extraction: bool,
    extract_trickplay_images_during_library_scan: bool,
    path_infos: Vec<MediaPathInfoResponse>,
    save_local_metadata: bool,
    enable_internet_providers: bool,
    enable_automatic_series_grouping: bool,
    enable_embedded_titles: bool,
    enable_embedded_extras_titles: bool,
    enable_embedded_episode_infos: bool,
    automatic_refresh_interval_days: i32,
    preferred_metadata_language: Option<&'static str>,
    metadata_country_code: Option<&'static str>,
    season_zero_display_name: &'static str,
    metadata_savers: Option<Vec<&'static str>>,
    disabled_local_metadata_readers: Vec<&'static str>,
    local_metadata_reader_order: Option<Vec<&'static str>>,
    disabled_subtitle_fetchers: Vec<&'static str>,
    subtitle_fetcher_order: Vec<&'static str>,
    disabled_media_segment_providers: Vec<&'static str>,
    media_segment_provider_order: Vec<&'static str>,
    skip_subtitles_if_embedded_subtitles_present: bool,
    skip_subtitles_if_audio_track_matches: bool,
    subtitle_download_languages: Option<Vec<&'static str>>,
    require_perfect_subtitle_match: bool,
    save_subtitles_with_media: bool,
    save_lyrics_with_media: bool,
    save_trickplay_with_media: bool,
    disabled_lyric_fetchers: Vec<&'static str>,
    lyric_fetcher_order: Vec<&'static str>,
    prefer_nonstandard_artists_tag: bool,
    use_custom_tag_delimiters: bool,
    custom_tag_delimiters: Vec<&'static str>,
    delimiter_whitelist: Vec<&'static str>,
    automatically_add_to_collection: bool,
    allow_embedded_subtitles: &'static str,
    type_options: Vec<serde_json::Value>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct MediaPathInfoResponse {
    path: String,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct AddVirtualFolderRequest {
    #[serde(default, alias = "libraryOptions")]
    library_options: Option<LibraryOptionsRequest>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
struct LibraryOptionsRequest {
    #[serde(default, alias = "enabled", alias = "Enabled")]
    enabled: Option<bool>,
    #[serde(default, alias = "pathInfos", alias = "PathInfos")]
    path_infos: Vec<MediaPathInfoRequest>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct UpdateLibraryOptionsRequest {
    #[serde(default, alias = "id", alias = "Id")]
    id: Option<String>,
    #[serde(default, alias = "libraryOptions", alias = "LibraryOptions")]
    library_options: Option<LibraryOptionsRequest>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
struct MediaPathInfoRequest {
    #[serde(default, alias = "path", alias = "Path")]
    path: Option<String>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct MediaFoldersResponse {
    items: Vec<MediaFolderItemResponse>,
    total_record_count: usize,
    start_index: usize,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct MediaFolderItemResponse {
    name: String,
    server_id: String,
    id: String,
    #[serde(rename = "Type")]
    item_type: &'static str,
    media_type: &'static str,
    is_folder: bool,
    path: Option<String>,
    collection_type: Option<String>,
    premiere_date: Option<&'static str>,
    #[serde(flatten)]
    defaults: BaseItemDtoDefaultFields,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct UserViewsResponse {
    items: Vec<UserViewItemResponse>,
    total_record_count: usize,
    start_index: usize,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct UserViewItemResponse {
    name: String,
    server_id: String,
    id: String,
    #[serde(rename = "Type")]
    item_type: &'static str,
    media_type: &'static str,
    is_folder: bool,
    path: Option<String>,
    collection_type: Option<String>,
    sort_name: String,
    image_tags: BTreeMap<String, String>,
    backdrop_image_tags: Vec<String>,
    user_data: UserViewItemDataResponse,
    premiere_date: Option<&'static str>,
    #[serde(flatten)]
    defaults: BaseItemDtoDefaultFields,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct UserViewItemDataResponse {
    playback_position_ticks: u64,
    play_count: u32,
    is_favorite: bool,
    played: bool,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct GroupingOptionResponse {
    name: String,
    id: String,
}

pub(crate) async fn virtual_folders_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let actor = match first_setup_or_admin_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let roots = match state.app.library_roots(&actor) {
        Ok(roots) => roots,
        Err(error) => {
            warn!(%error, "failed to list jellyfin-compatible virtual folders");
            return StatusCode::FORBIDDEN.into_response();
        }
    };

    let folders = match roots
        .into_iter()
        .map(|root| {
            state
                .app
                .library_root_paths(&actor, root.id)
                .map(|paths| virtual_folder_info(root, paths))
        })
        .collect::<Result<Vec<_>, _>>()
    {
        Ok(folders) => folders,
        Err(error) => {
            warn!(%error, "failed to list jellyfin-compatible virtual folder paths");
            return StatusCode::FORBIDDEN.into_response();
        }
    };

    (StatusCode::OK, Json(folders)).into_response()
}

pub(crate) async fn add_virtual_folder_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<AddVirtualFolderQuery>,
    RawQuery(raw_query): RawQuery,
    body: Bytes,
) -> Response {
    let actor = match first_setup_or_admin_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let Some(requested_name) = normalized_unpadded_owned(query.name) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let body = match add_virtual_folder_request_body(&body) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let collection_type =
        match validated_virtual_folder_collection_type(query.collection_type.as_deref()) {
            Ok(collection_type) => collection_type,
            Err(response) => return response,
        };
    let roots = match state.app.library_roots(&actor) {
        Ok(roots) => roots,
        Err(error) => {
            warn!(%error, "failed to resolve jellyfin-compatible virtual folder name");
            return StatusCode::BAD_REQUEST.into_response();
        }
    };
    let name = unique_virtual_folder_name(&requested_name, &roots);
    let mut paths = virtual_folder_paths(raw_query.as_deref(), &body);
    if paths.is_empty() {
        match managed_virtual_folder_path(&state, &name) {
            Ok(path) => paths.push(path),
            Err(response) => return response,
        }
    }
    let path = paths.remove(0);
    let action = state.app.http_action_context(is_remote_request(peer_addr));
    let root_id = match state.app.add_library_root_with_action(
        &action,
        &actor,
        AddLibraryRoot {
            name: name.clone(),
            path,
            collection_type,
        },
    ) {
        Ok(root) => root.id,
        Err(error) => {
            warn!(%error, "failed to add jellyfin-compatible virtual folder");
            return library_path_error_response(&error);
        }
    };
    if body
        .library_options
        .as_ref()
        .and_then(|options| options.enabled)
        == Some(false)
        && let Err(response) = update_library_root_enabled(&state, &actor, &action, root_id, false)
    {
        return response;
    }
    for path in paths {
        match state.app.add_library_root_path_by_name_with_action(
            &action,
            &actor,
            AddLibraryRootPath {
                name: name.clone(),
                path,
            },
        ) {
            Ok(AddLibraryRootPathOutcome::AlreadyPresent) => {}
            Ok(AddLibraryRootPathOutcome::NotFound) => {
                return StatusCode::NOT_FOUND.into_response();
            }
            Ok(AddLibraryRootPathOutcome::Conflict) => return StatusCode::CONFLICT.into_response(),
            Err(error) => {
                warn!(%error, "failed to add jellyfin-compatible virtual folder media path");
                return library_path_error_response(&error);
            }
        }
    }
    if let Err(response) = refresh_library_root_if_requested(
        &state,
        &actor,
        root_id,
        query.refresh_library.unwrap_or(false),
    ) {
        return response;
    }
    StatusCode::NO_CONTENT.into_response()
}

fn add_virtual_folder_request_body(
    body: &[u8],
) -> std::result::Result<AddVirtualFolderRequest, Response> {
    if body.is_empty() {
        return Ok(AddVirtualFolderRequest::default());
    }
    serde_json::from_slice(body).map_err(|error| {
        warn!(%error, "failed to parse jellyfin-compatible virtual folder body");
        StatusCode::BAD_REQUEST.into_response()
    })
}

pub(crate) async fn remove_virtual_folder_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<RemoveVirtualFolderQuery>,
) -> Response {
    let actor = match first_setup_or_admin_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let Some(name) = normalized_owned(query.name) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let action = state.app.http_action_context(is_remote_request(peer_addr));
    match state.app.remove_library_root_by_name_with_action(
        &action,
        &actor,
        RemoveLibraryRoot { name },
    ) {
        Ok(Some(_)) => {
            if let Err(response) = refresh_all_library_roots_if_requested(
                &state,
                &actor,
                query.refresh_library.unwrap_or(false),
            ) {
                return response;
            }
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, "failed to remove jellyfin-compatible virtual folder");
            StatusCode::BAD_REQUEST.into_response()
        }
    }
}

pub(crate) async fn add_media_path_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<RefreshLibraryQuery>,
    body: Bytes,
) -> Response {
    let actor = match first_setup_or_admin_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let body = match add_media_path_request_body(&body) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let Some(name) = body
        .name
        .as_deref()
        .and_then(normalized_str)
        .map(str::to_string)
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Some(path) = add_media_path_request_path(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let action = state.app.http_action_context(is_remote_request(peer_addr));
    let root_name = name.clone();
    match state.app.add_library_root_path_by_name_with_action(
        &action,
        &actor,
        AddLibraryRootPath { name, path },
    ) {
        Ok(AddLibraryRootPathOutcome::AlreadyPresent) => {}
        Ok(AddLibraryRootPathOutcome::NotFound) => return StatusCode::NOT_FOUND.into_response(),
        Ok(AddLibraryRootPathOutcome::Conflict) => return StatusCode::CONFLICT.into_response(),
        Err(error) => {
            warn!(%error, "failed to add jellyfin-compatible media path");
            return library_path_error_response(&error);
        }
    }
    if let Err(response) = refresh_library_root_by_name_if_requested(
        &state,
        &actor,
        &root_name,
        query.refresh_library.unwrap_or(false),
    ) {
        return response;
    }
    StatusCode::NO_CONTENT.into_response()
}

fn add_media_path_request_body(body: &[u8]) -> std::result::Result<AddMediaPathRequest, Response> {
    if body.is_empty() {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    serde_json::from_slice(body).map_err(|error| {
        warn!(%error, "failed to parse jellyfin-compatible media path body");
        StatusCode::BAD_REQUEST.into_response()
    })
}

fn update_media_path_request_body(
    body: &[u8],
) -> std::result::Result<UpdateMediaPathRequest, Response> {
    if body.is_empty() {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    serde_json::from_slice(body).map_err(|error| {
        warn!(%error, "failed to parse jellyfin-compatible media path update body");
        StatusCode::BAD_REQUEST.into_response()
    })
}

pub(crate) async fn remove_media_path_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<RemoveMediaPathQuery>,
) -> Response {
    let actor = match first_setup_or_admin_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let Some(name) = normalized_owned(query.name) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Some(path) = normalized_owned(query.path) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let action = state.app.http_action_context(is_remote_request(peer_addr));
    match state.app.remove_library_root_path_by_name_with_action(
        &action,
        &actor,
        RemoveLibraryRootPath { name, path },
    ) {
        Ok(RemoveLibraryRootPathOutcome::Removed(_)) => {
            if let Err(response) = refresh_all_library_roots_if_requested(
                &state,
                &actor,
                query.refresh_library.unwrap_or(false),
            ) {
                return response;
            }
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(RemoveLibraryRootPathOutcome::NotPresent) => StatusCode::NOT_FOUND.into_response(),
        Ok(RemoveLibraryRootPathOutcome::NotFound) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, "failed to remove jellyfin-compatible media path");
            StatusCode::BAD_REQUEST.into_response()
        }
    }
}

pub(crate) async fn rename_virtual_folder_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<RenameVirtualFolderQuery>,
) -> Response {
    let actor = match first_setup_or_admin_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let Some(name) = normalized_owned(query.name) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Some(new_name) = normalized_owned(query.new_name) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let action = state.app.http_action_context(is_remote_request(peer_addr));
    match state.app.rename_library_root_by_name_with_action(
        &action,
        &actor,
        RenameLibraryRoot { name, new_name },
    ) {
        Ok(RenameLibraryRootOutcome::Renamed(root)) => {
            if let Err(response) = refresh_library_root_if_requested(
                &state,
                &actor,
                root.id,
                query.refresh_library.unwrap_or(false),
            ) {
                return response;
            }
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(RenameLibraryRootOutcome::NotFound) => StatusCode::NOT_FOUND.into_response(),
        Ok(RenameLibraryRootOutcome::Conflict) => StatusCode::CONFLICT.into_response(),
        Err(error) => {
            warn!(%error, "failed to rename jellyfin-compatible virtual folder");
            StatusCode::BAD_REQUEST.into_response()
        }
    }
}

pub(crate) async fn update_media_path_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    body: Bytes,
) -> Response {
    let actor = match first_setup_or_admin_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let body = match update_media_path_request_body(&body) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let Some(name) = normalized_owned(body.name) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Some(path) = body
        .path_info
        .as_ref()
        .and_then(|path_info| path_info.path.as_deref())
        .and_then(normalized_str)
        .map(str::to_string)
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let action = state.app.http_action_context(is_remote_request(peer_addr));
    match state.app.update_library_root_path_by_name_with_action(
        &action,
        &actor,
        UpdateLibraryRootPath { name, path },
    ) {
        Ok(UpdateLibraryRootPathOutcome::Updated(_)) => StatusCode::NO_CONTENT.into_response(),
        Ok(UpdateLibraryRootPathOutcome::NotFound) => StatusCode::NOT_FOUND.into_response(),
        Ok(UpdateLibraryRootPathOutcome::Conflict) => StatusCode::CONFLICT.into_response(),
        Err(error) => {
            warn!(%error, "failed to update jellyfin-compatible media path");
            library_path_error_response(&error)
        }
    }
}

fn update_library_options_request_body(
    body: &[u8],
) -> std::result::Result<UpdateLibraryOptionsRequest, Response> {
    if body.is_empty() {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    serde_json::from_slice(body).map_err(|error| {
        warn!(%error, "failed to parse jellyfin-compatible library options body");
        StatusCode::BAD_REQUEST.into_response()
    })
}

pub(crate) async fn update_library_options_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    body: Bytes,
) -> Response {
    let actor = match first_setup_or_admin_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let body = match update_library_options_request_body(&body) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let Some(root_id) = normalized_owned(body.id) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Some(options) = body.library_options.as_ref() else {
        return StatusCode::BAD_REQUEST.into_response();
    };

    let roots = match state.app.library_roots(&actor) {
        Ok(roots) => roots,
        Err(error) => {
            warn!(%error, "failed to resolve jellyfin-compatible library options target");
            return StatusCode::BAD_REQUEST.into_response();
        }
    };
    let Some(root) = roots
        .into_iter()
        .find(|root| jellyfin_guid_matches(&root.id, &root_id))
    else {
        return StatusCode::NOT_FOUND.into_response();
    };

    let action = state.app.http_action_context(is_remote_request(peer_addr));
    if let Some(enabled) = options.enabled
        && root.enabled != enabled
        && let Err(response) =
            update_library_root_enabled(&state, &actor, &action, root.id, enabled)
    {
        return response;
    }

    let requested_paths =
        match canonical_library_options_paths(library_options_request_paths(options)) {
            Ok(paths) => paths,
            Err(response) => return response,
        };
    if requested_paths.is_empty() {
        return StatusCode::NO_CONTENT.into_response();
    }

    match state.app.update_library_root_path_by_name_with_action(
        &action,
        &actor,
        UpdateLibraryRootPath {
            name: root.name.clone(),
            path: requested_paths[0].clone(),
        },
    ) {
        Ok(UpdateLibraryRootPathOutcome::Updated(_)) => {}
        Ok(UpdateLibraryRootPathOutcome::NotFound) => return StatusCode::NOT_FOUND.into_response(),
        Ok(UpdateLibraryRootPathOutcome::Conflict) => return StatusCode::CONFLICT.into_response(),
        Err(error) => {
            warn!(%error, "failed to update jellyfin-compatible library options primary path");
            return library_path_error_response(&error);
        }
    }

    for path in requested_paths.iter().skip(1) {
        match state.app.add_library_root_path_by_name_with_action(
            &action,
            &actor,
            AddLibraryRootPath {
                name: root.name.clone(),
                path: path.clone(),
            },
        ) {
            Ok(AddLibraryRootPathOutcome::AlreadyPresent) => {}
            Ok(AddLibraryRootPathOutcome::NotFound) => {
                return StatusCode::NOT_FOUND.into_response();
            }
            Ok(AddLibraryRootPathOutcome::Conflict) => return StatusCode::CONFLICT.into_response(),
            Err(error) => {
                warn!(%error, "failed to add jellyfin-compatible library options path");
                return library_path_error_response(&error);
            }
        }
    }

    let existing_paths = match state.app.library_root_paths(&actor, root.id) {
        Ok(paths) => paths,
        Err(error) => {
            warn!(%error, "failed to list jellyfin-compatible library options paths");
            return StatusCode::BAD_REQUEST.into_response();
        }
    };
    for path in existing_paths {
        if requested_paths.contains(&path) {
            continue;
        }
        match state.app.remove_library_root_path_by_name_with_action(
            &action,
            &actor,
            RemoveLibraryRootPath {
                name: root.name.clone(),
                path,
            },
        ) {
            Ok(RemoveLibraryRootPathOutcome::Removed(_))
            | Ok(RemoveLibraryRootPathOutcome::NotPresent) => {}
            Ok(RemoveLibraryRootPathOutcome::NotFound) => {
                return StatusCode::NOT_FOUND.into_response();
            }
            Err(error) => {
                warn!(%error, "failed to remove stale jellyfin-compatible library options path");
                return StatusCode::BAD_REQUEST.into_response();
            }
        }
    }

    StatusCode::NO_CONTENT.into_response()
}

pub(crate) async fn updated_series_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<UpdatedSeriesQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if let Some(tvdb_id) = normalized_owned(query.tvdb_id)
        && let Err(response) =
            scan_external_ref_if_manager(&state, &actor, LibraryItemKind::Series, "tvdb", &tvdb_id)
    {
        return response;
    }
    StatusCode::NO_CONTENT.into_response()
}

pub(crate) async fn updated_movies_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<UpdatedMoviesQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let provider_ref = normalized_owned(query.imdb_id)
        .map(|imdb_id| ("imdb", imdb_id))
        .or_else(|| normalized_owned(query.tmdb_id).map(|tmdb_id| ("tmdb", tmdb_id)));
    if let Some((namespace, value)) = provider_ref
        && let Err(response) =
            scan_external_ref_if_manager(&state, &actor, LibraryItemKind::Movie, namespace, &value)
    {
        return response;
    }
    StatusCode::NO_CONTENT.into_response()
}

fn media_update_info_request_body(
    body: &[u8],
) -> std::result::Result<MediaUpdateInfoRequest, Response> {
    if body.is_empty() {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    serde_json::from_slice(body).map_err(|error| {
        warn!(%error, "failed to parse jellyfin-compatible media update body");
        StatusCode::BAD_REQUEST.into_response()
    })
}

pub(crate) async fn updated_media_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    body: Bytes,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let body = match media_update_info_request_body(&body) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let paths = match media_update_paths(&body) {
        Ok(paths) => paths,
        Err(response) => return response,
    };
    if paths.is_empty() {
        return StatusCode::NO_CONTENT.into_response();
    }
    if !actor.is_admin() && !actor.is_system {
        return StatusCode::NO_CONTENT.into_response();
    }

    let roots = match state.app.library_roots(&actor) {
        Ok(roots) => roots,
        Err(error) => {
            warn!(%error, "failed to list roots for jellyfin-compatible media update");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    for root in roots {
        let root_paths = match state.app.library_root_paths(&actor, root.id) {
            Ok(root_paths) => root_paths,
            Err(error) => {
                warn!(%error, root_id = %root.id, "failed to list root paths for jellyfin-compatible media update");
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
        };
        if !paths.iter().any(|path| {
            root_paths
                .iter()
                .any(|root_path| media_update_path_matches_root(path, root_path))
        }) {
            continue;
        }
        if let Err(error) = state.app.scan_library_root(&actor, root.id) {
            warn!(
                %error,
                root_id = %root.id,
                "failed to scan root during jellyfin-compatible media update"
            );
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    }

    StatusCode::NO_CONTENT.into_response()
}

pub(crate) async fn media_folders_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<MediaFoldersQuery>,
) -> Response {
    let actor = match admin_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let server_id = match state.app.installation_id() {
        Ok(server_id) => server_id,
        Err(error) => {
            warn!(%error, "failed to load installation id for jellyfin-compatible media folders");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let roots = match state.app.library_roots(&actor) {
        Ok(roots) => roots,
        Err(error) => {
            warn!(%error, "failed to list jellyfin-compatible media folders");
            return StatusCode::FORBIDDEN.into_response();
        }
    };
    let show_paths = state.app.may_see_file_locations(&actor);
    let mut items = if query.is_hidden == Some(true) {
        Vec::new()
    } else {
        roots
            .into_iter()
            .filter(|root| root.enabled)
            .map(|root| media_folder_item(root, &server_id, show_paths))
            .collect::<Vec<_>>()
    };
    items.sort_by(|left, right| left.name.cmp(&right.name));

    (
        StatusCode::OK,
        Json(MediaFoldersResponse {
            total_record_count: items.len(),
            start_index: 0,
            items,
        }),
    )
        .into_response()
}

pub(crate) async fn physical_paths_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let actor = match admin_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let roots = match state.app.library_roots(&actor) {
        Ok(roots) => roots,
        Err(error) => {
            warn!(%error, "failed to list jellyfin-compatible physical library paths");
            return StatusCode::FORBIDDEN.into_response();
        }
    };

    let mut paths = Vec::new();
    for root in roots {
        match state.app.library_root_paths(&actor, root.id) {
            Ok(root_paths) => paths.extend(root_paths),
            Err(error) => {
                warn!(%error, root_id = %root.id, "failed to list jellyfin-compatible physical library paths");
                return StatusCode::FORBIDDEN.into_response();
            }
        }
    }

    (StatusCode::OK, Json(paths)).into_response()
}

pub(crate) async fn refresh_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let actor = match admin_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let roots = match state.app.library_roots(&actor) {
        Ok(roots) => roots,
        Err(error) => {
            warn!(%error, "failed to list roots for jellyfin-compatible library refresh");
            return StatusCode::NO_CONTENT.into_response();
        }
    };
    for root in roots {
        if let Err(error) = state.app.scan_library_root(&actor, root.id) {
            warn!(
                %error,
                root_id = %root.id,
                "failed to scan root during jellyfin-compatible library refresh"
            );
        }
    }

    StatusCode::NO_CONTENT.into_response()
}

pub(crate) async fn user_views_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    RawQuery(raw_query): RawQuery,
    Query(query): Query<UserViewsQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match requested_user_id(&actor, query.user_id.as_deref()) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    let preset_views = comma_delimited_query_values(raw_query.as_deref(), "presetViews");
    user_views_response(&state, &actor, user_id, &query, &preset_views)
}

pub(crate) async fn legacy_user_views_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(user_id): AxumPath<String>,
    RawQuery(raw_query): RawQuery,
    Query(query): Query<UserViewsQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match user_id.parse::<UserId>() {
        Ok(user_id) => user_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let preset_views = comma_delimited_query_values(raw_query.as_deref(), "presetViews");
    user_views_response(&state, &actor, user_id, &query, &preset_views)
}

pub(crate) async fn grouping_options_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<UserViewsQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match requested_user_id(&actor, query.user_id.as_deref()) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    grouping_options_response(&state, &actor, user_id)
}

pub(crate) async fn legacy_grouping_options_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(user_id): AxumPath<String>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match user_id.parse::<UserId>() {
        Ok(user_id) => user_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    grouping_options_response(&state, &actor, user_id)
}

fn virtual_folder_info(
    root: LibraryRootSummary,
    mut paths: Vec<String>,
) -> VirtualFolderInfoResponse {
    if paths.is_empty() {
        paths.push(root.path.clone());
    }
    paths.sort();
    VirtualFolderInfoResponse {
        name: root.name,
        locations: paths.clone(),
        collection_type: root.collection_type,
        library_options: default_library_options_response(
            root.enabled,
            paths
                .into_iter()
                .map(|path| MediaPathInfoResponse { path })
                .collect(),
        ),
        item_id: jellyfin_guid_string(&root.id),
        primary_image_item_id: None,
        refresh_progress: None,
        refresh_status: None,
    }
}

fn default_library_options_response(
    enabled: bool,
    path_infos: Vec<MediaPathInfoResponse>,
) -> LibraryOptionsResponse {
    LibraryOptionsResponse {
        enabled,
        enable_photos: true,
        enable_realtime_monitor: false,
        enable_lufs_scan: false,
        enable_chapter_image_extraction: false,
        extract_chapter_images_during_library_scan: false,
        enable_trickplay_image_extraction: false,
        extract_trickplay_images_during_library_scan: false,
        path_infos,
        save_local_metadata: false,
        enable_internet_providers: false,
        enable_automatic_series_grouping: true,
        enable_embedded_titles: false,
        enable_embedded_extras_titles: false,
        enable_embedded_episode_infos: false,
        automatic_refresh_interval_days: 0,
        preferred_metadata_language: None,
        metadata_country_code: None,
        season_zero_display_name: "Specials",
        metadata_savers: None,
        disabled_local_metadata_readers: Vec::new(),
        local_metadata_reader_order: None,
        disabled_subtitle_fetchers: Vec::new(),
        subtitle_fetcher_order: Vec::new(),
        disabled_media_segment_providers: Vec::new(),
        media_segment_provider_order: Vec::new(),
        skip_subtitles_if_embedded_subtitles_present: false,
        skip_subtitles_if_audio_track_matches: true,
        subtitle_download_languages: None,
        require_perfect_subtitle_match: true,
        save_subtitles_with_media: true,
        save_lyrics_with_media: false,
        save_trickplay_with_media: false,
        disabled_lyric_fetchers: Vec::new(),
        lyric_fetcher_order: Vec::new(),
        prefer_nonstandard_artists_tag: false,
        use_custom_tag_delimiters: false,
        custom_tag_delimiters: vec!["/", "|", ";", "\\"],
        delimiter_whitelist: Vec::new(),
        automatically_add_to_collection: false,
        allow_embedded_subtitles: "AllowAll",
        type_options: Vec::new(),
    }
}

fn media_folder_item(
    root: LibraryRootSummary,
    server_id: &str,
    show_path: bool,
) -> MediaFolderItemResponse {
    MediaFolderItemResponse {
        name: root.name,
        server_id: server_id.to_string(),
        id: jellyfin_guid_string(&root.id),
        item_type: "CollectionFolder",
        media_type: "Unknown",
        is_folder: true,
        path: show_path.then_some(root.path),
        collection_type: root.collection_type,
        premiere_date: None,
        defaults: BaseItemDtoDefaultFields::default(),
    }
}

fn virtual_folder_paths(raw_query: Option<&str>, body: &AddVirtualFolderRequest) -> Vec<String> {
    let query_paths = virtual_folder_query_paths(raw_query);
    if !query_paths.is_empty() {
        return dedupe_paths_preserving_order(query_paths);
    }

    let mut paths = Vec::new();
    if let Some(options) = body.library_options.as_ref() {
        paths.extend(
            options
                .path_infos
                .iter()
                .filter_map(|path_info| path_info.path.as_deref())
                .filter_map(normalized_str)
                .map(str::to_string),
        );
    }
    dedupe_paths_preserving_order(paths)
}

fn managed_virtual_folder_path(
    state: &ApiState,
    name: &str,
) -> std::result::Result<String, Response> {
    let data_dir = state
        .app
        .config()
        .database_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let path = data_dir
        .join("jellyfin-virtual-folders")
        .join(managed_virtual_folder_directory_name(name));
    std::fs::create_dir_all(&path).map_err(|error| {
        warn!(%error, path = %path.display(), "failed to create managed jellyfin-compatible virtual folder path");
        StatusCode::INTERNAL_SERVER_ERROR.into_response()
    })?;
    std::fs::canonicalize(&path)
        .map(|path| path.to_string_lossy().into_owned())
        .map_err(|error| {
            warn!(%error, path = %path.display(), "failed to canonicalize managed jellyfin-compatible virtual folder path");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        })
}

fn managed_virtual_folder_directory_name(name: &str) -> String {
    let mut value = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            value.push(ch.to_ascii_lowercase());
        } else if ch.is_whitespace() || ch == '.' {
            value.push('-');
        }
    }
    let value = value.trim_matches('-');
    if value.is_empty() {
        "library".to_string()
    } else {
        value.to_string()
    }
}

fn add_media_path_request_path(body: &AddMediaPathRequest) -> Option<String> {
    let raw_path = match body.path_info.as_ref() {
        Some(path_info) => path_info.path.as_deref(),
        None => body.path.as_deref(),
    };
    raw_path.and_then(normalized_str).map(str::to_string)
}

fn library_path_error_response(error: &impl std::fmt::Display) -> Response {
    if error
        .to_string()
        .contains("library root path must exist and be accessible")
    {
        StatusCode::NOT_FOUND.into_response()
    } else {
        StatusCode::BAD_REQUEST.into_response()
    }
}

fn update_library_root_enabled(
    state: &ApiState,
    actor: &ActorContext,
    action: &volt_server_core::audit::model::ActionContext,
    root_id: LibraryId,
    enabled: bool,
) -> std::result::Result<(), Response> {
    match state.app.update_library_root_enabled_with_action(
        action,
        actor,
        UpdateLibraryRootEnabled { root_id, enabled },
    ) {
        Ok(UpdateLibraryRootEnabledOutcome::Updated(_)) => Ok(()),
        Ok(UpdateLibraryRootEnabledOutcome::NotFound) => Err(StatusCode::NOT_FOUND.into_response()),
        Err(error) => {
            warn!(%error, %root_id, "failed to update jellyfin-compatible library enabled option");
            Err(StatusCode::BAD_REQUEST.into_response())
        }
    }
}

fn refresh_library_root_by_name_if_requested(
    state: &ApiState,
    actor: &ActorContext,
    root_name: &str,
    refresh_library: bool,
) -> std::result::Result<(), Response> {
    if !refresh_library {
        return Ok(());
    }
    let roots = state.app.library_roots(actor).map_err(|error| {
        warn!(%error, "failed to resolve jellyfin-compatible refresh target");
        StatusCode::BAD_REQUEST.into_response()
    })?;
    let Some(root) = roots
        .into_iter()
        .find(|root| root.name.eq_ignore_ascii_case(root_name))
    else {
        return Err(StatusCode::NOT_FOUND.into_response());
    };
    refresh_library_root(state, actor, root.id)
}

fn refresh_all_library_roots_if_requested(
    state: &ApiState,
    actor: &ActorContext,
    refresh_library: bool,
) -> std::result::Result<(), Response> {
    if !refresh_library {
        return Ok(());
    }
    let roots = state.app.library_roots(actor).map_err(|error| {
        warn!(%error, "failed to resolve jellyfin-compatible refresh targets");
        StatusCode::BAD_REQUEST.into_response()
    })?;
    for root in roots {
        refresh_library_root(state, actor, root.id)?;
    }
    Ok(())
}

fn refresh_library_root_if_requested(
    state: &ApiState,
    actor: &ActorContext,
    root_id: LibraryId,
    refresh_library: bool,
) -> std::result::Result<(), Response> {
    if !refresh_library {
        return Ok(());
    }
    refresh_library_root(state, actor, root_id)
}

fn refresh_library_root(
    state: &ApiState,
    actor: &ActorContext,
    root_id: LibraryId,
) -> std::result::Result<(), Response> {
    state
        .app
        .scan_library_root(actor, root_id)
        .map(|_| ())
        .map_err(|error| {
            warn!(%error, %root_id, "failed to refresh jellyfin-compatible virtual folder");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        })
}

fn library_options_request_paths(options: &LibraryOptionsRequest) -> Vec<String> {
    dedupe_paths_preserving_order(
        options
            .path_infos
            .iter()
            .filter_map(|path_info| path_info.path.as_deref())
            .filter_map(normalized_str)
            .map(str::to_string),
    )
}

fn canonical_library_options_paths(
    paths: Vec<String>,
) -> std::result::Result<Vec<String>, Response> {
    let mut canonical_paths = Vec::new();
    for path in paths {
        let canonical_path = match std::fs::canonicalize(&path) {
            Ok(path) => path.to_string_lossy().into_owned(),
            Err(error) => {
                warn!(%error, path, "failed to canonicalize jellyfin-compatible library options path");
                return Err(StatusCode::BAD_REQUEST.into_response());
            }
        };
        if !canonical_paths.contains(&canonical_path) {
            canonical_paths.push(canonical_path);
        }
    }
    Ok(canonical_paths)
}

fn dedupe_paths_preserving_order(paths: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut deduped = Vec::new();
    for path in paths {
        if !deduped.contains(&path) {
            deduped.push(path);
        }
    }
    deduped
}

fn media_update_paths(body: &MediaUpdateInfoRequest) -> std::result::Result<Vec<String>, Response> {
    let mut paths = Vec::new();
    for update in &body.updates {
        let Some(path) = update.path.as_deref().and_then(normalized_str) else {
            return Err(StatusCode::BAD_REQUEST.into_response());
        };
        let _update_type = update.update_type.as_deref().and_then(normalized_str);
        paths.push(path.to_string());
    }
    Ok(dedupe_paths_preserving_order(paths))
}

fn media_update_path_matches_root(update_path: &str, root_path: &str) -> bool {
    let root = Path::new(root_path);
    match std::fs::canonicalize(update_path) {
        Ok(canonical_update_path) => canonical_update_path.starts_with(root),
        Err(_) => Path::new(update_path).starts_with(root),
    }
}

fn scan_external_ref_if_manager(
    state: &ApiState,
    actor: &ActorContext,
    owner_kind: LibraryItemKind,
    namespace: &str,
    value: &str,
) -> std::result::Result<(), Response> {
    if !actor.is_admin() && !actor.is_system {
        return Ok(());
    }

    state
        .app
        .scan_library_roots_for_external_ref(actor, owner_kind, namespace, value)
        .map(|_| ())
        .map_err(|error| {
            warn!(
                %error,
                owner_kind = owner_kind.as_str(),
                namespace,
                value,
                "failed to scan roots for jellyfin-compatible provider update"
            );
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        })
}

fn unique_virtual_folder_name(requested_name: &str, roots: &[LibraryRootSummary]) -> String {
    let mut name = requested_name.to_string();
    let mut existing_name_count = 1;
    while roots.iter().any(|root| root.name == name) {
        existing_name_count += 1;
        name = format!("{requested_name}{existing_name_count}");
    }
    name
}

fn validated_virtual_folder_collection_type(
    value: Option<&str>,
) -> std::result::Result<Option<String>, Response> {
    let Some(value) = value.and_then(normalized_str) else {
        return Ok(None);
    };
    let value = match value.to_ascii_lowercase().as_str() {
        "0" | "movies" => "movies",
        "1" | "tvshows" => "tvshows",
        "2" | "music" => "music",
        "3" | "musicvideos" => "musicvideos",
        "4" | "homevideos" => "homevideos",
        "5" | "boxsets" => "boxsets",
        "6" | "books" => "books",
        "7" | "mixed" => "mixed",
        "youtube" => "youtube",
        _ => return Err(StatusCode::BAD_REQUEST.into_response()),
    };
    Ok(Some(value.to_string()))
}

fn virtual_folder_query_paths(raw_query: Option<&str>) -> Vec<String> {
    comma_delimited_query_values(raw_query, "paths")
}

fn comma_delimited_query_values(raw_query: Option<&str>, expected_key: &str) -> Vec<String> {
    let Some(raw_query) = raw_query else {
        return Vec::new();
    };

    let mut values = Vec::new();
    for (key, value) in url::form_urlencoded::parse(raw_query.as_bytes()) {
        if !key.eq_ignore_ascii_case(expected_key) {
            continue;
        }
        values.extend(
            value
                .split(',')
                .filter_map(normalized_str)
                .map(str::to_string),
        );
    }
    values
}

fn normalized_owned(value: Option<String>) -> Option<String> {
    value.and_then(|value| {
        let value = value.trim().to_string();
        (!value.is_empty()).then_some(value)
    })
}

fn normalized_unpadded_owned(value: Option<String>) -> Option<String> {
    value.and_then(|value| (!value.trim().is_empty() && value.trim() == value).then_some(value))
}

fn normalized_str(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()).then_some(value)
}

fn user_views_response(
    state: &ApiState,
    actor: &ActorContext,
    user_id: UserId,
    query: &UserViewsQuery,
    preset_view_values: &[String],
) -> Response {
    if let Err(response) = ensure_requested_user_visible(state, actor, user_id) {
        return response;
    }
    let server_id = match state.app.installation_id() {
        Ok(server_id) => server_id,
        Err(error) => {
            warn!(%error, "failed to resolve installation id for jellyfin-compatible user views");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let roots = match state.app.library_roots(actor) {
        Ok(roots) => roots,
        Err(error) => {
            warn!(%error, %user_id, "failed to list roots for jellyfin-compatible user views");
            return StatusCode::FORBIDDEN.into_response();
        }
    };
    let show_paths = state.app.may_see_file_locations(actor);
    let paths_by_id = roots
        .iter()
        .filter(|_| show_paths)
        .map(|root| (root.id, root.path.clone()))
        .collect::<HashMap<_, _>>();
    let enabled_library_ids = roots
        .iter()
        .filter(|root| root.enabled)
        .map(|root| root.id)
        .collect::<HashSet<_>>();
    let collection_types_by_id = roots
        .into_iter()
        .filter_map(|root| {
            root.collection_type
                .map(|collection_type| (root.id, collection_type))
        })
        .collect::<HashMap<_, _>>();
    let libraries = match state.app.player_libraries(actor) {
        Ok(libraries) => libraries,
        Err(error) => {
            warn!(%error, %user_id, "failed to list libraries for jellyfin-compatible user views");
            return StatusCode::FORBIDDEN.into_response();
        }
    };
    let _include_hidden = query.include_hidden.unwrap_or(false);
    let _include_external_content = query.include_external_content.unwrap_or(false);
    let preset_views = preset_views_filter(preset_view_values);
    let items = libraries
        .into_iter()
        .filter(|library| enabled_library_ids.contains(&library.id))
        .filter(|library| {
            user_view_matches_presets(library, &collection_types_by_id, &preset_views)
        })
        .map(|library| user_view_item(library, &server_id, &paths_by_id, &collection_types_by_id))
        .collect::<Vec<_>>();

    (
        StatusCode::OK,
        Json(UserViewsResponse {
            total_record_count: items.len(),
            start_index: 0,
            items,
        }),
    )
        .into_response()
}

fn enabled_library_ids(
    state: &ApiState,
    actor: &ActorContext,
    user_id: UserId,
) -> std::result::Result<HashSet<LibraryId>, Response> {
    state
        .app
        .library_roots(actor)
        .map(|roots| {
            roots
                .into_iter()
                .filter(|root| root.enabled)
                .map(|root| root.id)
                .collect()
        })
        .map_err(|error| {
            warn!(%error, %user_id, "failed to list roots for jellyfin-compatible grouping options");
            StatusCode::FORBIDDEN.into_response()
        })
}

fn grouping_options_response(state: &ApiState, actor: &ActorContext, user_id: UserId) -> Response {
    if let Err(response) = ensure_requested_user_visible(state, actor, user_id) {
        return response;
    }
    let enabled_library_ids = match enabled_library_ids(state, actor, user_id) {
        Ok(enabled_library_ids) => enabled_library_ids,
        Err(response) => return response,
    };
    let libraries = match state.app.player_libraries(actor) {
        Ok(libraries) => libraries,
        Err(error) => {
            warn!(%error, %user_id, "failed to list libraries for jellyfin-compatible grouping options");
            return StatusCode::FORBIDDEN.into_response();
        }
    };
    let mut options = libraries
        .into_iter()
        .filter(|library| enabled_library_ids.contains(&library.id))
        .map(|library| GroupingOptionResponse {
            name: library.name,
            id: jellyfin_guid_string(&library.id),
        })
        .collect::<Vec<_>>();
    options.sort_by(|left, right| left.name.cmp(&right.name));

    (StatusCode::OK, Json(options)).into_response()
}

fn user_view_item(
    library: PlayerLibrary,
    server_id: &str,
    paths_by_id: &HashMap<volt_model::identity::ids::LibraryId, String>,
    collection_types_by_id: &HashMap<volt_model::identity::ids::LibraryId, String>,
) -> UserViewItemResponse {
    let id = jellyfin_guid_string(&library.id);
    let collection_type =
        user_view_collection_type(library.kind, library.id, collection_types_by_id);
    UserViewItemResponse {
        name: library.name.clone(),
        server_id: server_id.to_string(),
        id: id.clone(),
        item_type: "CollectionFolder",
        media_type: "Unknown",
        is_folder: true,
        path: paths_by_id.get(&library.id).cloned(),
        collection_type,
        sort_name: library.name,
        image_tags: BTreeMap::new(),
        backdrop_image_tags: Vec::new(),
        user_data: UserViewItemDataResponse {
            playback_position_ticks: 0,
            play_count: 0,
            is_favorite: false,
            played: false,
        },
        premiere_date: None,
        defaults: BaseItemDtoDefaultFields::with_display_preferences_id(id),
    }
}

fn jellyfin_guid_string(id: impl std::fmt::Display) -> String {
    let mut value = id.to_string();
    value.retain(|ch| ch != '-');
    value
}

fn jellyfin_guid_matches(id: impl std::fmt::Display, expected: &str) -> bool {
    id.to_string().eq_ignore_ascii_case(expected)
        || jellyfin_guid_string(id).eq_ignore_ascii_case(expected)
}

fn user_view_matches_presets(
    library: &PlayerLibrary,
    collection_types_by_id: &HashMap<volt_model::identity::ids::LibraryId, String>,
    preset_views: &[String],
) -> bool {
    if preset_views.is_empty() {
        return true;
    }

    user_view_collection_type(library.kind, library.id, collection_types_by_id)
        .as_deref()
        .is_some_and(|collection_type| {
            preset_views
                .iter()
                .any(|preset| preset.eq_ignore_ascii_case(collection_type))
        })
}

fn preset_views_filter(values: &[String]) -> Vec<String> {
    values
        .iter()
        .flat_map(|value| value.split(','))
        .filter_map(normalized_str)
        .map(str::to_ascii_lowercase)
        .collect()
}

fn user_view_collection_type(
    kind: PlayerLibraryKind,
    library_id: LibraryId,
    collection_types_by_id: &HashMap<volt_model::identity::ids::LibraryId, String>,
) -> Option<String> {
    collection_types_by_id
        .get(&library_id)
        .cloned()
        .or_else(|| {
            match kind {
                PlayerLibraryKind::Movies => Some("movies"),
                PlayerLibraryKind::Series => Some("tvshows"),
                PlayerLibraryKind::Mixed => None,
            }
            .map(str::to_string)
        })
}

fn requested_user_id(
    actor: &ActorContext,
    requested_user_id: Option<&str>,
) -> std::result::Result<UserId, Response> {
    match requested_user_id.filter(|user_id| !user_id.is_empty()) {
        Some(user_id) => user_id
            .parse::<UserId>()
            .map_err(|_| StatusCode::BAD_REQUEST.into_response()),
        None => actor
            .user_id()
            .ok_or_else(|| StatusCode::UNAUTHORIZED.into_response()),
    }
}

fn ensure_requested_user_visible(
    state: &ApiState,
    actor: &ActorContext,
    user_id: UserId,
) -> std::result::Result<(), Response> {
    if actor.is_system || actor.user.as_ref().is_some_and(|user| user.id == user_id) {
        return Ok(());
    }

    match state.app.user(actor, user_id) {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(StatusCode::NOT_FOUND.into_response()),
        Err(error) => {
            warn!(%error, %user_id, "failed to load user for jellyfin-compatible library view");
            Err(StatusCode::FORBIDDEN.into_response())
        }
    }
}

fn authenticated_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> std::result::Result<ActorContext, Response> {
    let request_is_remote = is_away_from_home(peer_addr);
    let actor = request_actor(&state.app, headers, request_is_remote)?;
    if !actor.is_authenticated() && !actor.is_system {
        return Err(StatusCode::UNAUTHORIZED.into_response());
    }
    Ok(actor)
}

fn first_setup_or_authenticated_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> std::result::Result<ActorContext, Response> {
    match state.app.owner_bootstrap_allowed() {
        // First-run setup is only open to the operator on the server itself.
        Ok(true) if !is_remote_request(peer_addr) => return Ok(state.app.system_actor()),
        Ok(true) => return Err(StatusCode::FORBIDDEN.into_response()),
        Ok(false) => {}
        Err(error) => {
            warn!(%error, "failed to resolve first-time setup state for library options");
            return Err(StatusCode::INTERNAL_SERVER_ERROR.into_response());
        }
    }

    authenticated_actor(state, headers, peer_addr)
}

fn first_setup_or_admin_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> std::result::Result<ActorContext, Response> {
    match state.app.owner_bootstrap_allowed() {
        // First-run setup is only open to the operator on the server itself.
        Ok(true) if !is_remote_request(peer_addr) => return Ok(state.app.system_actor()),
        Ok(true) => return Err(StatusCode::FORBIDDEN.into_response()),
        Ok(false) => {}
        Err(error) => {
            warn!(%error, "failed to resolve first-time setup state for virtual folders");
            return Err(StatusCode::INTERNAL_SERVER_ERROR.into_response());
        }
    }

    admin_actor(state, headers, peer_addr)
}

fn admin_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> std::result::Result<ActorContext, Response> {
    let request_is_remote = is_away_from_home(peer_addr);
    let actor = request_actor(&state.app, headers, request_is_remote)?;
    if !actor.is_authenticated() && !actor.is_system {
        return Err(StatusCode::UNAUTHORIZED.into_response());
    }
    if !actor.is_admin() && !actor.is_system {
        return Err(StatusCode::FORBIDDEN.into_response());
    }
    Ok(actor)
}
