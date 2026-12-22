//! Music for Jellyfin apps: artists, albums and songs from the music folders, answered
//! before the film and series handlers see the request.
//!
//! Music has no rows in the library database, so its item IDs are made from the scanner's
//! own stable IDs. They are version 8 UUIDs; every other VOLT ID is version 7, which is how
//! a request for a single item is recognised without looking anything up.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{BuildHasher, RandomState};
use std::net::SocketAddr;

use axum::Json;
use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use tower_http::services::ServeFile;
use tracing::warn;
use uuid::Uuid;
use volt_model::identity::ids::{LibraryId, UserId};
use volt_server_core::app::music::{Album, MusicAsset, MusicFolder, Track};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::text_search::fold;

use super::request::{authenticated_actor, ensure_requested_user_visible, installation_id};
use crate::base_item_dto::BaseItemDtoDefaultFields;
use crate::images_compat::image_tag;
use crate::schema::ApiState;

const MAX_REPORT_BYTES: usize = 2 * 1024 * 1024;
const TICKS_PER_MS: i64 = 10_000;
const DEFAULT_MIX_LENGTH: usize = 200;

/// Item ID of a scanned track, album or named artist.
fn item_id(kind: &str, key: &str) -> Uuid {
    let digest = Sha256::digest(format!("{kind}\0{key}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    uuid::Builder::from_custom_bytes(bytes).into_uuid()
}
fn track_id(track: &Track) -> Uuid {
    item_id("track", &track.id)
}
fn album_id(album: &Album) -> Uuid {
    item_id("album", &album.id)
}
fn artist_id(name: &str) -> Uuid {
    item_id("artist", &name.to_lowercase())
}
fn genre_id(name: &str) -> Uuid {
    item_id("genre", &name.to_lowercase())
}
fn guid(id: Uuid) -> String {
    id.simple().to_string()
}
fn music_id(value: &str) -> Option<Uuid> {
    Uuid::parse_str(value.trim())
        .ok()
        .filter(|id| id.get_version_num() == 8)
}

/// Query options with names in any case and lists repeated or comma-separated.
#[derive(Default)]
struct Options(HashMap<String, Vec<String>>);
impl Options {
    fn parse(raw: &str) -> Self {
        let mut values = HashMap::<String, Vec<String>>::new();
        for (name, value) in url::form_urlencoded::parse(raw.as_bytes()) {
            if !value.trim().is_empty() {
                values
                    .entry(name.to_ascii_lowercase())
                    .or_default()
                    .push(value.trim().to_owned());
            }
        }
        Self(values)
    }
    fn text(&self, name: &str) -> Option<&str> {
        self.0.get(name)?.first().map(String::as_str)
    }
    fn list(&self, name: &str) -> Vec<&str> {
        self.0
            .get(name)
            .into_iter()
            .flatten()
            .flat_map(|value| value.split([',', '|']))
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .collect()
    }
    fn has(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }
    fn number(&self, name: &str) -> Option<usize> {
        self.text(name)?.parse().ok()
    }
    fn is_true(&self, name: &str) -> bool {
        self.text(name)
            .is_some_and(|value| value.eq_ignore_ascii_case("true"))
    }
    fn ids(&self, name: &str) -> HashSet<Uuid> {
        self.list(name)
            .into_iter()
            .filter_map(|value| Uuid::parse_str(value).ok())
            .collect()
    }
    fn kinds(&self) -> HashSet<Kind> {
        let kinds = |name| {
            self.list(name)
                .into_iter()
                .filter_map(Kind::parse)
                .collect::<HashSet<_>>()
        };
        let excluded = kinds("excludeitemtypes");
        kinds("includeitemtypes")
            .into_iter()
            .filter(|kind| !excluded.contains(kind))
            .collect()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Artist,
    Album,
    Song,
}
impl Kind {
    fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "musicartist" | "albumartist" => Some(Self::Artist),
            "musicalbum" => Some(Self::Album),
            "audio" => Some(Self::Song),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
enum Item<'a> {
    Artist(&'a Artist<'a>),
    Album(&'a MusicFolder, &'a Album),
    Song(&'a MusicFolder, &'a Album, &'a Track),
}
struct Artist<'a> {
    name: &'a str,
    /// Has albums of their own, rather than only appearing on someone else's.
    album_artist: bool,
    albums: usize,
    songs: usize,
    artwork: Option<&'a str>,
}
fn artists(folders: &[MusicFolder], library: Option<LibraryId>) -> Vec<Artist<'_>> {
    let mut found = BTreeMap::<String, Artist<'_>>::new();
    for (_, album) in albums(folders, library) {
        let mut names = vec![(album.artist.as_str(), true)];
        names.extend(album.tracks.iter().map(|t| (t.artist.as_str(), false)));
        let mut counted = HashSet::new();
        for (name, own) in names {
            if name.trim().is_empty() {
                continue;
            }
            let key = name.to_lowercase();
            let artist = found.entry(key.clone()).or_insert(Artist {
                name,
                album_artist: false,
                albums: 0,
                songs: 0,
                artwork: None,
            });
            if own {
                artist.album_artist = true;
                artist.artwork = artist.artwork.or(album.artwork_url.as_deref());
            } else {
                artist.songs += 1;
            }
            artist.albums += usize::from(counted.insert(key));
        }
    }
    found.into_values().collect()
}
fn albums(
    folders: &[MusicFolder],
    library: Option<LibraryId>,
) -> impl Iterator<Item = (&MusicFolder, &Album)> {
    folders
        .iter()
        .filter(move |folder| library.is_none_or(|id| folder.library == id))
        .flat_map(|folder| folder.albums().iter().map(move |album| (folder, album)))
}
fn by_artist(album: &Album, ids: &HashSet<Uuid>) -> bool {
    ids.contains(&artist_id(&album.artist))
        || album
            .tracks
            .iter()
            .any(|track| ids.contains(&artist_id(&track.artist)))
}

impl Item<'_> {
    fn name(&self) -> &str {
        match self {
            Self::Artist(artist) => artist.name,
            Self::Album(_, album) => &album.title,
            Self::Song(_, _, track) => &track.title,
        }
    }
    fn id(&self) -> Uuid {
        match self {
            Self::Artist(artist) => artist_id(artist.name),
            Self::Album(_, album) => album_id(album),
            Self::Song(_, _, track) => track_id(track),
        }
    }
    fn album_artist(&self) -> &str {
        match self {
            Self::Artist(artist) => artist.name,
            Self::Album(_, album) | Self::Song(_, album, _) => &album.artist,
        }
    }
    fn album(&self) -> &str {
        match self {
            Self::Artist(_) => "",
            Self::Album(_, album) | Self::Song(_, album, _) => &album.title,
        }
    }
    fn year(&self) -> Option<u32> {
        match self {
            Self::Artist(_) => None,
            Self::Album(_, album) => album.tracks.iter().find_map(|track| track.year),
            Self::Song(_, _, track) => track.year,
        }
    }
    fn genres(&self) -> Vec<&str> {
        let tracks: &[Track] = match self {
            Self::Artist(_) => &[],
            Self::Album(_, album) => &album.tracks,
            Self::Song(_, _, track) => std::slice::from_ref(track),
        };
        let mut seen = HashSet::new();
        tracks
            .iter()
            .filter_map(|track| track.genre.as_deref())
            .filter(|genre| seen.insert(genre.to_lowercase()))
            .collect()
    }
    fn duration_ms(&self) -> i64 {
        match self {
            Self::Artist(_) => 0,
            Self::Album(_, album) => album.tracks.iter().filter_map(|t| t.duration_ms).sum(),
            Self::Song(_, _, track) => track.duration_ms.unwrap_or(0),
        }
    }
    fn position(&self) -> (u32, u32) {
        match self {
            Self::Song(_, _, track) => (track.disc, track.number),
            _ => (0, 0),
        }
    }
}

/// Answer music requests; pass everything else on.
pub(crate) async fn answer(
    State(state): State<ApiState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    let Some(route) = Route::of(&request) else {
        return next.run(request).await;
    };
    // Playback reports name the item in their body.
    if matches!(route, Route::Report) {
        let (parts, body) = request.into_parts();
        let Ok(bytes) = to_bytes(body, MAX_REPORT_BYTES).await else {
            return StatusCode::PAYLOAD_TOO_LARGE.into_response();
        };
        let about_music = serde_json::from_slice::<Map<String, Value>>(&bytes).is_ok_and(|body| {
            body.iter().any(|(name, value)| {
                name.eq_ignore_ascii_case("ItemId")
                    && value.as_str().is_some_and(|id| music_id(id).is_some())
            })
        });
        if !about_music {
            return next
                .run(Request::from_parts(parts, Body::from(bytes)))
                .await;
        }
        return match authenticated_actor(&state, &parts.headers, peer) {
            Ok(_) => StatusCode::NO_CONTENT.into_response(),
            Err(response) => response,
        };
    }
    let options = Options::parse(request.uri().query().unwrap_or_default());
    let actor = match authenticated_actor(&state, request.headers(), peer) {
        Ok(actor) => actor,
        // The usual handler explains what is wrong with the sign-in.
        Err(_) if !route.names_music() => return next.run(request).await,
        Err(response) => return response,
    };
    let worker = state.clone();
    let reply = tokio::task::spawn_blocking(move || route.reply(&worker, &actor, &options)).await;
    match reply {
        Ok(Reply::NotMusic) => next.run(request).await,
        Ok(Reply::Json(value)) => Json(value).into_response(),
        Ok(Reply::Status(status)) => status.into_response(),
        Ok(Reply::Response(response)) => *response,
        Ok(Reply::Picture { mime, data }) => (
            [(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "private, no-cache")],
            data,
        )
            .into_response(),
        Ok(Reply::File { path, attachment }) => match ServeFile::new(&path).try_call(request).await
        {
            Ok(response) => {
                let mut response = response.into_response();
                let headers = response.headers_mut();
                headers.insert(header::CACHE_CONTROL, "private, no-cache".parse().unwrap());
                if let Some(mime) = audio_mime(&path) {
                    headers.insert(header::CONTENT_TYPE, mime.parse().unwrap());
                }
                if attachment {
                    headers.insert(header::CONTENT_DISPOSITION, "attachment".parse().unwrap());
                }
                response
            }
            Err(error) => {
                warn!(%error, "music file could not be read");
                StatusCode::NOT_FOUND.into_response()
            }
        },
        Err(error) => {
            warn!(%error, "music request failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

enum Reply {
    NotMusic,
    Json(Value),
    Status(StatusCode),
    Response(Box<Response>),
    File {
        path: std::path::PathBuf,
        attachment: bool,
    },
    /// A cover that is stored inside a song.
    Picture {
        mime: &'static str,
        data: Vec<u8>,
    },
}

enum Route {
    Report,
    List(Option<String>),
    Latest(Option<String>),
    Artists {
        own_albums: bool,
    },
    ArtistByName(String),
    Genres {
        music: bool,
    },
    One(Uuid, Option<String>, View),
    /// A library, which may be a music library.
    Library(LibraryId, Option<String>),
}
enum View {
    Detail,
    Playback,
    File { attachment: bool },
    Lyrics,
    Images,
    Image(String),
    Mix,
    Nothing,
}

impl Route {
    fn of(request: &Request) -> Option<Self> {
        let path = request.uri().path();
        let segments: Vec<String> = path
            .trim_matches('/')
            .split('/')
            .map(|segment| {
                percent_encoding::percent_decode_str(segment)
                    .decode_utf8_lossy()
                    .into_owned()
            })
            .collect();
        let mut parts: Vec<&str> = segments.iter().map(String::as_str).collect();
        let read = matches!(*request.method(), Method::GET | Method::HEAD);
        if *request.method() == Method::POST
            && matches!(
                parts[..],
                ["Sessions", "Playing"] | ["Sessions", "Playing", "Progress" | "Stopped"]
            )
        {
            return Some(Self::Report);
        }
        let user = if parts.first() == Some(&"Users") && parts.len() > 2 {
            let user = parts[1].to_owned();
            parts.drain(..2);
            Some(user)
        } else {
            None
        };
        if *request.method() == Method::POST
            && let ["Items", id, "PlaybackInfo"] = parts[..]
        {
            return Some(Self::One(music_id(id)?, user, View::Playback));
        }
        if !read {
            return None;
        }
        Some(match parts[..] {
            ["Items"] => Self::List(user),
            ["Items", "Latest"] => Self::Latest(user),
            ["Artists"] => Self::Artists { own_albums: false },
            ["Artists", "AlbumArtists"] => Self::Artists { own_albums: true },
            ["Artists", "InstantMix"] => {
                let options = Options::parse(request.uri().query().unwrap_or_default());
                Self::One(music_id(options.text("id")?)?, None, View::Mix)
            }
            ["Artists", name] => Self::ArtistByName(name.to_owned()),
            ["MusicGenres"] => Self::Genres { music: true },
            ["Genres"] => Self::Genres { music: false },
            ["Items", id] => match music_id(id) {
                Some(id) => Self::One(id, user, View::Detail),
                None => Self::Library(id.parse().ok()?, user),
            },
            ["Items", id, "PlaybackInfo"] => Self::One(music_id(id)?, user, View::Playback),
            ["Items", id, "File"] => {
                Self::One(music_id(id)?, user, View::File { attachment: false })
            }
            ["Items", id, "Download"] => {
                Self::One(music_id(id)?, user, View::File { attachment: true })
            }
            ["Audio", id, "Lyrics"] => Self::One(music_id(id)?, user, View::Lyrics),
            ["Audio", id, name] if name == "universal" || name.starts_with("stream") => {
                Self::One(music_id(id)?, user, View::File { attachment: false })
            }
            ["Items", id, "Images"] => Self::One(music_id(id)?, user, View::Images),
            ["Items", id, "Images", kind] | ["Items", id, "Images", kind, "0"] => {
                Self::One(music_id(id)?, user, View::Image(kind.to_owned()))
            }
            ["Items" | "Albums" | "Artists" | "Songs", id, "InstantMix"] => {
                Self::One(music_id(id)?, user, View::Mix)
            }
            ["Items" | "Albums" | "Artists", id, "Similar"] => {
                Self::One(music_id(id)?, user, View::Nothing)
            }
            _ => return None,
        })
    }
    /// Whether the request can only be about music.
    fn names_music(&self) -> bool {
        matches!(self, Self::One(..))
    }
    fn reply(self, state: &ApiState, actor: &ActorContext, options: &Options) -> Reply {
        let respond = || -> Result<Reply, Response> {
            let user = match &self {
                Self::List(user)
                | Self::Latest(user)
                | Self::One(_, user, _)
                | Self::Library(_, user) => user.as_deref(),
                _ => None,
            };
            if !self.wants_music(state, actor, options)? {
                return Ok(Reply::NotMusic);
            }
            let user = user.or_else(|| options.text("userid"));
            if let Some(user) = user {
                let user = user
                    .parse::<UserId>()
                    .map_err(|_| StatusCode::BAD_REQUEST.into_response())?;
                ensure_requested_user_visible(state, actor, user)?;
            }
            let server = installation_id(state, "music")?;
            let folders = state.app.music_folders(actor).map_err(|error| {
                warn!(%error, "failed to open music for jellyfin-compatible items");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            })?;
            let music = Music {
                state,
                actor,
                options,
                server: &server,
                folders: &folders,
            };
            Ok(match self {
                Self::List(_) => music.list(),
                Self::Latest(_) => music.latest(),
                Self::Artists { own_albums } => music.artists(own_albums),
                Self::ArtistByName(name) => music.artist_by_name(&name),
                Self::Genres { .. } => music.genres(),
                Self::One(id, _, view) => music.one(id, view),
                Self::Library(id, _) => music.library(id),
                Self::Report => Reply::NotMusic,
            })
        };
        respond().unwrap_or_else(|response| Reply::Response(Box::new(response)))
    }
    fn wants_music(
        &self,
        state: &ApiState,
        actor: &ActorContext,
        options: &Options,
    ) -> Result<bool, Response> {
        let music_library = |id: LibraryId| {
            state
                .app
                .library_roots(actor)
                .map(|roots| {
                    roots.iter().any(|root| {
                        root.id == id && root.collection_type.as_deref() == Some("music")
                    })
                })
                .map_err(|error| {
                    warn!(%error, "failed to list libraries for jellyfin-compatible music");
                    StatusCode::FORBIDDEN.into_response()
                })
        };
        let parent = options.text("parentid");
        let inside_music = || match parent {
            None => Ok(false),
            Some(id) if music_id(id).is_some() => Ok(true),
            Some(id) => id.parse().map_or(Ok(false), music_library),
        };
        match self {
            Self::Report => Ok(false),
            Self::One(..) | Self::Artists { .. } | Self::ArtistByName(_) => Ok(true),
            Self::Genres { music } => Ok(*music || inside_music()?),
            Self::Library(id, _) => music_library(*id),
            Self::List(_) | Self::Latest(_) => {
                let types = options.list("includeitemtypes");
                Ok(
                    (!types.is_empty() && types.iter().all(|kind| Kind::parse(kind).is_some()))
                        || [
                            "artistids",
                            "albumartistids",
                            "contributingartistids",
                            "albumids",
                        ]
                        .iter()
                        .any(|name| options.has(name))
                        || options
                            .list("ids")
                            .into_iter()
                            .any(|id| music_id(id).is_some())
                        || inside_music()?,
                )
            }
        }
    }
}

struct Music<'a> {
    state: &'a ApiState,
    actor: &'a ActorContext,
    options: &'a Options,
    server: &'a str,
    folders: &'a [MusicFolder],
}

impl<'a> Music<'a> {
    fn parent_library(&self) -> Option<LibraryId> {
        let parent = self.options.text("parentid")?;
        if music_id(parent).is_some() {
            return None;
        }
        parent.parse().ok()
    }

    fn list(&self) -> Reply {
        let options = self.options;
        let library = self.parent_library();
        let all_artists = artists(self.folders, library);
        let parent = options.text("parentid").and_then(music_id);
        let ids = options.has("ids").then(|| options.ids("ids"));
        let mut kinds = options.kinds();
        let parent_is_artist =
            parent.is_some_and(|id| all_artists.iter().any(|a| artist_id(a.name) == id));
        if kinds.is_empty() {
            let recursive = options.is_true("recursive");
            if ids.is_some() {
                kinds.extend([Kind::Artist, Kind::Album, Kind::Song]);
            } else if parent_is_artist || options.has("artistids") || options.has("albumartistids")
            {
                kinds.insert(Kind::Album);
                if recursive {
                    kinds.insert(Kind::Song);
                }
            } else if parent.is_some() || options.has("albumids") {
                kinds.insert(Kind::Song);
            } else if recursive {
                kinds.extend([Kind::Album, Kind::Song]);
            } else {
                kinds.insert(Kind::Artist);
            }
        }
        // Artists named in any of these ways narrow the list to their work.
        let mut by = HashSet::new();
        for name in ["artistids", "albumartistids", "contributingartistids"] {
            by.extend(options.ids(name));
        }
        if parent_is_artist {
            by.extend(parent);
        }
        let mut in_albums = options.ids("albumids");
        if !parent_is_artist {
            in_albums.extend(parent);
        }
        let mut items = Vec::new();
        if kinds.contains(&Kind::Artist) && by.is_empty() && in_albums.is_empty() {
            items.extend(all_artists.iter().map(Item::Artist));
        }
        for (folder, album) in albums(self.folders, library) {
            if !in_albums.is_empty() && !in_albums.contains(&album_id(album)) {
                continue;
            }
            if !by.is_empty() && !by_artist(album, &by) {
                continue;
            }
            if kinds.contains(&Kind::Album) {
                items.push(Item::Album(folder, album));
            }
            if kinds.contains(&Kind::Song) {
                let whole_album = by.is_empty() || by.contains(&artist_id(&album.artist));
                items.extend(
                    album
                        .tracks
                        .iter()
                        .filter(|track| whole_album || by.contains(&artist_id(&track.artist)))
                        .map(|track| Item::Song(folder, album, track)),
                );
            }
        }
        if let Some(ids) = &ids {
            items.retain(|item| ids.contains(&item.id()));
            if !options.has("sortby") {
                let order: HashMap<Uuid, usize> = options
                    .list("ids")
                    .into_iter()
                    .enumerate()
                    .filter_map(|(index, id)| Some((music_id(id)?, index)))
                    .collect();
                items.sort_by_key(|item| order.get(&item.id()).copied());
            }
        }
        self.finish(items)
    }

    /// Filter, sort and page like Jellyfin.
    fn finish(&self, mut items: Vec<Item<'_>>) -> Reply {
        let options = self.options;
        let filters = options.list("filters");
        let filter = |name: &str| filters.iter().any(|f| f.eq_ignore_ascii_case(name));
        // Nothing is stored about music per person yet, so nothing is marked.
        if options.is_true("isfavorite")
            || options.is_true("isplayed")
            || [
                "IsFavorite",
                "IsFavoriteOrLikes",
                "Likes",
                "IsPlayed",
                "IsResumable",
            ]
            .into_iter()
            .any(filter)
        {
            items.clear();
        }
        let lower = |name| options.text(name).map(str::to_lowercase);
        if let Some(term) = options.text("searchterm").map(fold) {
            let rank = |item: &Item<'_>| {
                let name = fold(item.name());
                if name.starts_with(&term) {
                    0
                } else if name.contains(&term) {
                    1
                } else if fold(item.album_artist()).contains(&term)
                    || fold(item.album()).contains(&term)
                {
                    2
                } else {
                    3
                }
            };
            items.retain(|item| !term.is_empty() && rank(item) < 3);
            items.sort_by_cached_key(rank);
        }
        if let Some(prefix) = lower("namestartswith") {
            items.retain(|item| item.name().to_lowercase().starts_with(&prefix));
        }
        if let Some(floor) = lower("namestartswithorgreater") {
            items.retain(|item| item.name().to_lowercase() >= floor);
        }
        if let Some(limit) = lower("namelessthan") {
            items.retain(|item| item.name().to_lowercase() < limit);
        }
        if options.has("years") {
            let years: HashSet<u32> = options
                .list("years")
                .into_iter()
                .filter_map(|year| year.parse().ok())
                .collect();
            items.retain(|item| item.year().is_some_and(|year| years.contains(&year)));
        }
        if options.has("genres") || options.has("genreids") {
            let mut wanted = options.ids("genreids");
            wanted.extend(options.list("genres").into_iter().map(genre_id));
            items.retain(|item| item.genres().iter().any(|g| wanted.contains(&genre_id(g))));
        }
        self.sort(&mut items);
        self.page(items.len(), items.iter().map(|item| self.json(item)))
    }

    fn sort(&self, items: &mut [Item<'_>]) {
        let keys = self.options.list("sortby");
        if keys.is_empty() {
            return;
        }
        let orders: Vec<bool> = self
            .options
            .list("sortorder")
            .into_iter()
            .map(|order| order.to_ascii_lowercase().starts_with("desc"))
            .collect();
        let shuffle = RandomState::new();
        items.sort_by(|a, b| {
            for (index, key) in keys.iter().enumerate() {
                let folded = |x: &str, y: &str| x.to_lowercase().cmp(&y.to_lowercase());
                let ordering = match key.to_ascii_lowercase().as_str() {
                    "sortname" | "name" => {
                        // Songs of one album stay in playing order.
                        folded(a.name(), b.name())
                    }
                    "album" => folded(a.album(), b.album()),
                    "albumartist" | "artist" => folded(a.album_artist(), b.album_artist()),
                    "productionyear" | "premieredate" => a.year().cmp(&b.year()),
                    "runtime" => a.duration_ms().cmp(&b.duration_ms()),
                    "parentindexnumber" => a.position().0.cmp(&b.position().0),
                    "indexnumber" => a.position().1.cmp(&b.position().1),
                    "random" => shuffle.hash_one(a.id()).cmp(&shuffle.hash_one(b.id())),
                    _ => Ordering::Equal,
                };
                let descending = orders.get(index).or(orders.last()).copied() == Some(true);
                let ordering = if descending {
                    ordering.reverse()
                } else {
                    ordering
                };
                if ordering.is_ne() {
                    return ordering;
                }
            }
            Ordering::Equal
        });
    }

    fn page(&self, total: usize, items: impl Iterator<Item = Value>) -> Reply {
        let start = self.options.number("startindex").unwrap_or(0);
        let limit = self.options.number("limit").unwrap_or(usize::MAX);
        let items: Vec<_> = items.skip(start).take(limit).collect();
        Reply::Json(json!({
            "Items": items,
            "TotalRecordCount": total,
            "StartIndex": start,
        }))
    }

    /// Newest albums. The scanner keeps no dates, so the folder's own date decides.
    fn latest(&self) -> Reply {
        let mut found: Vec<_> = albums(self.folders, self.parent_library())
            .map(|(folder, album)| {
                let added = album
                    .tracks
                    .first()
                    .and_then(|track| folder.file(&track.id))
                    .and_then(|file| file.metadata().ok()?.modified().ok());
                (added, folder, album)
            })
            .collect();
        found.sort_by(|a, b| b.0.cmp(&a.0));
        let limit = self.options.number("limit").unwrap_or(20);
        Reply::Json(
            found
                .iter()
                .take(limit)
                .map(|(_, folder, album)| self.json(&Item::Album(folder, album)))
                .collect(),
        )
    }

    fn artists(&self, own_albums: bool) -> Reply {
        let found = artists(self.folders, self.parent_library());
        self.finish(
            found
                .iter()
                .filter(|artist| !own_albums || artist.album_artist)
                .map(Item::Artist)
                .collect(),
        )
    }
    fn artist_by_name(&self, name: &str) -> Reply {
        artists(self.folders, None)
            .iter()
            .find(|artist| {
                artist.name.eq_ignore_ascii_case(name) || name == guid(artist_id(artist.name))
            })
            .map_or(Reply::Status(StatusCode::NOT_FOUND), |artist| {
                Reply::Json(self.json(&Item::Artist(artist)))
            })
    }
    fn genres(&self) -> Reply {
        let mut names = BTreeMap::new();
        for (_, album) in albums(self.folders, self.parent_library()) {
            for genre in album.tracks.iter().filter_map(|t| t.genre.as_deref()) {
                names.entry(genre.to_lowercase()).or_insert(genre);
            }
        }
        self.page(
            names.len(),
            names.values().map(|name| {
                self.base(
                    name,
                    genre_id(name),
                    json!({"Type": "MusicGenre", "IsFolder": true, "ImageTags": {}}),
                )
            }),
        )
    }
    fn library(&self, id: LibraryId) -> Reply {
        let Some(folder) = self.folders.iter().find(|folder| folder.library == id) else {
            return Reply::NotMusic;
        };
        let mut value = self.base(
            &folder.library_name,
            Uuid::nil(),
            json!({
                "Type": "CollectionFolder",
                "CollectionType": "music",
                "IsFolder": true,
                "ImageTags": {},
                "ChildCount": artists(self.folders, Some(id)).len(),
                "RecursiveItemCount": albums(self.folders, Some(id)).map(|(_, a)| a.tracks.len()).sum::<usize>(),
            }),
        );
        value["Id"] = json!(super::jellyfin_guid_string(id));
        Reply::Json(value)
    }

    fn one(&self, id: Uuid, view: View) -> Reply {
        let all_artists = artists(self.folders, None);
        let item = all_artists
            .iter()
            .find(|artist| artist_id(artist.name) == id)
            .map(Item::Artist)
            .or_else(|| {
                albums(self.folders, None).find_map(|(folder, album)| {
                    if album_id(album) == id {
                        return Some(Item::Album(folder, album));
                    }
                    album
                        .tracks
                        .iter()
                        .find(|track| track_id(track) == id)
                        .map(|track| Item::Song(folder, album, track))
                })
            });
        let Some(item) = item else {
            return Reply::Status(StatusCode::NOT_FOUND);
        };
        match (view, item) {
            (View::Detail, item) => {
                let mut value = self.json(&item);
                if let Item::Song(folder, _, track) = item {
                    value["MediaSources"] = json!([self.source(folder, track)]);
                    value["MediaStreams"] = json!([stream(track)]);
                }
                Reply::Json(value)
            }
            (View::Playback, Item::Song(folder, _, track)) => Reply::Json(json!({
                "MediaSources": [self.source(folder, track)],
                "PlaySessionId": guid(item_id("session", &Uuid::now_v7().to_string())),
                "ErrorCode": null,
            })),
            (View::File { attachment }, Item::Song(folder, _, track)) => {
                if attachment && !self.state.app.can_download_music(self.actor, folder.library) {
                    return Reply::Status(StatusCode::FORBIDDEN);
                }
                folder
                    .file(&track.id)
                    .map_or(Reply::Status(StatusCode::NOT_FOUND), |path| Reply::File {
                        path,
                        attachment,
                    })
            }
            (View::Lyrics, Item::Song(folder, _, track)) => {
                match folder.file(&track.id).and_then(|path| {
                    crate::lyrics_compat::track_lyrics(&path, track.lyrics.as_deref())
                }) {
                    Some(lyrics) => Reply::Json(lyrics),
                    None => Reply::Status(StatusCode::NOT_FOUND),
                }
            }
            (View::Images, item) => {
                Reply::Json(Value::Array(artwork(&item).map_or_else(Vec::new, |art| {
                    vec![json!({"ImageType": "Primary", "ImageIndex": null, "ImageTag": image_tag(art), "Size": 0})]
                })))
            }
            (View::Image(kind), item) => {
                let art = artwork(&item).filter(|_| kind.eq_ignore_ascii_case("Primary"));
                match art.and_then(|art| self.folders.iter().find_map(|folder| folder.artwork(art)))
                {
                    Some(MusicAsset::File(path)) => Reply::File { path, attachment: false },
                    Some(MusicAsset::Picture { mime, data }) => Reply::Picture { mime, data },
                    None => Reply::Status(StatusCode::NOT_FOUND),
                }
            }
            (View::Mix, item) => self.mix(&item),
            (View::Nothing, _) => self.page(0, std::iter::empty()),
            _ => Reply::Status(StatusCode::NOT_FOUND),
        }
    }

    /// The chosen song or album first, then a shuffle that prefers the same artist and genre.
    fn mix(&self, seed: &Item<'_>) -> Reply {
        let genres: HashSet<Uuid> = seed.genres().into_iter().map(genre_id).collect();
        let shuffle = RandomState::new();
        let mut songs: Vec<_> = albums(self.folders, None)
            .flat_map(|(folder, album)| {
                album
                    .tracks
                    .iter()
                    .map(move |track| Item::Song(folder, album, track))
            })
            .collect();
        songs.sort_by_cached_key(|song| {
            let group = if song.id() == seed.id() {
                0
            } else if song.genres().iter().any(|g| genres.contains(&genre_id(g))) {
                1
            } else if song
                .album_artist()
                .eq_ignore_ascii_case(seed.album_artist())
            {
                1
            } else {
                2
            };
            (group, shuffle.hash_one(song.id()))
        });
        songs.truncate(self.options.number("limit").unwrap_or(DEFAULT_MIX_LENGTH));
        Reply::Json(json!({
            "TotalRecordCount": songs.len(),
            "StartIndex": 0,
            "Items": songs.iter().map(|song| self.json(song)).collect::<Vec<_>>(),
        }))
    }

    fn base(&self, name: &str, id: Uuid, extra: Value) -> Value {
        let mut value =
            serde_json::to_value(BaseItemDtoDefaultFields::default()).unwrap_or_else(|_| json!({}));
        let id = guid(id);
        let common = json!({
            "Name": name,
            "SortName": name,
            "ServerId": self.server,
            "Id": id,
            "BackdropImageTags": [],
            "ProviderIds": {},
            "LocationType": "FileSystem",
            "UserData": {
                "PlaybackPositionTicks": 0,
                "PlayCount": 0,
                "IsFavorite": false,
                "Played": false,
                "Key": id,
                "ItemId": id,
            },
        });
        for fields in [common, extra] {
            if let (Some(value), Value::Object(fields)) = (value.as_object_mut(), fields) {
                value.extend(fields);
            }
        }
        value
    }

    fn json(&self, item: &Item<'_>) -> Value {
        let tag = artwork(item).map(image_tag);
        let images = tag
            .as_ref()
            .map_or_else(|| json!({}), |tag| json!({"Primary": tag}));
        let named = |name: &str| json!({"Name": name, "Id": guid(artist_id(name))});
        let genres = item.genres();
        let genre_items: Vec<_> = genres
            .iter()
            .map(|name| json!({"Name": name, "Id": guid(genre_id(name))}))
            .collect();
        let extra = match item {
            Item::Artist(artist) => json!({
                "Type": "MusicArtist",
                "IsFolder": true,
                "ImageTags": images,
                "AlbumCount": artist.albums,
                "SongCount": artist.songs,
                "ChildCount": artist.albums,
            }),
            Item::Album(folder, album) => json!({
                "Type": "MusicAlbum",
                "IsFolder": true,
                "ParentId": super::jellyfin_guid_string(folder.library),
                "ImageTags": images,
                "AlbumArtist": album.artist,
                "AlbumArtists": [named(&album.artist)],
                "Artists": [album.artist],
                "ArtistItems": [named(&album.artist)],
                "ProductionYear": item.year(),
                "Genres": genres,
                "GenreItems": genre_items,
                "ChildCount": album.tracks.len(),
                "SongCount": album.tracks.len(),
                "RunTimeTicks": item.duration_ms() * TICKS_PER_MS,
                "CumulativeRunTimeTicks": item.duration_ms() * TICKS_PER_MS,
            }),
            Item::Song(folder, album, track) => json!({
                "Type": "Audio",
                "MediaType": "Audio",
                "IsFolder": false,
                "ParentId": guid(album_id(album)),
                "ImageTags": images,
                "Album": album.title,
                "AlbumId": guid(album_id(album)),
                "AlbumPrimaryImageTag": tag,
                "AlbumArtist": album.artist,
                "AlbumArtists": [named(&album.artist)],
                "Artists": [track.artist],
                "ArtistItems": [named(&track.artist)],
                "ProductionYear": track.year,
                "Genres": genres,
                "GenreItems": genre_items,
                "IndexNumber": (track.number > 0).then_some(track.number),
                "ParentIndexNumber": track.disc,
                "RunTimeTicks": track.duration_ms.map(|ms| ms * TICKS_PER_MS),
                "Container": track.format.to_lowercase(),
                "HasLyrics": track.lyrics.is_some(),
                "CanDownload": self.state.app.can_download_music(self.actor, folder.library),
                "MediaSourceCount": 1,
            }),
        };
        let mut value = self.base(item.name(), item.id(), extra);
        // Offline copies are planned from the file details in the list.
        if let Item::Song(folder, _, track) = item
            && self
                .options
                .list("fields")
                .iter()
                .any(|field| field.eq_ignore_ascii_case("MediaSources"))
        {
            value["MediaSources"] = json!([self.source(folder, track)]);
        }
        value
    }

    fn source(&self, folder: &MusicFolder, track: &Track) -> Value {
        let size = folder
            .file(&track.id)
            .and_then(|path| path.metadata().ok())
            .map(|metadata| metadata.len());
        let id = guid(track_id(track));
        json!({
            "Protocol": "File",
            "Id": id,
            "Type": "Default",
            "Name": track.title,
            "Container": track.format.to_lowercase(),
            "Size": size.filter(|_| self.state.app.may_see_file_locations(self.actor)),
            "ETag": image_tag(&format!("{}{size:?}", track.id)),
            "IsRemote": false,
            "RunTimeTicks": track.duration_ms.map(|ms| ms * TICKS_PER_MS),
            "Bitrate": track.bitrate_kbps.map(|kbps| u64::from(kbps) * 1000),
            "SupportsDirectPlay": true,
            "SupportsDirectStream": true,
            "SupportsTranscoding": false,
            "ReadAtNativeFramerate": false,
            "IgnoreDts": false,
            "IgnoreIndex": false,
            "GenPtsInput": false,
            "IsInfiniteStream": false,
            "RequiresOpening": false,
            "RequiresClosing": false,
            "RequiresLooping": false,
            "SupportsProbing": true,
            "MediaStreams": [stream(track)],
            "MediaAttachments": [],
            "Formats": [],
            "RequiredHttpHeaders": {},
            "DefaultAudioStreamIndex": 0,
            "HasSegments": false,
        })
    }
}

fn artwork<'a>(item: &Item<'a>) -> Option<&'a str> {
    match item {
        Item::Artist(artist) => artist.artwork,
        Item::Album(_, album) | Item::Song(_, album, _) => album.artwork_url.as_deref(),
    }
}
fn stream(track: &Track) -> Value {
    let codec = match track.format.to_ascii_lowercase().as_str() {
        "m4a" | "mp4a" | "aac" => "aac".to_owned(),
        "ogg" => "vorbis".to_owned(),
        "wav" => "pcm_s16le".to_owned(),
        "aif" | "aiff" => "pcm_s16be".to_owned(),
        other => other.to_owned(),
    };
    json!({
        "Type": "Audio",
        "Index": 0,
        "Codec": codec,
        "Channels": track.channels,
        "SampleRate": track.sample_rate,
        "BitRate": track.bitrate_kbps.map(|kbps| u64::from(kbps) * 1000),
        "IsDefault": true,
        "IsForced": false,
        "IsExternal": false,
        "IsInterlaced": false,
        "IsTextSubtitleStream": false,
        "SupportsExternalStream": false,
        "DisplayTitle": codec.to_uppercase(),
    })
}
fn audio_mime(path: &std::path::Path) -> Option<&'static str> {
    Some(
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "flac" => "audio/flac",
            "mp3" => "audio/mpeg",
            "m4a" | "mp4a" => "audio/mp4",
            "aac" => "audio/aac",
            "ogg" | "opus" => "audio/ogg",
            "wav" => "audio/wav",
            "aif" | "aiff" => "audio/aiff",
            _ => return None,
        },
    )
}

/// Artists, albums and songs this account can see, for the server's item totals.
pub(super) fn totals(state: &ApiState, actor: &ActorContext) -> (u64, u64, u64) {
    let folders = state.app.music_folders(actor).unwrap_or_else(|error| {
        warn!(%error, "failed to count music for jellyfin-compatible items");
        Vec::new()
    });
    let songs = albums(&folders, None).map(|(_, album)| album.tracks.len());
    (
        artists(&folders, None).len() as u64,
        albums(&folders, None).count() as u64,
        songs.sum::<usize>() as u64,
    )
}
