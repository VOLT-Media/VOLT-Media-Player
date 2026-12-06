use volt_client_core::devices::graphql::{
    DELETE_DEVICE_MUTATION, DEVICE_EVENT_HISTORY_QUERY, DEVICE_EVENTS_SUBSCRIPTION,
    LOAD_CURRENT_DEVICE_QUERY, LOAD_DEVICE_QUERY, LOAD_DEVICES_QUERY,
    RENAME_CURRENT_DEVICE_MUTATION, SET_DEVICE_CUSTOM_NAME_MUTATION,
    UPDATE_DEVICE_CAPABILITIES_MUTATION,
};
use volt_client_core::devices::projection::DeviceSnapshot;

#[test]
fn load_current_device_query_requests_capabilities_and_sessions() {
    assert!(LOAD_CURRENT_DEVICE_QUERY.contains("currentDevice"));
    assert!(LOAD_CURRENT_DEVICE_QUERY.contains("clientCapabilities"));
    assert!(LOAD_CURRENT_DEVICE_QUERY.contains("sessions"));
    assert!(LOAD_CURRENT_DEVICE_QUERY.contains("$activeWithinMs: Int"));
    assert!(LOAD_CURRENT_DEVICE_QUERY.contains("activePlaybackSessions"));
    assert!(LOAD_CURRENT_DEVICE_QUERY.contains("variantManifestUrl"));
}

#[test]
fn load_device_query_requests_target_device_projection() {
    assert!(LOAD_DEVICE_QUERY.contains("device(deviceId: $deviceId)"));
    assert!(LOAD_DEVICE_QUERY.contains("clientCapabilities"));
    assert!(LOAD_DEVICE_QUERY.contains("sessions"));
    assert!(LOAD_DEVICE_QUERY.contains("activePlaybackSessions"));
    assert!(LOAD_DEVICE_QUERY.contains("playableRef"));
}

#[test]
fn load_devices_query_requests_current_and_known_devices() {
    assert!(LOAD_DEVICES_QUERY.contains("currentDevice"));
    assert!(LOAD_DEVICES_QUERY.contains("devices"));
    assert!(LOAD_DEVICES_QUERY.contains("customName"));
    assert!(LOAD_DEVICES_QUERY.contains("activePlaybackSessions"));
    assert!(LOAD_DEVICES_QUERY.contains("activeLeaseExpiresAtMs"));
}

#[test]
fn device_events_subscription_requests_replayable_device_event_shape() {
    assert!(DEVICE_EVENTS_SUBSCRIPTION.contains("deviceEvents"));
    assert!(DEVICE_EVENTS_SUBSCRIPTION.contains("eventKind"));
    assert!(DEVICE_EVENTS_SUBSCRIPTION.contains("deviceId"));
}

#[test]
fn device_event_history_query_requests_reconnectable_device_event_shape() {
    assert!(DEVICE_EVENT_HISTORY_QUERY.contains("deviceEventHistory"));
    assert!(DEVICE_EVENT_HISTORY_QUERY.contains("DeviceEventHistoryInputType"));
    assert!(DEVICE_EVENT_HISTORY_QUERY.contains("clientCapabilities"));
}

#[test]
fn rename_current_device_mutation_returns_device_identity() {
    assert!(RENAME_CURRENT_DEVICE_MUTATION.contains("renameCurrentDevice"));
    assert!(RENAME_CURRENT_DEVICE_MUTATION.contains("capabilities"));
}

#[test]
fn rename_current_device_decoder_reads_semantic_response_field() {
    let data = serde_json::json!({
        "renameCurrentDevice": {
            "id": "device-1",
            "name": "Bedroom TV",
            "customName": null,
            "platform": "wasm",
            "capabilities": ["BROWSER_PLAYBACK"],
            "clientCapabilities": null,
            "sessions": []
        }
    });

    let device = DeviceSnapshot::from_rename_current_device_graphql_data(&data)
        .expect("renameCurrentDevice payload should decode");

    assert_eq!(device.name, "Bedroom TV");
}

#[test]
fn delete_device_mutation_returns_deleted_device_id() {
    assert!(DELETE_DEVICE_MUTATION.contains("deleteDevice"));
    assert!(DELETE_DEVICE_MUTATION.contains("deviceId"));
}

#[test]
fn set_device_custom_name_mutation_returns_display_identity() {
    assert!(SET_DEVICE_CUSTOM_NAME_MUTATION.contains("setDeviceCustomName"));
    assert!(SET_DEVICE_CUSTOM_NAME_MUTATION.contains("customName"));
}

#[test]
fn update_device_capabilities_mutation_returns_capability_shape() {
    assert!(UPDATE_DEVICE_CAPABILITIES_MUTATION.contains("updateDeviceCapabilities"));
    assert!(UPDATE_DEVICE_CAPABILITIES_MUTATION.contains("clientCapabilities"));
}
