use serde_json::{Value, json};
use volt_client_core::playback::projection::PlaybackItemKindSnapshot;
use volt_client_core::playback::watch_projection::PlayableForWatchSnapshot;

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

#[test]
fn playable_for_watch_snapshot_decodes_watch_surface_context() {
    let data = json!({
        "playableForWatch": {
            "playableRef": "movie:movie-1",
            "itemKind": "MOVIE",
            "itemId": "movie-1",
            "mediaId": "media-1",
            "library": library_json(),
            "titleRef": "movie:movie-1",
            "titleId": "movie-1",
            "title": "Arrival",
            "titleSlug": "arrival",
            "seasonSlug": null,
            "displayTitle": "Arrival",
            "subtitle": "2016",
            "summary": "A linguist meets visitors.",
            "posterUrl": "https://images.example.test/poster.jpg",
            "primaryArtwork": artwork_json("MOVIE", "movie-1"),
            "userData": user_data_json("movie:movie-1", "movie", "movie-1"),
            "runtimeMs": 90000,
            "chapters": [{
                "title": "First contact",
                "startPositionMs": 0,
                "endPositionMs": 12000
            }],
            "nextUpEntry": next_up_entry_json(),
            "previousPlayable": {
                "playableRef": "movie:movie-0",
                "itemKind": "MOVIE",
                "itemId": "movie-0"
            },
            "nextPlayable": {
                "playableRef": "movie:movie-2",
                "itemKind": "MOVIE",
                "itemId": "movie-2"
            },
            "previousPlayableRef": "movie:movie-0",
            "nextPlayableRef": "movie:movie-2",
            "bookmark": {
                "itemKind": "MOVIE",
                "itemId": "movie-1",
                "positionMs": 3000,
                "runtimeMs": 90000,
                "updatedAtMs": 2500,
                "resumable": true
            }
        }
    });

    let playable =
        PlayableForWatchSnapshot::from_graphql_data(&data).expect("watch surface should decode");

    assert_eq!(playable.item_kind, PlaybackItemKindSnapshot::Movie);
    assert_eq!(playable.chapters[0].title.as_deref(), Some("First contact"));
    assert_eq!(
        playable
            .primary_artwork
            .as_ref()
            .expect("watch artwork")
            .content_length_bytes,
        Some(1234)
    );
    assert_eq!(
        playable
            .next_up_entry
            .as_ref()
            .expect("next up entry")
            .item_id,
        "episode-2"
    );
    assert_eq!(
        playable.bookmark.as_ref().expect("bookmark").position_ms,
        3000
    );
    assert_eq!(
        playable
            .next_playable
            .as_ref()
            .expect("next playable")
            .playable_ref,
        "movie:movie-2"
    );
}

#[test]
fn playable_for_watch_snapshot_rejects_missing_response_root() {
    let err = PlayableForWatchSnapshot::from_graphql_data(&json!({}))
        .expect_err("missing playableForWatch should fail");

    assert_eq!(
        err.to_string(),
        "GraphQL response did not include playableForWatch"
    );
}

#[test]
fn playable_for_watch_graphql_value_rejects_null_response_root() {
    let err = PlayableForWatchSnapshot::graphql_value(&json!({ "playableForWatch": null }))
        .expect_err("null playableForWatch should fail");

    assert_eq!(
        err.to_string(),
        "GraphQL response did not include playableForWatch"
    );
}
