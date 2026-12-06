use volt_client_core::artifacts::graphql::{
    ARTIFACT_EVENT_HISTORY_QUERY, ARTIFACT_EVENTS_SUBSCRIPTION, DELETE_SUBTITLE_ARTIFACT_MUTATION,
    DERIVE_PENDING_SEEK_ARTIFACTS_MUTATION, DERIVE_PENDING_SUBTITLE_ARTIFACTS_MUTATION,
    DERIVE_PENDING_TRICKPLAY_ARTIFACTS_MUTATION, LOAD_SEEK_ARTIFACT_COUNTS_QUERY,
    LOAD_SEEK_ARTIFACT_QUERY, LOAD_SUBTITLES_QUERY, LOAD_TRICKPLAY_TILES_QUERY,
};

#[test]
fn load_subtitles_query_requests_descriptor_and_delivery_url() {
    assert!(LOAD_SUBTITLES_QUERY.contains("subtitles"));
    assert!(LOAD_SUBTITLES_QUERY.contains("deliveryKind"));
    assert!(LOAD_SUBTITLES_QUERY.contains("url"));
}

#[test]
fn load_trickplay_tiles_query_requests_tile_template_descriptor() {
    assert!(LOAD_TRICKPLAY_TILES_QUERY.contains("trickplayTiles"));
    assert!(LOAD_TRICKPLAY_TILES_QUERY.contains("tileUrlTemplate"));
    assert!(LOAD_TRICKPLAY_TILES_QUERY.contains("thumbnailCount"));
}

#[test]
fn load_seek_artifact_query_requests_seek_window_metadata() {
    assert!(LOAD_SEEK_ARTIFACT_QUERY.contains("seekArtifact"));
    assert!(LOAD_SEEK_ARTIFACT_QUERY.contains("firstKeyframeMs"));
    assert!(LOAD_SEEK_ARTIFACT_QUERY.contains("maxKeyframeGapMs"));
}

#[test]
fn delete_subtitle_artifact_mutation_returns_updated_subtitle_projection() {
    assert!(DELETE_SUBTITLE_ARTIFACT_MUTATION.contains("deleteSubtitleArtifact"));
    assert!(DELETE_SUBTITLE_ARTIFACT_MUTATION.contains("deleted"));
    assert!(DELETE_SUBTITLE_ARTIFACT_MUTATION.contains("subtitles"));
}

#[test]
fn load_seek_artifact_counts_query_requests_root_scoped_counts() {
    assert!(LOAD_SEEK_ARTIFACT_COUNTS_QUERY.contains("seekArtifactCounts"));
    assert!(LOAD_SEEK_ARTIFACT_COUNTS_QUERY.contains("ready"));
    assert!(LOAD_SEEK_ARTIFACT_COUNTS_QUERY.contains("failed"));
}

#[test]
fn derive_pending_subtitle_artifacts_mutation_requests_job_summary() {
    assert!(DERIVE_PENDING_SUBTITLE_ARTIFACTS_MUTATION.contains("derivePendingSubtitleArtifacts"));
    assert!(DERIVE_PENDING_SUBTITLE_ARTIFACTS_MUTATION.contains("attemptedTracks"));
    assert!(DERIVE_PENDING_SUBTITLE_ARTIFACTS_MUTATION.contains("failedTracks"));
}

#[test]
fn derive_pending_seek_artifacts_mutation_requests_job_summary() {
    assert!(DERIVE_PENDING_SEEK_ARTIFACTS_MUTATION.contains("derivePendingSeekArtifacts"));
    assert!(DERIVE_PENDING_SEEK_ARTIFACTS_MUTATION.contains("attemptedSources"));
    assert!(DERIVE_PENDING_SEEK_ARTIFACTS_MUTATION.contains("failedSources"));
}

#[test]
fn derive_pending_trickplay_artifacts_mutation_requests_job_summary() {
    assert!(
        DERIVE_PENDING_TRICKPLAY_ARTIFACTS_MUTATION.contains("derivePendingTrickplayArtifacts")
    );
    assert!(DERIVE_PENDING_TRICKPLAY_ARTIFACTS_MUTATION.contains("attemptedSources"));
    assert!(DERIVE_PENDING_TRICKPLAY_ARTIFACTS_MUTATION.contains("failedSources"));
}

#[test]
fn artifact_events_subscription_requests_lifecycle_payloads() {
    assert!(ARTIFACT_EVENTS_SUBSCRIPTION.contains("artifactEvents"));
    assert!(ARTIFACT_EVENTS_SUBSCRIPTION.contains("subtitleArtifactDeleted"));
    assert!(ARTIFACT_EVENTS_SUBSCRIPTION.contains("trickplayArtifacts"));
}

#[test]
fn artifact_event_history_query_requests_reconnectable_lifecycle_payloads() {
    assert!(ARTIFACT_EVENT_HISTORY_QUERY.contains("artifactEventHistory"));
    assert!(ARTIFACT_EVENT_HISTORY_QUERY.contains("ArtifactEventHistoryInputType"));
    assert!(ARTIFACT_EVENT_HISTORY_QUERY.contains("subtitleArtifactUploaded"));
}
