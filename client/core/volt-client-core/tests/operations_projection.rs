use volt_client_core::operations::projection::{
    EventLogStatsQuerySnapshot, HardwareAccelerationDecodePolicySnapshot,
    HardwareAccelerationPolicyModeSnapshot, HardwareAccelerationRecommendationSnapshot,
    HardwareAccelerationSelectionReasonSnapshot, HardwareAccelerationStackKindSnapshot,
    HardwareAccelerationStatusQuerySnapshot, HardwareAccelerationStatusSnapshot,
    HardwareAccelerationValidationStateSnapshot, HistoryResolutionSnapshot,
    MediaHardwareAccelerationSnapshot, MediaRuntimeStateSnapshot, MediaRuntimeStatusQuerySnapshot,
    OperationsDashboardQuerySnapshot, OperationsEventHistoryBatch, OperationsEventKindSnapshot,
    OperationsEventSnapshot, OperationsProjectionState, RequestHistoryQuerySnapshot,
    ResourceHistoryQuerySnapshot, RevalidateHardwareAccelerationSnapshot,
    SetHardwareAccelerationPolicySnapshot,
};

fn hardware_status(
    policy_mode: HardwareAccelerationPolicyModeSnapshot,
    selection_reason: HardwareAccelerationSelectionReasonSnapshot,
) -> HardwareAccelerationStatusSnapshot {
    HardwareAccelerationStatusSnapshot {
        policy_mode,
        decode_policy: HardwareAccelerationDecodePolicySnapshot {
            hardware_decoding_codecs: vec!["h264".to_string(), "hevc".to_string()],
        },
        recommendation: HardwareAccelerationRecommendationSnapshot { selection_reason },
    }
}

fn event(
    sequence: u64,
    event_kind: OperationsEventKindSnapshot,
    policy_mode: HardwareAccelerationPolicyModeSnapshot,
    selection_reason: HardwareAccelerationSelectionReasonSnapshot,
) -> OperationsEventSnapshot {
    OperationsEventSnapshot {
        sequence,
        occurred_at_ms: sequence * 100,
        event_kind,
        hardware_acceleration_status: hardware_status(policy_mode, selection_reason),
    }
}

#[test]
fn operations_projection_applies_hardware_acceleration_policy_events() {
    let mut projection = OperationsProjectionState::default();
    let event = event(
        1,
        OperationsEventKindSnapshot::HardwareAccelerationPolicyChanged,
        HardwareAccelerationPolicyModeSnapshot::ForceStack,
        HardwareAccelerationSelectionReasonSnapshot::ForcedStackSelected,
    );

    assert!(projection.apply_event(event));

    let projected = projection
        .hardware_acceleration_status()
        .expect("hardware acceleration status");
    assert_eq!(projected.sequence, 1);
    assert_eq!(
        projected.status.policy_mode,
        HardwareAccelerationPolicyModeSnapshot::ForceStack
    );
    assert_eq!(projection.latest_sequence(), Some(1));
}

#[test]
fn operations_projection_applies_revalidation_events() {
    let mut projection = OperationsProjectionState::default();
    let event = event(
        2,
        OperationsEventKindSnapshot::HardwareAccelerationRevalidated,
        HardwareAccelerationPolicyModeSnapshot::Automatic,
        HardwareAccelerationSelectionReasonSnapshot::AutomaticHighestRankedValidated,
    );

    assert!(projection.apply_event(event));

    let projected = projection
        .hardware_acceleration_status()
        .expect("hardware acceleration status");
    assert_eq!(
        projected.event_kind,
        OperationsEventKindSnapshot::HardwareAccelerationRevalidated
    );
    assert_eq!(
        projected.status.recommendation.selection_reason,
        HardwareAccelerationSelectionReasonSnapshot::AutomaticHighestRankedValidated
    );
}

#[test]
fn operations_projection_ignores_stale_hardware_acceleration_status_events() {
    let mut projection = OperationsProjectionState::default();
    let newer = event(
        5,
        OperationsEventKindSnapshot::HardwareAccelerationRevalidated,
        HardwareAccelerationPolicyModeSnapshot::Automatic,
        HardwareAccelerationSelectionReasonSnapshot::AutomaticPersistedRecommendation,
    );
    let older = event(
        4,
        OperationsEventKindSnapshot::HardwareAccelerationPolicyChanged,
        HardwareAccelerationPolicyModeSnapshot::SoftwareOnly,
        HardwareAccelerationSelectionReasonSnapshot::PolicySoftwareOnly,
    );

    assert!(projection.apply_event(newer));
    assert!(!projection.apply_event(older));

    let projected = projection
        .hardware_acceleration_status()
        .expect("hardware acceleration status");
    assert_eq!(projected.sequence, 5);
    assert_eq!(
        projected.status.policy_mode,
        HardwareAccelerationPolicyModeSnapshot::Automatic
    );
    assert_eq!(projection.latest_sequence(), Some(5));
}

#[test]
fn operations_event_history_batch_decodes_graphql_history() {
    let data = serde_json::json!({
        "operationsEventHistory": [{
            "sequence": 8,
            "occurredAtMs": 800,
            "eventKind": "HARDWARE_ACCELERATION_POLICY_CHANGED",
            "hardwareAccelerationStatus": {
                "policyMode": "SOFTWARE_ONLY",
                "decodePolicy": {
                    "hardwareDecodingCodecs": ["h264"]
                },
                "recommendation": {
                    "selectionReason": "POLICY_SOFTWARE_ONLY"
                }
            }
        }]
    });

    let (_, events) = OperationsEventHistoryBatch::from_graphql_data(&data)
        .expect("history should decode")
        .into_parts();

    assert_eq!(events[0].sequence, 8);
    assert_eq!(
        events[0].event_kind,
        OperationsEventKindSnapshot::HardwareAccelerationPolicyChanged
    );
    assert_eq!(
        events[0].hardware_acceleration_status.policy_mode,
        HardwareAccelerationPolicyModeSnapshot::SoftwareOnly
    );
}

#[test]
fn operations_event_history_batch_rejects_missing_field() {
    let error = OperationsEventHistoryBatch::from_graphql_data(&serde_json::json!({}))
        .expect_err("missing history field should fail");

    assert_eq!(
        error.to_string(),
        "GraphQL operationsEventHistory response did not include operationsEventHistory"
    );
}

#[test]
fn operations_dashboard_query_snapshot_decodes_graphql_dashboard() {
    let data = serde_json::json!({
        "operationsDashboard": {
            "generatedAtMs": 1200,
            "resources": {
                "cpuPercent": 18.5,
                "memoryUsedBytes": 1_024,
                "memoryTotalBytes": 2_048,
                "diskUsedBytes": 3_072,
                "diskTotalBytes": 4_096,
                "rxBytesPerSec": 12.25,
                "txBytesPerSec": 6.5
            },
            "requests": {
                "requestsPerMinute": 42.0,
                "errorsPerMinute": 1.0,
                "p50DurationMs": 11.0,
                "p95DurationMs": 29.0
            },
            "health": {
                "databaseOk": true,
                "samplerHealthy": true,
                "exporterEnabled": false,
                "lastSamplerErrorAtMs": null,
                "lastSuccessfulFlushAtMs": 1180
            },
            "streaming": {
                "activeDirectFileSessions": 1,
                "activeHlsRemuxSessions": 2,
                "activeHlsTranscodeSessions": 3,
                "activeHlsWorkers": 4,
                "workerLimit": 5,
                "workspaceUsageBytes": 6_000,
                "workspaceBudgetBytes": 7_000,
                "hlsWorkerReadyLatencyMs": 8.5,
                "transcodeStartsTotal": 9,
                "transcodeFailuresTotal": 10,
                "seekRestartsTotal": 11,
                "seekArtifactsReady": 12,
                "seekArtifactsPending": 13,
                "seekArtifactsFailed": 14,
                "seekArtifactFailuresTotal": 15,
                "workerCapacityRejectionsTotal": 16,
                "subtitleArtifactFailuresTotal": 17,
                "hlsWorkspaceCleanupsTotal": 18
            }
        }
    });

    let snapshot = OperationsDashboardQuerySnapshot::from_graphql_data(&data)
        .expect("dashboard should decode");

    assert_eq!(snapshot.operations_dashboard.generated_at_ms, 1200);
    assert_eq!(
        snapshot.operations_dashboard.streaming.active_hls_workers,
        4
    );
    assert_eq!(
        snapshot
            .operations_dashboard
            .health
            .last_successful_flush_at_ms,
        Some(1180)
    );
}

#[test]
fn event_log_stats_query_snapshot_decodes_graphql_retention_state() {
    let data = serde_json::json!({
        "eventLogStats": {
            "retainedEventCount": 42,
            "oldestRetainedSequence": 3,
            "oldestRetainedOccurredAtMs": 1000,
            "newestRetainedSequence": 44,
            "newestRetainedOccurredAtMs": 5000,
            "nextLiveSequence": 45,
            "databaseFileSizeBytes": 8192
        }
    });

    let snapshot =
        EventLogStatsQuerySnapshot::from_graphql_data(&data).expect("stats should decode");

    assert_eq!(snapshot.event_log_stats.retained_event_count, 42);
    assert_eq!(snapshot.event_log_stats.oldest_retained_sequence, Some(3));
    assert_eq!(snapshot.event_log_stats.next_live_sequence, 45);
}

#[test]
fn resource_history_query_snapshot_decodes_graphql_history() {
    let data = serde_json::json!({
        "resourceHistory": {
            "resolution": "MINUTE",
            "points": [{
                "occurredAtMs": 1000,
                "cpuPercent": 12.0,
                "memoryUsedBytes": 100,
                "memoryTotalBytes": 200,
                "diskUsedBytes": 300,
                "diskTotalBytes": 400,
                "rxBytesPerSec": 5.0,
                "txBytesPerSec": 6.0
            }]
        }
    });

    let snapshot =
        ResourceHistoryQuerySnapshot::from_graphql_data(&data).expect("history should decode");

    assert_eq!(
        snapshot.resource_history.resolution,
        HistoryResolutionSnapshot::Minute
    );
    assert_eq!(snapshot.resource_history.points[0].memory_total_bytes, 200);
}

#[test]
fn request_history_query_snapshot_decodes_graphql_history() {
    let data = serde_json::json!({
        "requestHistory": {
            "resolution": "HOUR",
            "points": [{
                "occurredAtMs": 2000,
                "requestCount": 20,
                "errorCount": 2,
                "averageDurationMs": 14.0,
                "minDurationMs": 3.0,
                "maxDurationMs": 41.0
            }]
        }
    });

    let snapshot =
        RequestHistoryQuerySnapshot::from_graphql_data(&data).expect("history should decode");

    assert_eq!(
        snapshot.request_history.resolution,
        HistoryResolutionSnapshot::Hour
    );
    assert_eq!(snapshot.request_history.points[0].error_count, 2);
}

#[test]
fn operations_dashboard_query_snapshot_rejects_missing_field() {
    let error = OperationsDashboardQuerySnapshot::from_graphql_data(&serde_json::json!({}))
        .expect_err("missing dashboard field should fail");

    assert_eq!(
        error.to_string(),
        "GraphQL response did not include operationsDashboard"
    );
}

#[test]
fn media_runtime_status_query_snapshot_decodes_backend_capabilities() {
    let data = serde_json::json!({
        "mediaRuntimeStatus": {
            "state": "READY",
            "lastValidatedAtMs": 3000,
            "probe": media_backend_status("FFPROBE_PROCESS", "NONE"),
            "subtitleArtifacts": media_backend_status("FFMPEG_PROCESS", "VAAPI"),
            "streamWorker": media_backend_status("FFMPEG_PROCESS", "VIDEO_TOOLBOX")
        }
    });

    let snapshot =
        MediaRuntimeStatusQuerySnapshot::from_graphql_data(&data).expect("status should decode");

    assert_eq!(
        snapshot.media_runtime_status.state,
        MediaRuntimeStateSnapshot::Ready
    );
    assert_eq!(
        snapshot
            .media_runtime_status
            .stream_worker
            .hardware_acceleration,
        MediaHardwareAccelerationSnapshot::VideoToolbox
    );
    assert!(
        snapshot
            .media_runtime_status
            .subtitle_artifacts
            .capabilities
            .can_extract_embedded_text_subtitles
    );
}

#[test]
fn hardware_acceleration_status_query_snapshot_decodes_stack_status() {
    let data = serde_json::json!({
        "hardwareAccelerationStatus": {
            "state": "READY",
            "policyMode": "FORCE_STACK",
            "forcedStackKind": "VAAPI",
            "decodePolicy": detailed_decode_policy(),
            "validationInProgress": false,
            "recommendation": detailed_recommendation("FULL_HARDWARE", "VAAPI"),
            "stacks": [{
                "stackKind": "VAAPI",
                "validationState": "VALIDATED",
                "applicable": true,
                "deviceName": "Intel UHD",
                "devicePath": "/dev/dri/renderD128",
                "supportsFullHardware": true,
                "supportsEncodeOnlyHybrid": true,
                "supportsH264Encode": true,
                "supportsHevcEncode": true,
                "supportsAv1Encode": false,
                "supportsResize": true,
                "supportsHdrTonemap": false,
                "supportsDeinterlace": true,
                "activeWorkers": 1,
                "softLimit": 2,
                "atCapacity": false,
                "quarantineUntilMs": null,
                "lastValidatedAtMs": 2900,
                "recentStartupFailures": 0,
                "lastErrorSummary": null
            }]
        }
    });

    let snapshot = HardwareAccelerationStatusQuerySnapshot::from_graphql_data(&data)
        .expect("status should decode");

    assert_eq!(
        snapshot.hardware_acceleration_status.forced_stack_kind,
        Some(HardwareAccelerationStackKindSnapshot::Vaapi)
    );
    assert_eq!(
        snapshot.hardware_acceleration_status.stacks[0].validation_state,
        HardwareAccelerationValidationStateSnapshot::Validated
    );
}

#[test]
fn revalidate_hardware_acceleration_snapshot_decodes_mutation_payload() {
    let data = serde_json::json!({
        "revalidateHardwareAcceleration": {
            "state": "DEGRADED",
            "policyMode": "AUTOMATIC",
            "validationInProgress": true,
            "recommendation": {
                "selectionReason": "AUTOMATIC_VALIDATION_PENDING",
                "summary": "Validation is running"
            }
        }
    });

    let snapshot = RevalidateHardwareAccelerationSnapshot::from_graphql_data(&data)
        .expect("mutation should decode");

    assert_eq!(
        snapshot
            .revalidate_hardware_acceleration
            .recommendation
            .selection_reason,
        HardwareAccelerationSelectionReasonSnapshot::AutomaticValidationPending
    );
}

#[test]
fn set_hardware_acceleration_policy_snapshot_decodes_mutation_payload() {
    let data = serde_json::json!({
        "setHardwareAccelerationPolicy": {
            "state": "READY",
            "policyMode": "SOFTWARE_ONLY",
            "forcedStackKind": null,
            "decodePolicy": detailed_decode_policy(),
            "recommendation": detailed_recommendation("SOFTWARE_ONLY", serde_json::Value::Null)
        }
    });

    let snapshot = SetHardwareAccelerationPolicySnapshot::from_graphql_data(&data)
        .expect("mutation should decode");

    assert_eq!(
        snapshot.set_hardware_acceleration_policy.policy_mode,
        HardwareAccelerationPolicyModeSnapshot::SoftwareOnly
    );
}

fn media_backend_status(
    backend_kind: &'static str,
    hardware_acceleration: &'static str,
) -> serde_json::Value {
    serde_json::json!({
        "state": "READY",
        "backendKind": backend_kind,
        "binaryPath": "/usr/bin/ffmpeg",
        "version": "6.1",
        "hardwareAcceleration": hardware_acceleration,
        "capabilities": {
            "canProbeSources": true,
            "canExtractEmbeddedTextSubtitles": true,
            "canHlsRemux": true,
            "canHlsTranscode": true,
            "canHardwareAccelerateHlsTranscode": hardware_acceleration != "NONE",
            "supportedHardwareAccelerations": ["NONE", "VAAPI", "VIDEO_TOOLBOX"]
        },
        "lastErrorSummary": null
    })
}

fn detailed_decode_policy() -> serde_json::Value {
    serde_json::json!({
        "hardwareDecodingCodecs": ["h264", "hevc"],
        "enableDecodingColorDepth10Hevc": true,
        "enableDecodingColorDepth10Vp9": false,
        "enableDecodingColorDepth10HevcRext": false,
        "enableDecodingColorDepth12HevcRext": false
    })
}

fn detailed_recommendation(
    mode: &'static str,
    stack_kind: impl Into<serde_json::Value>,
) -> serde_json::Value {
    serde_json::json!({
        "executionPath": {
            "mode": mode,
            "stackKind": stack_kind.into(),
            "deviceName": null,
            "devicePath": null
        },
        "selectionReason": "POLICY_SOFTWARE_ONLY",
        "summary": "Policy selected"
    })
}
