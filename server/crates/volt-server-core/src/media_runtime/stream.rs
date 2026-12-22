use std::ffi::OsString;
use std::fmt::Debug;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use volt_model::library::SubtitleDeliveryKind;
use volt_model::media_runtime::{EncodingProfile, MediaBackendStatus, TranscodeExecutionPath};
use volt_model::playback::model::{PlaybackMethod, PlaybackSubtitleTrackOption};

use crate::runtime::process::ManagedProcessSpec;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HlsSourceVideo {
    pub dovi_profile: Option<u32>,
    pub codec: Option<String>,
    pub profile: Option<String>,
    pub bit_depth: Option<u32>,
    pub color_range: Option<String>,
    pub color_range_type: Option<String>,
    pub color_transfer: Option<String>,
    pub frame_rate_millihz: Option<u32>,
    pub is_interlaced: Option<bool>,
    pub rotation_degrees: Option<i32>,
    pub is_anamorphic: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HlsOutputVideoCodec {
    H264,
    Hevc,
    Av1,
}

impl HlsOutputVideoCodec {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::H264 => "h264",
            Self::Hevc => "hevc",
            Self::Av1 => "av1",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "h264" | "avc" => Some(Self::H264),
            "hevc" | "h265" => Some(Self::Hevc),
            "av1" => Some(Self::Av1),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HlsOutputAudioMode {
    Copy,
    Aac,
}

impl HlsOutputAudioMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Copy => "copy",
            Self::Aac => "aac",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        let normalized = value.trim().to_ascii_lowercase();
        if normalized == "aac" {
            return Some(Self::Aac);
        }
        if normalized == "copy" || normalized.starts_with("copy+") {
            return Some(Self::Copy);
        }
        None
    }
}

#[derive(Debug, Clone)]
pub struct HlsSubtitleTrack {
    pub option: PlaybackSubtitleTrackOption,
    pub source_path: Option<PathBuf>,
    pub artifact_path: Option<PathBuf>,
    pub fonts_dir: Option<PathBuf>,
}

impl HlsSubtitleTrack {
    pub fn stream_index(&self) -> u32 {
        self.option.stream_index
    }

    pub fn delivery_kind(&self) -> SubtitleDeliveryKind {
        self.option.delivery_kind
    }

    pub fn requires_transcode(&self) -> bool {
        self.option.requires_transcode
    }
}

#[derive(Debug, Clone)]
pub struct HlsWorkerPlan {
    pub method: PlaybackMethod,
    pub source_path: PathBuf,
    pub work_dir: PathBuf,
    pub start_position_ms: u64,
    pub source_video: Option<HlsSourceVideo>,
    pub output_video_codec: HlsOutputVideoCodec,
    pub target_video_ref_frames: Option<u32>,
    pub target_video_level: Option<String>,
    pub target_video_width: Option<u32>,
    pub target_video_height: Option<u32>,
    pub target_video_bitrate_bps: Option<u64>,
    pub output_audio_mode: HlsOutputAudioMode,
    pub target_audio_bitrate_bps: Option<u64>,
    pub target_audio_sample_rate_hz: Option<u32>,
    pub target_audio_channels: Option<u32>,
    pub tone_map_hdr_to_sdr: bool,
    pub selected_audio_track_index: Option<u32>,
    pub selected_subtitle_track: Option<HlsSubtitleTrack>,
    pub transcode_execution_path: Option<TranscodeExecutionPath>,
}

/// One audio track of a file made for offline viewing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfflineAudioTrack {
    pub stream_index: u32,
    pub language: Option<String>,
    pub title: Option<String>,
    /// Keep the track as it is instead of converting it to AAC.
    pub copy: bool,
    pub channels: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OfflineSubtitleSource {
    /// A text track inside the film's own file.
    Embedded(u32),
    /// A WebVTT file beside it.
    File(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfflineSubtitleTrack {
    pub source: OfflineSubtitleSource,
    pub language: Option<String>,
    pub title: Option<String>,
    pub is_forced: bool,
    pub is_sdh: bool,
}

/// A single MP4 with every audio and text subtitle track, for watching without the server.
#[derive(Debug, Clone)]
pub struct OfflineFilePlan {
    /// How to produce the picture. Its audio and subtitle choices are not used.
    pub video: HlsWorkerPlan,
    pub audio: Vec<OfflineAudioTrack>,
    pub subtitles: Vec<OfflineSubtitleTrack>,
    pub output_path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct StreamWorkerCompilation {
    pub process: ManagedProcessSpec,
    pub debug_label: String,
    pub debug_args: Vec<OsString>,
}

pub trait StreamWorkerBackend: Debug + Send + Sync {
    fn status(&self) -> MediaBackendStatus;
    fn validate_status(&self) -> MediaBackendStatus {
        self.status()
    }
    fn compile_hls_worker(&self, plan: &HlsWorkerPlan) -> Result<StreamWorkerCompilation>;
    fn compile_hls_worker_with_profile(&self, plan: &HlsWorkerPlan, _profile: EncodingProfile) -> Result<StreamWorkerCompilation> {
        self.compile_hls_worker(plan)
    }
    fn compile_offline_file(&self, _plan: &OfflineFilePlan, _profile: EncodingProfile) -> Result<StreamWorkerCompilation> {
        anyhow::bail!("this server cannot prepare files for offline viewing")
    }
}

impl<T> StreamWorkerBackend for Arc<T>
where
    T: StreamWorkerBackend + ?Sized,
{
    fn status(&self) -> MediaBackendStatus {
        self.as_ref().status()
    }

    fn validate_status(&self) -> MediaBackendStatus {
        self.as_ref().validate_status()
    }

    fn compile_hls_worker(&self, plan: &HlsWorkerPlan) -> Result<StreamWorkerCompilation> {
        self.as_ref().compile_hls_worker(plan)
    }
    fn compile_hls_worker_with_profile(&self, plan: &HlsWorkerPlan, profile: EncodingProfile) -> Result<StreamWorkerCompilation> {
        self.as_ref().compile_hls_worker_with_profile(plan, profile)
    }
    fn compile_offline_file(&self, plan: &OfflineFilePlan, profile: EncodingProfile) -> Result<StreamWorkerCompilation> {
        self.as_ref().compile_offline_file(plan, profile)
    }
}
