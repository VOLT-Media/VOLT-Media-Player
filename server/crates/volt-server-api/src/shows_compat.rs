use axum::Json;
use axum::extract::{ConnectInfo, Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tracing::warn;
use volt_model::identity::ids::{EpisodeId, SeasonId, SeriesId, UserId};
use volt_model::library::{EpisodeDetail, SeasonDetail, SeriesDetail};
use volt_model::player::{
    PlayerEpisodeEntry, PlayerNextUpEntry, PlayerSeasonDetail, PlayerSeasonSummary,
    PlayerTitleDetail, PlayerTitleKind, PlayerUserItemData,
};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::library::model::{LibraryBrowsePage, MAX_LIBRARY_BROWSE_PAGE_LIMIT};

use crate::base_item_dto::BaseItemDtoDefaultFields;
use crate::schema::{ApiState, is_remote_request, request_actor};

static RANDOM_SORT_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Default, serde::Deserialize)]
pub(crate) struct ShowsQuery {
    #[serde(default, alias = "UserId", alias = "userId")]
    user_id: Option<String>,
    #[serde(default, alias = "SeriesId", alias = "seriesId")]
    series_id: Option<String>,
    #[serde(default, alias = "ParentId", alias = "parentId")]
    parent_id: Option<String>,
    #[serde(default, alias = "Season", alias = "season")]
    season: Option<u32>,
    #[serde(default, alias = "SeasonId", alias = "seasonId")]
    season_id: Option<String>,
    #[serde(default, alias = "IsSpecialSeason", alias = "isSpecialSeason")]
    is_special_season: Option<bool>,
    #[serde(default, alias = "IsMissing", alias = "isMissing")]
    is_missing: Option<bool>,
    #[serde(default, alias = "AdjacentTo", alias = "adjacentTo")]
    adjacent_to: Option<String>,
    #[serde(default, alias = "StartItemId", alias = "startItemId")]
    start_item_id: Option<String>,
    #[serde(default, alias = "SortBy", alias = "sortBy")]
    sort_by: Option<String>,
    #[serde(default, alias = "StartIndex", alias = "startIndex")]
    start_index: Option<u32>,
    #[serde(default, alias = "Limit", alias = "limit")]
    limit: Option<u32>,
    #[serde(default, alias = "EnableUserData", alias = "enableUserData")]
    enable_user_data: Option<bool>,
    #[serde(
        default,
        alias = "EnableTotalRecordCount",
        alias = "enableTotalRecordCount"
    )]
    enable_total_record_count: Option<bool>,
    #[serde(default, alias = "EnableResumable", alias = "enableResumable")]
    enable_resumable: Option<bool>,
    #[serde(default, alias = "EnableRewatching", alias = "enableRewatching")]
    enable_rewatching: Option<bool>,
    #[serde(default, alias = "NextUpDateCutoff", alias = "nextUpDateCutoff")]
    next_up_date_cutoff: Option<String>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct QueryResultResponse {
    items: Vec<BaseItemResponse>,
    total_record_count: u64,
    start_index: u32,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct BaseItemResponse {
    name: String,
    server_id: String,
    id: String,
    #[serde(rename = "Type")]
    item_type: &'static str,
    is_folder: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    media_type: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    overview: Option<String>,
    sort_name: String,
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
    premiere_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    child_count: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    recursive_item_count: Option<u32>,
    image_tags: BTreeMap<String, String>,
    backdrop_image_tags: Vec<String>,
    provider_ids: BTreeMap<String, String>,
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

pub(crate) async fn seasons_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(series_id): AxumPath<String>,
    Query(query): Query<ShowsQuery>,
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
    let server_id = match installation_id(&state, "show seasons") {
        Ok(server_id) => server_id,
        Err(response) => return response,
    };
    let detail = match find_series_detail(&state, &actor, &series_id) {
        Ok(Some(detail)) => detail,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(response) => return response,
    };
    if query.is_missing.unwrap_or(false) {
        return empty_query_result_response(query.start_index.unwrap_or(0));
    }
    let include_user_data = include_user_data(&query);
    let mut items = detail
        .seasons
        .iter()
        .filter(|season| season_allowed(season, &query))
        .map(|season| season_item(&detail, season, &server_id, include_user_data))
        .collect::<Vec<_>>();
    items = apply_adjacent_item_filter(items, &query);
    let total_record_count = items.len() as u64;
    let start_index = query.start_index.unwrap_or(0);
    items = page_vec(items, start_index, query.limit);

    (
        StatusCode::OK,
        Json(QueryResultResponse {
            items,
            total_record_count,
            start_index,
        }),
    )
        .into_response()
}

pub(crate) async fn episodes_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(series_id): AxumPath<String>,
    Query(query): Query<ShowsQuery>,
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
    let server_id = match installation_id(&state, "show episodes") {
        Ok(server_id) => server_id,
        Err(response) => return response,
    };
    let detail = match find_series_detail(&state, &actor, &series_id) {
        Ok(Some(detail)) => detail,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(response) => return response,
    };
    let seasons = match selected_seasons(&detail, &query) {
        Ok(seasons) => seasons,
        Err(response) => return response,
    };
    if query.is_missing.unwrap_or(false) {
        return empty_query_result_response(query.start_index.unwrap_or(0));
    }
    let include_user_data = include_user_data(&query);
    let mut items = Vec::new();
    for season in seasons {
        let season_detail = match state.app.player_season(
            &actor,
            &detail.library.slug,
            &detail.title_slug,
            &season.season_slug,
        ) {
            Ok(Some(season_detail)) => season_detail,
            Ok(None) => continue,
            Err(error) => {
                warn!(
                    %error,
                    series_id,
                    season_id = %season.season_id,
                    "failed to list jellyfin-compatible show episodes"
                );
                return StatusCode::FORBIDDEN.into_response();
            }
        };
        items.extend(season_detail.episodes.iter().map(|episode| {
            episode_item(
                &detail,
                &season_detail,
                episode,
                &server_id,
                include_user_data,
            )
        }));
    }
    let mut items = apply_episode_item_filters(items, &query);
    apply_random_sort(&mut items, &query);
    let total_record_count = items.len() as u64;
    let start_index = query.start_index.unwrap_or(0);
    let items = page_vec(items, start_index, query.limit);

    (
        StatusCode::OK,
        Json(QueryResultResponse {
            items,
            total_record_count,
            start_index,
        }),
    )
        .into_response()
}

pub(crate) async fn next_up_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<ShowsQuery>,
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
    let server_id = match installation_id(&state, "show next up") {
        Ok(server_id) => server_id,
        Err(response) => return response,
    };
    let include_user_data = include_user_data(&query);
    let entries = match next_up_entries(&state, &actor, &query) {
        Ok(entries) => entries,
        Err(response) => return response,
    };

    let mut items = Vec::new();
    for entry in entries {
        match next_up_item(&state, &actor, entry, &server_id, include_user_data) {
            Ok(Some(item)) => items.push(item),
            Ok(None) => {}
            Err(response) => return response,
        }
    }

    let total_record_count = total_record_count(items.len(), &query);
    let start_index = query.start_index.unwrap_or(0);
    let items = page_vec(items, start_index, query.limit);

    (
        StatusCode::OK,
        Json(QueryResultResponse {
            items,
            total_record_count,
            start_index,
        }),
    )
        .into_response()
}

pub(crate) async fn upcoming_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<ShowsQuery>,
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
    let server_id = match installation_id(&state, "show upcoming") {
        Ok(server_id) => server_id,
        Err(response) => return response,
    };
    let mut items = match upcoming_items(&state, &actor, &query, &server_id) {
        Ok(items) => items,
        Err(response) => return response,
    };
    items.sort_by(|left, right| {
        left.aired_on
            .cmp(&right.aired_on)
            .then(left.sort_name.cmp(&right.sort_name))
    });

    let total_record_count = total_record_count(items.len(), &query);
    let start_index = query.start_index.unwrap_or(0);
    let items = page_vec(
        items.into_iter().map(|item| item.response).collect(),
        start_index,
        query.limit,
    );

    (
        StatusCode::OK,
        Json(QueryResultResponse {
            items,
            total_record_count,
            start_index,
        }),
    )
        .into_response()
}

fn find_series_detail(
    state: &ApiState,
    actor: &ActorContext,
    series_id: &str,
) -> std::result::Result<Option<PlayerTitleDetail>, Response> {
    let series_id = series_id
        .parse::<SeriesId>()
        .map_err(|_| StatusCode::BAD_REQUEST.into_response())?
        .to_string();
    let libraries = state.app.player_libraries(actor).map_err(|error| {
        warn!(%error, "failed to list libraries for jellyfin-compatible shows");
        StatusCode::FORBIDDEN.into_response()
    })?;

    for library in libraries {
        let mut offset = 0_u32;
        loop {
            let page =
                LibraryBrowsePage::new(MAX_LIBRARY_BROWSE_PAGE_LIMIT, offset).map_err(|error| {
                    warn!(%error, "failed to build internal jellyfin-compatible show page");
                    StatusCode::INTERNAL_SERVER_ERROR.into_response()
                })?;
            let page_result = match state.app.player_library(actor, &library.slug, page) {
                Ok(Some(page_result)) => page_result,
                Ok(None) => break,
                Err(error) => {
                    warn!(
                        %error,
                        library_id = %library.id,
                        series_id,
                        "failed to scan library for jellyfin-compatible show"
                    );
                    return Err(StatusCode::FORBIDDEN.into_response());
                }
            };
            for card in page_result.items {
                if card.kind != PlayerTitleKind::Series
                    || !jellyfin_guid_matches(&series_id, &title_id(&card.title_ref))
                {
                    continue;
                }
                return state
                    .app
                    .player_title(actor, &library.slug, &card.title_slug)
                    .map(|detail| {
                        detail.filter(|detail| matches!(detail.kind, PlayerTitleKind::Series))
                    })
                    .map_err(|error| {
                        warn!(%error, series_id, "failed to load jellyfin-compatible show detail");
                        StatusCode::FORBIDDEN.into_response()
                    });
            }
            if page_result.total_count <= u64::from(offset + MAX_LIBRARY_BROWSE_PAGE_LIMIT) {
                break;
            }
            offset = offset.saturating_add(MAX_LIBRARY_BROWSE_PAGE_LIMIT);
        }
    }

    Ok(None)
}

fn season_item(
    detail: &PlayerTitleDetail,
    season: &PlayerSeasonSummary,
    server_id: &str,
    include_user_data: bool,
) -> BaseItemResponse {
    let series_id = title_id(&detail.title_ref);
    BaseItemResponse {
        name: season.title.clone(),
        server_id: server_id.to_string(),
        id: jellyfin_guid_string(season.season_id),
        item_type: "Season",
        is_folder: true,
        parent_id: Some(series_id.clone()),
        media_type: None,
        overview: None,
        sort_name: season.title.clone(),
        series_id: Some(series_id),
        series_name: Some(detail.title.clone()),
        season_id: None,
        index_number: Some(season.season_number),
        parent_index_number: None,
        run_time_ticks: None,
        premiere_date: None,
        child_count: Some(season.episode_count),
        recursive_item_count: Some(season.episode_count),
        image_tags: BTreeMap::new(),
        backdrop_image_tags: Vec::new(),
        provider_ids: provider_ids([
            ("VoltSeasonSlug", season.season_slug.as_str()),
            ("VoltSeriesSlug", detail.title_slug.as_str()),
        ]),
        user_data: include_user_data.then(default_user_data),
        defaults: BaseItemDtoDefaultFields::default(),
    }
}

fn episode_item(
    detail: &PlayerTitleDetail,
    season: &PlayerSeasonDetail,
    episode: &PlayerEpisodeEntry,
    server_id: &str,
    include_user_data: bool,
) -> BaseItemResponse {
    let series_id = title_id(&detail.title_ref);
    let user_data = if include_user_data {
        Some(
            episode
                .user_data
                .as_ref()
                .map(|data| ItemUserDataResponse {
                    playback_position_ticks: 0,
                    play_count: data.play_count,
                    is_favorite: data.is_favorite,
                    played: data.played,
                })
                .unwrap_or_else(default_user_data),
        )
    } else {
        None
    };
    BaseItemResponse {
        name: episode.title.clone(),
        server_id: server_id.to_string(),
        id: jellyfin_guid_string(episode.episode_id),
        item_type: "Episode",
        is_folder: false,
        parent_id: Some(jellyfin_guid_string(season.season_id)),
        media_type: Some("Video"),
        overview: episode.summary.clone(),
        sort_name: episode.title.clone(),
        series_id: Some(series_id),
        series_name: Some(detail.title.clone()),
        season_id: Some(jellyfin_guid_string(season.season_id)),
        index_number: Some(episode.episode_number),
        parent_index_number: Some(season.season_number),
        run_time_ticks: episode
            .runtime_ms
            .map(|runtime_ms| runtime_ms.saturating_mul(10_000)),
        premiere_date: None,
        child_count: None,
        recursive_item_count: None,
        image_tags: BTreeMap::new(),
        backdrop_image_tags: Vec::new(),
        provider_ids: provider_ids([
            ("VoltPlayableRef", episode.playable_ref.as_str()),
            ("VoltRef", episode.playable_ref.as_str()),
            ("VoltSeasonSlug", season.season_slug.as_str()),
        ]),
        user_data,
        defaults: BaseItemDtoDefaultFields::default(),
    }
}

struct UpcomingItem {
    aired_on: NaiveDate,
    sort_name: String,
    response: BaseItemResponse,
}

fn next_up_entries(
    state: &ApiState,
    actor: &ActorContext,
    query: &ShowsQuery,
) -> std::result::Result<Vec<PlayerNextUpEntry>, Response> {
    let _accepted_compat_flags = (
        query.next_up_date_cutoff.as_deref(),
        query.enable_resumable.unwrap_or(true),
        query.enable_rewatching.unwrap_or(false),
    );

    let mut entries = if let Some(series_id) = normalized_query_value(query.series_id.as_deref()) {
        match find_series_detail(state, actor, series_id)? {
            Some(detail) => detail.next_up_entry.into_iter().collect(),
            None => Vec::new(),
        }
    } else {
        state
            .app
            .player_home(actor)
            .map(|home| home.next_up)
            .map_err(|error| {
                warn!(%error, "failed to load player home for jellyfin-compatible next up");
                StatusCode::FORBIDDEN.into_response()
            })?
    };

    if let Some(parent_id) = normalized_query_value(query.parent_id.as_deref()) {
        entries.retain(|entry| jellyfin_guid_matches(entry.library_id, parent_id));
    }

    Ok(entries)
}

fn next_up_item(
    state: &ApiState,
    actor: &ActorContext,
    entry: PlayerNextUpEntry,
    server_id: &str,
    include_user_data: bool,
) -> std::result::Result<Option<BaseItemResponse>, Response> {
    let Some(episode_id) = episode_id_from_playable_ref(&entry.playable_ref) else {
        return Ok(None);
    };
    let Some(episode) = state.app.episode(actor, episode_id).map_err(|error| {
        warn!(
            %error,
            episode_id = %episode_id,
            "failed to load next-up episode for jellyfin-compatible shows"
        );
        StatusCode::FORBIDDEN.into_response()
    })?
    else {
        return Ok(None);
    };
    let Some(series) = state
        .app
        .series_detail(actor, episode.series_id)
        .map_err(|error| {
            warn!(
                %error,
                series_id = %episode.series_id,
                "failed to load next-up series for jellyfin-compatible shows"
            );
            StatusCode::FORBIDDEN.into_response()
        })?
    else {
        return Ok(None);
    };
    let Some(season) = series
        .seasons
        .iter()
        .find(|season| season.id == episode.season_id)
    else {
        return Ok(None);
    };
    let user_data = include_user_data.then(|| user_data_from_player(entry.user_data.as_ref()));
    Ok(Some(library_episode_item(
        &series, season, &episode, server_id, user_data,
    )))
}

fn upcoming_items(
    state: &ApiState,
    actor: &ActorContext,
    query: &ShowsQuery,
    server_id: &str,
) -> std::result::Result<Vec<UpcomingItem>, Response> {
    let min_aired_on = upcoming_min_aired_on();
    let parent_id = normalized_query_value(query.parent_id.as_deref());
    let include_user_data = include_user_data(query);
    let mut items = Vec::new();
    let mut offset = 0_u32;

    loop {
        let page =
            LibraryBrowsePage::new(MAX_LIBRARY_BROWSE_PAGE_LIMIT, offset).map_err(|error| {
                warn!(%error, "failed to build internal jellyfin-compatible upcoming page");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            })?;
        let page_result = state.app.series_list(actor, page).map_err(|error| {
            warn!(%error, "failed to list series for jellyfin-compatible upcoming shows");
            StatusCode::FORBIDDEN.into_response()
        })?;

        for summary in page_result.nodes {
            if parent_id
                .is_some_and(|parent_id| !jellyfin_guid_matches(summary.library_root_id, parent_id))
            {
                continue;
            }
            let Some(series) = state
                .app
                .series_detail(actor, summary.id)
                .map_err(|error| {
                    warn!(
                        %error,
                        series_id = %summary.id,
                        "failed to load series for jellyfin-compatible upcoming shows"
                    );
                    StatusCode::FORBIDDEN.into_response()
                })?
            else {
                continue;
            };
            append_upcoming_series_items(
                state,
                actor,
                &series,
                min_aired_on,
                server_id,
                include_user_data,
                &mut items,
            )?;
        }

        if page_result.total_count <= u64::from(offset + MAX_LIBRARY_BROWSE_PAGE_LIMIT) {
            break;
        }
        offset = offset.saturating_add(MAX_LIBRARY_BROWSE_PAGE_LIMIT);
    }

    Ok(items)
}

fn append_upcoming_series_items(
    state: &ApiState,
    actor: &ActorContext,
    series: &SeriesDetail,
    min_aired_on: NaiveDate,
    server_id: &str,
    include_user_data: bool,
    items: &mut Vec<UpcomingItem>,
) -> std::result::Result<(), Response> {
    for season in &series.seasons {
        for episode in &season.episodes {
            let Some(aired_on) = episode.aired_on.as_deref().and_then(parse_episode_aired_on)
            else {
                continue;
            };
            if aired_on < min_aired_on {
                continue;
            }
            let user_data = if include_user_data {
                Some(user_data_for_episode(state, actor, episode.id)?)
            } else {
                None
            };
            let response = library_episode_item(series, season, episode, server_id, user_data);
            items.push(UpcomingItem {
                aired_on,
                sort_name: response.sort_name.clone(),
                response,
            });
        }
    }

    Ok(())
}

fn library_episode_item(
    series: &SeriesDetail,
    season: &SeasonDetail,
    episode: &EpisodeDetail,
    server_id: &str,
    user_data: Option<ItemUserDataResponse>,
) -> BaseItemResponse {
    let playable_ref = format!("episode:{}", episode.id);
    let season_id = jellyfin_guid_string(season.id);
    BaseItemResponse {
        name: episode.title.clone(),
        server_id: server_id.to_string(),
        id: jellyfin_guid_string(episode.id),
        item_type: "Episode",
        is_folder: false,
        parent_id: Some(season_id.clone()),
        media_type: Some("Video"),
        overview: episode.summary.clone(),
        sort_name: episode.title.clone(),
        series_id: Some(jellyfin_guid_string(series.id)),
        series_name: Some(series.title.clone()),
        season_id: Some(season_id.clone()),
        index_number: Some(episode.episode_number),
        parent_index_number: Some(season.season_number),
        run_time_ticks: episode
            .runtime_ms
            .map(|runtime_ms| runtime_ms.saturating_mul(10_000)),
        premiere_date: episode.aired_on.clone(),
        child_count: None,
        recursive_item_count: None,
        image_tags: BTreeMap::new(),
        backdrop_image_tags: Vec::new(),
        provider_ids: provider_ids([
            ("VoltPlayableRef", playable_ref.as_str()),
            ("VoltRef", playable_ref.as_str()),
            ("VoltSeasonId", season_id.as_str()),
        ]),
        user_data,
        defaults: BaseItemDtoDefaultFields::default(),
    }
}

fn selected_seasons<'a>(
    detail: &'a PlayerTitleDetail,
    query: &ShowsQuery,
) -> std::result::Result<Vec<&'a PlayerSeasonSummary>, Response> {
    if let Some(season_id) = normalized_query_value(query.season_id.as_deref()) {
        let season_id = season_id
            .parse::<SeasonId>()
            .map_err(|_| StatusCode::BAD_REQUEST.into_response())?
            .to_string();
        let seasons = detail
            .seasons
            .iter()
            .filter(|season| jellyfin_guid_matches(season.season_id, &season_id))
            .collect::<Vec<_>>();
        if seasons.is_empty() {
            return Err(StatusCode::NOT_FOUND.into_response());
        }
        return Ok(seasons);
    }
    Ok(detail
        .seasons
        .iter()
        .filter(|season| {
            query
                .season
                .is_none_or(|season_number| season.season_number == season_number)
        })
        .filter(|season| season_allowed(season, query))
        .collect())
}

fn season_allowed(season: &PlayerSeasonSummary, query: &ShowsQuery) -> bool {
    match query.is_special_season {
        Some(true) => season.season_number == 0,
        Some(false) => season.season_number != 0,
        None => true,
    }
}

fn include_user_data(query: &ShowsQuery) -> bool {
    query.enable_user_data.unwrap_or(true)
}

fn apply_episode_item_filters(
    mut items: Vec<BaseItemResponse>,
    query: &ShowsQuery,
) -> Vec<BaseItemResponse> {
    if let Some(start_item_id) = normalized_query_value(query.start_item_id.as_deref()) {
        items = skip_through_item(items, start_item_id);
    }

    apply_adjacent_item_filter(items, query)
}

fn apply_adjacent_item_filter(
    items: Vec<BaseItemResponse>,
    query: &ShowsQuery,
) -> Vec<BaseItemResponse> {
    if let Some(adjacent_to) = normalized_query_value(query.adjacent_to.as_deref()) {
        return adjacent_items(items, adjacent_to);
    }

    items
}

fn apply_random_sort(items: &mut [BaseItemResponse], query: &ShowsQuery) {
    if query
        .sort_by
        .as_deref()
        .is_some_and(sort_by_includes_random)
    {
        shuffle_items(items);
    }
}

fn sort_by_includes_random(value: &str) -> bool {
    value
        .split(',')
        .any(|part| part.trim().eq_ignore_ascii_case("Random"))
}

fn shuffle_items<T>(items: &mut [T]) {
    if items.len() < 2 {
        return;
    }

    let seed = random_sort_seed();
    shuffle_items_with_seed(items, seed);
}

fn shuffle_items_with_seed<T>(items: &mut [T], seed: u64) {
    let mut state = non_zero_seed(seed);
    for index in (1..items.len()).rev() {
        let random_index = (next_random(&mut state) as usize) % (index + 1);
        items.swap(index, random_index);
    }
}

fn random_sort_seed() -> u64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0);
    let sequence = RANDOM_SORT_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    nanos ^ sequence.wrapping_mul(0x9e37_79b9_7f4a_7c15)
}

fn non_zero_seed(seed: u64) -> u64 {
    if seed == 0 {
        0xa5a5_5a5a_d3c3_b4b4
    } else {
        seed
    }
}

fn next_random(state: &mut u64) -> u64 {
    *state ^= *state >> 12;
    *state ^= *state << 25;
    *state ^= *state >> 27;
    (*state).wrapping_mul(0x2545_f491_4f6c_dd1d)
}

fn skip_through_item(items: Vec<BaseItemResponse>, start_item_id: &str) -> Vec<BaseItemResponse> {
    let Some(index) = items
        .iter()
        .position(|item| jellyfin_guid_matches(&item.id, start_item_id))
    else {
        return Vec::new();
    };

    items.into_iter().skip(index).collect()
}

fn adjacent_items(items: Vec<BaseItemResponse>, adjacent_to: &str) -> Vec<BaseItemResponse> {
    let Some(index) = items
        .iter()
        .position(|item| jellyfin_guid_matches(&item.id, adjacent_to))
    else {
        return Vec::new();
    };
    let previous_index = index.checked_sub(1);
    let next_index = (index + 1 < items.len()).then_some(index + 1);

    items
        .into_iter()
        .enumerate()
        .filter_map(|(item_index, item)| {
            (Some(item_index) == previous_index
                || item_index == index
                || Some(item_index) == next_index)
                .then_some(item)
        })
        .collect()
}

fn empty_query_result_response(start_index: u32) -> Response {
    (
        StatusCode::OK,
        Json(QueryResultResponse {
            items: Vec::new(),
            total_record_count: 0,
            start_index,
        }),
    )
        .into_response()
}

fn default_user_data() -> ItemUserDataResponse {
    ItemUserDataResponse {
        playback_position_ticks: 0,
        play_count: 0,
        is_favorite: false,
        played: false,
    }
}

fn user_data_from_player(data: Option<&PlayerUserItemData>) -> ItemUserDataResponse {
    data.map(|data| ItemUserDataResponse {
        playback_position_ticks: 0,
        play_count: data.play_count,
        is_favorite: data.is_favorite,
        played: data.played,
    })
    .unwrap_or_else(default_user_data)
}

fn user_data_for_episode(
    state: &ApiState,
    actor: &ActorContext,
    episode_id: EpisodeId,
) -> std::result::Result<ItemUserDataResponse, Response> {
    let item_ref = format!("episode:{episode_id}");
    state
        .app
        .user_item_data(actor, &item_ref)
        .map(|data| ItemUserDataResponse {
            playback_position_ticks: 0,
            play_count: data.play_count,
            is_favorite: data.is_favorite,
            played: data.played,
        })
        .map_err(|error| {
            warn!(
                %error,
                episode_id = %episode_id,
                "failed to load user data for jellyfin-compatible show episode"
            );
            StatusCode::FORBIDDEN.into_response()
        })
}

fn episode_id_from_playable_ref(playable_ref: &str) -> Option<EpisodeId> {
    let ("episode", episode_id) = playable_ref.split_once(':')? else {
        return None;
    };
    episode_id.parse::<EpisodeId>().ok()
}

fn upcoming_min_aired_on() -> NaiveDate {
    let today = Utc::now().date_naive();
    today.checked_sub_signed(Duration::days(1)).unwrap_or(today)
}

fn parse_episode_aired_on(value: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .ok()
        .or_else(|| {
            DateTime::parse_from_rfc3339(value)
                .ok()
                .map(|value| value.date_naive())
        })
}

fn total_record_count(items_len: usize, query: &ShowsQuery) -> u64 {
    if query.enable_total_record_count.unwrap_or(true) {
        items_len as u64
    } else {
        0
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

fn page_vec<T>(items: Vec<T>, start_index: u32, limit: Option<u32>) -> Vec<T> {
    let start = start_index as usize;
    if start >= items.len() {
        return Vec::new();
    }
    let end = limit
        .map(|limit| start.saturating_add(limit as usize).min(items.len()))
        .unwrap_or(items.len());
    items.into_iter().skip(start).take(end - start).collect()
}

fn provider_ids<const N: usize>(pairs: [(&str, &str); N]) -> BTreeMap<String, String> {
    pairs
        .into_iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
}

fn installation_id(state: &ApiState, context: &str) -> std::result::Result<String, Response> {
    state.app.installation_id().map_err(|error| {
        warn!(%error, context, "failed to resolve installation id for jellyfin-compatible shows");
        StatusCode::INTERNAL_SERVER_ERROR.into_response()
    })
}

fn normalized_query_value(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn requested_user_id(
    actor: &ActorContext,
    requested_user_id: Option<&str>,
) -> std::result::Result<UserId, Response> {
    match normalized_query_value(requested_user_id) {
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
            warn!(%error, %user_id, "failed to load user for jellyfin-compatible shows");
            Err(StatusCode::FORBIDDEN.into_response())
        }
    }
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

#[cfg(test)]
mod tests {
    use super::{shuffle_items_with_seed, sort_by_includes_random};

    #[test]
    fn sort_by_includes_random_accepts_jellyfin_query_values() {
        assert!(sort_by_includes_random("Random"));
        assert!(sort_by_includes_random("SortName, Random"));
        assert!(sort_by_includes_random("random"));
        assert!(!sort_by_includes_random("SortName"));
    }

    #[test]
    fn shuffle_items_with_seed_reorders_items_without_dropping_entries() {
        let original = vec![1, 2, 3, 4, 5];
        let mut items = original.clone();

        shuffle_items_with_seed(&mut items, 42);

        assert_ne!(items, original);
        items.sort_unstable();
        assert_eq!(items, original);
    }
}
