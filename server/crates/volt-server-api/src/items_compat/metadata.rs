use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use tracing::warn;
use volt_model::identity::ids::{EpisodeId, LibraryId, MovieId, SeasonId, SeriesId};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::library::commands::{
    UpdateLibraryRootCollectionType, UpdateLibraryRootCollectionTypeOutcome,
};
use volt_server_core::library::model::{LibraryBrowsePage, MAX_LIBRARY_BROWSE_PAGE_LIMIT};

use crate::item_lookup_compat::{ExternalIdInfoResponse, external_id_infos, lookup_item_kind};
use crate::localization_compat::{
    CountryInfoResponse, CultureResponse, ParentalRatingResponse, countries, cultures,
    parental_ratings,
};
use crate::schema::ApiState;

use super::request::elevated_actor;

#[derive(Debug, Default, serde::Deserialize)]
pub(crate) struct ContentTypeQuery {
    #[serde(default, alias = "ContentType", alias = "contentType")]
    content_type: Option<String>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct MetadataEditorResponse {
    parental_rating_options: Vec<ParentalRatingResponse>,
    countries: Vec<CountryInfoResponse>,
    cultures: Vec<CultureResponse>,
    external_id_infos: Vec<ExternalIdInfoResponse>,
    content_type: Option<String>,
    content_type_options: Vec<MetadataContentTypeOptionResponse>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct MetadataContentTypeOptionResponse {
    name: &'static str,
    value: &'static str,
}

pub(crate) async fn update_item_content_type_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
    Query(query): Query<ContentTypeQuery>,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let root_id = match content_type_root_id(&state, &actor, &item_id) {
        Ok(Some(root_id)) => root_id,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(response) => return response,
    };
    match state.app.update_library_root_collection_type(
        &actor,
        UpdateLibraryRootCollectionType {
            root_id,
            collection_type: normalized_content_type(query.content_type),
        },
    ) {
        Ok(UpdateLibraryRootCollectionTypeOutcome::Updated(_)) => {
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(UpdateLibraryRootCollectionTypeOutcome::NotFound) => {
            StatusCode::NOT_FOUND.into_response()
        }
        Err(error) => {
            warn!(%error, %item_id, "failed to update jellyfin-compatible item content type");
            StatusCode::FORBIDDEN.into_response()
        }
    }
}

pub(crate) async fn metadata_editor_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(item_id): AxumPath<String>,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let kind = match lookup_item_kind(&state, &actor, &item_id) {
        Ok(Some(kind)) => kind,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(response) => return response,
    };
    let (content_type, content_type_options) =
        match metadata_content_type(&state, &actor, &item_id, kind) {
            Ok(content_type) => content_type,
            Err(response) => return response,
        };
    let response = MetadataEditorResponse {
        parental_rating_options: parental_ratings(),
        countries: countries(),
        cultures: cultures(),
        external_id_infos: external_id_infos(kind),
        content_type,
        content_type_options,
    };

    (StatusCode::OK, Json(response)).into_response()
}

fn content_type_root_id(
    state: &ApiState,
    actor: &ActorContext,
    item_id: &str,
) -> std::result::Result<Option<LibraryId>, Response> {
    if item_id.parse::<uuid::Uuid>().is_err() {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }

    if let Ok(library_id) = item_id.parse::<LibraryId>() {
        let roots = state.app.library_roots(actor).map_err(|error| {
            warn!(%error, "failed to list roots for jellyfin-compatible content type update");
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
                warn!(%error, item_id, "failed to load movie for jellyfin-compatible content type update");
                return Err(StatusCode::FORBIDDEN.into_response());
            }
        }
    }

    if let Ok(series_id) = item_id.parse::<SeriesId>() {
        match state.app.series_detail(actor, series_id) {
            Ok(Some(series)) => return Ok(Some(series.library_root_id)),
            Ok(None) => {}
            Err(error) => {
                warn!(%error, item_id, "failed to load series for jellyfin-compatible content type update");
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
                        "failed to load episode series for jellyfin-compatible content type update"
                    );
                    return Err(StatusCode::FORBIDDEN.into_response());
                }
            },
            Ok(None) => {}
            Err(error) => {
                warn!(%error, item_id, "failed to load episode for jellyfin-compatible content type update");
                return Err(StatusCode::FORBIDDEN.into_response());
            }
        }
    }

    if let Ok(season_id) = item_id.parse::<SeasonId>() {
        return content_type_season_root_id(state, actor, season_id);
    }

    Ok(None)
}

fn content_type_season_root_id(
    state: &ApiState,
    actor: &ActorContext,
    season_id: SeasonId,
) -> std::result::Result<Option<LibraryId>, Response> {
    let mut offset = 0_u32;
    loop {
        let page =
            LibraryBrowsePage::new(MAX_LIBRARY_BROWSE_PAGE_LIMIT, offset).map_err(|error| {
                warn!(%error, "failed to build series page for jellyfin-compatible content type update");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            })?;
        let series_page = state.app.series_list(actor, page).map_err(|error| {
            warn!(%error, "failed to list series for jellyfin-compatible content type update");
            StatusCode::FORBIDDEN.into_response()
        })?;
        for series in &series_page.nodes {
            let Some(detail) = state.app.series_detail(actor, series.id).map_err(|error| {
                warn!(
                    %error,
                    series_id = %series.id,
                    "failed to load series detail for jellyfin-compatible content type update"
                );
                StatusCode::FORBIDDEN.into_response()
            })?
            else {
                continue;
            };
            if detail.seasons.iter().any(|season| season.id == season_id) {
                return Ok(Some(detail.library_root_id));
            }
        }
        if series_page.total_count <= u64::from(offset + MAX_LIBRARY_BROWSE_PAGE_LIMIT) {
            break;
        }
        offset = offset.saturating_add(MAX_LIBRARY_BROWSE_PAGE_LIMIT);
    }

    Ok(None)
}

fn metadata_content_type(
    state: &ApiState,
    actor: &ActorContext,
    item_id: &str,
    kind: crate::item_lookup_compat::LookupItemKind,
) -> std::result::Result<(Option<String>, Vec<MetadataContentTypeOptionResponse>), Response> {
    if matches!(
        kind,
        crate::item_lookup_compat::LookupItemKind::CollectionFolder
    ) {
        return Ok((None, Vec::new()));
    }

    let Some(root_id) = content_type_root_id(state, actor, item_id)? else {
        return Ok((None, Vec::new()));
    };
    let roots = state.app.library_roots(actor).map_err(|error| {
        warn!(%error, "failed to list roots for jellyfin-compatible metadata editor content type");
        StatusCode::FORBIDDEN.into_response()
    })?;
    let content_type = roots
        .iter()
        .find(|root| root.id == root_id)
        .and_then(|root| normalized_content_type(root.collection_type.clone()));
    let options = metadata_content_type_options(content_type.as_deref());

    Ok((content_type, options))
}

fn metadata_content_type_options(
    content_type: Option<&str>,
) -> Vec<MetadataContentTypeOptionResponse> {
    let only_movie_show_options = content_type.is_none_or(|value| {
        value.eq_ignore_ascii_case("movies") || value.eq_ignore_ascii_case("tvshows")
    });

    all_metadata_content_type_options()
        .into_iter()
        .filter(|option| {
            !only_movie_show_options
                || option.value.is_empty()
                || option.value.eq_ignore_ascii_case("movies")
                || option.value.eq_ignore_ascii_case("tvshows")
        })
        .collect()
}

fn all_metadata_content_type_options() -> Vec<MetadataContentTypeOptionResponse> {
    vec![
        MetadataContentTypeOptionResponse {
            name: "Inherit",
            value: "",
        },
        MetadataContentTypeOptionResponse {
            name: "Movies",
            value: "movies",
        },
        MetadataContentTypeOptionResponse {
            name: "Music",
            value: "music",
        },
        MetadataContentTypeOptionResponse {
            name: "Shows",
            value: "tvshows",
        },
        MetadataContentTypeOptionResponse {
            name: "HomeVideos",
            value: "homevideos",
        },
        MetadataContentTypeOptionResponse {
            name: "MusicVideos",
            value: "musicvideos",
        },
        MetadataContentTypeOptionResponse {
            name: "Photos",
            value: "photos",
        },
    ]
}

fn normalized_content_type(value: Option<String>) -> Option<String> {
    value.and_then(|value| {
        let value = value.trim();
        (!value.is_empty()).then(|| value.to_ascii_lowercase())
    })
}
