use volt_client_core::artwork::projection::{
    LibraryItemKindSnapshot, PrimaryArtworkEventHistoryBatch, PrimaryArtworkEventSnapshot,
    PrimaryArtworkProjectionState, PrimaryArtworkSnapshot, PrimaryArtworkSourceSnapshot,
    PrimaryArtworkStatusSnapshot,
};

fn artwork(
    item_id: &str,
    status: PrimaryArtworkStatusSnapshot,
    source: Option<PrimaryArtworkSourceSnapshot>,
    url: Option<&str>,
) -> PrimaryArtworkSnapshot {
    PrimaryArtworkSnapshot {
        item_kind: LibraryItemKindSnapshot::Movie,
        item_id: item_id.to_string(),
        library_root_id: "root-1".to_string(),
        image_type: "primary".to_string(),
        status,
        source,
        url: url.map(str::to_string),
        content_type: Some("image/webp".to_string()),
        content_length_bytes: Some(12_345),
    }
}

fn event(
    sequence: u64,
    item_id: &str,
    status: PrimaryArtworkStatusSnapshot,
    source: Option<PrimaryArtworkSourceSnapshot>,
    url: Option<&str>,
) -> PrimaryArtworkEventSnapshot {
    PrimaryArtworkEventSnapshot {
        sequence,
        occurred_at_ms: sequence * 100,
        artwork: artwork(item_id, status, source, url),
    }
}

#[test]
fn primary_artwork_projection_can_bootstrap_from_current_artwork() {
    let mut projection = PrimaryArtworkProjectionState::default();

    projection.replace_artwork([
        artwork(
            "movie-1",
            PrimaryArtworkStatusSnapshot::Available,
            Some(PrimaryArtworkSourceSnapshot::Uploaded),
            Some("/items/movie-1/images/primary"),
        ),
        artwork(
            "episode-1",
            PrimaryArtworkStatusSnapshot::Missing,
            None,
            None,
        ),
    ]);

    assert_eq!(projection.len(), 2);
    assert_eq!(
        projection
            .get("movie-1")
            .expect("projected artwork")
            .artwork
            .url
            .as_deref(),
        Some("/items/movie-1/images/primary")
    );
}

#[test]
fn primary_artwork_projection_applies_available_artwork_events() {
    let mut projection = PrimaryArtworkProjectionState::default();

    assert!(projection.apply_event(event(
        2,
        "movie-1",
        PrimaryArtworkStatusSnapshot::Available,
        Some(PrimaryArtworkSourceSnapshot::Remote),
        Some("https://images.example/movie-1.webp"),
    )));

    let projected = projection.get("movie-1").expect("projected artwork");
    assert_eq!(projected.sequence, 2);
    assert_eq!(
        projected.artwork.status,
        PrimaryArtworkStatusSnapshot::Available
    );
    assert_eq!(
        projected.artwork.source,
        Some(PrimaryArtworkSourceSnapshot::Remote)
    );
    assert_eq!(projection.latest_sequence(), Some(2));
}

#[test]
fn primary_artwork_projection_applies_missing_artwork_events() {
    let mut projection = PrimaryArtworkProjectionState::default();
    projection.replace_item_artwork(artwork(
        "movie-1",
        PrimaryArtworkStatusSnapshot::Available,
        Some(PrimaryArtworkSourceSnapshot::Uploaded),
        Some("/items/movie-1/images/primary"),
    ));

    assert!(projection.apply_event(event(
        3,
        "movie-1",
        PrimaryArtworkStatusSnapshot::Missing,
        None,
        None,
    )));

    let projected = projection.get("movie-1").expect("projected artwork");
    assert_eq!(projected.sequence, 3);
    assert_eq!(
        projected.artwork.status,
        PrimaryArtworkStatusSnapshot::Missing
    );
    assert!(projected.artwork.source.is_none());
    assert!(projected.artwork.url.is_none());
}

#[test]
fn primary_artwork_projection_ignores_stale_events_for_existing_artwork() {
    let mut projection = PrimaryArtworkProjectionState::default();

    assert!(projection.apply_event(event(
        5,
        "movie-1",
        PrimaryArtworkStatusSnapshot::Available,
        Some(PrimaryArtworkSourceSnapshot::Remote),
        Some("https://images.example/new.webp"),
    )));
    assert!(!projection.apply_event(event(
        4,
        "movie-1",
        PrimaryArtworkStatusSnapshot::Missing,
        None,
        None,
    )));

    let projected = projection.get("movie-1").expect("projected artwork");
    assert_eq!(projected.sequence, 5);
    assert_eq!(
        projected.artwork.url.as_deref(),
        Some("https://images.example/new.webp")
    );
    assert_eq!(projection.latest_sequence(), Some(5));
}

#[test]
fn primary_artwork_event_history_batch_decodes_graphql_history() {
    let data = serde_json::json!({
        "primaryArtworkEventHistory": [{
            "sequence": 7,
            "occurredAtMs": 700,
            "artwork": {
                "itemKind": "MOVIE",
                "itemId": "movie-1",
                "libraryRootId": "root-1",
                "imageType": "primary",
                "status": "AVAILABLE",
                "source": "UPLOADED",
                "url": "/items/movie-1/images/primary",
                "contentType": "image/webp",
                "contentLengthBytes": 12345
            }
        }]
    });

    let (_, events) = PrimaryArtworkEventHistoryBatch::from_graphql_data(&data)
        .expect("history should decode")
        .into_parts();

    assert_eq!(events[0].sequence, 7);
    assert_eq!(events[0].artwork.item_id, "movie-1");
    assert_eq!(
        events[0].artwork.source,
        Some(PrimaryArtworkSourceSnapshot::Uploaded)
    );
}

#[test]
fn primary_artwork_event_history_batch_decodes_missing_artwork_history() {
    let data = serde_json::json!({
        "primaryArtworkEventHistory": [{
            "sequence": 8,
            "occurredAtMs": 800,
            "artwork": {
                "itemKind": "EPISODE",
                "itemId": "episode-1",
                "libraryRootId": "root-1",
                "imageType": "primary",
                "status": "MISSING",
                "source": null,
                "url": null,
                "contentType": null,
                "contentLengthBytes": null
            }
        }]
    });

    let (_, events) = PrimaryArtworkEventHistoryBatch::from_graphql_data(&data)
        .expect("history should decode")
        .into_parts();

    assert_eq!(
        events[0].artwork.item_kind,
        LibraryItemKindSnapshot::Episode
    );
    assert_eq!(
        events[0].artwork.status,
        PrimaryArtworkStatusSnapshot::Missing
    );
    assert!(events[0].artwork.url.is_none());
}

#[test]
fn primary_artwork_event_history_batch_rejects_missing_field() {
    let error = PrimaryArtworkEventHistoryBatch::from_graphql_data(&serde_json::json!({}))
        .expect_err("missing history field should fail");

    assert_eq!(
        error.to_string(),
        "GraphQL primaryArtworkEventHistory response did not include primaryArtworkEventHistory"
    );
}
