use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use serde::Deserialize;
use tracing::warn;
use volt_model::common::time::TimestampMs;
use volt_model::library::SubtitleDeliveryKind;
use volt_model::media_runtime::{
    HardwareAccelerationExecutionMode, HardwareAccelerationStackKind, MediaBackendCapabilities,
    MediaBackendKind, MediaBackendStatus, MediaHardwareAcceleration, MediaRuntimeState,
    TranscodeExecutionPath,
};
use volt_model::playback::model::PlaybackMethod;

use crate::config::{
    AppConfig, MediaProbeBackendConfig, MediaStreamBackendConfig, MediaSubtitleBackendConfig,
    MediaTrickplayBackendConfig,
};
use crate::library::probe::ffprobe::FfprobeMediaSourceProber;
use crate::library::probe::port::MediaSourceProber;
use crate::media_runtime::ffmpeg_args::{
    audio_encoder_args, h264_hardware_encoder, hardware_decode_args_for_acceleration,
    hardware_decode_supports_codec, hardware_decoder_for_acceleration,
    hardware_tone_map_filter_available, hardware_video_encoder, hls_video_keyframe_args,
    normalize_video_codec, output_video_codec_container_args, software_tonemap_available,
    software_video_encoder, supported_hardware_decoders, supported_hardware_filters,
    supported_hardware_h264_accelerations, supported_hls_transcode_video_codecs,
    supported_software_filters, video_encoder_args, video_encoder_supports_level_cap,
    video_encoder_supports_ref_frame_cap,
};
use crate::media_runtime::probe::MediaProbeBackend;
use crate::media_runtime::seek::{SeekArtifactBackend, SeekArtifactOutput, SeekArtifactRequest};
use crate::media_runtime::stream::{
    HlsOutputAudioMode, HlsOutputVideoCodec, HlsSourceVideo, HlsSubtitleTrack, HlsWorkerPlan,
    OfflineFilePlan, StreamWorkerBackend, StreamWorkerCompilation,
};
use crate::media_runtime::subtitle::{
    SubtitleArtifactBackend, SubtitleExtractionRequest, SubtitleFontAttachmentExtractionRequest,
};
use crate::media_runtime::trickplay::{
    TrickplayArtifactBackend, TrickplayArtifactOutput, TrickplayArtifactRequest,
};
use crate::media_runtime::video_filter::{
    HlsVideoFilterContext, hls_source_video_is_hdr, hls_source_video_requires_noautorotate,
    hls_video_filter_chain,
};
use crate::runtime::process::ManagedProcessSpec;

pub(crate) const DEFAULT_COMMAND_TIMEOUT: Duration = Duration::from_secs(10);
const COMMAND_POLL_INTERVAL: Duration = Duration::from_millis(100);
const SEEK_ARTIFACT_ANALYZE_DURATION_US: &str = "30000000";
const SEEK_ARTIFACT_PROBE_SIZE_BYTES: &str = "67108864";

#[derive(Debug, Clone)]
pub(crate) struct ResolvedMediaTool {
    pub(crate) path: Option<PathBuf>,
    pub(crate) resolution_error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct FfprobeProcessProbeBackend {
    resolved: ResolvedMediaTool,
    timeout: Duration,
    prober: FfprobeMediaSourceProber,
    status: MediaBackendStatus,
}

impl FfprobeProcessProbeBackend {
    pub fn new(config: &AppConfig) -> Self {
        let resolved = resolve_tool_path(config, "ffprobe", config.media_ffprobe_path.as_deref());
        let timeout = Duration::from_secs(config.media_ffprobe_timeout_secs);
        let prober = FfprobeMediaSourceProber::with_timeout(resolved.path.clone(), timeout);
        let status = validate_ffprobe_status(&resolved, timeout);
        Self {
            resolved,
            timeout,
            prober,
            status,
        }
    }
}

impl MediaProbeBackend for FfprobeProcessProbeBackend {
    fn status(&self) -> MediaBackendStatus {
        self.status.clone()
    }

    fn validate_status(&self) -> MediaBackendStatus {
        validate_ffprobe_status(&self.resolved, self.timeout)
    }

    fn probe(&self, path: &str) -> Result<volt_model::library::MediaSourceTechnicalDetails> {
        self.prober.probe(path)
    }
}

#[derive(Debug, Clone)]
pub struct FfprobeSeekArtifactBackend {
    resolved: ResolvedMediaTool,
    timeout: Duration,
    status: MediaBackendStatus,
}

impl FfprobeSeekArtifactBackend {
    pub fn new(config: &AppConfig) -> Self {
        let resolved = resolve_tool_path(config, "ffprobe", config.media_ffprobe_path.as_deref());
        let timeout = Duration::from_secs(config.media_ffprobe_timeout_secs);
        let status = validate_ffprobe_status(&resolved, timeout);
        Self {
            resolved,
            timeout,
            status,
        }
    }
}

impl SeekArtifactBackend for FfprobeSeekArtifactBackend {
    fn status(&self) -> MediaBackendStatus {
        self.status.clone()
    }

    fn validate_status(&self) -> MediaBackendStatus {
        validate_ffprobe_status(&self.resolved, self.timeout)
    }

    fn derive_seek_artifact(&self, request: &SeekArtifactRequest) -> Result<SeekArtifactOutput> {
        let binary = self
            .resolved
            .path
            .as_ref()
            .ok_or_else(|| anyhow!("ffprobe is not available for seek artifact derivation"))?;
        derive_seek_artifact_with_ffprobe(binary, request, self.timeout)
    }
}

#[derive(Debug, Clone)]
pub struct FfmpegSubtitleArtifactBackend {
    ffmpeg: ResolvedMediaTool,
    timeout: Duration,
    status: MediaBackendStatus,
}

impl FfmpegSubtitleArtifactBackend {
    pub fn new(config: &AppConfig) -> Self {
        let ffmpeg = resolve_tool_path(config, "ffmpeg", config.media_ffmpeg_path.as_deref());
        let status = validate_ffmpeg_status(
            &ffmpeg,
            DEFAULT_COMMAND_TIMEOUT,
            false,
            MediaHardwareAcceleration::None,
            false,
            false,
        );
        Self {
            ffmpeg,
            timeout: DEFAULT_COMMAND_TIMEOUT,
            status,
        }
    }
}

impl SubtitleArtifactBackend for FfmpegSubtitleArtifactBackend {
    fn status(&self) -> MediaBackendStatus {
        self.status.clone()
    }

    fn validate_status(&self) -> MediaBackendStatus {
        validate_ffmpeg_status(
            &self.ffmpeg,
            self.timeout,
            false,
            MediaHardwareAcceleration::None,
            false,
            false,
        )
    }

    fn extract_embedded_text_to_webvtt(&self, request: &SubtitleExtractionRequest) -> Result<()> {
        let binary = self
            .ffmpeg
            .path
            .as_ref()
            .ok_or_else(|| anyhow!("ffmpeg is not available for subtitle extraction"))?;
        run_ffmpeg_extract(binary, request, self.timeout)
    }

    fn extract_embedded_font_attachments(
        &self,
        request: &SubtitleFontAttachmentExtractionRequest,
    ) -> Result<()> {
        let binary = self
            .ffmpeg
            .path
            .as_ref()
            .ok_or_else(|| anyhow!("ffmpeg is not available for subtitle font extraction"))?;
        run_ffmpeg_extract_font_attachments(binary, request, self.timeout)
    }
}

#[derive(Debug, Clone)]
pub struct FfmpegTrickplayArtifactBackend {
    ffmpeg: ResolvedMediaTool,
    timeout: Duration,
    status: MediaBackendStatus,
    hardware_acceleration: MediaHardwareAcceleration,
    hardware_decoding_enabled: bool,
    hardware_decoding_codecs: Vec<String>,
}

impl FfmpegTrickplayArtifactBackend {
    pub fn new(config: &AppConfig) -> Self {
        let ffmpeg = resolve_tool_path(config, "ffmpeg", config.media_ffmpeg_path.as_deref());
        let status = validate_ffmpeg_status(
            &ffmpeg,
            DEFAULT_COMMAND_TIMEOUT,
            false,
            config.media_hardware_acceleration,
            false,
            false,
        );
        Self {
            ffmpeg,
            timeout: DEFAULT_COMMAND_TIMEOUT,
            status,
            hardware_acceleration: config.media_hardware_acceleration,
            hardware_decoding_enabled: config.media_hardware_decoding_enabled,
            hardware_decoding_codecs: config.media_hardware_decoding_codecs.clone(),
        }
    }

    fn hardware_decode_args(&self, request: &TrickplayArtifactRequest) -> Vec<OsString> {
        if !self.hardware_decoding_enabled {
            return Vec::new();
        }
        let Some(codec) = request
            .source_video_codec
            .as_deref()
            .map(normalize_video_codec)
            .filter(|codec| !codec.is_empty())
        else {
            return Vec::new();
        };
        if !self
            .hardware_decoding_codecs
            .iter()
            .any(|enabled| normalize_video_codec(enabled) == codec)
            || !hardware_decode_supports_codec(
                self.hardware_acceleration,
                &codec,
                request.source_video_bit_depth,
            )
        {
            return Vec::new();
        }

        let mut args =
            hardware_decode_args_for_acceleration(self.hardware_acceleration, false, false);
        if let Some(decoder) = hardware_decoder_for_acceleration(
            self.hardware_acceleration,
            &codec,
            &self.status.capabilities.supported_hardware_decoders,
        ) {
            args.extend([OsString::from("-c:v"), OsString::from(decoder)]);
        }
        args
    }
}

impl TrickplayArtifactBackend for FfmpegTrickplayArtifactBackend {
    fn status(&self) -> MediaBackendStatus {
        self.status.clone()
    }

    fn validate_status(&self) -> MediaBackendStatus {
        validate_ffmpeg_status(
            &self.ffmpeg,
            self.timeout,
            false,
            self.hardware_acceleration,
            false,
            false,
        )
    }

    fn derive_trickplay_artifact(
        &self,
        request: &TrickplayArtifactRequest,
    ) -> Result<TrickplayArtifactOutput> {
        let binary = self
            .ffmpeg
            .path
            .as_ref()
            .ok_or_else(|| anyhow!("ffmpeg is not available for trickplay generation"))?;
        run_ffmpeg_generate_trickplay(
            binary,
            request,
            self.timeout,
            &self.hardware_decode_args(request),
        )
    }
}

#[derive(Debug, Clone)]
pub struct FfmpegStreamWorkerBackend {
    ffmpeg: ResolvedMediaTool,
    status: MediaBackendStatus,
    hardware_acceleration: MediaHardwareAcceleration,
    hardware_encoding_enabled: bool,
    hardware_tonemapping_enabled: bool,
    hardware_decoding_enabled: bool,
    hardware_decoding_codecs: Vec<String>,
    vaapi_device: PathBuf,
    qsv_device: Option<String>,
    cuda_device_index: u32,
    d3d11va_device_index: u32,
}

impl FfmpegStreamWorkerBackend {
    pub fn new(config: &AppConfig) -> Self {
        let ffmpeg = resolve_tool_path(config, "ffmpeg", config.media_ffmpeg_path.as_deref());
        let status = validate_ffmpeg_status(
            &ffmpeg,
            DEFAULT_COMMAND_TIMEOUT,
            true,
            config.media_hardware_acceleration,
            config.media_hardware_encoding_enabled,
            config.media_hardware_tonemapping_enabled,
        );
        Self {
            ffmpeg,
            status,
            hardware_acceleration: config.media_hardware_acceleration,
            hardware_encoding_enabled: config.media_hardware_encoding_enabled,
            hardware_tonemapping_enabled: config.media_hardware_tonemapping_enabled,
            hardware_decoding_enabled: config.media_hardware_decoding_enabled,
            hardware_decoding_codecs: config.media_hardware_decoding_codecs.clone(),
            vaapi_device: config.media_vaapi_device.clone(),
            qsv_device: config.media_qsv_device.clone(),
            cuda_device_index: config.media_cuda_device_index,
            d3d11va_device_index: config.media_d3d11va_device_index,
        }
    }
}

impl StreamWorkerBackend for FfmpegStreamWorkerBackend {
    fn status(&self) -> MediaBackendStatus {
        self.status.clone()
    }

    fn validate_status(&self) -> MediaBackendStatus {
        validate_ffmpeg_status(
            &self.ffmpeg,
            DEFAULT_COMMAND_TIMEOUT,
            true,
            self.hardware_acceleration,
            self.hardware_encoding_enabled,
            self.hardware_tonemapping_enabled,
        )
    }

    fn compile_hls_worker(&self, plan: &HlsWorkerPlan) -> Result<StreamWorkerCompilation> {
        self.compile_hls_worker_with_profile(
            plan,
            volt_model::media_runtime::EncodingProfile::Normal,
        )
    }

    fn compile_hls_worker_with_profile(
        &self,
        plan: &HlsWorkerPlan,
        profile: volt_model::media_runtime::EncodingProfile,
    ) -> Result<StreamWorkerCompilation> {
        let program = self
            .ffmpeg
            .path
            .clone()
            .ok_or_else(|| anyhow!("ffmpeg is not configured"))?;
        if !matches!(
            plan.method,
            PlaybackMethod::HlsRemux | PlaybackMethod::HlsTranscode
        ) {
            bail!("HLS worker compilation only supports hls_remux and hls_transcode");
        }

        let segment_duration_secs: u64 = if plan.method == PlaybackMethod::HlsTranscode {
            // A player can start as soon as the first encoded segment is published.
            2
        } else {
            4
        };
        // The worker already runs in the lease directory.
        let segment_pattern = PathBuf::from("segment_%05d.m4s");
        let variant_manifest = PathBuf::from("variant.m3u8");
        let mut args = vec![
            OsString::from("-nostdin"),
            OsString::from("-hide_banner"),
            OsString::from("-loglevel"),
            OsString::from("error"),
            OsString::from("-y"),
        ];
        if plan.method == PlaybackMethod::HlsTranscode {
            args.extend(self.hardware_device_args(plan));
        }

        if plan.start_position_ms > 0 {
            args.push(OsString::from("-ss"));
            args.push(OsString::from(format_seconds(plan.start_position_ms)));
            if plan.method == PlaybackMethod::HlsRemux
                && plan.output_audio_mode == HlsOutputAudioMode::Aac
            {
                // The copied picture starts at the keyframe before this point.
                // Start the converted sound there too, not at the exact time.
                args.push(OsString::from("-noaccurate_seek"));
            }
        }

        if plan.method == PlaybackMethod::HlsTranscode {
            args.extend(self.hardware_decode_args(plan));
            if hls_source_video_requires_noautorotate(plan.source_video.as_ref())
                && !args.iter().any(|arg| arg == "-noautorotate")
            {
                args.push(OsString::from("-noautorotate"));
            }
        }

        args.extend([
            OsString::from("-i"),
            plan.source_path.as_os_str().to_os_string(),
        ]);
        if let Some(subtitle_input_path) =
            external_subtitle_input_path(plan.selected_subtitle_track.as_ref())?
        {
            if plan.start_position_ms > 0 {
                args.push(OsString::from("-ss"));
                args.push(OsString::from(format_seconds(plan.start_position_ms)));
            }
            args.extend([
                OsString::from("-i"),
                subtitle_input_path.as_os_str().to_os_string(),
            ]);
        }

        let video_filter_chain = if plan.method == PlaybackMethod::HlsTranscode {
            self.video_filter_chain(plan)
        } else {
            Vec::new()
        };
        if should_burn_in_subtitle(plan.selected_subtitle_track.as_ref()) {
            let subtitle_track = plan
                .selected_subtitle_track
                .as_ref()
                .ok_or_else(|| anyhow!("subtitle burn-in requires a selected subtitle track"))?;
            args.extend([
                OsString::from("-filter_complex"),
                OsString::from(subtitle_burn_in_filter(
                    subtitle_track,
                    &video_filter_chain,
                )?),
                OsString::from("-map"),
                OsString::from("[vout]"),
            ]);
        } else {
            args.extend([OsString::from("-map"), OsString::from("0:v:0")]);
            if !video_filter_chain.is_empty() {
                args.extend([
                    OsString::from("-vf"),
                    OsString::from(video_filter_chain.join(",")),
                ]);
            }
        }

        if let Some(audio_index) = plan.selected_audio_track_index {
            args.push(OsString::from("-map"));
            args.push(OsString::from(format!("0:{audio_index}")));
        } else {
            args.push(OsString::from("-map"));
            args.push(OsString::from("0:a:0?"));
        }

        args.extend([
            OsString::from("-sn"),
            OsString::from("-dn"),
            OsString::from("-map_metadata"),
            OsString::from("-1"),
            OsString::from("-map_chapters"),
            OsString::from("-1"),
            OsString::from("-threads"),
            OsString::from("0"),
            OsString::from("-copyts"),
            // Encoder priming (AAC's 1024 samples) makes the first fragment's decode
            // time negative at position 0. ExoPlayer rejects a negative tfdt, so shift
            // the whole output only in that case; later starts are already positive.
            OsString::from("-avoid_negative_ts"),
            OsString::from("make_non_negative"),
            OsString::from("-max_muxing_queue_size"),
            OsString::from("128"),
            OsString::from("-f"),
            OsString::from("hls"),
            OsString::from("-max_delay"),
            OsString::from("5000000"),
            OsString::from("-hls_time"),
            OsString::from(segment_duration_secs.to_string()),
            OsString::from("-hls_playlist_type"),
            OsString::from("event"),
            OsString::from("-hls_list_size"),
            OsString::from("0"),
            OsString::from("-hls_flags"),
            OsString::from("independent_segments+temp_file"),
            OsString::from("-hls_segment_type"),
            OsString::from("fmp4"),
            OsString::from("-hls_segment_options"),
            OsString::from(
                if plan.method == PlaybackMethod::HlsRemux
                    && plan
                        .source_video
                        .as_ref()
                        .is_some_and(|source| source.dovi_profile.is_some())
                {
                    // FFmpeg's MOV muxer otherwise drops the DOVI configuration
                    // even during stream copy. Scope this to copied Dolby video.
                    "movflags=+frag_discont:strict=unofficial"
                } else {
                    "movflags=+frag_discont"
                },
            ),
            OsString::from("-hls_fmp4_init_filename"),
            OsString::from("init.mp4"),
            OsString::from("-hls_segment_filename"),
            segment_pattern.clone().into_os_string(),
            OsString::from("-start_number"),
            OsString::from(
                hls_start_number(plan.start_position_ms, segment_duration_secs).to_string(),
            ),
        ]);

        match plan.method {
            PlaybackMethod::HlsRemux => {
                args.extend([
                    OsString::from("-c:v"),
                    OsString::from("copy"),
                ]);
                args.extend(output_audio_args(plan));
                if let Some(source) = &plan.source_video
                    && source.codec.as_deref().is_some_and(|codec| {
                        matches!(codec.to_ascii_lowercase().as_str(), "hevc" | "h265")
                    })
                {
                    args.extend([
                        OsString::from("-tag:v"),
                        OsString::from(if source.dovi_profile == Some(5) {
                            "dvh1"
                        } else {
                            "hvc1"
                        }),
                    ]);
                }
            }
            PlaybackMethod::HlsTranscode => {
                let video_encoder = self.video_encoder(
                    plan,
                    plan.output_video_codec,
                    plan.target_video_ref_frames,
                    plan.target_video_level.as_deref(),
                );
                args.extend([OsString::from("-c:v"), OsString::from(video_encoder)]);
                let mut encoder_options = video_encoder_args(
                    video_encoder,
                    plan.target_video_ref_frames,
                    plan.target_video_level.as_deref(),
                    plan.target_video_bitrate_bps,
                );
                super::encoding_profile::apply_profile(
                    &mut encoder_options,
                    video_encoder,
                    profile,
                );
                args.extend(encoder_options);
                args.extend(hls_video_keyframe_args(
                    video_encoder,
                    segment_duration_secs,
                    plan.source_video
                        .as_ref()
                        .and_then(|source_video| source_video.frame_rate_millihz),
                ));
                args.extend(output_video_codec_container_args(plan.output_video_codec));
                if hls_source_video_requires_noautorotate(plan.source_video.as_ref()) {
                    args.extend([
                        OsString::from("-metadata:s:v:0"),
                        OsString::from("rotate=0"),
                    ]);
                }
                args.extend(output_audio_args(plan));
            }
            PlaybackMethod::DirectFile | PlaybackMethod::Unsupported => {
                bail!(
                    "stream worker compilation only supports HLS methods; got {}",
                    plan.method.as_str()
                );
            }
        }

        args.push(variant_manifest.into_os_string());

        Ok(StreamWorkerCompilation {
            process: ManagedProcessSpec {
                label: format!("ffmpeg-{}", plan.method.as_str()),
                program,
                args: args.clone(),
                env: Vec::new(),
                current_dir: Some(plan.work_dir.clone()),
            },
            debug_label: format!("ffmpeg-{}", plan.method.as_str()),
            debug_args: args,
        })
    }

    fn compile_offline_file(
        &self,
        plan: &OfflineFilePlan,
        profile: volt_model::media_runtime::EncodingProfile,
    ) -> Result<StreamWorkerCompilation> {
        self.offline_file(plan, profile)
    }
}

fn output_audio_args(plan: &HlsWorkerPlan) -> Vec<OsString> {
    match plan.output_audio_mode {
        HlsOutputAudioMode::Copy => vec![OsString::from("-c:a"), OsString::from("copy")],
        HlsOutputAudioMode::Aac => {
            let mut args = vec![OsString::from("-c:a"), OsString::from("aac")];
            args.extend(audio_encoder_args(
                plan.target_audio_bitrate_bps,
                plan.target_audio_sample_rate_hz,
                plan.target_audio_channels,
            ));
            args
        }
    }
}

impl FfmpegStreamWorkerBackend {
    fn video_encoder(
        &self,
        plan: &HlsWorkerPlan,
        codec: HlsOutputVideoCodec,
        target_ref_frames: Option<u32>,
        target_video_level: Option<&str>,
    ) -> &'static str {
        self.selected_video_hardware_acceleration(
            plan,
            codec,
            target_ref_frames,
            target_video_level,
        )
        .and_then(|acceleration| hardware_video_encoder(codec, acceleration))
        .unwrap_or_else(|| software_video_encoder(codec))
    }

    fn selected_video_hardware_acceleration(
        &self,
        plan: &HlsWorkerPlan,
        codec: HlsOutputVideoCodec,
        target_ref_frames: Option<u32>,
        target_video_level: Option<&str>,
    ) -> Option<MediaHardwareAcceleration> {
        if let Some(acceleration) = plan
            .transcode_execution_path
            .as_ref()
            .and_then(transcode_path_hardware_acceleration)
        {
            return hardware_video_encoder(codec, acceleration)
                .filter(|encoder| {
                    (target_ref_frames.is_none() || video_encoder_supports_ref_frame_cap(encoder))
                        && (target_video_level.is_none()
                            || video_encoder_supports_level_cap(encoder))
                })
                .map(|_| acceleration);
        }
        self.active_video_hardware_acceleration(codec, target_ref_frames, target_video_level)
    }

    fn active_video_hardware_acceleration(
        &self,
        codec: HlsOutputVideoCodec,
        target_ref_frames: Option<u32>,
        target_video_level: Option<&str>,
    ) -> Option<MediaHardwareAcceleration> {
        if self.hardware_encoding_enabled
            && let Some(encoder) = hardware_video_encoder(codec, self.hardware_acceleration)
            && (target_ref_frames.is_none() || video_encoder_supports_ref_frame_cap(encoder))
            && (target_video_level.is_none() || video_encoder_supports_level_cap(encoder))
        {
            Some(self.hardware_acceleration)
        } else {
            None
        }
    }

    fn hardware_device_args(&self, plan: &HlsWorkerPlan) -> Vec<OsString> {
        match self.selected_video_hardware_acceleration(
            plan,
            plan.output_video_codec,
            plan.target_video_ref_frames,
            plan.target_video_level.as_deref(),
        ) {
            Some(MediaHardwareAcceleration::Vaapi) => {
                self.vaapi_device_args(plan.transcode_execution_path.as_ref())
            }
            Some(MediaHardwareAcceleration::Qsv) => {
                self.qsv_device_args(plan.transcode_execution_path.as_ref())
            }
            Some(MediaHardwareAcceleration::Nvenc) if self.uses_libplacebo_tone_map(plan) => {
                self.libplacebo_device_args()
            }
            Some(MediaHardwareAcceleration::Nvenc) => self.cuda_device_args(),
            Some(MediaHardwareAcceleration::Amf) => self.d3d11va_device_args(),
            Some(MediaHardwareAcceleration::VideoToolbox) => self.videotoolbox_device_args(),
            Some(MediaHardwareAcceleration::Rkmpp) => self.rkmpp_device_args(),
            _ => Vec::new(),
        }
    }

    fn vaapi_device_args(&self, execution_path: Option<&TranscodeExecutionPath>) -> Vec<OsString> {
        let device = execution_path
            .and_then(|path| path.device_path.as_deref())
            .filter(|value| !value.trim().is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| self.vaapi_device.display().to_string());
        vec![
            OsString::from("-init_hw_device"),
            OsString::from(format!("vaapi=va:{device}")),
            OsString::from("-filter_hw_device"),
            OsString::from("va"),
        ]
    }

    fn qsv_device_args(&self, execution_path: Option<&TranscodeExecutionPath>) -> Vec<OsString> {
        if cfg!(target_os = "windows") {
            let device = self.qsv_device.as_deref().unwrap_or("0");
            return vec![
                OsString::from("-init_hw_device"),
                OsString::from(format!("qsv=qsv:{device}")),
                OsString::from("-filter_hw_device"),
                OsString::from("qsv"),
            ];
        }

        let render_node = self
            .qsv_device
            .as_deref()
            .or_else(|| execution_path.and_then(|path| path.device_path.as_deref()))
            .filter(|value| !value.trim().is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| self.vaapi_device.display().to_string());
        vec![
            OsString::from("-init_hw_device"),
            OsString::from(format!("vaapi=va:{render_node},driver=iHD")),
            OsString::from("-init_hw_device"),
            OsString::from("qsv=qsv@va"),
            OsString::from("-filter_hw_device"),
            OsString::from("qsv"),
        ]
    }

    fn cuda_device_args(&self) -> Vec<OsString> {
        vec![
            OsString::from("-init_hw_device"),
            OsString::from(format!("cuda=cuda:{}", self.cuda_device_index)),
            OsString::from("-filter_hw_device"),
            OsString::from("cuda"),
        ]
    }

    fn libplacebo_device_args(&self) -> Vec<OsString> {
        vec![
            OsString::from("-init_hw_device"),
            OsString::from(format!("cuda=cuda:{}", self.cuda_device_index)),
            // Deriving it from the CUDA device keeps both on the same card.
            OsString::from("-init_hw_device"),
            OsString::from("vulkan=vulkan@cuda"),
            OsString::from("-filter_hw_device"),
            OsString::from("vulkan"),
        ]
    }

    /// HDR on an NVIDIA card when FFmpeg has no `tonemap_cuda`. The stack is only selected
    /// for HDR after validation has run this same conversion on this computer.
    fn uses_libplacebo_tone_map(&self, plan: &HlsWorkerPlan) -> bool {
        let filters = &self.status.capabilities.supported_hardware_filters;
        let has_filter = |name: &str| filters.iter().any(|filter| filter == name);
        plan.tone_map_hdr_to_sdr
            && plan.source_video.as_ref().is_some_and(hls_source_video_is_hdr)
            && plan
                .transcode_execution_path
                .as_ref()
                .and_then(transcode_path_hardware_acceleration)
                == Some(MediaHardwareAcceleration::Nvenc)
            && has_filter("libplacebo")
            && !(has_filter("tonemap_cuda") && has_filter("hwupload_cuda"))
    }

    fn d3d11va_device_args(&self) -> Vec<OsString> {
        let device_index = self.d3d11va_device_index;
        vec![
            OsString::from("-init_hw_device"),
            OsString::from(format!("d3d11va=d3d11va:{device_index},vendor=0x1002")),
        ]
    }

    fn videotoolbox_device_args(&self) -> Vec<OsString> {
        vec![
            OsString::from("-init_hw_device"),
            OsString::from("videotoolbox=videotoolbox"),
        ]
    }

    fn rkmpp_device_args(&self) -> Vec<OsString> {
        vec![
            OsString::from("-init_hw_device"),
            OsString::from("rkmpp=rkmpp"),
        ]
    }

    fn video_filter_chain(&self, plan: &HlsWorkerPlan) -> Vec<String> {
        hls_video_filter_chain(&HlsVideoFilterContext {
            source_video: plan.source_video.as_ref(),
            output_video_codec: plan.output_video_codec,
            tone_map_hdr_to_sdr: plan.tone_map_hdr_to_sdr,
            can_tonemap_hdr_to_sdr: self.status.capabilities.can_tonemap_hdr_to_sdr,
            can_hardware_tonemap_hdr_to_sdr: self.hardware_tonemapping_enabled
                && self.status.capabilities.can_tonemap_hdr_to_sdr,
            can_software_tonemap_hdr_to_sdr: self
                .status
                .capabilities
                .can_software_tonemap_hdr_to_sdr,
            libplacebo_tone_map: self.uses_libplacebo_tone_map(plan),
            target_width: plan.target_video_width,
            target_height: plan.target_video_height,
            active_hardware_acceleration: self.selected_video_hardware_acceleration(
                plan,
                plan.output_video_codec,
                plan.target_video_ref_frames,
                plan.target_video_level.as_deref(),
            ),
            hardware_decode_acceleration: self.hardware_decode_acceleration(plan),
            supported_hardware_filters: &self.status.capabilities.supported_hardware_filters,
            supported_software_filters: &self.status.capabilities.supported_software_filters,
        })
    }

    fn hardware_decode_acceleration(
        &self,
        plan: &HlsWorkerPlan,
    ) -> Option<MediaHardwareAcceleration> {
        if let Some(execution_path) = plan.transcode_execution_path.as_ref() {
            if execution_path.mode != HardwareAccelerationExecutionMode::FullHardware {
                return None;
            }
            let acceleration = transcode_path_hardware_acceleration(execution_path)?;
            if self.uses_libplacebo_tone_map(plan) {
                // The decode policy was already applied when this path was selected.
                let source_video = plan.source_video.as_ref()?;
                let codec = normalize_video_codec(source_video.codec.as_deref()?);
                return hardware_decode_supports_codec(acceleration, &codec, source_video.bit_depth)
                    .then_some(acceleration);
            }
            return self
                .hardware_decode_acceleration_for_source(plan.source_video.as_ref(), acceleration);
        }
        if !self.hardware_decoding_enabled {
            return None;
        }
        self.hardware_decode_acceleration_for_source(
            plan.source_video.as_ref(),
            self.hardware_acceleration,
        )
    }

    fn hardware_decode_acceleration_for_source(
        &self,
        source_video: Option<&HlsSourceVideo>,
        acceleration: MediaHardwareAcceleration,
    ) -> Option<MediaHardwareAcceleration> {
        let source_video = source_video?;
        let codec = source_video
            .codec
            .as_deref()
            .map(normalize_video_codec)
            .filter(|codec| !codec.is_empty())?;
        if !self.hardware_decoding_codec_enabled(&codec)
            || !hardware_decode_supports_codec(acceleration, &codec, source_video.bit_depth)
        {
            return None;
        }
        Some(acceleration)
    }

    fn hardware_decode_args(&self, plan: &HlsWorkerPlan) -> Vec<OsString> {
        let Some(acceleration) = self.hardware_decode_acceleration(plan) else {
            return Vec::new();
        };
        let output_hardware_surface = self
            .selected_video_hardware_acceleration(
                plan,
                plan.output_video_codec,
                plan.target_video_ref_frames,
                plan.target_video_level.as_deref(),
            )
            .is_some_and(|active_acceleration| active_acceleration == acceleration);
        if self.uses_libplacebo_tone_map(plan) {
            // FFmpeg's own decoder keeps the Dolby Vision metadata that `hevc_cuvid` drops.
            return ["-hwaccel", "cuda", "-hwaccel_output_format", "cuda", "-noautorotate"]
                .map(OsString::from)
                .to_vec();
        }
        let mut args = hardware_decode_args_for_acceleration(
            acceleration,
            output_hardware_surface,
            self.hardware_decode_allows_profile_mismatch(plan.source_video.as_ref(), acceleration),
        );
        args.extend(self.hardware_decoder_args(plan.source_video.as_ref(), acceleration));
        args
    }

    fn hardware_decoder_args(
        &self,
        source_video: Option<&HlsSourceVideo>,
        acceleration: MediaHardwareAcceleration,
    ) -> Vec<OsString> {
        let Some(codec) = source_video
            .and_then(|source_video| source_video.codec.as_deref())
            .map(normalize_video_codec)
            .filter(|codec| !codec.is_empty())
        else {
            return Vec::new();
        };
        let Some(decoder) = hardware_decoder_for_acceleration(
            acceleration,
            &codec,
            &self.status.capabilities.supported_hardware_decoders,
        ) else {
            return Vec::new();
        };
        vec![OsString::from("-c:v"), OsString::from(decoder)]
    }

    fn hardware_decoding_codec_enabled(&self, codec: &str) -> bool {
        self.hardware_decoding_codecs
            .iter()
            .map(|value| normalize_video_codec(value))
            .any(|value| value == codec)
    }

    fn hardware_decode_allows_profile_mismatch(
        &self,
        source_video: Option<&HlsSourceVideo>,
        acceleration: MediaHardwareAcceleration,
    ) -> bool {
        if !matches!(
            acceleration,
            MediaHardwareAcceleration::Amf | MediaHardwareAcceleration::Vaapi
        ) {
            return false;
        }
        let Some(source_video) = source_video else {
            return false;
        };
        source_video
            .codec
            .as_deref()
            .map(normalize_video_codec)
            .is_some_and(|codec| codec == "h264")
            && source_video
                .profile
                .as_deref()
                .is_some_and(|profile| profile.eq_ignore_ascii_case("baseline"))
    }
}

#[path = "offline_file.rs"]
pub(crate) mod offline_file;

#[cfg(test)]
#[path = "process_tests.rs"]
mod tests;

#[derive(Debug, Clone)]
pub struct UnavailableProbeBackend {
    status: MediaBackendStatus,
}

impl UnavailableProbeBackend {
    pub fn new(kind: MediaBackendKind, message: impl Into<String>) -> Self {
        Self {
            status: unavailable_status(kind, message.into()),
        }
    }
}

impl MediaProbeBackend for UnavailableProbeBackend {
    fn status(&self) -> MediaBackendStatus {
        self.status.clone()
    }

    fn probe(&self, _path: &str) -> Result<volt_model::library::MediaSourceTechnicalDetails> {
        Err(anyhow!(
            "{}",
            self.status
                .last_error_summary
                .clone()
                .unwrap_or_else(|| "media probe backend is unavailable".to_string())
        ))
    }
}

#[derive(Debug, Clone)]
pub struct UnavailableSubtitleArtifactBackend {
    status: MediaBackendStatus,
}

impl UnavailableSubtitleArtifactBackend {
    pub fn new(kind: MediaBackendKind, message: impl Into<String>) -> Self {
        Self {
            status: unavailable_status(kind, message.into()),
        }
    }
}

impl SubtitleArtifactBackend for UnavailableSubtitleArtifactBackend {
    fn status(&self) -> MediaBackendStatus {
        self.status.clone()
    }

    fn extract_embedded_text_to_webvtt(&self, _request: &SubtitleExtractionRequest) -> Result<()> {
        Err(anyhow!(
            "{}",
            self.status
                .last_error_summary
                .clone()
                .unwrap_or_else(|| "subtitle artifact backend is unavailable".to_string())
        ))
    }

    fn extract_embedded_font_attachments(
        &self,
        _request: &SubtitleFontAttachmentExtractionRequest,
    ) -> Result<()> {
        Err(anyhow!(
            "{}",
            self.status
                .last_error_summary
                .clone()
                .unwrap_or_else(|| "subtitle artifact backend is unavailable".to_string())
        ))
    }
}

#[derive(Debug, Clone)]
pub struct UnavailableSeekArtifactBackend {
    status: MediaBackendStatus,
}

impl UnavailableSeekArtifactBackend {
    pub fn new(kind: MediaBackendKind, message: impl Into<String>) -> Self {
        Self {
            status: unavailable_status(kind, message.into()),
        }
    }
}

impl SeekArtifactBackend for UnavailableSeekArtifactBackend {
    fn status(&self) -> MediaBackendStatus {
        self.status.clone()
    }

    fn derive_seek_artifact(&self, _request: &SeekArtifactRequest) -> Result<SeekArtifactOutput> {
        Err(anyhow!(
            "{}",
            self.status
                .last_error_summary
                .clone()
                .unwrap_or_else(|| "seek artifact backend is unavailable".to_string())
        ))
    }
}

#[derive(Debug, Clone)]
pub struct UnavailableTrickplayArtifactBackend {
    status: MediaBackendStatus,
}

impl UnavailableTrickplayArtifactBackend {
    pub fn new(kind: MediaBackendKind, message: impl Into<String>) -> Self {
        Self {
            status: unavailable_status(kind, message.into()),
        }
    }
}

impl TrickplayArtifactBackend for UnavailableTrickplayArtifactBackend {
    fn status(&self) -> MediaBackendStatus {
        self.status.clone()
    }

    fn derive_trickplay_artifact(
        &self,
        _request: &TrickplayArtifactRequest,
    ) -> Result<TrickplayArtifactOutput> {
        Err(anyhow!(
            "{}",
            self.status
                .last_error_summary
                .clone()
                .unwrap_or_else(|| "trickplay artifact backend is unavailable".to_string())
        ))
    }
}

#[derive(Debug, Clone)]
pub struct UnavailableStreamWorkerBackend {
    status: MediaBackendStatus,
}

impl UnavailableStreamWorkerBackend {
    pub fn new(kind: MediaBackendKind, message: impl Into<String>) -> Self {
        Self {
            status: unavailable_status(kind, message.into()),
        }
    }
}

impl StreamWorkerBackend for UnavailableStreamWorkerBackend {
    fn status(&self) -> MediaBackendStatus {
        self.status.clone()
    }

    fn compile_hls_worker(&self, _plan: &HlsWorkerPlan) -> Result<StreamWorkerCompilation> {
        Err(anyhow!(
            "{}",
            self.status
                .last_error_summary
                .clone()
                .unwrap_or_else(|| "stream worker backend is unavailable".to_string())
        ))
    }
}

pub(crate) fn default_probe_backend(config: &AppConfig) -> std::sync::Arc<dyn MediaProbeBackend> {
    match config.media_probe_backend {
        MediaProbeBackendConfig::FfprobeProcess => {
            std::sync::Arc::new(FfprobeProcessProbeBackend::new(config))
        }
        MediaProbeBackendConfig::RustInProcess => {
            std::sync::Arc::new(UnavailableProbeBackend::new(
                MediaBackendKind::RustInProcess,
                "rust in-process probe backend was selected but no implementation was provided",
            ))
        }
    }
}

pub(crate) fn default_subtitle_backend(
    config: &AppConfig,
) -> std::sync::Arc<dyn SubtitleArtifactBackend> {
    match config.media_subtitle_backend {
        MediaSubtitleBackendConfig::FfmpegProcess => {
            std::sync::Arc::new(FfmpegSubtitleArtifactBackend::new(config))
        }
        MediaSubtitleBackendConfig::RustInProcess => {
            std::sync::Arc::new(UnavailableSubtitleArtifactBackend::new(
                MediaBackendKind::RustInProcess,
                "rust in-process subtitle backend was selected but no implementation was provided",
            ))
        }
    }
}

pub(crate) fn default_seek_backend(config: &AppConfig) -> std::sync::Arc<dyn SeekArtifactBackend> {
    match config.media_probe_backend {
        MediaProbeBackendConfig::FfprobeProcess => {
            std::sync::Arc::new(FfprobeSeekArtifactBackend::new(config))
        }
        MediaProbeBackendConfig::RustInProcess => {
            std::sync::Arc::new(UnavailableSeekArtifactBackend::new(
                MediaBackendKind::RustInProcess,
                "rust in-process seek artifact backend was selected but no implementation was provided",
            ))
        }
    }
}

pub(crate) fn default_trickplay_backend(
    config: &AppConfig,
) -> std::sync::Arc<dyn TrickplayArtifactBackend> {
    match config.media_trickplay_backend {
        MediaTrickplayBackendConfig::FfmpegProcess => {
            std::sync::Arc::new(FfmpegTrickplayArtifactBackend::new(config))
        }
        MediaTrickplayBackendConfig::RustInProcess => {
            std::sync::Arc::new(UnavailableTrickplayArtifactBackend::new(
                MediaBackendKind::RustInProcess,
                "rust in-process trickplay backend was selected but no implementation was provided",
            ))
        }
    }
}

pub(crate) fn default_stream_backend(
    config: &AppConfig,
) -> std::sync::Arc<dyn StreamWorkerBackend> {
    match config.media_stream_backend {
        MediaStreamBackendConfig::FfmpegProcess => {
            std::sync::Arc::new(FfmpegStreamWorkerBackend::new(config))
        }
        MediaStreamBackendConfig::RustInProcess => {
            std::sync::Arc::new(UnavailableStreamWorkerBackend::new(
                MediaBackendKind::RustInProcess,
                "rust in-process stream backend was selected but no implementation was provided",
            ))
        }
    }
}

pub(crate) fn resolve_tool_path(
    config: &AppConfig,
    binary_name: &str,
    explicit_path: Option<&Path>,
) -> ResolvedMediaTool {
    let explicit = explicit_path.map(Path::to_path_buf);
    if let Some(path) = explicit {
        if path.exists() {
            return ResolvedMediaTool {
                path: Some(path),
                resolution_error: None,
            };
        }
        warn!(
            binary_name,
            configured_path = %path.display(),
            "configured media tool path does not exist"
        );
        return ResolvedMediaTool {
            path: None,
            resolution_error: Some(format!(
                "configured {} binary path does not exist: {}",
                binary_name,
                path.display()
            )),
        };
    }

    let bundle_candidate = config
        .media_tools_bundle_dir
        .join(platform_binary_name(binary_name));
    if bundle_candidate.exists() {
        return ResolvedMediaTool {
            path: Some(bundle_candidate),
            resolution_error: None,
        };
    }

    let workspace_candidate =
        PathBuf::from("./tools/media/bin").join(platform_binary_name(binary_name));
    if workspace_candidate.exists() {
        return ResolvedMediaTool {
            path: Some(workspace_candidate),
            resolution_error: None,
        };
    }

    if config.media_tools_path_fallback_enabled {
        return ResolvedMediaTool {
            path: Some(PathBuf::from(binary_name)),
            resolution_error: None,
        };
    }

    ResolvedMediaTool {
        path: None,
        resolution_error: Some(format!(
            "{} was not found via explicit path, bundled tools, or workspace-local tools",
            binary_name
        )),
    }
}

fn platform_binary_name(binary_name: &str) -> String {
    if cfg!(windows) {
        format!("{binary_name}.exe")
    } else {
        binary_name.to_string()
    }
}

fn validate_ffprobe_status(resolved: &ResolvedMediaTool, timeout: Duration) -> MediaBackendStatus {
    let Some(path) = resolved.path.as_ref() else {
        return unavailable_status(
            MediaBackendKind::FfprobeProcess,
            resolved
                .resolution_error
                .clone()
                .unwrap_or_else(|| "ffprobe binary is unavailable".to_string()),
        );
    };

    match run_command_with_timeout(path.as_os_str(), &["-version"], timeout) {
        Ok(output) => MediaBackendStatus {
            state: MediaRuntimeState::Ready,
            backend_kind: MediaBackendKind::FfprobeProcess,
            binary_path: Some(path.display().to_string()),
            version: parse_version_line(&output),
            hardware_acceleration: MediaHardwareAcceleration::None,
            capabilities: MediaBackendCapabilities {
                can_probe_sources: true,
                ..MediaBackendCapabilities::default()
            },
            last_error_summary: None,
        },
        Err(error) => MediaBackendStatus {
            state: MediaRuntimeState::Degraded,
            backend_kind: MediaBackendKind::FfprobeProcess,
            binary_path: Some(path.display().to_string()),
            version: None,
            hardware_acceleration: MediaHardwareAcceleration::None,
            capabilities: MediaBackendCapabilities::default(),
            last_error_summary: Some(error.to_string()),
        },
    }
}

fn validate_ffmpeg_status(
    resolved: &ResolvedMediaTool,
    timeout: Duration,
    stream_backend: bool,
    hardware_acceleration: MediaHardwareAcceleration,
    hardware_encoding_enabled: bool,
    hardware_tonemapping_enabled: bool,
) -> MediaBackendStatus {
    let Some(path) = resolved.path.as_ref() else {
        return unavailable_status(
            MediaBackendKind::FfmpegProcess,
            resolved
                .resolution_error
                .clone()
                .unwrap_or_else(|| "ffmpeg binary is unavailable".to_string()),
        );
    };

    let version_output = match run_command_with_timeout(path.as_os_str(), &["-version"], timeout) {
        Ok(output) => output,
        Err(error) => {
            return MediaBackendStatus {
                state: MediaRuntimeState::Degraded,
                backend_kind: MediaBackendKind::FfmpegProcess,
                binary_path: Some(path.display().to_string()),
                version: None,
                hardware_acceleration,
                capabilities: MediaBackendCapabilities::default(),
                last_error_summary: Some(error.to_string()),
            };
        }
    };
    let encoders_output = run_command_with_timeout(path.as_os_str(), &["-encoders"], timeout).ok();
    let decoders_output = run_command_with_timeout(path.as_os_str(), &["-decoders"], timeout).ok();
    let filters_output = run_command_with_timeout(path.as_os_str(), &["-filters"], timeout).ok();
    let muxers_output = run_command_with_timeout(path.as_os_str(), &["-muxers"], timeout).ok();
    let hls_help_output =
        run_command_with_timeout(path.as_os_str(), &["-h", "muxer=hls"], timeout).ok();

    let encoders_text = encoders_output
        .as_ref()
        .map(command_text)
        .unwrap_or_default()
        .to_ascii_lowercase();
    let decoders_text = decoders_output
        .as_ref()
        .map(command_text)
        .unwrap_or_default()
        .to_ascii_lowercase();
    let filters_text = filters_output
        .as_ref()
        .map(command_text)
        .unwrap_or_default()
        .to_ascii_lowercase();
    let muxers_text = muxers_output
        .as_ref()
        .map(command_text)
        .unwrap_or_default()
        .to_ascii_lowercase();
    let hls_help_text = hls_help_output
        .as_ref()
        .map(command_text)
        .unwrap_or_default()
        .to_ascii_lowercase();

    let can_hls_remux = muxers_text.contains(" hls") && hls_help_text.contains("fmp4");
    let supported_hardware_accelerations = supported_hardware_h264_accelerations(&encoders_text);
    let hardware_h264_encoder = h264_hardware_encoder(hardware_acceleration);
    let configured_hardware_encoder_available =
        hardware_h264_encoder.is_some_and(|encoder| encoders_text.contains(encoder));
    let can_hardware_accelerate_hls_transcode = stream_backend
        && can_hls_remux
        && encoders_text.contains(" aac ")
        && hardware_encoding_enabled
        && configured_hardware_encoder_available;
    let required_h264_encoder_available =
        if hardware_encoding_enabled && hardware_h264_encoder.is_some() {
            configured_hardware_encoder_available
        } else {
            encoders_text.contains("libx264")
        };
    let supported_hls_transcode_video_codecs = supported_hls_transcode_video_codecs(
        &encoders_text,
        hardware_acceleration,
        hardware_encoding_enabled,
    );
    let can_hls_transcode =
        can_hls_remux && required_h264_encoder_available && encoders_text.contains(" aac ");
    let can_extract_embedded_text_subtitles = encoders_text.contains("webvtt");
    let supported_software_filters = supported_software_filters(&filters_text);
    let can_software_tonemap_hdr_to_sdr = software_tonemap_available(&supported_software_filters);
    let can_hardware_tonemap_hdr_to_sdr = hardware_tone_map_filter_available(
        &filters_text,
        hardware_acceleration,
        hardware_encoding_enabled,
        hardware_tonemapping_enabled,
    );
    let can_tonemap_hdr_to_sdr = can_software_tonemap_hdr_to_sdr || can_hardware_tonemap_hdr_to_sdr;

    let capabilities = MediaBackendCapabilities {
        can_probe_sources: false,
        can_extract_embedded_text_subtitles,
        can_hls_remux: stream_backend && can_hls_remux,
        can_hls_transcode: stream_backend && can_hls_transcode,
        can_hardware_accelerate_hls_transcode,
        can_tonemap_hdr_to_sdr: stream_backend && can_tonemap_hdr_to_sdr,
        can_software_tonemap_hdr_to_sdr: stream_backend && can_software_tonemap_hdr_to_sdr,
        supported_hardware_accelerations,
        supported_hardware_decoders: supported_hardware_decoders(&decoders_text),
        supported_hardware_filters: supported_hardware_filters(&filters_text),
        supported_software_filters,
        supported_hls_transcode_video_codecs,
    };

    let ready = if stream_backend {
        capabilities.can_hls_remux && capabilities.can_hls_transcode
    } else {
        capabilities.can_extract_embedded_text_subtitles
    };

    MediaBackendStatus {
        state: if ready {
            MediaRuntimeState::Ready
        } else {
            MediaRuntimeState::Degraded
        },
        backend_kind: MediaBackendKind::FfmpegProcess,
        binary_path: Some(path.display().to_string()),
        version: parse_version_line(&version_output),
        hardware_acceleration,
        capabilities,
        last_error_summary: if ready {
            None
        } else if stream_backend {
            Some("ffmpeg is missing one or more required HLS/transcode capabilities".to_string())
        } else {
            Some("ffmpeg is missing WebVTT subtitle extraction support".to_string())
        },
    }
}

fn unavailable_status(kind: MediaBackendKind, message: String) -> MediaBackendStatus {
    MediaBackendStatus {
        state: MediaRuntimeState::Unavailable,
        backend_kind: kind,
        binary_path: None,
        version: None,
        hardware_acceleration: MediaHardwareAcceleration::None,
        capabilities: MediaBackendCapabilities::default(),
        last_error_summary: Some(message),
    }
}

pub(crate) fn parse_version_line(output: &Output) -> Option<String> {
    command_text(output)
        .lines()
        .find(|line| !line.trim().is_empty())
        .map(str::trim)
        .map(ToOwned::to_owned)
}

pub(crate) fn command_text(output: &Output) -> String {
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !stdout.trim().is_empty() {
        return stdout.into_owned();
    }
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn run_ffmpeg_generate_trickplay(
    binary: &Path,
    request: &TrickplayArtifactRequest,
    timeout: Duration,
    hardware_decode_args: &[OsString],
) -> Result<TrickplayArtifactOutput> {
    std::fs::create_dir_all(request.output_dir())?;
    remove_existing_trickplay_tiles(request.output_dir())?;

    let fps_interval_secs = ffmpeg_seconds(request.interval_ms);
    let filter = format!(
        "fps=1/{fps_interval_secs},scale={}:{}:flags=lanczos,tile={}x{}",
        request.width, request.height, request.tile_width, request.tile_height
    );
    let qscale = request.qscale.to_string();
    let output_pattern = request.output_dir().join("%d.jpg");

    let mut command = Command::new(binary);
    command.args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y"]);
    command.args(hardware_decode_args);
    command.arg("-i").arg(request.source_path());
    command
        .args(["-vf", &filter, "-q:v", &qscale, "-start_number", "0"])
        .arg(output_pattern);
    let mut child = command
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let status = wait_for_child_status(&mut child, timeout, "ffmpeg trickplay generation")?;
    if !status.success() {
        let stderr = read_child_stderr(&mut child)?;
        remove_existing_trickplay_tiles(request.output_dir())?;
        bail!("ffmpeg trickplay generation failed: {}", stderr.trim());
    }

    let tile_count = count_trickplay_tiles(request.output_dir())?;
    if tile_count == 0 || tile_count < request.expected_tile_count {
        remove_existing_trickplay_tiles(request.output_dir())?;
        bail!(
            "ffmpeg trickplay generation produced {tile_count} tiles; expected at least {}",
            request.expected_tile_count
        );
    }
    Ok(TrickplayArtifactOutput { tile_count })
}

fn run_ffmpeg_extract(
    binary: &Path,
    request: &SubtitleExtractionRequest,
    timeout: Duration,
) -> Result<()> {
    let mut child = Command::new(binary)
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(request.source_path())
        .args(["-map", &format!("0:{}", request.stream_index)])
        .args(["-c:s", "webvtt"])
        .arg(request.output_path())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let status = wait_for_child_status(&mut child, timeout, "ffmpeg subtitle extraction")?;
    if status.success() {
        return Ok(());
    }
    let stderr = read_child_stderr(&mut child)?;
    bail!("ffmpeg subtitle extraction failed: {}", stderr.trim());
}

fn run_ffmpeg_extract_font_attachments(
    binary: &Path,
    request: &SubtitleFontAttachmentExtractionRequest,
    timeout: Duration,
) -> Result<()> {
    if request.attachments.is_empty() {
        return Ok(());
    }

    for attachment in &request.attachments {
        if let Some(parent) = attachment.output_path().parent() {
            std::fs::create_dir_all(parent)?;
        }
    }

    let mut command = Command::new(binary);
    command.args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y"]);
    for attachment in &request.attachments {
        command.arg(format!("-dump_attachment:{}", attachment.stream_index));
        command.arg(attachment.output_path());
    }
    command.args(["-i"]).arg(request.source_path());
    if request.has_video_or_audio_streams {
        command.args(["-t", "0", "-f", "null", "-"]);
    }
    let mut child = command
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let status = wait_for_child_status(
        &mut child,
        timeout,
        "ffmpeg subtitle font attachment extraction",
    )?;
    let attachment_only_side_effect =
        !request.has_video_or_audio_streams && status.code() == Some(1);
    if !status.success() && !attachment_only_side_effect {
        let stderr = read_child_stderr(&mut child)?;
        remove_extracted_font_attachments(request);
        bail!(
            "ffmpeg subtitle font attachment extraction failed: {}",
            stderr.trim()
        );
    }

    let missing = request
        .attachments
        .iter()
        .filter(|attachment| !attachment.output_path().is_file())
        .map(|attachment| attachment.output_path().display().to_string())
        .collect::<Vec<_>>();
    if !missing.is_empty() {
        remove_extracted_font_attachments(request);
        bail!(
            "ffmpeg subtitle font attachment extraction did not produce expected files: {}",
            missing.join(", ")
        );
    }
    Ok(())
}

fn remove_extracted_font_attachments(request: &SubtitleFontAttachmentExtractionRequest) {
    for attachment in &request.attachments {
        let _ = std::fs::remove_file(attachment.output_path());
    }
}

fn remove_existing_trickplay_tiles(output_dir: &Path) -> Result<()> {
    if !output_dir.exists() {
        return Ok(());
    }
    for entry in std::fs::read_dir(output_dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|value| value.to_str()) == Some("jpg") {
            std::fs::remove_file(path)?;
        }
    }
    Ok(())
}

fn count_trickplay_tiles(output_dir: &Path) -> Result<u32> {
    if !output_dir.exists() {
        return Ok(0);
    }
    let mut count = 0_u32;
    for entry in std::fs::read_dir(output_dir)? {
        let entry = entry?;
        if entry.path().extension().and_then(|value| value.to_str()) == Some("jpg") {
            count = count.saturating_add(1);
        }
    }
    Ok(count)
}

fn ffmpeg_seconds(value_ms: u64) -> String {
    if value_ms.is_multiple_of(1000) {
        return (value_ms / 1000).to_string();
    }
    let seconds = value_ms as f64 / 1000.0;
    format!("{seconds:.3}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string()
}

fn wait_for_child_status(
    child: &mut std::process::Child,
    timeout: Duration,
    operation: &str,
) -> Result<std::process::ExitStatus> {
    let started_at = Instant::now();

    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }

        if started_at.elapsed() >= timeout {
            match child.kill() {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::InvalidInput => {}
                Err(error) => return Err(error.into()),
            }
            let shutdown_deadline = Instant::now() + Duration::from_secs(2);
            loop {
                match child.try_wait()? {
                    Some(_) => break,
                    None if Instant::now() >= shutdown_deadline => {
                        bail!("{operation} did not exit within {} seconds after kill", 2);
                    }
                    None => thread::sleep(COMMAND_POLL_INTERVAL),
                }
            }
            bail!(
                "{operation} timed out after {} seconds",
                timeout.as_secs_f64()
            );
        }

        thread::sleep(COMMAND_POLL_INTERVAL);
    }
}

fn read_child_stderr(child: &mut std::process::Child) -> Result<String> {
    let mut stderr = Vec::new();
    if let Some(mut pipe) = child.stderr.take() {
        use std::io::Read as _;
        pipe.read_to_end(&mut stderr)?;
    }
    Ok(String::from_utf8_lossy(&stderr).into_owned())
}

pub(crate) fn run_command_with_timeout(
    program: &OsStr,
    args: &[&str],
    timeout: Duration,
) -> Result<Output> {
    let mut child = Command::new(program)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let started_at = Instant::now();

    loop {
        if let Some(status) = child.try_wait()? {
            let mut stdout = Vec::new();
            let mut stderr = Vec::new();
            if let Some(mut pipe) = child.stdout.take() {
                use std::io::Read as _;
                pipe.read_to_end(&mut stdout)?;
            }
            if let Some(mut pipe) = child.stderr.take() {
                use std::io::Read as _;
                pipe.read_to_end(&mut stderr)?;
            }
            return Ok(Output {
                status,
                stdout,
                stderr,
            });
        }

        if started_at.elapsed() >= timeout {
            match child.kill() {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::InvalidInput => {}
                Err(error) => return Err(error.into()),
            }
            let _ = child.wait();
            bail!("command timed out after {} seconds", timeout.as_secs_f64());
        }

        thread::sleep(COMMAND_POLL_INTERVAL);
    }
}

fn format_seconds(position_ms: u64) -> String {
    format!("{:.3}", position_ms as f64 / 1000.0)
}

fn hls_start_number(start_position_ms: u64, segment_duration_secs: u64) -> u64 {
    let segment_duration_ms = segment_duration_secs.saturating_mul(1000).max(1);
    // hls.js waits a full reload interval if its first playlist ends at sequence zero.
    // Starting EVENT sequences at one enables blocking reload from the first segment.
    (start_position_ms / segment_duration_ms).saturating_add(1)
}

fn transcode_path_hardware_acceleration(
    execution_path: &TranscodeExecutionPath,
) -> Option<MediaHardwareAcceleration> {
    if execution_path.mode == HardwareAccelerationExecutionMode::SoftwareOnly {
        return None;
    }
    match execution_path.stack_kind? {
        HardwareAccelerationStackKind::Qsv => Some(MediaHardwareAcceleration::Qsv),
        HardwareAccelerationStackKind::Vaapi => Some(MediaHardwareAcceleration::Vaapi),
        HardwareAccelerationStackKind::Nvenc => Some(MediaHardwareAcceleration::Nvenc),
        HardwareAccelerationStackKind::Amf => Some(MediaHardwareAcceleration::Amf),
        HardwareAccelerationStackKind::V4l2m2m => Some(MediaHardwareAcceleration::V4l2m2m),
        HardwareAccelerationStackKind::Videotoolbox => {
            Some(MediaHardwareAcceleration::VideoToolbox)
        }
        HardwareAccelerationStackKind::Rkmpp => Some(MediaHardwareAcceleration::Rkmpp),
    }
}

fn should_burn_in_subtitle(selected_subtitle_track: Option<&HlsSubtitleTrack>) -> bool {
    selected_subtitle_track.is_some_and(HlsSubtitleTrack::requires_transcode)
}

fn external_subtitle_input_path(
    selected_subtitle_track: Option<&HlsSubtitleTrack>,
) -> Result<Option<&Path>> {
    let Some(track) = selected_subtitle_track.filter(|track| {
        track.requires_transcode() && track.delivery_kind() == SubtitleDeliveryKind::ExternalImage
    }) else {
        return Ok(None);
    };
    track
        .source_path
        .as_deref()
        .map(Some)
        .ok_or_else(|| anyhow!("external image subtitle burn-in requires a subtitle source path"))
}

fn subtitle_burn_in_filter(
    subtitle_track: &HlsSubtitleTrack,
    video_filter_chain: &[String],
) -> Result<String> {
    let filter_suffix = if video_filter_chain.is_empty() {
        String::new()
    } else {
        format!(",{}", video_filter_chain.join(","))
    };
    match subtitle_track.delivery_kind() {
        SubtitleDeliveryKind::EmbeddedImage => Ok(format!(
            "[0:v:0][0:{}]overlay=eof_action=pass:repeatlast=0{}[vout]",
            subtitle_track.stream_index(),
            filter_suffix
        )),
        SubtitleDeliveryKind::ExternalImage => {
            let _ = subtitle_track.source_path.as_ref().ok_or_else(|| {
                anyhow!("external image subtitle burn-in requires a subtitle source path")
            })?;
            Ok(format!(
                "[0:v:0][1:0]overlay=eof_action=pass:repeatlast=0{}[vout]",
                filter_suffix
            ))
        }
        SubtitleDeliveryKind::EmbeddedText | SubtitleDeliveryKind::ExternalText => {
            let subtitle_path = text_subtitle_burn_in_path(subtitle_track)?;
            let fonts_dir = text_subtitle_fonts_dir_filter(subtitle_track);
            Ok(format!(
                "[0:v:0]subtitles=f='{}'{}{}[vout]",
                escape_subtitle_filter_path(subtitle_path),
                fonts_dir,
                filter_suffix
            ))
        }
    }
}

fn text_subtitle_burn_in_path(subtitle_track: &HlsSubtitleTrack) -> Result<&Path> {
    subtitle_track
        .artifact_path
        .as_deref()
        .or(subtitle_track.source_path.as_deref())
        .ok_or_else(|| anyhow!("text subtitle burn-in requires a subtitle artifact or source path"))
}

fn text_subtitle_fonts_dir_filter(subtitle_track: &HlsSubtitleTrack) -> String {
    subtitle_track
        .fonts_dir
        .as_deref()
        .map(|fonts_dir| format!(":fontsdir='{}'", escape_subtitle_filter_path(fonts_dir)))
        .unwrap_or_default()
}

fn escape_subtitle_filter_path(path: &Path) -> String {
    let mut escaped = String::new();
    for ch in path.to_string_lossy().chars() {
        if matches!(ch, '\\' | '\'' | ':' | ',' | '[' | ']' | ';') {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}

#[derive(Debug, Deserialize)]
struct FfprobeFramesEnvelope {
    #[serde(default)]
    frames: Vec<FfprobeFrame>,
}

#[derive(Debug, Deserialize)]
struct FfprobeFrame {
    #[serde(default)]
    key_frame: u8,
    best_effort_timestamp_time: Option<String>,
}

fn derive_seek_artifact_with_ffprobe(
    binary: &Path,
    request: &SeekArtifactRequest,
    timeout: Duration,
) -> Result<SeekArtifactOutput> {
    let args = seek_artifact_ffprobe_args(request.source_path());
    let arg_refs = args.iter().map(String::as_str).collect::<Vec<_>>();
    let output = run_command_with_timeout(binary.as_os_str(), &arg_refs, timeout)?;
    if !output.status.success() {
        bail!(
            "ffprobe seek artifact derivation failed: {}",
            command_text(&output).trim()
        );
    }

    let parsed: FfprobeFramesEnvelope = serde_json::from_slice(&output.stdout)
        .or_else(|_| serde_json::from_slice(&output.stderr))
        .map_err(|error| anyhow!("failed to parse ffprobe seek artifact output: {error}"))?;

    let mut seek_points_ms = parsed
        .frames
        .into_iter()
        .filter(|frame| frame.key_frame != 0)
        .filter_map(|frame| frame.best_effort_timestamp_time)
        .filter_map(|value| value.parse::<f64>().ok())
        .map(|seconds| (seconds * 1000.0).round().max(0.0) as u64)
        .collect::<Vec<_>>();
    seek_points_ms.sort_unstable();
    seek_points_ms.dedup();
    if seek_points_ms.is_empty() {
        bail!("ffprobe did not report any keyframes for the primary video stream");
    }

    let max_keyframe_gap_ms = seek_points_ms
        .windows(2)
        .map(|window| window[1].saturating_sub(window[0]))
        .max();

    Ok(SeekArtifactOutput {
        first_keyframe_ms: seek_points_ms.first().copied(),
        last_keyframe_ms: seek_points_ms.last().copied(),
        max_keyframe_gap_ms,
        seek_points_ms,
    })
}

fn seek_artifact_ffprobe_args(source_path: &Path) -> Vec<String> {
    vec![
        "-v".to_string(),
        "error".to_string(),
        "-analyzeduration".to_string(),
        SEEK_ARTIFACT_ANALYZE_DURATION_US.to_string(),
        "-probesize".to_string(),
        SEEK_ARTIFACT_PROBE_SIZE_BYTES.to_string(),
        "-select_streams".to_string(),
        "v:0".to_string(),
        "-skip_frame".to_string(),
        "nokey".to_string(),
        "-show_frames".to_string(),
        "-show_entries".to_string(),
        "frame=best_effort_timestamp_time,key_frame".to_string(),
        "-print_format".to_string(),
        "json".to_string(),
        "--".to_string(),
        source_path.to_string_lossy().into_owned(),
    ]
}

pub(crate) fn derive_overall_runtime_state(
    probe: &MediaBackendStatus,
    subtitle_artifacts: &MediaBackendStatus,
    stream_worker: &MediaBackendStatus,
) -> MediaRuntimeState {
    let states = [probe.state, subtitle_artifacts.state, stream_worker.state];
    if states
        .iter()
        .all(|state| *state == MediaRuntimeState::Ready)
    {
        MediaRuntimeState::Ready
    } else if states
        .iter()
        .all(|state| *state == MediaRuntimeState::Unavailable)
    {
        MediaRuntimeState::Unavailable
    } else {
        MediaRuntimeState::Degraded
    }
}

pub(crate) fn validated_at_ms() -> u64 {
    TimestampMs::now().0
}
