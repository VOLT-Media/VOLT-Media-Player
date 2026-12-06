use volt_client_core::playlists::projection::{
    AddPlaylistItemsSnapshot, CreatePlaylistSnapshot, MovePlaylistItemSnapshot,
    PlaylistEventHistoryBatch, PlaylistEventKindSnapshot, PlaylistEventSnapshot,
    PlaylistItemSnapshot, PlaylistProjectionState, PlaylistQuerySnapshot, PlaylistShareSnapshot,
    PlaylistSnapshot, PlaylistsQuerySnapshot, RemovePlaylistItemsSnapshot,
    RemovePlaylistShareSnapshot, UpdatePlaylistShareSnapshot, UpdatePlaylistSnapshot,
};

fn playlist_item(id: &str, item_id: &str, position: u32) -> PlaylistItemSnapshot {
    PlaylistItemSnapshot {
        id: id.to_string(),
        item_id: item_id.to_string(),
        position,
        added_by_user_id: "user-1".to_string(),
        added_at_ms: 1_500 + u64::from(position),
        playable: None,
    }
}

fn share(user_id: &str, can_edit: bool) -> PlaylistShareSnapshot {
    PlaylistShareSnapshot {
        user_id: user_id.to_string(),
        can_edit,
    }
}

fn playlist(
    id: &str,
    name: &str,
    item_ids: Vec<&str>,
    shares: Vec<PlaylistShareSnapshot>,
) -> PlaylistSnapshot {
    let items = item_ids
        .iter()
        .enumerate()
        .map(|(index, item_id)| {
            playlist_item(&format!("entry-{}", index + 1), item_id, index as u32)
        })
        .collect();

    PlaylistSnapshot {
        id: id.to_string(),
        name: name.to_string(),
        owner_user_id: "user-1".to_string(),
        media_type: Some("Video".to_string()),
        open_access: false,
        created_at_ms: 1_000,
        updated_at_ms: 2_000,
        item_ids: item_ids.into_iter().map(str::to_string).collect(),
        items,
        shares,
    }
}

fn event(
    sequence: u64,
    event_kind: PlaylistEventKindSnapshot,
    playlist: PlaylistSnapshot,
) -> PlaylistEventSnapshot {
    PlaylistEventSnapshot {
        sequence,
        occurred_at_ms: sequence * 100,
        event_kind,
        playlist,
    }
}

#[test]
fn playlist_projection_can_bootstrap_from_current_playlists() {
    let mut projection = PlaylistProjectionState::default();

    projection.replace_playlists([
        playlist("playlist-1", "Queue", vec!["movie-1"], vec![]),
        playlist(
            "playlist-2",
            "Weekend",
            vec!["movie-2", "episode-1"],
            vec![share("user-2", true)],
        ),
    ]);

    assert_eq!(projection.len(), 2);
    assert_eq!(
        projection
            .get("playlist-2")
            .expect("projected playlist")
            .playlist
            .item_ids,
        vec!["movie-2", "episode-1"]
    );
}

#[test]
fn playlist_projection_applies_created_events() {
    let mut projection = PlaylistProjectionState::default();

    assert!(projection.apply_event(event(
        1,
        PlaylistEventKindSnapshot::Created,
        playlist("playlist-1", "Queue", vec!["movie-1"], vec![]),
    )));

    let projected = projection.get("playlist-1").expect("projected playlist");
    assert_eq!(projected.sequence, 1);
    assert_eq!(projected.playlist.name, "Queue");
    assert_eq!(projection.latest_sequence(), Some(1));
}

#[test]
fn playlist_projection_applies_updated_events() {
    let mut projection = PlaylistProjectionState::default();
    projection.replace_playlist(playlist("playlist-1", "Queue", vec!["movie-1"], vec![]));

    assert!(projection.apply_event(event(
        2,
        PlaylistEventKindSnapshot::Updated,
        playlist("playlist-1", "Renamed Queue", vec!["movie-1"], vec![]),
    )));

    let projected = projection.get("playlist-1").expect("projected playlist");
    assert_eq!(projected.sequence, 2);
    assert_eq!(projected.playlist.name, "Renamed Queue");
}

#[test]
fn playlist_projection_applies_items_updated_events() {
    let mut projection = PlaylistProjectionState::default();
    projection.replace_playlist(playlist("playlist-1", "Queue", vec!["movie-1"], vec![]));

    assert!(projection.apply_event(event(
        3,
        PlaylistEventKindSnapshot::ItemsUpdated,
        playlist("playlist-1", "Queue", vec!["movie-1", "episode-1"], vec![],),
    )));

    let projected = projection.get("playlist-1").expect("projected playlist");
    assert_eq!(projected.sequence, 3);
    assert_eq!(projected.playlist.items[1].item_id, "episode-1");
}

#[test]
fn playlist_projection_applies_sharing_updated_events() {
    let mut projection = PlaylistProjectionState::default();
    projection.replace_playlist(playlist("playlist-1", "Queue", vec!["movie-1"], vec![]));

    assert!(projection.apply_event(event(
        4,
        PlaylistEventKindSnapshot::SharingUpdated,
        playlist(
            "playlist-1",
            "Queue",
            vec!["movie-1"],
            vec![share("user-2", true)],
        ),
    )));

    let projected = projection.get("playlist-1").expect("projected playlist");
    assert_eq!(projected.sequence, 4);
    assert_eq!(projected.playlist.shares[0].user_id, "user-2");
    assert!(projected.playlist.shares[0].can_edit);
}

#[test]
fn playlist_projection_ignores_stale_events_for_existing_playlists() {
    let mut projection = PlaylistProjectionState::default();

    assert!(projection.apply_event(event(
        6,
        PlaylistEventKindSnapshot::ItemsUpdated,
        playlist("playlist-1", "Queue", vec!["movie-1", "movie-2"], vec![]),
    )));
    assert!(!projection.apply_event(event(
        5,
        PlaylistEventKindSnapshot::Updated,
        playlist("playlist-1", "Old Queue", vec!["movie-1"], vec![]),
    )));

    let projected = projection.get("playlist-1").expect("projected playlist");
    assert_eq!(projected.sequence, 6);
    assert_eq!(projected.playlist.name, "Queue");
    assert_eq!(projection.latest_sequence(), Some(6));
}

#[test]
fn playlist_event_history_batch_decodes_graphql_history() {
    let data = serde_json::json!({
        "playlistEventHistory": [{
            "sequence": 7,
            "occurredAtMs": 700,
            "eventKind": "ITEMS_UPDATED",
            "playlist": {
                "id": "playlist-1",
                "name": "Queue",
                "ownerUserId": "user-1",
                "mediaType": "Video",
                "openAccess": false,
                "createdAtMs": 1000,
                "updatedAtMs": 2000,
                "itemIds": ["movie-1", "episode-1"],
                "items": [{
                    "id": "entry-1",
                    "itemId": "movie-1",
                    "position": 0,
                    "addedByUserId": "user-1",
                    "addedAtMs": 1500
                }, {
                    "id": "entry-2",
                    "itemId": "episode-1",
                    "position": 1,
                    "addedByUserId": "user-1",
                    "addedAtMs": 1501
                }],
                "shares": [{
                    "userId": "user-2",
                    "canEdit": true
                }]
            }
        }]
    });

    let (_, events) = PlaylistEventHistoryBatch::from_graphql_data(&data)
        .expect("history should decode")
        .into_parts();

    assert_eq!(events[0].sequence, 7);
    assert_eq!(
        events[0].event_kind,
        PlaylistEventKindSnapshot::ItemsUpdated
    );
    assert_eq!(events[0].playlist.items[1].item_id, "episode-1");
    assert!(events[0].playlist.items[1].playable.is_none());
    assert!(events[0].playlist.shares[0].can_edit);
}

#[test]
fn playlist_event_history_batch_decodes_resolved_playable_entries() {
    let data = serde_json::from_str::<serde_json::Value>(
        r#"
        {
          "playlistEventHistory": [{
            "sequence": 9,
            "occurredAtMs": 900,
            "eventKind": "ITEMS_UPDATED",
            "playlist": {
              "id": "playlist-1",
              "name": "Queue",
              "ownerUserId": "user-1",
              "mediaType": "Video",
              "openAccess": false,
              "createdAtMs": 1000,
              "updatedAtMs": 2000,
              "itemIds": ["movie:movie-1"],
              "items": [{
                "id": "entry-1",
                "itemId": "movie:movie-1",
                "position": 0,
                "addedByUserId": "user-1",
                "addedAtMs": 1500,
                "playable": {
                  "playableRef": "movie:movie-1",
                  "itemKind": "MOVIE",
                  "itemId": "movie-1",
                  "mediaId": "movie-1",
                  "titleRef": "movie:movie-1",
                  "titleId": "movie-1",
                  "title": "Arrival",
                  "titleSlug": "arrival",
                  "seasonSlug": null,
                  "displayTitle": "Arrival",
                  "subtitle": "2016",
                  "summary": "An enriched movie summary.",
                  "posterUrl": "https://images.example.test/poster.jpg",
                  "userData": {
                    "itemRef": "movie:movie-1",
                    "itemKind": "movie",
                    "itemId": "movie-1",
                    "isFavorite": true,
                    "personalRating": 8.5,
                    "played": false,
                    "playCount": 0,
                    "lastPlayedAtMs": null,
                    "updatedAtMs": 2000
                  },
                  "runtimeMs": 90000,
                  "primaryArtwork": {
                    "itemKind": "MOVIE",
                    "itemId": "movie-1",
                    "libraryRootId": "root-1",
                    "imageType": "primary",
                    "status": "AVAILABLE",
                    "source": "REMOTE",
                    "url": "https://images.example.test/poster.jpg",
                    "contentType": null,
                    "contentLengthBytes": null
                  }
                }
              }],
              "shares": []
            }
          }]
        }
        "#,
    )
    .expect("valid playlist history fixture");

    let (_, events) = PlaylistEventHistoryBatch::from_graphql_data(&data)
        .expect("history should decode")
        .into_parts();

    let playable = events[0].playlist.items[0]
        .playable
        .as_ref()
        .expect("resolved playlist playable");
    assert_eq!(playable.display_title, "Arrival");
    assert_eq!(
        playable
            .primary_artwork
            .as_ref()
            .expect("playlist artwork")
            .url
            .as_deref(),
        Some("https://images.example.test/poster.jpg")
    );
}

#[test]
fn playlist_event_history_batch_decodes_open_access_playlist_history() {
    let data = serde_json::json!({
        "playlistEventHistory": [{
            "sequence": 8,
            "occurredAtMs": 800,
            "eventKind": "SHARING_UPDATED",
            "playlist": {
                "id": "playlist-2",
                "name": "Shared",
                "ownerUserId": "user-1",
                "mediaType": null,
                "openAccess": true,
                "createdAtMs": 1000,
                "updatedAtMs": 3000,
                "itemIds": [],
                "items": [],
                "shares": []
            }
        }]
    });

    let (_, events) = PlaylistEventHistoryBatch::from_graphql_data(&data)
        .expect("history should decode")
        .into_parts();

    assert_eq!(
        events[0].event_kind,
        PlaylistEventKindSnapshot::SharingUpdated
    );
    assert!(events[0].playlist.open_access);
    assert!(events[0].playlist.media_type.is_none());
}

#[test]
fn playlist_event_history_batch_rejects_missing_field() {
    let error = PlaylistEventHistoryBatch::from_graphql_data(&serde_json::json!({}))
        .expect_err("missing history field should fail");

    assert_eq!(
        error.to_string(),
        "GraphQL playlistEventHistory response did not include playlistEventHistory"
    );
}

#[test]
fn playlist_query_snapshot_decodes_nullable_graphql_playlist() {
    let snapshot = PlaylistQuerySnapshot::from_graphql_data(&serde_json::json!({
        "playlist": null
    }))
    .expect("nullable playlist should decode");

    assert!(snapshot.playlist.is_none());
}

#[test]
fn playlist_query_snapshot_decodes_graphql_playlist() {
    let snapshot = PlaylistQuerySnapshot::from_graphql_data(&serde_json::json!({
        "playlist": playlist_json("playlist-1", "Queue", ["movie:arrival"], [])
    }))
    .expect("playlist should decode");

    assert_eq!(
        snapshot.playlist.expect("playlist").item_ids,
        vec!["movie:arrival"]
    );
}

#[test]
fn playlists_query_snapshot_decodes_graphql_playlist_list() {
    let snapshot = PlaylistsQuerySnapshot::from_graphql_data(&serde_json::json!({
        "playlists": [
            playlist_json("playlist-1", "Queue", ["movie:arrival"], []),
            playlist_json("playlist-2", "Weekend", ["episode:pilot"], ["user-2"])
        ]
    }))
    .expect("playlists should decode");

    assert_eq!(snapshot.playlists.len(), 2);
}

#[test]
fn create_playlist_snapshot_decodes_graphql_mutation_payload() {
    let snapshot = CreatePlaylistSnapshot::from_graphql_data(&serde_json::json!({
        "createPlaylist": playlist_json("playlist-1", "Queue", ["movie:arrival"], [])
    }))
    .expect("createPlaylist should decode");

    assert_eq!(snapshot.create_playlist.name, "Queue");
}

#[test]
fn update_playlist_snapshot_decodes_graphql_mutation_payload() {
    let snapshot = UpdatePlaylistSnapshot::from_graphql_data(&serde_json::json!({
        "updatePlaylist": playlist_json("playlist-1", "Renamed Queue", ["movie:arrival"], [])
    }))
    .expect("updatePlaylist should decode");

    assert_eq!(snapshot.update_playlist.name, "Renamed Queue");
}

#[test]
fn add_playlist_items_snapshot_decodes_graphql_mutation_payload() {
    let snapshot = AddPlaylistItemsSnapshot::from_graphql_data(&serde_json::json!({
        "addPlaylistItems": playlist_json(
            "playlist-1",
            "Queue",
            ["movie:arrival", "episode:pilot"],
            []
        )
    }))
    .expect("addPlaylistItems should decode");

    assert_eq!(snapshot.add_playlist_items.items.len(), 2);
}

#[test]
fn move_playlist_item_snapshot_decodes_graphql_mutation_payload() {
    let snapshot = MovePlaylistItemSnapshot::from_graphql_data(&serde_json::json!({
        "movePlaylistItem": playlist_json(
            "playlist-1",
            "Queue",
            ["episode:pilot", "movie:arrival"],
            []
        )
    }))
    .expect("movePlaylistItem should decode");

    assert_eq!(
        snapshot.move_playlist_item.items[0].item_id,
        "episode:pilot"
    );
}

#[test]
fn remove_playlist_items_snapshot_decodes_graphql_mutation_payload() {
    let snapshot = RemovePlaylistItemsSnapshot::from_graphql_data(&serde_json::json!({
        "removePlaylistItems": playlist_json("playlist-1", "Queue", ["movie:arrival"], [])
    }))
    .expect("removePlaylistItems should decode");

    assert_eq!(
        snapshot.remove_playlist_items.item_ids,
        vec!["movie:arrival"]
    );
}

#[test]
fn update_playlist_share_snapshot_decodes_graphql_mutation_payload() {
    let snapshot = UpdatePlaylistShareSnapshot::from_graphql_data(&serde_json::json!({
        "updatePlaylistShare": playlist_json("playlist-1", "Queue", ["movie:arrival"], ["user-2"])
    }))
    .expect("updatePlaylistShare should decode");

    assert_eq!(snapshot.update_playlist_share.shares[0].user_id, "user-2");
}

#[test]
fn remove_playlist_share_snapshot_decodes_graphql_mutation_payload() {
    let snapshot = RemovePlaylistShareSnapshot::from_graphql_data(&serde_json::json!({
        "removePlaylistShare": playlist_json("playlist-1", "Queue", ["movie:arrival"], [])
    }))
    .expect("removePlaylistShare should decode");

    assert!(snapshot.remove_playlist_share.shares.is_empty());
}

#[test]
fn playlist_query_snapshot_rejects_missing_field() {
    let error = PlaylistQuerySnapshot::from_graphql_data(&serde_json::json!({}))
        .expect_err("missing playlist field should fail");

    assert_eq!(
        error.to_string(),
        "GraphQL response did not include playlist"
    );
}

fn playlist_json<const I: usize, const S: usize>(
    id: &str,
    name: &str,
    item_ids: [&str; I],
    share_user_ids: [&str; S],
) -> serde_json::Value {
    let item_ids = item_ids.into_iter().collect::<Vec<_>>();
    let items = item_ids
        .iter()
        .enumerate()
        .map(|(index, item_id)| {
            serde_json::json!({
                "id": format!("entry-{}", index + 1),
                "itemId": item_id,
                "position": index as u32,
                "addedByUserId": "user-1",
                "addedAtMs": 1500 + index as u64,
                "playable": null
            })
        })
        .collect::<Vec<_>>();
    let shares = share_user_ids
        .into_iter()
        .map(|user_id| {
            serde_json::json!({
                "userId": user_id,
                "canEdit": true
            })
        })
        .collect::<Vec<_>>();

    serde_json::json!({
        "id": id,
        "name": name,
        "ownerUserId": "user-1",
        "mediaType": "Video",
        "openAccess": false,
        "createdAtMs": 1000,
        "updatedAtMs": 2000,
        "itemIds": item_ids,
        "items": items,
        "shares": shares
    })
}
