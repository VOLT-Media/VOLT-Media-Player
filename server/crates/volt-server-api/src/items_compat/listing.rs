//! `/Items` listings: any mix of titles, seasons and episodes, filtered and sorted the
//! way Jellyfin apps ask for them, with only the requested page turned into responses.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::hash::{BuildHasher, RandomState};
use std::sync::Arc;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use tracing::warn;
use volt_model::identity::ids::LibraryId;
use volt_model::player::{
    PlayerEpisodeEntry, PlayerLibrary, PlayerSeasonDetail, PlayerSeasonSummary, PlayerTitleCard,
    PlayerTitleDetail, PlayerTitleKind, PlayerUserItemData,
};
use volt_server_core::authz::model::ActorContext;

use super::lookup::{ItemLookup, Reading, item_lookup, title_cards};
use super::query::SortKey;
use super::{
    ItemResponse, ItemsQuery, episode_item, item_type_list, jellyfin_guid_string, season_item,
    title_id, title_item, user_data_filters_match,
};
use crate::schema::ApiState;

/// What a listing covers.
pub(super) enum Scope {
    Libraries(Vec<PlayerLibrary>),
    Series(Arc<PlayerTitleDetail>),
    Season(Arc<PlayerTitleDetail>, PlayerSeasonDetail),
    Items(Vec<String>),
}

struct Wanted {
    movies: bool,
    series: bool,
    seasons: bool,
    episodes: bool,
}

enum Entry {
    Title(Box<PlayerTitleCard>, LibraryId),
    Season(Arc<PlayerTitleDetail>, PlayerSeasonSummary),
    Episode(
        Arc<PlayerTitleDetail>,
        Arc<PlayerSeasonDetail>,
        Box<PlayerEpisodeEntry>,
    ),
}

/// Whether the plain library page query cannot answer this request on its own.
pub(super) fn needs_listing(query: &ItemsQuery) -> bool {
    let include = item_type_list(query.include_item_types.as_deref());
    query.is_favorite.is_some()
        || query.is_played.is_some()
        || query.is_resumable.is_some()
        || query.years.is_some()
        || query.name_starts_with.is_some()
        || query.name_less_than.is_some()
        || !query.sort_by.is_empty()
        || query.exclude_item_types.is_some()
        || include
            .iter()
            .any(|kind| kind == "episode" || kind == "season")
}

/// The matching items on the requested page, and how many match in all.
pub(super) fn list_items(
    state: &ApiState,
    actor: &ActorContext,
    query: &ItemsQuery,
    server_id: &str,
    scope: Scope,
    include_user_data: bool,
) -> Result<(Vec<ItemResponse>, u64), Response> {
    let mut entries = collect(state, actor, query, scope)?;
    entries.retain(|entry| matches(entry, query));
    sort(&mut entries, query);
    let total = entries.len() as u64;
    let limit = query.limit.map_or(usize::MAX, |limit| limit as usize);
    let items = entries
        .into_iter()
        .skip(query.start_index.unwrap_or(0) as usize)
        .take(limit)
        .map(|entry| match entry {
            Entry::Title(card, library_id) => title_item(
                state,
                actor,
                *card,
                jellyfin_guid_string(library_id),
                server_id,
                include_user_data,
            ),
            Entry::Season(series, season) => {
                season_item(&series, &season, server_id, include_user_data)
            }
            Entry::Episode(series, season, episode) => episode_item(
                state,
                actor,
                &series,
                &season,
                &episode,
                server_id,
                include_user_data,
            ),
        })
        .collect();
    Ok((items, total))
}

fn collect(
    state: &ApiState,
    actor: &ActorContext,
    query: &ItemsQuery,
    scope: Scope,
) -> Result<Vec<Entry>, Response> {
    let mut entries = Vec::new();
    match scope {
        Scope::Libraries(libraries) => {
            // An untyped listing holds titles. Seasons and episodes are listed on request.
            let wanted = wanted(query, true, false, false);
            let reading = reading(state, actor)?;
            for library in libraries {
                for card in title_cards(&reading, &library, "items listing")? {
                    let children = (matches!(card.kind, PlayerTitleKind::Series)
                        && (wanted.seasons || wanted.episodes))
                        .then(|| reading.title(&library.slug, &card.title_slug));
                    if match card.kind {
                        PlayerTitleKind::Movie => wanted.movies,
                        PlayerTitleKind::Series => wanted.series,
                    } {
                        entries.push(Entry::Title(Box::new(card), library.id));
                    }
                    match children {
                        Some(Ok(Some(series))) => {
                            add_children(&reading, &Arc::new(series), &wanted, &mut entries)?;
                        }
                        Some(Err(error)) => {
                            warn!(%error, library_id = %library.id, "failed to list series for jellyfin-compatible items");
                            return Err(StatusCode::FORBIDDEN.into_response());
                        }
                        Some(Ok(None)) | None => {}
                    }
                }
            }
        }
        Scope::Series(series) => {
            let recursive = query.recursive == Some(true);
            let wanted = wanted(query, false, true, recursive);
            add_children(&reading(state, actor)?, &series, &wanted, &mut entries)?;
        }
        Scope::Season(series, season) => {
            if wanted(query, false, false, true).episodes {
                add_episodes(&series, season, &mut entries);
            }
        }
        Scope::Items(ids) => {
            for id in ids {
                match item_lookup(state, actor, &id) {
                    Ok(Some(ItemLookup::Title(found))) => {
                        entries.push(Entry::Title(Box::new(found.card), found.library.id));
                    }
                    Ok(Some(ItemLookup::Season(found))) => {
                        let season = found
                            .series
                            .seasons
                            .iter()
                            .find(|season| super::jellyfin_guid_matches(season.season_id, &id))
                            .cloned();
                        if let Some(season) = season {
                            entries.push(Entry::Season(Arc::new(found.series), season));
                        }
                    }
                    Ok(Some(ItemLookup::Episode(found))) => entries.push(Entry::Episode(
                        Arc::new(found.series),
                        Arc::new(found.season),
                        Box::new(found.episode),
                    )),
                    // Unknown items are left out, as Jellyfin does.
                    Ok(Some(ItemLookup::Library(_)) | None) => {}
                    Err(response) => return Err(response),
                }
            }
        }
    }
    Ok(entries)
}

fn wanted(query: &ItemsQuery, titles: bool, seasons: bool, episodes: bool) -> Wanted {
    let include = item_type_list(query.include_item_types.as_deref());
    let exclude = item_type_list(query.exclude_item_types.as_deref());
    let allows = |kind: &str, default: bool| {
        !exclude.iter().any(|excluded| excluded == kind)
            && if include.is_empty() {
                default
            } else {
                include.iter().any(|included| included == kind)
            }
    };
    Wanted {
        movies: allows("movie", titles),
        series: allows("series", titles),
        seasons: allows("season", seasons),
        episodes: allows("episode", episodes),
    }
}

fn reading(state: &ApiState, actor: &ActorContext) -> Result<Reading, Response> {
    state.app.player_reading(actor).map_err(|error| {
        warn!(%error, "failed to open the library for jellyfin-compatible items");
        StatusCode::FORBIDDEN.into_response()
    })
}

fn add_children(
    reading: &Reading,
    series: &Arc<PlayerTitleDetail>,
    wanted: &Wanted,
    entries: &mut Vec<Entry>,
) -> Result<(), Response> {
    for season in &series.seasons {
        if wanted.seasons {
            entries.push(Entry::Season(series.clone(), season.clone()));
        }
        if !wanted.episodes {
            continue;
        }
        match reading.season(
            &series.library.slug,
            &series.title_slug,
            &season.season_slug,
        ) {
            Ok(Some(detail)) => add_episodes(series, detail, entries),
            Ok(None) => {}
            Err(error) => {
                warn!(%error, season_id = %season.season_id, "failed to list season for jellyfin-compatible items");
                return Err(StatusCode::FORBIDDEN.into_response());
            }
        }
    }
    Ok(())
}

fn add_episodes(
    series: &Arc<PlayerTitleDetail>,
    mut season: PlayerSeasonDetail,
    entries: &mut Vec<Entry>,
) {
    let episodes = std::mem::take(&mut season.episodes);
    let season = Arc::new(season);
    entries.extend(
        episodes
            .into_iter()
            .map(|episode| Entry::Episode(series.clone(), season.clone(), Box::new(episode))),
    );
}

impl Entry {
    fn name(&self) -> &str {
        match self {
            Self::Title(card, _) => &card.title,
            Self::Season(_, season) => &season.title,
            Self::Episode(_, _, episode) => &episode.title,
        }
    }

    fn sort_name(&self) -> String {
        match self {
            Self::Title(card, _) => card.sort_title.as_deref().unwrap_or(&card.title),
            Self::Season(..) | Self::Episode(..) => self.name(),
        }
        .to_lowercase()
    }

    fn series_name(&self) -> String {
        match self {
            Self::Title(..) => self.sort_name(),
            Self::Season(series, _) | Self::Episode(series, ..) => series
                .sort_title
                .as_deref()
                .unwrap_or(&series.title)
                .to_lowercase(),
        }
    }

    fn year(&self) -> Option<u16> {
        match self {
            Self::Title(card, _) => card.subtitle.as_deref()?.parse().ok(),
            Self::Season(series, _) | Self::Episode(series, ..) => {
                series.subtitle.as_deref()?.parse().ok()
            }
        }
    }

    /// Ids are UUIDv7, so their text order is the order in which items were added.
    fn id(&self) -> String {
        match self {
            Self::Title(card, _) => title_id(&card.title_ref),
            Self::Season(_, season) => jellyfin_guid_string(season.season_id),
            Self::Episode(_, _, episode) => jellyfin_guid_string(episode.episode_id),
        }
    }

    fn runtime_ms(&self) -> Option<u64> {
        match self {
            Self::Title(card, _) => card.runtime_ms,
            Self::Season(..) => None,
            Self::Episode(_, _, episode) => episode.runtime_ms,
        }
    }

    fn user_data(&self) -> Option<&PlayerUserItemData> {
        match self {
            Self::Title(card, _) => card.user_data.as_ref(),
            Self::Season(..) => None,
            Self::Episode(_, _, episode) => episode.user_data.as_ref(),
        }
    }

    fn resumable(&self) -> bool {
        match self {
            Self::Title(card, _) => card.bookmark.is_some(),
            Self::Season(..) => false,
            Self::Episode(_, _, episode) => episode.bookmark.is_some(),
        }
    }

    fn number(&self) -> (u32, u32) {
        match self {
            Self::Title(..) => (0, 0),
            Self::Season(_, season) => (season.season_number, 0),
            Self::Episode(_, season, episode) => (season.season_number, episode.episode_number),
        }
    }
}

fn matches(entry: &Entry, query: &ItemsQuery) -> bool {
    let name_starts = query
        .name_starts_with
        .as_ref()
        .is_none_or(|prefix| entry.sort_name().starts_with(prefix));
    let name_before = query
        .name_less_than
        .as_ref()
        .is_none_or(|limit| entry.sort_name() < *limit);
    let year = query.years.as_ref().is_none_or(|years| {
        entry.year().is_some_and(|year| {
            years
                .split(',')
                .any(|wanted| wanted.trim().parse() == Ok(year))
        })
    });
    let resumable = query
        .is_resumable
        .is_none_or(|wanted| wanted == entry.resumable());
    name_starts
        && name_before
        && year
        && resumable
        && user_data_filters_match(entry.user_data(), query)
}

fn sort(entries: &mut [Entry], query: &ItemsQuery) {
    if query.sort_by.is_empty() {
        return;
    }
    let shuffle = RandomState::new();
    let played_at = |entry: &Entry| entry.user_data().and_then(|data| data.last_played_at_ms);
    entries.sort_by(|left, right| {
        query
            .sort_by
            .iter()
            .enumerate()
            .map(|(index, key)| {
                let ordering = match key {
                    SortKey::Name => left.sort_name().cmp(&right.sort_name()),
                    SortKey::SeriesName => left.series_name().cmp(&right.series_name()),
                    SortKey::Year => left.year().cmp(&right.year()),
                    SortKey::DateCreated => left.id().cmp(&right.id()),
                    SortKey::DatePlayed => played_at(left).cmp(&played_at(right)),
                    SortKey::PlayCount => left
                        .user_data()
                        .map_or(0, |data| data.play_count)
                        .cmp(&right.user_data().map_or(0, |data| data.play_count)),
                    SortKey::Runtime => left.runtime_ms().cmp(&right.runtime_ms()),
                    SortKey::Favorite => right
                        .user_data()
                        .is_some_and(|data| data.is_favorite)
                        .cmp(&left.user_data().is_some_and(|data| data.is_favorite)),
                    SortKey::Played => left
                        .user_data()
                        .is_some_and(|data| data.played)
                        .cmp(&right.user_data().is_some_and(|data| data.played)),
                    SortKey::Episode => left.number().cmp(&right.number()),
                    SortKey::Random => shuffle
                        .hash_one(left.id())
                        .cmp(&shuffle.hash_one(right.id())),
                };
                query.direction(index, ordering)
            })
            .find(|ordering| ordering.is_ne())
            .unwrap_or(Ordering::Equal)
    });
}

/// The distinct ids asked for, or `None` when one is not an id at all.
pub(super) fn requested_ids(ids: &str) -> Option<Vec<String>> {
    let mut seen = HashSet::new();
    let mut unique = Vec::new();
    for id in ids.split(',').map(str::trim).filter(|id| !id.is_empty()) {
        let id = uuid::Uuid::parse_str(id).ok()?.to_string();
        if seen.insert(id.clone()) {
            unique.push(id);
        }
    }
    Some(unique)
}
