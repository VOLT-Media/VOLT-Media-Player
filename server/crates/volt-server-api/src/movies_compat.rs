use std::cmp::Ordering;
use std::collections::{BTreeMap, HashSet};
use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use tracing::warn;
use volt_model::identity::ids::{LibraryId, UserId};
use volt_model::player::{PlayerLibrary, PlayerTitleCard, PlayerTitleKind, PlayerUserItemData};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::library::model::{LibraryBrowsePage, MAX_LIBRARY_BROWSE_PAGE_LIMIT};

use crate::base_item_dto::BaseItemDtoDefaultFields;
use crate::images_compat::poster_tags;
use crate::schema::{ApiState, is_away_from_home, request_actor};

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MovieRecommendationsQuery {
    #[serde(default, alias = "UserId")]
    user_id: Option<String>,
    #[serde(default, alias = "ParentId")]
    parent_id: Option<String>,
    #[serde(default, alias = "Fields")]
    fields: Option<String>,
    #[serde(default, alias = "CategoryLimit")]
    category_limit: Option<i64>,
    #[serde(default, alias = "ItemLimit")]
    item_limit: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct RecommendationResponse {
    items: Vec<BaseItemResponse>,
    recommendation_type: &'static str,
    baseline_item_name: String,
    category_id: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct BaseItemResponse {
    name: String,
    server_id: String,
    id: String,
    #[serde(rename = "Type")]
    item_type: &'static str,
    is_folder: bool,
    parent_id: String,
    media_type: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    overview: Option<String>,
    sort_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    production_year: Option<u16>,
    premiere_date: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    run_time_ticks: Option<u64>,
    image_tags: BTreeMap<String, String>,
    backdrop_image_tags: Vec<String>,
    provider_ids: BTreeMap<String, String>,
    user_data: UserDataResponse,
    #[serde(flatten)]
    defaults: BaseItemDtoDefaultFields,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct UserDataResponse {
    playback_position_ticks: u64,
    play_count: u32,
    is_favorite: bool,
    played: bool,
}

#[derive(Debug, Clone)]
struct MovieCandidate {
    card: PlayerTitleCard,
    parent_id: String,
}

pub(crate) async fn recommendations_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<MovieRecommendationsQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if let Err(response) = ensure_requested_user_visible(&state, &actor, query.user_id.as_deref()) {
        return response;
    }
    let category_limit = match non_negative_limit(query.category_limit, 5) {
        Ok(limit) => limit,
        Err(response) => return response,
    };
    let item_limit = match non_negative_limit(query.item_limit, 8) {
        Ok(limit) => limit,
        Err(response) => return response,
    };
    let parent_id = match parent_filter(query.parent_id.as_deref()) {
        Ok(parent_id) => parent_id,
        Err(response) => return response,
    };
    let _fields = query.fields;
    if category_limit == 0 || item_limit == 0 {
        return (StatusCode::OK, Json(Vec::<RecommendationResponse>::new())).into_response();
    }

    let server_id = match installation_id(&state, "movie recommendations") {
        Ok(server_id) => server_id,
        Err(response) => return response,
    };
    let candidates = match movie_candidates(&state, &actor, parent_id) {
        Ok(candidates) => candidates,
        Err(response) => return response,
    };
    let recommendations =
        recommendation_categories(&candidates, category_limit, item_limit, &server_id);

    (StatusCode::OK, Json(recommendations)).into_response()
}

fn movie_candidates(
    state: &ApiState,
    actor: &ActorContext,
    parent_id: Option<LibraryId>,
) -> std::result::Result<Vec<MovieCandidate>, Response> {
    let libraries = state.app.player_libraries(actor).map_err(|error| {
        warn!(%error, "failed to list libraries for jellyfin-compatible movie recommendations");
        StatusCode::FORBIDDEN.into_response()
    })?;

    let mut candidates = Vec::new();
    for library in libraries {
        if parent_id.is_some_and(|parent_id| parent_id != library.id) {
            continue;
        }
        let parent_id = library.id.to_string();
        candidates.extend(
            all_title_cards_for_library(state, actor, &library)?
                .into_iter()
                .filter(|card| matches!(card.kind, PlayerTitleKind::Movie))
                .map(|card| MovieCandidate {
                    card,
                    parent_id: parent_id.clone(),
                }),
        );
    }
    candidates.sort_by(|left, right| {
        left.card
            .title
            .cmp(&right.card.title)
            .then(left.parent_id.cmp(&right.parent_id))
            .then(left.card.title_ref.cmp(&right.card.title_ref))
    });
    Ok(candidates)
}

fn all_title_cards_for_library(
    state: &ApiState,
    actor: &ActorContext,
    library: &PlayerLibrary,
) -> std::result::Result<Vec<PlayerTitleCard>, Response> {
    let mut items = Vec::new();
    let mut offset = 0_u32;
    loop {
        let page =
            LibraryBrowsePage::new(MAX_LIBRARY_BROWSE_PAGE_LIMIT, offset).map_err(|error| {
                warn!(%error, "failed to build internal jellyfin-compatible movies page");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            })?;
        let page_result = state
            .app
            .player_library(actor, &library.slug, page)
            .map_err(|error| {
                warn!(
                    %error,
                    library_id = %library.id,
                    "failed to list library titles for jellyfin-compatible movie recommendations"
                );
                StatusCode::FORBIDDEN.into_response()
            })?;
        let Some(page_result) = page_result else {
            return Ok(items);
        };
        let count = page_result.items.len() as u32;
        items.extend(page_result.items);
        if count < MAX_LIBRARY_BROWSE_PAGE_LIMIT {
            return Ok(items);
        }
        offset = offset.saturating_add(MAX_LIBRARY_BROWSE_PAGE_LIMIT);
    }
}

fn recommendation_categories(
    candidates: &[MovieCandidate],
    category_limit: u32,
    item_limit: u32,
    server_id: &str,
) -> Vec<RecommendationResponse> {
    let mut categories = Vec::new();
    let mut used_category_ids = HashSet::new();

    let mut played = candidates
        .iter()
        .filter(|candidate| candidate_has_played_signal(candidate))
        .cloned()
        .collect::<Vec<_>>();
    played.sort_by(compare_recent_activity);
    append_recommendation_categories(
        &mut categories,
        &mut used_category_ids,
        candidates,
        played,
        "SimilarToRecentlyPlayed",
        category_limit,
        item_limit,
        server_id,
    );

    let mut liked = candidates
        .iter()
        .filter(|candidate| candidate_is_favorite(candidate))
        .cloned()
        .collect::<Vec<_>>();
    liked.sort_by(compare_title);
    append_recommendation_categories(
        &mut categories,
        &mut used_category_ids,
        candidates,
        liked,
        "SimilarToLikedItem",
        category_limit,
        item_limit,
        server_id,
    );

    categories
}

fn append_recommendation_categories(
    categories: &mut Vec<RecommendationResponse>,
    used_category_ids: &mut HashSet<String>,
    candidates: &[MovieCandidate],
    baselines: Vec<MovieCandidate>,
    recommendation_type: &'static str,
    category_limit: u32,
    item_limit: u32,
    server_id: &str,
) {
    for baseline in baselines {
        if categories.len() >= category_limit as usize {
            break;
        }
        let category_id = title_id(&baseline.card.title_ref);
        if used_category_ids.contains(&category_id) {
            continue;
        }
        let items = recommendation_items(candidates, &baseline, item_limit, server_id);
        if items.is_empty() {
            continue;
        }
        used_category_ids.insert(category_id.clone());
        categories.push(RecommendationResponse {
            items,
            recommendation_type,
            baseline_item_name: baseline.card.title,
            category_id,
        });
    }
}

fn recommendation_items(
    candidates: &[MovieCandidate],
    baseline: &MovieCandidate,
    item_limit: u32,
    server_id: &str,
) -> Vec<BaseItemResponse> {
    let mut items = candidates
        .iter()
        .filter(|candidate| candidate.parent_id == baseline.parent_id)
        .filter(|candidate| candidate.card.title_ref != baseline.card.title_ref)
        .collect::<Vec<_>>();
    items.sort_by(|left, right| {
        candidate_is_played(left)
            .cmp(&candidate_is_played(right))
            .then(left.card.title.cmp(&right.card.title))
            .then(left.card.title_ref.cmp(&right.card.title_ref))
    });
    items
        .into_iter()
        .take(item_limit as usize)
        .map(|candidate| movie_item(candidate, server_id))
        .collect()
}

fn movie_item(candidate: &MovieCandidate, server_id: &str) -> BaseItemResponse {
    let production_year = candidate
        .card
        .subtitle
        .as_deref()
        .and_then(|subtitle| subtitle.parse::<u16>().ok());

    BaseItemResponse {
        name: candidate.card.title.clone(),
        server_id: server_id.to_string(),
        id: title_id(&candidate.card.title_ref),
        item_type: "Movie",
        is_folder: false,
        parent_id: candidate.parent_id.clone(),
        media_type: "Video",
        overview: candidate.card.summary.clone(),
        sort_name: candidate.card.title.clone(),
        production_year,
        premiere_date: None,
        run_time_ticks: candidate.card.runtime_ms.map(ms_to_ticks),
        image_tags: poster_tags(candidate.card.poster_url.as_deref()),
        backdrop_image_tags: Vec::new(),
        provider_ids: provider_ids([
            ("VoltRef", candidate.card.title_ref.as_str()),
            ("VoltTitleSlug", candidate.card.title_slug.as_str()),
        ]),
        user_data: candidate
            .card
            .user_data
            .as_ref()
            .map(user_data_response)
            .unwrap_or_else(default_user_data),
        defaults: BaseItemDtoDefaultFields::default(),
    }
}

fn candidate_has_played_signal(candidate: &&MovieCandidate) -> bool {
    candidate
        .card
        .user_data
        .as_ref()
        .map(|data| data.played || data.play_count > 0 || data.last_played_at_ms.is_some())
        .unwrap_or(false)
}

fn candidate_is_favorite(candidate: &&MovieCandidate) -> bool {
    candidate
        .card
        .user_data
        .as_ref()
        .map(|data| data.is_favorite)
        .unwrap_or(false)
}

fn candidate_is_played(candidate: &&MovieCandidate) -> bool {
    candidate
        .card
        .user_data
        .as_ref()
        .map(|data| data.played)
        .unwrap_or(false)
}

fn compare_recent_activity(left: &MovieCandidate, right: &MovieCandidate) -> Ordering {
    user_activity_rank(&right.card)
        .cmp(&user_activity_rank(&left.card))
        .then(left.card.title.cmp(&right.card.title))
        .then(left.card.title_ref.cmp(&right.card.title_ref))
}

fn compare_title(left: &MovieCandidate, right: &MovieCandidate) -> Ordering {
    left.card
        .title
        .cmp(&right.card.title)
        .then(left.card.title_ref.cmp(&right.card.title_ref))
}

fn user_activity_rank(card: &PlayerTitleCard) -> (u64, u64, u32) {
    card.user_data
        .as_ref()
        .map(|data| {
            (
                data.last_played_at_ms.unwrap_or(0),
                data.updated_at_ms,
                data.play_count,
            )
        })
        .unwrap_or((0, 0, 0))
}

fn user_data_response(data: &PlayerUserItemData) -> UserDataResponse {
    UserDataResponse {
        playback_position_ticks: 0,
        play_count: data.play_count,
        is_favorite: data.is_favorite,
        played: data.played,
    }
}

fn default_user_data() -> UserDataResponse {
    UserDataResponse {
        playback_position_ticks: 0,
        play_count: 0,
        is_favorite: false,
        played: false,
    }
}

fn provider_ids<const N: usize>(pairs: [(&str, &str); N]) -> BTreeMap<String, String> {
    pairs
        .into_iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
}

fn parent_filter(value: Option<&str>) -> std::result::Result<Option<LibraryId>, Response> {
    normalized_query_value(value)
        .map(|parent_id| {
            parent_id
                .parse::<LibraryId>()
                .map_err(|_| StatusCode::BAD_REQUEST.into_response())
        })
        .transpose()
}

fn non_negative_limit(value: Option<i64>, default: u32) -> std::result::Result<u32, Response> {
    match value {
        Some(value) if value < 0 => Err(StatusCode::BAD_REQUEST.into_response()),
        Some(value) => u32::try_from(value).map_err(|_| StatusCode::BAD_REQUEST.into_response()),
        None => Ok(default),
    }
}

fn ensure_requested_user_visible(
    state: &ApiState,
    actor: &ActorContext,
    requested_user_id: Option<&str>,
) -> std::result::Result<(), Response> {
    let Some(user_id) = normalized_query_value(requested_user_id) else {
        return Ok(());
    };
    let user_id = user_id
        .parse::<UserId>()
        .map_err(|_| StatusCode::BAD_REQUEST.into_response())?;
    if actor.is_system || actor.user_id() == Some(user_id) {
        return Ok(());
    }

    match state.app.user(actor, user_id) {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(StatusCode::NOT_FOUND.into_response()),
        Err(error) => {
            warn!(%error, %user_id, "failed to load user for jellyfin-compatible movie recommendations");
            Err(StatusCode::FORBIDDEN.into_response())
        }
    }
}

fn normalized_query_value(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn title_id(title_ref: &str) -> String {
    title_ref
        .rsplit_once(':')
        .map(|(_, id)| id)
        .unwrap_or(title_ref)
        .to_string()
}

fn ms_to_ticks(value: u64) -> u64 {
    value.saturating_mul(10_000)
}

fn installation_id(state: &ApiState, context: &str) -> std::result::Result<String, Response> {
    state.app.installation_id().map_err(|error| {
        warn!(%error, context, "failed to load installation id");
        StatusCode::INTERNAL_SERVER_ERROR.into_response()
    })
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
