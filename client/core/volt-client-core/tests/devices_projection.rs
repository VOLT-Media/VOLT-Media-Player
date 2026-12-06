use volt_client_core::devices::projection::{
    CurrentDeviceSnapshot, DeviceActivePlaybackSessionSnapshot, DeviceCapabilitySnapshot,
    DeviceClientCapabilitiesSnapshot, DeviceEventHistoryBatch, DeviceEventKindSnapshot,
    DeviceEventSnapshot, DeviceListSnapshot, DevicePlaybackSessionSnapshot,
    DevicePlaybackStateSnapshot, DeviceProjectionState, DeviceSessionSnapshot, DeviceSnapshot,
    DeviceStreamDeliverySnapshot, DeviceStreamLeaseSnapshot, DeviceStreamRouteScopeSnapshot,
};

fn device(id: &str, name: &str, custom_name: Option<&str>) -> DeviceSnapshot {
    DeviceSnapshot {
        id: id.to_string(),
        name: name.to_string(),
        custom_name: custom_name.map(str::to_string),
        platform: "tvOS".to_string(),
        capabilities: vec![DeviceCapabilitySnapshot::BrowserPlayback],
        client_capabilities: Some(DeviceClientCapabilitiesSnapshot {
            playable_media_types: vec!["Video".to_string()],
            supported_commands: vec!["play".to_string(), "pause".to_string()],
            supports_media_control: true,
            supports_persistent_identifier: true,
            device_profile: None,
            app_store_url: Some("https://example.test/app".to_string()),
            icon_url: Some("https://example.test/icon.png".to_string()),
        }),
        sessions: vec![DeviceSessionSnapshot {
            id: "session-1".to_string(),
            device_id: id.to_string(),
            revoked: false,
        }],
        active_playback_sessions: Vec::new(),
    }
}

fn active_playback_session(device_id: &str) -> DeviceActivePlaybackSessionSnapshot {
    DeviceActivePlaybackSessionSnapshot {
        session: DevicePlaybackSessionSnapshot {
            id: "playback-1".to_string(),
            device_id: device_id.to_string(),
            playable_ref: "movie:movie-1".to_string(),
            state: DevicePlaybackStateSnapshot::Active,
            position_ms: 12_000,
            is_paused: false,
            is_muted: false,
            volume_level: Some(80),
            updated_at_ms: 1_700,
            last_activity_at_ms: 1_700,
            active_lease_id: Some("lease-1".to_string()),
            active_lease_expires_at_ms: Some(2_700),
        },
        lease: DeviceStreamLeaseSnapshot {
            id: "lease-1".to_string(),
            playback_session_id: "playback-1".to_string(),
            route_scope: DeviceStreamRouteScopeSnapshot::Hls,
            media_time_origin_ms: 0,
            requested_position_ms: 12_000,
            expires_at_ms: 2_700,
        },
        delivery: DeviceStreamDeliverySnapshot {
            file_url: None,
            master_manifest_url: Some("/media/leases/lease-1/master.m3u8".to_string()),
            variant_manifest_url: Some("/media/leases/lease-1/variant.m3u8".to_string()),
        },
    }
}

fn event(
    sequence: u64,
    event_kind: DeviceEventKindSnapshot,
    device_id: &str,
    device: Option<DeviceSnapshot>,
) -> DeviceEventSnapshot {
    DeviceEventSnapshot {
        sequence,
        occurred_at_ms: sequence * 100,
        event_kind,
        device_id: device_id.to_string(),
        device,
    }
}

fn device_payload(id: &str, name: &str, custom_name: Option<&str>) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "name": name,
        "customName": custom_name,
        "platform": "tvOS",
        "capabilities": ["BROWSER_PLAYBACK"],
        "clientCapabilities": {
            "playableMediaTypes": ["Video"],
            "supportedCommands": ["play", "pause"],
            "supportsMediaControl": true,
            "supportsPersistentIdentifier": true,
            "deviceProfile": null,
            "appStoreUrl": "https://example.test/app",
            "iconUrl": "https://example.test/icon.png"
        },
        "sessions": [{
            "id": "session-1",
            "deviceId": id,
            "revoked": false
        }],
        "activePlaybackSessions": []
    })
}

#[test]
fn current_device_snapshot_decodes_graphql_response() {
    let data = serde_json::json!({
        "currentDevice": device_payload("device-1", "Living Room", None)
    });

    let snapshot =
        CurrentDeviceSnapshot::from_graphql_data(&data).expect("current device should decode");

    assert_eq!(
        snapshot
            .current_device
            .as_ref()
            .map(|device| device.name.as_str()),
        Some("Living Room")
    );
}

#[test]
fn current_device_snapshot_allows_null_current_device() {
    let snapshot = CurrentDeviceSnapshot::from_graphql_data(&serde_json::json!({
        "currentDevice": null
    }))
    .expect("null current device should decode");

    assert_eq!(snapshot.current_device, None);
}

#[test]
fn device_list_snapshot_decodes_current_device_and_devices() {
    let data = serde_json::json!({
        "currentDevice": device_payload("device-1", "Living Room", None),
        "devices": [
            device_payload("device-1", "Living Room", None),
            device_payload("device-2", "Bedroom", Some("TV"))
        ]
    });

    let snapshot = DeviceListSnapshot::from_graphql_data(&data).expect("devices should decode");

    assert_eq!(snapshot.devices.len(), 2);
    assert_eq!(
        snapshot
            .devices
            .get(1)
            .and_then(|device| device.custom_name.as_deref()),
        Some("TV")
    );
}

#[test]
fn device_snapshot_decodes_mutation_graphql_response() {
    let data = serde_json::json!({
        "setDeviceCustomName": device_payload("device-2", "Bedroom", Some("Guest Room"))
    });

    let snapshot =
        DeviceSnapshot::from_set_custom_name_graphql_data(&data).expect("device should decode");

    assert_eq!(snapshot.custom_name.as_deref(), Some("Guest Room"));
}

#[test]
fn device_snapshot_rejects_missing_mutation_field() {
    let error = DeviceSnapshot::from_update_capabilities_graphql_data(&serde_json::json!({}))
        .expect_err("missing mutation field should fail");

    assert_eq!(
        error.to_string(),
        "GraphQL response did not include updateDeviceCapabilities"
    );
}

#[test]
fn device_projection_can_bootstrap_from_current_devices() {
    let mut projection = DeviceProjectionState::default();

    let mut living_room = device("device-1", "Living Room", None);
    living_room
        .active_playback_sessions
        .push(active_playback_session("device-1"));

    projection.replace_devices([living_room, device("device-2", "Bedroom", Some("TV"))]);

    assert_eq!(projection.len(), 2);
    assert_eq!(
        projection
            .get("device-2")
            .expect("projected device")
            .device
            .custom_name
            .as_deref(),
        Some("TV")
    );
    assert_eq!(
        projection
            .get("device-1")
            .expect("projected device")
            .device
            .active_playback_sessions[0]
            .delivery
            .variant_manifest_url
            .as_deref(),
        Some("/media/leases/lease-1/variant.m3u8")
    );
}

#[test]
fn device_projection_applies_rename_events() {
    let mut projection = DeviceProjectionState::default();

    assert!(projection.apply_event(event(
        1,
        DeviceEventKindSnapshot::Renamed,
        "device-1",
        Some(device("device-1", "Bedroom TV", None)),
    )));

    let projected = projection.get("device-1").expect("projected device");
    assert_eq!(projected.sequence, 1);
    assert_eq!(projected.device.name, "Bedroom TV");
    assert_eq!(projection.latest_sequence(), Some(1));
}

#[test]
fn device_projection_applies_capability_events() {
    let mut projection = DeviceProjectionState::default();

    assert!(projection.apply_event(event(
        2,
        DeviceEventKindSnapshot::CapabilitiesUpdated,
        "device-1",
        Some(device("device-1", "Bedroom TV", Some("Bedroom"))),
    )));

    let projected = projection.get("device-1").expect("projected device");
    let capabilities = projected
        .device
        .client_capabilities
        .as_ref()
        .expect("client capabilities");
    assert_eq!(capabilities.supported_commands, vec!["play", "pause"]);
    assert!(capabilities.supports_media_control);
}

#[test]
fn device_projection_ignores_stale_events_for_existing_devices() {
    let mut projection = DeviceProjectionState::default();

    assert!(projection.apply_event(event(
        4,
        DeviceEventKindSnapshot::CustomNameUpdated,
        "device-1",
        Some(device("device-1", "Bedroom TV", Some("Bedroom"))),
    )));
    assert!(!projection.apply_event(event(
        3,
        DeviceEventKindSnapshot::Renamed,
        "device-1",
        Some(device("device-1", "Old Name", None)),
    )));

    let projected = projection.get("device-1").expect("projected device");
    assert_eq!(projected.sequence, 4);
    assert_eq!(projected.device.name, "Bedroom TV");
    assert_eq!(projected.device.custom_name.as_deref(), Some("Bedroom"));
    assert_eq!(projection.latest_sequence(), Some(4));
}

#[test]
fn device_projection_removes_devices_for_delete_events() {
    let mut projection = DeviceProjectionState::default();

    projection.replace_device(device("device-1", "Bedroom TV", None));
    assert!(projection.apply_event(event(5, DeviceEventKindSnapshot::Deleted, "device-1", None,)));

    assert!(projection.get("device-1").is_none());
    assert!(projection.is_empty());
    assert_eq!(projection.latest_sequence(), Some(5));
}

#[test]
fn device_event_history_batch_decodes_graphql_history() {
    let data = serde_json::json!({
        "deviceEventHistory": [{
            "sequence": 7,
            "occurredAtMs": 700,
            "eventKind": "RENAMED",
            "deviceId": "device-1",
            "device": {
                "id": "device-1",
                "name": "Bedroom TV",
                "customName": null,
                "platform": "tvOS",
                "capabilities": ["BROWSER_PLAYBACK"],
                "clientCapabilities": {
                    "playableMediaTypes": ["Video"],
                    "supportedCommands": ["play", "pause"],
                    "supportsMediaControl": true,
                    "supportsPersistentIdentifier": true,
                    "appStoreUrl": "https://example.test/app",
                    "iconUrl": "https://example.test/icon.png"
                },
                "sessions": [{
                    "id": "session-1",
                    "deviceId": "device-1",
                    "revoked": false
                }],
                "activePlaybackSessions": [{
                    "session": {
                        "id": "playback-1",
                        "deviceId": "device-1",
                        "playableRef": "movie:movie-1",
                        "state": "ACTIVE",
                        "positionMs": 12000,
                        "isPaused": false,
                        "isMuted": false,
                        "volumeLevel": 80,
                        "updatedAtMs": 1700,
                        "lastActivityAtMs": 1700,
                        "activeLeaseId": "lease-1",
                        "activeLeaseExpiresAtMs": 2700
                    },
                    "lease": {
                        "id": "lease-1",
                        "playbackSessionId": "playback-1",
                        "routeScope": "HLS",
                        "mediaTimeOriginMs": 0,
                        "requestedPositionMs": 12000,
                        "expiresAtMs": 2700
                    },
                    "delivery": {
                        "fileUrl": null,
                        "masterManifestUrl": "/media/leases/lease-1/master.m3u8",
                        "variantManifestUrl": "/media/leases/lease-1/variant.m3u8"
                    }
                }]
            }
        }]
    });

    let (_, events) = DeviceEventHistoryBatch::from_graphql_data(&data)
        .expect("history should decode")
        .into_parts();

    assert_eq!(events[0].sequence, 7);
    assert_eq!(events[0].event_kind, DeviceEventKindSnapshot::Renamed);
    assert_eq!(
        events[0].device.as_ref().map(|device| device.name.as_str()),
        Some("Bedroom TV")
    );
    assert_eq!(
        events[0]
            .device
            .as_ref()
            .and_then(|device| device.active_playback_sessions.first())
            .map(|active| active.lease.route_scope),
        Some(DeviceStreamRouteScopeSnapshot::Hls)
    );
}

#[test]
fn device_event_history_batch_decodes_deleted_device_history() {
    let data = serde_json::json!({
        "deviceEventHistory": [{
            "sequence": 8,
            "occurredAtMs": 800,
            "eventKind": "DELETED",
            "deviceId": "device-1",
            "device": null
        }]
    });

    let (_, events) = DeviceEventHistoryBatch::from_graphql_data(&data)
        .expect("history should decode")
        .into_parts();

    assert_eq!(events[0].event_kind, DeviceEventKindSnapshot::Deleted);
    assert!(events[0].device.is_none());
}

#[test]
fn device_event_history_batch_rejects_missing_field() {
    let error = DeviceEventHistoryBatch::from_graphql_data(&serde_json::json!({}))
        .expect_err("missing history field should fail");

    assert_eq!(
        error.to_string(),
        "GraphQL deviceEventHistory response did not include deviceEventHistory"
    );
}
