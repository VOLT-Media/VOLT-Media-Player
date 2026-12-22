use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use tracing::warn;
use volt_model::identity::ids::LibraryId;
use volt_model::player::{
    PlayerEpisodeEntry, PlayerLibrary, PlayerSeasonDetail, PlayerTitleCard, PlayerTitleDetail,
};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::player::service::PlayerReading;
use volt_server_core::library::persistence::StoreLibraryRepository;
use volt_server_core::library::model::{LibraryBrowsePage, MAX_LIBRARY_BROWSE_PAGE_LIMIT};

use super::jellyfin_guid_matches;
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
    let failed = |error: anyhow::Error| {
        warn!(%error, item_id, "failed to look up jellyfin-compatible item");
        StatusCode::FORBIDDEN.into_response()
    };
    let Some(place) = state
        .app
        .player_item_place(actor, item_id)
        .map_err(failed)?
    else {
        return Ok(None);
    };
    let Some(season_id) = place.season_id else {
        return Ok(Some(ItemLookup::Title(FoundTitle {
            library: place.library,
            card: place.card,
        })));
    };
    let library = place.library;
    let Some(series) = state
        .app
        .player_title(actor, &library.slug, &place.card.title_slug)
        .map_err(failed)?
    else {
        return Ok(None);
    };
    let Some(episode_id) = place.episode_id else {
        return Ok(Some(ItemLookup::Season(FoundSeason { library, series })));
    };
    let Some(entry) = series
        .seasons
        .iter()
        .find(|season| jellyfin_guid_matches(&season.season_id, &season_id.to_string()))
    else {
        return Ok(None);
    };
    let Some(season) = state
        .app
        .player_season(
            actor,
            &library.slug,
            &series.title_slug,
            &entry.season_slug,
        )
        .map_err(failed)?
    else {
        return Ok(None);
    };
    let episode = season
        .episodes
        .iter()
        .find(|episode| jellyfin_guid_matches(&episode.episode_id, &episode_id.to_string()))
        .cloned();
    Ok(episode.map(|episode| {
        ItemLookup::Episode(FoundEpisode {
            library,
            series,
            season,
            episode,
        })
    }))
}

pub(super) type Reading = PlayerReading<StoreLibraryRepository>;

pub(super) fn all_title_cards_for_library(
    state: &ApiState,
    actor: &ActorContext,
    library: &PlayerLibrary,
    context: &'static str,
) -> std::result::Result<Vec<PlayerTitleCard>, Response> {
    let reading = state.app.player_reading(actor).map_err(|error| {
        warn!(%error, library_id = %library.id, context, "failed to open jellyfin-compatible library");
        StatusCode::FORBIDDEN.into_response()
    })?;
    title_cards(&reading, library, context)
}

pub(super) fn title_cards(
    reading: &Reading,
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
        let page_result = match reading.library(&library.slug, page) {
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
