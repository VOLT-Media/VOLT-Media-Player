use uuid::Uuid;
use volt_client_core::projection::event::{
    ClientInvalidationHistoryBatch, EventEnvelopeSnapshot, EventHistoryBatch,
};
use volt_client_core::projection::state::ProjectionState;
use volt_client_core::runtime::{InvalidationScope, RuntimeCore};
use volt_model::common::time::TimestampMs;
use volt_model::events::envelope::EventEnvelope;
use volt_model::events::topic::EventTopic;
use volt_model::library::LIBRARY_SEEK_ARTIFACTS_DERIVED_TOPIC;
use volt_model::playback::PLAYBACK_BOOKMARK_UPDATED_TOPIC;

fn event(topic: &str, sequence: u64) -> EventEnvelope {
    EventEnvelope {
        id: Uuid::now_v7(),
        topic: EventTopic::new(topic),
        sequence,
        occurred_at: TimestampMs(sequence),
        correlation_id: None,
        payload: serde_json::json!({ "sequence": sequence }),
    }
}

#[test]
fn apply_to_runtime_invalidates_scopes_for_the_event_topic() {
    let mut projection = ProjectionState::new();
    let mut runtime = RuntimeCore::new(Default::default());

    let scopes =
        projection.apply_to_runtime(event(PLAYBACK_BOOKMARK_UPDATED_TOPIC, 1), &mut runtime);

    assert_eq!(
        scopes,
        vec![
            InvalidationScope::Playback,
            InvalidationScope::Personalization,
            InvalidationScope::Audit
        ]
    );
    assert!(
        runtime
            .connection_snapshot()
            .invalidated_scopes
            .contains(&InvalidationScope::Personalization)
    );
}

#[test]
fn apply_to_runtime_invalidates_artifact_scope_for_artifact_events() {
    let mut projection = ProjectionState::new();
    let mut runtime = RuntimeCore::new(Default::default());

    let scopes =
        projection.apply_to_runtime(event(LIBRARY_SEEK_ARTIFACTS_DERIVED_TOPIC, 1), &mut runtime);

    assert_eq!(
        scopes,
        vec![
            InvalidationScope::Artifacts,
            InvalidationScope::Library,
            InvalidationScope::Audit
        ]
    );
}

#[test]
fn apply_all_to_runtime_returns_unique_scopes_for_event_history() {
    let mut projection = ProjectionState::new();
    let mut runtime = RuntimeCore::new(Default::default());

    let scopes = projection.apply_all_to_runtime(
        [
            event("library.root_added", 1),
            event(PLAYBACK_BOOKMARK_UPDATED_TOPIC, 2),
        ],
        &mut runtime,
    );

    assert_eq!(
        scopes,
        vec![
            InvalidationScope::Library,
            InvalidationScope::LibraryRoots,
            InvalidationScope::Playback,
            InvalidationScope::Personalization,
            InvalidationScope::Audit,
        ]
    );
}

#[test]
fn latest_sequence_returns_highest_seen_sequence_after_history_pruning() {
    let mut projection = ProjectionState::with_retained_event_limit(2);

    projection.apply(event("library.root_added", 3));
    projection.apply(event("library.root_added", 1));
    projection.apply(event("library.root_added", 2));

    assert_eq!(projection.latest_sequence(), Some(3));
}

#[test]
fn apply_retains_only_the_configured_number_of_events() {
    let mut projection = ProjectionState::with_retained_event_limit(2);

    projection.apply(event("library.root_added", 1));
    projection.apply(event("library.root_scanned", 2));
    projection.apply(event("playback.started", 3));

    let sequences: Vec<u64> = projection.events().map(|event| event.sequence).collect();
    assert_eq!(sequences, vec![2, 3]);
}

#[test]
fn event_snapshot_converts_graphql_event_fields_into_canonical_envelope() {
    let id = Uuid::now_v7();
    let correlation_id = Uuid::now_v7();
    let snapshot = EventEnvelopeSnapshot {
        id: id.to_string(),
        topic: "library.root_added".to_string(),
        sequence: 42,
        occurred_at_ms: 1_234,
        correlation_id: Some(correlation_id.to_string()),
        payload_json: r#"{"libraryId":"movies"}"#.to_string(),
    };

    let event = EventEnvelope::try_from(snapshot).expect("snapshot should convert");

    assert_eq!(event.id, id);
    assert_eq!(event.topic.0, "library.root_added");
    assert_eq!(event.sequence, 42);
    assert_eq!(event.occurred_at, TimestampMs(1_234));
    assert_eq!(event.correlation_id, Some(correlation_id));
    assert_eq!(event.payload, serde_json::json!({ "libraryId": "movies" }));
}

#[test]
fn event_snapshot_rejects_invalid_payload_json() {
    let snapshot = EventEnvelopeSnapshot {
        id: Uuid::now_v7().to_string(),
        topic: "library.root_added".to_string(),
        sequence: 42,
        occurred_at_ms: 1_234,
        correlation_id: None,
        payload_json: "{not-json".to_string(),
    };

    let error = EventEnvelope::try_from(snapshot).expect_err("invalid payload should fail");

    assert_eq!(error.to_string(), "invalid event payload JSON");
}

#[test]
fn event_history_batch_converts_graphql_history_into_canonical_events() {
    let id = Uuid::now_v7();
    let data = serde_json::json!({
        "eventHistory": [{
            "id": id.to_string(),
            "topic": "library.root_added",
            "sequence": 9,
            "occurredAtMs": 1234,
            "correlationId": null,
            "payloadJson": "{\"rootId\":\"root-1\"}"
        }]
    });

    let (_, events) = EventHistoryBatch::from_graphql_data(&data)
        .expect("event history should decode")
        .into_parts();

    assert_eq!(events[0].sequence, 9);
}

#[test]
fn event_history_batch_rejects_missing_event_history_field() {
    let error = EventHistoryBatch::from_graphql_data(&serde_json::json!({}))
        .expect_err("missing eventHistory should fail");

    assert_eq!(
        error.to_string(),
        "GraphQL eventHistory response did not include eventHistory"
    );
}

#[test]
fn client_invalidation_history_batch_converts_graphql_scopes_into_runtime_scopes() {
    let data = serde_json::json!({
        "clientInvalidationHistory": [{
            "sequence": 12,
            "occurredAtMs": 3456,
            "scopes": ["LIBRARY", "LIBRARY_ROOTS", "ARTIFACTS"]
        }]
    });

    let (_, invalidations) = ClientInvalidationHistoryBatch::from_graphql_data(&data)
        .expect("client invalidation history should decode")
        .into_parts();
    let mut projection = ProjectionState::new();
    let mut runtime = RuntimeCore::new(Default::default());

    let scopes = projection.apply_client_invalidations_to_runtime(invalidations, &mut runtime);

    assert_eq!(
        scopes,
        vec![
            InvalidationScope::Library,
            InvalidationScope::LibraryRoots,
            InvalidationScope::Artifacts
        ]
    );
    assert_eq!(projection.latest_sequence(), Some(12));
}

#[test]
fn client_invalidation_history_batch_rejects_missing_history_field() {
    let error = ClientInvalidationHistoryBatch::from_graphql_data(&serde_json::json!({}))
        .expect_err("missing clientInvalidationHistory should fail");

    assert_eq!(
        error.to_string(),
        "GraphQL clientInvalidationHistory response did not include clientInvalidationHistory"
    );
}
