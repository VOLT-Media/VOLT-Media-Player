use std::sync::Arc;

use anyhow::Result;
use volt_model::media_runtime::{
    HardwareAccelerationSelectionReason, MediaBackendStatus, TranscodeExecutionPath,
    TranscodeRequirements,
};

use crate::config::AppConfig;
use crate::media_runtime::hardware::{HardwareAccelerationService, HardwareSelectionPlan};
use crate::media_runtime::service::MediaRuntimeService;
use crate::media_runtime::stream::{HlsWorkerPlan, OfflineFilePlan, StreamWorkerBackend, StreamWorkerCompilation};

#[derive(Debug, Clone)]
pub struct TranscodeService {
    backend: Arc<dyn StreamWorkerBackend>,
    hardware: HardwareAccelerationService,
}

#[derive(Debug, Clone)]
pub struct CompiledHlsWorkerPlan {
    pub compilation: StreamWorkerCompilation,
    pub execution_path: TranscodeExecutionPath,
    pub selection_reason: HardwareAccelerationSelectionReason,
    pub fallback_path: Option<TranscodeExecutionPath>,
}

impl TranscodeService {
    pub fn new(config: &AppConfig) -> Self {
        let media_runtime = MediaRuntimeService::from_config(config);
        Self::with_media_runtime(&media_runtime)
    }

    pub fn with_media_runtime(media_runtime: &MediaRuntimeService) -> Self {
        Self {
            backend: media_runtime.stream_backend(),
            hardware: media_runtime.hardware_acceleration(),
        }
    }

    pub fn status(&self) -> MediaBackendStatus {
        self.backend.status()
    }

    pub fn supports_hls_remux(&self) -> bool {
        self.status().capabilities.can_hls_remux
    }

    pub fn supports_hls_transcode(&self) -> bool {
        self.status().capabilities.can_hls_transcode
    }

    pub fn supported_hls_transcode_video_codecs(&self) -> Vec<String> {
        self.status()
            .capabilities
            .supported_hls_transcode_video_codecs
    }

    pub fn compile_hls_worker(&self, plan: &HlsWorkerPlan) -> Result<StreamWorkerCompilation> {
        self.backend
            .compile_hls_worker_with_profile(plan, self.hardware.policy_settings().encoding_profile)
    }

    pub fn compile_hls_worker_with_derived_requirements(
        &self,
        plan: &HlsWorkerPlan,
    ) -> Result<CompiledHlsWorkerPlan> {
        let requirements = requirements_for_hls_worker(plan);
        self.compile_hls_worker_with_requirements(plan, &requirements)
    }

    pub(crate) fn select_execution_plan(
        &self,
        requirements: &TranscodeRequirements,
    ) -> Result<HardwareSelectionPlan> {
        self.hardware.select_execution_plan(requirements)
    }

    pub fn compile_hls_worker_with_requirements(
        &self,
        plan: &HlsWorkerPlan,
        requirements: &TranscodeRequirements,
    ) -> Result<CompiledHlsWorkerPlan> {
        if plan.method != volt_model::playback::model::PlaybackMethod::HlsTranscode {
            return Ok(CompiledHlsWorkerPlan {
                compilation: self.backend.compile_hls_worker_with_profile(
                    plan,
                    self.hardware.policy_settings().encoding_profile,
                )?,
                execution_path: TranscodeExecutionPath::software(),
                selection_reason: HardwareAccelerationSelectionReason::PolicySoftwareOnly,
                fallback_path: None,
            });
        }

        let selection = self.select_execution_plan(requirements)?;
        let mut selected_plan = plan.clone();
        selected_plan.transcode_execution_path = Some(selection.primary_path.clone());
        let compilation = self.backend.compile_hls_worker_with_profile(
            &selected_plan,
            self.hardware.policy_settings().encoding_profile,
        )?;
        Ok(CompiledHlsWorkerPlan {
            compilation,
            execution_path: selection.primary_path,
            selection_reason: selection.selection_reason,
            fallback_path: selection.fallback_path,
        })
    }

    pub fn compile_hls_worker_for_path(
        &self,
        plan: &HlsWorkerPlan,
        execution_path: TranscodeExecutionPath,
    ) -> Result<StreamWorkerCompilation> {
        let mut selected_plan = plan.clone();
        selected_plan.transcode_execution_path = Some(execution_path);
        self.backend.compile_hls_worker_with_profile(
            &selected_plan,
            self.hardware.policy_settings().encoding_profile,
        )
    }

    /// Every way this server can make the file, best first. A graphics driver can refuse a
    /// particular film, and the last one always works without it.
    pub fn compile_offline_file(&self, plan: &OfflineFilePlan) -> Result<Vec<StreamWorkerCompilation>> {
        let profile = self.hardware.policy_settings().encoding_profile;
        let mut paths = Vec::new();
        if plan.video.method == volt_model::playback::model::PlaybackMethod::HlsTranscode {
            if let Ok(selection) = self.select_execution_plan(&requirements_for_hls_worker(&plan.video)) {
                paths.push(selection.primary_path);
                paths.extend(selection.fallback_path);
            }
        }
        if !paths.contains(&TranscodeExecutionPath::software()) {
            paths.push(TranscodeExecutionPath::software());
        }
        paths
            .into_iter()
            .map(|path| {
                let mut plan = plan.clone();
                plan.video.transcode_execution_path = Some(path);
                self.backend.compile_offline_file(&plan, profile)
            })
            .collect()
    }

    pub fn hardware_acceleration(&self) -> HardwareAccelerationService {
        self.hardware.clone()
    }
}

fn requirements_for_hls_worker(plan: &HlsWorkerPlan) -> TranscodeRequirements {
    let source_video = plan.source_video.as_ref();
    TranscodeRequirements {
        source_video_codec: source_video.and_then(|video| video.codec.clone()),
        source_width: None,
        source_height: None,
        source_bit_depth: source_video.and_then(|video| video.bit_depth),
        source_profile: source_video.and_then(|video| video.profile.clone()),
        source_pixel_format: None,
        needs_resize: plan.target_video_width.is_some() || plan.target_video_height.is_some(),
        needs_burn_in: plan
            .selected_subtitle_track
            .as_ref()
            .is_some_and(|track| track.requires_transcode()),
        needs_tonemap: plan.tone_map_hdr_to_sdr,
        needs_deinterlace: source_video
            .and_then(|video| video.is_interlaced)
            .unwrap_or(false),
        target_video_codec: plan.output_video_codec.as_str().to_string(),
    }
}

impl Default for TranscodeService {
    fn default() -> Self {
        Self::new(&AppConfig::default())
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use crate::media_runtime::stream::{
        HlsOutputAudioMode, HlsOutputVideoCodec, HlsSourceVideo, HlsSubtitleTrack,
    };

    use super::*;
    use volt_model::library::SubtitleDeliveryKind;
    use volt_model::media_runtime::{
        HardwareAccelerationExecutionMode, HardwareAccelerationStackKind,
        MediaHardwareAcceleration, TranscodeExecutionPath,
    };
    use volt_model::playback::model::{
        PlaybackMethod, PlaybackSubtitleRenderMode, PlaybackSubtitleTrackOption,
        PlaybackTrackSwitchPolicy,
    };

    fn args_as_strings(spec: &StreamWorkerCompilation) -> Vec<String> {
        spec.debug_args
            .iter()
            .map(|value| value.to_string_lossy().into_owned())
            .collect()
    }

    fn test_service(ffmpeg_path: PathBuf) -> TranscodeService {
        test_service_with_config(ffmpeg_path, |_| {})
    }

    fn test_service_with_config(
        ffmpeg_path: PathBuf,
        configure: impl FnOnce(&mut AppConfig),
    ) -> TranscodeService {
        let mut config = AppConfig::default();
        config.media_ffmpeg_path = Some(ffmpeg_path);
        configure(&mut config);
        TranscodeService::new(&config)
    }

    fn source_video(codec: &str, bit_depth: u32) -> Option<HlsSourceVideo> {
        Some(HlsSourceVideo {
            dovi_profile: None,
            codec: Some(codec.to_string()),
            profile: None,
            bit_depth: Some(bit_depth),
            color_range: None,
            color_range_type: None,
            color_transfer: None,
            frame_rate_millihz: Some(24_000),
            is_interlaced: Some(false),
            rotation_degrees: None,
            is_anamorphic: Some(false),
        })
    }

    #[test]
    fn requirements_for_hls_worker_should_reflect_source_and_filter_needs() {
        let mut source_video = source_video("hevc", 10).expect("source video");
        source_video.profile = Some("Main 10".to_string());
        source_video.is_interlaced = Some(true);
        let plan = HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path: PathBuf::from("movie.mkv"),
            work_dir: PathBuf::from("work"),
            start_position_ms: 0,
            source_video: Some(source_video),
            output_video_codec: HlsOutputVideoCodec::Hevc,
            target_video_ref_frames: None,
            target_video_level: None,
            target_video_width: Some(1920),
            target_video_height: None,
            target_video_bitrate_bps: None,
            output_audio_mode: HlsOutputAudioMode::Aac,
            target_audio_bitrate_bps: None,
            target_audio_sample_rate_hz: None,
            target_audio_channels: None,
            tone_map_hdr_to_sdr: true,
            selected_audio_track_index: None,
            selected_subtitle_track: Some(HlsSubtitleTrack {
                option: PlaybackSubtitleTrackOption {
                    stream_index: 3,
                    codec: Some("hdmv_pgs_subtitle".to_string()),
                    language: Some("eng".to_string()),
                    is_default: false,
                    is_forced: false,
                    is_sdh: false,
                    title: Some("English".to_string()),
                    delivery_kind: SubtitleDeliveryKind::EmbeddedImage,
                    status: volt_model::playback::model::PlaybackSubtitleTrackStatus::Ready,
                    requires_transcode: true,
                    render_mode: PlaybackSubtitleRenderMode::BurnIn,
                    switch_policy: PlaybackTrackSwitchPolicy::RestartPlayback,
                    delivery_url: None,
                },
                source_path: None,
                artifact_path: None,
                fonts_dir: None,
            }),
            transcode_execution_path: None,
        };

        let requirements = requirements_for_hls_worker(&plan);

        assert_eq!(requirements.source_video_codec.as_deref(), Some("hevc"));
        assert_eq!(requirements.source_bit_depth, Some(10));
        assert_eq!(requirements.source_profile.as_deref(), Some("Main 10"));
        assert!(requirements.needs_resize);
        assert!(requirements.needs_burn_in);
        assert!(requirements.needs_tonemap);
        assert!(requirements.needs_deinterlace);
        assert_eq!(requirements.target_video_codec, "hevc");
    }

    #[test]
    fn compile_hls_worker_should_build_remux_args() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let ffmpeg_path = temp.path().join("ffmpeg");
        std::fs::write(&ffmpeg_path, [])?;
        let service = test_service(ffmpeg_path);
        let source_path = temp.path().join("movie.mkv");
        let work_dir = temp.path().join("work");
        std::fs::create_dir_all(&work_dir)?;

        let mut plan = HlsWorkerPlan {
            method: PlaybackMethod::HlsRemux,
            source_path,
            work_dir,
            start_position_ms: 12_345,
            source_video: None,
            output_video_codec: HlsOutputVideoCodec::H264,
            target_video_ref_frames: None,
            target_video_level: None,
            target_video_width: None,
            target_video_height: None,
            target_video_bitrate_bps: None,
            output_audio_mode: HlsOutputAudioMode::Copy,
            target_audio_bitrate_bps: None,
            target_audio_sample_rate_hz: None,
            target_audio_channels: None,
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: Some(2),
            selected_subtitle_track: None,
            transcode_execution_path: None,
        };
        let spec = service.compile_hls_worker(&plan)?;
        let args = args_as_strings(&spec);

        assert_eq!(spec.debug_label, "ffmpeg-hls_remux");
        assert!(args.windows(2).any(|pair| pair == ["-ss", "12.345"]));
        assert!(args.windows(2).any(|pair| pair == ["-c:v", "copy"]));
        assert!(args.windows(2).any(|pair| pair == ["-c:a", "copy"]));
        assert!(args.windows(2).any(|pair| pair == ["-map", "0:2"]));
        assert!(
            args.windows(2)
                .any(|pair| pair == ["-hls_segment_type", "fmp4"])
        );

        // Sound the device cannot play: convert it, keep copying the picture.
        plan.output_audio_mode = HlsOutputAudioMode::Aac;
        plan.target_audio_channels = Some(6);
        let args = args_as_strings(&service.compile_hls_worker(&plan)?);
        assert!(
            args.windows(3)
                .any(|args| args == ["-ss", "12.345", "-noaccurate_seek"])
        );
        assert!(args.windows(2).any(|pair| pair == ["-c:v", "copy"]));
        assert!(args.windows(2).any(|pair| pair == ["-c:a", "aac"]));
        assert!(args.windows(2).any(|pair| pair == ["-ac", "6"]));
        Ok(())
    }

    #[test]
    fn compile_hls_worker_should_build_transcode_args() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let ffmpeg_path = temp.path().join("ffmpeg");
        std::fs::write(&ffmpeg_path, [])?;
        let service = test_service(ffmpeg_path);
        let source_path = temp.path().join("movie.mkv");
        let work_dir = temp.path().join("work");
        std::fs::create_dir_all(&work_dir)?;

        let spec = service.compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path,
            work_dir,
            start_position_ms: 0,
            source_video: None,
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
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: None,
            selected_subtitle_track: None,
            transcode_execution_path: None,
        })?;
        let args = args_as_strings(&spec);

        assert_eq!(spec.debug_label, "ffmpeg-hls_transcode");
        assert!(args.windows(2).any(|pair| pair == ["-c:v", "libx264"]));
        assert!(args.windows(2).any(|pair| pair == ["-profile:v", "high"]));
        assert!(args.windows(2).any(|pair| pair == ["-level:v", "4.1"]));
        assert!(args.windows(2).any(|pair| pair == ["-pix_fmt", "yuv420p"]));
        assert!(args.windows(2).any(|pair| pair == ["-c:a", "aac"]));
        assert!(args.windows(2).any(|pair| pair == ["-b:a", "256k"]));
        assert!(args.windows(2).any(|pair| pair == ["-ac", "2"]));
        assert!(args.windows(2).any(|pair| pair == ["-map", "0:a:0?"]));
        Ok(())
    }

    #[test]
    fn compile_hls_worker_should_apply_target_audio_constraints() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let ffmpeg_path = temp.path().join("ffmpeg");
        std::fs::write(&ffmpeg_path, [])?;
        let service = test_service(ffmpeg_path);
        let source_path = temp.path().join("movie.mkv");
        let work_dir = temp.path().join("work");
        std::fs::create_dir_all(&work_dir)?;

        let spec = service.compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path,
            work_dir,
            start_position_ms: 0,
            source_video: None,
            output_video_codec: HlsOutputVideoCodec::H264,
            target_video_ref_frames: None,
            target_video_level: None,
            target_video_width: None,
            target_video_height: None,
            target_video_bitrate_bps: None,
            output_audio_mode: HlsOutputAudioMode::Aac,
            target_audio_bitrate_bps: Some(96_000),
            target_audio_sample_rate_hz: Some(44_100),
            target_audio_channels: Some(1),
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: None,
            selected_subtitle_track: None,
            transcode_execution_path: None,
        })?;
        let args = args_as_strings(&spec);

        assert!(args.windows(2).any(|pair| pair == ["-c:a", "aac"]));
        assert!(args.windows(2).any(|pair| pair == ["-b:a", "96k"]));
        assert!(args.windows(2).any(|pair| pair == ["-ac", "1"]));
        assert!(args.windows(2).any(|pair| pair == ["-ar", "44100"]));
        Ok(())
    }

    #[test]
    fn compile_hls_worker_should_apply_target_video_level() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let ffmpeg_path = temp.path().join("ffmpeg");
        std::fs::write(&ffmpeg_path, [])?;
        let service = test_service(ffmpeg_path);
        let source_path = temp.path().join("movie.mkv");
        let work_dir = temp.path().join("work");
        std::fs::create_dir_all(&work_dir)?;

        let spec = service.compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path,
            work_dir,
            start_position_ms: 0,
            source_video: source_video("h264", 8),
            output_video_codec: HlsOutputVideoCodec::H264,
            target_video_ref_frames: None,
            target_video_level: Some("5.2".to_string()),
            target_video_width: None,
            target_video_height: None,
            target_video_bitrate_bps: None,
            output_audio_mode: HlsOutputAudioMode::Aac,
            target_audio_bitrate_bps: None,
            target_audio_sample_rate_hz: None,
            target_audio_channels: None,
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: None,
            selected_subtitle_track: None,
            transcode_execution_path: None,
        })?;
        let args = args_as_strings(&spec);

        assert!(args.windows(2).any(|pair| pair == ["-level:v", "5.2"]));
        Ok(())
    }

    #[test]
    fn compile_hls_worker_should_apply_h264_ref_frame_cap() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let ffmpeg_path = temp.path().join("ffmpeg");
        std::fs::write(&ffmpeg_path, [])?;
        let service = test_service(ffmpeg_path);
        let source_path = temp.path().join("movie.mkv");
        let work_dir = temp.path().join("work");
        std::fs::create_dir_all(&work_dir)?;

        let spec = service.compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path,
            work_dir,
            start_position_ms: 0,
            source_video: source_video("h264", 8),
            output_video_codec: HlsOutputVideoCodec::H264,
            target_video_ref_frames: Some(2),
            target_video_level: None,
            target_video_width: None,
            target_video_height: None,
            target_video_bitrate_bps: None,
            output_audio_mode: HlsOutputAudioMode::Aac,
            target_audio_bitrate_bps: None,
            target_audio_sample_rate_hz: None,
            target_audio_channels: None,
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: None,
            selected_subtitle_track: None,
            transcode_execution_path: None,
        })?;
        let args = args_as_strings(&spec);

        assert!(
            args.windows(2)
                .any(|pair| pair == ["-x264-params", "ref=2"])
        );
        Ok(())
    }

    #[test]
    fn compile_hls_worker_should_fall_back_to_software_when_hardware_cannot_cap_refs() -> Result<()>
    {
        let temp = tempfile::tempdir()?;
        let ffmpeg_path = temp.path().join("ffmpeg");
        std::fs::write(&ffmpeg_path, [])?;
        let service = test_service_with_config(ffmpeg_path.clone(), |config| {
            config.media_hardware_acceleration = MediaHardwareAcceleration::Vaapi;
        });
        let source_path = temp.path().join("movie.mkv");
        let work_dir = temp.path().join("work");
        std::fs::create_dir_all(&work_dir)?;

        let spec = service.compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path,
            work_dir,
            start_position_ms: 0,
            source_video: source_video("h264", 8),
            output_video_codec: HlsOutputVideoCodec::H264,
            target_video_ref_frames: Some(2),
            target_video_level: None,
            target_video_width: None,
            target_video_height: None,
            target_video_bitrate_bps: None,
            output_audio_mode: HlsOutputAudioMode::Aac,
            target_audio_bitrate_bps: None,
            target_audio_sample_rate_hz: None,
            target_audio_channels: None,
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: None,
            selected_subtitle_track: None,
            transcode_execution_path: None,
        })?;
        let args = args_as_strings(&spec);

        assert!(args.windows(2).any(|pair| pair == ["-c:v", "libx264"]));
        assert!(!args.windows(2).any(|pair| pair == ["-c:v", "h264_vaapi"]));
        assert!(
            args.windows(2)
                .any(|pair| pair == ["-x264-params", "ref=2"])
        );
        Ok(())
    }

    #[test]
    fn compile_hls_worker_should_apply_videotoolbox_ref_frame_cap() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let ffmpeg_path = temp.path().join("ffmpeg");
        std::fs::write(&ffmpeg_path, [])?;
        let service = test_service_with_config(ffmpeg_path, |config| {
            config.media_hardware_acceleration = MediaHardwareAcceleration::VideoToolbox;
        });
        let source_path = temp.path().join("movie.mkv");
        let work_dir = temp.path().join("work");
        std::fs::create_dir_all(&work_dir)?;

        let spec = service.compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path,
            work_dir,
            start_position_ms: 0,
            source_video: source_video("h264", 8),
            output_video_codec: HlsOutputVideoCodec::H264,
            target_video_ref_frames: Some(2),
            target_video_level: None,
            target_video_width: None,
            target_video_height: None,
            target_video_bitrate_bps: None,
            output_audio_mode: HlsOutputAudioMode::Aac,
            target_audio_bitrate_bps: None,
            target_audio_sample_rate_hz: None,
            target_audio_channels: None,
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: None,
            selected_subtitle_track: None,
            transcode_execution_path: None,
        })?;
        let args = args_as_strings(&spec);

        assert!(
            args.windows(2)
                .any(|pair| pair == ["-c:v", "h264_videotoolbox"])
        );
        assert!(args.windows(2).any(|pair| pair == ["-max_ref_frames", "2"]));
        Ok(())
    }

    #[test]
    fn compile_hls_worker_should_deinterlace_interlaced_sources() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let ffmpeg_path = temp.path().join("ffmpeg");
        std::fs::write(&ffmpeg_path, [])?;
        let service = test_service(ffmpeg_path);
        let source_path = temp.path().join("movie.mkv");
        let work_dir = temp.path().join("work");
        std::fs::create_dir_all(&work_dir)?;
        let mut source_video = source_video("h264", 8).expect("source video");
        source_video.is_interlaced = Some(true);

        let spec = service.compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path,
            work_dir,
            start_position_ms: 0,
            source_video: Some(source_video),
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
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: None,
            selected_subtitle_track: None,
            transcode_execution_path: None,
        })?;
        let args = args_as_strings(&spec);

        assert!(args.windows(2).any(|pair| pair == ["-vf", "bwdif=0:-1:0"]));
        Ok(())
    }

    #[test]
    fn compile_hls_worker_should_transpose_rotated_sources_and_clear_metadata() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let ffmpeg_path = temp.path().join("ffmpeg");
        std::fs::write(&ffmpeg_path, [])?;
        let service = test_service(ffmpeg_path);
        let source_path = temp.path().join("movie.mkv");
        let work_dir = temp.path().join("work");
        std::fs::create_dir_all(&work_dir)?;
        let mut source_video = source_video("h264", 8).expect("source video");
        source_video.rotation_degrees = Some(270);

        let spec = service.compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path,
            work_dir,
            start_position_ms: 0,
            source_video: Some(source_video),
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
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: None,
            selected_subtitle_track: None,
            transcode_execution_path: None,
        })?;
        let args = args_as_strings(&spec);
        let noautorotate_index = args
            .iter()
            .position(|arg| arg == "-noautorotate")
            .expect("rotated transcodes should disable implicit autorotate");
        let input_index = args
            .iter()
            .position(|arg| arg == "-i")
            .expect("input arg should be present");

        assert!(noautorotate_index < input_index);
        assert!(
            args.windows(2)
                .any(|pair| pair == ["-vf", "transpose=clock"])
        );
        assert!(
            args.windows(2)
                .any(|pair| pair == ["-metadata:s:v:0", "rotate=0"])
        );
        Ok(())
    }

    #[test]
    fn compile_hls_worker_should_build_vaapi_transcode_args() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let ffmpeg_path = temp.path().join("ffmpeg");
        std::fs::write(&ffmpeg_path, [])?;
        let vaapi_device = temp.path().join("renderD128");
        let service = test_service_with_config(ffmpeg_path, |config| {
            config.media_hardware_acceleration = MediaHardwareAcceleration::Vaapi;
            config.media_vaapi_device = vaapi_device.clone();
        });
        let source_path = temp.path().join("movie.mkv");
        let work_dir = temp.path().join("work");
        std::fs::create_dir_all(&work_dir)?;

        let spec = service.compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path,
            work_dir,
            start_position_ms: 0,
            source_video: None,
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
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: None,
            selected_subtitle_track: None,
            transcode_execution_path: None,
        })?;
        let args = args_as_strings(&spec);

        assert!(args.windows(2).any(|pair| pair == ["-c:v", "h264_vaapi"]));
        assert!(
            args.windows(2)
                .any(|pair| pair == ["-vf", "format=nv12,hwupload"])
        );
        assert!(args.windows(2).any(|pair| pair == ["-qp", "23"]));
        assert!(args.windows(2).any(|pair| pair[0] == "-init_hw_device"
            && pair[1] == format!("vaapi=va:{}", vaapi_device.display())));
        assert!(!args.windows(2).any(|pair| pair == ["-c:v", "libx264"]));
        Ok(())
    }

    #[test]
    fn compile_hls_worker_should_build_qsv_transcode_args() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let ffmpeg_path = temp.path().join("ffmpeg");
        std::fs::write(&ffmpeg_path, [])?;
        let qsv_device = temp.path().join("renderD129");
        let service = test_service_with_config(ffmpeg_path, |config| {
            config.media_hardware_acceleration = MediaHardwareAcceleration::Qsv;
            config.media_qsv_device = Some(qsv_device.display().to_string());
        });
        let source_path = temp.path().join("movie.mkv");
        let work_dir = temp.path().join("work");
        std::fs::create_dir_all(&work_dir)?;

        let spec = service.compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path,
            work_dir,
            start_position_ms: 0,
            source_video: None,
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
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: None,
            selected_subtitle_track: None,
            transcode_execution_path: None,
        })?;
        let args = args_as_strings(&spec);

        assert!(args.windows(2).any(|pair| pair == ["-c:v", "h264_qsv"]));
        assert!(
            args.windows(2)
                .any(|pair| pair == ["-filter_hw_device", "qsv"])
        );
        assert!(
            args.windows(2)
                .any(|pair| pair == ["-vf", "format=nv12,hwupload=extra_hw_frames=64,format=qsv"])
        );
        assert!(args.windows(2).any(|pair| pair == ["-preset", "veryfast"]));
        assert!(
            args.windows(2)
                .any(|pair| pair == ["-global_quality", "23"])
        );
        if cfg!(target_os = "windows") {
            let qsv_device_arg = format!("qsv=qsv:{}", qsv_device.display());
            assert!(
                args.windows(2)
                    .any(|pair| pair[0] == "-init_hw_device" && pair[1] == qsv_device_arg)
            );
        } else {
            let vaapi_device_arg = format!("vaapi=va:{},driver=iHD", qsv_device.display());
            assert!(
                args.windows(2)
                    .any(|pair| pair[0] == "-init_hw_device" && pair[1] == vaapi_device_arg)
            );
            assert!(
                args.windows(2)
                    .any(|pair| pair == ["-init_hw_device", "qsv=qsv@va"])
            );
        }
        assert!(!args.windows(2).any(|pair| pair == ["-c:v", "libx264"]));
        Ok(())
    }

    #[test]
    fn compile_hls_worker_should_add_source_aware_hardware_decode_args() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let ffmpeg_path = temp.path().join("ffmpeg");
        std::fs::write(&ffmpeg_path, [])?;
        let service = test_service_with_config(ffmpeg_path.clone(), |config| {
            config.media_hardware_acceleration = MediaHardwareAcceleration::Vaapi;
        });
        let source_path = temp.path().join("movie.mkv");
        let work_dir = temp.path().join("work");
        std::fs::create_dir_all(&work_dir)?;

        let spec = service.compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path: source_path.clone(),
            work_dir: work_dir.clone(),
            start_position_ms: 0,
            source_video: source_video("avc", 8),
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
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: None,
            selected_subtitle_track: None,
            transcode_execution_path: None,
        })?;
        let args = args_as_strings(&spec);
        let hwaccel_index = args
            .iter()
            .position(|arg| arg == "-hwaccel")
            .expect("hardware decode arg should be present");
        let input_index = args
            .iter()
            .position(|arg| arg == "-i")
            .expect("input arg should be present");

        assert!(hwaccel_index < input_index);
        assert!(args.windows(2).any(|pair| pair == ["-hwaccel", "vaapi"]));
        assert!(
            args.windows(2)
                .any(|pair| pair == ["-hwaccel_output_format", "vaapi"])
        );
        assert!(args.iter().any(|arg| arg == "-noautorotate"));
        let output_format_index = args
            .iter()
            .position(|arg| arg == "-hwaccel_output_format")
            .expect("hardware surface output format should be present");
        assert!(output_format_index < input_index);

        let software_encode_service = test_service_with_config(ffmpeg_path, |config| {
            config.media_hardware_acceleration = MediaHardwareAcceleration::Vaapi;
            config.media_hardware_encoding_enabled = false;
        });
        let software_encode_spec = software_encode_service.compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path,
            work_dir,
            start_position_ms: 0,
            source_video: source_video("avc", 8),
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
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: None,
            selected_subtitle_track: None,
            transcode_execution_path: None,
        })?;
        let software_encode_args = args_as_strings(&software_encode_spec);
        assert!(
            software_encode_args
                .windows(2)
                .any(|pair| pair == ["-hwaccel", "vaapi"])
        );
        assert!(
            software_encode_args
                .windows(2)
                .any(|pair| pair == ["-c:v", "libx264"])
        );
        assert!(
            !software_encode_args
                .windows(2)
                .any(|pair| pair[0] == "-hwaccel_output_format")
        );
        Ok(())
    }

    #[test]
    fn compile_hls_worker_should_build_hevc_transcode_args() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let ffmpeg_path = temp.path().join("ffmpeg");
        std::fs::write(&ffmpeg_path, [])?;
        let service = test_service(ffmpeg_path);
        let source_path = temp.path().join("movie.mkv");
        let work_dir = temp.path().join("work");
        std::fs::create_dir_all(&work_dir)?;

        let spec = service.compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path,
            work_dir,
            start_position_ms: 0,
            source_video: None,
            output_video_codec: HlsOutputVideoCodec::Hevc,
            target_video_ref_frames: None,
            target_video_level: None,
            target_video_width: None,
            target_video_height: None,
            target_video_bitrate_bps: None,
            output_audio_mode: HlsOutputAudioMode::Aac,
            target_audio_bitrate_bps: None,
            target_audio_sample_rate_hz: None,
            target_audio_channels: None,
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: None,
            selected_subtitle_track: None,
            transcode_execution_path: None,
        })?;
        let args = args_as_strings(&spec);

        assert!(args.windows(2).any(|pair| pair == ["-c:v", "libx265"]));
        assert!(args.windows(2).any(|pair| pair == ["-tag:v", "hvc1"]));
        assert!(args.windows(2).any(|pair| pair == ["-preset", "veryfast"]));
        assert!(args.windows(2).any(|pair| pair == ["-pix_fmt", "yuv420p"]));
        Ok(())
    }

    #[test]
    fn compile_hls_worker_should_build_av1_transcode_args() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let ffmpeg_path = temp.path().join("ffmpeg");
        std::fs::write(&ffmpeg_path, [])?;
        let service = test_service(ffmpeg_path);
        let source_path = temp.path().join("movie.mkv");
        let work_dir = temp.path().join("work");
        std::fs::create_dir_all(&work_dir)?;

        let spec = service.compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path,
            work_dir,
            start_position_ms: 0,
            source_video: None,
            output_video_codec: HlsOutputVideoCodec::Av1,
            target_video_ref_frames: None,
            target_video_level: None,
            target_video_width: None,
            target_video_height: None,
            target_video_bitrate_bps: None,
            output_audio_mode: HlsOutputAudioMode::Aac,
            target_audio_bitrate_bps: None,
            target_audio_sample_rate_hz: None,
            target_audio_channels: None,
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: None,
            selected_subtitle_track: None,
            transcode_execution_path: None,
        })?;
        let args = args_as_strings(&spec);

        assert!(args.windows(2).any(|pair| pair == ["-c:v", "libsvtav1"]));
        assert!(args.windows(2).any(|pair| pair == ["-preset", "8"]));
        assert!(args.windows(2).any(|pair| pair == ["-pix_fmt", "yuv420p"]));
        assert!(!args.windows(2).any(|pair| pair == ["-tag:v", "hvc1"]));
        Ok(())
    }

    #[test]
    fn compile_hls_worker_should_build_hardware_hevc_transcode_args() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let ffmpeg_path = temp.path().join("ffmpeg");
        std::fs::write(&ffmpeg_path, [])?;
        let qsv_device = temp.path().join("renderD129");
        let service = test_service_with_config(ffmpeg_path, |config| {
            config.media_hardware_acceleration = MediaHardwareAcceleration::Qsv;
            config.media_qsv_device = Some(qsv_device.display().to_string());
        });
        let source_path = temp.path().join("movie.mkv");
        let work_dir = temp.path().join("work");
        std::fs::create_dir_all(&work_dir)?;

        let spec = service.compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path,
            work_dir,
            start_position_ms: 0,
            source_video: None,
            output_video_codec: HlsOutputVideoCodec::Hevc,
            target_video_ref_frames: None,
            target_video_level: None,
            target_video_width: None,
            target_video_height: None,
            target_video_bitrate_bps: None,
            output_audio_mode: HlsOutputAudioMode::Aac,
            target_audio_bitrate_bps: None,
            target_audio_sample_rate_hz: None,
            target_audio_channels: None,
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: None,
            selected_subtitle_track: None,
            transcode_execution_path: None,
        })?;
        let args = args_as_strings(&spec);

        assert!(args.windows(2).any(|pair| pair == ["-c:v", "hevc_qsv"]));
        assert!(args.windows(2).any(|pair| pair == ["-tag:v", "hvc1"]));
        assert!(
            args.windows(2)
                .any(|pair| pair == ["-filter_hw_device", "qsv"])
        );
        Ok(())
    }

    #[test]
    fn compile_hls_worker_should_skip_hardware_decode_when_not_allowed() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let ffmpeg_path = temp.path().join("ffmpeg");
        std::fs::write(&ffmpeg_path, [])?;
        let source_path = temp.path().join("movie.mkv");
        let work_dir = temp.path().join("work");
        std::fs::create_dir_all(&work_dir)?;

        let compile_args = |source_video: Option<HlsSourceVideo>,
                            configure: fn(&mut AppConfig)|
         -> Result<Vec<String>> {
            let service = test_service_with_config(ffmpeg_path.clone(), configure);
            let spec = service.compile_hls_worker(&HlsWorkerPlan {
                method: PlaybackMethod::HlsTranscode,
                source_path: source_path.clone(),
                work_dir: work_dir.clone(),
                start_position_ms: 0,
                source_video,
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
                tone_map_hdr_to_sdr: false,
                selected_audio_track_index: None,
                selected_subtitle_track: None,
                transcode_execution_path: None,
            })?;
            Ok(args_as_strings(&spec))
        };

        let disabled_args = compile_args(source_video("h264", 8), |config| {
            config.media_hardware_acceleration = MediaHardwareAcceleration::Vaapi;
            config.media_hardware_decoding_enabled = false;
        })?;
        assert!(!disabled_args.iter().any(|arg| arg == "-hwaccel"));

        let not_allowlisted_args = compile_args(source_video("hevc", 8), |config| {
            config.media_hardware_acceleration = MediaHardwareAcceleration::Vaapi;
        })?;
        assert!(!not_allowlisted_args.iter().any(|arg| arg == "-hwaccel"));

        let unsupported_depth_args = compile_args(source_video("h264", 10), |config| {
            config.media_hardware_acceleration = MediaHardwareAcceleration::Vaapi;
        })?;
        assert!(!unsupported_depth_args.iter().any(|arg| arg == "-hwaccel"));

        let remux_args = {
            let service = test_service_with_config(ffmpeg_path.clone(), |config| {
                config.media_hardware_acceleration = MediaHardwareAcceleration::Vaapi;
            });
            let spec = service.compile_hls_worker(&HlsWorkerPlan {
                method: PlaybackMethod::HlsRemux,
                source_path: source_path.clone(),
                work_dir: work_dir.clone(),
                start_position_ms: 0,
                source_video: source_video("h264", 8),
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
                tone_map_hdr_to_sdr: false,
                selected_audio_track_index: None,
                selected_subtitle_track: None,
                transcode_execution_path: None,
            })?;
            args_as_strings(&spec)
        };
        assert!(!remux_args.iter().any(|arg| arg == "-hwaccel"));

        Ok(())
    }

    #[test]
    fn compile_hls_worker_should_map_jellyfin_hardware_encoder_families() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let ffmpeg_path = temp.path().join("ffmpeg");
        std::fs::write(&ffmpeg_path, [])?;
        let source_path = temp.path().join("movie.mkv");
        let work_dir = temp.path().join("work");
        std::fs::create_dir_all(&work_dir)?;

        for (acceleration, encoder) in [
            (MediaHardwareAcceleration::Amf, "h264_amf"),
            (MediaHardwareAcceleration::Qsv, "h264_qsv"),
            (MediaHardwareAcceleration::Nvenc, "h264_nvenc"),
            (MediaHardwareAcceleration::V4l2m2m, "h264_v4l2m2m"),
            (MediaHardwareAcceleration::Vaapi, "h264_vaapi"),
            (MediaHardwareAcceleration::VideoToolbox, "h264_videotoolbox"),
            (MediaHardwareAcceleration::Rkmpp, "h264_rkmpp"),
        ] {
            let service = test_service_with_config(ffmpeg_path.clone(), |config| {
                config.media_hardware_acceleration = acceleration;
            });
            let spec = service.compile_hls_worker(&HlsWorkerPlan {
                method: PlaybackMethod::HlsTranscode,
                source_path: source_path.clone(),
                work_dir: work_dir.clone(),
                start_position_ms: 0,
                source_video: source_video("h264", 8),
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
                tone_map_hdr_to_sdr: false,
                selected_audio_track_index: None,
                selected_subtitle_track: None,
                transcode_execution_path: None,
            })?;
            let args = args_as_strings(&spec);

            assert!(args.windows(2).any(|pair| pair == ["-c:v", encoder]));
            assert!(!args.windows(2).any(|pair| pair == ["-c:v", "libx264"]));
        }
        Ok(())
    }

    #[test]
    fn compile_hls_worker_should_use_software_when_hardware_encoding_is_disabled() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let ffmpeg_path = temp.path().join("ffmpeg");
        std::fs::write(&ffmpeg_path, [])?;
        let service = test_service_with_config(ffmpeg_path, |config| {
            config.media_hardware_acceleration = MediaHardwareAcceleration::Nvenc;
            config.media_hardware_encoding_enabled = false;
        });
        let source_path = temp.path().join("movie.mkv");
        let work_dir = temp.path().join("work");
        std::fs::create_dir_all(&work_dir)?;

        let spec = service.compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path,
            work_dir,
            start_position_ms: 0,
            source_video: None,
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
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: None,
            selected_subtitle_track: None,
            transcode_execution_path: None,
        })?;
        let args = args_as_strings(&spec);

        assert!(args.windows(2).any(|pair| pair == ["-c:v", "libx264"]));
        assert!(!args.windows(2).any(|pair| pair == ["-c:v", "h264_nvenc"]));
        Ok(())
    }

    #[test]
    fn compile_hls_worker_should_burn_in_embedded_image_subtitles_for_transcode() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let ffmpeg_path = temp.path().join("ffmpeg");
        std::fs::write(&ffmpeg_path, [])?;
        let service = test_service(ffmpeg_path);
        let source_path = temp.path().join("movie.mkv");
        let work_dir = temp.path().join("work");
        std::fs::create_dir_all(&work_dir)?;

        let spec = service.compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path,
            work_dir,
            start_position_ms: 0,
            source_video: None,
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
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: Some(1),
            selected_subtitle_track: Some(HlsSubtitleTrack {
                option: PlaybackSubtitleTrackOption {
                    stream_index: 3,
                    codec: Some("hdmv_pgs_subtitle".to_string()),
                    language: Some("eng".to_string()),
                    is_default: false,
                    is_forced: false,
                    is_sdh: false,
                    title: Some("English".to_string()),
                    delivery_kind: SubtitleDeliveryKind::EmbeddedImage,
                    status: volt_model::playback::model::PlaybackSubtitleTrackStatus::Ready,
                    requires_transcode: true,
                    render_mode: PlaybackSubtitleRenderMode::BurnIn,
                    switch_policy: PlaybackTrackSwitchPolicy::RestartPlayback,
                    delivery_url: None,
                },
                source_path: None,
                artifact_path: None,
                fonts_dir: None,
            }),
            transcode_execution_path: None,
        })?;
        let args = args_as_strings(&spec);

        assert!(args.windows(2).any(|pair| pair
            == [
                "-filter_complex",
                "[0:v:0][0:3]overlay=eof_action=pass:repeatlast=0[vout]"
            ]));
        assert!(args.windows(2).any(|pair| pair == ["-map", "[vout]"]));
        Ok(())
    }

    #[test]
    fn compile_hls_worker_should_burn_in_external_image_subtitles_for_transcode() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let ffmpeg_path = temp.path().join("ffmpeg");
        std::fs::write(&ffmpeg_path, [])?;
        let service = test_service(ffmpeg_path);
        let source_path = temp.path().join("movie.mkv");
        let subtitle_path = temp.path().join("movie.sup");
        let work_dir = temp.path().join("work");
        std::fs::create_dir_all(&work_dir)?;

        let spec = service.compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path,
            work_dir,
            start_position_ms: 0,
            source_video: None,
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
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: Some(1),
            selected_subtitle_track: Some(HlsSubtitleTrack {
                option: PlaybackSubtitleTrackOption {
                    stream_index: 3,
                    codec: Some("hdmv_pgs_subtitle".to_string()),
                    language: Some("eng".to_string()),
                    is_default: false,
                    is_forced: false,
                    is_sdh: false,
                    title: Some("English".to_string()),
                    delivery_kind: SubtitleDeliveryKind::ExternalImage,
                    status: volt_model::playback::model::PlaybackSubtitleTrackStatus::Ready,
                    requires_transcode: true,
                    render_mode: PlaybackSubtitleRenderMode::BurnIn,
                    switch_policy: PlaybackTrackSwitchPolicy::RestartPlayback,
                    delivery_url: None,
                },
                source_path: Some(subtitle_path.clone()),
                artifact_path: None,
                fonts_dir: None,
            }),
            transcode_execution_path: None,
        })?;
        let args = args_as_strings(&spec);
        let subtitle_path = subtitle_path.display().to_string();

        assert!(args.windows(2).any(|pair| pair == ["-i", &subtitle_path]));
        assert!(args.windows(2).any(|pair| pair
            == [
                "-filter_complex",
                "[0:v:0][1:0]overlay=eof_action=pass:repeatlast=0[vout]"
            ]));
        assert!(args.windows(2).any(|pair| pair == ["-map", "[vout]"]));
        Ok(())
    }

    #[test]
    fn compile_hls_worker_should_burn_in_embedded_text_subtitles_for_transcode() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let ffmpeg_path = temp.path().join("ffmpeg");
        std::fs::write(&ffmpeg_path, [])?;
        let service = test_service(ffmpeg_path);
        let source_path = temp.path().join("movie.mkv");
        let subtitle_artifact_path = temp.path().join("subtitles").join("movie.vtt");
        let fonts_dir = temp.path().join("subtitles").join("fonts");
        let work_dir = temp.path().join("work");
        std::fs::create_dir_all(&work_dir)?;

        let spec = service.compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path,
            work_dir,
            start_position_ms: 0,
            source_video: None,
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
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: Some(1),
            selected_subtitle_track: Some(HlsSubtitleTrack {
                option: PlaybackSubtitleTrackOption {
                    stream_index: 3,
                    codec: Some("subrip".to_string()),
                    language: Some("eng".to_string()),
                    is_default: false,
                    is_forced: false,
                    is_sdh: false,
                    title: Some("English".to_string()),
                    delivery_kind: SubtitleDeliveryKind::EmbeddedText,
                    status: volt_model::playback::model::PlaybackSubtitleTrackStatus::Ready,
                    requires_transcode: true,
                    render_mode: PlaybackSubtitleRenderMode::BurnIn,
                    switch_policy: PlaybackTrackSwitchPolicy::RestartPlayback,
                    delivery_url: None,
                },
                source_path: None,
                artifact_path: Some(subtitle_artifact_path.clone()),
                fonts_dir: Some(fonts_dir.clone()),
            }),
            transcode_execution_path: None,
        })?;
        let args = args_as_strings(&spec);
        let subtitle_artifact_path = subtitle_artifact_path
            .display()
            .to_string()
            .replace('\\', "\\\\")
            .replace(':', "\\:");
        let fonts_dir = fonts_dir
            .display()
            .to_string()
            .replace('\\', "\\\\")
            .replace(':', "\\:");

        assert!(args.windows(2).any(|pair| pair
            == [
                "-filter_complex",
                &format!(
                    "[0:v:0]subtitles=f='{subtitle_artifact_path}':fontsdir='{fonts_dir}'[vout]"
                )
            ]));
        assert!(args.windows(2).any(|pair| pair == ["-map", "[vout]"]));
        Ok(())
    }

    #[test]
    fn compile_hls_worker_should_burn_in_external_text_subtitles_for_transcode() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let ffmpeg_path = temp.path().join("ffmpeg");
        std::fs::write(&ffmpeg_path, [])?;
        let service = test_service(ffmpeg_path);
        let source_path = temp.path().join("movie.mkv");
        let subtitle_path = temp.path().join("movie.srt");
        let work_dir = temp.path().join("work");
        std::fs::create_dir_all(&work_dir)?;

        let spec = service.compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path,
            work_dir,
            start_position_ms: 0,
            source_video: None,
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
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: Some(1),
            selected_subtitle_track: Some(HlsSubtitleTrack {
                option: PlaybackSubtitleTrackOption {
                    stream_index: 3,
                    codec: Some("subrip".to_string()),
                    language: Some("eng".to_string()),
                    is_default: false,
                    is_forced: false,
                    is_sdh: false,
                    title: Some("English".to_string()),
                    delivery_kind: SubtitleDeliveryKind::ExternalText,
                    status: volt_model::playback::model::PlaybackSubtitleTrackStatus::Ready,
                    requires_transcode: true,
                    render_mode: PlaybackSubtitleRenderMode::BurnIn,
                    switch_policy: PlaybackTrackSwitchPolicy::RestartPlayback,
                    delivery_url: None,
                },
                source_path: Some(subtitle_path.clone()),
                artifact_path: None,
                fonts_dir: None,
            }),
            transcode_execution_path: None,
        })?;
        let args = args_as_strings(&spec);
        let subtitle_path = subtitle_path.display().to_string();

        assert!(!args.windows(2).any(|pair| pair == ["-i", &subtitle_path]));
        let subtitle_path = subtitle_path.replace('\\', "\\\\").replace(':', "\\:");
        assert!(args.windows(2).any(|pair| pair
            == [
                "-filter_complex",
                &format!("[0:v:0]subtitles=f='{subtitle_path}'[vout]")
            ]));
        assert!(args.windows(2).any(|pair| pair == ["-map", "[vout]"]));
        Ok(())
    }

    #[test]
    fn compile_hls_worker_for_nvenc_full_hardware_includes_cuda_args() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let ffmpeg_path = temp.path().join("ffmpeg");
        std::fs::write(&ffmpeg_path, [])?;
        let service = test_service(ffmpeg_path);
        let source_path = temp.path().join("movie.mkv");
        let work_dir = temp.path().join("work");
        std::fs::create_dir_all(&work_dir)?;

        let spec = service.compile_hls_worker_for_path(
            &HlsWorkerPlan {
                method: PlaybackMethod::HlsTranscode,
                source_path,
                work_dir,
                start_position_ms: 0,
                source_video: source_video("h264", 8),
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
                tone_map_hdr_to_sdr: false,
                selected_audio_track_index: None,
                selected_subtitle_track: None,
                transcode_execution_path: None,
            },
            TranscodeExecutionPath {
                mode: HardwareAccelerationExecutionMode::FullHardware,
                stack_kind: Some(HardwareAccelerationStackKind::Nvenc),
                device_name: Some("nvenc".to_string()),
                device_path: None,
            },
        )?;
        let args = args_as_strings(&spec);

        assert!(args.windows(2).any(|pair| pair == ["-hwaccel", "cuda"]));
        assert!(args.windows(2).any(|pair| pair == ["-c:v", "h264_nvenc"]));
        Ok(())
    }

    #[test]
    fn compile_hls_worker_for_vaapi_encode_only_uses_hwupload() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let ffmpeg_path = temp.path().join("ffmpeg");
        std::fs::write(&ffmpeg_path, [])?;
        let service = test_service(ffmpeg_path);
        let source_path = temp.path().join("movie.mkv");
        let work_dir = temp.path().join("work");
        std::fs::create_dir_all(&work_dir)?;

        let spec = service.compile_hls_worker_for_path(
            &HlsWorkerPlan {
                method: PlaybackMethod::HlsTranscode,
                source_path,
                work_dir,
                start_position_ms: 0,
                source_video: None,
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
                tone_map_hdr_to_sdr: false,
                selected_audio_track_index: None,
                selected_subtitle_track: None,
                transcode_execution_path: None,
            },
            TranscodeExecutionPath {
                mode: HardwareAccelerationExecutionMode::EncodeOnlyHybrid,
                stack_kind: Some(HardwareAccelerationStackKind::Vaapi),
                device_name: Some("vaapi".to_string()),
                device_path: Some("/dev/dri/renderD128".to_string()),
            },
        )?;
        let args = args_as_strings(&spec);

        assert!(
            args.windows(2)
                .any(|pair| pair == ["-init_hw_device", "vaapi=va:/dev/dri/renderD128"])
        );
        assert!(
            args.windows(2)
                .any(|pair| pair == ["-filter_hw_device", "va"])
        );
        assert!(
            args.windows(2)
                .any(|pair| pair == ["-vf", "format=nv12,hwupload"])
        );
        assert!(args.windows(2).any(|pair| pair == ["-c:v", "h264_vaapi"]));
        Ok(())
    }

    #[test]
    fn compile_hls_worker_for_v4l2m2m_encode_only_uses_v4l2m2m_encoder() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let ffmpeg_path = temp.path().join("ffmpeg");
        std::fs::write(&ffmpeg_path, [])?;
        let service = test_service(ffmpeg_path);
        let source_path = temp.path().join("movie.mkv");
        let work_dir = temp.path().join("work");
        std::fs::create_dir_all(&work_dir)?;

        let spec = service.compile_hls_worker_for_path(
            &HlsWorkerPlan {
                method: PlaybackMethod::HlsTranscode,
                source_path,
                work_dir,
                start_position_ms: 0,
                source_video: None,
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
                tone_map_hdr_to_sdr: false,
                selected_audio_track_index: None,
                selected_subtitle_track: None,
                transcode_execution_path: None,
            },
            TranscodeExecutionPath {
                mode: HardwareAccelerationExecutionMode::EncodeOnlyHybrid,
                stack_kind: Some(HardwareAccelerationStackKind::V4l2m2m),
                device_name: Some("v4l2m2m".to_string()),
                device_path: None,
            },
        )?;
        let args = args_as_strings(&spec);

        assert!(args.windows(2).any(|pair| pair == ["-c:v", "h264_v4l2m2m"]));
        Ok(())
    }

    #[test]
    fn compile_hls_worker_for_videotoolbox_full_hardware_includes_hwaccel_args() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let ffmpeg_path = temp.path().join("ffmpeg");
        std::fs::write(&ffmpeg_path, [])?;
        let service = test_service(ffmpeg_path);
        let source_path = temp.path().join("movie.mkv");
        let work_dir = temp.path().join("work");
        std::fs::create_dir_all(&work_dir)?;

        let spec = service.compile_hls_worker_for_path(
            &HlsWorkerPlan {
                method: PlaybackMethod::HlsTranscode,
                source_path,
                work_dir,
                start_position_ms: 0,
                source_video: source_video("h264", 8),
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
                tone_map_hdr_to_sdr: false,
                selected_audio_track_index: None,
                selected_subtitle_track: None,
                transcode_execution_path: None,
            },
            TranscodeExecutionPath {
                mode: HardwareAccelerationExecutionMode::FullHardware,
                stack_kind: Some(HardwareAccelerationStackKind::Videotoolbox),
                device_name: Some("videotoolbox".to_string()),
                device_path: None,
            },
        )?;
        let args = args_as_strings(&spec);

        assert!(
            args.windows(2)
                .any(|pair| pair == ["-hwaccel", "videotoolbox"])
        );
        assert!(
            args.windows(2)
                .any(|pair| pair == ["-c:v", "h264_videotoolbox"])
        );
        Ok(())
    }
}
