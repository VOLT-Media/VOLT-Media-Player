use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use tracing::warn;
use volt_model::identity::ids::LibraryId;
use volt_model::player::{
    PlayerEpisodeEntry, PlayerLibrary, PlayerSeasonDetail, PlayerTitleCard, PlayerTitleDetail,
    PlayerTitleKind,
};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::library::model::{LibraryBrowsePage, MAX_LIBRARY_BROWSE_PAGE_LIMIT};

use super::{jellyfin_guid_matches, title_id};
use crate::schema::ApiState;

#[derive(Debug)]
pub(super) enum ItemLookup {
    Library(PlayerLibrary),
    Title(FoundTitle),
    Season(FoundSeason),
    Episode(FoundEpisode),
}

#[derive(Debug)]
pub(super) struct FoundTitle {
    pub(super) library: PlayerLibrary,
    pub(super) card: PlayerTitleCard,
}

#[derive(Debug)]
pub(super) struct FoundSeason {
    pub(super) library: PlayerLibrary,
    pub(super) series: PlayerTitleDetail,
}

#[derive(Debug)]
pub(super) struct FoundEpisode {
    pub(super) library: PlayerLibrary,
    pub(super) series: PlayerTitleDetail,
    pub(super) season: PlayerSeasonDetail,
    pub(super) episode: PlayerEpisodeEntry,
}

pub(super) fn item_lookup(
    state: &ApiState,
    actor: &ActorContext,
    item_id: &str,
) -> std::result::Result<Option<ItemLookup>, Response> {
    if item_id.parse::<LibraryId>().is_err() {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    let libraries = state.app.player_libraries(actor).map_err(|error| {
        warn!(%error, item_id, "failed to list libraries for jellyfin-compatible item lookup");
        StatusCode::FORBIDDEN.into_response()
    })?;
    if let Some(library) = libraries
        .iter()
        .find(|library| jellyfin_guid_matches(library.id, item_id))
    {
        return Ok(Some(ItemLookup::Library(library.clone())));
    }
    if let Some(found) = find_title_by_item_id(state, actor, &libraries, item_id)? {
        return Ok(Some(ItemLookup::Title(found)));
    }
    find_series_child_by_item_id(state, actor, &libraries, item_id)
}

pub(super) fn find_title_by_item_id(
    state: &ApiState,
    actor: &ActorContext,
    libraries: &[PlayerLibrary],
    item_id: &str,
) -> std::result::Result<Option<FoundTitle>, Response> {
    for library in libraries {
        let mut offset = 0_u32;
        loop {
            let page =
                LibraryBrowsePage::new(MAX_LIBRARY_BROWSE_PAGE_LIMIT, offset).map_err(|error| {
                    warn!(%error, "failed to build internal jellyfin-compatible detail page");
                    StatusCode::INTERNAL_SERVER_ERROR.into_response()
                })?;
            let page_result = match state.app.player_library(actor, &library.slug, page) {
                Ok(Some(page_result)) => page_result,
                Ok(None) => break,
                Err(error) => {
                    warn!(
                        %error,
                        library_id = %library.id,
                        item_id,
                        "failed to scan library for jellyfin-compatible item detail"
                    );
                    return Err(StatusCode::FORBIDDEN.into_response());
                }
            };
            if let Some(card) = page_result
                .items
                .into_iter()
                .find(|card| jellyfin_guid_matches(item_id, &title_id(&card.title_ref)))
            {
                return Ok(Some(FoundTitle {
                    library: library.clone(),
                    card,
                }));
            }
            if page_result.total_count <= u64::from(offset + MAX_LIBRARY_BROWSE_PAGE_LIMIT) {
                break;
            }
            offset = offset.saturating_add(MAX_LIBRARY_BROWSE_PAGE_LIMIT);
        }
    }
    Ok(None)
}

fn find_series_child_by_item_id(
    state: &ApiState,
    actor: &ActorContext,
    libraries: &[PlayerLibrary],
    item_id: &str,
) -> std::result::Result<Option<ItemLookup>, Response> {
    for library in libraries {
        for card in all_title_cards_for_library(state, actor, library, "series child lookup")?
            .into_iter()
            .filter(|card| matches!(card.kind, PlayerTitleKind::Series))
        {
            let detail = match state
                .app
                .player_title(actor, &library.slug, &card.title_slug)
            {
                Ok(Some(detail)) if matches!(detail.kind, PlayerTitleKind::Series) => detail,
                Ok(_) => continue,
                Err(error) => {
                    warn!(
                        %error,
                        library_id = %library.id,
                        item_id,
                        "failed to load series while resolving jellyfin-compatible item lookup"
                    );
                    return Err(StatusCode::FORBIDDEN.into_response());
                }
            };
            if detail
                .seasons
                .iter()
                .any(|season| jellyfin_guid_matches(season.season_id, item_id))
            {
                return Ok(Some(ItemLookup::Season(FoundSeason {
                    library: library.clone(),
                    series: detail,
                })));
            }

            for season in &detail.seasons {
                let season_detail = match state.app.player_season(
                    actor,
                    &library.slug,
                    &detail.title_slug,
                    &season.season_slug,
                ) {
                    Ok(Some(season_detail)) => season_detail,
                    Ok(None) => continue,
                    Err(error) => {
                        warn!(
                            %error,
                            library_id = %library.id,
                            item_id,
                            "failed to load season while resolving jellyfin-compatible item lookup"
                        );
                        return Err(StatusCode::FORBIDDEN.into_response());
                    }
                };
                if let Some(episode) = season_detail
                    .episodes
                    .iter()
                    .find(|episode| jellyfin_guid_matches(episode.episode_id, item_id))
                {
                    return Ok(Some(ItemLookup::Episode(FoundEpisode {
                        library: library.clone(),
                        series: detail.clone(),
                        episode: episode.clone(),
                        season: season_detail,
                    })));
                }
            }
        }
    }
    Ok(None)
}

pub(super) fn all_title_cards_for_library(
    state: &ApiState,
    actor: &ActorContext,
    library: &PlayerLibrary,
    context: &'static str,
) -> std::result::Result<Vec<PlayerTitleCard>, Response> {
    let mut offset = 0_u32;
    let mut cards = Vec::new();
    loop {
        let page =
            LibraryBrowsePage::new(MAX_LIBRARY_BROWSE_PAGE_LIMIT, offset).map_err(|error| {
                warn!(%error, context, "failed to build internal jellyfin-compatible library page");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            })?;
        let page_result = match state.app.player_library(actor, &library.slug, page) {
            Ok(Some(page_result)) => page_result,
            Ok(None) => return Ok(cards),
            Err(error) => {
                warn!(%error, library_id = %library.id, context, "failed to list jellyfin-compatible library page");
                return Err(StatusCode::FORBIDDEN.into_response());
            }
        };
        let total_count = page_result.total_count;
        cards.extend(page_result.items);
        if total_count <= u64::from(offset + MAX_LIBRARY_BROWSE_PAGE_LIMIT) {
            break;
        }
        offset = offset.saturating_add(MAX_LIBRARY_BROWSE_PAGE_LIMIT);
    }
    Ok(cards)
}
