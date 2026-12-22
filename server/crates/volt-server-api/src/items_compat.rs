use axum::Json;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path as AxumPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use tracing::warn;
use volt_model::identity::ids::{EpisodeId, LibraryId, MovieId, SeasonId, SeriesId, UserId};
use volt_model::library::MetadataExternalRef;
use volt_model::playback::model::PlaybackItemKind;
use volt_model::player::{
    ContinueWatchingEntry, PlayerEpisodeEntry, PlayerLibrary, PlayerLibraryKind,
    PlayerSeasonDetail, PlayerSeasonSummary, PlayerTitleCard, PlayerTitleDetail, PlayerTitleKind,
    PlayerUserItemData,
};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::library::commands::{
    UpdateEpisodeMetadata, UpdateMovieMetadata, UpdateSeasonMetadata, UpdateSeriesMetadata,
};
use volt_server_core::library::model::{
    DEFAULT_LIBRARY_BROWSE_PAGE_LIMIT, LibraryBrowsePage,
};

use crate::base_item_dto::BaseItemDtoDefaultFields;
use crate::images_compat::image_tag;
use crate::item_lookup_compat::{LookupItemKind, lookup_item_kind};

mod collections;
mod companion;
mod delete;
mod listing;
mod lookup;
mod metadata;
pub(crate) mod music;
mod query;
mod request;

pub(crate) use collections::item_collections_handler;
pub(crate) use companion::{
    intros_handler, legacy_intros_handler, legacy_local_trailers_handler,
    legacy_special_features_handler, local_trailers_handler, special_features_handler,
    theme_media_handler, theme_songs_handler, theme_videos_handler,
};
pub(crate) use delete::{delete_item_handler, delete_items_handler};
use listing::{Scope, list_items, needs_listing, requested_ids};
use lookup::{ItemLookup, all_title_cards_for_library, item_lookup};
pub(crate) use metadata::{metadata_editor_handler, update_item_content_type_handler};
pub(crate) use query::ItemsQuery;
pub(crate) use request::ensure_item_visible;
use request::{
    authenticated_actor, browse_page, elevated_actor, ensure_requested_user_visible,
    include_user_data, installation_id, normalized_query_value, parent_filter,
    player_home_for_request, requested_user_id,
};

use crate::schema::ApiState;

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct ItemsResponse {
    items: Vec<ItemResponse>,
    total_record_count: u64,
    start_index: u32,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UpdateItemRequest {
    #[serde(alias = "Name")]
    name: Option<String>,
    #[serde(alias = "ForcedSortName")]
    forced_sort_name: Option<String>,
    #[serde(alias = "SortName")]
    sort_name: Option<String>,
    #[serde(alias = "Overview")]
    overview: Option<String>,
    #[serde(alias = "ProductionYear")]
    production_year: Option<u16>,
    #[serde(alias = "IndexNumber")]
    index_number: Option<u32>,
    #[serde(alias = "ParentIndexNumber")]
    parent_index_number: Option<u32>,
    #[serde(alias = "PremiereDate")]
    premiere_date: Option<String>,
    #[serde(alias = "ImageUrl")]
    image_url: Option<String>,
    #[serde(default, alias = "Genres")]
    genres: Vec<String>,
    #[serde(default, alias = "ProviderIds")]
    provider_ids: BTreeMap<String, String>,
}

impl UpdateItemRequest {
    fn into_movie_update(self) -> Option<UpdateMovieMetadata> {
        let sort_title = self.sort_title();
        let title = non_empty_string(self.name?)?;
        Some(UpdateMovieMetadata {
            title,
            sort_title,
            summary: self.overview.and_then(non_empty_string),
            release_year: self.production_year,
            genres: Some(self.genres),
            external_refs: provider_ids_to_external_refs(self.provider_ids),
        })
    }

    fn into_series_update(self) -> Option<UpdateSeriesMetadata> {
        let sort_title = self.sort_title();
        let title = non_empty_string(self.name?)?;
        Some(UpdateSeriesMetadata {
            title,
            sort_title,
            summary: self.overview.and_then(non_empty_string),
            release_year: self.production_year,
            first_aired_on: self
                .premiere_date
                .as_deref()
                .and_then(normalized_date_string),
            image_url: self.image_url.and_then(non_empty_string),
            external_refs: provider_ids_to_external_refs(self.provider_ids),
        })
    }

    fn into_season_update(self) -> UpdateSeasonMetadata {
        UpdateSeasonMetadata {
            title: self.name.and_then(non_empty_string),
            season_number: self.index_number,
            external_refs: provider_ids_to_external_refs(self.provider_ids),
        }
    }

    fn into_episode_update(self) -> Option<UpdateEpisodeMetadata> {
        let title = non_empty_string(self.name?)?;
        Some(UpdateEpisodeMetadata {
            title,
            summary: self.overview.and_then(non_empty_string),
            season_number: self.parent_index_number,
            episode_number: self.index_number,
            aired_on: self
                .premiere_date
                .as_deref()
                .and_then(normalized_date_string),
            external_refs: provider_ids_to_external_refs(self.provider_ids),
        })
    }

    fn sort_title(&self) -> Option<String> {
        self.forced_sort_name
            .as_ref()
            .and_then(|value| non_empty_string(value.clone()))
            .or_else(|| {
                self.sort_name
                    .as_ref()
                    .and_then(|value| non_empty_string(value.clone()))
            })
    }
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct ItemResponse {
    name: String,
    server_id: String,
    id: String,
    #[serde(rename = "Type")]
    item_type: &'static str,
    is_folder: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    media_type: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    collection_type: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    overview: Option<String>,
    sort_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    production_year: Option<u16>,
    premiere_date: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    series_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    series_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    season_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    index_number: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_index_number: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    run_time_ticks: Option<u64>,
    image_tags: BTreeMap<String, String>,
    backdrop_image_tags: Vec<String>,
    provider_ids: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    child_count: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    recursive_item_count: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    user_data: Option<ItemUserDataResponse>,
    #[serde(flatten)]
    defaults: BaseItemDtoDefaultFields,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct ItemUserDataResponse {
    playback_position_ticks: u64,
    play_count: u32,
    is_favorite: bool,
    played: bool,
}

#[derive(Debug, Default, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct ItemCountsResponse {
    movie_count: u64,
    series_count: u64,
    episode_count: u64,
    artist_count: u64,
    program_count: u64,
    trailer_count: u64,
    song_count: u64,
    album_count: u64,
    music_video_count: u64,
    box_set_count: u64,
    book_count: u64,
    item_count: u64,
}

pub(crate) async fn root_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    query: ItemsQuery,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match requested_user_id(&actor, query.user_id.as_deref()) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    if let Err(response) = ensure_requested_user_visible(&state, &actor, user_id) {
        return response;
    }
    let server_id = match installation_id(&state, "root folder") {
        Ok(server_id) => server_id,
        Err(response) => return response,
    };

    (
        StatusCode::OK,
        Json(root_item(&server_id, include_user_data(&query))),
    )
        .into_response()
}

pub(crate) async fn legacy_root_handler(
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
    if let Err(response) = ensure_requested_user_visible(&state, &actor, user_id) {
        return response;
    }
    let server_id = match installation_id(&state, "legacy root folder") {
        Ok(server_id) => server_id,
        Err(response) => return response,
    };

    (StatusCode::OK, Json(root_item(&server_id, true))).into_response()
}

pub(crate) async fn items_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    query: ItemsQuery,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match requested_user_id(&actor, query.user_id.as_deref()) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    items_response(&state, &actor, user_id, &query)
}

pub(crate) async fn legacy_items_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(user_id): AxumPath<String>,
    query: ItemsQuery,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match user_id.parse::<UserId>() {
        Ok(user_id) => user_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    items_response(&state, &actor, user_id, &query)
}

pub(crate) async fn latest_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    query: ItemsQuery,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match requested_user_id(&actor, query.user_id.as_deref()) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    latest_response(&state, &actor, user_id, &query)
}

pub(crate) async fn legacy_latest_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(user_id): AxumPath<String>,
    query: ItemsQuery,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match user_id.parse::<UserId>() {
        Ok(user_id) => user_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    latest_response(&state, &actor, user_id, &query)
}

pub(crate) async fn resume_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    query: ItemsQuery,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match requested_user_id(&actor, query.user_id.as_deref()) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    resume_response(&state, &actor, user_id, &query)
}

pub(crate) async fn legacy_resume_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(user_id): AxumPath<String>,
    query: ItemsQuery,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match user_id.parse::<UserId>() {
        Ok(user_id) => user_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    resume_response(&state, &actor, user_id, &query)
}

pub(crate) async fn counts_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    query: ItemsQuery,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match requested_user_id(&actor, query.user_id.as_deref()) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    counts_response(&state, &actor, user_id, &query)
}

pub(crate) async fn similar_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    query: ItemsQuery,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match requested_user_id(&actor, query.user_id.as_deref()) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    similar_response(&state, &actor, user_id, item_id.as_str(), &query)
}

pub(crate) async fn item_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    query: ItemsQuery,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match requested_user_id(&actor, query.user_id.as_deref()) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    item_response(&state, &actor, user_id, item_id.as_str(), &query)
}

pub(crate) async fn update_item_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    body: Bytes,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let payload = match update_item_request_body(&body) {
        Ok(payload) => payload,
        Err(response) => return response,
    };
    let kind = match lookup_item_kind(&state, &actor, &item_id) {
        Ok(Some(kind)) => kind,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(response) => return response,
    };

    match kind {
        LookupItemKind::Movie => {
            let movie_id = match item_id.parse::<MovieId>() {
                Ok(movie_id) => movie_id,
                Err(_) => return StatusCode::BAD_REQUEST.into_response(),
            };
            let Some(update) = payload.into_movie_update() else {
                return StatusCode::BAD_REQUEST.into_response();
            };
            match state.app.update_movie_metadata(&actor, movie_id, update) {
                Ok(Some(_)) => StatusCode::NO_CONTENT.into_response(),
                Ok(None) => StatusCode::NOT_FOUND.into_response(),
                Err(error) => {
                    warn!(%error, %item_id, "failed to update jellyfin-compatible movie metadata");
                    StatusCode::FORBIDDEN.into_response()
                }
            }
        }
        LookupItemKind::Series => {
            let series_id = match item_id.parse::<SeriesId>() {
                Ok(series_id) => series_id,
                Err(_) => return StatusCode::BAD_REQUEST.into_response(),
            };
            let Some(update) = payload.into_series_update() else {
                return StatusCode::BAD_REQUEST.into_response();
            };
            match state.app.update_series_metadata(&actor, series_id, update) {
                Ok(Some(_)) => StatusCode::NO_CONTENT.into_response(),
                Ok(None) => StatusCode::NOT_FOUND.into_response(),
                Err(error) => {
                    warn!(%error, %item_id, "failed to update jellyfin-compatible series metadata");
                    StatusCode::FORBIDDEN.into_response()
                }
            }
        }
        LookupItemKind::Season => {
            let season_id = match item_id.parse::<SeasonId>() {
                Ok(season_id) => season_id,
                Err(_) => return StatusCode::BAD_REQUEST.into_response(),
            };
            match state
                .app
                .update_season_metadata(&actor, season_id, payload.into_season_update())
            {
                Ok(Some(_)) => StatusCode::NO_CONTENT.into_response(),
                Ok(None) => StatusCode::NOT_FOUND.into_response(),
                Err(error) => {
                    warn!(%error, %item_id, "failed to update jellyfin-compatible season metadata");
                    StatusCode::FORBIDDEN.into_response()
                }
            }
        }
        LookupItemKind::Episode => {
            let episode_id = match item_id.parse::<EpisodeId>() {
                Ok(episode_id) => episode_id,
                Err(_) => return StatusCode::BAD_REQUEST.into_response(),
            };
            let Some(update) = payload.into_episode_update() else {
                return StatusCode::BAD_REQUEST.into_response();
            };
            match state
                .app
                .update_episode_metadata(&actor, episode_id, update)
            {
                Ok(Some(_)) => StatusCode::NO_CONTENT.into_response(),
                Ok(None) => StatusCode::NOT_FOUND.into_response(),
                Err(error) => {
                    warn!(%error, %item_id, "failed to update jellyfin-compatible episode metadata");
                    StatusCode::FORBIDDEN.into_response()
                }
            }
        }
        LookupItemKind::CollectionFolder => StatusCode::BAD_REQUEST.into_response(),
    }
}

pub(crate) async fn legacy_item_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath((user_id, item_id)): AxumPath<(String, String)>,
    query: ItemsQuery,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match user_id.parse::<UserId>() {
        Ok(user_id) => user_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    item_response(&state, &actor, user_id, item_id.as_str(), &query)
}

pub(crate) async fn ancestors_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    query: ItemsQuery,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let user_id = match requested_user_id(&actor, query.user_id.as_deref()) {
        Ok(user_id) => user_id,
        Err(response) => return response,
    };
    ancestors_response(&state, &actor, user_id, item_id.as_str(), &query)
}

fn ancestors_response(
    state: &ApiState,
    actor: &ActorContext,
    user_id: UserId,
    item_id: &str,
    query: &ItemsQuery,
) -> Response {
    if let Err(response) = ensure_requested_user_visible(state, actor, user_id) {
        return response;
    }

    let server_id = match installation_id(state, "item ancestors") {
        Ok(server_id) => server_id,
        Err(response) => return response,
    };
    let lookup = match item_lookup(state, actor, item_id) {
        Ok(Some(lookup)) => lookup,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(response) => return response,
    };
    let include_user_data = include_user_data(query);
    let items = match lookup {
        ItemLookup::Library(_) => vec![root_item(&server_id, include_user_data)],
        ItemLookup::Title(found) => vec![
            library_item(&found.library, &server_id, include_user_data),
            root_item(&server_id, include_user_data),
        ],
        ItemLookup::Season(found) => vec![
            title_detail_item(state, actor, found.series, &server_id, include_user_data),
            library_item(&found.library, &server_id, include_user_data),
            root_item(&server_id, include_user_data),
        ],
        ItemLookup::Episode(found) => vec![
            season_ancestor_item(
                &found.series,
                jellyfin_guid_string(found.season.season_id),
                found.season.season_slug.as_str(),
                found.season.season_title.as_str(),
                found.season.season_number,
                found.season.episodes.len() as u32,
                &server_id,
                include_user_data,
            ),
            title_detail_item(state, actor, found.series, &server_id, include_user_data),
            library_item(&found.library, &server_id, include_user_data),
            root_item(&server_id, include_user_data),
        ],
    };

    (StatusCode::OK, Json(items)).into_response()
}

fn items_response(
    state: &ApiState,
    actor: &ActorContext,
    user_id: UserId,
    query: &ItemsQuery,
) -> Response {
    if let Err(response) = ensure_requested_user_visible(state, actor, user_id) {
        return response;
    }
    let server_id = match installation_id(state, "items query") {
        Ok(server_id) => server_id,
        Err(response) => return response,
    };
    let page = match browse_page(query) {
        Ok(page) => page,
        Err(response) => return response,
    };
    if let Some(ids) = query.ids.as_deref() {
        let Some(ids) = requested_ids(ids) else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        return listed_response(state, actor, query, &server_id, Scope::Items(ids));
    }
    let libraries = match state.app.player_libraries(actor) {
        Ok(libraries) => libraries,
        Err(error) => {
            warn!(%error, %user_id, "failed to list libraries for jellyfin-compatible items");
            return StatusCode::FORBIDDEN.into_response();
        }
    };

    if let Some(search_term) = normalized_query_value(query.search_term.as_deref()) {
        return search_items_response(
            state,
            actor,
            query,
            &server_id,
            &libraries,
            search_term,
            page,
        );
    }

    if let Some(parent_id) = normalized_query_value(query.parent_id.as_deref()) {
        return library_items_response(
            state, actor, query, &server_id, &libraries, parent_id, page,
        );
    }

    if query.recursive == Some(true) || needs_listing(query) {
        let libraries = libraries
            .into_iter()
            .filter(|library| library_allowed(library, query))
            .collect();
        return listed_response(
            state,
            actor,
            query,
            &server_id,
            Scope::Libraries(libraries),
        );
    }

    root_children_response(query, &server_id, &libraries, page.offset)
}

fn item_response(
    state: &ApiState,
    actor: &ActorContext,
    user_id: UserId,
    item_id: &str,
    query: &ItemsQuery,
) -> Response {
    if let Err(response) = ensure_requested_user_visible(state, actor, user_id) {
        return response;
    }
    let server_id = match installation_id(state, "item detail") {
        Ok(server_id) => server_id,
        Err(response) => return response,
    };
    if item_id.parse::<LibraryId>().is_err() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let lookup = match item_lookup(state, actor, item_id) {
        Ok(Some(lookup)) => lookup,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(response) => return response,
    };
    let include_user_data = include_user_data(query);
    let item = match lookup {
        ItemLookup::Library(library) => library_item(&library, &server_id, include_user_data),
        ItemLookup::Title(found) => {
            match state
                .app
                .player_title(actor, &found.library.slug, &found.card.title_slug)
            {
                Ok(Some(detail)) => {
                    title_detail_item(state, actor, detail, &server_id, include_user_data)
                }
                Ok(None) => title_item(
                    state,
                    actor,
                    found.card,
                    jellyfin_guid_string(found.library.id),
                    &server_id,
                    include_user_data,
                ),
                Err(error) => {
                    warn!(
                        %error,
                        library_id = %found.library.id,
                        item_id,
                        "failed to load jellyfin-compatible item detail"
                    );
                    return StatusCode::FORBIDDEN.into_response();
                }
            }
        }
        ItemLookup::Season(found) => {
            let Some(season) = found
                .series
                .seasons
                .iter()
                .find(|season| jellyfin_guid_matches(season.season_id, item_id))
            else {
                return StatusCode::NOT_FOUND.into_response();
            };
            season_item(&found.series, season, &server_id, include_user_data)
        }
        ItemLookup::Episode(found) => episode_item(
            state,
            actor,
            &found.series,
            &found.season,
            &found.episode,
            &server_id,
            include_user_data,
        ),
    };

    (StatusCode::OK, Json(item)).into_response()
}

fn root_children_response(
    query: &ItemsQuery,
    server_id: &str,
    libraries: &[PlayerLibrary],
    start_index: u32,
) -> Response {
    let include_user_data = include_user_data(query);
    let mut items = libraries
        .iter()
        .filter(|library| library_allowed(library, query))
        .map(|library| library_item(library, server_id, include_user_data))
        .collect::<Vec<_>>();
    let total_record_count = items.len() as u64;
    items = page_vec(
        items,
        start_index,
        query.limit.unwrap_or(DEFAULT_LIBRARY_BROWSE_PAGE_LIMIT),
    );

    (
        StatusCode::OK,
        Json(ItemsResponse {
            items,
            total_record_count,
            start_index,
        }),
    )
        .into_response()
}

fn library_items_response(
    state: &ApiState,
    actor: &ActorContext,
    query: &ItemsQuery,
    server_id: &str,
    libraries: &[PlayerLibrary],
    parent_id: &str,
    page: LibraryBrowsePage,
) -> Response {
    let library_id = match parent_id.parse::<LibraryId>() {
        Ok(library_id) => library_id,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let Some(library) = libraries.iter().find(|library| library.id == library_id) else {
        // Apps open a series or season by listing what is inside it.
        let scope = match item_lookup(state, actor, parent_id) {
            Ok(Some(ItemLookup::Title(found))) => state
                .app
                .player_title(actor, &found.library.slug, &found.card.title_slug)
                .map(|detail| detail.map(|detail| Scope::Series(detail.into()))),
            Ok(Some(ItemLookup::Season(found))) => {
                let slug = found
                    .series
                    .seasons
                    .iter()
                    .find(|season| jellyfin_guid_matches(season.season_id, parent_id))
                    .map(|season| season.season_slug.clone())
                    .unwrap_or_default();
                state
                    .app
                    .player_season(actor, &found.library.slug, &found.series.title_slug, &slug)
                    .map(|season| season.map(|season| Scope::Season(found.series.into(), season)))
            }
            Ok(_) => Ok(None),
            Err(response) => return response,
        };
        return match scope {
            Ok(Some(scope)) => listed_response(state, actor, query, server_id, scope),
            Ok(None) => StatusCode::NOT_FOUND.into_response(),
            Err(error) => {
                warn!(%error, parent_id, "failed to open jellyfin-compatible parent item");
                StatusCode::FORBIDDEN.into_response()
            }
        };
    };
    if !library_allowed(library, query) {
        return empty_items_response(page.offset);
    }
    // The page query covers a plain listing of up to one page. Everything else is
    // gathered first, so filters and totals agree and no title is cut off.
    if needs_listing(query)
        || query.limit.is_none_or(|limit| limit != page.limit)
        || matches!(library.kind, PlayerLibraryKind::Mixed) && query.include_item_types.is_some()
    {
        return listed_response(
            state,
            actor,
            query,
            server_id,
            Scope::Libraries(vec![library.clone()]),
        );
    }

    let page_result = match state.app.player_library(actor, &library.slug, page.clone()) {
        Ok(Some(page_result)) => page_result,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            warn!(%error, library_id = %library.id, "failed to list jellyfin-compatible child items");
            return StatusCode::FORBIDDEN.into_response();
        }
    };
    let include_user_data = include_user_data(query);
    let items = page_result
        .items
        .into_iter()
        .filter(|card| title_allowed(card.kind, query))
        .map(|card| {
            title_item(
                state,
                actor,
                card,
                jellyfin_guid_string(library.id),
                server_id,
                include_user_data,
            )
        })
        .collect::<Vec<_>>();

    (
        StatusCode::OK,
        Json(ItemsResponse {
            items,
            total_record_count: page_result.total_count,
            start_index: page.offset,
        }),
    )
        .into_response()
}

fn search_items_response(
    state: &ApiState,
    actor: &ActorContext,
    query: &ItemsQuery,
    server_id: &str,
    libraries: &[PlayerLibrary],
    search_term: &str,
    page: LibraryBrowsePage,
) -> Response {
    let parent_filter = match normalized_query_value(query.parent_id.as_deref()) {
        Some(parent_id) => match parent_id.parse::<LibraryId>() {
            Ok(parent_id) => Some(parent_id),
            Err(_) => return StatusCode::BAD_REQUEST.into_response(),
        },
        None => None,
    };
    if parent_filter
        .is_some_and(|parent_id| !libraries.iter().any(|library| library.id == parent_id))
    {
        return StatusCode::NOT_FOUND.into_response();
    }

    let search = match state.app.player_search(actor, search_term, page.clone()) {
        Ok(search) => search,
        Err(error) => {
            warn!(%error, "failed to search jellyfin-compatible items");
            return StatusCode::FORBIDDEN.into_response();
        }
    };
    let include_user_data = include_user_data(query);
    let mut total_record_count = 0_u64;
    let mut items = Vec::new();
    for library_result in search.libraries {
        if parent_filter.is_some_and(|parent_id| library_result.library.id != parent_id) {
            continue;
        }
        if !library_allowed(&library_result.library, query) {
            continue;
        }
        total_record_count += library_result.total_count;
        let parent_id = jellyfin_guid_string(library_result.library.id);
        items.extend(
            library_result
                .items
                .into_iter()
                .filter(|card| title_allowed(card.kind, query))
                .map(|card| {
                    title_item(
                        state,
                        actor,
                        card,
                        parent_id.clone(),
                        server_id,
                        include_user_data,
                    )
                }),
        );
    }

    (
        StatusCode::OK,
        Json(ItemsResponse {
            items,
            total_record_count,
            start_index: page.offset,
        }),
    )
        .into_response()
}

fn listed_response(
    state: &ApiState,
    actor: &ActorContext,
    query: &ItemsQuery,
    server_id: &str,
    scope: Scope,
) -> Response {
    match list_items(
        state,
        actor,
        query,
        server_id,
        scope,
        include_user_data(query),
    ) {
        Ok((items, total_record_count)) => (
            StatusCode::OK,
            Json(ItemsResponse {
                items,
                total_record_count,
                start_index: query.start_index.unwrap_or(0),
            }),
        )
            .into_response(),
        Err(response) => response,
    }
}

fn latest_response(
    state: &ApiState,
    actor: &ActorContext,
    user_id: UserId,
    query: &ItemsQuery,
) -> Response {
    if let Err(response) = ensure_requested_user_visible(state, actor, user_id) {
        return response;
    }
    let server_id = match installation_id(state, "latest items") {
        Ok(server_id) => server_id,
        Err(response) => return response,
    };
    let parent_filter = match parent_filter(query) {
        Ok(parent_filter) => parent_filter,
        Err(response) => return response,
    };
    let page =
        match LibraryBrowsePage::new(query.limit.unwrap_or(20), query.start_index.unwrap_or(0)) {
            Ok(page) => page,
            Err(_) => return StatusCode::BAD_REQUEST.into_response(),
        };
    let home = match player_home_for_request(state, actor, user_id, "latest items") {
        Ok(home) => home,
        Err(response) => return response,
    };
    let include_user_data = include_user_data(query);
    let mut items = Vec::new();
    for rail in home.recent_rails {
        if parent_filter.is_some_and(|parent_id| parent_id != rail.library.id) {
            continue;
        }
        items.extend(
            rail.items
                .into_iter()
                .filter(|card| title_allowed(card.kind, query))
                .filter(|card| user_data_filters_match(card.user_data.as_ref(), query))
                .map(|card| {
                    title_item(
                        state,
                        actor,
                        card,
                        jellyfin_guid_string(rail.library.id),
                        &server_id,
                        include_user_data,
                    )
                }),
        );
    }

    (
        StatusCode::OK,
        Json(page_vec(items, page.offset, page.limit)),
    )
        .into_response()
}

fn resume_response(
    state: &ApiState,
    actor: &ActorContext,
    user_id: UserId,
    query: &ItemsQuery,
) -> Response {
    if let Err(response) = ensure_requested_user_visible(state, actor, user_id) {
        return response;
    }
    let server_id = match installation_id(state, "resume items") {
        Ok(server_id) => server_id,
        Err(response) => return response,
    };
    let page = match browse_page(query) {
        Ok(page) => page,
        Err(response) => return response,
    };
    let parent_filter = match parent_filter(query) {
        Ok(parent_filter) => parent_filter,
        Err(response) => return response,
    };
    let home = match player_home_for_request(state, actor, user_id, "resume items") {
        Ok(home) => home,
        Err(response) => return response,
    };
    let search_term = normalized_query_value(query.search_term.as_deref())
        .map(|value| value.to_ascii_lowercase());
    let include_user_data = include_user_data(query);
    let mut items = home
        .continue_watching
        .into_iter()
        .filter(|entry| parent_filter.is_none_or(|parent_id| parent_id == entry.library_id))
        .filter(|entry| playback_item_allowed(entry.item_kind, query))
        .filter(|entry| user_data_filters_match(entry.user_data.as_ref(), query))
        .filter(|entry| {
            search_term.as_ref().is_none_or(|term| {
                entry.title.to_ascii_lowercase().contains(term)
                    || entry.playable_title.to_ascii_lowercase().contains(term)
            })
        })
        .map(|entry| resume_item(entry, &server_id, include_user_data))
        .collect::<Vec<_>>();
    let total_record_count = items.len() as u64;
    items = page_vec(items, page.offset, page.limit);

    (
        StatusCode::OK,
        Json(ItemsResponse {
            items,
            total_record_count,
            start_index: page.offset,
        }),
    )
        .into_response()
}

fn counts_response(
    state: &ApiState,
    actor: &ActorContext,
    user_id: UserId,
    query: &ItemsQuery,
) -> Response {
    if let Err(response) = ensure_requested_user_visible(state, actor, user_id) {
        return response;
    }
    let libraries = match state.app.player_libraries(actor) {
        Ok(libraries) => libraries,
        Err(error) => {
            warn!(%error, %user_id, "failed to list libraries for jellyfin-compatible item counts");
            return StatusCode::FORBIDDEN.into_response();
        }
    };
    let mut counts = ItemCountsResponse::default();

    for library in libraries {
        let cards = match all_title_cards_for_library(state, actor, &library, "item counts") {
            Ok(cards) => cards,
            Err(response) => return response,
        };
        for card in cards {
            match card.kind {
                PlayerTitleKind::Movie => {
                    if user_data_filters_match(card.user_data.as_ref(), query) {
                        counts.movie_count += 1;
                    }
                }
                PlayerTitleKind::Series => {
                    if user_data_filters_match(card.user_data.as_ref(), query) {
                        counts.series_count += 1;
                    }
                    counts.episode_count +=
                        series_episode_count(state, actor, &library, &card, query);
                }
            }
        }
    }
    (counts.artist_count, counts.album_count, counts.song_count) = music::totals(state, actor);
    counts.item_count = counts.movie_count
        + counts.series_count
        + counts.episode_count
        + counts.album_count
        + counts.song_count;

    (StatusCode::OK, Json(counts)).into_response()
}

fn similar_response(
    state: &ApiState,
    actor: &ActorContext,
    user_id: UserId,
    item_id: &str,
    query: &ItemsQuery,
) -> Response {
    if let Err(response) = ensure_requested_user_visible(state, actor, user_id) {
        return response;
    }
    let server_id = match installation_id(state, "similar items") {
        Ok(server_id) => server_id,
        Err(response) => return response,
    };
    let lookup = match item_lookup(state, actor, item_id) {
        Ok(Some(lookup)) => lookup,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(response) => return response,
    };
    let include_user_data = include_user_data(query);
    let limit = query.limit.unwrap_or(DEFAULT_LIBRARY_BROWSE_PAGE_LIMIT);
    let mut items = match lookup {
        ItemLookup::Library(library) => {
            let cards = match all_title_cards_for_library(state, actor, &library, "similar library")
            {
                Ok(cards) => cards,
                Err(response) => return response,
            };
            cards
                .into_iter()
                .filter(|card| title_allowed(card.kind, query))
                .map(|card| {
                    title_item(
                        state,
                        actor,
                        card,
                        jellyfin_guid_string(library.id),
                        &server_id,
                        include_user_data,
                    )
                })
                .collect::<Vec<_>>()
        }
        ItemLookup::Title(found) => {
            let target_id = title_id(&found.card.title_ref);
            let target_kind = found.card.kind;
            let cards =
                match all_title_cards_for_library(state, actor, &found.library, "similar title") {
                    Ok(cards) => cards,
                    Err(response) => return response,
                };
            cards
                .into_iter()
                .filter(|card| card.kind == target_kind)
                .filter(|card| !jellyfin_guid_matches(&target_id, &title_id(&card.title_ref)))
                .filter(|card| title_allowed(card.kind, query))
                .map(|card| {
                    title_item(
                        state,
                        actor,
                        card,
                        jellyfin_guid_string(found.library.id),
                        &server_id,
                        include_user_data,
                    )
                })
                .collect::<Vec<_>>()
        }
        ItemLookup::Season(_) | ItemLookup::Episode(_) => Vec::new(),
    };
    let total_record_count = items.len() as u64;
    items = page_vec(items, 0, limit);

    (
        StatusCode::OK,
        Json(ItemsResponse {
            items,
            total_record_count,
            start_index: 0,
        }),
    )
        .into_response()
}

fn root_item(server_id: &str, include_user_data: bool) -> ItemResponse {
    ItemResponse {
        name: "Root".to_string(),
        server_id: server_id.to_string(),
        id: server_id.to_string(),
        item_type: "Folder",
        is_folder: true,
        parent_id: None,
        path: None,
        media_type: None,
        collection_type: None,
        overview: None,
        sort_name: "Root".to_string(),
        production_year: None,
        premiere_date: None,
        series_id: None,
        series_name: None,
        season_id: None,
        index_number: None,
        parent_index_number: None,
        run_time_ticks: None,
        image_tags: BTreeMap::new(),
        backdrop_image_tags: Vec::new(),
        provider_ids: BTreeMap::new(),
        child_count: None,
        recursive_item_count: None,
        user_data: include_user_data.then(default_user_data),
        defaults: BaseItemDtoDefaultFields::default(),
    }
}

fn library_item(library: &PlayerLibrary, server_id: &str, include_user_data: bool) -> ItemResponse {
    ItemResponse {
        name: library.name.clone(),
        server_id: server_id.to_string(),
        id: jellyfin_guid_string(library.id),
        item_type: "CollectionFolder",
        is_folder: true,
        parent_id: None,
        path: None,
        media_type: None,
        collection_type: collection_type(library.kind),
        overview: None,
        sort_name: library.name.clone(),
        production_year: None,
        premiere_date: None,
        series_id: None,
        series_name: None,
        season_id: None,
        index_number: None,
        parent_index_number: None,
        run_time_ticks: None,
        image_tags: BTreeMap::new(),
        backdrop_image_tags: Vec::new(),
        provider_ids: provider_ids([
            ("VoltLibrarySlug", library.slug.as_str()),
            ("VoltLibraryKind", player_library_kind(library.kind)),
        ]),
        child_count: None,
        recursive_item_count: None,
        user_data: include_user_data.then(default_user_data),
        defaults: BaseItemDtoDefaultFields::default(),
    }
}

/// Apps only ask for a poster when the item carries a tag for it.
fn poster_tags(poster_url: Option<&str>) -> BTreeMap<String, String> {
    poster_url
        .map(|url| ("Primary".to_string(), image_tag(url)))
        .into_iter()
        .collect()
}

fn title_item(
    state: &ApiState,
    actor: &ActorContext,
    card: PlayerTitleCard,
    parent_id: String,
    server_id: &str,
    include_user_data: bool,
) -> ItemResponse {
    let item_type = title_item_type(card.kind);
    let is_folder = matches!(card.kind, PlayerTitleKind::Series);
    let media_type = matches!(card.kind, PlayerTitleKind::Movie).then_some("Video");
    let id = title_id(&card.title_ref);
    let production_year = card
        .subtitle
        .as_deref()
        .and_then(|subtitle| subtitle.parse::<u16>().ok());
    let user_data = if include_user_data {
        let playback_position_ticks =
            title_playback_position_ticks(state, actor, card.kind, &card.title_ref);
        Some(user_data_response(
            card.user_data.as_ref(),
            playback_position_ticks,
        ))
    } else {
        None
    };
    let sort_name = match card.sort_title {
        Some(sort_title) => sort_title,
        None => card.title.clone(),
    };

    ItemResponse {
        name: card.title.clone(),
        server_id: server_id.to_string(),
        id,
        item_type,
        is_folder,
        parent_id: Some(parent_id),
        path: None,
        media_type,
        collection_type: None,
        overview: card.summary,
        sort_name,
        production_year,
        premiere_date: None,
        series_id: None,
        series_name: None,
        season_id: None,
        index_number: None,
        parent_index_number: None,
        run_time_ticks: card.runtime_ms.map(ms_to_ticks),
        image_tags: poster_tags(card.poster_url.as_deref()),
        backdrop_image_tags: Vec::new(),
        provider_ids: provider_ids([
            ("VoltRef", card.title_ref.as_str()),
            ("VoltTitleSlug", card.title_slug.as_str()),
        ]),
        child_count: None,
        recursive_item_count: None,
        user_data,
        defaults: BaseItemDtoDefaultFields::default(),
    }
}

fn title_detail_item(
    state: &ApiState,
    actor: &ActorContext,
    detail: PlayerTitleDetail,
    server_id: &str,
    include_user_data: bool,
) -> ItemResponse {
    let item_type = title_item_type(detail.kind);
    let is_folder = matches!(detail.kind, PlayerTitleKind::Series);
    let media_type = matches!(detail.kind, PlayerTitleKind::Movie).then_some("Video");
    let production_year = detail
        .subtitle
        .as_deref()
        .and_then(|subtitle| subtitle.parse::<u16>().ok());
    let child_count = is_folder.then_some(detail.seasons.len() as u32);
    let recursive_item_count = is_folder.then(|| {
        detail
            .seasons
            .iter()
            .map(|season| season.episode_count)
            .sum()
    });
    let mut provider_ids = provider_ids([
        ("VoltRef", detail.title_ref.as_str()),
        ("VoltTitleSlug", detail.title_slug.as_str()),
        ("VoltLibrarySlug", detail.library.slug.as_str()),
    ]);
    if let Some(playable_ref) = detail.playable_ref.as_deref() {
        provider_ids.insert("VoltPlayableRef".to_string(), playable_ref.to_string());
    }
    let user_data = if include_user_data {
        let item_ref = detail
            .playable_ref
            .as_deref()
            .unwrap_or(detail.title_ref.as_str());
        let playback_position_ticks =
            title_playback_position_ticks(state, actor, detail.kind, item_ref);
        Some(user_data_response(
            detail.user_data.as_ref(),
            playback_position_ticks,
        ))
    } else {
        None
    };
    let sort_name = match detail.sort_title {
        Some(sort_title) => sort_title,
        None => detail.title.clone(),
    };

    ItemResponse {
        name: detail.title.clone(),
        server_id: server_id.to_string(),
        id: title_id(&detail.title_ref),
        item_type,
        is_folder,
        parent_id: Some(jellyfin_guid_string(detail.library.id)),
        path: None,
        media_type,
        collection_type: None,
        overview: detail.summary,
        sort_name,
        production_year,
        premiere_date: None,
        series_id: None,
        series_name: None,
        season_id: None,
        index_number: None,
        parent_index_number: None,
        run_time_ticks: detail.runtime_ms.map(ms_to_ticks),
        image_tags: poster_tags(detail.poster_url.as_deref()),
        backdrop_image_tags: Vec::new(),
        provider_ids,
        child_count,
        recursive_item_count,
        user_data,
        defaults: BaseItemDtoDefaultFields::default(),
    }
}

fn season_ancestor_item(
    series: &PlayerTitleDetail,
    season_id: String,
    season_slug: &str,
    season_title: &str,
    season_number: u32,
    episode_count: u32,
    server_id: &str,
    include_user_data: bool,
) -> ItemResponse {
    let series_id = title_id(&series.title_ref);
    ItemResponse {
        name: season_title.to_string(),
        server_id: server_id.to_string(),
        id: season_id,
        item_type: "Season",
        is_folder: true,
        parent_id: Some(series_id.clone()),
        path: None,
        media_type: None,
        collection_type: None,
        overview: None,
        sort_name: season_title.to_string(),
        production_year: None,
        premiere_date: None,
        series_id: Some(series_id),
        series_name: Some(series.title.clone()),
        season_id: None,
        index_number: Some(season_number),
        parent_index_number: None,
        run_time_ticks: None,
        image_tags: poster_tags(series.poster_url.as_deref()),
        backdrop_image_tags: Vec::new(),
        provider_ids: provider_ids([
            ("VoltSeasonSlug", season_slug),
            ("VoltSeriesSlug", series.title_slug.as_str()),
        ]),
        child_count: Some(episode_count),
        recursive_item_count: Some(episode_count),
        user_data: include_user_data.then(default_user_data),
        defaults: BaseItemDtoDefaultFields::default(),
    }
}

fn season_item(
    series: &PlayerTitleDetail,
    season: &PlayerSeasonSummary,
    server_id: &str,
    include_user_data: bool,
) -> ItemResponse {
    season_ancestor_item(
        series,
        jellyfin_guid_string(season.season_id),
        season.season_slug.as_str(),
        season.title.as_str(),
        season.season_number,
        season.episode_count,
        server_id,
        include_user_data,
    )
}

fn episode_item(
    state: &ApiState,
    actor: &ActorContext,
    series: &PlayerTitleDetail,
    season: &PlayerSeasonDetail,
    episode: &PlayerEpisodeEntry,
    server_id: &str,
    include_user_data: bool,
) -> ItemResponse {
    let series_id = title_id(&series.title_ref);
    let user_data = if include_user_data {
        let playback_position_ticks =
            playback_position_ticks_for_item_ref(state, actor, &episode.playable_ref);
        Some(user_data_response(
            episode.user_data.as_ref(),
            playback_position_ticks,
        ))
    } else {
        None
    };

    ItemResponse {
        name: episode.title.clone(),
        server_id: server_id.to_string(),
        id: jellyfin_guid_string(episode.episode_id),
        item_type: "Episode",
        is_folder: false,
        parent_id: Some(jellyfin_guid_string(season.season_id)),
        path: None,
        media_type: Some("Video"),
        collection_type: None,
        overview: episode.summary.clone(),
        sort_name: episode.title.clone(),
        production_year: None,
        premiere_date: None,
        series_id: Some(series_id),
        series_name: Some(series.title.clone()),
        season_id: Some(jellyfin_guid_string(season.season_id)),
        index_number: Some(episode.episode_number),
        parent_index_number: Some(season.season_number),
        run_time_ticks: episode.runtime_ms.map(ms_to_ticks),
        image_tags: poster_tags(season.poster_url.as_deref().or(series.poster_url.as_deref())),
        backdrop_image_tags: Vec::new(),
        provider_ids: provider_ids([
            ("VoltPlayableRef", episode.playable_ref.as_str()),
            ("VoltRef", episode.playable_ref.as_str()),
            ("VoltSeasonSlug", season.season_slug.as_str()),
            ("VoltSeriesSlug", series.title_slug.as_str()),
        ]),
        child_count: None,
        recursive_item_count: None,
        user_data,
        defaults: BaseItemDtoDefaultFields::default(),
    }
}

fn resume_item(
    entry: ContinueWatchingEntry,
    server_id: &str,
    include_user_data: bool,
) -> ItemResponse {
    let item_type = playback_item_type(entry.item_kind);
    let media_type = playback_media_type(entry.item_kind);
    let mut provider_ids = provider_ids([
        ("VoltRef", entry.playable_ref.as_str()),
        ("VoltTitleSlug", entry.title_slug.as_str()),
        ("VoltLibrarySlug", entry.library_slug.as_str()),
    ]);
    if let Some(season_slug) = entry.season_slug.as_deref() {
        provider_ids.insert("VoltSeasonSlug".to_string(), season_slug.to_string());
    }
    let user_data = include_user_data
        .then(|| user_data_response_with_position(entry.user_data.as_ref(), entry.position_ms));

    ItemResponse {
        name: entry.playable_title,
        server_id: server_id.to_string(),
        id: title_id(&entry.playable_ref),
        item_type,
        is_folder: false,
        parent_id: Some(jellyfin_guid_string(entry.library_id)),
        path: None,
        media_type,
        collection_type: None,
        overview: None,
        sort_name: entry.title,
        production_year: None,
        premiere_date: None,
        series_id: None,
        series_name: None,
        season_id: None,
        index_number: None,
        parent_index_number: None,
        run_time_ticks: entry.runtime_ms.map(ms_to_ticks),
        image_tags: poster_tags(entry.poster_url.as_deref()),
        backdrop_image_tags: Vec::new(),
        provider_ids,
        child_count: None,
        recursive_item_count: None,
        user_data,
        defaults: BaseItemDtoDefaultFields::default(),
    }
}

fn title_id(title_ref: &str) -> String {
    title_ref
        .split_once(':')
        .map(|(_, id)| jellyfin_guid_string(id))
        .unwrap_or_else(|| jellyfin_guid_string(title_ref))
}

fn jellyfin_guid_string(id: impl std::fmt::Display) -> String {
    let mut value = id.to_string();
    value.retain(|ch| ch != '-');
    value
}

fn jellyfin_guid_matches(id: impl std::fmt::Display, expected: &str) -> bool {
    let value = id.to_string();
    if value.eq_ignore_ascii_case(expected) {
        return true;
    }

    let compact: String = value.chars().filter(|ch| *ch != '-').collect();
    compact.eq_ignore_ascii_case(expected)
}

fn default_user_data() -> ItemUserDataResponse {
    ItemUserDataResponse {
        playback_position_ticks: 0,
        play_count: 0,
        is_favorite: false,
        played: false,
    }
}

fn user_data_response(
    user_data: Option<&PlayerUserItemData>,
    playback_position_ticks: u64,
) -> ItemUserDataResponse {
    let Some(user_data) = user_data else {
        return ItemUserDataResponse {
            playback_position_ticks,
            ..default_user_data()
        };
    };
    ItemUserDataResponse {
        playback_position_ticks,
        play_count: user_data.play_count,
        is_favorite: user_data.is_favorite,
        played: user_data.played,
    }
}

fn user_data_response_with_position(
    user_data: Option<&PlayerUserItemData>,
    position_ms: u64,
) -> ItemUserDataResponse {
    user_data_response(user_data, ms_to_ticks(position_ms))
}

fn title_playback_position_ticks(
    state: &ApiState,
    actor: &ActorContext,
    kind: PlayerTitleKind,
    item_ref: &str,
) -> u64 {
    match kind {
        PlayerTitleKind::Movie => playback_position_ticks_for_item_ref(state, actor, item_ref),
        PlayerTitleKind::Series => 0,
    }
}

fn playback_position_ticks_for_item_ref(
    state: &ApiState,
    actor: &ActorContext,
    item_ref: &str,
) -> u64 {
    let media_id = media_id_from_item_ref(item_ref);
    match state.app.playback_bookmark(actor, media_id) {
        Ok(Some(bookmark)) => ms_to_ticks(bookmark.position_ms),
        Ok(None) => 0,
        Err(error) => {
            warn!(%error, item_ref, "failed to load jellyfin-compatible item playback bookmark");
            0
        }
    }
}

fn media_id_from_item_ref(item_ref: &str) -> &str {
    item_ref
        .split_once(':')
        .map(|(_, item_id)| item_id)
        .unwrap_or(item_ref)
}

fn ms_to_ticks(position_ms: u64) -> u64 {
    position_ms.saturating_mul(10_000)
}

fn collection_type(kind: PlayerLibraryKind) -> Option<&'static str> {
    match kind {
        PlayerLibraryKind::Movies => Some("movies"),
        PlayerLibraryKind::Series => Some("tvshows"),
        PlayerLibraryKind::Mixed => None,
    }
}

fn player_library_kind(kind: PlayerLibraryKind) -> &'static str {
    match kind {
        PlayerLibraryKind::Movies => "Movies",
        PlayerLibraryKind::Series => "Series",
        PlayerLibraryKind::Mixed => "Mixed",
    }
}

fn title_item_type(kind: PlayerTitleKind) -> &'static str {
    match kind {
        PlayerTitleKind::Movie => "Movie",
        PlayerTitleKind::Series => "Series",
    }
}

fn playback_item_type(kind: PlaybackItemKind) -> &'static str {
    match kind {
        PlaybackItemKind::Movie => "Movie",
        PlaybackItemKind::Episode => "Episode",
    }
}

fn playback_media_type(kind: PlaybackItemKind) -> Option<&'static str> {
    match kind {
        PlaybackItemKind::Movie | PlaybackItemKind::Episode => Some("Video"),
    }
}

fn page_vec<T>(items: Vec<T>, start_index: u32, limit: u32) -> Vec<T> {
    let start = start_index as usize;
    if start >= items.len() {
        return Vec::new();
    }
    let end = start.saturating_add(limit as usize).min(items.len());
    items.into_iter().skip(start).take(end - start).collect()
}

fn library_allowed(library: &PlayerLibrary, query: &ItemsQuery) -> bool {
    if item_type_list(query.exclude_item_types.as_deref())
        .iter()
        .any(|item_type| item_type == "collectionfolder" || item_type == "folder")
    {
        return false;
    }
    let include_types = item_type_list(query.include_item_types.as_deref());
    if include_types.is_empty() {
        return true;
    }
    include_types
        .iter()
        .any(|item_type| item_type == "collectionfolder" || item_type == "folder")
        || include_types.iter().any(|item_type| match library.kind {
            PlayerLibraryKind::Movies => item_type == "movie",
            PlayerLibraryKind::Series => {
                matches!(item_type.as_str(), "series" | "season" | "episode")
            }
            PlayerLibraryKind::Mixed => {
                matches!(
                    item_type.as_str(),
                    "movie" | "series" | "season" | "episode"
                )
            }
        })
}

fn title_allowed(kind: PlayerTitleKind, query: &ItemsQuery) -> bool {
    let item_type = match kind {
        PlayerTitleKind::Movie => "movie",
        PlayerTitleKind::Series => "series",
    };
    if item_type_list(query.exclude_item_types.as_deref())
        .iter()
        .any(|excluded| excluded == item_type)
    {
        return false;
    }
    let include_types = item_type_list(query.include_item_types.as_deref());
    include_types.is_empty() || include_types.iter().any(|included| included == item_type)
}

fn playback_item_allowed(kind: PlaybackItemKind, query: &ItemsQuery) -> bool {
    let item_type = match kind {
        PlaybackItemKind::Movie => "movie",
        PlaybackItemKind::Episode => "episode",
    };
    if item_type_list(query.exclude_item_types.as_deref())
        .iter()
        .any(|excluded| excluded == item_type)
    {
        return false;
    }
    let include_types = item_type_list(query.include_item_types.as_deref());
    include_types.is_empty() || include_types.iter().any(|included| included == item_type)
}

fn user_data_filters_match(user_data: Option<&PlayerUserItemData>, query: &ItemsQuery) -> bool {
    // A title nobody has touched has no record yet: it is neither played nor a favourite.
    let is_favorite = user_data.is_some_and(|user_data| user_data.is_favorite);
    let is_played = user_data.is_some_and(|user_data| user_data.played);
    query.is_favorite.is_none_or(|wanted| wanted == is_favorite)
        && query.is_played.is_none_or(|wanted| wanted == is_played)
}

fn has_user_data_filters(query: &ItemsQuery) -> bool {
    query.is_favorite.is_some() || query.is_played.is_some()
}

fn series_episode_count(
    state: &ApiState,
    actor: &ActorContext,
    library: &PlayerLibrary,
    card: &PlayerTitleCard,
    query: &ItemsQuery,
) -> u64 {
    match state
        .app
        .player_title(actor, &library.slug, &card.title_slug)
    {
        Ok(Some(detail)) if has_user_data_filters(query) => detail
            .seasons
            .iter()
            .map(|season| {
                filtered_season_episode_count(state, actor, library, &detail, season, query)
            })
            .sum(),
        Ok(Some(detail)) => detail
            .seasons
            .iter()
            .map(|season| u64::from(season.episode_count))
            .sum(),
        Ok(None) => 0,
        Err(error) => {
            warn!(
                %error,
                library_id = %library.id,
                title_slug = %card.title_slug,
                "failed to count jellyfin-compatible series episodes"
            );
            0
        }
    }
}

fn filtered_season_episode_count(
    state: &ApiState,
    actor: &ActorContext,
    library: &PlayerLibrary,
    detail: &PlayerTitleDetail,
    season: &PlayerSeasonSummary,
    query: &ItemsQuery,
) -> u64 {
    match state.app.player_season(
        actor,
        &library.slug,
        &detail.title_slug,
        &season.season_slug,
    ) {
        Ok(Some(season_detail)) => season_detail
            .episodes
            .iter()
            .filter(|episode| user_data_filters_match(episode.user_data.as_ref(), query))
            .count() as u64,
        Ok(None) => 0,
        Err(error) => {
            warn!(
                %error,
                library_id = %library.id,
                title_slug = %detail.title_slug,
                season_slug = %season.season_slug,
                "failed to count jellyfin-compatible filtered season episodes"
            );
            0
        }
    }
}

fn item_type_list(value: Option<&str>) -> Vec<String> {
    value
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.to_ascii_lowercase())
        .collect()
}

fn provider_ids<const N: usize>(pairs: [(&str, &str); N]) -> BTreeMap<String, String> {
    pairs
        .into_iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
}

fn provider_ids_to_external_refs(
    provider_ids: BTreeMap<String, String>,
) -> Vec<MetadataExternalRef> {
    provider_ids
        .into_iter()
        .filter_map(|(namespace, value)| {
            let namespace = namespace.trim();
            let value = value.trim();
            (!namespace.is_empty() && !value.is_empty()).then(|| MetadataExternalRef {
                namespace: namespace.to_string(),
                value: value.to_string(),
            })
        })
        .collect()
}

fn update_item_request_body(body: &[u8]) -> std::result::Result<UpdateItemRequest, Response> {
    if body.is_empty() {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    serde_json::from_slice(body).map_err(|error| {
        warn!(%error, "failed to parse jellyfin-compatible item metadata body");
        StatusCode::BAD_REQUEST.into_response()
    })
}

fn non_empty_string(value: String) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

fn normalized_date_string(value: &str) -> Option<String> {
    let value = value.trim();
    if value.len() >= 10 {
        return Some(value[..10].to_string());
    }
    (!value.is_empty()).then(|| value.to_string())
}

fn empty_items_response(start_index: u32) -> Response {
    (
        StatusCode::OK,
        Json(ItemsResponse {
            items: Vec::new(),
            total_record_count: 0,
            start_index,
        }),
    )
        .into_response()
}
