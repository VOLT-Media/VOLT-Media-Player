use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use volt_model::identity::ids::{EpisodeId, LibraryId, MovieId, SeriesId, UserId};
use volt_model::library::{LibraryRootSummary, MediaSourceSummary, SeriesDetail};
use volt_model::playback::model::{PlaybackBookmark, PlaybackItemKind};
use volt_model::player::{
    ContinueWatchingEntry, PlayerAdjacentPlayable, PlayerChapter, PlayerEpisodeEntry, PlayerHome,
    PlayerLibrary, PlayerLibraryIndexEntry, PlayerLibraryKind, PlayerLibraryPage, PlayerMediaAudio,
    PlayerMediaInfo, PlayerMediaSubtitle, PlayerNextUpEntry, PlayerPlayable,
    PlayerRecentRail, PlayerSavedTitle, PlayerSearchLibraryResults, PlayerSearchResults, PlayerSeasonDetail,
    PlayerSeasonSummary, PlayerTitleCard, PlayerTitleDetail, PlayerTitleKind, PlayerUserItemData,
    PlayerUserItemKind,
};

use crate::metadata::model::TitleKind;
use crate::library::model::LibraryBrowsePage;
use crate::library::record::{MovieRecord, SeriesRecord};
use crate::library::repository::LibraryRepository;
use crate::library::service::DefaultLibraryService;
use crate::personalization::model::{
    PersonalizedItemKind, PersonalizedItemRef, UserItemData as StoredUserItemData,
};
use crate::personalization::service::PersonalizationService;
use crate::playback::service::PlaybackService;

const HOME_CONTINUE_LIMIT: u32 = 12;
const HOME_RECENT_LIMIT: usize = 12;
const HOME_NEXT_UP_LIMIT: usize = 12;

fn movie_subtitle(
    provider: Option<&str>,
    studio: Option<&str>,
    year: Option<u16>,
) -> Option<String> {
    if provider == Some("local-youtube") {
        if let Some(channel) = studio.filter(|channel| !channel.is_empty()) {
            return Some(channel.to_owned());
        }
    }
    year.map(|year| year.to_string())
}

/// Authorization-aware wrapper for the library roots a player-facing request may browse.
///
/// PlayerService does not perform its own actor authorization. Callers must construct this from
/// roots they have already filtered for the current actor.
#[derive(Debug, Clone, Copy)]
pub(crate) struct VisiblePlayerRoots<'a> {
    roots: &'a [LibraryRootSummary],
}

impl<'a> VisiblePlayerRoots<'a> {
    pub(crate) fn new(roots: &'a [LibraryRootSummary]) -> Self {
        Self { roots }
    }

    fn as_slice(self) -> &'a [LibraryRootSummary] {
        self.roots
    }
}

fn player_library_kind_from_collection_type(value: &str) -> Option<PlayerLibraryKind> {
    match value {
        "movies" => Some(PlayerLibraryKind::Movies),
        "tvshows" => Some(PlayerLibraryKind::Series),
        "youtube" | "other" | "mixed" | "homevideos" | "music" | "boxsets" | "books" => {
            Some(PlayerLibraryKind::Mixed)
        }
        _ => None,
    }
}

#[derive(Debug, Clone)]
pub struct PlayerService<R> {
    library: DefaultLibraryService<R>,
    playback: PlaybackService<R>,
    personalization: PersonalizationService,
    // Created only for one authorized read. Never shared between requests/users.
    read_context: Option<Arc<PlayerReadContext>>,
}

#[derive(Debug, Default)]
struct PlayerReadContext {
    user_data: HashMap<String, StoredUserItemData>,
    bookmarks: HashMap<String, PlaybackBookmark>,
    series: Mutex<HashMap<SeriesId, Option<SeriesDetail>>>,
    slugs: Mutex<HashMap<String, Arc<HashMap<String, String>>>>,
    libraries: Mutex<Option<Vec<PlayerLibrary>>>,
    targets: Mutex<HashMap<LibraryId, Arc<HashMap<String, TitleTarget>>>>,
}

/// Several reads for one person that share what they load, for lists that open many
/// titles. Use it for one request only: it does not notice later changes.
#[derive(Debug)]
pub struct PlayerReading<R> {
    service: PlayerService<R>,
    roots: Vec<LibraryRootSummary>,
    user_id: UserId,
}

impl<R> PlayerReading<R>
where
    R: LibraryRepository + Clone + 'static,
{
    pub fn library(
        &self,
        library_slug: &str,
        page: LibraryBrowsePage,
    ) -> Result<Option<PlayerLibraryPage>> {
        self.service.library_page(
            VisiblePlayerRoots::new(&self.roots),
            library_slug,
            page,
            Some(self.user_id),
        )
    }

    pub fn title(&self, library_slug: &str, title_slug: &str) -> Result<Option<PlayerTitleDetail>> {
        self.service.title_detail(
            VisiblePlayerRoots::new(&self.roots),
            library_slug,
            title_slug,
            self.user_id,
        )
    }

    pub fn season(
        &self,
        library_slug: &str,
        title_slug: &str,
        season_slug: &str,
    ) -> Result<Option<PlayerSeasonDetail>> {
        self.service.season_detail(
            VisiblePlayerRoots::new(&self.roots),
            library_slug,
            title_slug,
            season_slug,
            self.user_id,
        )
    }
}

/// Where an item id leads: its library, its title, and the season or episode in it.
#[derive(Debug, Clone)]
pub struct PlayerItemPlace {
    pub library: PlayerLibrary,
    pub card: PlayerTitleCard,
    pub season_id: Option<volt_model::identity::ids::SeasonId>,
    pub episode_id: Option<EpisodeId>,
}

impl<R> PlayerService<R>
where
    R: LibraryRepository + Clone + 'static,
{
    pub fn new(
        library: DefaultLibraryService<R>,
        playback: PlaybackService<R>,
        personalization: PersonalizationService,
    ) -> Self {
        Self {
            library,
            playback,
            personalization,
            read_context: None,
        }
    }

    pub(crate) fn with_content_filter(
        &self,
        filter: crate::library::content_filter::ContentFilter,
    ) -> Self {
        let mut reader = self.clone();
        reader.library = reader.library.with_content_filter(filter);
        reader
    }
    fn for_read(&self, user_id: Option<UserId>) -> Result<Self> {
        let mut context = PlayerReadContext::default();
        if let Some(user_id) = user_id {
            context.user_data = self
                .personalization
                .user_items(user_id)?
                .into_iter()
                .map(|item| (item.item_ref.clone(), item))
                .collect();
            context.bookmarks = self
                .playback
                .recent_bookmarks(user_id, u32::MAX)?
                .into_iter()
                .map(|item| (item.item_id.clone(), item))
                .collect();
        }
        let mut reader = self.clone();
        reader.read_context = Some(Arc::new(context));
        Ok(reader)
    }

    pub(crate) fn reading(
        &self,
        roots: Vec<LibraryRootSummary>,
        user_id: UserId,
    ) -> Result<PlayerReading<R>> {
        Ok(PlayerReading {
            service: self.for_read(Some(user_id))?,
            roots,
            user_id,
        })
    }

    fn stored_user_data(
        &self,
        user_id: UserId,
        item: &PersonalizedItemRef,
    ) -> Result<StoredUserItemData> {
        if let Some(context) = &self.read_context {
            return Ok(context
                .user_data
                .get(&item.item_ref())
                .cloned()
                .unwrap_or_else(|| crate::personalization::store::default_user_item_data(item)));
        }
        self.personalization.user_item_data(user_id, item)
    }

    fn bookmark(&self, user_id: UserId, item_id: &str) -> Result<Option<PlaybackBookmark>> {
        if let Some(context) = &self.read_context {
            return Ok(context.bookmarks.get(item_id).cloned());
        }
        self.playback.bookmark_for_media_id(user_id, item_id)
    }

    fn series_detail_cached(&self, id: SeriesId) -> Result<Option<SeriesDetail>> {
        if let Some(context) = &self.read_context {
            if let Some(detail) = context.series.lock().unwrap().get(&id) {
                return Ok(detail.clone());
            }
        }
        let detail = self.library.series_browse_detail(id)?;
        if let Some(context) = &self.read_context {
            context.series.lock().unwrap().insert(id, detail.clone());
        }
        Ok(detail)
    }

    fn slugs_for_library(&self, library: &PlayerLibrary) -> Result<Arc<HashMap<String, String>>> {
        let key = library.id.to_string();
        if let Some(context) = &self.read_context {
            if let Some(slugs) = context.slugs.lock().unwrap().get(&key) {
                return Ok(slugs.clone());
            }
        }
        let slugs = Arc::new(title_slug_map(
            &self.library.repository().list_movies(&[library.id])?,
            &self.library.repository().list_series(&[library.id])?,
        ));
        if let Some(context) = &self.read_context {
            context.slugs.lock().unwrap().insert(key, slugs.clone());
        }
        Ok(slugs)
    }

    /// Looks up the two names that make a link to a title: its library's and its own.
    pub(crate) fn title_links(
        &self,
        visible_roots: VisiblePlayerRoots<'_>,
    ) -> Result<impl Fn(TitleKind, &str) -> Result<Option<(String, String)>>> {
        let reader = self.for_read(None)?;
        let libraries = reader.libraries(visible_roots)?;
        Ok(move |kind: TitleKind, id: &str| {
            let (player_kind, library_id) = match kind {
                TitleKind::Movie => (
                    PlayerTitleKind::Movie,
                    reader
                        .library
                        .repository()
                        .get_movie(id.parse()?)?
                        .map(|movie| movie.library_root_id),
                ),
                TitleKind::Series => (
                    PlayerTitleKind::Series,
                    reader
                        .library
                        .repository()
                        .get_series(id.parse()?)?
                        .map(|series| series.library_root_id),
                ),
            };
            let Some(library) = libraries.iter().find(|item| Some(item.id) == library_id) else {
                return Ok(None);
            };
            Ok(reader
                .slugs_for_library(library)?
                .get(&route_key(player_kind, id))
                .map(|slug| (library.slug.clone(), slug.clone())))
        })
    }

    pub(crate) fn libraries(
        &self,
        visible_roots: VisiblePlayerRoots<'_>,
    ) -> Result<Vec<PlayerLibrary>> {
        if let Some(context) = &self.read_context
            && let Some(libraries) = context.libraries.lock().unwrap().as_ref()
        {
            return Ok(libraries.clone());
        }
        let mut libraries = Vec::new();
        let slug_map = unique_slug_map(
            visible_roots
                .as_slice()
                .iter()
                .map(|root| (root.id.to_string(), root.name.as_str())),
            "library",
        );

        for root in visible_roots.as_slice() {
            if root.collection_type.as_deref()
                == Some(crate::library::service::RETIRED_GAMES_COLLECTION_TYPE)
            {
                continue;
            }
            let movie_count = self.library.repository().count_movies(&[root.id])?;
            let series_count = self.library.repository().count_series(&[root.id])?;
            let kind = if let Some(kind) = root
                .collection_type
                .as_deref()
                .and_then(player_library_kind_from_collection_type)
            {
                kind
            } else if movie_count > 0 && series_count == 0 {
                PlayerLibraryKind::Movies
            } else if series_count > 0 && movie_count == 0 {
                PlayerLibraryKind::Series
            } else {
                PlayerLibraryKind::Mixed
            };

            libraries.push(PlayerLibrary {
                id: root.id,
                name: root.name.clone(),
                slug: normalize_library_slug(
                    slug_map
                        .get(&root.id.to_string())
                        .cloned()
                        .unwrap_or_else(|| slugify_segment(&root.name, "library")),
                ),
                kind,
                is_music: root.collection_type.as_deref() == Some("music"),
                collection_type: root.collection_type.clone(),
            });
        }

        libraries
            .sort_by(|left, right| left.name.cmp(&right.name).then(left.id.0.cmp(&right.id.0)));
        if let Some(context) = &self.read_context {
            *context.libraries.lock().unwrap() = Some(libraries.clone());
        }
        Ok(libraries)
    }

    pub(crate) fn home(
        &self,
        visible_roots: VisiblePlayerRoots<'_>,
        user_id: UserId,
    ) -> Result<PlayerHome> {
        if self.read_context.is_none() {
            return self.for_read(Some(user_id))?.home(visible_roots, user_id);
        }
        let libraries = self.libraries(visible_roots)?;
        let continue_watching = self
            .playback
            .recent_bookmarks(user_id, HOME_CONTINUE_LIMIT)?
            .into_iter()
            .filter_map(|bookmark| {
                self.continue_entry_for_bookmark(&libraries, bookmark, user_id)
                    .transpose()
            })
            .collect::<Result<Vec<_>>>()?;
        let next_up = self.next_up_entries_for_home(&libraries, &continue_watching, user_id)?;
        let continue_watching = merge_home_continue(continue_watching, &next_up);
        let recent_rails = libraries
            .iter()
            .filter_map(|library| {
                self.recent_title_cards_for_library(library, Some(user_id))
                    .transpose()
                    .map(|items| {
                        items.map(|items| PlayerRecentRail {
                            library: library.clone(),
                            items,
                        })
                    })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(PlayerHome {
            libraries,
            continue_watching,
            next_up,
            recent_rails,
        })
    }

    pub(crate) fn library_page(
        &self,
        visible_roots: VisiblePlayerRoots<'_>,
        library_slug: &str,
        page: LibraryBrowsePage,
        user_id: Option<UserId>,
    ) -> Result<Option<PlayerLibraryPage>> {
        if self.read_context.is_none() {
            return self.for_read(user_id)?.library_page(
                visible_roots,
                library_slug,
                page,
                user_id,
            );
        }
        let libraries = self.libraries(visible_roots)?;
        let Some(library) = libraries
            .iter()
            .find(|library| library.slug == library_slug)
            .cloned()
        else {
            return Ok(None);
        };

        let (items, total_count) = match library.kind {
            PlayerLibraryKind::Movies => {
                let connection = self.library.movies(&[library.id], page.clone())?;
                // Downloaded YouTube videos show their channel, as search cards do.
                let channels = if library.collection_type.as_deref() == Some("youtube") {
                    self.library
                        .visible_movies(&[library.id])?
                        .into_iter()
                        .filter_map(|movie| {
                            movie_subtitle(
                                movie.metadata_provider.as_deref(),
                                movie.studio.as_deref(),
                                None,
                            )
                            .map(|channel| (movie.id, channel))
                        })
                        .collect::<std::collections::HashMap<_, _>>()
                } else {
                    Default::default()
                };
                (
                    connection
                        .nodes
                        .into_iter()
                        .map(|movie| {
                            let subtitle = channels
                                .get(&movie.id)
                                .cloned()
                                .or_else(|| movie.release_year.map(|year| year.to_string()));
                            self.movie_card(
                                &library,
                                movie.id,
                                movie.title,
                                movie.sort_title,
                                None,
                                subtitle,
                                movie.runtime_ms,
                                movie.poster_url,
                                user_id,
                            )
                        })
                        .collect::<Result<Vec<_>>>()?,
                    connection.total_count,
                )
            }
            PlayerLibraryKind::Series => {
                let connection = self.library.series(&[library.id], page.clone())?;
                (
                    connection
                        .nodes
                        .into_iter()
                        .map(|series| {
                            self.series_card(
                                &library,
                                series.id,
                                series.title,
                                series.sort_title,
                                None,
                                series.year,
                                series.poster_url,
                                user_id,
                            )
                        })
                        .collect::<Result<Vec<_>>>()?,
                    connection.total_count,
                )
            }
            PlayerLibraryKind::Mixed => {
                let all_items = self.all_title_cards_for_library(&library, user_id)?;
                let total_count = all_items.len() as u64;
                let start = page.offset as usize;
                let end = start
                    .saturating_add(page.limit as usize)
                    .min(all_items.len());
                (
                    if start >= all_items.len() {
                        Vec::new()
                    } else {
                        all_items[start..end].to_vec()
                    },
                    total_count,
                )
            }
        };

        Ok(Some(PlayerLibraryPage {
            library,
            items,
            total_count,
        }))
    }

    pub(crate) fn search(
        &self,
        visible_roots: VisiblePlayerRoots<'_>,
        query: &str,
        page: LibraryBrowsePage,
        user_id: Option<UserId>,
    ) -> Result<PlayerSearchResults> {
        self.search_filtered(visible_roots, query, page, user_id, false)
    }

    pub(crate) fn search_filtered(
        &self,
        visible_roots: VisiblePlayerRoots<'_>,
        query: &str,
        page: LibraryBrowsePage,
        user_id: Option<UserId>,
        favorites_only: bool,
    ) -> Result<PlayerSearchResults> {
        if self.read_context.is_none() {
            return self.for_read(user_id)?.search_filtered(
                visible_roots,
                query,
                page,
                user_id,
                favorites_only,
            );
        }
        let normalized_query = normalize_search_query(query);
        if normalized_query.is_empty() && !favorites_only {
            return Ok(PlayerSearchResults {
                query: normalized_query,
                libraries: Vec::new(),
                total_count: 0,
            });
        }

        let terms = search_terms(&normalized_query);
        let mut libraries = Vec::new();
        let mut total_count = 0;
        for library in self.libraries(visible_roots)? {
            let mut matching_items = self
                .all_title_cards_for_library(&library, user_id)?
                .into_iter()
                .filter(|item| {
                    !favorites_only || item.user_data.as_ref().is_some_and(|data| data.is_favorite)
                })
                .filter(|item| title_card_matches(item, &library, &terms))
                .collect::<Vec<_>>();
            matching_items.sort_by(|left, right| {
                left.title
                    .cmp(&right.title)
                    .then(left.title_ref.cmp(&right.title_ref))
            });

            let library_total_count = matching_items.len() as u64;
            total_count += library_total_count;
            let items = page_items(matching_items, &page);
            if !items.is_empty() {
                libraries.push(PlayerSearchLibraryResults {
                    library,
                    items,
                    total_count: library_total_count,
                });
            }
        }

        Ok(PlayerSearchResults {
            query: normalized_query,
            libraries,
            total_count,
        })
    }

    pub(crate) fn title_detail(
        &self,
        visible_roots: VisiblePlayerRoots<'_>,
        library_slug: &str,
        title_slug: &str,
        user_id: UserId,
    ) -> Result<Option<PlayerTitleDetail>> {
        if self.read_context.is_none() {
            return self.for_read(Some(user_id))?.title_detail(
                visible_roots,
                library_slug,
                title_slug,
                user_id,
            );
        }
        let libraries = self.libraries(visible_roots)?;
        let Some(library) = libraries
            .iter()
            .find(|library| library.slug == library_slug)
            .cloned()
        else {
            return Ok(None);
        };
        let title_target = self.title_target_for_slug(&library, title_slug)?;
        let Some(title_target) = title_target else {
            return Ok(None);
        };

        match title_target {
            TitleTarget::Movie(movie) => {
                let detail = self.library.movie(movie.id)?;
                let Some(detail) = detail else {
                    return Ok(None);
                };
                let user_data = self.movie_user_data(Some(user_id), movie.id)?;
                let bookmark = self.bookmark(user_id, &movie.id.to_string())?;
                let runtime_ms = detail.runtime_ms.or_else(|| {
                    runtime_for_source(detail.media_sources.first(), bookmark.as_ref())
                });
                let subtitle = movie_subtitle(
                    detail.metadata_provider.as_deref(),
                    detail.studio.as_deref(),
                    detail.release_year,
                );
                let resume_user_data = user_data.clone();
                let resume_entry =
                    bookmark
                        .clone()
                        .filter(|bookmark| bookmark.resumable)
                        .map(|bookmark| ContinueWatchingEntry {
                            playable_ref: movie_playable_ref(movie.id),
                            item_kind: PlaybackItemKind::Movie,
                            item_id: movie.id.to_string(),
                            library_id: library.id,
                            library_slug: library.slug.clone(),
                            title_slug: title_slug.to_string(),
                            season_slug: None,
                            title: detail.title.clone(),
                            playable_title: detail.title.clone(),
                            subtitle: subtitle.clone(),
                            poster_url: detail.poster_url.clone(),
                            user_data: resume_user_data,
                            position_ms: bookmark.position_ms,
                            runtime_ms: bookmark.runtime_ms,
                            updated_at_ms: bookmark.updated_at_ms.0,
                            resumable: bookmark.resumable,
                        });
                Ok(Some(PlayerTitleDetail {
                    media_features: media_features(detail.media_sources.first()),
                    media_info: media_info(detail.media_sources.first()),
                    library,
                    title_ref: movie_title_ref(movie.id),
                    title_id: movie.id.to_string(),
                    kind: PlayerTitleKind::Movie,
                    title: detail.title,
                    sort_title: detail.sort_title,
                    title_slug: title_slug.to_string(),
                    summary: detail.summary,
                    subtitle,
                    poster_url: detail.poster_url,
                    user_data,
                    runtime_ms,
                    metadata_complete: detail.metadata_complete,
                    playable_ref: Some(movie_playable_ref(movie.id)),
                    bookmark,
                    resume_entry,
                    next_up_entry: None,
                    seasons: Vec::new(),
                }))
            }
            TitleTarget::Series(series) => {
                let detail = self.library.series_detail(series.id)?;
                let Some(detail) = detail else {
                    return Ok(None);
                };
                let slug_map = season_slug_map(&detail.seasons);
                let resume_entry =
                    self.latest_series_resume_entry(&library, &detail, user_id, &slug_map)?;
                let next_up_entry = self.series_next_up_entry(
                    &library,
                    &detail,
                    &slug_map,
                    resume_entry.as_ref(),
                    None,
                    Some(user_id),
                )?;
                let user_data = self.series_user_data(Some(user_id), series.id)?;
                let mut played_seasons = std::collections::HashSet::new();
                for season in &detail.seasons {
                    let mut played = !season.episodes.is_empty();
                    for episode in &season.episodes {
                        played &= self
                            .stored_user_data(user_id, &episode_item_ref(episode.id))?
                            .played;
                    }
                    if played {
                        played_seasons.insert(season.id.to_string());
                    }
                }
                let seasons = detail
                    .seasons
                    .iter()
                    .map(|season| PlayerSeasonSummary {
                        played: played_seasons.contains(&season.id.to_string()),
                        season_id: season.id,
                        season_slug: slug_map
                            .get(&season.id.to_string())
                            .cloned()
                            .unwrap_or_else(|| default_season_slug(season.season_number)),
                        season_number: season.season_number,
                        title: season.title.clone(),
                        episode_count: season.episodes.len() as u32,
                    })
                    .collect();
                let first_source = detail
                    .seasons
                    .iter()
                    .flat_map(|season| &season.episodes)
                    .flat_map(|episode| &episode.media_sources)
                    .next();
                Ok(Some(PlayerTitleDetail {
                    media_features: media_features(first_source),
                    media_info: media_info(first_source),
                    library,
                    title_ref: series_title_ref(series.id),
                    title_id: series.id.to_string(),
                    kind: PlayerTitleKind::Series,
                    title: detail.title,
                    sort_title: detail.sort_title,
                    title_slug: title_slug.to_string(),
                    summary: detail.summary,
                    subtitle: Some(format!("{} season(s)", detail.seasons.len())),
                    poster_url: detail.poster_url,
                    user_data,
                    runtime_ms: detail.runtime_ms,
                    metadata_complete: detail.metadata_complete,
                    playable_ref: None,
                    bookmark: None,
                    resume_entry,
                    next_up_entry,
                    seasons,
                }))
            }
        }
    }

    pub(crate) fn season_detail(
        &self,
        visible_roots: VisiblePlayerRoots<'_>,
        library_slug: &str,
        title_slug: &str,
        season_slug: &str,
        user_id: UserId,
    ) -> Result<Option<PlayerSeasonDetail>> {
        if self.read_context.is_none() {
            return self.for_read(Some(user_id))?.season_detail(
                visible_roots,
                library_slug,
                title_slug,
                season_slug,
                user_id,
            );
        }
        let libraries = self.libraries(visible_roots)?;
        let Some(library) = libraries
            .iter()
            .find(|library| library.slug == library_slug)
            .cloned()
        else {
            return Ok(None);
        };
        let Some(TitleTarget::Series(series)) = self.title_target_for_slug(&library, title_slug)?
        else {
            return Ok(None);
        };
        let detail = self.series_detail_cached(series.id)?;
        let Some(detail) = detail else {
            return Ok(None);
        };
        let slug_map = season_slug_map(&detail.seasons);
        let Some(season) = detail
            .seasons
            .iter()
            .find(|season| {
                slug_map
                    .get(&season.id.to_string())
                    .is_some_and(|slug| slug == season_slug)
            })
            .cloned()
        else {
            return Ok(None);
        };
        let episodes = season
            .episodes
            .iter()
            .map(|episode| {
                let bookmark = self.bookmark(user_id, &episode.id.to_string())?;
                Ok(PlayerEpisodeEntry {
                    episode_id: episode.id,
                    playable_ref: episode_playable_ref(episode.id),
                    title: episode.title.clone(),
                    episode_number: episode.episode_number,
                    summary: episode.summary.clone(),
                    runtime_ms: episode.runtime_ms,
                    bookmark,
                    user_data: self.episode_user_data(Some(user_id), episode.id)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let resume_entry = self.latest_season_resume_entry(
            &library,
            &detail.title,
            title_slug,
            &detail.poster_url,
            &season,
            season_slug,
            user_id,
        )?;
        let next_up_entry = self.series_next_up_entry(
            &library,
            &detail,
            &slug_map,
            resume_entry.as_ref(),
            Some(season.id),
            Some(user_id),
        )?;
        Ok(Some(PlayerSeasonDetail {
            library,
            title_ref: series_title_ref(series.id),
            title_id: series.id.to_string(),
            title: detail.title,
            title_slug: title_slug.to_string(),
            summary: detail.summary,
            poster_url: detail.poster_url,
            season_id: season.id,
            season_slug: season_slug.to_string(),
            season_number: season.season_number,
            season_title: season.title,
            resume_entry,
            next_up_entry,
            episodes,
        }))
    }

    pub(crate) fn playable_for_watch(
        &self,
        visible_roots: VisiblePlayerRoots<'_>,
        playable_ref: &str,
        user_id: UserId,
    ) -> Result<Option<PlayerPlayable>> {
        if self.read_context.is_none() {
            return self.for_read(Some(user_id))?.playable_for_watch(
                visible_roots,
                playable_ref,
                user_id,
            );
        }
        let libraries = self.libraries(visible_roots)?;
        match parse_playable_ref(playable_ref) {
            Some(PlayableTarget::Movie(movie_id)) => {
                let detail = self.library.movie(movie_id)?;
                let Some(detail) = detail else {
                    return Ok(None);
                };
                let Some(library) = libraries
                    .iter()
                    .find(|library| library.id == detail.library_root_id)
                    .cloned()
                else {
                    return Ok(None);
                };
                let title_slug = self
                    .title_slug_for_movie(&library, movie_id)?
                    .unwrap_or_else(|| slugify_segment(&detail.title, "title"));
                let primary_source = detail.media_sources.first();
                let bookmark = self.bookmark(user_id, &movie_id.to_string())?;
                let user_data = self.movie_user_data(Some(user_id), movie_id)?;
                Ok(Some(PlayerPlayable {
                    playable_ref: movie_playable_ref(movie_id),
                    item_kind: PlaybackItemKind::Movie,
                    item_id: movie_id.to_string(),
                    media_id: movie_id.to_string(),
                    library,
                    title_ref: movie_title_ref(movie_id),
                    title_id: movie_id.to_string(),
                    title: detail.title.clone(),
                    title_slug,
                    season_slug: None,
                    display_title: detail.title.clone(),
                    subtitle: movie_subtitle(
                        detail.metadata_provider.as_deref(),
                        detail.studio.as_deref(),
                        detail.release_year,
                    ),
                    summary: detail.summary,
                    poster_url: detail.poster_url,
                    user_data,
                    bookmark: bookmark.clone(),
                    runtime_ms: runtime_for_source(primary_source, bookmark.as_ref()),
                    chapters: chapters_for_source(primary_source),
                    next_up_entry: None,
                    previous_playable: None,
                    next_playable: None,
                    previous_playable_ref: None,
                    next_playable_ref: None,
                }))
            }
            Some(PlayableTarget::Episode(episode_id)) => {
                let Some(episode) = self.library.repository().get_episode(episode_id)? else {
                    return Ok(None);
                };
                let Some(series) = self.library.repository().get_series(episode.series_id)? else {
                    return Ok(None);
                };
                if !self.library.content_allowed(series.poster_url.as_deref()) {
                    return Ok(None);
                }
                let Some(library) = libraries
                    .iter()
                    .find(|library| library.id == series.library_root_id)
                    .cloned()
                else {
                    return Ok(None);
                };
                let title_slug = self
                    .title_slug_for_series(&library, series.id)?
                    .unwrap_or_else(|| slugify_segment(&series.title, "title"));
                let series_detail = self.library.series_detail(series.id)?;
                let Some(series_detail) = series_detail else {
                    return Ok(None);
                };
                let season_slug_map = season_slug_map(&series_detail.seasons);
                let season_slug = self
                    .season_slug_for_episode(episode.series_id, episode.season_id)?
                    .unwrap_or_else(|| default_season_slug(1));
                let bookmark = self.bookmark(user_id, &episode.id.to_string())?;
                let primary_source = series_detail
                    .seasons
                    .iter()
                    .flat_map(|season| season.episodes.iter())
                    .find(|candidate| candidate.id == episode.id)
                    .and_then(|candidate| candidate.media_sources.first());
                let (previous_playable, next_playable) =
                    neighboring_episode_playables(&series_detail, episode.id);
                let previous_playable_ref = previous_playable
                    .as_ref()
                    .map(|playable| playable.playable_ref.clone());
                let next_playable_ref = next_playable
                    .as_ref()
                    .map(|playable| playable.playable_ref.clone());
                let next_up_entry = if let Some((next_season, next_episode)) =
                    self.next_unplayed_episode_after(&series_detail, episode.id, Some(user_id))?
                {
                    Some(build_next_up_entry(
                        &library,
                        &series.title,
                        &title_slug,
                        series.poster_url.clone(),
                        season_slug_map
                            .get(&next_season.id.to_string())
                            .cloned()
                            .unwrap_or_else(|| default_season_slug(next_season.season_number)),
                        next_episode,
                        self.episode_user_data(Some(user_id), next_episode.id)?,
                    ))
                } else {
                    None
                };
                let user_data = self.episode_user_data(Some(user_id), episode.id)?;
                Ok(Some(PlayerPlayable {
                    playable_ref: episode_playable_ref(episode.id),
                    item_kind: PlaybackItemKind::Episode,
                    item_id: episode.id.to_string(),
                    media_id: episode.id.to_string(),
                    library,
                    title_ref: series_title_ref(series.id),
                    title_id: series.id.to_string(),
                    title: series.title.clone(),
                    title_slug,
                    season_slug: Some(season_slug),
                    display_title: episode.title.clone(),
                    subtitle: Some(format!("Episode {}", episode.episode_number)),
                    summary: episode.summary,
                    poster_url: series.poster_url,
                    user_data,
                    bookmark: bookmark.clone(),
                    runtime_ms: runtime_for_source(primary_source, bookmark.as_ref()),
                    chapters: chapters_for_source(primary_source),
                    next_up_entry,
                    previous_playable,
                    next_playable,
                    previous_playable_ref,
                    next_playable_ref,
                }))
            }
            None => Ok(None),
        }
    }

    /// The saved titles this viewer can open, in the order given. Titles that were
    /// removed, or that the viewer may not see, are left out.
    pub(crate) fn saved_titles(
        &self,
        visible_roots: VisiblePlayerRoots<'_>,
        item_ids: &[String],
        limit: usize,
    ) -> Result<Vec<PlayerSavedTitle>> {
        let reader = self.for_read(None)?;
        let libraries = reader.libraries(visible_roots)?;
        let mut titles = Vec::new();
        for item_id in item_ids {
            if titles.len() >= limit {
                break;
            }
            titles.extend(reader.saved_title(&libraries, item_id)?);
        }
        Ok(titles)
    }

    /// Finds the title an id names, or the one a season or episode id belongs to.
    /// None when nobody has that id or the reader may not see it.
    pub(crate) fn item_place(
        &self,
        visible_roots: VisiblePlayerRoots<'_>,
        item_id: &str,
        user_id: Option<UserId>,
    ) -> Result<Option<PlayerItemPlace>> {
        let reader = self.for_read(user_id)?;
        let libraries = reader.libraries(visible_roots)?;
        let repository = reader.library.repository();
        // The slug list holds the titles people can open: matched, with a file that is there.
        let place = |library_id: LibraryId, key: String, poster: Option<&str>| {
            let Some(library) = libraries.iter().find(|library| library.id == library_id) else {
                return Ok(None);
            };
            let listed = reader.slugs_for_library(library)?.contains_key(&key);
            Ok::<_, anyhow::Error>(
                (listed && reader.library.content_allowed(poster)).then(|| library.clone()),
            )
        };
        if let Some(movie) = repository.get_movie(item_id.parse()?)? {
            let key = route_key(PlayerTitleKind::Movie, &movie.id.to_string());
            let poster = movie.poster_url.as_deref();
            let Some(library) = place(movie.library_root_id, key, poster)? else {
                return Ok(None);
            };
            let subtitle = movie_subtitle(
                movie.metadata_provider.as_deref(),
                movie.studio.as_deref(),
                movie.release_year,
            );
            let mut card = reader.movie_card(
                &library,
                movie.id,
                movie.title,
                movie.sort_title,
                movie.summary,
                subtitle,
                movie.runtime_ms,
                movie.poster_url,
                user_id,
            )?;
            card.release_date = movie.release_date;
            return Ok(Some(PlayerItemPlace {
                library,
                card,
                season_id: None,
                episode_id: None,
            }));
        }
        let episode = repository.get_episode(item_id.parse()?)?;
        let season = match &episode {
            Some(_) => None,
            None => repository.get_season(item_id.parse()?)?,
        };
        let series_id = match (&episode, &season) {
            (Some(episode), _) => episode.series_id,
            (None, Some(season)) => season.series_id,
            (None, None) => item_id.parse()?,
        };
        let Some(series) = repository.get_series(series_id)? else {
            return Ok(None);
        };
        let key = route_key(PlayerTitleKind::Series, &series.id.to_string());
        let poster = series.poster_url.as_deref();
        let Some(library) = place(series.library_root_id, key, poster)? else {
            return Ok(None);
        };
        let card = reader.series_card(
            &library,
            series.id,
            series.title,
            series.sort_title,
            series.summary,
            series.year,
            series.poster_url,
            user_id,
        )?;
        Ok(Some(PlayerItemPlace {
            library,
            card,
            season_id: episode
                .as_ref()
                .map(|episode| episode.season_id)
                .or(season.map(|season| season.id)),
            episode_id: episode.map(|episode| episode.id),
        }))
    }

    fn saved_title(
        &self,
        libraries: &[PlayerLibrary],
        item_id: &str,
    ) -> Result<Option<PlayerSavedTitle>> {
        // Jellyfin clients save bare ids, which can name any of the three kinds.
        let (kind, id) = item_id
            .split_once(':')
            .map_or((None, item_id), |(kind, id)| (Some(kind), id));
        let repository = self.library.repository();
        let is = |expected: &str| kind.is_none_or(|kind| kind == expected);
        if is("movie")
            && let Ok(movie_id) = id.parse::<MovieId>()
            && let Some(movie) = repository.get_movie(movie_id)?
        {
            let Some(library) = libraries
                .iter()
                .find(|library| library.id == movie.library_root_id)
            else {
                return Ok(None);
            };
            if !self.library.content_allowed(movie.poster_url.as_deref()) {
                return Ok(None);
            }
            return Ok(Some(PlayerSavedTitle {
                item_id: item_id.to_string(),
                kind: PlayerUserItemKind::Movie,
                title_slug: self
                    .title_slug_for_movie(library, movie_id)?
                    .unwrap_or_else(|| slugify_segment(&movie.title, "title")),
                title: movie.title,
                episode_title: None,
                subtitle: movie_subtitle(
                    movie.metadata_provider.as_deref(),
                    movie.studio.as_deref(),
                    movie.release_year,
                ),
                poster_url: movie.poster_url,
                library_slug: library.slug.clone(),
                season_slug: None,
                playable_ref: Some(movie_playable_ref(movie_id)),
            }));
        }
        let episode = if is("episode")
            && let Ok(episode_id) = id.parse::<EpisodeId>()
        {
            repository.get_episode(episode_id)?
        } else {
            None
        };
        let series_id = match &episode {
            Some(episode) => episode.series_id,
            None if is("series") => match id.parse::<SeriesId>() {
                Ok(series_id) => series_id,
                Err(_) => return Ok(None),
            },
            None => return Ok(None),
        };
        let Some(series) = repository.get_series(series_id)? else {
            return Ok(None);
        };
        let Some(library) = libraries
            .iter()
            .find(|library| library.id == series.library_root_id)
        else {
            return Ok(None);
        };
        if !self.library.content_allowed(series.poster_url.as_deref()) {
            return Ok(None);
        }
        let title_slug = self
            .title_slug_for_series(library, series_id)?
            .unwrap_or_else(|| slugify_segment(&series.title, "title"));
        let mut saved = PlayerSavedTitle {
            item_id: item_id.to_string(),
            kind: PlayerUserItemKind::Series,
            title: series.title,
            episode_title: None,
            subtitle: series.year.map(|year| year.to_string()),
            poster_url: series.poster_url,
            library_slug: library.slug.clone(),
            title_slug,
            season_slug: None,
            playable_ref: None,
        };
        if let Some(episode) = episode {
            let season_number = self
                .series_detail_cached(series_id)?
                .and_then(|detail| {
                    detail
                        .seasons
                        .iter()
                        .find(|season| season.id == episode.season_id)
                        .map(|season| season.season_number)
                });
            saved.kind = PlayerUserItemKind::Episode;
            saved.subtitle = Some(match season_number {
                Some(season) => format!("S{season} E{}", episode.episode_number),
                None => format!("Episode {}", episode.episode_number),
            });
            saved.season_slug = self.season_slug_for_episode(series_id, episode.season_id)?;
            saved.episode_title = Some(episode.title);
            saved.playable_ref = Some(episode_playable_ref(episode.id));
        }
        Ok(Some(saved))
    }

    fn recent_title_cards_for_library(
        &self,
        library: &PlayerLibrary,
        user_id: Option<UserId>,
    ) -> Result<Option<Vec<PlayerTitleCard>>> {
        let limit = if self.library.is_age_restricted() {
            u32::MAX
        } else {
            HOME_RECENT_LIMIT as u32
        };
        let movies = self
            .library
            .repository()
            .list_recent_movies(&[library.id], limit)?;
        let series = self
            .library
            .repository()
            .list_recent_series(&[library.id], limit)?;
        let title_slug_map = self.slugs_for_library(library)?;
        let mut items = Vec::new();
        for movie in movies {
            if !self.library.content_allowed(movie.poster_url.as_deref()) {
                continue;
            }
            items.push(RecentTitleCandidate {
                updated_at_ms: movie.updated_at_ms,
                card: PlayerTitleCard {
                    title_ref: movie_title_ref(movie.id),
                    title_id: movie.id.to_string(),
                    kind: PlayerTitleKind::Movie,
                    title: movie.title.clone(),
                    sort_title: movie.sort_title.clone(),
                    title_slug: title_slug_map
                        .get(&route_key(PlayerTitleKind::Movie, &movie.id.to_string()))
                        .cloned()
                        .unwrap_or_else(|| slugify_segment(&movie.title, "title")),
                    playable_ref: Some(movie_playable_ref(movie.id)),
                    runtime_ms: movie.runtime_ms,
                    bookmark: self.movie_bookmark(user_id, movie.id)?,
                    resume_entry: None,
                    next_up_entry: None,
                    summary: movie.summary.clone(),
                    subtitle: movie_subtitle(
                        movie.metadata_provider.as_deref(),
                        movie.studio.as_deref(),
                        movie.release_year,
                    ),
                    poster_url: movie.poster_url.clone(),
                    release_date: movie.release_date.clone(),
                    user_data: self.movie_user_data(user_id, movie.id)?,
                },
            });
        }
        for series in series {
            if !self.library.content_allowed(series.poster_url.as_deref()) {
                continue;
            }
            let (resume_entry, next_up_entry) =
                self.series_card_play_entries(library, series.id, user_id)?;
            items.push(RecentTitleCandidate {
                updated_at_ms: series.updated_at_ms,
                card: PlayerTitleCard {
                    title_ref: series_title_ref(series.id),
                    title_id: series.id.to_string(),
                    kind: PlayerTitleKind::Series,
                    title: series.title.clone(),
                    sort_title: series.sort_title.clone(),
                    title_slug: title_slug_map
                        .get(&route_key(PlayerTitleKind::Series, &series.id.to_string()))
                        .cloned()
                        .unwrap_or_else(|| slugify_segment(&series.title, "title")),
                    playable_ref: None,
                    runtime_ms: None,
                    bookmark: None,
                    resume_entry,
                    next_up_entry,
                    summary: series.summary.clone(),
                    subtitle: series.year.map(|year| year.to_string()),
                    poster_url: series.poster_url.clone(),
                    release_date: None,
                    user_data: self.series_user_data(user_id, series.id)?,
                },
            });
        }
        items.sort_by(|left, right| {
            right
                .updated_at_ms
                .cmp(&left.updated_at_ms)
                .then(left.card.title.cmp(&right.card.title))
                .then(left.card.title_ref.cmp(&right.card.title_ref))
        });
        let items = items.into_iter().map(|item| item.card).collect::<Vec<_>>();
        if items.is_empty() {
            return Ok(None);
        }
        let recent = items
            .into_iter()
            .take(HOME_RECENT_LIMIT)
            .collect::<Vec<_>>();
        Ok(Some(recent))
    }

    fn all_title_cards_for_library(
        &self,
        library: &PlayerLibrary,
        user_id: Option<UserId>,
    ) -> Result<Vec<PlayerTitleCard>> {
        let mut items = Vec::new();
        for movie in self.library.visible_movies(&[library.id])? {
            items.push(self.movie_record_card(library, movie, user_id)?);
        }
        for series in self.library.visible_series(&[library.id])? {
            items.push(self.series_record_card(library, series, user_id)?);
        }
        items.sort_by(|left, right| {
            left.title
                .cmp(&right.title)
                .then(left.title_ref.cmp(&right.title_ref))
        });
        Ok(items)
    }

    fn movie_record_card(
        &self,
        library: &PlayerLibrary,
        movie: MovieRecord,
        user_id: Option<UserId>,
    ) -> Result<PlayerTitleCard> {
        let subtitle = movie_subtitle(
            movie.metadata_provider.as_deref(),
            movie.studio.as_deref(),
            movie.release_year,
        );
        let mut card = self.movie_card(
            library,
            movie.id,
            movie.title,
            movie.sort_title,
            movie.summary,
            subtitle,
            movie.runtime_ms,
            movie.poster_url,
            user_id,
        )?;
        card.release_date = movie.release_date;
        Ok(card)
    }

    fn series_record_card(
        &self,
        library: &PlayerLibrary,
        series: SeriesRecord,
        user_id: Option<UserId>,
    ) -> Result<PlayerTitleCard> {
        self.series_card(
            library,
            series.id,
            series.title,
            series.sort_title,
            series.summary,
            series.year,
            series.poster_url,
            user_id,
        )
    }

    /// Every title of a library with what sorting and filtering need, in library order.
    /// `presentation` reads the ratings and genres kept beside a poster.
    pub(crate) fn library_index(
        &self,
        visible_roots: VisiblePlayerRoots<'_>,
        library_slug: &str,
        user_id: Option<UserId>,
        presentation: impl Fn(Option<&str>) -> serde_json::Value,
    ) -> Result<Option<Vec<PlayerLibraryIndexEntry>>> {
        let reader = self.for_read(user_id)?;
        let Some(library) = reader
            .libraries(visible_roots)?
            .into_iter()
            .find(|library| library.slug == library_slug)
        else {
            return Ok(None);
        };
        let widths = reader.library.repository().best_video_widths(library.id)?;
        let resolution = |id: &str| {
            widths
                .get(id)
                .map(|width| resolution_label(*width).to_string())
        };
        let facts = |poster: Option<&str>| {
            let details = presentation(poster);
            let genres = details["genres"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|genre| genre.as_str().map(str::to_string))
                .collect::<Vec<_>>();
            (details["combinedRating"].as_f64(), genres)
        };
        let mut entries = Vec::new();
        for movie in reader.library.visible_movies(&[library.id])? {
            let (rating, genres) = facts(movie.poster_url.as_deref());
            entries.push(PlayerLibraryIndexEntry {
                title_ref: movie_title_ref(movie.id),
                resolution: resolution(&movie.id.to_string()),
                played: reader
                    .movie_user_data(user_id, movie.id)?
                    .is_some_and(|data| data.played),
                subtitle: movie_subtitle(
                    movie.metadata_provider.as_deref(),
                    movie.studio.as_deref(),
                    movie.release_year,
                ),
                title: movie.title,
                sort_title: movie.sort_title,
                poster_url: movie.poster_url,
                year: movie.release_year,
                release_date: movie.release_date,
                added_at_ms: movie.created_at_ms,
                rating,
                runtime_ms: movie.runtime_ms,
                genres,
            });
        }
        for series in reader.library.visible_series(&[library.id])? {
            let (rating, genres) = facts(series.poster_url.as_deref());
            entries.push(PlayerLibraryIndexEntry {
                title_ref: series_title_ref(series.id),
                resolution: resolution(&series.id.to_string()),
                played: reader
                    .series_user_data(user_id, series.id)?
                    .is_some_and(|data| data.played),
                subtitle: series.year.map(|year| year.to_string()),
                title: series.title,
                sort_title: series.sort_title,
                poster_url: series.poster_url,
                year: series.year,
                release_date: None,
                added_at_ms: series.created_at_ms,
                rating,
                runtime_ms: series.runtime_ms,
                genres,
            });
        }
        entries.sort_by(|left, right| {
            left.title
                .cmp(&right.title)
                .then(left.title_ref.cmp(&right.title_ref))
        });
        Ok(Some(entries))
    }

    /// Cards for chosen titles, in the order asked for. Titles the viewer cannot see, or
    /// that are in another library, are left out.
    pub(crate) fn library_titles(
        &self,
        visible_roots: VisiblePlayerRoots<'_>,
        library_slug: &str,
        title_refs: &[String],
        user_id: Option<UserId>,
    ) -> Result<Vec<PlayerTitleCard>> {
        let reader = self.for_read(user_id)?;
        let Some(library) = reader
            .libraries(visible_roots)?
            .into_iter()
            .find(|library| library.slug == library_slug)
        else {
            return Ok(Vec::new());
        };
        let positions = title_refs
            .iter()
            .enumerate()
            .map(|(position, title_ref)| (title_ref.as_str(), position))
            .collect::<HashMap<_, _>>();
        let mut cards = Vec::new();
        for movie in reader.library.visible_movies(&[library.id])? {
            if let Some(position) = positions.get(movie_title_ref(movie.id).as_str()) {
                cards.push((*position, reader.movie_record_card(&library, movie, user_id)?));
            }
        }
        for series in reader.library.visible_series(&[library.id])? {
            if let Some(position) = positions.get(series_title_ref(series.id).as_str()) {
                cards.push((*position, reader.series_record_card(&library, series, user_id)?));
            }
        }
        cards.sort_by_key(|(position, _)| *position);
        Ok(cards.into_iter().map(|(_, card)| card).collect())
    }

    /// The ids of every film and show the viewer can open.
    pub(crate) fn visible_title_ids(
        &self,
        visible_roots: VisiblePlayerRoots<'_>,
    ) -> Result<HashSet<String>> {
        let libraries = self
            .libraries(visible_roots)?
            .into_iter()
            .map(|library| library.id)
            .collect::<Vec<_>>();
        let movies = self.library.visible_movies(&libraries)?;
        let series = self.library.visible_series(&libraries)?;
        Ok(movies
            .into_iter()
            .map(|movie| movie.id.to_string())
            .chain(series.into_iter().map(|series| series.id.to_string()))
            .collect())
    }

    fn title_target_for_slug(
        &self,
        library: &PlayerLibrary,
        title_slug: &str,
    ) -> Result<Option<TitleTarget>> {
        if let Some(context) = &self.read_context
            && let Some(targets) = context.targets.lock().unwrap().get(&library.id)
        {
            return Ok(targets.get(title_slug).cloned());
        }
        let movies = self.library.visible_movies(&[library.id])?;
        let series = self.library.visible_series(&[library.id])?;
        let slugs = self.slugs_for_library(library)?;
        let mut targets = HashMap::with_capacity(movies.len() + series.len());
        for movie in movies {
            if let Some(slug) = slugs.get(&route_key(PlayerTitleKind::Movie, &movie.id.to_string()))
            {
                targets
                    .entry(slug.clone())
                    .or_insert(TitleTarget::Movie(movie));
            }
        }
        for series in series {
            if let Some(slug) =
                slugs.get(&route_key(PlayerTitleKind::Series, &series.id.to_string()))
            {
                targets
                    .entry(slug.clone())
                    .or_insert(TitleTarget::Series(series));
            }
        }
        let target = targets.get(title_slug).cloned();
        if let Some(context) = &self.read_context {
            context
                .targets
                .lock()
                .unwrap()
                .insert(library.id, Arc::new(targets));
        }
        Ok(target)
    }

    fn title_slug_for_movie(
        &self,
        library: &PlayerLibrary,
        movie_id: MovieId,
    ) -> Result<Option<String>> {
        let slug_map = self.slugs_for_library(library)?;
        Ok(slug_map
            .get(&route_key(PlayerTitleKind::Movie, &movie_id.to_string()))
            .cloned())
    }

    fn title_slug_for_series(
        &self,
        library: &PlayerLibrary,
        series_id: SeriesId,
    ) -> Result<Option<String>> {
        let slug_map = self.slugs_for_library(library)?;
        Ok(slug_map
            .get(&route_key(PlayerTitleKind::Series, &series_id.to_string()))
            .cloned())
    }

    fn season_slug_for_episode(
        &self,
        series_id: SeriesId,
        season_id: volt_model::identity::ids::SeasonId,
    ) -> Result<Option<String>> {
        let detail = self.series_detail_cached(series_id)?;
        let Some(detail) = detail else {
            return Ok(None);
        };
        let slug_map = season_slug_map(&detail.seasons);
        Ok(slug_map.get(&season_id.to_string()).cloned())
    }

    fn continue_entry_for_bookmark(
        &self,
        libraries: &[PlayerLibrary],
        bookmark: PlaybackBookmark,
        user_id: UserId,
    ) -> Result<Option<ContinueWatchingEntry>> {
        match bookmark.item_kind {
            PlaybackItemKind::Movie => {
                let movie_id = bookmark.item_id.parse::<MovieId>()?;
                let Some(movie) = self.library.movie(movie_id)? else {
                    return Ok(None);
                };
                let Some(library) = libraries
                    .iter()
                    .find(|library| library.id == movie.library_root_id)
                    .cloned()
                else {
                    return Ok(None);
                };
                let title_slug = self
                    .title_slug_for_movie(&library, movie_id)?
                    .unwrap_or_else(|| slugify_segment(&movie.title, "title"));
                let user_data = self.movie_user_data(Some(user_id), movie_id)?;
                if user_data.as_ref().is_some_and(|data| data.played) {
                    return Ok(None);
                }
                Ok(Some(ContinueWatchingEntry {
                    playable_ref: movie_playable_ref(movie_id),
                    item_kind: PlaybackItemKind::Movie,
                    item_id: movie_id.to_string(),
                    library_id: library.id,
                    library_slug: library.slug,
                    title_slug,
                    season_slug: None,
                    title: movie.title.clone(),
                    playable_title: movie.title,
                    subtitle: movie_subtitle(
                        movie.metadata_provider.as_deref(),
                        movie.studio.as_deref(),
                        movie.release_year,
                    ),
                    poster_url: movie.poster_url,
                    user_data,
                    position_ms: bookmark.position_ms,
                    runtime_ms: bookmark.runtime_ms,
                    updated_at_ms: bookmark.updated_at_ms.0,
                    resumable: bookmark.resumable,
                }))
            }
            PlaybackItemKind::Episode => {
                let episode_id = bookmark.item_id.parse::<EpisodeId>()?;
                let Some(episode) = self.library.repository().get_episode(episode_id)? else {
                    return Ok(None);
                };
                let Some(series) = self.library.repository().get_series(episode.series_id)? else {
                    return Ok(None);
                };
                if !self.library.content_allowed(series.poster_url.as_deref()) {
                    return Ok(None);
                }
                let Some(library) = libraries
                    .iter()
                    .find(|library| library.id == series.library_root_id)
                    .cloned()
                else {
                    return Ok(None);
                };
                let title_slug = self
                    .title_slug_for_series(&library, series.id)?
                    .unwrap_or_else(|| slugify_segment(&series.title, "title"));
                let season_slug = self
                    .season_slug_for_episode(episode.series_id, episode.season_id)?
                    .unwrap_or_else(|| default_season_slug(1));
                let user_data = self.episode_user_data(Some(user_id), episode.id)?;
                if user_data.as_ref().is_some_and(|data| data.played) {
                    return Ok(None);
                }
                Ok(Some(ContinueWatchingEntry {
                    playable_ref: episode_playable_ref(episode.id),
                    item_kind: PlaybackItemKind::Episode,
                    item_id: episode.id.to_string(),
                    library_id: library.id,
                    library_slug: library.slug,
                    title_slug,
                    season_slug: Some(season_slug),
                    title: series.title,
                    playable_title: episode.title,
                    subtitle: Some(format!("Episode {}", episode.episode_number)),
                    poster_url: series.poster_url,
                    user_data,
                    position_ms: bookmark.position_ms,
                    runtime_ms: bookmark.runtime_ms,
                    updated_at_ms: bookmark.updated_at_ms.0,
                    resumable: bookmark.resumable,
                }))
            }
        }
    }

    fn latest_series_resume_entry(
        &self,
        library: &PlayerLibrary,
        detail: &volt_model::library::SeriesDetail,
        user_id: UserId,
        season_slug_map: &HashMap<String, String>,
    ) -> Result<Option<ContinueWatchingEntry>> {
        let mut newest: Option<ContinueWatchingEntry> = None;
        let title_slug = self
            .title_slug_for_series(library, detail.id)?
            .unwrap_or_else(|| slugify_segment(&detail.title, "title"));
        for season in &detail.seasons {
            let season_slug = season_slug_map
                .get(&season.id.to_string())
                .cloned()
                .unwrap_or_else(|| default_season_slug(season.season_number));
            for episode in &season.episodes {
                let Some(bookmark) = self.bookmark(user_id, &episode.id.to_string())? else {
                    continue;
                };
                let user_data = self.episode_user_data(Some(user_id), episode.id)?;
                if user_data.as_ref().is_some_and(|data| data.played) {
                    continue;
                }
                let candidate = ContinueWatchingEntry {
                    playable_ref: episode_playable_ref(episode.id),
                    item_kind: PlaybackItemKind::Episode,
                    item_id: episode.id.to_string(),
                    library_id: library.id,
                    library_slug: library.slug.clone(),
                    title_slug: title_slug.clone(),
                    season_slug: Some(season_slug.clone()),
                    title: detail.title.clone(),
                    playable_title: episode.title.clone(),
                    subtitle: Some(format!("Episode {}", episode.episode_number)),
                    poster_url: detail.poster_url.clone(),
                    user_data,
                    position_ms: bookmark.position_ms,
                    runtime_ms: bookmark.runtime_ms,
                    updated_at_ms: bookmark.updated_at_ms.0,
                    resumable: bookmark.resumable,
                };
                if newest
                    .as_ref()
                    .is_none_or(|current| candidate.updated_at_ms > current.updated_at_ms)
                {
                    newest = Some(candidate);
                }
            }
        }
        Ok(newest)
    }

    fn series_card_play_entries(
        &self,
        library: &PlayerLibrary,
        series_id: SeriesId,
        user_id: Option<UserId>,
    ) -> Result<(Option<ContinueWatchingEntry>, Option<PlayerNextUpEntry>)> {
        let Some(detail) = self.series_detail_cached(series_id)? else {
            return Ok((None, None));
        };
        let season_slug_map = season_slug_map(&detail.seasons);
        let resume_entry = if let Some(user_id) = user_id {
            self.latest_series_resume_entry(library, &detail, user_id, &season_slug_map)?
        } else {
            None
        };
        let next_up_entry = self.series_next_up_entry(
            library,
            &detail,
            &season_slug_map,
            resume_entry.as_ref(),
            None,
            user_id,
        )?;
        Ok((resume_entry, next_up_entry))
    }

    fn latest_season_resume_entry(
        &self,
        library: &PlayerLibrary,
        series_title: &str,
        title_slug: &str,
        poster_url: &Option<String>,
        season: &volt_model::library::SeasonDetail,
        season_slug: &str,
        user_id: UserId,
    ) -> Result<Option<ContinueWatchingEntry>> {
        let mut newest: Option<ContinueWatchingEntry> = None;
        for episode in &season.episodes {
            let Some(bookmark) = self.bookmark(user_id, &episode.id.to_string())? else {
                continue;
            };
            let user_data = self.episode_user_data(Some(user_id), episode.id)?;
            if user_data.as_ref().is_some_and(|data| data.played) {
                continue;
            }
            let candidate = ContinueWatchingEntry {
                playable_ref: episode_playable_ref(episode.id),
                item_kind: PlaybackItemKind::Episode,
                item_id: episode.id.to_string(),
                library_id: library.id,
                library_slug: library.slug.clone(),
                title_slug: title_slug.to_string(),
                season_slug: Some(season_slug.to_string()),
                title: series_title.to_string(),
                playable_title: episode.title.clone(),
                subtitle: Some(format!("Episode {}", episode.episode_number)),
                poster_url: poster_url.clone(),
                user_data,
                position_ms: bookmark.position_ms,
                runtime_ms: bookmark.runtime_ms,
                updated_at_ms: bookmark.updated_at_ms.0,
                resumable: bookmark.resumable,
            };
            if newest
                .as_ref()
                .is_none_or(|current| candidate.updated_at_ms > current.updated_at_ms)
            {
                newest = Some(candidate);
            }
        }
        Ok(newest)
    }

    fn next_up_entries_for_home(
        &self,
        libraries: &[PlayerLibrary],
        continue_watching: &[ContinueWatchingEntry],
        user_id: UserId,
    ) -> Result<Vec<PlayerNextUpEntry>> {
        let mut next_up = Vec::new();
        let mut seen_series = std::collections::HashSet::new();

        for entry in continue_watching {
            if entry.item_kind != PlaybackItemKind::Episode {
                continue;
            }
            let Some(library) = libraries
                .iter()
                .find(|library| library.id == entry.library_id)
                .cloned()
            else {
                continue;
            };
            let Some(TitleTarget::Series(series)) =
                self.title_target_for_slug(&library, &entry.title_slug)?
            else {
                continue;
            };
            let series_key = format!("{}:{}", library.id, series.id);
            if !seen_series.insert(series_key) {
                continue;
            }
            let Some(detail) = self.series_detail_cached(series.id)? else {
                continue;
            };
            let season_slug_map = season_slug_map(&detail.seasons);
            let Some(candidate) = self.series_next_up_entry(
                &library,
                &detail,
                &season_slug_map,
                Some(entry),
                None,
                Some(user_id),
            )?
            else {
                continue;
            };
            next_up.push(candidate);
            if next_up.len() >= HOME_NEXT_UP_LIMIT {
                break;
            }
        }

        if next_up.len() < HOME_NEXT_UP_LIMIT {
            let mut progress_candidates = Vec::new();
            for library in libraries {
                for series in self.library.visible_series(&[library.id])? {
                    let series_key = format!("{}:{}", library.id, series.id);
                    if seen_series.contains(&series_key) {
                        continue;
                    }
                    let Some(detail) = self.series_detail_cached(series.id)? else {
                        continue;
                    };
                    let Some(progress_updated_at_ms) =
                        self.series_progress_updated_at_ms(&detail, user_id)?
                    else {
                        continue;
                    };
                    let season_slug_map = season_slug_map(&detail.seasons);
                    let Some(candidate) = self.series_next_up_entry(
                        library,
                        &detail,
                        &season_slug_map,
                        None,
                        None,
                        Some(user_id),
                    )?
                    else {
                        continue;
                    };
                    progress_candidates.push((progress_updated_at_ms, series_key, candidate));
                }
            }
            progress_candidates
                .sort_by(|left, right| right.0.cmp(&left.0).then_with(|| left.1.cmp(&right.1)));
            for (_, series_key, candidate) in progress_candidates {
                if !seen_series.insert(series_key) {
                    continue;
                }
                next_up.push(candidate);
                if next_up.len() >= HOME_NEXT_UP_LIMIT {
                    break;
                }
            }
        }

        Ok(next_up)
    }

    fn series_next_up_entry(
        &self,
        library: &PlayerLibrary,
        detail: &SeriesDetail,
        season_slug_map: &HashMap<String, String>,
        resume_entry: Option<&ContinueWatchingEntry>,
        preferred_season_id: Option<volt_model::identity::ids::SeasonId>,
        user_id: Option<UserId>,
    ) -> Result<Option<PlayerNextUpEntry>> {
        if let Some(resume_entry) = resume_entry {
            let Some(PlayableTarget::Episode(current_episode_id)) =
                parse_playable_ref(&resume_entry.playable_ref)
            else {
                return Ok(None);
            };
            if let Some((season, episode)) =
                self.next_unplayed_episode_after(detail, current_episode_id, user_id)?
            {
                return Ok(Some(build_next_up_entry(
                    library,
                    &detail.title,
                    &self
                        .title_slug_for_series(library, detail.id)?
                        .unwrap_or_else(|| slugify_segment(&detail.title, "title")),
                    detail.poster_url.clone(),
                    season_slug_map
                        .get(&season.id.to_string())
                        .cloned()
                        .unwrap_or_else(|| default_season_slug(season.season_number)),
                    episode,
                    self.episode_user_data(user_id, episode.id)?,
                )));
            }
            return Ok(None);
        }

        let fallback = if let Some(user_id) = user_id {
            if let Some(preferred_season_id) = preferred_season_id {
                match self.first_unplayed_episode_in_season(detail, preferred_season_id, user_id)? {
                    Some(episode) => Some(episode),
                    None => self.first_unplayed_episode_in_series(detail, user_id)?,
                }
            } else {
                self.first_unplayed_episode_in_series(detail, user_id)?
            }
        } else if let Some(preferred_season_id) = preferred_season_id {
            first_episode_in_season(detail, preferred_season_id)
                .or_else(|| first_episode_in_series(detail))
        } else {
            first_episode_in_series(detail)
        };

        let Some((season, episode)) = fallback else {
            return Ok(None);
        };
        Ok(Some(build_next_up_entry(
            library,
            &detail.title,
            &self
                .title_slug_for_series(library, detail.id)
                .ok()
                .flatten()
                .unwrap_or_else(|| slugify_segment(&detail.title, "title")),
            detail.poster_url.clone(),
            season_slug_map
                .get(&season.id.to_string())
                .cloned()
                .unwrap_or_else(|| default_season_slug(season.season_number)),
            episode,
            self.episode_user_data(user_id, episode.id)?,
        )))
    }

    fn movie_card(
        &self,
        library: &PlayerLibrary,
        movie_id: MovieId,
        title: String,
        sort_title: Option<String>,
        summary: Option<String>,
        subtitle: Option<String>,
        runtime_ms: Option<u64>,
        poster_url: Option<String>,
        user_id: Option<UserId>,
    ) -> Result<PlayerTitleCard> {
        Ok(PlayerTitleCard {
            title_ref: movie_title_ref(movie_id),
            title_id: movie_id.to_string(),
            kind: PlayerTitleKind::Movie,
            sort_title,
            title_slug: self
                .title_slug_for_movie(library, movie_id)?
                .unwrap_or_else(|| slugify_segment(&title, "title")),
            playable_ref: Some(movie_playable_ref(movie_id)),
            runtime_ms,
            bookmark: self.movie_bookmark(user_id, movie_id)?,
            resume_entry: None,
            next_up_entry: None,
            title,
            summary,
            subtitle,
            poster_url,
            release_date: None,
            user_data: self.movie_user_data(user_id, movie_id)?,
        })
    }

    fn series_card(
        &self,
        library: &PlayerLibrary,
        series_id: SeriesId,
        title: String,
        sort_title: Option<String>,
        summary: Option<String>,
        release_year: Option<u16>,
        poster_url: Option<String>,
        user_id: Option<UserId>,
    ) -> Result<PlayerTitleCard> {
        let (resume_entry, next_up_entry) =
            self.series_card_play_entries(library, series_id, user_id)?;
        Ok(PlayerTitleCard {
            title_ref: series_title_ref(series_id),
            title_id: series_id.to_string(),
            kind: PlayerTitleKind::Series,
            sort_title,
            title_slug: self
                .title_slug_for_series(library, series_id)?
                .unwrap_or_else(|| slugify_segment(&title, "title")),
            playable_ref: None,
            runtime_ms: None,
            bookmark: None,
            resume_entry,
            next_up_entry,
            title,
            summary,
            subtitle: release_year.map(|year| year.to_string()),
            poster_url,
            release_date: None,
            user_data: self.series_user_data(user_id, series_id)?,
        })
    }

    fn movie_user_data(
        &self,
        user_id: Option<UserId>,
        movie_id: MovieId,
    ) -> Result<Option<PlayerUserItemData>> {
        let Some(user_id) = user_id else {
            return Ok(None);
        };
        let item = movie_item_ref(movie_id);
        Ok(Some(player_user_item_data(
            self.stored_user_data(user_id, &item)?,
        )))
    }

    fn movie_bookmark(
        &self,
        user_id: Option<UserId>,
        movie_id: MovieId,
    ) -> Result<Option<PlaybackBookmark>> {
        let Some(user_id) = user_id else {
            return Ok(None);
        };
        self.bookmark(user_id, &movie_id.to_string())
    }

    fn series_user_data(
        &self,
        user_id: Option<UserId>,
        series_id: SeriesId,
    ) -> Result<Option<PlayerUserItemData>> {
        let Some(user_id) = user_id else {
            return Ok(None);
        };
        let item = series_item_ref(series_id);
        let mut data = player_user_item_data(self.stored_user_data(user_id, &item)?);
        // A show is watched once every regular episode is, and a new episode makes it
        // unwatched again. Specials only decide when there is nothing else.
        if let Some(detail) = self.series_detail_cached(series_id)? {
            let has_regular = detail
                .seasons
                .iter()
                .any(|season| season.season_number > 0 && !season.episodes.is_empty());
            let mut any = false;
            let mut all = true;
            for season in &detail.seasons {
                if has_regular && season.season_number == 0 {
                    continue;
                }
                for episode in &season.episodes {
                    any = true;
                    all &= self
                        .stored_user_data(user_id, &episode_item_ref(episode.id))?
                        .played;
                }
            }
            if any {
                data.played = all;
            }
        }
        Ok(Some(data))
    }

    fn episode_user_data(
        &self,
        user_id: Option<UserId>,
        episode_id: EpisodeId,
    ) -> Result<Option<PlayerUserItemData>> {
        let Some(user_id) = user_id else {
            return Ok(None);
        };
        let item = episode_item_ref(episode_id);
        Ok(Some(player_user_item_data(
            self.stored_user_data(user_id, &item)?,
        )))
    }

    fn next_unplayed_episode_after<'a>(
        &self,
        detail: &'a SeriesDetail,
        episode_id: EpisodeId,
        user_id: Option<UserId>,
    ) -> Result<
        Option<(
            &'a volt_model::library::SeasonDetail,
            &'a volt_model::library::EpisodeDetail,
        )>,
    > {
        let ordered = ordered_series_episodes(detail);
        let Some(current_index) = ordered
            .iter()
            .position(|(_, episode)| episode.id == episode_id)
        else {
            return Ok(None);
        };
        for (season, episode) in ordered.into_iter().skip(current_index + 1) {
            if self.episode_is_unplayed(user_id, episode.id)? {
                return Ok(Some((season, episode)));
            }
        }
        Ok(None)
    }

    fn first_unplayed_episode_in_series<'a>(
        &self,
        detail: &'a SeriesDetail,
        user_id: UserId,
    ) -> Result<
        Option<(
            &'a volt_model::library::SeasonDetail,
            &'a volt_model::library::EpisodeDetail,
        )>,
    > {
        for (season, episode) in ordered_series_episodes(detail) {
            if self.episode_is_unplayed(Some(user_id), episode.id)? {
                return Ok(Some((season, episode)));
            }
        }
        Ok(None)
    }

    fn first_unplayed_episode_in_season<'a>(
        &self,
        detail: &'a SeriesDetail,
        season_id: volt_model::identity::ids::SeasonId,
        user_id: UserId,
    ) -> Result<
        Option<(
            &'a volt_model::library::SeasonDetail,
            &'a volt_model::library::EpisodeDetail,
        )>,
    > {
        let Some(season) = detail.seasons.iter().find(|season| season.id == season_id) else {
            return Ok(None);
        };
        let mut episodes = season.episodes.iter().collect::<Vec<_>>();
        episodes.sort_by_key(|episode| (episode.episode_number, episode.id.0));
        for episode in episodes {
            if self.episode_is_unplayed(Some(user_id), episode.id)? {
                return Ok(Some((season, episode)));
            }
        }
        Ok(None)
    }

    fn episode_is_unplayed(&self, user_id: Option<UserId>, episode_id: EpisodeId) -> Result<bool> {
        let Some(user_id) = user_id else {
            return Ok(true);
        };
        let item = episode_item_ref(episode_id);
        Ok(!self.stored_user_data(user_id, &item)?.played)
    }

    fn series_progress_updated_at_ms(
        &self,
        detail: &SeriesDetail,
        user_id: UserId,
    ) -> Result<Option<u64>> {
        let mut latest = None;
        for (_, episode) in ordered_series_episodes(detail) {
            let item = episode_item_ref(episode.id);
            let data = self.stored_user_data(user_id, &item)?;
            if data.played || data.play_count > 0 || data.last_played_at_ms.is_some() {
                let timestamp = data.last_played_at_ms.unwrap_or(data.updated_at_ms);
                latest = Some(latest.map_or(timestamp, |current: u64| current.max(timestamp)));
            }
        }
        Ok(latest)
    }
}

fn resolution_label(width: u32) -> &'static str {
    match width {
        3800.. => "4K",
        1900.. => "1080p",
        1200.. => "720p",
        _ => "SD",
    }
}

fn media_features(source: Option<&MediaSourceSummary>) -> Vec<String> {
    let Some(details) = source.and_then(|source| source.technical_details.as_ref()) else {
        return Vec::new();
    };
    let mut features = Vec::new();
    if let Some(width) = details.width {
        features.push(resolution_label(width).into());
    }
    if details
        .video_dovi_profile
        .is_some_and(|profile| profile > 0)
    {
        features.push("Dolby Vision".into());
    }
    if details
        .video_color_transfer
        .as_deref()
        .is_some_and(|transfer| matches!(transfer, "smpte2084" | "arib-std-b67"))
        || details
            .video_dovi_profile
            .is_some_and(|profile| profile > 0)
    {
        features.push("HDR".into());
    }
    if details.audio_tracks.iter().any(|track| {
        track.profile.as_deref().is_some_and(|profile| {
            let profile = profile.to_ascii_lowercase();
            profile.contains("atmos") || profile.contains("joc")
        })
    }) {
        features.push("Dolby Atmos".into());
    }
    features
}

fn media_info(source: Option<&MediaSourceSummary>) -> Option<PlayerMediaInfo> {
    let details = source?.technical_details.as_ref()?;
    Some(PlayerMediaInfo {
        width: details.width,
        height: details.height,
        video_codec: details.video_codec.clone(),
        video_bit_depth: details.video_bit_depth,
        frame_rate: details.frame_rate,
        bitrate_bps: details.bitrate_bps,
        audio: details
            .audio_tracks
            .iter()
            .map(|track| PlayerMediaAudio {
                language: track.language.clone(),
                codec: track.codec.clone(),
                profile: track.profile.clone(),
                channels: track.channels,
                title: track.title.clone(),
            })
            .collect(),
        subtitles: details
            .subtitle_tracks
            .iter()
            .map(|track| PlayerMediaSubtitle {
                language: track.language.clone(),
                title: track.title.clone(),
                is_forced: track.is_forced,
                is_sdh: track.is_sdh,
            })
            .collect(),
    })
}

fn page_items<T: Clone>(items: Vec<T>, page: &LibraryBrowsePage) -> Vec<T> {
    let start = page.offset as usize;
    if start >= items.len() {
        return Vec::new();
    }
    let end = start.saturating_add(page.limit as usize).min(items.len());
    items[start..end].to_vec()
}

fn normalize_search_query(query: &str) -> String {
    query.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn search_terms(query: &str) -> Vec<String> {
    query
        .split_whitespace()
        .map(|term| term.to_lowercase())
        .collect()
}

fn title_card_matches(item: &PlayerTitleCard, library: &PlayerLibrary, terms: &[String]) -> bool {
    let haystack = [
        item.title.as_str(),
        item.subtitle.as_deref().unwrap_or_default(),
        item.summary.as_deref().unwrap_or_default(),
        library.name.as_str(),
    ]
    .join(" ")
    .to_lowercase();
    terms.iter().all(|term| haystack.contains(term))
}

#[cfg(test)]
mod tests {
    use volt_model::identity::ids::LibraryId;

    use super::*;

    #[test]
    fn downloaded_youtube_video_uses_channel_as_subtitle() {
        assert_eq!(
            movie_subtitle(Some("local-youtube"), Some("Creator Channel"), Some(2024)).as_deref(),
            Some("Creator Channel"),
        );
        assert_eq!(
            movie_subtitle(Some("tmdb"), Some("Film Studio"), Some(2024)).as_deref(),
            Some("2024"),
        );
        assert_eq!(movie_subtitle(Some("local-youtube"), None, None), None);
    }

    #[test]
    fn normalize_search_query_collapses_whitespace() {
        assert_eq!(normalize_search_query("  the   matrix  "), "the matrix");
    }

    #[test]
    fn title_card_matches_all_terms_across_title_and_summary() {
        let library = PlayerLibrary {
            id: LibraryId::new(),
            name: "Movies".to_string(),
            slug: "movies".to_string(),
            kind: PlayerLibraryKind::Movies,
            is_music: false,
            collection_type: Some("movies".to_string()),
        };
        let card = PlayerTitleCard {
            title_ref: "movie:1".to_string(),
            title_id: "1".to_string(),
            kind: PlayerTitleKind::Movie,
            title: "The Matrix".to_string(),
            sort_title: None,
            title_slug: "the-matrix".to_string(),
            playable_ref: Some("movie:1".to_string()),
            runtime_ms: Some(136_000),
            bookmark: None,
            resume_entry: None,
            next_up_entry: None,
            summary: Some("A hacker discovers simulated reality.".to_string()),
            subtitle: Some("1999".to_string()),
            poster_url: None,
            release_date: None,
            user_data: None,
        };

        assert!(title_card_matches(
            &card,
            &library,
            &search_terms("matrix reality")
        ));
        assert!(!title_card_matches(
            &card,
            &library,
            &search_terms("matrix documentary")
        ));
    }
}

#[derive(Debug, Clone)]
enum TitleTarget {
    Movie(MovieRecord),
    Series(SeriesRecord),
}

#[derive(Debug, Clone)]
struct RecentTitleCandidate {
    updated_at_ms: u64,
    card: PlayerTitleCard,
}

#[derive(Debug, Clone, Copy)]
enum PlayableTarget {
    Movie(MovieId),
    Episode(EpisodeId),
}

fn unique_slug_map<'a>(
    values: impl IntoIterator<Item = (String, &'a str)>,
    fallback: &str,
) -> HashMap<String, String> {
    let values = values
        .into_iter()
        .map(|(key, value)| (key, slugify_segment(value, fallback)))
        .collect::<Vec<_>>();
    let mut frequencies = HashMap::new();
    for (_, slug) in &values {
        *frequencies.entry(slug.clone()).or_insert(0_u32) += 1;
    }
    let mut counts = HashMap::new();
    let mut output = HashMap::new();
    for (key, slug) in values {
        let unique = if frequencies.get(&slug).copied().unwrap_or_default() <= 1 {
            slug
        } else {
            let next = counts.entry(slug.clone()).or_insert(0_u32);
            *next += 1;
            format!("{slug}-{}", next)
        };
        output.insert(key, unique);
    }
    output
}

pub(crate) fn title_slug_map(
    movies: &[MovieRecord],
    series: &[SeriesRecord],
) -> HashMap<String, String> {
    let mut input = Vec::new();
    for movie in movies {
        input.push((
            route_key(PlayerTitleKind::Movie, &movie.id.to_string()),
            movie.title.as_str(),
        ));
    }
    for series in series {
        input.push((
            route_key(PlayerTitleKind::Series, &series.id.to_string()),
            series.title.as_str(),
        ));
    }
    unique_slug_map(input, "title")
}

fn season_slug_map(seasons: &[volt_model::library::SeasonDetail]) -> HashMap<String, String> {
    let mut input = Vec::new();
    for season in seasons {
        input.push((season.id.to_string(), season.title.as_str()));
    }
    let mut slugs = unique_slug_map(input, "season");
    for season in seasons {
        slugs
            .entry(season.id.to_string())
            .or_insert_with(|| default_season_slug(season.season_number));
    }
    slugs
}

fn route_key(kind: PlayerTitleKind, id: &str) -> String {
    format!(
        "{}:{id}",
        match kind {
            PlayerTitleKind::Movie => "movie",
            PlayerTitleKind::Series => "series",
        }
    )
}

fn movie_title_ref(movie_id: MovieId) -> String {
    format!("movie:{movie_id}")
}

fn series_title_ref(series_id: SeriesId) -> String {
    format!("series:{series_id}")
}

fn movie_playable_ref(movie_id: MovieId) -> String {
    format!("movie:{movie_id}")
}

fn episode_playable_ref(episode_id: EpisodeId) -> String {
    format!("episode:{episode_id}")
}

fn movie_item_ref(movie_id: MovieId) -> PersonalizedItemRef {
    PersonalizedItemRef {
        kind: PersonalizedItemKind::Movie,
        item_id: movie_id.to_string(),
    }
}

fn series_item_ref(series_id: SeriesId) -> PersonalizedItemRef {
    PersonalizedItemRef {
        kind: PersonalizedItemKind::Series,
        item_id: series_id.to_string(),
    }
}

fn episode_item_ref(episode_id: EpisodeId) -> PersonalizedItemRef {
    PersonalizedItemRef {
        kind: PersonalizedItemKind::Episode,
        item_id: episode_id.to_string(),
    }
}

fn player_user_item_data(value: StoredUserItemData) -> PlayerUserItemData {
    PlayerUserItemData {
        item_ref: value.item_ref,
        item_kind: player_user_item_kind(value.item_kind),
        item_id: value.item_id,
        is_favorite: value.is_favorite,
        personal_rating: value.personal_rating,
        played: value.played,
        play_count: value.play_count,
        last_played_at_ms: value.last_played_at_ms,
        updated_at_ms: value.updated_at_ms,
    }
}

fn player_user_item_kind(value: PersonalizedItemKind) -> PlayerUserItemKind {
    match value {
        PersonalizedItemKind::Movie => PlayerUserItemKind::Movie,
        PersonalizedItemKind::Series => PlayerUserItemKind::Series,
        PersonalizedItemKind::Episode => PlayerUserItemKind::Episode,
    }
}

fn parse_playable_ref(playable_ref: &str) -> Option<PlayableTarget> {
    let (kind, raw_id) = playable_ref.split_once(':')?;
    match kind {
        "movie" => raw_id.parse::<MovieId>().ok().map(PlayableTarget::Movie),
        "episode" => raw_id
            .parse::<EpisodeId>()
            .ok()
            .map(PlayableTarget::Episode),
        _ => None,
    }
}

fn default_season_slug(season_number: u32) -> String {
    format!("season-{season_number}")
}

fn slugify_segment(value: &str, fallback: &str) -> String {
    let mut output = String::new();
    let mut last_was_dash = false;
    for ch in value.chars() {
        if ch.is_ascii_alphanumeric() {
            output.push(ch.to_ascii_lowercase());
            last_was_dash = false;
        } else if !last_was_dash && !output.is_empty() {
            output.push('-');
            last_was_dash = true;
        }
    }
    let output = output.trim_matches('-').to_string();
    if output.is_empty() {
        fallback.to_string()
    } else {
        output
    }
}

fn normalize_library_slug(slug: String) -> String {
    match slug.as_str() {
        "watch" | "sign-in" => format!("{slug}-library"),
        _ => slug,
    }
}

fn runtime_for_source(
    source: Option<&MediaSourceSummary>,
    bookmark: Option<&PlaybackBookmark>,
) -> Option<u64> {
    source
        .and_then(|source| {
            source
                .technical_details
                .as_ref()
                .and_then(|details| details.duration_ms)
        })
        .or_else(|| bookmark.and_then(|bookmark| bookmark.runtime_ms))
}

fn chapters_for_source(source: Option<&MediaSourceSummary>) -> Vec<PlayerChapter> {
    source
        .and_then(|source| source.technical_details.as_ref())
        .map(|details| details.chapters.iter().cloned().map(Into::into).collect())
        .unwrap_or_default()
}

fn neighboring_episode_playables(
    detail: &SeriesDetail,
    episode_id: EpisodeId,
) -> (
    Option<PlayerAdjacentPlayable>,
    Option<PlayerAdjacentPlayable>,
) {
    let ordered = ordered_series_episodes(detail);
    let Some(current_index) = ordered
        .iter()
        .position(|(_, episode)| episode.id == episode_id)
    else {
        return (None, None);
    };
    let previous = current_index
        .checked_sub(1)
        .and_then(|index| ordered.get(index))
        .map(|(_, episode)| episode_adjacent_playable(episode.id));
    let next = ordered
        .get(current_index + 1)
        .map(|(_, episode)| episode_adjacent_playable(episode.id));
    (previous, next)
}

fn episode_adjacent_playable(episode_id: EpisodeId) -> PlayerAdjacentPlayable {
    PlayerAdjacentPlayable {
        playable_ref: episode_playable_ref(episode_id),
        item_kind: PlaybackItemKind::Episode,
        item_id: episode_id.to_string(),
    }
}

fn first_episode_in_series(
    detail: &SeriesDetail,
) -> Option<(
    &volt_model::library::SeasonDetail,
    &volt_model::library::EpisodeDetail,
)> {
    ordered_series_episodes(detail).into_iter().next()
}

fn first_episode_in_season(
    detail: &SeriesDetail,
    season_id: volt_model::identity::ids::SeasonId,
) -> Option<(
    &volt_model::library::SeasonDetail,
    &volt_model::library::EpisodeDetail,
)> {
    detail
        .seasons
        .iter()
        .find(|season| season.id == season_id)
        .and_then(|season| {
            season
                .episodes
                .iter()
                .min_by_key(|episode| episode.episode_number)
                .map(|episode| (season, episode))
        })
}

fn ordered_series_episodes(
    detail: &SeriesDetail,
) -> Vec<(
    &volt_model::library::SeasonDetail,
    &volt_model::library::EpisodeDetail,
)> {
    let mut ordered = detail
        .seasons
        .iter()
        .flat_map(|season| season.episodes.iter().map(move |episode| (season, episode)))
        .collect::<Vec<_>>();
    ordered.sort_by(
        |(left_season, left_episode), (right_season, right_episode)| {
            left_season
                .season_number
                .cmp(&right_season.season_number)
                .then(
                    left_episode
                        .episode_number
                        .cmp(&right_episode.episode_number),
                )
                .then(left_episode.id.0.cmp(&right_episode.id.0))
        },
    );
    ordered
}

fn build_next_up_entry(
    library: &PlayerLibrary,
    series_title: &str,
    title_slug: &str,
    poster_url: Option<String>,
    season_slug: String,
    episode: &volt_model::library::EpisodeDetail,
    user_data: Option<PlayerUserItemData>,
) -> PlayerNextUpEntry {
    PlayerNextUpEntry {
        playable_ref: episode_playable_ref(episode.id),
        item_kind: PlaybackItemKind::Episode,
        item_id: episode.id.to_string(),
        library_id: library.id,
        library_slug: library.slug.clone(),
        title_slug: title_slug.to_string(),
        season_slug: Some(season_slug),
        title: series_title.to_string(),
        playable_title: episode.title.clone(),
        subtitle: Some(format!("Episode {}", episode.episode_number)),
        poster_url,
        user_data,
        runtime_ms: episode.runtime_ms,
    }
}

/// Keep one entry per series: resume first, otherwise the next available unplayed episode.
fn merge_home_continue(
    entries: Vec<ContinueWatchingEntry>,
    next: &[PlayerNextUpEntry],
) -> Vec<ContinueWatchingEntry> {
    let mut seen = std::collections::HashSet::new();
    let mut result = Vec::new();
    for entry in entries {
        let key = (entry.library_id, entry.title_slug.clone());
        if seen.insert(key) {
            result.push(entry);
        }
    }
    for entry in next {
        if !seen.insert((entry.library_id, entry.title_slug.clone())) {
            continue;
        }
        result.push(ContinueWatchingEntry {
            playable_ref: entry.playable_ref.clone(),
            item_kind: entry.item_kind,
            item_id: entry.item_id.clone(),
            library_id: entry.library_id,
            library_slug: entry.library_slug.clone(),
            title_slug: entry.title_slug.clone(),
            season_slug: entry.season_slug.clone(),
            title: entry.title.clone(),
            playable_title: entry.playable_title.clone(),
            subtitle: entry.subtitle.clone(),
            poster_url: entry.poster_url.clone(),
            user_data: entry.user_data.clone(),
            position_ms: 0,
            runtime_ms: entry.runtime_ms,
            updated_at_ms: 0,
            resumable: false,
        });
    }
    result.truncate(HOME_CONTINUE_LIMIT as usize);
    result
}
