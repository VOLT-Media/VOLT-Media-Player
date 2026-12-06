use volt_client_core::collections::projection::{
    AddCollectionItemsSnapshot, CollectionEventHistoryBatch, CollectionEventKindSnapshot,
    CollectionEventSnapshot, CollectionProjectionState, CollectionQuerySnapshot,
    CollectionSnapshot, CollectionsContainingItemQuerySnapshot, CollectionsQuerySnapshot,
    CreateCollectionSnapshot, RemoveCollectionItemsSnapshot,
};

fn collection(id: &str, name: &str, item_ids: Vec<&str>) -> CollectionSnapshot {
    CollectionSnapshot {
        id: id.to_string(),
        name: name.to_string(),
        owner_user_id: "user-1".to_string(),
        parent_id: None,
        is_locked: false,
        created_at_ms: 1_000,
        updated_at_ms: 2_000,
        item_ids: item_ids.into_iter().map(str::to_string).collect(),
        items: Vec::new(),
    }
}

fn event(
    sequence: u64,
    event_kind: CollectionEventKindSnapshot,
    collection: CollectionSnapshot,
) -> CollectionEventSnapshot {
    CollectionEventSnapshot {
        sequence,
        occurred_at_ms: sequence * 100,
        event_kind,
        collection,
    }
}

#[test]
fn collection_projection_can_bootstrap_from_current_collections() {
    let mut projection = CollectionProjectionState::default();

    projection.replace_collections([
        collection("collection-1", "Favorites", vec!["movie-1"]),
        collection("collection-2", "Weekend", vec!["movie-2", "episode-1"]),
    ]);

    assert_eq!(projection.len(), 2);
    assert_eq!(
        projection
            .get("collection-2")
            .expect("projected collection")
            .collection
            .item_ids,
        vec!["movie-2", "episode-1"]
    );
}

#[test]
fn collection_projection_applies_created_events() {
    let mut projection = CollectionProjectionState::default();

    assert!(projection.apply_event(event(
        1,
        CollectionEventKindSnapshot::Created,
        collection("collection-1", "Favorites", vec!["movie-1"]),
    )));

    let projected = projection
        .get("collection-1")
        .expect("projected collection");
    assert_eq!(projected.sequence, 1);
    assert_eq!(projected.collection.name, "Favorites");
    assert_eq!(projection.latest_sequence(), Some(1));
}

#[test]
fn collection_projection_applies_items_updated_events() {
    let mut projection = CollectionProjectionState::default();
    projection.replace_collection(collection("collection-1", "Favorites", vec!["movie-1"]));

    assert!(projection.apply_event(event(
        2,
        CollectionEventKindSnapshot::ItemsUpdated,
        collection("collection-1", "Favorites", vec!["movie-1", "episode-1"]),
    )));

    let projected = projection
        .get("collection-1")
        .expect("projected collection");
    assert_eq!(projected.sequence, 2);
    assert_eq!(projected.collection.item_ids, vec!["movie-1", "episode-1"]);
}

#[test]
fn collection_projection_ignores_stale_events_for_existing_collections() {
    let mut projection = CollectionProjectionState::default();

    assert!(projection.apply_event(event(
        5,
        CollectionEventKindSnapshot::ItemsUpdated,
        collection("collection-1", "Favorites", vec!["movie-1", "movie-2"]),
    )));
    assert!(!projection.apply_event(event(
        4,
        CollectionEventKindSnapshot::ItemsUpdated,
        collection("collection-1", "Old Favorites", vec!["movie-1"]),
    )));

    let projected = projection
        .get("collection-1")
        .expect("projected collection");
    assert_eq!(projected.sequence, 5);
    assert_eq!(projected.collection.name, "Favorites");
    assert_eq!(projection.latest_sequence(), Some(5));
}

#[test]
fn collection_event_history_batch_decodes_graphql_history() {
    let data = serde_json::json!({
        "collectionEventHistory": [{
            "sequence": 7,
            "occurredAtMs": 700,
            "eventKind": "ITEMS_UPDATED",
            "collection": {
                "id": "collection-1",
                "name": "Favorites",
                "ownerUserId": "user-1",
                "parentId": null,
                "isLocked": false,
                "createdAtMs": 1000,
                "updatedAtMs": 2000,
                "itemIds": ["movie-1", "episode-1"]
            }
        }]
    });

    let (_, events) = CollectionEventHistoryBatch::from_graphql_data(&data)
        .expect("history should decode")
        .into_parts();

    assert_eq!(events[0].sequence, 7);
    assert_eq!(
        events[0].event_kind,
        CollectionEventKindSnapshot::ItemsUpdated
    );
    assert_eq!(events[0].collection.item_ids, vec!["movie-1", "episode-1"]);
    assert!(events[0].collection.items.is_empty());
}

#[test]
fn collection_event_history_batch_decodes_resolved_playable_items() {
    let data = serde_json::from_str::<serde_json::Value>(
        r#"
        {
          "collectionEventHistory": [{
            "sequence": 9,
            "occurredAtMs": 900,
            "eventKind": "ITEMS_UPDATED",
            "collection": {
              "id": "collection-1",
              "name": "Favorites",
              "ownerUserId": "user-1",
              "parentId": null,
              "isLocked": false,
              "createdAtMs": 1000,
              "updatedAtMs": 2000,
              "itemIds": ["movie:movie-1"],
              "items": [{
                "itemId": "movie:movie-1",
                "position": 0,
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
              }]
            }
          }]
        }
        "#,
    )
    .expect("valid collection history fixture");

    let (_, events) = CollectionEventHistoryBatch::from_graphql_data(&data)
        .expect("history should decode")
        .into_parts();

    let item = &events[0].collection.items[0];
    assert_eq!(item.position, 0);
    assert_eq!(
        item.playable
            .as_ref()
            .expect("resolved collection playable")
            .display_title,
        "Arrival"
    );
}

#[test]
fn collection_event_history_batch_decodes_locked_nested_collection_history() {
    let data = serde_json::json!({
        "collectionEventHistory": [{
            "sequence": 8,
            "occurredAtMs": 800,
            "eventKind": "CREATED",
            "collection": {
                "id": "collection-2",
                "name": "Nested",
                "ownerUserId": "user-1",
                "parentId": "collection-1",
                "isLocked": true,
                "createdAtMs": 1000,
                "updatedAtMs": 1000,
                "itemIds": []
            }
        }]
    });

    let (_, events) = CollectionEventHistoryBatch::from_graphql_data(&data)
        .expect("history should decode")
        .into_parts();

    assert_eq!(events[0].event_kind, CollectionEventKindSnapshot::Created);
    assert_eq!(
        events[0].collection.parent_id.as_deref(),
        Some("collection-1")
    );
    assert!(events[0].collection.is_locked);
}

#[test]
fn collection_event_history_batch_rejects_missing_field() {
    let error = CollectionEventHistoryBatch::from_graphql_data(&serde_json::json!({}))
        .expect_err("missing history field should fail");

    assert_eq!(
        error.to_string(),
        "GraphQL collectionEventHistory response did not include collectionEventHistory"
    );
}

#[test]
fn collection_query_snapshot_decodes_nullable_graphql_collection() {
    let snapshot = CollectionQuerySnapshot::from_graphql_data(&serde_json::json!({
        "collection": null
    }))
    .expect("nullable collection should decode");

    assert!(snapshot.collection.is_none());
}

#[test]
fn collection_query_snapshot_decodes_graphql_collection() {
    let snapshot = CollectionQuerySnapshot::from_graphql_data(&serde_json::json!({
        "collection": collection_json("collection-1", "Favorites", ["movie:arrival"])
    }))
    .expect("collection should decode");

    assert_eq!(
        snapshot.collection.expect("collection").item_ids,
        vec!["movie:arrival"]
    );
}

#[test]
fn collections_query_snapshot_decodes_graphql_collection_list() {
    let snapshot = CollectionsQuerySnapshot::from_graphql_data(&serde_json::json!({
        "collections": [
            collection_json("collection-1", "Favorites", ["movie:arrival"]),
            collection_json("collection-2", "Weekend", ["episode:pilot"])
        ]
    }))
    .expect("collections should decode");

    assert_eq!(snapshot.collections.len(), 2);
}

#[test]
fn collections_containing_item_query_snapshot_decodes_graphql_collection_list() {
    let snapshot = CollectionsContainingItemQuerySnapshot::from_graphql_data(&serde_json::json!({
        "collectionsContainingItem": [
            collection_json("collection-1", "Favorites", ["movie:arrival"])
        ]
    }))
    .expect("collectionsContainingItem should decode");

    assert_eq!(snapshot.collections_containing_item[0].name, "Favorites");
}

#[test]
fn create_collection_snapshot_decodes_graphql_mutation_payload() {
    let snapshot = CreateCollectionSnapshot::from_graphql_data(&serde_json::json!({
        "createCollection": collection_json("collection-1", "Favorites", ["movie:arrival"])
    }))
    .expect("createCollection should decode");

    assert_eq!(snapshot.create_collection.name, "Favorites");
}

#[test]
fn add_collection_items_snapshot_decodes_graphql_mutation_payload() {
    let snapshot = AddCollectionItemsSnapshot::from_graphql_data(&serde_json::json!({
        "addCollectionItems": collection_json(
            "collection-1",
            "Favorites",
            ["movie:arrival", "episode:pilot"]
        )
    }))
    .expect("addCollectionItems should decode");

    assert_eq!(snapshot.add_collection_items.item_ids.len(), 2);
}

#[test]
fn remove_collection_items_snapshot_decodes_graphql_mutation_payload() {
    let snapshot = RemoveCollectionItemsSnapshot::from_graphql_data(&serde_json::json!({
        "removeCollectionItems": collection_json("collection-1", "Favorites", ["movie:arrival"])
    }))
    .expect("removeCollectionItems should decode");

    assert_eq!(
        snapshot.remove_collection_items.item_ids,
        vec!["movie:arrival"]
    );
}

#[test]
fn collection_query_snapshot_rejects_missing_field() {
    let error = CollectionQuerySnapshot::from_graphql_data(&serde_json::json!({}))
        .expect_err("missing collection field should fail");

    assert_eq!(
        error.to_string(),
        "GraphQL response did not include collection"
    );
}

fn collection_json<const N: usize>(id: &str, name: &str, item_ids: [&str; N]) -> serde_json::Value {
    let item_ids = item_ids.into_iter().collect::<Vec<_>>();

    serde_json::json!({
        "id": id,
        "name": name,
        "ownerUserId": "user-1",
        "parentId": null,
        "isLocked": false,
        "createdAtMs": 1000,
        "updatedAtMs": 2000,
        "itemIds": item_ids,
        "items": []
    })
}
