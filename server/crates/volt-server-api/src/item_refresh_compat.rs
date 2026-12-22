use std::net::SocketAddr;

use axum::extract::{ConnectInfo, Path as AxumPath, RawQuery, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use tracing::warn;
use volt_model::identity::ids::{EpisodeId, LibraryId, MovieId, SeasonId, SeriesId};
use volt_server_core::authz::model::ActorContext;

use crate::schema::{ApiState, is_away_from_home, request_actor};

pub(crate) async fn refresh_item_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    RawQuery(raw_query): RawQuery,
) -> Response {
    let actor = match admin_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    if let Err(response) = validate_refresh_query(raw_query.as_deref()) {
        return response;
    }
    let root_id = match lookup_refresh_root(&state, &actor, &item_id) {
        Ok(Some(root_id)) => root_id,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(response) => return response,
    };

    if let Err(error) = state.app.scan_library_root(&actor, root_id) {
        warn!(
            %error,
            root_id = %root_id,
            item_id,
            "failed to scan root during jellyfin-compatible item refresh"
        );
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }

    StatusCode::NO_CONTENT.into_response()
}

fn validate_refresh_query(raw_query: Option<&str>) -> std::result::Result<(), Response> {
    let Some(raw_query) = raw_query else {
        return Ok(());
    };
    for (key, value) in url::form_urlencoded::parse(raw_query.as_bytes()) {
        if key.eq_ignore_ascii_case("metadataRefreshMode")
            || key.eq_ignore_ascii_case("imageRefreshMode")
        {
            validate_refresh_mode(value.as_ref())?;
        } else if key.eq_ignore_ascii_case("replaceAllMetadata")
            || key.eq_ignore_ascii_case("replaceAllImages")
            || key.eq_ignore_ascii_case("regenerateTrickplay")
        {
            validate_refresh_bool(value.as_ref())?;
        }
    }
    Ok(())
}

fn validate_refresh_mode(value: &str) -> std::result::Result<(), Response> {
    if matches!(value, "0" | "1" | "2" | "3")
        || value.eq_ignore_ascii_case("None")
        || value.eq_ignore_ascii_case("ValidationOnly")
        || value.eq_ignore_ascii_case("Default")
        || value.eq_ignore_ascii_case("FullRefresh")
    {
        Ok(())
    } else {
        Err(StatusCode::BAD_REQUEST.into_response())
    }
}

fn validate_refresh_bool(value: &str) -> std::result::Result<(), Response> {
    if value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("false") {
        Ok(())
    } else {
        Err(StatusCode::BAD_REQUEST.into_response())
    }
}

fn lookup_refresh_root(
    state: &ApiState,
    actor: &ActorContext,
    item_id: &str,
) -> std::result::Result<Option<LibraryId>, Response> {
    if item_id.parse::<uuid::Uuid>().is_err() {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }

    if let Ok(library_id) = item_id.parse::<LibraryId>() {
        let roots = state.app.library_roots(actor).map_err(|error| {
            warn!(%error, "failed to list roots for jellyfin-compatible item refresh");
            StatusCode::FORBIDDEN.into_response()
        })?;
        if roots.iter().any(|root| root.id == library_id) {
            return Ok(Some(library_id));
        }
    }

    if let Ok(movie_id) = item_id.parse::<MovieId>() {
        match state.app.movie(actor, movie_id) {
            Ok(Some(movie)) => return Ok(Some(movie.library_root_id)),
            Ok(None) => {}
            Err(error) => {
                warn!(%error, item_id, "failed to load movie for jellyfin-compatible item refresh");
                return Err(StatusCode::FORBIDDEN.into_response());
            }
        }
    }

    if let Ok(series_id) = item_id.parse::<SeriesId>() {
        match state.app.series_detail(actor, series_id) {
            Ok(Some(series)) => return Ok(Some(series.library_root_id)),
            Ok(None) => {}
            Err(error) => {
                warn!(%error, item_id, "failed to load series for jellyfin-compatible item refresh");
                return Err(StatusCode::FORBIDDEN.into_response());
            }
        }
    }

    if let Ok(episode_id) = item_id.parse::<EpisodeId>() {
        match state.app.episode(actor, episode_id) {
            Ok(Some(episode)) => match state.app.series_detail(actor, episode.series_id) {
                Ok(Some(series)) => return Ok(Some(series.library_root_id)),
                Ok(None) => {}
                Err(error) => {
                    warn!(
                        %error,
                        item_id,
                        series_id = %episode.series_id,
                        "failed to load episode series for jellyfin-compatible item refresh"
                    );
                    return Err(StatusCode::FORBIDDEN.into_response());
                }
            },
            Ok(None) => {}
            Err(error) => {
                warn!(%error, item_id, "failed to load episode for jellyfin-compatible item refresh");
                return Err(StatusCode::FORBIDDEN.into_response());
            }
        }
    }

    if let Ok(season_id) = item_id.parse::<SeasonId>()
        && let Some(root_id) = season_library_root(state, actor, season_id)?
    {
        return Ok(Some(root_id));
    }

    Ok(None)
}

fn season_library_root(
    state: &ApiState,
    actor: &ActorContext,
    season_id: SeasonId,
) -> std::result::Result<Option<LibraryId>, Response> {
    let place = state
        .app
        .player_item_place(actor, &season_id.to_string())
        .map_err(|error| {
            warn!(%error, %season_id, "failed to look up season for jellyfin-compatible item refresh");
            StatusCode::FORBIDDEN.into_response()
        })?;
    Ok(place
        .filter(|place| place.season_id == Some(season_id) && place.episode_id.is_none())
        .map(|place| place.library.id))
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
