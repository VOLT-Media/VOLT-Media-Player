use std::collections::BTreeMap;

use tempfile::tempdir;
use volt_model::common::time::TimestampMs;
use volt_model::media_runtime::{
    HardwareAccelerationDecodePolicy, HardwareAccelerationExecutionMode,
    HardwareAccelerationPolicyMode, HardwareAccelerationSelectionReason,
    HardwareAccelerationStackKind, HardwareAccelerationStackStatus, HardwareAccelerationStatus,
    HardwareAccelerationValidationState, HardwareDecodeProfileKey, HardwareDecodeProfileStatus,
    TranscodeRequirements,
};

use super::*;
use crate::config::AppConfig;

fn test_service() -> (tempfile::TempDir, HardwareAccelerationService) {
    let temp = tempdir().expect("tempdir");
    let mut config = AppConfig::default();
    config.database_path = temp.path().join("volt.sqlite3");
    config.playback_hls_root_dir = temp.path().join("playback").join("hls");
    config.media_ffmpeg_path = Some(temp.path().join("missing-ffmpeg"));
    (temp, HardwareAccelerationService::from_config(&config))
}

#[test]
fn software_only_policy_forces_software_recommendation() {
    let settings = HardwareAccelerationPolicySettings {
        encoding_profile: EncodingProfile::Normal,
        policy_mode: HardwareAccelerationPolicyMode::SoftwareOnly,
        forced_stack_kind: None,
        decode_policy: HardwareAccelerationDecodePolicy::default(),
        updated_at_ms: 1,
    };
    let status = recommendation_for_status(
        &HardwareAccelerationStatus {
            policy_mode: HardwareAccelerationPolicyMode::SoftwareOnly,
            ..HardwareAccelerationStatus::default()
        },
        &BTreeMap::new(),
    );

    assert_eq!(
        status.selection_reason,
        HardwareAccelerationSelectionReason::PolicySoftwareOnly
    );
    assert_eq!(
        status.execution_path.mode,
        HardwareAccelerationExecutionMode::SoftwareOnly
    );
    assert_eq!(
        settings.policy_mode,
        HardwareAccelerationPolicyMode::SoftwareOnly
    );
}

#[test]
fn nvenc_soft_limit_marks_stack_at_capacity() {
    let mut status = HardwareAccelerationStatus {
        stacks: vec![HardwareAccelerationStackStatus {
            stack_kind: HardwareAccelerationStackKind::Nvenc,
            validation_state: HardwareAccelerationValidationState::Validated,
            applicable: true,
            device_name: None,
            device_path: None,
            supports_full_hardware: true,
            supports_encode_only_hybrid: true,
            supports_h264_encode: true,
            supports_hevc_encode: false,
            supports_av1_encode: false,
            supports_resize: true,
            supports_hdr_tonemap: false,
            supports_deinterlace: false,
            active_workers: 0,
            soft_limit: Some(NVENC_SOFT_LIMIT),
            at_capacity: false,
            quarantine_until_ms: None,
            last_validated_at_ms: None,
            recent_startup_failures: 0,
            last_error_summary: None,
            decode_profiles: Vec::new(),
        }],
        ..HardwareAccelerationStatus::default()
    };
    let overlay = StackRuntimeOverlay {
        active_workers: NVENC_SOFT_LIMIT,
        ..StackRuntimeOverlay::default()
    };
    apply_overlay_to_status(&mut status, HardwareAccelerationStackKind::Nvenc, &overlay);

    assert!(status.stacks[0].at_capacity);
}

#[test]
fn record_worker_started_counts_starting_workers_toward_capacity() {
    let (_temp, service) = test_service();
    {
        let mut state = service.inner.state.write();
        state.status = HardwareAccelerationStatus {
            policy_mode: HardwareAccelerationPolicyMode::Automatic,
            stacks: vec![HardwareAccelerationStackStatus {
                stack_kind: HardwareAccelerationStackKind::Nvenc,
                validation_state: HardwareAccelerationValidationState::Validated,
                applicable: true,
                device_name: Some("nvenc".to_string()),
                device_path: None,
                supports_full_hardware: true,
                supports_encode_only_hybrid: true,
                supports_h264_encode: true,
                supports_hevc_encode: false,
                supports_av1_encode: false,
                supports_resize: true,
                supports_hdr_tonemap: false,
                supports_deinterlace: false,
                active_workers: 0,
                soft_limit: Some(NVENC_SOFT_LIMIT),
                at_capacity: false,
                quarantine_until_ms: None,
                last_validated_at_ms: Some(1),
                recent_startup_failures: 0,
                last_error_summary: None,
                decode_profiles: Vec::new(),
            }],
            ..HardwareAccelerationStatus::default()
        };
        let overlays = state.stack_overlays.clone();
        refresh_recommendation(&mut state.status, &overlays);
    }

    for _ in 0..NVENC_SOFT_LIMIT {
        service.record_worker_started(Some(HardwareAccelerationStackKind::Nvenc));
    }

    let status = service.status();
    assert_eq!(status.stacks[0].active_workers, NVENC_SOFT_LIMIT);
    assert!(status.stacks[0].at_capacity);
    assert_eq!(
        status.recommendation.selection_reason,
        HardwareAccelerationSelectionReason::StackAtCapacity
    );
}

#[test]
fn stack_execution_path_only_uses_full_hardware_for_validated_fixture_profile() {
    let stack = HardwareAccelerationStackStatus {
        stack_kind: HardwareAccelerationStackKind::Nvenc,
        validation_state: HardwareAccelerationValidationState::Validated,
        applicable: true,
        device_name: Some("nvenc".to_string()),
        device_path: None,
        supports_full_hardware: true,
        supports_encode_only_hybrid: true,
        supports_h264_encode: true,
        supports_hevc_encode: true,
        supports_av1_encode: false,
        supports_resize: true,
        supports_hdr_tonemap: false,
        supports_deinterlace: true,
        active_workers: 0,
        soft_limit: Some(NVENC_SOFT_LIMIT),
        at_capacity: false,
        quarantine_until_ms: None,
        last_validated_at_ms: Some(1),
        recent_startup_failures: 0,
        last_error_summary: None,
        decode_profiles: vec![HardwareDecodeProfileStatus {
            profile_key: HardwareDecodeProfileKey::H2648Bit,
            validation_state: HardwareAccelerationValidationState::Validated,
            full_hardware_supported: true,
            last_validated_at_ms: Some(1),
            last_error_summary: None,
        }],
    };

    let full = stack_execution_path(
        &stack,
        &TranscodeRequirements {
            source_video_codec: Some("h264".to_string()),
            source_width: Some(1920),
            source_height: Some(1080),
            source_bit_depth: Some(8),
            source_profile: None,
            source_pixel_format: None,
            needs_resize: false,
            needs_burn_in: false,
            needs_tonemap: false,
            needs_deinterlace: false,
            target_video_codec: "h264".to_string(),
        },
        &HardwareAccelerationDecodePolicy::default(),
    )
    .expect("full hardware path");
    assert_eq!(full.mode, HardwareAccelerationExecutionMode::FullHardware);

    let hevc_target = stack_execution_path(
        &stack,
        &TranscodeRequirements {
            source_video_codec: Some("h264".to_string()),
            source_width: Some(1920),
            source_height: Some(1080),
            source_bit_depth: Some(8),
            source_profile: None,
            source_pixel_format: None,
            needs_resize: false,
            needs_burn_in: false,
            needs_tonemap: false,
            needs_deinterlace: false,
            target_video_codec: "hevc".to_string(),
        },
        &HardwareAccelerationDecodePolicy::default(),
    )
    .expect("hardware hevc target path");
    assert_eq!(
        hevc_target.mode,
        HardwareAccelerationExecutionMode::FullHardware
    );

    let deinterlace = stack_execution_path(
        &stack,
        &TranscodeRequirements {
            source_video_codec: Some("h264".to_string()),
            source_width: Some(1920),
            source_height: Some(1080),
            source_bit_depth: Some(8),
            source_profile: None,
            source_pixel_format: None,
            needs_resize: false,
            needs_burn_in: false,
            needs_tonemap: false,
            needs_deinterlace: true,
            target_video_codec: "h264".to_string(),
        },
        &HardwareAccelerationDecodePolicy::default(),
    )
    .expect("hardware deinterlace path");
    assert_eq!(
        deinterlace.mode,
        HardwareAccelerationExecutionMode::FullHardware
    );

    let hybrid = stack_execution_path(
        &stack,
        &TranscodeRequirements {
            source_video_codec: Some("hevc".to_string()),
            source_width: Some(1920),
            source_height: Some(1080),
            source_bit_depth: Some(10),
            source_profile: None,
            source_pixel_format: None,
            needs_resize: false,
            needs_burn_in: false,
            needs_tonemap: false,
            needs_deinterlace: false,
            target_video_codec: "h264".to_string(),
        },
        &HardwareAccelerationDecodePolicy::default(),
    )
    .expect("hybrid fallback");
    assert_eq!(
        hybrid.mode,
        HardwareAccelerationExecutionMode::EncodeOnlyHybrid
    );
}

#[test]
fn decode_policy_blocks_full_hardware_decode_but_preserves_hybrid_encode() {
    let stack = HardwareAccelerationStackStatus {
        stack_kind: HardwareAccelerationStackKind::Qsv,
        validation_state: HardwareAccelerationValidationState::Validated,
        applicable: true,
        device_name: Some("qsv".to_string()),
        device_path: None,
        supports_full_hardware: true,
        supports_encode_only_hybrid: true,
        supports_h264_encode: true,
        supports_hevc_encode: true,
        supports_av1_encode: false,
        supports_resize: false,
        supports_hdr_tonemap: false,
        supports_deinterlace: false,
        active_workers: 0,
        soft_limit: None,
        at_capacity: false,
        quarantine_until_ms: None,
        last_validated_at_ms: Some(1),
        recent_startup_failures: 0,
        last_error_summary: None,
        decode_profiles: vec![HardwareDecodeProfileStatus {
            profile_key: HardwareDecodeProfileKey::Hevc10Bit,
            validation_state: HardwareAccelerationValidationState::Validated,
            full_hardware_supported: true,
            last_validated_at_ms: Some(1),
            last_error_summary: None,
        }],
    };
    let requirements = TranscodeRequirements {
        source_video_codec: Some("hevc".to_string()),
        source_width: Some(3840),
        source_height: Some(2160),
        source_bit_depth: Some(10),
        source_profile: None,
        source_pixel_format: None,
        needs_resize: false,
        needs_burn_in: false,
        needs_tonemap: false,
        needs_deinterlace: false,
        target_video_codec: "h264".to_string(),
    };
    let disabled_policy = HardwareAccelerationDecodePolicy {
        hardware_decoding_codecs: vec!["hevc".to_string()],
        enable_decoding_color_depth_10_hevc: false,
        ..HardwareAccelerationDecodePolicy::default()
    };

    let hybrid = stack_execution_path(&stack, &requirements, &disabled_policy)
        .expect("hybrid path when HEVC 10-bit decode is disabled");
    assert_eq!(
        hybrid.mode,
        HardwareAccelerationExecutionMode::EncodeOnlyHybrid
    );

    let enabled_policy = HardwareAccelerationDecodePolicy {
        hardware_decoding_codecs: vec!["hevc".to_string()],
        enable_decoding_color_depth_10_hevc: true,
        ..HardwareAccelerationDecodePolicy::default()
    };
    let full = stack_execution_path(&stack, &requirements, &enabled_policy)
        .expect("full hardware path when HEVC 10-bit decode is enabled");
    assert_eq!(full.mode, HardwareAccelerationExecutionMode::FullHardware);
}

#[test]
fn rkmpp_stack_uses_full_hardware_path_for_validated_tonemap_profile() {
    let stack = HardwareAccelerationStackStatus {
        stack_kind: HardwareAccelerationStackKind::Rkmpp,
        validation_state: HardwareAccelerationValidationState::Validated,
        applicable: true,
        device_name: Some("rkmpp".to_string()),
        device_path: None,
        supports_full_hardware: true,
        supports_encode_only_hybrid: true,
        supports_h264_encode: true,
        supports_hevc_encode: true,
        supports_av1_encode: true,
        supports_resize: true,
        supports_hdr_tonemap: true,
        supports_deinterlace: false,
        active_workers: 0,
        soft_limit: None,
        at_capacity: false,
        quarantine_until_ms: None,
        last_validated_at_ms: Some(1),
        recent_startup_failures: 0,
        last_error_summary: None,
        decode_profiles: vec![HardwareDecodeProfileStatus {
            profile_key: HardwareDecodeProfileKey::H2648Bit,
            validation_state: HardwareAccelerationValidationState::Validated,
            full_hardware_supported: true,
            last_validated_at_ms: Some(1),
            last_error_summary: None,
        }],
    };

    let path = stack_execution_path(
        &stack,
        &TranscodeRequirements {
            source_video_codec: Some("h264".to_string()),
            source_width: Some(1920),
            source_height: Some(1080),
            source_bit_depth: Some(8),
            source_profile: None,
            source_pixel_format: None,
            needs_resize: true,
            needs_burn_in: false,
            needs_tonemap: true,
            needs_deinterlace: false,
            target_video_codec: "h264".to_string(),
        },
        &HardwareAccelerationDecodePolicy::default(),
    )
    .expect("rkmpp full hardware path");

    assert_eq!(path.mode, HardwareAccelerationExecutionMode::FullHardware);
    assert_eq!(path.stack_kind, Some(HardwareAccelerationStackKind::Rkmpp));
}

#[test]
fn v4l2m2m_stack_uses_encode_only_hybrid_path() {
    let stack = HardwareAccelerationStackStatus {
        stack_kind: HardwareAccelerationStackKind::V4l2m2m,
        validation_state: HardwareAccelerationValidationState::Validated,
        applicable: true,
        device_name: Some("v4l2m2m".to_string()),
        device_path: None,
        supports_full_hardware: false,
        supports_encode_only_hybrid: true,
        supports_h264_encode: true,
        supports_hevc_encode: false,
        supports_av1_encode: false,
        supports_resize: false,
        supports_hdr_tonemap: false,
        supports_deinterlace: false,
        active_workers: 0,
        soft_limit: None,
        at_capacity: false,
        quarantine_until_ms: None,
        last_validated_at_ms: Some(1),
        recent_startup_failures: 0,
        last_error_summary: None,
        decode_profiles: Vec::new(),
    };

    let path = stack_execution_path(
        &stack,
        &TranscodeRequirements {
            source_video_codec: Some("h264".to_string()),
            source_width: Some(1920),
            source_height: Some(1080),
            source_bit_depth: Some(8),
            source_profile: None,
            source_pixel_format: None,
            needs_resize: false,
            needs_burn_in: false,
            needs_tonemap: false,
            needs_deinterlace: false,
            target_video_codec: "h264".to_string(),
        },
        &HardwareAccelerationDecodePolicy::default(),
    )
    .expect("encode-only path");

    assert_eq!(
        path.mode,
        HardwareAccelerationExecutionMode::EncodeOnlyHybrid
    );
    assert_eq!(
        path.stack_kind,
        Some(HardwareAccelerationStackKind::V4l2m2m)
    );
}

#[test]
fn recommendation_distinguishes_forced_stack_quarantine() {
    let now_ms = TimestampMs::now().0;
    let recommendation = recommendation_for_status(
        &HardwareAccelerationStatus {
            policy_mode: HardwareAccelerationPolicyMode::ForceStack,
            forced_stack_kind: Some(HardwareAccelerationStackKind::Qsv),
            stacks: vec![HardwareAccelerationStackStatus {
                stack_kind: HardwareAccelerationStackKind::Qsv,
                validation_state: HardwareAccelerationValidationState::Validated,
                applicable: true,
                device_name: Some("qsv".to_string()),
                device_path: None,
                supports_full_hardware: true,
                supports_encode_only_hybrid: true,
                supports_h264_encode: true,
                supports_hevc_encode: false,
                supports_av1_encode: false,
                supports_resize: true,
                supports_hdr_tonemap: false,
                supports_deinterlace: false,
                active_workers: 0,
                soft_limit: None,
                at_capacity: false,
                quarantine_until_ms: Some(now_ms + 60_000),
                last_validated_at_ms: Some(now_ms),
                recent_startup_failures: 3,
                last_error_summary: Some("startup failures".to_string()),
                decode_profiles: Vec::new(),
            }],
            ..HardwareAccelerationStatus::default()
        },
        &BTreeMap::new(),
    );

    assert_eq!(
        recommendation.selection_reason,
        HardwareAccelerationSelectionReason::ForcedStackQuarantined
    );
}
