use axum::Json;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use std::net::SocketAddr;

use crate::schema::ApiState;

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AvailableLibraryOptionsQuery {
    #[serde(default, alias = "LibraryContentType")]
    library_content_type: Option<String>,
    #[serde(default, alias = "IsNewLibrary")]
    is_new_library: Option<bool>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct LibraryAvailableOptionsResponse {
    metadata_savers: Vec<LibraryOptionInfoResponse>,
    metadata_readers: Vec<LibraryOptionInfoResponse>,
    subtitle_fetchers: Vec<LibraryOptionInfoResponse>,
    lyric_fetchers: Vec<LibraryOptionInfoResponse>,
    media_segment_providers: Vec<LibraryOptionInfoResponse>,
    type_options: Vec<LibraryTypeOptionsResponse>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct LibraryOptionInfoResponse {
    name: String,
    default_enabled: bool,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct LibraryTypeOptionsResponse {
    #[serde(rename = "Type")]
    item_type: &'static str,
    metadata_fetchers: Vec<LibraryOptionInfoResponse>,
    image_fetchers: Vec<LibraryOptionInfoResponse>,
    similar_item_providers: Vec<LibraryOptionInfoResponse>,
    supported_image_types: Vec<&'static str>,
    default_image_options: Vec<ImageOptionResponse>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct ImageOptionResponse {
    #[serde(rename = "Type")]
    image_type: &'static str,
    limit: u32,
    min_width: u32,
}

pub(crate) async fn available_library_options_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<AvailableLibraryOptionsQuery>,
) -> Response {
    let _actor = match super::first_setup_or_authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let _is_new_library = query.is_new_library.unwrap_or(false);
    let collection_type =
        match available_options_collection_type(query.library_content_type.as_deref()) {
            Ok(collection_type) => collection_type,
            Err(response) => return response,
        };
    let type_options = representative_item_types(collection_type)
        .into_iter()
        .map(|item_type| LibraryTypeOptionsResponse {
            item_type,
            metadata_fetchers: Vec::new(),
            image_fetchers: Vec::new(),
            similar_item_providers: Vec::new(),
            supported_image_types: supported_image_types(item_type),
            default_image_options: default_image_options(item_type),
        })
        .collect();

    Json(LibraryAvailableOptionsResponse {
        metadata_savers: Vec::new(),
        metadata_readers: Vec::new(),
        subtitle_fetchers: Vec::new(),
        lyric_fetchers: Vec::new(),
        media_segment_providers: Vec::new(),
        type_options,
    })
    .into_response()
}

fn default_image_options(item_type: &str) -> Vec<ImageOptionResponse> {
    match item_type {
        "Movie" | "MusicVideo" => vec![
            image_option("Backdrop", 1, 1280),
            image_option("Art", 0, 0),
            image_option("Disc", 0, 0),
            image_option("Primary", 1, 0),
            image_option("Banner", 0, 0),
            image_option("Thumb", 1, 0),
            image_option("Logo", 1, 0),
        ],
        "Series" => vec![
            image_option("Backdrop", 1, 1280),
            image_option("Art", 0, 0),
            image_option("Primary", 1, 0),
            image_option("Banner", 1, 0),
            image_option("Thumb", 1, 0),
            image_option("Logo", 1, 0),
        ],
        "MusicAlbum" => vec![
            image_option("Backdrop", 0, 1280),
            image_option("Disc", 0, 0),
        ],
        "MusicArtist" => vec![
            image_option("Backdrop", 1, 1280),
            image_option("Banner", 0, 0),
            image_option("Art", 0, 0),
            image_option("Logo", 1, 0),
        ],
        "BoxSet" => vec![
            image_option("Backdrop", 1, 1280),
            image_option("Primary", 1, 0),
            image_option("Thumb", 1, 0),
            image_option("Logo", 1, 0),
            image_option("Art", 0, 0),
            image_option("Disc", 0, 0),
            image_option("Banner", 0, 0),
        ],
        "Season" => vec![
            image_option("Backdrop", 0, 1280),
            image_option("Primary", 1, 0),
            image_option("Banner", 0, 0),
            image_option("Thumb", 0, 0),
        ],
        "Episode" => vec![
            image_option("Backdrop", 0, 1280),
            image_option("Primary", 1, 0),
        ],
        _ => Vec::new(),
    }
}

fn supported_image_types(item_type: &str) -> Vec<&'static str> {
    match item_type {
        "Movie" => vec!["Primary", "Backdrop", "Logo", "Thumb"],
        "Series" => vec!["Primary", "Backdrop", "Logo", "Thumb"],
        "Season" | "Episode" => vec!["Primary"],
        "BoxSet" => vec!["Primary", "Backdrop", "Thumb"],
        "MusicArtist" => vec!["Primary", "Logo", "Banner", "Backdrop"],
        "MusicAlbum" => vec!["Primary", "Disc"],
        "Audio" | "Book" | "AudioBook" => vec!["Primary"],
        "MusicVideo" | "Video" => vec!["Primary", "Backdrop", "Logo"],
        _ => Vec::new(),
    }
}

fn image_option(image_type: &'static str, limit: u32, min_width: u32) -> ImageOptionResponse {
    ImageOptionResponse {
        image_type,
        limit,
        min_width,
    }
}

fn representative_item_types(collection_type: Option<&'static str>) -> Vec<&'static str> {
    match collection_type {
        Some("boxsets") => vec!["BoxSet"],
        Some("playlists") => vec!["Playlist"],
        Some("movies") => vec!["Movie"],
        Some("tvshows") => vec!["Series", "Season", "Episode"],
        Some("books") => vec!["Book", "AudioBook"],
        Some("music") => vec!["MusicArtist", "MusicAlbum", "Audio", "MusicVideo"],
        Some("homevideos" | "photos") => vec!["Video", "Photo"],
        Some("musicvideos") => vec!["MusicVideo"],
        Some("youtube") => vec!["Video"],
        _ => vec!["Series", "Season", "Episode", "Movie"],
    }
}

fn available_options_collection_type(
    value: Option<&str>,
) -> std::result::Result<Option<&'static str>, Response> {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let value = match value.to_ascii_lowercase().as_str() {
        "0" | "unknown" => "unknown",
        "youtube" => "youtube",
        "1" | "movies" => "movies",
        "2" | "tvshows" => "tvshows",
        "3" | "music" => "music",
        "4" | "musicvideos" => "musicvideos",
        "5" | "trailers" => "trailers",
        "6" | "homevideos" => "homevideos",
        "7" | "boxsets" => "boxsets",
        "8" | "books" => "books",
        "9" | "photos" => "photos",
        "10" | "livetv" => "livetv",
        "11" | "playlists" => "playlists",
        "12" | "folders" => "folders",
        "101" | "tvshowseries" => "tvshowseries",
        "102" | "tvgenres" => "tvgenres",
        "103" | "tvgenre" => "tvgenre",
        "104" | "tvlatest" => "tvlatest",
        "105" | "tvnextup" => "tvnextup",
        "106" | "tvresume" => "tvresume",
        "107" | "tvfavoriteseries" => "tvfavoriteseries",
        "108" | "tvfavoriteepisodes" => "tvfavoriteepisodes",
        "109" | "movielatest" => "movielatest",
        "110" | "movieresume" => "movieresume",
        "111" | "moviemovies" => "moviemovies",
        "112" | "moviecollection" => "moviecollection",
        "113" | "moviefavorites" => "moviefavorites",
        "114" | "moviegenres" => "moviegenres",
        "115" | "moviegenre" => "moviegenre",
        _ => return Err(StatusCode::BAD_REQUEST.into_response()),
    };
    Ok(Some(value))
}
