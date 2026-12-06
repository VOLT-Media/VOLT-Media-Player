use anyhow::Result;
use uuid::Uuid;
use volt_client_core::library::projection::{
    LibraryEventHistoryBatch, LibraryEventKindSnapshot, LibraryEventSnapshot,
    LibraryItemKindSnapshot, LibraryMediaSourceArtifactDeriveEventSnapshot,
    LibraryMetadataEventSnapshot, LibraryMetadataResolutionEventSnapshot, LibraryProjectionState,
    LibraryRootScanEventSnapshot, LibraryRootSnapshot, LibrarySourcesProbeEventSnapshot,
    LibrarySubtitleArtifactEventSnapshot,
};
use volt_model::common::time::TimestampMs;
use volt_model::events::envelope::EventEnvelope;
use volt_model::events::topic::EventTopic;
use volt_model::identity::ids::LibraryId;
use volt_model::library::{LIBRARY_ROOT_ADDED_TOPIC, LibraryRootAdded, LibraryRootSummary};

fn root(id: LibraryId, name: &str, path: &str) -> LibraryRootSummary {
    LibraryRootSummary {
        id,
        name: name.to_string(),
        path: path.to_string(),
        collection_type: None,
        enabled: true,
    }
}

fn root_added_event(root: LibraryRootSummary) -> EventEnvelope {
    EventEnvelope {
        id: Uuid::now_v7(),
        topic: EventTopic::new(LIBRARY_ROOT_ADDED_TOPIC),
        sequence: 1,
        occurred_at: TimestampMs::now(),
        correlation_id: None,
        payload: serde_json::to_value(LibraryRootAdded { root }).expect("payload"),
    }
}

fn root_snapshot(id: LibraryId, name: &str, path: &str) -> LibraryRootSnapshot {
    LibraryRootSnapshot {
        id: id.0.to_string(),
        name: name.to_string(),
        path: path.to_string(),
        collection_type: Some("movies".to_string()),
        enabled: true,
        scan_job_id: format!("scan-{}", id.0),
    }
}

fn library_event(sequence: u64, event_kind: LibraryEventKindSnapshot) -> LibraryEventSnapshot {
    LibraryEventSnapshot {
        sequence,
        occurred_at_ms: sequence * 100,
        event_kind,
        root_id: None,
        root: None,
        previous_name: None,
        previous_path: None,
        previous_collection_type: None,
        previous_enabled: None,
        scan: None,
        sources_probe: None,
        metadata_resolution: None,
        subtitle_artifacts: None,
        subtitle_artifact_uploaded: None,
        subtitle_artifact_deleted: None,
        seek_artifacts: None,
        trickplay_artifacts: None,
        metadata: None,
    }
}

fn metadata(item_id: &str, title: &str) -> LibraryMetadataEventSnapshot {
    LibraryMetadataEventSnapshot {
        item_kind: LibraryItemKindSnapshot::Movie,
        item_id: item_id.to_string(),
        series_id: None,
        season_id: None,
        library_root_id: "root-1".to_string(),
        title: title.to_string(),
        sort_title: Some(title.to_string()),
        summary: Some("A projected movie".to_string()),
        release_year: Some(2026),
        year: None,
        season_number: None,
        episode_number: None,
        aired_on: None,
        first_aired_on: None,
        poster_url: Some("/images/movie/poster".to_string()),
        metadata_complete: Some(true),
        external_refs: Vec::new(),
        genres: Some(vec!["Drama".to_string()]),
    }
}

#[test]
fn replace_roots_seeds_the_projection_state() {
    let first = root(LibraryId::new(), "Movies", "/srv/media/movies");
    let second = root(LibraryId::new(), "TV", "/srv/media/tv");
    let mut state = LibraryProjectionState::default();

    state.replace_roots(vec![first.clone(), second.clone()]);

    assert_eq!(state.len(), 2);
    assert_eq!(state.get(&first.id.0.to_string()), Some(&first));
    assert_eq!(state.get(&second.id.0.to_string()), Some(&second));
}

#[test]
fn apply_event_for_library_root_added_inserts_the_new_root() {
    let root = root(LibraryId::new(), "Movies", "/srv/media/movies");
    let event = root_added_event(root.clone());
    let mut state = LibraryProjectionState::default();

    state.apply_event(&event);

    assert_eq!(state.len(), 1);
    assert_eq!(state.get(&root.id.0.to_string()), Some(&root));
}

#[test]
fn apply_event_for_unrelated_topics_does_nothing() -> Result<()> {
    let mut state = LibraryProjectionState::default();
    let event = EventEnvelope {
        id: Uuid::now_v7(),
        topic: EventTopic::new("playback.started"),
        sequence: 1,
        occurred_at: TimestampMs::now(),
        correlation_id: None,
        payload: serde_json::json!({ "media_id": "abc" }),
    };

    state.apply_event(&event);

    assert_eq!(state.len(), 0);
    Ok(())
}

#[test]
fn reapplying_the_same_root_id_upserts_instead_of_duplicating() {
    let id = LibraryId::new();
    let original = root(id, "Movies", "/srv/media/movies");
    let updated = root(id, "Movies 4K", "/srv/media/movies");
    let mut state = LibraryProjectionState::default();

    state.apply_event(&root_added_event(original));
    state.apply_event(&root_added_event(updated.clone()));

    assert_eq!(state.len(), 1);
    assert_eq!(state.get(&id.0.to_string()), Some(&updated));
}

#[test]
fn apply_library_event_for_root_added_projects_graphql_root_and_legacy_root() {
    let id = LibraryId::new();
    let mut event = library_event(2, LibraryEventKindSnapshot::RootAdded);
    event.root = Some(root_snapshot(id, "Movies", "/srv/media/movies"));
    let mut state = LibraryProjectionState::default();

    assert!(state.apply_library_event(event));

    let projected = state
        .root_snapshot(&id.0.to_string())
        .expect("root snapshot");
    assert_eq!(projected.sequence, 2);
    assert_eq!(projected.root.scan_job_id, format!("scan-{}", id.0));
    assert_eq!(
        state.get(&id.0.to_string()).map(|root| root.name.as_str()),
        Some("Movies")
    );
}

#[test]
fn apply_library_event_for_root_removed_clears_projected_root() {
    let id = LibraryId::new();
    let mut added = library_event(3, LibraryEventKindSnapshot::RootAdded);
    added.root = Some(root_snapshot(id, "Movies", "/srv/media/movies"));
    let mut removed = library_event(4, LibraryEventKindSnapshot::RootRemoved);
    removed.root_id = Some(id.0.to_string());
    let mut state = LibraryProjectionState::default();

    assert_eq!(state.apply_library_events([added, removed]), 2);

    assert!(state.root_snapshot(&id.0.to_string()).is_none());
    assert!(state.get(&id.0.to_string()).is_none());
    assert_eq!(state.latest_sequence(), Some(4));
}

#[test]
fn apply_library_event_tracks_scan_probe_and_metadata_resolution_summaries() {
    let mut scan = library_event(5, LibraryEventKindSnapshot::RootScanned);
    scan.scan = Some(LibraryRootScanEventSnapshot {
        root_id: "root-1".to_string(),
        discovered_sources: 3,
        moved_sources: 1,
        changed_sources: 2,
        unavailable_sources: 0,
        unchanged_sources: 7,
        pending_probe_sources: 4,
    });
    let mut probed = library_event(6, LibraryEventKindSnapshot::SourcesProbed);
    probed.sources_probe = Some(LibrarySourcesProbeEventSnapshot {
        attempted_sources: 4,
        succeeded_sources: 3,
        failed_sources: 1,
        last_probed_source_id: Some("source-9".to_string()),
    });
    let mut resolved = library_event(7, LibraryEventKindSnapshot::MetadataResolved);
    resolved.metadata_resolution = Some(LibraryMetadataResolutionEventSnapshot {
        attempted_candidates: 5,
        resolved_movies: 2,
        resolved_episodes: 1,
        failed_candidates: 2,
        smg_enriched_movies: 1,
        smg_enriched_episodes: 1,
        local_fallback_movies: 1,
        local_fallback_episodes: 0,
        provider_misses: 1,
        provider_ambiguities: 0,
        provider_errors: 1,
        batch_search_requests_sent: 2,
        detail_hydrations_sent: 3,
        last_candidate_id: Some("candidate-5".to_string()),
    });
    let mut state = LibraryProjectionState::default();

    assert_eq!(state.apply_library_events([scan, probed, resolved]), 3);

    assert_eq!(
        state
            .root_scan("root-1")
            .expect("root scan")
            .scan
            .pending_probe_sources,
        4
    );
    assert_eq!(
        state
            .sources_probe_summary()
            .expect("sources probe")
            .summary
            .succeeded_sources,
        3
    );
    assert_eq!(
        state
            .metadata_resolution_summary()
            .expect("metadata resolution")
            .summary
            .resolved_movies,
        2
    );
}

#[test]
fn apply_library_event_tracks_artifact_lifecycle_and_derive_summaries() {
    let mut seek = library_event(8, LibraryEventKindSnapshot::SeekArtifactsDerived);
    seek.seek_artifacts = Some(LibraryMediaSourceArtifactDeriveEventSnapshot {
        attempted_sources: 6,
        ready_sources: 5,
        failed_sources: 1,
        last_media_source_id: Some("source-1".to_string()),
    });
    let mut upload = library_event(9, LibraryEventKindSnapshot::SubtitleArtifactUploaded);
    upload.subtitle_artifact_uploaded = Some(LibrarySubtitleArtifactEventSnapshot {
        item_id: "movie-1".to_string(),
        library_root_id: "root-1".to_string(),
        media_source_id: "source-1".to_string(),
        stream_index: 2,
    });
    let mut delete = library_event(10, LibraryEventKindSnapshot::SubtitleArtifactDeleted);
    delete.subtitle_artifact_deleted = upload.subtitle_artifact_uploaded.clone();
    let mut state = LibraryProjectionState::default();

    assert_eq!(state.apply_library_events([seek, upload, delete]), 3);

    assert_eq!(
        state
            .seek_artifacts_summary()
            .expect("seek summary")
            .summary
            .ready_sources,
        5
    );
    assert!(
        state
            .subtitle_artifact("movie-1", "source-1", 2)
            .expect("subtitle artifact")
            .deleted
    );
}

#[test]
fn apply_library_event_ignores_stale_metadata_updates() {
    let mut newer = library_event(12, LibraryEventKindSnapshot::MovieMetadataUpdated);
    newer.metadata = Some(metadata("movie-1", "New Title"));
    let mut older = library_event(11, LibraryEventKindSnapshot::MovieMetadataUpdated);
    older.metadata = Some(metadata("movie-1", "Old Title"));
    let mut state = LibraryProjectionState::default();

    assert!(state.apply_library_event(newer));
    assert!(!state.apply_library_event(older));

    assert_eq!(
        state
            .metadata(LibraryItemKindSnapshot::Movie, "movie-1")
            .expect("movie metadata")
            .metadata
            .title,
        "New Title"
    );
    assert_eq!(state.latest_sequence(), Some(12));
}

#[test]
fn library_event_history_batch_decodes_graphql_history_payloads() {
    let data = serde_json::json!({
        "libraryEventHistory": [{
            "sequence": 13,
            "occurredAtMs": 1300,
            "eventKind": "METADATA_RESOLVED",
            "metadataResolution": {
                "attemptedCandidates": 4,
                "resolvedMovies": 2,
                "resolvedEpisodes": 1,
                "failedCandidates": 1,
                "smgEnrichedMovies": 1,
                "smgEnrichedEpisodes": 1,
                "localFallbackMovies": 1,
                "localFallbackEpisodes": 0,
                "providerMisses": 0,
                "providerAmbiguities": 1,
                "providerErrors": 0,
                "batchSearchRequestsSent": 2,
                "detailHydrationsSent": 3,
                "lastCandidateId": "candidate-13"
            }
        }]
    });

    let (_, events) = LibraryEventHistoryBatch::from_graphql_data(&data)
        .expect("history should decode")
        .into_parts();

    assert_eq!(events[0].sequence, 13);
    assert_eq!(
        events[0].event_kind,
        LibraryEventKindSnapshot::MetadataResolved
    );
    assert_eq!(
        events[0]
            .metadata_resolution
            .as_ref()
            .map(|summary| summary.resolved_movies),
        Some(2)
    );
}

#[test]
fn library_event_history_batch_rejects_missing_field() {
    let error = LibraryEventHistoryBatch::from_graphql_data(&serde_json::json!({}))
        .expect_err("missing history field should fail");

    assert_eq!(
        error.to_string(),
        "GraphQL libraryEventHistory response did not include libraryEventHistory"
    );
}
