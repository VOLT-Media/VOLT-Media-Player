use volt_client_core::artifacts::projection::{
    ArtifactEventHistoryBatch, ArtifactEventKindSnapshot, ArtifactEventSnapshot,
    ArtifactMediaSourceDeriveEventSnapshot, ArtifactProjectionState,
    ArtifactSubtitleArtifactEventSnapshot, ArtifactSubtitleDeriveEventSnapshot,
};

fn subtitle_summary(
    attempted_tracks: u32,
    ready_tracks: u32,
    failed_tracks: u32,
) -> ArtifactSubtitleDeriveEventSnapshot {
    ArtifactSubtitleDeriveEventSnapshot {
        attempted_tracks,
        ready_tracks,
        failed_tracks,
        last_media_source_id: Some("media-source-1".to_string()),
    }
}

fn media_source_summary(
    attempted_sources: u32,
    ready_sources: u32,
    failed_sources: u32,
) -> ArtifactMediaSourceDeriveEventSnapshot {
    ArtifactMediaSourceDeriveEventSnapshot {
        attempted_sources,
        ready_sources,
        failed_sources,
        last_media_source_id: Some("media-source-1".to_string()),
    }
}

fn subtitle_artifact(stream_index: u32) -> ArtifactSubtitleArtifactEventSnapshot {
    ArtifactSubtitleArtifactEventSnapshot {
        item_id: "movie-1".to_string(),
        library_root_id: "root-1".to_string(),
        media_source_id: "media-source-1".to_string(),
        stream_index,
    }
}

fn event(sequence: u64, event_kind: ArtifactEventKindSnapshot) -> ArtifactEventSnapshot {
    ArtifactEventSnapshot {
        sequence,
        occurred_at_ms: sequence * 100,
        event_kind,
        root_id: None,
        item_id: None,
        media_source_id: None,
        subtitle_artifacts: None,
        subtitle_artifact_uploaded: None,
        subtitle_artifact_deleted: None,
        seek_artifacts: None,
        trickplay_artifacts: None,
    }
}

#[test]
fn artifact_projection_applies_subtitle_derive_summary_events() {
    let mut projection = ArtifactProjectionState::default();
    let mut event = event(1, ArtifactEventKindSnapshot::SubtitleArtifactsDerived);
    event.subtitle_artifacts = Some(subtitle_summary(3, 2, 1));

    assert!(projection.apply_event(event));

    let projected = projection
        .subtitle_artifacts_summary()
        .expect("subtitle summary");
    assert_eq!(projected.sequence, 1);
    assert_eq!(projected.summary.ready_tracks, 2);
    assert_eq!(projection.latest_sequence(), Some(1));
}

#[test]
fn artifact_projection_applies_seek_and_trickplay_summary_events() {
    let mut projection = ArtifactProjectionState::default();
    let mut seek_event = event(2, ArtifactEventKindSnapshot::SeekArtifactsDerived);
    seek_event.seek_artifacts = Some(media_source_summary(4, 3, 1));
    let mut trickplay_event = event(3, ArtifactEventKindSnapshot::TrickplayArtifactsDerived);
    trickplay_event.trickplay_artifacts = Some(media_source_summary(5, 5, 0));

    assert_eq!(projection.apply_events([seek_event, trickplay_event]), 2);

    assert_eq!(
        projection
            .seek_artifacts_summary()
            .expect("seek summary")
            .summary
            .failed_sources,
        1
    );
    assert_eq!(
        projection
            .trickplay_artifacts_summary()
            .expect("trickplay summary")
            .summary
            .ready_sources,
        5
    );
}

#[test]
fn artifact_projection_tracks_subtitle_upload_and_delete_events() {
    let mut projection = ArtifactProjectionState::default();
    let mut upload_event = event(4, ArtifactEventKindSnapshot::SubtitleArtifactUploaded);
    upload_event.subtitle_artifact_uploaded = Some(subtitle_artifact(2));
    let mut delete_event = event(5, ArtifactEventKindSnapshot::SubtitleArtifactDeleted);
    delete_event.subtitle_artifact_deleted = Some(subtitle_artifact(2));

    assert!(projection.apply_event(upload_event));
    assert!(
        !projection
            .subtitle_artifact("movie-1", "media-source-1", 2)
            .expect("uploaded subtitle artifact")
            .deleted
    );
    assert!(projection.apply_event(delete_event));

    let projected = projection
        .subtitle_artifact("movie-1", "media-source-1", 2)
        .expect("deleted subtitle artifact");
    assert_eq!(projected.sequence, 5);
    assert!(projected.deleted);
}

#[test]
fn artifact_projection_ignores_stale_subtitle_lifecycle_events() {
    let mut projection = ArtifactProjectionState::default();
    let mut delete_event = event(7, ArtifactEventKindSnapshot::SubtitleArtifactDeleted);
    delete_event.subtitle_artifact_deleted = Some(subtitle_artifact(3));
    let mut upload_event = event(6, ArtifactEventKindSnapshot::SubtitleArtifactUploaded);
    upload_event.subtitle_artifact_uploaded = Some(subtitle_artifact(3));

    assert!(projection.apply_event(delete_event));
    assert!(!projection.apply_event(upload_event));

    let projected = projection
        .subtitle_artifact("movie-1", "media-source-1", 3)
        .expect("subtitle artifact");
    assert_eq!(projected.sequence, 7);
    assert!(projected.deleted);
    assert_eq!(projection.latest_sequence(), Some(7));
}

#[test]
fn artifact_projection_ignores_stale_summary_events() {
    let mut projection = ArtifactProjectionState::default();
    let mut newer = event(9, ArtifactEventKindSnapshot::SeekArtifactsDerived);
    newer.seek_artifacts = Some(media_source_summary(10, 8, 2));
    let mut older = event(8, ArtifactEventKindSnapshot::SeekArtifactsDerived);
    older.seek_artifacts = Some(media_source_summary(10, 1, 9));

    assert!(projection.apply_event(newer));
    assert!(!projection.apply_event(older));

    assert_eq!(
        projection
            .seek_artifacts_summary()
            .expect("seek summary")
            .summary
            .ready_sources,
        8
    );
}

#[test]
fn artifact_event_history_batch_decodes_graphql_history() {
    let data = serde_json::json!({
        "artifactEventHistory": [{
            "sequence": 10,
            "occurredAtMs": 1000,
            "eventKind": "SUBTITLE_ARTIFACT_UPLOADED",
            "rootId": "root-1",
            "itemId": "movie-1",
            "mediaSourceId": "media-source-1",
            "subtitleArtifacts": null,
            "subtitleArtifactUploaded": {
                "itemId": "movie-1",
                "libraryRootId": "root-1",
                "mediaSourceId": "media-source-1",
                "streamIndex": 4
            },
            "subtitleArtifactDeleted": null,
            "seekArtifacts": null,
            "trickplayArtifacts": null
        }]
    });

    let (_, events) = ArtifactEventHistoryBatch::from_graphql_data(&data)
        .expect("history should decode")
        .into_parts();

    assert_eq!(events[0].sequence, 10);
    assert_eq!(
        events[0].event_kind,
        ArtifactEventKindSnapshot::SubtitleArtifactUploaded
    );
    assert_eq!(
        events[0]
            .subtitle_artifact_uploaded
            .as_ref()
            .map(|artifact| artifact.stream_index),
        Some(4)
    );
}

#[test]
fn artifact_event_history_batch_decodes_derive_summary_history() {
    let data = serde_json::json!({
        "artifactEventHistory": [{
            "sequence": 11,
            "occurredAtMs": 1100,
            "eventKind": "TRICKPLAY_ARTIFACTS_DERIVED",
            "rootId": null,
            "itemId": null,
            "mediaSourceId": null,
            "subtitleArtifacts": null,
            "subtitleArtifactUploaded": null,
            "subtitleArtifactDeleted": null,
            "seekArtifacts": null,
            "trickplayArtifacts": {
                "attemptedSources": 6,
                "readySources": 5,
                "failedSources": 1,
                "lastMediaSourceId": "media-source-9"
            }
        }]
    });

    let (_, events) = ArtifactEventHistoryBatch::from_graphql_data(&data)
        .expect("history should decode")
        .into_parts();

    assert_eq!(
        events[0].event_kind,
        ArtifactEventKindSnapshot::TrickplayArtifactsDerived
    );
    assert_eq!(
        events[0]
            .trickplay_artifacts
            .as_ref()
            .map(|summary| summary.ready_sources),
        Some(5)
    );
}

#[test]
fn artifact_event_history_batch_rejects_missing_field() {
    let error = ArtifactEventHistoryBatch::from_graphql_data(&serde_json::json!({}))
        .expect_err("missing history field should fail");

    assert_eq!(
        error.to_string(),
        "GraphQL artifactEventHistory response did not include artifactEventHistory"
    );
}
