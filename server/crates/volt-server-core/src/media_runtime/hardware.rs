use std::collections::{BTreeMap, VecDeque};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use volt_model::common::time::TimestampMs;
use volt_model::media_runtime::{
    EncodingProfile, HardwareAccelerationDecodePolicy, HardwareAccelerationHostDevice,
    HardwareAccelerationPolicyMode, HardwareAccelerationRecommendation,
    HardwareAccelerationSelectionReason, HardwareAccelerationStackKind,
    HardwareAccelerationStackStatus, HardwareAccelerationStatus,
    HardwareAccelerationValidationState, HardwareDecodeProfileKey, HardwareDecodeProfileStatus,
    MediaRuntimeState, TranscodeExecutionPath, TranscodeRequirements,
};
use volt_model::playback::model::PlaybackMethod;

use crate::config::AppConfig;
use crate::media_runtime::fixtures::{MediaFixtureBundle, load_fixture_bundle};
use crate::media_runtime::process::{
    DEFAULT_COMMAND_TIMEOUT, FfmpegStreamWorkerBackend, ResolvedMediaTool, command_text,
    parse_version_line, resolve_tool_path, run_command_with_timeout,
};
use crate::media_runtime::stream::{
    HlsOutputAudioMode, HlsOutputVideoCodec, HlsSourceVideo, HlsWorkerPlan, StreamWorkerBackend,
};

mod selection;
pub(crate) mod store;
mod validation_process;

use selection::{
    apply_overlay_to_status, ensure_stack_can_run, recommendation_for_status,
    refresh_recommendation, stack_execution_path, stack_rank,
};
use validation_process::{run_validation_compilation, smoke_validate_hls};

const VALIDATION_TIMEOUT: Duration = Duration::from_secs(12);
const FAILURE_WINDOW_MS: u64 = 10 * 60 * 1000;
const QUARANTINE_DURATION_MS: u64 = 15 * 60 * 1000;
const REVALIDATION_DEBOUNCE_MS: u64 = 10 * 60 * 1000;
const NVENC_SOFT_LIMIT: u32 = 3;
const VALIDATION_SCHEMA_VERSION: u32 = 3;

#[derive(Debug, Clone)]
pub struct HardwareAccelerationService {
    inner: Arc<HardwareAccelerationInner>,
}

#[derive(Debug)]
struct HardwareAccelerationInner {
    config: AppConfig,
    ffmpeg: ResolvedMediaTool,
    validation_root_dir: PathBuf,
    store: Option<store::HardwareAccelerationStore>,
    state: RwLock<HardwareAccelerationRuntimeState>,
}

#[derive(Debug, Clone)]
pub(crate) struct HardwareSelectionPlan {
    pub primary_path: TranscodeExecutionPath,
    pub selection_reason: HardwareAccelerationSelectionReason,
    pub fallback_path: Option<TranscodeExecutionPath>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareAccelerationPolicySettings {
    #[serde(default)]
    pub encoding_profile: EncodingProfile,
    pub policy_mode: HardwareAccelerationPolicyMode,
    pub forced_stack_kind: Option<HardwareAccelerationStackKind>,
    pub decode_policy: HardwareAccelerationDecodePolicy,
    pub updated_at_ms: u64,
}

impl Default for HardwareAccelerationPolicySettings {
    fn default() -> Self {
        Self {
            encoding_profile: EncodingProfile::Normal,
            policy_mode: HardwareAccelerationPolicyMode::Automatic,
            forced_stack_kind: None,
            decode_policy: HardwareAccelerationDecodePolicy::default(),
            updated_at_ms: 0,
        }
    }
}

#[derive(Debug, Clone)]
struct PersistedHardwareAccelerationState {
    host_fingerprint: String,
    ffmpeg_version: Option<String>,
    fixture_bundle_digest: Option<String>,
    validation_schema_version: u32,
    status: HardwareAccelerationStatus,
}

#[derive(Debug, Clone, Default)]
struct StackRuntimeOverlay {
    active_workers: u32,
    startup_failures_ms: VecDeque<u64>,
    quarantine_until_ms: Option<u64>,
    last_revalidation_requested_at_ms: Option<u64>,
}

#[derive(Debug, Clone)]
struct HardwareAccelerationRuntimeState {
    settings: HardwareAccelerationPolicySettings,
    status: HardwareAccelerationStatus,
    stack_overlays: BTreeMap<HardwareAccelerationStackKind, StackRuntimeOverlay>,
    validation_in_progress: bool,
}

#[derive(Debug, Clone)]
struct HardwareProbeEnvironment {
    ffmpeg_binary_path: Option<String>,
    ffmpeg_version: Option<String>,
    ffmpeg_encoders: String,
    ffmpeg_filters: String,
    ffmpeg_hwaccels: String,
    host_devices: Vec<HardwareAccelerationHostDevice>,
    host_fingerprint: String,
    fixture_bundle: Option<MediaFixtureBundle>,
    fixture_bundle_load_error: Option<String>,
}

#[derive(Debug, Clone)]
struct StackValidation {
    status: HardwareAccelerationStackStatus,
}

impl HardwareAccelerationService {
    pub fn from_config(config: &AppConfig) -> Self {
        Self::from_config_inner(config, None)
            .expect("config-only hardware acceleration service construction cannot fail")
    }

    pub(crate) fn from_config_with_store(
        config: &AppConfig,
        store: store::HardwareAccelerationStore,
    ) -> Result<Self> {
        Self::from_config_inner(config, Some(store))
    }

    fn from_config_inner(
        config: &AppConfig,
        store: Option<store::HardwareAccelerationStore>,
    ) -> Result<Self> {
        let ffmpeg = resolve_tool_path(config, "ffmpeg", config.media_ffmpeg_path.as_deref());
        let validation_root_dir = config
            .playback_hls_root_dir
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("./data/playback"))
            .join("validation");
        let settings = load_policy_settings(store.as_ref())?;
        let environment = probe_environment(config, &ffmpeg)
            .unwrap_or_else(|_| unconfigured_environment(&ffmpeg));
        let persisted = load_persisted_state(store.as_ref())?.filter(|state| {
            state.host_fingerprint == environment.host_fingerprint
                && state.ffmpeg_version == environment.ffmpeg_version
                && state.fixture_bundle_digest
                    == environment
                        .fixture_bundle
                        .as_ref()
                        .map(|bundle| bundle.bundle_digest.clone())
                && state.validation_schema_version == VALIDATION_SCHEMA_VERSION
        });

        let mut status = persisted
            .map(|state| overlay_status_from_persisted(state.status, &settings, &environment))
            .unwrap_or_else(|| initial_status(&settings, &environment));
        status.validation_in_progress = false;

        Ok(Self {
            inner: Arc::new(HardwareAccelerationInner {
                config: config.clone(),
                ffmpeg,
                validation_root_dir,
                store,
                state: RwLock::new(HardwareAccelerationRuntimeState {
                    settings,
                    status,
                    stack_overlays: BTreeMap::new(),
                    validation_in_progress: false,
                }),
            }),
        })
    }

    pub fn status(&self) -> HardwareAccelerationStatus {
        self.inner.state.read().status.clone()
    }

    pub fn policy_settings(&self) -> HardwareAccelerationPolicySettings {
        self.inner.state.read().settings.clone()
    }

    pub fn set_policy(
        &self,
        policy_mode: HardwareAccelerationPolicyMode,
        forced_stack_kind: Option<HardwareAccelerationStackKind>,
        decode_policy: Option<HardwareAccelerationDecodePolicy>,
    ) -> Result<HardwareAccelerationStatus> {
        self.set_policy_with_profile(policy_mode, forced_stack_kind, decode_policy, None)
    }

    pub fn set_policy_with_profile(
        &self,
        policy_mode: HardwareAccelerationPolicyMode,
        forced_stack_kind: Option<HardwareAccelerationStackKind>,
        decode_policy: Option<HardwareAccelerationDecodePolicy>,
        encoding_profile: Option<EncodingProfile>,
    ) -> Result<HardwareAccelerationStatus> {
        if policy_mode != HardwareAccelerationPolicyMode::ForceStack {
            if forced_stack_kind.is_some() {
                bail!("forced stack kind requires force_stack mode");
            }
        } else if forced_stack_kind.is_none() {
            bail!("force_stack mode requires a forced stack kind");
        }

        let mut state = self.inner.state.write();
        let current_decode_policy = state.settings.decode_policy.clone();
        let updated_at_ms = TimestampMs::now().0;
        let settings = HardwareAccelerationPolicySettings {
            encoding_profile: encoding_profile.unwrap_or(state.settings.encoding_profile),
            policy_mode,
            forced_stack_kind,
            decode_policy: decode_policy.unwrap_or(current_decode_policy),
            updated_at_ms,
        };
        save_policy_settings(self.inner.store.as_ref(), &settings)?;

        state.settings = settings.clone();
        let mut status = state.status.clone();
        status.policy_mode = policy_mode;
        status.forced_stack_kind = forced_stack_kind;
        status.decode_policy = settings.decode_policy.clone();
        status.encoding_profile = settings.encoding_profile;
        let overlays = state.stack_overlays.clone();
        refresh_recommendation(&mut status, &overlays);
        state.status = status.clone();
        Ok(status)
    }

    pub fn trigger_revalidation(&self) {
        let should_spawn = {
            let mut state = self.inner.state.write();
            if state.validation_in_progress {
                false
            } else {
                state.validation_in_progress = true;
                state.status.validation_in_progress = true;
                let overlays = state.stack_overlays.clone();
                refresh_recommendation(&mut state.status, &overlays);
                true
            }
        };
        if !should_spawn {
            return;
        }

        let service = self.clone();
        thread::spawn(move || {
            let _ = service.run_validation();
        });
    }

    pub(crate) fn select_execution_plan(
        &self,
        requirements: &TranscodeRequirements,
    ) -> Result<HardwareSelectionPlan> {
        let state = self.inner.state.read();
        let status = &state.status;
        let settings = state.settings.clone();

        if settings.policy_mode == HardwareAccelerationPolicyMode::SoftwareOnly {
            return Ok(HardwareSelectionPlan {
                primary_path: TranscodeExecutionPath::software(),
                selection_reason: HardwareAccelerationSelectionReason::PolicySoftwareOnly,
                fallback_path: None,
            });
        }

        if settings.policy_mode == HardwareAccelerationPolicyMode::ForceStack {
            let forced = settings
                .forced_stack_kind
                .ok_or_else(|| anyhow!("force_stack mode requires a selected stack"))?;
            let stack = status
                .stacks
                .iter()
                .find(|stack| stack.stack_kind == forced)
                .ok_or_else(|| anyhow!("forced stack is not applicable on this host"))?;
            ensure_stack_can_run(stack, requirements, true)?;
            let primary = stack_execution_path(stack, requirements, &settings.decode_policy)
                .ok_or_else(|| anyhow!("forced stack does not support this transcode shape"))?;
            return Ok(HardwareSelectionPlan {
                primary_path: primary,
                selection_reason: HardwareAccelerationSelectionReason::ForcedStackSelected,
                fallback_path: None,
            });
        }

        if status.validation_in_progress && status.last_completed_validation_at_ms.is_none() {
            return Ok(HardwareSelectionPlan {
                primary_path: TranscodeExecutionPath::software(),
                selection_reason: HardwareAccelerationSelectionReason::AutomaticValidationPending,
                fallback_path: None,
            });
        }

        let mut candidates = status
            .stacks
            .iter()
            .filter_map(|stack| {
                if ensure_stack_can_run(stack, requirements, false).is_ok() {
                    stack_execution_path(stack, requirements, &settings.decode_policy)
                        .map(|path| (stack.stack_kind, path))
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        candidates.sort_by_key(|(kind, _)| stack_rank(*kind));

        if let Some((_, primary_path)) = candidates.first().cloned() {
            let fallback_path = if let Some((_, next_path)) = candidates.get(1).cloned() {
                Some(next_path)
            } else {
                Some(TranscodeExecutionPath::software())
            };
            return Ok(HardwareSelectionPlan {
                primary_path,
                selection_reason: if status.last_completed_validation_at_ms.is_some()
                    && status.validation_in_progress
                {
                    HardwareAccelerationSelectionReason::AutomaticPersistedRecommendation
                } else {
                    HardwareAccelerationSelectionReason::AutomaticHighestRankedValidated
                },
                fallback_path,
            });
        }

        let selection_reason =
            if status.stacks.iter().any(|stack| {
                stack.validation_state == HardwareAccelerationValidationState::Validated
                    && (stack.at_capacity || stack.quarantine_until_ms.is_some())
            }) {
                if status.stacks.iter().any(|stack| {
                    stack.validation_state == HardwareAccelerationValidationState::Validated
                        && stack.at_capacity
                }) {
                    HardwareAccelerationSelectionReason::StackAtCapacity
                } else {
                    HardwareAccelerationSelectionReason::StackQuarantined
                }
            } else if status.stacks.iter().any(|stack| {
                stack.validation_state == HardwareAccelerationValidationState::Validated
            }) {
                HardwareAccelerationSelectionReason::UnsupportedRequirements
            } else {
                HardwareAccelerationSelectionReason::NoValidatedHardwareStack
            };

        Ok(HardwareSelectionPlan {
            primary_path: TranscodeExecutionPath::software(),
            selection_reason,
            fallback_path: None,
        })
    }

    pub fn record_worker_started(&self, stack_kind: Option<HardwareAccelerationStackKind>) {
        let Some(stack_kind) = stack_kind else {
            return;
        };
        let mut state = self.inner.state.write();
        let overlay_snapshot = {
            let overlay = state.stack_overlays.entry(stack_kind).or_default();
            overlay.active_workers = overlay.active_workers.saturating_add(1);
            overlay.clone()
        };
        apply_overlay_to_status(&mut state.status, stack_kind, &overlay_snapshot);
        let overlays = state.stack_overlays.clone();
        refresh_recommendation(&mut state.status, &overlays);
    }

    pub fn record_worker_stopped(&self, stack_kind: Option<HardwareAccelerationStackKind>) {
        let Some(stack_kind) = stack_kind else {
            return;
        };
        let mut state = self.inner.state.write();
        let overlay_snapshot = {
            let overlay = state.stack_overlays.entry(stack_kind).or_default();
            overlay.active_workers = overlay.active_workers.saturating_sub(1);
            overlay.clone()
        };
        apply_overlay_to_status(&mut state.status, stack_kind, &overlay_snapshot);
        let overlays = state.stack_overlays.clone();
        refresh_recommendation(&mut state.status, &overlays);
    }

    pub fn record_worker_startup_failure(
        &self,
        stack_kind: Option<HardwareAccelerationStackKind>,
    ) -> Option<u64> {
        let stack_kind = stack_kind?;
        let now_ms = TimestampMs::now().0;
        let mut revalidate = false;
        let quarantine_until_ms = {
            let mut state = self.inner.state.write();
            let (quarantine_until_ms, overlay_snapshot) = {
                let overlay = state.stack_overlays.entry(stack_kind).or_default();
                overlay.startup_failures_ms.push_back(now_ms);
                while overlay
                    .startup_failures_ms
                    .front()
                    .is_some_and(|observed_at_ms| {
                        now_ms.saturating_sub(*observed_at_ms) > FAILURE_WINDOW_MS
                    })
                {
                    overlay.startup_failures_ms.pop_front();
                }
                if overlay.startup_failures_ms.len() >= 3 {
                    let next_quarantine = now_ms + QUARANTINE_DURATION_MS;
                    overlay.quarantine_until_ms = Some(next_quarantine);
                    if overlay
                        .last_revalidation_requested_at_ms
                        .is_none_or(|last| now_ms.saturating_sub(last) >= REVALIDATION_DEBOUNCE_MS)
                    {
                        overlay.last_revalidation_requested_at_ms = Some(now_ms);
                        revalidate = true;
                    }
                }
                (overlay.quarantine_until_ms, overlay.clone())
            };
            apply_overlay_to_status(&mut state.status, stack_kind, &overlay_snapshot);
            let overlays = state.stack_overlays.clone();
            refresh_recommendation(&mut state.status, &overlays);
            quarantine_until_ms
        };

        if revalidate {
            self.trigger_revalidation();
        }
        quarantine_until_ms
    }

    pub fn startup_validate_now(&self) -> Result<HardwareAccelerationStatus> {
        {
            let mut state = self.inner.state.write();
            state.validation_in_progress = true;
            state.status.validation_in_progress = true;
            let overlays = state.stack_overlays.clone();
            refresh_recommendation(&mut state.status, &overlays);
        }
        self.run_validation()
    }

    fn run_validation(&self) -> Result<HardwareAccelerationStatus> {
        let environment = probe_environment(&self.inner.config, &self.inner.ffmpeg)
            .unwrap_or_else(|_| unconfigured_environment(&self.inner.ffmpeg));
        fs::create_dir_all(&self.inner.validation_root_dir)?;
        let backend = FfmpegStreamWorkerBackend::new(&self.inner.config);
        let validations = validate_stacks(
            &self.inner.ffmpeg,
            &backend,
            &self.inner.validation_root_dir,
            &environment,
        );
        let settings = self.inner.state.read().settings.clone();

        let mut status = HardwareAccelerationStatus {
            state: if environment.ffmpeg_binary_path.is_none() {
                MediaRuntimeState::Unavailable
            } else if validations.iter().any(|validation| {
                validation.status.validation_state == HardwareAccelerationValidationState::Validated
            }) {
                MediaRuntimeState::Ready
            } else {
                MediaRuntimeState::Degraded
            },
            encoding_profile: settings.encoding_profile,
            policy_mode: settings.policy_mode,
            forced_stack_kind: settings.forced_stack_kind,
            decode_policy: settings.decode_policy.clone(),
            host_fingerprint: environment.host_fingerprint.clone(),
            ffmpeg_binary_path: environment.ffmpeg_binary_path.clone(),
            ffmpeg_version: environment.ffmpeg_version.clone(),
            fixture_bundle_version: environment
                .fixture_bundle
                .as_ref()
                .map(|bundle| bundle.bundle_version.clone()),
            fixture_bundle_digest: environment
                .fixture_bundle
                .as_ref()
                .map(|bundle| bundle.bundle_digest.clone()),
            last_completed_validation_at_ms: Some(TimestampMs::now().0),
            validation_in_progress: false,
            host_devices: environment.host_devices.clone(),
            stacks: validations
                .into_iter()
                .map(|validation| validation.status)
                .collect(),
            recommendation: HardwareAccelerationRecommendation {
                execution_path: TranscodeExecutionPath::software(),
                selection_reason: HardwareAccelerationSelectionReason::NoValidatedHardwareStack,
                summary: String::new(),
            },
        };

        let overlays = self.inner.state.read().stack_overlays.clone();
        for (stack_kind, overlay) in &overlays {
            apply_overlay_to_status(&mut status, *stack_kind, overlay);
        }
        status.recommendation = recommendation_for_status(&status, &overlays);

        save_persisted_state(self.inner.store.as_ref(), &status)?;
        let mut state = self.inner.state.write();
        state.validation_in_progress = false;
        // A user may have saved settings while the hardware checks were running.
        status.policy_mode = state.settings.policy_mode;
        status.forced_stack_kind = state.settings.forced_stack_kind;
        status.decode_policy = state.settings.decode_policy.clone();
        status.encoding_profile = state.settings.encoding_profile;
        state.status = status.clone();
        state.status.validation_in_progress = false;
        let overlays = state.stack_overlays.clone();
        refresh_recommendation(&mut state.status, &overlays);
        Ok(status)
    }
}

fn probe_environment(
    config: &AppConfig,
    ffmpeg: &ResolvedMediaTool,
) -> Result<HardwareProbeEnvironment> {
    let ffmpeg_binary_path = ffmpeg.path.as_ref().map(|path| path.display().to_string());
    let mut ffmpeg_version = None;
    let mut ffmpeg_encoders = String::new();
    let mut ffmpeg_filters = String::new();
    let mut ffmpeg_hwaccels = String::new();
    if let Some(path) = ffmpeg.path.as_ref() {
        let version_output =
            run_command_with_timeout(path.as_os_str(), &["-version"], DEFAULT_COMMAND_TIMEOUT)?;
        ffmpeg_version = parse_version_line(&version_output);
        ffmpeg_encoders = command_text(&run_command_with_timeout(
            path.as_os_str(),
            &["-hide_banner", "-encoders"],
            DEFAULT_COMMAND_TIMEOUT,
        )?)
        .to_ascii_lowercase();
        ffmpeg_filters = command_text(&run_command_with_timeout(
            path.as_os_str(),
            &["-hide_banner", "-filters"],
            DEFAULT_COMMAND_TIMEOUT,
        )?)
        .to_ascii_lowercase();
        ffmpeg_hwaccels = command_text(&run_command_with_timeout(
            path.as_os_str(),
            &["-hide_banner", "-hwaccels"],
            DEFAULT_COMMAND_TIMEOUT,
        )?)
        .to_ascii_lowercase();
    }

    let mut host_devices = detect_host_devices();
    let applicable_stacks = applicable_stacks(&ffmpeg_encoders, &ffmpeg_hwaccels);
    for device in &mut host_devices {
        device.stacks = device
            .stacks
            .iter()
            .copied()
            .filter(|stack| applicable_stacks.contains(stack))
            .collect();
        if device.stacks.is_empty() && !cfg!(target_os = "linux") {
            device.stacks = applicable_stacks.clone();
        }
    }

    let host_fingerprint = format!(
        "{}:{}:{}:{}:{}",
        std::env::consts::OS,
        std::env::consts::ARCH,
        ffmpeg_binary_path
            .clone()
            .unwrap_or_else(|| "unconfigured".to_string()),
        ffmpeg_version
            .clone()
            .unwrap_or_else(|| "unknown".to_string()),
        host_devices
            .iter()
            .map(|device| device
                .render_node
                .clone()
                .unwrap_or_else(|| device.id.clone()))
            .collect::<Vec<_>>()
            .join(","),
    );

    let (fixture_bundle, fixture_bundle_load_error) =
        match load_fixture_bundle(&config.media_fixture_dir) {
            Ok(bundle) => (bundle, None),
            Err(error) => (None, Some(error.to_string())),
        };

    Ok(HardwareProbeEnvironment {
        ffmpeg_binary_path,
        ffmpeg_version,
        ffmpeg_encoders,
        ffmpeg_filters,
        ffmpeg_hwaccels,
        host_devices,
        host_fingerprint,
        fixture_bundle,
        fixture_bundle_load_error,
    })
}

fn unconfigured_environment(ffmpeg: &ResolvedMediaTool) -> HardwareProbeEnvironment {
    HardwareProbeEnvironment {
        ffmpeg_binary_path: ffmpeg.path.as_ref().map(|path| path.display().to_string()),
        ffmpeg_version: None,
        ffmpeg_encoders: String::new(),
        ffmpeg_filters: String::new(),
        ffmpeg_hwaccels: String::new(),
        host_devices: detect_host_devices(),
        host_fingerprint: format!(
            "{}:{}:{}",
            std::env::consts::OS,
            std::env::consts::ARCH,
            ffmpeg
                .resolution_error
                .clone()
                .unwrap_or_else(|| "ffmpeg-unconfigured".to_string())
        ),
        fixture_bundle: None,
        fixture_bundle_load_error: None,
    }
}

fn detect_host_devices() -> Vec<HardwareAccelerationHostDevice> {
    if cfg!(target_os = "linux") {
        let mut devices = Vec::new();
        if let Ok(entries) = fs::read_dir("/dev/dri") {
            let mut render_nodes = entries
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.path())
                .filter(|path| {
                    path.file_name()
                        .and_then(OsStr::to_str)
                        .is_some_and(|name| name.starts_with("renderD"))
                })
                .collect::<Vec<_>>();
            render_nodes.sort();
            for path in render_nodes {
                let display_name = path
                    .file_name()
                    .and_then(OsStr::to_str)
                    .unwrap_or("render-node")
                    .to_string();
                devices.push(HardwareAccelerationHostDevice {
                    id: display_name.clone(),
                    display_name,
                    render_node: Some(path.display().to_string()),
                    driver: None,
                    stacks: vec![
                        HardwareAccelerationStackKind::Qsv,
                        HardwareAccelerationStackKind::Vaapi,
                    ],
                });
            }
        }
        if !devices.is_empty() {
            return devices;
        }
    }

    vec![HardwareAccelerationHostDevice {
        id: "system".to_string(),
        display_name: "System GPU".to_string(),
        render_node: None,
        driver: None,
        stacks: applicable_stacks("", ""),
    }]
}

fn applicable_stacks(encoders: &str, hwaccels: &str) -> Vec<HardwareAccelerationStackKind> {
    let mut stacks = Vec::new();
    if (cfg!(target_os = "linux") || cfg!(target_os = "windows")) && encoders.contains("h264_qsv") {
        stacks.push(HardwareAccelerationStackKind::Qsv);
    }
    if cfg!(target_os = "linux") && encoders.contains("h264_vaapi") {
        stacks.push(HardwareAccelerationStackKind::Vaapi);
    }
    if cfg!(target_os = "linux") && encoders.contains("h264_v4l2m2m") {
        stacks.push(HardwareAccelerationStackKind::V4l2m2m);
    }
    if cfg!(target_os = "linux") && (encoders.contains("h264_rkmpp") || hwaccels.contains("rkmpp"))
    {
        stacks.push(HardwareAccelerationStackKind::Rkmpp);
    }
    if encoders.contains("h264_nvenc") || hwaccels.contains("cuda") {
        stacks.push(HardwareAccelerationStackKind::Nvenc);
    }
    if cfg!(target_os = "windows") && encoders.contains("h264_amf") {
        stacks.push(HardwareAccelerationStackKind::Amf);
    }
    if cfg!(target_os = "macos")
        && (encoders.contains("h264_videotoolbox") || hwaccels.contains("videotoolbox"))
    {
        stacks.push(HardwareAccelerationStackKind::Videotoolbox);
    }
    stacks
}

fn validate_stacks(
    ffmpeg: &ResolvedMediaTool,
    backend: &FfmpegStreamWorkerBackend,
    validation_root_dir: &Path,
    environment: &HardwareProbeEnvironment,
) -> Vec<StackValidation> {
    let applicable = applicable_stacks(&environment.ffmpeg_encoders, &environment.ffmpeg_hwaccels);
    let mut validations = Vec::new();
    for stack_kind in [
        HardwareAccelerationStackKind::Qsv,
        HardwareAccelerationStackKind::Vaapi,
        HardwareAccelerationStackKind::Nvenc,
        HardwareAccelerationStackKind::Amf,
        HardwareAccelerationStackKind::V4l2m2m,
        HardwareAccelerationStackKind::Rkmpp,
        HardwareAccelerationStackKind::Videotoolbox,
    ] {
        let is_applicable = applicable.contains(&stack_kind);
        let validation = match stack_kind {
            HardwareAccelerationStackKind::Qsv => validate_qsv(
                ffmpeg,
                backend,
                validation_root_dir,
                environment,
                is_applicable,
            ),
            HardwareAccelerationStackKind::Vaapi => validate_vaapi(
                ffmpeg,
                backend,
                validation_root_dir,
                environment,
                is_applicable,
            ),
            HardwareAccelerationStackKind::Nvenc => validate_nvenc(
                ffmpeg,
                backend,
                validation_root_dir,
                environment,
                is_applicable,
            ),
            HardwareAccelerationStackKind::Amf => {
                validate_amf(ffmpeg, validation_root_dir, environment, is_applicable)
            }
            HardwareAccelerationStackKind::V4l2m2m => {
                validate_v4l2m2m(ffmpeg, validation_root_dir, environment, is_applicable)
            }
            HardwareAccelerationStackKind::Rkmpp => validate_rkmpp(
                ffmpeg,
                backend,
                validation_root_dir,
                environment,
                is_applicable,
            ),
            HardwareAccelerationStackKind::Videotoolbox => validate_videotoolbox(
                ffmpeg,
                backend,
                validation_root_dir,
                environment,
                is_applicable,
            ),
        };
        validations.push(validation);
    }
    validations
}

fn validate_qsv(
    ffmpeg: &ResolvedMediaTool,
    backend: &FfmpegStreamWorkerBackend,
    validation_root_dir: &Path,
    environment: &HardwareProbeEnvironment,
    applicable: bool,
) -> StackValidation {
    let supports_resize = environment.ffmpeg_filters.contains("scale_qsv");
    let supports_hdr_tonemap = environment.ffmpeg_filters.contains("vpp_qsv");
    let supports_deinterlace = environment.ffmpeg_filters.contains("deinterlace_qsv");
    let supports_h264_encode = environment.ffmpeg_encoders.contains("h264_qsv");
    let supports_hevc_encode = environment.ffmpeg_encoders.contains("hevc_qsv");
    let supports_av1_encode = environment.ffmpeg_encoders.contains("av1_qsv");
    let supports_encode_only_hybrid = supports_h264_encode;
    let mut status = base_stack_status(HardwareAccelerationStackKind::Qsv, applicable);
    status.supports_resize = supports_resize;
    status.supports_hdr_tonemap = supports_hdr_tonemap;
    status.supports_deinterlace = supports_deinterlace;
    status.supports_encode_only_hybrid = supports_encode_only_hybrid;
    status.supports_h264_encode = supports_h264_encode;
    status.supports_hevc_encode = supports_hevc_encode;
    status.supports_av1_encode = supports_av1_encode;
    if !applicable || !supports_encode_only_hybrid {
        status.decode_profiles = unavailable_decode_profiles(
            "Quick Sync is not available for full-hardware decode validation on this host.",
        );
        return StackValidation { status };
    }

    let mut selected_path = None;
    if let Some(path) = ffmpeg.path.as_ref() {
        if smoke_validate_hls(
            path,
            validation_root_dir,
            "qsv-native",
            &[
                "-init_hw_device",
                "qsv=qs",
                "-filter_hw_device",
                "qs",
                "-vf",
                "format=nv12,hwupload=extra_hw_frames=64",
                "-c:v",
                "h264_qsv",
            ],
        )
        .is_ok()
        {
            status.validation_state = HardwareAccelerationValidationState::Validated;
            status.last_validated_at_ms = Some(TimestampMs::now().0);
            status.device_name = Some("qsv".to_string());
            selected_path = Some(TranscodeExecutionPath {
                mode: volt_model::media_runtime::HardwareAccelerationExecutionMode::FullHardware,
                stack_kind: Some(HardwareAccelerationStackKind::Qsv),
                device_name: Some("qsv".to_string()),
                device_path: None,
            });
        }

        if selected_path.is_none()
            && let Some(render_node) = environment
                .host_devices
                .iter()
                .find_map(|device| device.render_node.clone())
            && smoke_validate_hls(
                path,
                validation_root_dir,
                "qsv-vaapi",
                &[
                    "-init_hw_device",
                    &format!("vaapi=va:{render_node}"),
                    "-init_hw_device",
                    "qsv=qs@va",
                    "-filter_hw_device",
                    "qs",
                    "-vf",
                    "format=nv12,hwupload=extra_hw_frames=64",
                    "-c:v",
                    "h264_qsv",
                ],
            )
            .is_ok()
        {
            status.validation_state = HardwareAccelerationValidationState::Validated;
            status.last_validated_at_ms = Some(TimestampMs::now().0);
            status.device_name = Some("qsv@vaapi".to_string());
            status.device_path = Some(render_node.clone());
            selected_path = Some(TranscodeExecutionPath {
                mode: volt_model::media_runtime::HardwareAccelerationExecutionMode::FullHardware,
                stack_kind: Some(HardwareAccelerationStackKind::Qsv),
                device_name: Some("qsv@vaapi".to_string()),
                device_path: Some(render_node),
            });
        }
    }

    if let Some(execution_path) = selected_path {
        finalize_decode_profiles(
            &mut status,
            validate_full_hardware_decode_profiles(
                backend,
                validation_root_dir,
                environment,
                &execution_path,
                "qsv",
            ),
        );
        if !status.supports_full_hardware {
            status.last_error_summary = Some(
                "Quick Sync passed the synthetic HLS smoke test, but VOLT did not validate full-hardware decode for any shipped source profile."
                    .to_string(),
            );
        }
    } else {
        status.validation_state = HardwareAccelerationValidationState::Degraded;
        status.last_error_summary = Some(
            "VOLT detected Quick Sync support in ffmpeg, but the synthetic HLS smoke test failed."
                .to_string(),
        );
        status.decode_profiles = unavailable_decode_profiles(
            "Quick Sync did not reach fixture-backed decode validation because phase-one smoke validation failed.",
        );
    }
    StackValidation { status }
}

fn validate_vaapi(
    ffmpeg: &ResolvedMediaTool,
    backend: &FfmpegStreamWorkerBackend,
    validation_root_dir: &Path,
    environment: &HardwareProbeEnvironment,
    applicable: bool,
) -> StackValidation {
    let supports_resize = environment.ffmpeg_filters.contains("scale_vaapi");
    let supports_hdr_tonemap = environment.ffmpeg_filters.contains("tonemap_vaapi");
    let supports_deinterlace = environment.ffmpeg_filters.contains("deinterlace_vaapi");
    let supports_h264_encode = environment.ffmpeg_encoders.contains("h264_vaapi");
    let supports_hevc_encode = environment.ffmpeg_encoders.contains("hevc_vaapi");
    let supports_av1_encode = environment.ffmpeg_encoders.contains("av1_vaapi");
    let supports_encode_only_hybrid = supports_h264_encode;
    let mut status = base_stack_status(HardwareAccelerationStackKind::Vaapi, applicable);
    status.supports_resize = supports_resize;
    status.supports_hdr_tonemap = supports_hdr_tonemap;
    status.supports_deinterlace = supports_deinterlace;
    status.supports_encode_only_hybrid = supports_encode_only_hybrid;
    status.supports_h264_encode = supports_h264_encode;
    status.supports_hevc_encode = supports_hevc_encode;
    status.supports_av1_encode = supports_av1_encode;
    if !applicable || !supports_encode_only_hybrid {
        status.decode_profiles = unavailable_decode_profiles(
            "VAAPI is not available for full-hardware decode validation on this host.",
        );
        return StackValidation { status };
    }

    if let Some(path) = ffmpeg.path.as_ref()
        && let Some(render_node) = environment
            .host_devices
            .iter()
            .find_map(|device| device.render_node.clone())
    {
        if smoke_validate_hls(
            path,
            validation_root_dir,
            "vaapi",
            &[
                "-vaapi_device",
                &render_node,
                "-vf",
                "format=nv12,hwupload",
                "-c:v",
                "h264_vaapi",
            ],
        )
        .is_ok()
        {
            status.validation_state = HardwareAccelerationValidationState::Validated;
            status.last_validated_at_ms = Some(TimestampMs::now().0);
            status.device_name = Some("vaapi".to_string());
            status.device_path = Some(render_node.clone());
            let execution_path = TranscodeExecutionPath {
                mode: volt_model::media_runtime::HardwareAccelerationExecutionMode::FullHardware,
                stack_kind: Some(HardwareAccelerationStackKind::Vaapi),
                device_name: Some("vaapi".to_string()),
                device_path: Some(render_node),
            };
            finalize_decode_profiles(
                &mut status,
                validate_full_hardware_decode_profiles(
                    backend,
                    validation_root_dir,
                    environment,
                    &execution_path,
                    "vaapi",
                ),
            );
            if !status.supports_full_hardware {
                status.last_error_summary = Some(
                    "VAAPI passed the synthetic HLS smoke test, but VOLT did not validate full-hardware decode for any shipped source profile."
                        .to_string(),
                );
            }
            return StackValidation { status };
        }
    }

    status.validation_state = HardwareAccelerationValidationState::Degraded;
    status.last_error_summary =
        Some("VOLT detected VAAPI support, but the synthetic HLS smoke test failed.".to_string());
    status.decode_profiles = unavailable_decode_profiles(
        "VAAPI did not reach fixture-backed decode validation because phase-one smoke validation failed.",
    );
    StackValidation { status }
}

fn validate_nvenc(
    ffmpeg: &ResolvedMediaTool,
    backend: &FfmpegStreamWorkerBackend,
    validation_root_dir: &Path,
    environment: &HardwareProbeEnvironment,
    applicable: bool,
) -> StackValidation {
    let supports_resize = environment.ffmpeg_filters.contains("scale_cuda");
    let has_cuda_tonemap = environment.ffmpeg_filters.contains("tonemap_cuda")
        && environment.ffmpeg_filters.contains("hwupload_cuda");
    let supports_deinterlace = (environment.ffmpeg_filters.contains("bwdif_cuda")
        || environment.ffmpeg_filters.contains("yadif_cuda"))
        && environment.ffmpeg_filters.contains("hwupload_cuda");
    let supports_h264_encode = environment.ffmpeg_encoders.contains("h264_nvenc");
    let supports_hevc_encode = environment.ffmpeg_encoders.contains("hevc_nvenc");
    let supports_av1_encode = environment.ffmpeg_encoders.contains("av1_nvenc");
    let supports_encode_only_hybrid = supports_h264_encode;
    let mut status = base_stack_status(HardwareAccelerationStackKind::Nvenc, applicable);
    status.supports_resize = supports_resize;
    status.supports_hdr_tonemap = has_cuda_tonemap;
    status.supports_deinterlace = supports_deinterlace;
    status.supports_encode_only_hybrid = supports_encode_only_hybrid;
    status.supports_h264_encode = supports_h264_encode;
    status.supports_hevc_encode = supports_hevc_encode;
    status.supports_av1_encode = supports_av1_encode;
    status.soft_limit = Some(NVENC_SOFT_LIMIT);
    if !applicable || !supports_encode_only_hybrid {
        status.decode_profiles = unavailable_decode_profiles(
            "NVENC is not available for full-hardware decode validation on this host.",
        );
        return StackValidation { status };
    }

    if let Some(path) = ffmpeg.path.as_ref()
        && smoke_validate_hls(path, validation_root_dir, "nvenc", &["-c:v", "h264_nvenc"]).is_ok()
    {
        status.validation_state = HardwareAccelerationValidationState::Validated;
        status.last_validated_at_ms = Some(TimestampMs::now().0);
        status.device_name = Some("nvenc".to_string());
        let execution_path = TranscodeExecutionPath {
            mode: volt_model::media_runtime::HardwareAccelerationExecutionMode::FullHardware,
            stack_kind: Some(HardwareAccelerationStackKind::Nvenc),
            device_name: Some("nvenc".to_string()),
            device_path: None,
        };
        finalize_decode_profiles(
            &mut status,
            validate_full_hardware_decode_profiles(
                backend,
                validation_root_dir,
                environment,
                &execution_path,
                "nvenc",
            ),
        );
        // Vulkan can be missing or broken on a card that encodes well, so having the filter
        // is not enough. Run the real conversion before HDR films are sent this way.
        if !has_cuda_tonemap
            && environment.ffmpeg_filters.contains("libplacebo")
            && let Some(fixture) = environment
                .fixture_bundle
                .as_ref()
                .and_then(|bundle| bundle.fixtures.get(&HardwareDecodeProfileKey::Hevc10Bit))
        {
            match fixture_validate_hls(
                backend,
                validation_root_dir,
                "nvenc-hdr",
                fixture,
                &execution_path,
                true,
            ) {
                Ok(()) => status.supports_hdr_tonemap = true,
                Err(error) => {
                    tracing::warn!(error = %format!("{error:#}"), "HDR conversion on the NVIDIA card failed its check, so HDR films are converted on the processor");
                }
            }
        }
        if !status.supports_full_hardware {
            status.last_error_summary = Some(
                "NVENC passed the synthetic HLS smoke test, but VOLT did not validate full-hardware decode for any shipped source profile."
                    .to_string(),
            );
        }
        return StackValidation { status };
    }

    status.validation_state = HardwareAccelerationValidationState::Degraded;
    status.last_error_summary =
        Some("VOLT detected NVENC support, but the synthetic HLS smoke test failed.".to_string());
    status.decode_profiles = unavailable_decode_profiles(
        "NVENC did not reach fixture-backed decode validation because phase-one smoke validation failed.",
    );
    StackValidation { status }
}

fn validate_amf(
    ffmpeg: &ResolvedMediaTool,
    validation_root_dir: &Path,
    environment: &HardwareProbeEnvironment,
    applicable: bool,
) -> StackValidation {
    let supports_h264_encode = environment.ffmpeg_encoders.contains("h264_amf");
    let supports_hevc_encode = environment.ffmpeg_encoders.contains("hevc_amf");
    let supports_av1_encode = environment.ffmpeg_encoders.contains("av1_amf");
    let supports_encode_only_hybrid = supports_h264_encode;
    let mut status = base_stack_status(HardwareAccelerationStackKind::Amf, applicable);
    status.supports_encode_only_hybrid = supports_encode_only_hybrid;
    status.supports_h264_encode = supports_h264_encode;
    status.supports_hevc_encode = supports_hevc_encode;
    status.supports_av1_encode = supports_av1_encode;
    status.decode_profiles = unavailable_decode_profiles(
        "AMD AMF remains encode-only hybrid in this slice until VOLT validates a stable full-hardware decode path.",
    );
    if !applicable || !supports_encode_only_hybrid {
        return StackValidation { status };
    }

    if let Some(path) = ffmpeg.path.as_ref()
        && smoke_validate_hls(path, validation_root_dir, "amf", &["-c:v", "h264_amf"]).is_ok()
    {
        status.validation_state = HardwareAccelerationValidationState::Validated;
        status.last_validated_at_ms = Some(TimestampMs::now().0);
        status.device_name = Some("amf".to_string());
        return StackValidation { status };
    }

    status.validation_state = HardwareAccelerationValidationState::Degraded;
    status.last_error_summary =
        Some("VOLT detected AMF support, but the synthetic HLS smoke test failed.".to_string());
    StackValidation { status }
}

fn validate_v4l2m2m(
    ffmpeg: &ResolvedMediaTool,
    validation_root_dir: &Path,
    environment: &HardwareProbeEnvironment,
    applicable: bool,
) -> StackValidation {
    let supports_h264_encode = environment.ffmpeg_encoders.contains("h264_v4l2m2m");
    let supports_hevc_encode = environment.ffmpeg_encoders.contains("hevc_v4l2m2m");
    let supports_encode_only_hybrid = supports_h264_encode;
    let mut status = base_stack_status(HardwareAccelerationStackKind::V4l2m2m, applicable);
    status.supports_encode_only_hybrid = supports_encode_only_hybrid;
    status.supports_h264_encode = supports_h264_encode;
    status.supports_hevc_encode = supports_hevc_encode;
    status.decode_profiles = unavailable_decode_profiles(
        "V4L2M2M is treated as encode-only hybrid until VOLT validates a stable full-hardware decode path.",
    );
    if !applicable || !supports_encode_only_hybrid {
        return StackValidation { status };
    }

    if let Some(path) = ffmpeg.path.as_ref()
        && smoke_validate_hls(
            path,
            validation_root_dir,
            "v4l2m2m",
            &["-c:v", "h264_v4l2m2m"],
        )
        .is_ok()
    {
        status.validation_state = HardwareAccelerationValidationState::Validated;
        status.last_validated_at_ms = Some(TimestampMs::now().0);
        status.device_name = Some("v4l2m2m".to_string());
        return StackValidation { status };
    }

    status.validation_state = HardwareAccelerationValidationState::Degraded;
    status.last_error_summary =
        Some("VOLT detected V4L2M2M support, but the synthetic HLS smoke test failed.".to_string());
    StackValidation { status }
}

fn validate_rkmpp(
    ffmpeg: &ResolvedMediaTool,
    backend: &FfmpegStreamWorkerBackend,
    validation_root_dir: &Path,
    environment: &HardwareProbeEnvironment,
    applicable: bool,
) -> StackValidation {
    let supports_resize = environment.ffmpeg_filters.contains("scale_rkrga")
        || environment.ffmpeg_filters.contains("vpp_rkrga");
    let supports_h264_encode = environment.ffmpeg_encoders.contains("h264_rkmpp");
    let supports_hevc_encode = environment.ffmpeg_encoders.contains("hevc_rkmpp");
    let supports_av1_encode = environment.ffmpeg_encoders.contains("av1_rkmpp");
    let supports_encode_only_hybrid = supports_h264_encode;
    let supports_full_hardware_chain = environment.ffmpeg_hwaccels.contains("rkmpp")
        && environment.ffmpeg_filters.contains("scale_rkrga")
        && environment.ffmpeg_filters.contains("vpp_rkrga");
    let supports_hdr_tonemap =
        supports_full_hardware_chain && environment.ffmpeg_filters.contains("tonemap_opencl");
    let mut status = base_stack_status(HardwareAccelerationStackKind::Rkmpp, applicable);
    status.supports_resize = supports_resize;
    status.supports_hdr_tonemap = supports_hdr_tonemap;
    status.supports_encode_only_hybrid = supports_encode_only_hybrid;
    status.supports_h264_encode = supports_h264_encode;
    status.supports_hevc_encode = supports_hevc_encode;
    status.supports_av1_encode = supports_av1_encode;
    if !applicable || !supports_encode_only_hybrid {
        status.decode_profiles = unavailable_decode_profiles(
            "RKMPP is not available for full-hardware decode validation on this host.",
        );
        return StackValidation { status };
    }

    if let Some(path) = ffmpeg.path.as_ref()
        && smoke_validate_hls(path, validation_root_dir, "rkmpp", &["-c:v", "h264_rkmpp"]).is_ok()
    {
        status.validation_state = HardwareAccelerationValidationState::Validated;
        status.last_validated_at_ms = Some(TimestampMs::now().0);
        status.device_name = Some("rkmpp".to_string());
        if supports_full_hardware_chain {
            let execution_path = TranscodeExecutionPath {
                mode: volt_model::media_runtime::HardwareAccelerationExecutionMode::FullHardware,
                stack_kind: Some(HardwareAccelerationStackKind::Rkmpp),
                device_name: Some("rkmpp".to_string()),
                device_path: None,
            };
            finalize_decode_profiles(
                &mut status,
                validate_full_hardware_decode_profiles(
                    backend,
                    validation_root_dir,
                    environment,
                    &execution_path,
                    "rkmpp",
                ),
            );
            if !status.supports_full_hardware {
                status.last_error_summary = Some(
                    "RKMPP passed the synthetic HLS smoke test, but VOLT did not validate full-hardware decode for any shipped source profile."
                        .to_string(),
                );
            }
        } else {
            status.decode_profiles = unavailable_decode_profiles(
                "RKMPP full-hardware decode requires FFmpeg rkmpp hwaccel plus RKRGA scale/vpp filters.",
            );
        }
        return StackValidation { status };
    }

    status.validation_state = HardwareAccelerationValidationState::Degraded;
    status.last_error_summary =
        Some("VOLT detected RKMPP support, but the synthetic HLS smoke test failed.".to_string());
    status.decode_profiles = unavailable_decode_profiles(
        "RKMPP did not reach fixture-backed decode validation because phase-one smoke validation failed.",
    );
    StackValidation { status }
}

fn validate_videotoolbox(
    ffmpeg: &ResolvedMediaTool,
    backend: &FfmpegStreamWorkerBackend,
    validation_root_dir: &Path,
    environment: &HardwareProbeEnvironment,
    applicable: bool,
) -> StackValidation {
    let supports_resize = environment.ffmpeg_filters.contains("scale_vt")
        || environment.ffmpeg_filters.contains("scale_videotoolbox");
    let supports_hdr_tonemap = environment.ffmpeg_filters.contains("scale_vt")
        || environment.ffmpeg_filters.contains("tonemap_videotoolbox");
    let supports_deinterlace = environment.ffmpeg_filters.contains("bwdif_videotoolbox")
        || environment.ffmpeg_filters.contains("yadif_videotoolbox");
    let supports_h264_encode = environment.ffmpeg_encoders.contains("h264_videotoolbox");
    let supports_hevc_encode = environment.ffmpeg_encoders.contains("hevc_videotoolbox");
    let supports_av1_encode = environment.ffmpeg_encoders.contains("av1_videotoolbox");
    let supports_encode_only_hybrid = supports_h264_encode;
    let mut status = base_stack_status(HardwareAccelerationStackKind::Videotoolbox, applicable);
    status.supports_resize = supports_resize;
    status.supports_hdr_tonemap = supports_hdr_tonemap;
    status.supports_deinterlace = supports_deinterlace;
    status.supports_encode_only_hybrid = supports_encode_only_hybrid;
    status.supports_h264_encode = supports_h264_encode;
    status.supports_hevc_encode = supports_hevc_encode;
    status.supports_av1_encode = supports_av1_encode;
    if !applicable || !supports_encode_only_hybrid {
        status.decode_profiles = unavailable_decode_profiles(
            "VideoToolbox is not available for full-hardware decode validation on this host.",
        );
        return StackValidation { status };
    }

    if let Some(path) = ffmpeg.path.as_ref()
        && smoke_validate_hls(
            path,
            validation_root_dir,
            "videotoolbox",
            &["-c:v", "h264_videotoolbox"],
        )
        .is_ok()
    {
        status.validation_state = HardwareAccelerationValidationState::Validated;
        status.last_validated_at_ms = Some(TimestampMs::now().0);
        status.device_name = Some("videotoolbox".to_string());
        let execution_path = TranscodeExecutionPath {
            mode: volt_model::media_runtime::HardwareAccelerationExecutionMode::FullHardware,
            stack_kind: Some(HardwareAccelerationStackKind::Videotoolbox),
            device_name: Some("videotoolbox".to_string()),
            device_path: None,
        };
        finalize_decode_profiles(
            &mut status,
            validate_full_hardware_decode_profiles(
                backend,
                validation_root_dir,
                environment,
                &execution_path,
                "videotoolbox",
            ),
        );
        if !status.supports_full_hardware {
            status.last_error_summary = Some(
                "VideoToolbox passed the synthetic HLS smoke test, but VOLT did not validate full-hardware decode for any shipped source profile."
                    .to_string(),
            );
        }
        return StackValidation { status };
    }

    status.validation_state = HardwareAccelerationValidationState::Degraded;
    status.last_error_summary = Some(
        "VOLT detected VideoToolbox support, but the synthetic HLS smoke test failed.".to_string(),
    );
    status.decode_profiles = unavailable_decode_profiles(
        "VideoToolbox did not reach fixture-backed decode validation because phase-one smoke validation failed.",
    );
    StackValidation { status }
}

fn base_stack_status(
    stack_kind: HardwareAccelerationStackKind,
    applicable: bool,
) -> HardwareAccelerationStackStatus {
    HardwareAccelerationStackStatus {
        stack_kind,
        validation_state: if applicable {
            HardwareAccelerationValidationState::Pending
        } else {
            HardwareAccelerationValidationState::Unavailable
        },
        applicable,
        device_name: None,
        device_path: None,
        supports_full_hardware: false,
        supports_encode_only_hybrid: false,
        supports_h264_encode: false,
        supports_hevc_encode: false,
        supports_av1_encode: false,
        supports_resize: false,
        supports_hdr_tonemap: false,
        supports_deinterlace: false,
        active_workers: 0,
        soft_limit: None,
        at_capacity: false,
        quarantine_until_ms: None,
        last_validated_at_ms: None,
        recent_startup_failures: 0,
        last_error_summary: None,
        decode_profiles: Vec::new(),
    }
}

fn finalize_decode_profiles(
    status: &mut HardwareAccelerationStackStatus,
    decode_profiles: Vec<HardwareDecodeProfileStatus>,
) {
    status.supports_full_hardware = decode_profiles
        .iter()
        .any(|profile| profile.full_hardware_supported);
    status.decode_profiles = decode_profiles;
}

fn unavailable_decode_profiles(summary: &str) -> Vec<HardwareDecodeProfileStatus> {
    HardwareDecodeProfileKey::all()
        .into_iter()
        .map(|profile_key| HardwareDecodeProfileStatus {
            profile_key,
            validation_state: HardwareAccelerationValidationState::Unavailable,
            full_hardware_supported: false,
            last_validated_at_ms: None,
            last_error_summary: Some(summary.to_string()),
        })
        .collect()
}

fn pending_decode_profiles() -> Vec<HardwareDecodeProfileStatus> {
    HardwareDecodeProfileKey::all()
        .into_iter()
        .map(|profile_key| HardwareDecodeProfileStatus {
            profile_key,
            validation_state: HardwareAccelerationValidationState::Pending,
            full_hardware_supported: false,
            last_validated_at_ms: None,
            last_error_summary: None,
        })
        .collect()
}

fn validate_full_hardware_decode_profiles(
    backend: &FfmpegStreamWorkerBackend,
    validation_root_dir: &Path,
    environment: &HardwareProbeEnvironment,
    execution_path: &TranscodeExecutionPath,
    label_prefix: &str,
) -> Vec<HardwareDecodeProfileStatus> {
    let Some(bundle) = environment.fixture_bundle.as_ref() else {
        let summary = environment
            .fixture_bundle_load_error
            .clone()
            .unwrap_or_else(|| {
                "VOLT could not load the checked-in media fixture bundle, so full-hardware decode validation is unavailable."
                    .to_string()
            });
        return unavailable_decode_profiles(&summary);
    };

    HardwareDecodeProfileKey::all()
        .into_iter()
        .map(|profile_key| {
            let Some(fixture) = bundle.fixtures.get(&profile_key) else {
                return HardwareDecodeProfileStatus {
                    profile_key,
                    validation_state: HardwareAccelerationValidationState::Unavailable,
                    full_hardware_supported: false,
                    last_validated_at_ms: None,
                    last_error_summary: Some(
                        "VOLT's checked-in media fixture bundle is missing this source profile."
                            .to_string(),
                    ),
                };
            };

            let validated_at_ms = TimestampMs::now().0;
            match fixture_validate_hls(
                backend,
                validation_root_dir,
                label_prefix,
                fixture,
                execution_path,
                false,
            ) {
                Ok(()) => HardwareDecodeProfileStatus {
                    profile_key,
                    validation_state: HardwareAccelerationValidationState::Validated,
                    full_hardware_supported: true,
                    last_validated_at_ms: Some(validated_at_ms),
                    last_error_summary: None,
                },
                Err(error) => HardwareDecodeProfileStatus {
                    profile_key,
                    validation_state: HardwareAccelerationValidationState::Degraded,
                    full_hardware_supported: false,
                    last_validated_at_ms: Some(validated_at_ms),
                    last_error_summary: Some(error.to_string()),
                },
            }
        })
        .collect()
}

fn fixture_validate_hls(
    backend: &FfmpegStreamWorkerBackend,
    validation_root_dir: &Path,
    label_prefix: &str,
    fixture: &crate::media_runtime::fixtures::MediaFixture,
    execution_path: &TranscodeExecutionPath,
    as_hdr: bool,
) -> Result<()> {
    let run_root = validation_root_dir.join(format!(
        "{}-{}-{}",
        label_prefix,
        fixture.manifest.key.as_str(),
        TimestampMs::now().0
    ));
    fs::create_dir_all(&run_root)?;
    let compilation = backend.compile_hls_worker(&HlsWorkerPlan {
        method: PlaybackMethod::HlsTranscode,
        source_path: fixture.path.clone(),
        work_dir: run_root.clone(),
        start_position_ms: 0,
        source_video: Some(HlsSourceVideo {
            dovi_profile: None,
            codec: Some(fixture.manifest.codec.clone()),
            profile: Some(fixture.manifest.profile.clone()),
            bit_depth: Some(fixture.manifest.bit_depth),
            color_range: None,
            color_range_type: None,
            color_transfer: as_hdr.then(|| "smpte2084".to_string()),
            frame_rate_millihz: None,
            is_interlaced: Some(false),
            rotation_degrees: None,
            is_anamorphic: Some(false),
        }),
        output_video_codec: HlsOutputVideoCodec::H264,
        target_video_ref_frames: None,
        target_video_level: None,
        target_video_width: None,
        target_video_height: None,
        target_video_bitrate_bps: None,
        output_audio_mode: HlsOutputAudioMode::Aac,
        target_audio_bitrate_bps: None,
        target_audio_sample_rate_hz: None,
        target_audio_channels: None,
        tone_map_hdr_to_sdr: as_hdr,
        selected_audio_track_index: None,
        selected_subtitle_track: None,
        transcode_execution_path: Some(execution_path.clone()),
    })?;
    let result = run_validation_compilation(
        &compilation.process.program,
        &compilation.process.args,
        compilation
            .process
            .current_dir
            .as_deref()
            .unwrap_or(&run_root),
    )
    .with_context(|| {
        format!(
            "{} fixture probe failed",
            fixture.manifest.key.display_name()
        )
    });
    let _ = fs::remove_dir_all(&run_root);
    result
}

fn initial_status(
    settings: &HardwareAccelerationPolicySettings,
    environment: &HardwareProbeEnvironment,
) -> HardwareAccelerationStatus {
    HardwareAccelerationStatus {
        state: if environment.ffmpeg_binary_path.is_some() {
            MediaRuntimeState::Degraded
        } else {
            MediaRuntimeState::Unavailable
        },
        encoding_profile: settings.encoding_profile,
        policy_mode: settings.policy_mode,
        forced_stack_kind: settings.forced_stack_kind,
        decode_policy: settings.decode_policy.clone(),
        host_fingerprint: environment.host_fingerprint.clone(),
        ffmpeg_binary_path: environment.ffmpeg_binary_path.clone(),
        ffmpeg_version: environment.ffmpeg_version.clone(),
        fixture_bundle_version: environment
            .fixture_bundle
            .as_ref()
            .map(|bundle| bundle.bundle_version.clone()),
        fixture_bundle_digest: environment
            .fixture_bundle
            .as_ref()
            .map(|bundle| bundle.bundle_digest.clone()),
        last_completed_validation_at_ms: None,
        validation_in_progress: false,
        host_devices: environment.host_devices.clone(),
        stacks: applicable_stacks(&environment.ffmpeg_encoders, &environment.ffmpeg_hwaccels)
            .into_iter()
            .map(|stack_kind| {
                let mut status = base_stack_status(stack_kind, true);
                status.decode_profiles = pending_decode_profiles();
                status
            })
            .collect(),
        recommendation: HardwareAccelerationRecommendation {
            execution_path: TranscodeExecutionPath::software(),
            selection_reason: if environment.ffmpeg_binary_path.is_some() {
                HardwareAccelerationSelectionReason::AutomaticValidationPending
            } else {
                HardwareAccelerationSelectionReason::NoValidatedHardwareStack
            },
            summary: if environment.ffmpeg_binary_path.is_some() {
                "VOLT is using software transcoding until hardware validation completes."
                    .to_string()
            } else {
                "VOLT could not locate ffmpeg for hardware validation.".to_string()
            },
        },
    }
}

fn overlay_status_from_persisted(
    mut persisted: HardwareAccelerationStatus,
    settings: &HardwareAccelerationPolicySettings,
    environment: &HardwareProbeEnvironment,
) -> HardwareAccelerationStatus {
    persisted.encoding_profile = settings.encoding_profile;
    persisted.policy_mode = settings.policy_mode;
    persisted.forced_stack_kind = settings.forced_stack_kind;
    persisted.decode_policy = settings.decode_policy.clone();
    persisted.host_fingerprint = environment.host_fingerprint.clone();
    persisted.ffmpeg_binary_path = environment.ffmpeg_binary_path.clone();
    persisted.ffmpeg_version = environment.ffmpeg_version.clone();
    persisted.fixture_bundle_version = environment
        .fixture_bundle
        .as_ref()
        .map(|bundle| bundle.bundle_version.clone());
    persisted.fixture_bundle_digest = environment
        .fixture_bundle
        .as_ref()
        .map(|bundle| bundle.bundle_digest.clone());
    persisted.validation_in_progress = false;
    for stack in &mut persisted.stacks {
        stack.active_workers = 0;
        stack.at_capacity = false;
        stack.quarantine_until_ms = None;
        stack.recent_startup_failures = 0;
    }
    persisted
}

fn load_policy_settings(
    store: Option<&store::HardwareAccelerationStore>,
) -> Result<HardwareAccelerationPolicySettings> {
    match store {
        Some(store) => store.load_policy_settings(),
        None => Ok(HardwareAccelerationPolicySettings::default()),
    }
}

fn save_policy_settings(
    store: Option<&store::HardwareAccelerationStore>,
    settings: &HardwareAccelerationPolicySettings,
) -> Result<()> {
    if let Some(store) = store {
        store.save_policy_settings(settings)?;
    }
    Ok(())
}

fn load_persisted_state(
    store: Option<&store::HardwareAccelerationStore>,
) -> Result<Option<PersistedHardwareAccelerationState>> {
    match store {
        Some(store) => store.load_persisted_state(),
        None => Ok(None),
    }
}

fn save_persisted_state(
    store: Option<&store::HardwareAccelerationStore>,
    status: &HardwareAccelerationStatus,
) -> Result<()> {
    if let Some(store) = store {
        store.save_persisted_state(status)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
