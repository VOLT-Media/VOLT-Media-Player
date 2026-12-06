use serde_json::{Value, json};
use volt_client_core::library::player_projection::{
    PlayerHomeSnapshot, PlayerLibraryKindSnapshot, PlayerLibraryPageSnapshot,
    PlayerSearchResultsSnapshot, PlayerSeasonDetailSnapshot, PlayerTitleDetailSnapshot,
    PlayerTitleKindSnapshot,
};

fn library_json() -> Value {
    json!({
        "id": "library-1",
        "name": "Movies",
        "slug": "movies",
        "kind": "MOVIES"
    })
}

fn artwork_json(item_kind: &str, item_id: &str) -> Value {
    json!({
        "itemKind": item_kind,
        "itemId": item_id,
        "libraryRootId": "root-1",
        "imageType": "primary",
        "status": "AVAILABLE",
        "source": "REMOTE",
        "url": "https://images.example.test/poster.jpg",
        "contentType": "image/jpeg",
        "contentLengthBytes": 1234
    })
}

fn user_data_json(item_ref: &str, item_kind: &str, item_id: &str) -> Value {
    json!({
        "itemRef": item_ref,
        "itemKind": item_kind,
        "itemId": item_id,
        "isFavorite": true,
        "personalRating": 8.5,
        "played": false,
        "playCount": 0,
        "lastPlayedAtMs": null,
        "updatedAtMs": 2000
    })
}

fn bookmark_json() -> Value {
    json!({
        "itemKind": "MOVIE",
        "itemId": "movie-1",
        "positionMs": 3000,
        "runtimeMs": 90000,
        "updatedAtMs": 2500,
        "resumable": true
    })
}

fn resume_entry_json() -> Value {
    json!({
        "playableRef": "movie:movie-1",
        "itemKind": "MOVIE",
        "itemId": "movie-1",
        "libraryId": "library-1",
        "librarySlug": "movies",
        "titleSlug": "arrival",
        "seasonSlug": null,
        "title": "Arrival",
        "playableTitle": "Arrival",
        "subtitle": "2016",
        "posterUrl": "https://images.example.test/poster.jpg",
        "primaryArtwork": artwork_json("MOVIE", "movie-1"),
        "userData": user_data_json("movie:movie-1", "movie", "movie-1"),
        "positionMs": 3000,
        "runtimeMs": 90000,
        "updatedAtMs": 2500,
        "resumable": true
    })
}

fn next_up_entry_json() -> Value {
    json!({
        "playableRef": "episode:episode-2",
        "itemKind": "EPISODE",
        "itemId": "episode-2",
        "libraryId": "library-2",
        "librarySlug": "series",
        "titleSlug": "the-expanse",
        "seasonSlug": "season-1",
        "title": "The Expanse",
        "playableTitle": "The Big Empty",
        "subtitle": "S1 E2",
        "posterUrl": "https://images.example.test/episode.jpg",
        "primaryArtwork": artwork_json("EPISODE", "episode-2"),
        "userData": user_data_json("episode:episode-2", "episode", "episode-2"),
        "runtimeMs": 2700000
    })
}

fn title_card_json() -> Value {
    json!({
        "titleRef": "movie:movie-1",
        "titleId": "movie-1",
        "kind": "MOVIE",
        "title": "Arrival",
        "titleSlug": "arrival",
        "playableRef": "movie:movie-1",
        "runtimeMs": 90000,
        "bookmark": bookmark_json(),
        "resumeEntry": resume_entry_json(),
        "nextUpEntry": null,
        "summary": "A linguist meets visitors.",
        "subtitle": "2016",
        "posterUrl": "https://images.example.test/poster.jpg",
        "primaryArtwork": artwork_json("MOVIE", "movie-1"),
        "userData": user_data_json("movie:movie-1", "movie", "movie-1")
    })
}

#[test]
fn player_home_snapshot_decodes_artwork_and_user_state() {
    let data = json!({
        "playerHome": {
            "libraries": [library_json()],
            "continueWatching": [resume_entry_json()],
            "nextUp": [next_up_entry_json()],
            "recentRails": [{
                "library": library_json(),
                "items": [title_card_json()]
            }]
        }
    });

    let home = PlayerHomeSnapshot::from_graphql_data(&data).expect("player home should decode");

    assert_eq!(home.libraries[0].kind, PlayerLibraryKindSnapshot::Movies);
    assert_eq!(
        home.continue_watching[0]
            .primary_artwork
            .as_ref()
            .expect("resume artwork")
            .content_length_bytes,
        Some(1234)
    );
    assert_eq!(
        home.recent_rails[0].items[0].kind,
        PlayerTitleKindSnapshot::Movie
    );
}

#[test]
fn player_browse_snapshots_decode_graphql_response_roots() {
    let data = json!({
        "playerLibrary": {
            "library": library_json(),
            "totalCount": 1,
            "items": [title_card_json()]
        },
        "playerSearch": {
            "query": "arr",
            "totalCount": 1,
            "libraries": [{
                "library": library_json(),
                "totalCount": 1,
                "items": [title_card_json()]
            }]
        },
        "playerTitle": {
            "library": library_json(),
            "titleRef": "series:series-1",
            "titleId": "series-1",
            "kind": "SERIES",
            "title": "The Expanse",
            "titleSlug": "the-expanse",
            "playableRef": null,
            "runtimeMs": null,
            "summary": "A crew finds trouble.",
            "subtitle": null,
            "posterUrl": "https://images.example.test/series.jpg",
            "primaryArtwork": artwork_json("SERIES", "series-1"),
            "userData": user_data_json("series:series-1", "series", "series-1"),
            "metadataComplete": true,
            "bookmark": null,
            "resumeEntry": resume_entry_json(),
            "nextUpEntry": next_up_entry_json(),
            "seasons": [{
                "seasonId": "season-1",
                "seasonSlug": "season-1",
                "seasonNumber": 1,
                "title": "Season 1",
                "episodeCount": 10
            }]
        },
        "playerSeason": {
            "library": library_json(),
            "titleRef": "series:series-1",
            "titleId": "series-1",
            "title": "The Expanse",
            "titleSlug": "the-expanse",
            "summary": "A crew finds trouble.",
            "posterUrl": "https://images.example.test/season.jpg",
            "primaryArtwork": artwork_json("SEASON", "season-1"),
            "seasonId": "season-1",
            "seasonSlug": "season-1",
            "seasonNumber": 1,
            "seasonTitle": "Season 1",
            "resumeEntry": resume_entry_json(),
            "nextUpEntry": next_up_entry_json(),
            "episodes": [{
                "episodeId": "episode-1",
                "playableRef": "episode:episode-1",
                "title": "Dulcinea",
                "episodeNumber": 1,
                "summary": "The first episode.",
                "runtimeMs": 2700000,
                "bookmark": bookmark_json(),
                "userData": user_data_json("episode:episode-1", "episode", "episode-1"),
                "primaryArtwork": artwork_json("EPISODE", "episode-1")
            }]
        }
    });

    let library_page =
        PlayerLibraryPageSnapshot::from_graphql_data(&data).expect("library page should decode");
    let search =
        PlayerSearchResultsSnapshot::from_graphql_data(&data).expect("search should decode");
    let title = PlayerTitleDetailSnapshot::from_graphql_data(&data).expect("title should decode");
    let season =
        PlayerSeasonDetailSnapshot::from_graphql_data(&data).expect("season should decode");

    assert_eq!(
        library_page.items[0]
            .primary_artwork
            .as_ref()
            .expect("title card artwork")
            .content_type
            .as_deref(),
        Some("image/jpeg")
    );
    assert_eq!(search.libraries[0].total_count, 1);
    assert_eq!(title.seasons[0].episode_count, 10);
    assert_eq!(
        season.episodes[0]
            .primary_artwork
            .as_ref()
            .expect("episode artwork")
            .item_id,
        "episode-1"
    );
}

#[test]
fn player_surface_decoder_rejects_missing_response_root() {
    let err = PlayerHomeSnapshot::from_graphql_data(&json!({}))
        .expect_err("missing playerHome should fail");

    assert_eq!(
        err.to_string(),
        "GraphQL response did not include playerHome"
    );
}
