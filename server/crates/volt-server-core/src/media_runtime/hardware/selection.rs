use std::collections::BTreeMap;

use anyhow::{Result, bail};
use volt_model::common::time::TimestampMs;
use volt_model::media_runtime::{
    HardwareAccelerationDecodePolicy, HardwareAccelerationPolicyMode,
    HardwareAccelerationRecommendation, HardwareAccelerationSelectionReason,
    HardwareAccelerationStackKind, HardwareAccelerationStackStatus, HardwareAccelerationStatus,
    HardwareAccelerationValidationState, HardwareDecodeProfileKey, TranscodeExecutionPath,
    TranscodeRequirements,
};

use super::StackRuntimeOverlay;
use crate::media_runtime::fixtures::decode_profile_for_requirements;

pub(super) fn ensure_stack_can_run(
    stack: &HardwareAccelerationStackStatus,
    requirements: &TranscodeRequirements,
    strict: bool,
) -> Result<()> {
    if !stack.applicable {
        bail!("requested hardware stack is not applicable on this host");
    }
    if stack.validation_state != HardwareAccelerationValidationState::Validated {
        bail!("requested hardware stack has not passed validation");
    }
    if stack
        .quarantine_until_ms
        .is_some_and(|until_ms| until_ms > TimestampMs::now().0)
    {
        bail!("requested hardware stack is quarantined after repeated startup failures");
    }
    if stack.at_capacity {
        bail!("requested hardware stack is at capacity");
    }
    if !stack_supports_target_video_codec(stack, &requirements.target_video_codec) {
        bail!(
            "requested hardware stack does not support {} encoding",
            requirements.target_video_codec
        );
    }
    if requirements.needs_resize && !stack.supports_resize {
        bail!("requested hardware stack does not support the required resize path");
    }
    if requirements.needs_tonemap && !stack.supports_hdr_tonemap {
        bail!("requested hardware stack does not support HDR tone mapping");
    }
    if requirements.needs_deinterlace && !stack.supports_deinterlace {
        bail!("requested hardware stack does not support deinterlacing");
    }
    if requirements.needs_burn_in {
        if strict {
            bail!("requested hardware stack cannot satisfy the required filter chain");
        }
        bail!("hardware acceleration cannot satisfy the required filter chain");
    }
    Ok(())
}

fn stack_has_validated_full_hardware_profile(stack: &HardwareAccelerationStackStatus) -> bool {
    stack
        .decode_profiles
        .iter()
        .any(|profile| profile.full_hardware_supported)
}

fn stack_supports_target_video_codec(
    stack: &HardwareAccelerationStackStatus,
    target_video_codec: &str,
) -> bool {
    match target_video_codec.trim().to_ascii_lowercase().as_str() {
        "h264" | "avc" => stack.supports_h264_encode,
        "hevc" | "h265" => stack.supports_hevc_encode,
        "av1" => stack.supports_av1_encode,
        _ => false,
    }
}

fn stack_supports_full_hardware_for_profile(
    stack: &HardwareAccelerationStackStatus,
    profile_key: HardwareDecodeProfileKey,
) -> bool {
    stack
        .decode_profiles
        .iter()
        .any(|profile| profile.profile_key == profile_key && profile.full_hardware_supported)
}

fn stack_recommendation_execution_path(
    stack: &HardwareAccelerationStackStatus,
) -> Option<TranscodeExecutionPath> {
    if stack.supports_full_hardware && stack_has_validated_full_hardware_profile(stack) {
        return Some(TranscodeExecutionPath {
            mode: volt_model::media_runtime::HardwareAccelerationExecutionMode::FullHardware,
            stack_kind: Some(stack.stack_kind),
            device_name: stack.device_name.clone(),
            device_path: stack.device_path.clone(),
        });
    }
    if stack.supports_encode_only_hybrid {
        return Some(TranscodeExecutionPath {
            mode: volt_model::media_runtime::HardwareAccelerationExecutionMode::EncodeOnlyHybrid,
            stack_kind: Some(stack.stack_kind),
            device_name: stack.device_name.clone(),
            device_path: stack.device_path.clone(),
        });
    }
    None
}

pub(super) fn stack_execution_path(
    stack: &HardwareAccelerationStackStatus,
    requirements: &TranscodeRequirements,
    decode_policy: &HardwareAccelerationDecodePolicy,
) -> Option<TranscodeExecutionPath> {
    if requirements.needs_burn_in {
        return None;
    }
    if !stack_supports_target_video_codec(stack, &requirements.target_video_codec) {
        return None;
    }
    if requirements.needs_resize && !stack.supports_resize {
        return None;
    }
    if requirements.needs_tonemap && !stack.supports_hdr_tonemap {
        return None;
    }
    if requirements.needs_deinterlace && !stack.supports_deinterlace {
        return None;
    }
    let hardware_decode_allowed =
        hardware_decode_allowed_for_requirements(decode_policy, requirements);
    if let Some(profile_key) = decode_profile_for_requirements(requirements)
        && hardware_decode_allowed
        && stack.supports_full_hardware
        && stack_supports_full_hardware_for_profile(stack, profile_key)
    {
        return Some(TranscodeExecutionPath {
            mode: volt_model::media_runtime::HardwareAccelerationExecutionMode::FullHardware,
            stack_kind: Some(stack.stack_kind),
            device_name: stack.device_name.clone(),
            device_path: stack.device_path.clone(),
        });
    }
    if requirements.source_video_codec.is_none()
        && hardware_decode_allowed
        && stack.supports_full_hardware
        && stack_has_validated_full_hardware_profile(stack)
    {
        return Some(TranscodeExecutionPath {
            mode: volt_model::media_runtime::HardwareAccelerationExecutionMode::FullHardware,
            stack_kind: Some(stack.stack_kind),
            device_name: stack.device_name.clone(),
            device_path: stack.device_path.clone(),
        });
    }
    if stack.supports_encode_only_hybrid {
        return Some(TranscodeExecutionPath {
            mode: volt_model::media_runtime::HardwareAccelerationExecutionMode::EncodeOnlyHybrid,
            stack_kind: Some(stack.stack_kind),
            device_name: stack.device_name.clone(),
            device_path: stack.device_path.clone(),
        });
    }
    None
}

fn hardware_decode_allowed_for_requirements(
    policy: &HardwareAccelerationDecodePolicy,
    requirements: &TranscodeRequirements,
) -> bool {
    let Some(codec) = requirements
        .source_video_codec
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return true;
    };
    let normalized_codec = normalize_video_codec(codec);
    if !policy
        .hardware_decoding_codecs
        .iter()
        .any(|allowed| normalize_video_codec(allowed) == normalized_codec)
    {
        return false;
    }

    let bit_depth = requirements.source_bit_depth.unwrap_or(8);
    match normalized_codec.as_str() {
        "hevc" if hevc_rext_like(requirements) => {
            if bit_depth == 12 {
                policy.enable_decoding_color_depth_12_hevc_rext
            } else if bit_depth >= 10 {
                policy.enable_decoding_color_depth_10_hevc_rext
            } else {
                true
            }
        }
        "hevc" if bit_depth == 10 => policy.enable_decoding_color_depth_10_hevc,
        "vp9" if bit_depth == 10 => policy.enable_decoding_color_depth_10_vp9,
        _ => true,
    }
}

fn normalize_video_codec(codec: &str) -> String {
    match codec.trim().to_ascii_lowercase().as_str() {
        "avc" => "h264".to_string(),
        "h265" => "hevc".to_string(),
        value => value.to_string(),
    }
}

fn hevc_rext_like(requirements: &TranscodeRequirements) -> bool {
    requirements
        .source_profile
        .as_deref()
        .is_some_and(|profile| {
            let normalized = profile.to_ascii_lowercase();
            normalized.contains("rext")
                || normalized.contains("range extension")
                || normalized.contains("4:2:2")
                || normalized.contains("4:4:4")
        })
        || requirements
            .source_pixel_format
            .as_deref()
            .is_some_and(|pixel_format| {
                let normalized = pixel_format.to_ascii_lowercase();
                normalized.contains("422") || normalized.contains("444")
            })
}

pub(super) fn recommendation_for_status(
    status: &HardwareAccelerationStatus,
    overlays: &BTreeMap<HardwareAccelerationStackKind, StackRuntimeOverlay>,
) -> HardwareAccelerationRecommendation {
    let default = HardwareAccelerationRecommendation {
        execution_path: TranscodeExecutionPath::software(),
        selection_reason: HardwareAccelerationSelectionReason::NoValidatedHardwareStack,
        summary: "Volt is using software transcoding because no validated hardware stack is currently available."
            .to_string(),
    };

    match status.policy_mode {
        HardwareAccelerationPolicyMode::SoftwareOnly => HardwareAccelerationRecommendation {
            execution_path: TranscodeExecutionPath::software(),
            selection_reason: HardwareAccelerationSelectionReason::PolicySoftwareOnly,
            summary: "Volt is pinned to software transcoding by operator policy.".to_string(),
        },
        HardwareAccelerationPolicyMode::ForceStack => {
            let Some(forced) = status.forced_stack_kind else {
                return default;
            };
            let Some(stack) = status
                .stacks
                .iter()
                .find(|stack| stack.stack_kind == forced)
            else {
                return HardwareAccelerationRecommendation {
                    execution_path: TranscodeExecutionPath::software(),
                    selection_reason: HardwareAccelerationSelectionReason::ForcedStackUnavailable,
                    summary: "The forced stack is not available on this host.".to_string(),
                };
            };
            if stack
                .quarantine_until_ms
                .is_some_and(|until_ms| until_ms > TimestampMs::now().0)
            {
                return HardwareAccelerationRecommendation {
                    execution_path: TranscodeExecutionPath::software(),
                    selection_reason: HardwareAccelerationSelectionReason::ForcedStackQuarantined,
                    summary: format!(
                        "{} is currently quarantined after repeated startup failures.",
                        forced.display_name()
                    ),
                };
            }
            if stack.at_capacity {
                return HardwareAccelerationRecommendation {
                    execution_path: TranscodeExecutionPath::software(),
                    selection_reason: HardwareAccelerationSelectionReason::ForcedStackAtCapacity,
                    summary: format!(
                        "{} is currently at capacity for concurrent transcodes.",
                        forced.display_name()
                    ),
                };
            }
            if let Some(path) = stack_execution_path(
                stack,
                &TranscodeRequirements {
                    source_video_codec: None,
                    source_width: None,
                    source_height: None,
                    source_bit_depth: None,
                    source_profile: None,
                    source_pixel_format: None,
                    needs_resize: false,
                    needs_burn_in: false,
                    needs_tonemap: false,
                    needs_deinterlace: false,
                    target_video_codec: "h264".to_string(),
                },
                &status.decode_policy,
            ) {
                HardwareAccelerationRecommendation {
                    execution_path: path,
                    selection_reason: HardwareAccelerationSelectionReason::ForcedStackSelected,
                    summary: format!(
                        "Volt is pinned to {} by operator policy.",
                        forced.display_name()
                    ),
                }
            } else {
                HardwareAccelerationRecommendation {
                    execution_path: TranscodeExecutionPath::software(),
                    selection_reason: HardwareAccelerationSelectionReason::ForcedStackUnavailable,
                    summary:
                        "The forced stack is not currently valid for Volt's HLS transcode path."
                            .to_string(),
                }
            }
        }
        HardwareAccelerationPolicyMode::Automatic => {
            let mut stacks = status
                .stacks
                .iter()
                .filter(|stack| {
                    stack.validation_state == HardwareAccelerationValidationState::Validated
                        && stack_supports_target_video_codec(stack, "h264")
                        && !stack.at_capacity
                        && stack
                            .quarantine_until_ms
                            .is_none_or(|until_ms| until_ms <= TimestampMs::now().0)
                })
                .collect::<Vec<_>>();
            stacks.sort_by_key(|stack| stack_rank(stack.stack_kind));
            if let Some(stack) = stacks.first() {
                let path = stack_recommendation_execution_path(stack)
                    .unwrap_or_else(TranscodeExecutionPath::software);
                let selection_reason = if status.last_completed_validation_at_ms.is_some()
                    && status.validation_in_progress
                {
                    HardwareAccelerationSelectionReason::AutomaticPersistedRecommendation
                } else if status.validation_in_progress {
                    HardwareAccelerationSelectionReason::AutomaticValidationPending
                } else {
                    HardwareAccelerationSelectionReason::AutomaticHighestRankedValidated
                };
                let failure_count = overlays
                    .get(&stack.stack_kind)
                    .map(|overlay| overlay.startup_failures_ms.len())
                    .unwrap_or(0);
                HardwareAccelerationRecommendation {
                    execution_path: path,
                    selection_reason,
                    summary: if failure_count > 0 {
                        format!(
                            "Volt selected {} as the highest-ranked validated stack after recent startup failures were tracked for this host.",
                            stack.stack_kind.display_name()
                        )
                    } else {
                        format!(
                            "Volt selected {} as the highest-ranked validated stack for this host.",
                            stack.stack_kind.display_name()
                        )
                    },
                }
            } else if status.validation_in_progress
                && status.last_completed_validation_at_ms.is_none()
            {
                HardwareAccelerationRecommendation {
                    execution_path: TranscodeExecutionPath::software(),
                    selection_reason: HardwareAccelerationSelectionReason::AutomaticValidationPending,
                    summary:
                        "Volt is using software transcoding until the first hardware validation pass completes."
                            .to_string(),
                }
            } else if status.stacks.iter().any(|stack| {
                stack.validation_state == HardwareAccelerationValidationState::Validated
                    && stack.at_capacity
            }) {
                HardwareAccelerationRecommendation {
                    execution_path: TranscodeExecutionPath::software(),
                    selection_reason: HardwareAccelerationSelectionReason::StackAtCapacity,
                    summary:
                        "Volt is using software transcoding because the validated hardware stack is currently at capacity."
                            .to_string(),
                }
            } else if status.stacks.iter().any(|stack| {
                stack.validation_state == HardwareAccelerationValidationState::Validated
                    && stack
                        .quarantine_until_ms
                        .is_some_and(|until_ms| until_ms > TimestampMs::now().0)
            }) {
                HardwareAccelerationRecommendation {
                    execution_path: TranscodeExecutionPath::software(),
                    selection_reason: HardwareAccelerationSelectionReason::StackQuarantined,
                    summary:
                        "Volt is using software transcoding because validated hardware stacks are temporarily quarantined after startup failures."
                            .to_string(),
                }
            } else if status.stacks.iter().any(|stack| {
                stack.validation_state == HardwareAccelerationValidationState::Validated
            }) {
                HardwareAccelerationRecommendation {
                    execution_path: TranscodeExecutionPath::software(),
                    selection_reason: HardwareAccelerationSelectionReason::UnsupportedRequirements,
                    summary:
                        "Volt is using software transcoding because the current transcode requirements are not supported by the validated hardware stacks."
                            .to_string(),
                }
            } else {
                default
            }
        }
    }
}

pub(super) fn refresh_recommendation(
    status: &mut HardwareAccelerationStatus,
    overlays: &BTreeMap<HardwareAccelerationStackKind, StackRuntimeOverlay>,
) {
    status.recommendation = recommendation_for_status(status, overlays);
}

pub(super) fn apply_overlay_to_status(
    status: &mut HardwareAccelerationStatus,
    stack_kind: HardwareAccelerationStackKind,
    overlay: &StackRuntimeOverlay,
) {
    let now_ms = TimestampMs::now().0;
    if let Some(stack) = status
        .stacks
        .iter_mut()
        .find(|stack| stack.stack_kind == stack_kind)
    {
        stack.active_workers = overlay.active_workers;
        stack.recent_startup_failures = overlay.startup_failures_ms.len() as u32;
        stack.quarantine_until_ms = overlay
            .quarantine_until_ms
            .filter(|until_ms| *until_ms > now_ms);
        stack.at_capacity = stack
            .soft_limit
            .is_some_and(|limit| overlay.active_workers >= limit);
    }
}

pub(super) fn stack_rank(stack_kind: HardwareAccelerationStackKind) -> u8 {
    if cfg!(target_os = "macos") {
        return match stack_kind {
            HardwareAccelerationStackKind::Videotoolbox => 0,
            HardwareAccelerationStackKind::Nvenc => 1,
            HardwareAccelerationStackKind::Qsv => 2,
            HardwareAccelerationStackKind::Vaapi => 3,
            HardwareAccelerationStackKind::Rkmpp => 4,
            HardwareAccelerationStackKind::V4l2m2m => 5,
            HardwareAccelerationStackKind::Amf => 6,
        };
    }
    if cfg!(target_os = "windows") {
        return match stack_kind {
            HardwareAccelerationStackKind::Nvenc => 0,
            HardwareAccelerationStackKind::Qsv => 1,
            HardwareAccelerationStackKind::Amf => 2,
            HardwareAccelerationStackKind::Vaapi => 3,
            HardwareAccelerationStackKind::Rkmpp => 4,
            HardwareAccelerationStackKind::V4l2m2m => 5,
            HardwareAccelerationStackKind::Videotoolbox => 6,
        };
    }
    match stack_kind {
        HardwareAccelerationStackKind::Nvenc => 0,
        HardwareAccelerationStackKind::Qsv => 1,
        HardwareAccelerationStackKind::Vaapi => 2,
        HardwareAccelerationStackKind::Rkmpp => 3,
        HardwareAccelerationStackKind::V4l2m2m => 4,
        HardwareAccelerationStackKind::Amf => 5,
        HardwareAccelerationStackKind::Videotoolbox => 6,
    }
}
