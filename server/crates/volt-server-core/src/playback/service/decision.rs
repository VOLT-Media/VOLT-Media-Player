use anyhow::{Result, anyhow};
use volt_model::library::{MediaAudioTrack, MediaSourceTechnicalDetails};
use volt_model::playback::model::{
    PlaybackAudioTrackOption, PlaybackMethod, PlaybackProfile, PlaybackReasonCode,
    PlaybackSubtitleTrackOption, PlaybackSubtitleTrackStatus, TranscodePlanSummary,
};
use volt_model::playback::session::SeekAlignment;

use crate::authz::model::ActorContext;
use crate::library::record::MediaSourceRecord;
use crate::media_runtime::stream::HlsOutputVideoCodec;

const BOOKMARK_RESUME_THRESHOLD_MS: u64 = 60_000;
const BOOKMARK_COMPLETION_NUMERATOR: u64 = 95;
const BOOKMARK_COMPLETION_DENOMINATOR: u64 = 100;
const DEFAULT_HLS_AUDIO_CHANNELS: u32 = 2;
const HLS_AUDIO_BITRATE_PER_CHANNEL_BPS: u64 = 128_000;
const MAX_AAC_HLS_AUDIO_BITRATE_BPS: u64 = 640_000;
const MAX_AAC_TRANSCODE_CHANNELS: u32 = 8;
const MAX_SANE_VIDEO_BITRATE_BPS: u64 = 400_000_000;
const MIN_TARGET_VIDEO_BITRATE_BPS: u64 = 100_000;

#[derive(Debug, Clone)]
pub(super) struct SessionTrackOptions {
    pub(super) audio_tracks: Vec<PlaybackAudioTrackOption>,
    pub(super) subtitle_tracks: Vec<PlaybackSubtitleTrackOption>,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct PlannedHlsPositions {
    pub(super) worker_start_position_ms: u64,
    pub(super) requested_position_ms: u64,
    pub(super) client_start_offset_ms: u64,
    pub(super) seek_alignment: Option<SeekAlignment>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TranscodeOutputPreferences {
    allow_hevc: bool,
    allow_av1: bool,
    supported_video_codecs: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AudioTranscodeTargets {
    bitrate_bps: Option<u64>,
    sample_rate_hz: Option<u32>,
    channels: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TargetVideoDimensions {
    pub(super) width: u32,
    pub(super) height: u32,
}

impl TranscodeOutputPreferences {
    pub(super) fn new(
        allow_hevc: bool,
        allow_av1: bool,
        supported_video_codecs: Vec<String>,
    ) -> Self {
        Self {
            allow_hevc,
            allow_av1,
            supported_video_codecs,
        }
    }

    fn supports(&self, codec: HlsOutputVideoCodec) -> bool {
        self.supported_video_codecs
            .iter()
            .any(|value| normalize_codec(value) == codec.as_str())
    }
}

pub(super) fn nearest_seek_point_at_or_before(
    seek_points_ms: &[u64],
    requested_position_ms: u64,
) -> Option<u64> {
    if seek_points_ms.is_empty() {
        return None;
    }
    match seek_points_ms.binary_search(&requested_position_ms) {
        Ok(index) => seek_points_ms.get(index).copied(),
        Err(0) => Some(0),
        Err(index) => seek_points_ms.get(index.saturating_sub(1)).copied(),
    }
}

pub(super) fn decision_for_source(
    actor: &ActorContext,
    source: &MediaSourceRecord,
    details: &MediaSourceTechnicalDetails,
    playback_profile: &PlaybackProfile,
    selected_audio_track: Option<&MediaAudioTrack>,
    selected_subtitle_track: Option<&PlaybackSubtitleTrackOption>,
    remote_bitrate_cap_bps: u64,
    hls_remux_available: bool,
    hls_transcode_available: bool,
    transcode_output_preferences: &TranscodeOutputPreferences,
) -> (
    PlaybackMethod,
    Vec<PlaybackMethod>,
    Vec<PlaybackReasonCode>,
    Option<TranscodePlanSummary>,
    HlsOutputVideoCodec,
    bool,
) {
    let mut reasons = Vec::new();
    let mut candidates = Vec::new();

    let selected_subtitle_is_text = selected_subtitle_track.is_some_and(|track| {
        matches!(track.status, PlaybackSubtitleTrackStatus::Ready) && !track.requires_transcode
    });
    let selected_subtitle_requires_transcode =
        selected_subtitle_track.is_some_and(|track| track.requires_transcode);
    let selected_subtitle_unavailable = selected_subtitle_track.is_some_and(|track| {
        track.status == PlaybackSubtitleTrackStatus::Unavailable && !track.requires_transcode
    });
    let mut tone_map_hdr_to_sdr = source_requires_tone_map_hdr_to_sdr(details, playback_profile);
    let dolby_vision_compatible = dolby_vision_supports_source(playback_profile, details);

    let direct_ok = !selected_subtitle_requires_transcode
        && !tone_map_hdr_to_sdr
        && dolby_vision_compatible
        && is_direct_file_compatible(
            source,
            details,
            playback_profile,
            selected_audio_track,
            actor.request_is_remote,
            remote_bitrate_cap_bps,
        );
    if direct_ok {
        candidates.push(PlaybackMethod::DirectFile);
    } else {
        reasons.push(PlaybackReasonCode::DirectFileNotSupported);
    }

    // Most films carry sound a browser or TV cannot decode (AC-3, DTS, TrueHD)
    // beside a picture it can. Convert only the sound then: the picture keeps
    // its quality and its HDR, and the server does a small part of the work.
    let copy_audio = hls_copy_audio_supports_track(
        playback_profile,
        effective_audio_track(details, selected_audio_track),
    );
    let audio_conversion_ok = hls_transcode_available && actor.transcoding_allowed;
    let remux_ok = !selected_subtitle_requires_transcode
        && hls_remux_available
        && playback_profile.supports_hls_fmp4
        && !tone_map_hdr_to_sdr
        && dolby_vision_compatible
        && is_hls_copy_video_compatible(details, playback_profile)
        && !transport_stream_loses_picture(details, playback_profile)
        && (copy_audio || audio_conversion_ok)
        && !remote_bitrate_exceeded(
            actor.request_is_remote,
            details.bitrate_bps,
            playback_profile,
            remote_bitrate_cap_bps,
        );
    if remux_ok {
        candidates.push(PlaybackMethod::HlsRemux);
    }

    let transcode_ok =
        hls_transcode_available && playback_profile.supports_hls_fmp4 && actor.transcoding_allowed;
    if transcode_ok {
        candidates.push(PlaybackMethod::HlsTranscode);
    }

    let recommended_method = if direct_ok {
        PlaybackMethod::DirectFile
    } else if remux_ok {
        if !copy_audio {
            reasons.push(PlaybackReasonCode::UnsupportedAudioCodec);
        }
        PlaybackMethod::HlsRemux
    } else if transcode_ok {
        if selected_subtitle_requires_transcode {
            reasons.push(PlaybackReasonCode::SubtitleBurnInRequired);
        } else {
            reasons.push(PlaybackReasonCode::TranscodingRequired);
        }
        PlaybackMethod::HlsTranscode
    } else {
        if !playback_profile.supports_hls_fmp4 {
            reasons.push(PlaybackReasonCode::HlsFmp4NotSupported);
        }
        if selected_subtitle_requires_transcode {
            reasons.push(PlaybackReasonCode::SubtitleBurnInRequired);
        }
        if selected_subtitle_unavailable {
            reasons.push(PlaybackReasonCode::UnsupportedSubtitleSelection);
        }
        if remote_bitrate_exceeded(
            actor.request_is_remote,
            details.bitrate_bps,
            playback_profile,
            remote_bitrate_cap_bps,
        ) {
            reasons.push(PlaybackReasonCode::RemoteBitrateExceeded);
        }
        PlaybackMethod::Unsupported
    };

    // Every current video encoder plan produces 8-bit SDR. A capable HDR
    // display does not make that conversion preserve HDR or Dolby metadata.
    if recommended_method == PlaybackMethod::HlsTranscode && media_source_is_hdr(details) {
        tone_map_hdr_to_sdr = true;
    }
    let output_video_codec = if recommended_method == PlaybackMethod::HlsTranscode {
        choose_transcode_output_video_codec(playback_profile, transcode_output_preferences)
    } else {
        HlsOutputVideoCodec::H264
    };
    let target_video_ref_frames = playback_profile
        .max_video_ref_frames
        .filter(|ref_frames| *ref_frames > 0);
    let target_video_level = target_video_level(playback_profile, output_video_codec);
    let target_video_dimensions = target_video_dimensions(details, playback_profile);
    let effective_audio_track = effective_audio_track(details, selected_audio_track);
    let target_audio = (!copy_audio)
        .then(|| target_audio_transcode_targets(playback_profile, effective_audio_track));
    let audio_bitrate_budget_bps = if copy_audio {
        effective_audio_track.and_then(|track| track.bitrate_bps)
    } else {
        target_audio.and_then(|audio| audio.bitrate_bps)
    };
    let target_video_bitrate_bps = target_video_bitrate_bps(
        details,
        playback_profile,
        actor.request_is_remote,
        remote_bitrate_cap_bps,
        audio_bitrate_budget_bps,
    );

    let transcode_plan_summary = match recommended_method {
        PlaybackMethod::HlsRemux => Some(TranscodePlanSummary {
            required: false,
            video_mode: "copy".to_string(),
            video_tone_mapping: None,
            target_video_ref_frames: None,
            target_video_level: None,
            target_video_width: None,
            target_video_height: None,
            target_video_bitrate_bps: None,
            target_audio_bitrate_bps: target_audio.and_then(|audio| audio.bitrate_bps),
            target_audio_sample_rate_hz: target_audio.and_then(|audio| audio.sample_rate_hz),
            target_audio_channels: target_audio.and_then(|audio| audio.channels),
            audio_mode: if !copy_audio {
                "aac".to_string()
            } else if selected_subtitle_is_text {
                "copy+external_text_subtitles".to_string()
            } else {
                "copy".to_string()
            },
        }),
        PlaybackMethod::HlsTranscode => Some(TranscodePlanSummary {
            required: true,
            video_mode: if selected_subtitle_requires_transcode {
                format!("{}_burn_in", output_video_codec.as_str())
            } else {
                output_video_codec.as_str().to_string()
            },
            video_tone_mapping: if tone_map_hdr_to_sdr {
                Some("hdr_to_sdr".to_string())
            } else {
                None
            },
            target_video_ref_frames,
            target_video_level,
            target_video_width: target_video_dimensions.map(|dimensions| dimensions.width),
            target_video_height: target_video_dimensions.map(|dimensions| dimensions.height),
            target_video_bitrate_bps,
            target_audio_bitrate_bps: target_audio.and_then(|audio| audio.bitrate_bps),
            target_audio_sample_rate_hz: target_audio.and_then(|audio| audio.sample_rate_hz),
            target_audio_channels: target_audio.and_then(|audio| audio.channels),
            audio_mode: if copy_audio { "copy" } else { "aac" }.to_string(),
        }),
        PlaybackMethod::DirectFile | PlaybackMethod::Unsupported => None,
    };

    (
        recommended_method,
        candidates,
        reasons,
        transcode_plan_summary,
        output_video_codec,
        recommended_method == PlaybackMethod::HlsTranscode && tone_map_hdr_to_sdr,
    )
}

fn choose_transcode_output_video_codec(
    playback_profile: &PlaybackProfile,
    preferences: &TranscodeOutputPreferences,
) -> HlsOutputVideoCodec {
    if playback_profile.max_video_ref_frames.is_some()
        && preferences.supports(HlsOutputVideoCodec::H264)
    {
        return HlsOutputVideoCodec::H264;
    }
    if preferences.allow_av1
        && !super::native_vod::needs_transport_stream(playback_profile)
        && preferences.supports(HlsOutputVideoCodec::Av1)
        && playback_profile_supports_codec(playback_profile, HlsOutputVideoCodec::Av1)
    {
        return HlsOutputVideoCodec::Av1;
    }
    if preferences.allow_hevc
        && preferences.supports(HlsOutputVideoCodec::Hevc)
        && playback_profile_supports_codec(playback_profile, HlsOutputVideoCodec::Hevc)
    {
        return HlsOutputVideoCodec::Hevc;
    }
    HlsOutputVideoCodec::H264
}

fn playback_profile_supports_codec(
    playback_profile: &PlaybackProfile,
    codec: HlsOutputVideoCodec,
) -> bool {
    playback_profile
        .supported_video_codecs
        .iter()
        .any(|support| normalize_codec(&support.codec) == codec.as_str())
}

pub(super) fn source_requires_tone_map_hdr_to_sdr(
    details: &MediaSourceTechnicalDetails,
    playback_profile: &PlaybackProfile,
) -> bool {
    (!playback_profile.supports_hdr || !dolby_vision_supports_source(playback_profile, details))
        && media_source_is_hdr(details)
}

fn dolby_vision_supports_source(
    playback_profile: &PlaybackProfile,
    details: &MediaSourceTechnicalDetails,
) -> bool {
    let marked_dovi = details
        .video_color_range_type
        .as_deref()
        .is_some_and(|range| {
            range.to_ascii_lowercase().contains("dovi")
                || range.to_ascii_lowercase().contains("dolby")
        });
    let Some(profile) = details.video_dovi_profile else {
        return !marked_dovi;
    };
    let Some(level) = details.video_dovi_level.filter(|level| *level > 0) else {
        return false;
    };
    let codec = details.video_codec.as_deref().map(normalize_codec);
    if !matches!(
        (profile, codec.as_deref()),
        (5 | 7 | 8, Some("hevc")) | (10, Some("av1"))
    ) {
        return false;
    }
    // Profile 8.1 explicitly carries an HDR10-compatible HEVC base layer.
    // No Dolby Vision decoder is needed to play that layer on an HDR client.
    if profile == 8
        && details.video_dovi_bl_signal_compatibility_id == Some(1)
        && playback_profile.supports_hdr
    {
        return true;
    }
    // Blu-ray profile 7 (compatibility 6) has an HDR10 base layer. The Android TV
    // app's player decodes that layer with the HEVC decoder when DV 7 is missing.
    if profile == 7
        && details.video_dovi_bl_signal_compatibility_id == Some(6)
        && playback_profile.supports_hdr
        && playback_profile.browser_family == "volt_exoplayer"
    {
        return true;
    }
    playback_profile.supports_dolby_vision
        && playback_profile.supports_hdr
        && playback_profile
            .supported_dolby_vision_profiles
            .iter()
            .any(|support| support.profile == profile && support.max_level >= level)
}

pub(super) fn media_source_is_hdr(details: &MediaSourceTechnicalDetails) -> bool {
    if details.video_dovi_profile.is_some() {
        return true;
    }
    if details
        .video_bit_depth
        .is_some_and(|bit_depth| bit_depth < 10)
    {
        return false;
    }
    details
        .video_color_range
        .as_deref()
        .is_some_and(|range| range.eq_ignore_ascii_case("hdr"))
        || details
            .video_color_range_type
            .as_deref()
            .is_some_and(|range_type| {
                !matches!(
                    range_type.trim().to_ascii_lowercase().as_str(),
                    "sdr" | "unknown"
                )
            })
        || details
            .video_color_transfer
            .as_deref()
            .is_some_and(|transfer| {
                matches!(
                    transfer.trim().to_ascii_lowercase().as_str(),
                    "smpte2084" | "arib-std-b67"
                )
            })
}

pub(super) fn is_direct_file_compatible(
    source: &MediaSourceRecord,
    details: &MediaSourceTechnicalDetails,
    playback_profile: &PlaybackProfile,
    selected_audio_track: Option<&MediaAudioTrack>,
    request_is_remote: bool,
    remote_bitrate_cap_bps: u64,
) -> bool {
    let Some(container) = normalize_text(details.container.as_deref()) else {
        return false;
    };
    let container = direct_play_container(source, &container);
    if !playback_profile
        .supported_direct_play_containers
        .iter()
        .any(|supported| canonical_container(supported.trim()).eq_ignore_ascii_case(container))
    {
        return false;
    }
    let codec = details
        .video_codec
        .as_deref()
        .map(normalize_codec)
        .unwrap_or_default();
    let container_supports_codec = match container {
        "mp4" | "m4v" | "mov" => matches!(codec.as_str(), "h264" | "hevc" | "av1"),
        "webm" => matches!(codec.as_str(), "vp9" | "av1"),
        "mkv" | "avi" => true,
        _ => false,
    };
    if !container_supports_codec || !copy_video_supports_source(playback_profile, details) {
        return false;
    }
    // Older clients can enumerate tracks but cannot apply a server selection
    // to the original file. Only the MPV transport sets aid before opening it.
    let can_select_file_audio = client_selects_file_audio(playback_profile);
    if !can_select_file_audio
        && selected_audio_track.is_some_and(|selected| {
            effective_audio_track(details, None)
                .is_some_and(|default| selected.stream_index != default.stream_index)
        })
    {
        return false;
    }
    let effective_audio_track = effective_audio_track(details, selected_audio_track);
    let audio_ok = audio_profile_supports_track(playback_profile, effective_audio_track);
    if !audio_ok {
        return false;
    }
    if remote_bitrate_exceeded(
        request_is_remote,
        details.bitrate_bps,
        playback_profile,
        remote_bitrate_cap_bps,
    ) {
        return false;
    }
    true
}

pub(super) fn copy_video_supports_source(
    profile: &PlaybackProfile,
    details: &MediaSourceTechnicalDetails,
) -> bool {
    let codec = details
        .video_codec
        .as_deref()
        .map(normalize_codec)
        .unwrap_or_default();
    if !matches!(codec.as_str(), "h264" | "hevc" | "av1" | "vp9") {
        return false;
    }
    // The advertised H.264 profiles are 8-bit; HEVC Main 10 is a different capability.
    if codec == "h264"
        && (!matches!(details.video_bit_depth, None | Some(8))
            || normalize_text(details.video_profile.as_deref()).is_some_and(|value| {
                !matches!(
                    canonical_codec_profile("h264", &value),
                    "baseline" | "main" | "high"
                )
            }))
    {
        return false;
    }
    if normalize_text(details.video_chroma_subsampling.as_deref())
        .is_some_and(|chroma| chroma != "4:2:0")
    {
        return false;
    }
    video_constraints_support_source(profile, details)
        && video_profile_supports_source(profile, details)
        && dolby_vision_supports_source(profile, details)
}

fn effective_audio_track<'a>(
    details: &'a MediaSourceTechnicalDetails,
    selected_audio_track: Option<&'a MediaAudioTrack>,
) -> Option<&'a MediaAudioTrack> {
    selected_audio_track
        .or_else(|| details.audio_tracks.iter().find(|track| track.is_default))
        .or_else(|| details.audio_tracks.first())
}

fn video_profile_supports_source(
    playback_profile: &PlaybackProfile,
    details: &MediaSourceTechnicalDetails,
) -> bool {
    let Some(video_codec) = details.video_codec.as_deref().map(normalize_codec) else {
        return false;
    };
    let Some(codec_support) = playback_profile
        .supported_video_codecs
        .iter()
        .find(|support| support.codec.eq_ignore_ascii_case(&video_codec))
    else {
        return false;
    };

    if let Some(source_profile) = normalize_text(details.video_profile.as_deref())
        && !codec_support.profiles.is_empty()
        && !codec_support.profiles.iter().any(|profile| {
            canonical_codec_profile(&video_codec, profile.trim())
                .eq_ignore_ascii_case(canonical_codec_profile(&video_codec, &source_profile))
        })
    {
        return false;
    }

    match (
        parse_video_level(&video_codec, details.video_level.as_deref()),
        codec_support
            .max_level
            .as_deref()
            .and_then(|value| parse_video_level(&video_codec, Some(value))),
    ) {
        (Some(source_level), Some(max_level)) if source_level > max_level => false,
        _ => true,
    }
}

pub(super) fn audio_profile_supports_track(
    playback_profile: &PlaybackProfile,
    selected_audio_track: Option<&MediaAudioTrack>,
) -> bool {
    let codec = match selected_audio_track
        .and_then(|track| track.codec.as_deref())
        .map(normalize_codec)
    {
        Some(codec) => codec,
        None => return false,
    };
    let Some(codec_support) = playback_profile
        .supported_audio_codecs
        .iter()
        .find(|support| support.codec.eq_ignore_ascii_case(&codec))
    else {
        return false;
    };

    let Some(track) = selected_audio_track else {
        return false;
    };
    capped_u32_value_supported(track.channels, codec_support.max_channels)
        && capped_u64_value_supported(track.bitrate_bps, codec_support.max_bitrate_bps)
        && capped_u32_value_supported(track.sample_rate_hz, codec_support.max_sample_rate_hz)
        && capped_u32_value_supported(track.bit_depth, codec_support.max_bit_depth)
}

fn capped_u32_value_supported(value: Option<u32>, max_value: Option<u32>) -> bool {
    max_value.is_none_or(|max_value| value.is_some_and(|value| value <= max_value))
}

fn capped_u64_value_supported(value: Option<u64>, max_value: Option<u64>) -> bool {
    max_value.is_none_or(|max_value| value.is_some_and(|value| value <= max_value))
}

fn is_hls_copy_video_compatible(
    details: &MediaSourceTechnicalDetails,
    playback_profile: &PlaybackProfile,
) -> bool {
    matches!(
        details
            .video_codec
            .as_deref()
            .map(normalize_codec)
            .as_deref(),
        Some("h264" | "hevc")
    ) && copy_video_supports_source(playback_profile, details)
}

/// Dolby Vision profile 5 has no ordinary picture underneath, and a transport stream
/// drops the description a player needs to show it, which leaves green and purple.
fn transport_stream_loses_picture(
    details: &MediaSourceTechnicalDetails,
    playback_profile: &PlaybackProfile,
) -> bool {
    super::native_vod::needs_transport_stream(playback_profile)
        && details.video_dovi_profile == Some(5)
}

fn hls_copy_audio_supports_track(
    playback_profile: &PlaybackProfile,
    selected_audio_track: Option<&MediaAudioTrack>,
) -> bool {
    let Some(track) = selected_audio_track else {
        return true;
    };
    let Some(codec) = track.codec.as_deref().map(normalize_codec) else {
        return false;
    };
    // TrueHD requires the original file/native player; it is not an HLS audio codec.
    matches!(codec.as_str(), "aac" | "mp3" | "ac3" | "eac3")
        && audio_profile_supports_track(playback_profile, Some(track))
}

fn video_constraints_support_source(
    playback_profile: &PlaybackProfile,
    details: &MediaSourceTechnicalDetails,
) -> bool {
    if let Some(max_width) = playback_profile.max_width
        && details.width.is_some_and(|width| width > max_width)
    {
        return false;
    }
    if let Some(max_height) = playback_profile.max_height
        && details.height.is_some_and(|height| height > max_height)
    {
        return false;
    }
    if let Some(max_bit_depth) = playback_profile.max_video_bit_depth
        && details
            .video_bit_depth
            .is_some_and(|bit_depth| bit_depth > max_bit_depth)
    {
        return false;
    }
    if let Some(max_frame_rate_millifps) = playback_profile.max_video_frame_rate_millifps
        && details.frame_rate.is_some_and(|frame_rate| {
            frame_rate.is_finite() && (frame_rate * 1000.0).round() as u32 > max_frame_rate_millifps
        })
    {
        return false;
    }
    if let Some(max_ref_frames) = playback_profile.max_video_ref_frames
        && details
            .video_ref_frames
            .is_some_and(|ref_frames| ref_frames > max_ref_frames)
    {
        return false;
    }
    if playback_profile.supports_interlaced_video == Some(false)
        && details.video_is_interlaced == Some(true)
    {
        return false;
    }
    if playback_profile.supports_video_rotation == Some(false)
        && details
            .video_rotation_degrees
            .is_some_and(|rotation| rotation.rem_euclid(360) != 0)
    {
        return false;
    }
    if playback_profile.supports_anamorphic_video == Some(false)
        && details.video_is_anamorphic == Some(true)
    {
        return false;
    }
    if let Some(max_bitrate_bps) = playback_profile.max_bitrate_bps
        && details
            .bitrate_bps
            .is_some_and(|bitrate_bps| bitrate_bps > max_bitrate_bps)
    {
        return false;
    }
    true
}

fn remote_bitrate_exceeded(
    request_is_remote: bool,
    source_bitrate_bps: Option<u64>,
    playback_profile: &PlaybackProfile,
    remote_bitrate_cap_bps: u64,
) -> bool {
    if !request_is_remote {
        return false;
    }
    let Some(source_bitrate_bps) = source_bitrate_bps else {
        return false;
    };
    let Some(budget_bps) =
        total_bitrate_budget_bps(playback_profile, request_is_remote, remote_bitrate_cap_bps)
    else {
        return false;
    };
    source_bitrate_bps > (budget_bps.saturating_mul(8) / 10)
}

fn target_video_bitrate_bps(
    details: &MediaSourceTechnicalDetails,
    playback_profile: &PlaybackProfile,
    request_is_remote: bool,
    remote_bitrate_cap_bps: u64,
    target_audio_bitrate_bps: Option<u64>,
) -> Option<u64> {
    let source_bitrate_bps = details.bitrate_bps.filter(|bitrate_bps| *bitrate_bps > 0)?;
    let budget_bps =
        total_bitrate_budget_bps(playback_profile, request_is_remote, remote_bitrate_cap_bps)?;
    if source_bitrate_bps <= budget_bps.saturating_mul(8) / 10 {
        return None;
    }

    let audio_budget_bps = target_audio_bitrate_bps
        .filter(|bitrate_bps| *bitrate_bps > 0)
        .unwrap_or(u64::from(DEFAULT_HLS_AUDIO_CHANNELS) * HLS_AUDIO_BITRATE_PER_CHANNEL_BPS);
    Some(
        budget_bps
            .saturating_sub(audio_budget_bps)
            .max(MIN_TARGET_VIDEO_BITRATE_BPS)
            .min(source_bitrate_bps)
            .min(MAX_SANE_VIDEO_BITRATE_BPS),
    )
}

fn total_bitrate_budget_bps(
    playback_profile: &PlaybackProfile,
    request_is_remote: bool,
    remote_bitrate_cap_bps: u64,
) -> Option<u64> {
    let profile_budget_bps = playback_profile
        .bandwidth_hint_bps
        .or(playback_profile.max_bitrate_bps);
    if request_is_remote {
        return Some(
            profile_budget_bps
                .map(|budget_bps| budget_bps.min(remote_bitrate_cap_bps))
                .unwrap_or(remote_bitrate_cap_bps),
        );
    }
    profile_budget_bps
}

pub(super) fn choose_audio_track<'a>(
    tracks: &'a [MediaAudioTrack],
    selected_track_index: Option<u32>,
) -> Result<Option<&'a MediaAudioTrack>> {
    if tracks.is_empty() {
        return Ok(None);
    }
    if let Some(selected_track_index) = selected_track_index {
        return tracks
            .iter()
            .find(|track| track.stream_index == selected_track_index)
            .map(Some)
            .ok_or_else(|| anyhow!("selected audio track does not exist"));
    }
    Ok(tracks
        .iter()
        .find(|track| track.is_default)
        .or_else(|| tracks.first()))
}

/// Native players that pick the file's audio track themselves (MPV, Android ExoPlayer, Apple AVPlayer)
/// should start on a track the device can output when the user picked none, so a
/// TrueHD default with an AC3 companion still direct plays instead of transcoding.
pub(super) fn prefer_playable_audio_track<'a>(
    tracks: &'a [MediaAudioTrack],
    chosen: Option<&'a MediaAudioTrack>,
    explicitly_selected: bool,
    playback_profile: &PlaybackProfile,
) -> Option<&'a MediaAudioTrack> {
    if explicitly_selected
        || !client_selects_file_audio(playback_profile)
        || audio_profile_supports_track(playback_profile, chosen)
    {
        return chosen;
    }
    tracks
        .iter()
        .find(|track| audio_profile_supports_track(playback_profile, Some(track)))
        .or(chosen)
}

fn client_selects_file_audio(playback_profile: &PlaybackProfile) -> bool {
    matches!(playback_profile.browser_family.as_str(), "volt_mpv" | "volt_exoplayer" | "volt_avplayer")
        && playback_profile.supports_native_audio_tracks == Some(true)
}

pub(super) fn choose_playback_subtitle_track<'a>(
    tracks: &'a [PlaybackSubtitleTrackOption],
    selected_track_index: Option<u32>,
) -> Result<Option<&'a PlaybackSubtitleTrackOption>> {
    if tracks.is_empty() {
        return Ok(None);
    }
    let Some(selected_track_index) = selected_track_index else {
        return Ok(None);
    };
    tracks
        .iter()
        .find(|track| track.stream_index == selected_track_index)
        .map(Some)
        .ok_or_else(|| anyhow!("selected subtitle track does not exist"))
}

pub(super) fn normalize_text(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.to_ascii_lowercase())
}

fn canonical_container(value: &str) -> &str {
    if value.eq_ignore_ascii_case("matroska") {
        "mkv"
    } else {
        value
    }
}

/// The container name a client profile would use for this file. FFprobe has one
/// demuxer for the whole MP4/QuickTime family ("mov") and one for Matroska and WebM
/// ("matroska"), so the file extension decides which member of the family it is.
/// Without this no browser could direct play an MP4 or WebM file.
fn direct_play_container<'a>(source: &MediaSourceRecord, probed: &'a str) -> &'a str {
    let extension = source
        .relative_path
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default();
    let probed = canonical_container(probed.split(',').next().unwrap_or(probed).trim());
    match (probed, extension.as_str()) {
        ("mov", "mp4" | "m4v") => "mp4",
        ("mkv", "webm") => "webm",
        _ => probed,
    }
}

/// FFprobe and client profiles spell the same codec profile differently.
fn canonical_codec_profile<'a>(codec: &str, value: &'a str) -> &'a str {
    match (codec, value.to_ascii_lowercase().as_str()) {
        ("hevc", "main 10") => "main10",
        // Subsets that every decoder of the parent profile plays.
        ("h264", "constrained baseline") => "baseline",
        ("h264", "constrained high" | "progressive high") => "high",
        ("vp9", "profile 0") => "profile0",
        ("vp9", "profile 1") => "profile1",
        ("vp9", "profile 2") => "profile2",
        ("vp9", "profile 3") => "profile3",
        _ => value,
    }
}

pub(super) fn normalize_codec(value: &str) -> String {
    value.trim().to_ascii_lowercase()
}

fn target_video_level(
    playback_profile: &PlaybackProfile,
    output_video_codec: HlsOutputVideoCodec,
) -> Option<String> {
    let output_codec = output_video_codec.as_str();
    playback_profile
        .supported_video_codecs
        .iter()
        .find(|support| normalize_codec(&support.codec) == output_codec)
        .and_then(|support| normalize_level_text(support.max_level.as_deref()))
        .filter(|level| parse_video_level(output_codec, Some(level.as_str())).is_some())
}

pub(super) fn target_video_dimensions(
    details: &MediaSourceTechnicalDetails,
    playback_profile: &PlaybackProfile,
) -> Option<TargetVideoDimensions> {
    let source_width = details.width.filter(|width| *width > 0)?;
    let source_height = details.height.filter(|height| *height > 0)?;
    let max_width = playback_profile
        .max_width
        .filter(|width| *width > 0)
        .unwrap_or(source_width);
    let max_height = playback_profile
        .max_height
        .filter(|height| *height > 0)
        .unwrap_or(source_height);
    if source_width <= max_width && source_height <= max_height {
        return None;
    }

    let width_scale = max_width as f64 / source_width as f64;
    let height_scale = max_height as f64 / source_height as f64;
    let scale = width_scale.min(height_scale).min(1.0);
    let width = scaled_even_dimension(source_width, scale);
    let height = scaled_even_dimension(source_height, scale);
    (width > 0 && height > 0).then_some(TargetVideoDimensions { width, height })
}

fn scaled_even_dimension(source_dimension: u32, scale: f64) -> u32 {
    let scaled = ((source_dimension as f64) * scale).floor() as u32;
    scaled.max(2) & !1
}

fn target_audio_transcode_targets(
    playback_profile: &PlaybackProfile,
    audio_track: Option<&MediaAudioTrack>,
) -> AudioTranscodeTargets {
    let aac_support = playback_profile
        .supported_audio_codecs
        .iter()
        .find(|support| normalize_codec(&support.codec) == "aac");

    let max_bitrate_bps = aac_support
        .and_then(|support| support.max_bitrate_bps)
        .filter(|bitrate_bps| *bitrate_bps > 0);
    let max_sample_rate_hz = aac_support
        .and_then(|support| support.max_sample_rate_hz)
        .filter(|sample_rate_hz| *sample_rate_hz > 0);
    let max_channels = aac_support
        .and_then(|support| support.max_channels)
        .filter(|channels| *channels > 0);
    let channels = target_audio_channels(audio_track, max_channels);

    AudioTranscodeTargets {
        bitrate_bps: Some(target_aac_audio_bitrate_bps(
            audio_track,
            channels,
            max_bitrate_bps,
        )),
        sample_rate_hz: max_sample_rate_hz,
        channels: Some(channels),
    }
}

fn target_audio_channels(audio_track: Option<&MediaAudioTrack>, max_channels: Option<u32>) -> u32 {
    let source_channels = audio_track
        .and_then(|track| track.channels)
        .filter(|value| *value > 0);
    let mut channels = match (source_channels, max_channels) {
        (Some(source), Some(max)) => source.min(max),
        (Some(source), None) => source,
        (None, Some(max)) => max,
        (None, None) => DEFAULT_HLS_AUDIO_CHANNELS,
    }
    .min(MAX_AAC_TRANSCODE_CHANNELS)
    .max(1);

    channels = match channels {
        3 | 4 => DEFAULT_HLS_AUDIO_CHANNELS,
        5 if max_channels.is_none_or(|max| max >= 6) => 6,
        5 => DEFAULT_HLS_AUDIO_CHANNELS,
        7 if max_channels.is_none_or(|max| max >= 8) => 8,
        7 => DEFAULT_HLS_AUDIO_CHANNELS,
        _ => channels,
    };

    channels.max(1)
}

fn target_aac_audio_bitrate_bps(
    audio_track: Option<&MediaAudioTrack>,
    target_channels: u32,
    max_bitrate_bps: Option<u64>,
) -> u64 {
    let source_channels = audio_track
        .and_then(|track| track.channels)
        .filter(|channels| *channels > 0)
        .unwrap_or(target_channels);
    let unconstrained = if source_channels >= 6 && target_channels >= 6 {
        MAX_AAC_HLS_AUDIO_BITRATE_BPS
    } else {
        u64::from(target_channels.max(1)).saturating_mul(HLS_AUDIO_BITRATE_PER_CHANNEL_BPS)
    };
    max_bitrate_bps
        .filter(|bitrate| *bitrate > 0)
        .map(|max_bitrate| unconstrained.min(max_bitrate))
        .unwrap_or(unconstrained)
}

fn normalize_level_text(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn parse_video_level(codec: &str, value: Option<&str>) -> Option<f32> {
    let normalized = normalize_level_text(value)?;
    let codec = normalize_codec(codec);
    if normalized.chars().all(|ch| ch.is_ascii_digit()) {
        if matches!(codec.as_str(), "h264" | "avc") && normalized.len() == 2 {
            return parse_tenths_level(&normalized);
        }
        if matches!(codec.as_str(), "hevc" | "h265") {
            return if normalized.len() == 3 {
                normalized.parse::<f32>().ok().map(|level| level / 30.0)
            } else if normalized.len() == 2 {
                parse_tenths_level(&normalized)
            } else {
                None
            };
        }
    }
    if let Ok(parsed) = normalized.parse::<f32>() {
        return Some(parsed);
    }
    None
}

fn parse_tenths_level(value: &str) -> Option<f32> {
    let major = value.chars().next()?.to_digit(10)? as f32;
    let minor = value.chars().nth(1)?.to_digit(10)? as f32 / 10.0;
    Some(major + minor)
}

fn bookmark_is_resumable(position_ms: u64, runtime_ms: Option<u64>) -> bool {
    if position_ms < BOOKMARK_RESUME_THRESHOLD_MS {
        return false;
    }
    match runtime_ms {
        Some(runtime_ms) if runtime_ms > 0 => {
            position_ms.saturating_mul(BOOKMARK_COMPLETION_DENOMINATOR)
                < runtime_ms.saturating_mul(BOOKMARK_COMPLETION_NUMERATOR)
        }
        _ => true,
    }
}

pub(super) fn bookmark_position_hint(position_ms: u64, runtime_ms: Option<u64>) -> Option<u64> {
    if bookmark_is_resumable(position_ms, runtime_ms) {
        Some(position_ms)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use volt_model::identity::ids::{LibraryId, MediaSourceId};
    use volt_model::library::{MediaSourceAvailability, MediaSourceProbeStatus};
    use volt_model::playback::model::{PlaybackAudioCodecSupport, PlaybackVideoCodecSupport};

    fn playback_profile(codecs: &[&str]) -> PlaybackProfile {
        PlaybackProfile {
            browser_family: "test".to_string(),
            browser_version: None,
            supported_direct_play_containers: Vec::new(),
            supported_video_codecs: codecs
                .iter()
                .map(|codec| PlaybackVideoCodecSupport {
                    codec: (*codec).to_string(),
                    profiles: Vec::new(),
                    max_level: None,
                })
                .collect(),
            supported_audio_codecs: vec![PlaybackAudioCodecSupport {
                codec: "aac".to_string(),
                max_channels: Some(2),
                max_bitrate_bps: None,
                max_sample_rate_hz: None,
                max_bit_depth: None,
            }],
            supports_native_hls: Some(true),
            supports_managed_hls: Some(true),
            supports_playback_rate: Some(true),
            supports_picture_in_picture: Some(false),
            supports_air_play: Some(false),
            supports_native_audio_tracks: Some(false),
            supports_text_subtitles: true,
            supports_image_subtitles: false,
            supports_hdr: false,
            supports_dolby_vision: false,
            supported_dolby_vision_profiles: Vec::new(),
            max_width: None,
            max_height: None,
            max_video_bit_depth: None,
            max_video_frame_rate_millifps: None,
            max_video_ref_frames: None,
            supports_interlaced_video: None,
            supports_video_rotation: None,
            supports_anamorphic_video: None,
            max_bitrate_bps: None,
            bandwidth_hint_bps: None,
            supports_hls_fmp4: true,
        }
    }

    fn source_record() -> MediaSourceRecord {
        MediaSourceRecord {
            id: MediaSourceId::new(),
            library_root_id: LibraryId::new(),
            owner_kind: None,
            owner_id: None,
            path: "/tmp/source.mkv".to_string(),
            relative_path: "source.mkv".to_string(),
            display_name: "source.mkv".to_string(),
            file_size_bytes: 1,
            modified_at_ms: 1,
            source_signature_scheme: "test".to_string(),
            source_signature_value: "test".to_string(),
            file_signature: "test".to_string(),
            availability: MediaSourceAvailability::Available,
            probe_status: MediaSourceProbeStatus::Ready,
            probe_error: None,
            technical_details_json: None,
            created_at_ms: 1,
            updated_at_ms: 1,
            last_seen_at_ms: 1,
            unavailable_at_ms: None,
        }
    }

    fn hdr_details() -> MediaSourceTechnicalDetails {
        MediaSourceTechnicalDetails {
            duration_ms: Some(60_000),
            container: Some("mkv".to_string()),
            video_codec: Some("hevc".to_string()),
            video_profile: Some("main10".to_string()),
            video_level: None,
            video_bit_depth: Some(10),
            video_ref_frames: Some(1),
            video_is_interlaced: Some(false),
            video_rotation_degrees: None,
            video_sample_aspect_ratio: Some("1:1".to_string()),
            video_display_aspect_ratio: Some("16:9".to_string()),
            video_is_anamorphic: Some(false),
            video_chroma_subsampling: Some("4:2:0".to_string()),
            video_color_range: Some("hdr".to_string()),
            video_color_range_type: Some("hdr10".to_string()),
            video_color_space: Some("bt2020nc".to_string()),
            video_color_transfer: Some("smpte2084".to_string()),
            video_color_primaries: Some("bt2020".to_string()),
            video_dovi_profile: None,
            video_dovi_level: None,
            video_dovi_bl_signal_compatibility_id: None,
            width: Some(3840),
            height: Some(2160),
            frame_rate: Some(24.0),
            bitrate_bps: Some(30_000_000),
            audio_tracks: vec![MediaAudioTrack {
                stream_index: 1,
                codec: Some("aac".to_string()),
                profile: None,
                language: Some("eng".to_string()),
                channels: Some(2),
                bitrate_bps: Some(192_000),
                sample_rate_hz: Some(48_000),
                bit_depth: Some(16),
                channel_layout: Some("stereo".to_string()),
                is_default: true,
                title: None,
            }],
            subtitle_tracks: Vec::new(),
            attachment_tracks: Vec::new(),
            chapters: Vec::new(),
        }
    }

    fn h264_sdr_details(frame_rate: f64, bit_depth: u32) -> MediaSourceTechnicalDetails {
        MediaSourceTechnicalDetails {
            duration_ms: Some(60_000),
            container: Some("mkv".to_string()),
            video_codec: Some("h264".to_string()),
            video_profile: Some("high".to_string()),
            video_level: Some("4.1".to_string()),
            video_bit_depth: Some(bit_depth),
            video_ref_frames: Some(4),
            video_is_interlaced: Some(false),
            video_rotation_degrees: None,
            video_sample_aspect_ratio: Some("1:1".to_string()),
            video_display_aspect_ratio: Some("16:9".to_string()),
            video_is_anamorphic: Some(false),
            video_chroma_subsampling: Some("4:2:0".to_string()),
            video_color_range: Some("sdr".to_string()),
            video_color_range_type: Some("sdr".to_string()),
            video_color_space: Some("bt709".to_string()),
            video_color_transfer: Some("bt709".to_string()),
            video_color_primaries: Some("bt709".to_string()),
            video_dovi_profile: None,
            video_dovi_level: None,
            video_dovi_bl_signal_compatibility_id: None,
            width: Some(1920),
            height: Some(1080),
            frame_rate: Some(frame_rate),
            bitrate_bps: Some(8_000_000),
            audio_tracks: vec![MediaAudioTrack {
                stream_index: 1,
                codec: Some("aac".to_string()),
                profile: None,
                language: Some("eng".to_string()),
                channels: Some(2),
                bitrate_bps: Some(192_000),
                sample_rate_hz: Some(48_000),
                bit_depth: Some(16),
                channel_layout: Some("stereo".to_string()),
                is_default: true,
                title: None,
            }],
            subtitle_tracks: Vec::new(),
            attachment_tracks: Vec::new(),
            chapters: Vec::new(),
        }
    }

    fn direct_plays(
        relative_path: &str,
        container: &str,
        codec: &str,
        codec_profile: &str,
        client_containers: &[&str],
        client_profiles: &[&str],
    ) -> bool {
        let mut source = source_record();
        source.relative_path = relative_path.to_string();
        let mut details = h264_sdr_details(24.0, 8);
        details.container = Some(container.to_string());
        details.video_codec = Some(codec.to_string());
        details.video_profile = Some(codec_profile.to_string());
        let mut profile = playback_profile(&[codec]);
        profile.supported_direct_play_containers = client_containers
            .iter()
            .map(|value| (*value).to_string())
            .collect();
        profile.supported_video_codecs[0].profiles = client_profiles
            .iter()
            .map(|value| (*value).to_string())
            .collect();
        is_direct_file_compatible(&source, &details, &profile, None, false, 0)
    }

    #[test]
    fn browsers_direct_play_the_names_ffprobe_reports() {
        let browser = ["mp4", "webm"];
        let h264 = ["baseline", "main", "high"];
        assert!(direct_plays(
            "Film.mp4", "mov", "h264", "High", &browser, &h264
        ));
        assert!(direct_plays(
            "Film.M4V",
            "mov,mp4,m4a,3gp",
            "h264",
            "Main",
            &browser,
            &h264
        ));
        assert!(direct_plays(
            "Clip.mp4",
            "mov",
            "h264",
            "Constrained Baseline",
            &browser,
            &h264
        ));
        assert!(direct_plays(
            "Clip.webm",
            "matroska",
            "vp9",
            "Profile 0",
            &browser,
            &["profile0"]
        ));

        // A QuickTime or Matroska file still needs a client that lists it.
        assert!(!direct_plays(
            "Clip.mov", "mov", "h264", "High", &browser, &h264
        ));
        assert!(!direct_plays(
            "Film.mkv", "matroska", "h264", "High", &browser, &h264
        ));
        assert!(direct_plays(
            "Film.mkv",
            "matroska",
            "h264",
            "High",
            &["mkv"],
            &h264
        ));
        // Different capabilities stay different.
        assert!(!direct_plays(
            "Film.mp4", "mov", "h264", "High 10", &browser, &h264
        ));
        assert!(!direct_plays(
            "Clip.webm",
            "matroska",
            "vp9",
            "Profile 2",
            &browser,
            &["profile0"]
        ));
    }

    #[test]
    fn transcode_output_prefers_allowed_av1_then_hevc() {
        let preferences = TranscodeOutputPreferences::new(
            true,
            true,
            vec!["h264".to_string(), "hevc".to_string(), "av1".to_string()],
        );

        assert_eq!(
            choose_transcode_output_video_codec(
                &playback_profile(&["h264", "hevc", "av1"]),
                &preferences
            ),
            HlsOutputVideoCodec::Av1
        );
    }

    #[test]
    fn transcode_output_prefers_h264_when_profile_caps_ref_frames() {
        let preferences = TranscodeOutputPreferences::new(
            true,
            true,
            vec!["h264".to_string(), "hevc".to_string(), "av1".to_string()],
        );
        let mut profile = playback_profile(&["h264", "hevc", "av1"]);
        profile.max_video_ref_frames = Some(2);

        assert_eq!(
            choose_transcode_output_video_codec(&profile, &preferences),
            HlsOutputVideoCodec::H264
        );
    }

    #[test]
    fn transcode_output_falls_back_when_server_or_client_does_not_support_codec() {
        let hevc_only_preferences = TranscodeOutputPreferences::new(
            true,
            false,
            vec!["h264".to_string(), "hevc".to_string()],
        );
        assert_eq!(
            choose_transcode_output_video_codec(
                &playback_profile(&["h264", "hevc", "av1"]),
                &hevc_only_preferences,
            ),
            HlsOutputVideoCodec::Hevc
        );

        let h264_only_preferences = TranscodeOutputPreferences::new(
            true,
            true,
            vec!["h264".to_string(), "hevc".to_string()],
        );
        assert_eq!(
            choose_transcode_output_video_codec(
                &playback_profile(&["h264", "av1"]),
                &h264_only_preferences
            ),
            HlsOutputVideoCodec::H264
        );
    }

    #[test]
    fn constrained_h264_plays_wherever_the_plain_profile_does() {
        let mut profile = playback_profile(&["h264"]);
        profile.supported_direct_play_containers = vec!["mkv".to_string()];
        profile.supported_video_codecs[0].profiles =
            vec!["baseline".to_string(), "high".to_string()];
        let direct = |video_profile: &str, bit_depth: u32| {
            let mut details = h264_sdr_details(24.0, bit_depth);
            details.video_profile = Some(video_profile.to_string());
            is_direct_file_compatible(
                &source_record(),
                &details,
                &profile,
                details.audio_tracks.first(),
                false,
                u64::MAX,
            )
        };

        assert!(direct("Constrained Baseline", 8));
        assert!(direct("Constrained High", 8));
        assert!(direct("High", 8));
        assert!(!direct("Main", 8));
        assert!(!direct("High 10", 10));
    }

    #[test]
    fn hdr_source_transcodes_with_tone_mapping_for_sdr_client() {
        let profile = playback_profile(&["h264"]);
        let details = hdr_details();
        let audio_track = details.audio_tracks.first();
        let (method, candidates, _reasons, summary, output_codec, tone_map_hdr_to_sdr) =
            decision_for_source(
                &ActorContext::system(),
                &source_record(),
                &details,
                &profile,
                audio_track,
                None,
                u64::MAX,
                true,
                true,
                &TranscodeOutputPreferences::new(false, false, vec!["h264".to_string()]),
            );

        assert_eq!(method, PlaybackMethod::HlsTranscode);
        assert!(!candidates.contains(&PlaybackMethod::HlsRemux));
        assert_eq!(output_codec, HlsOutputVideoCodec::H264);
        assert!(tone_map_hdr_to_sdr);
        assert_eq!(
            summary.and_then(|summary| summary.video_tone_mapping),
            Some("hdr_to_sdr".to_string())
        );
    }

    #[test]
    fn high_framerate_source_transcodes_when_profile_caps_framerate() {
        let mut profile = playback_profile(&["h264"]);
        profile.max_video_frame_rate_millifps = Some(30_000);
        let details = h264_sdr_details(59.94, 8);
        let audio_track = details.audio_tracks.first();
        let (method, candidates, _reasons, summary, _output_codec, tone_map_hdr_to_sdr) =
            decision_for_source(
                &ActorContext::system(),
                &source_record(),
                &details,
                &profile,
                audio_track,
                None,
                u64::MAX,
                true,
                true,
                &TranscodeOutputPreferences::new(false, false, vec!["h264".to_string()]),
            );

        assert_eq!(method, PlaybackMethod::HlsTranscode);
        assert!(!candidates.contains(&PlaybackMethod::HlsRemux));
        assert!(!tone_map_hdr_to_sdr);
        let summary = summary.expect("transcode summary");
        assert_eq!(summary.audio_mode, "copy");
        assert_eq!(summary.target_audio_bitrate_bps, None);
        assert_eq!(summary.target_audio_sample_rate_hz, None);
        assert_eq!(summary.target_audio_channels, None);
    }

    #[test]
    fn high_bit_depth_source_transcodes_when_profile_caps_bit_depth() {
        let mut profile = playback_profile(&["h264"]);
        profile.max_video_bit_depth = Some(8);
        let details = h264_sdr_details(24.0, 10);
        let audio_track = details.audio_tracks.first();
        let (method, candidates, _reasons, _summary, _output_codec, tone_map_hdr_to_sdr) =
            decision_for_source(
                &ActorContext::system(),
                &source_record(),
                &details,
                &profile,
                audio_track,
                None,
                u64::MAX,
                true,
                true,
                &TranscodeOutputPreferences::new(false, false, vec!["h264".to_string()]),
            );

        assert_eq!(method, PlaybackMethod::HlsTranscode);
        assert!(!candidates.contains(&PlaybackMethod::HlsRemux));
        assert!(!tone_map_hdr_to_sdr);
    }

    #[test]
    fn only_the_sound_is_converted_when_profile_caps_sample_rate() {
        let mut profile = playback_profile(&["h264"]);
        profile.supported_audio_codecs[0].max_sample_rate_hz = Some(48_000);
        let mut details = h264_sdr_details(24.0, 8);
        details.audio_tracks[0].sample_rate_hz = Some(96_000);
        let audio_track = details.audio_tracks.first();
        let (method, candidates, _reasons, summary, _output_codec, tone_map_hdr_to_sdr) =
            decision_for_source(
                &ActorContext::system(),
                &source_record(),
                &details,
                &profile,
                audio_track,
                None,
                u64::MAX,
                true,
                true,
                &TranscodeOutputPreferences::new(false, false, vec!["h264".to_string()]),
            );

        assert_eq!(method, PlaybackMethod::HlsRemux);
        assert!(candidates.contains(&PlaybackMethod::HlsTranscode));
        assert!(!tone_map_hdr_to_sdr);
        let summary = summary.expect("transcode summary");
        assert_eq!(summary.video_mode, "copy");
        assert_eq!(summary.audio_mode, "aac");
        assert_eq!(summary.target_audio_bitrate_bps, Some(256_000));
        assert_eq!(summary.target_audio_sample_rate_hz, Some(48_000));
        assert_eq!(summary.target_audio_channels, Some(2));

        let mut surround_profile = playback_profile(&["h264"]);
        surround_profile.supported_audio_codecs[0].max_channels = Some(6);
        surround_profile.supported_audio_codecs[0].max_sample_rate_hz = Some(48_000);
        let mut surround_details = h264_sdr_details(24.0, 8);
        surround_details.audio_tracks[0].channels = Some(6);
        surround_details.audio_tracks[0].channel_layout = Some("5.1".to_string());
        surround_details.audio_tracks[0].sample_rate_hz = Some(96_000);
        let audio_track = surround_details.audio_tracks.first();
        let (method, candidates, _reasons, summary, _output_codec, tone_map_hdr_to_sdr) =
            decision_for_source(
                &ActorContext::system(),
                &source_record(),
                &surround_details,
                &surround_profile,
                audio_track,
                None,
                u64::MAX,
                true,
                true,
                &TranscodeOutputPreferences::new(false, false, vec!["h264".to_string()]),
            );

        assert_eq!(method, PlaybackMethod::HlsRemux);
        assert!(candidates.contains(&PlaybackMethod::HlsTranscode));
        assert!(!tone_map_hdr_to_sdr);
        let summary = summary.expect("transcode summary");
        assert_eq!(summary.video_mode, "copy");
        assert_eq!(summary.audio_mode, "aac");
        assert_eq!(summary.target_audio_bitrate_bps, Some(640_000));
        assert_eq!(summary.target_audio_sample_rate_hz, Some(48_000));
        assert_eq!(summary.target_audio_channels, Some(6));

        details.audio_tracks[0].sample_rate_hz = None;
        let audio_track = details.audio_tracks.first();
        let (method, candidates, _reasons, _summary, _output_codec, tone_map_hdr_to_sdr) =
            decision_for_source(
                &ActorContext::system(),
                &source_record(),
                &details,
                &profile,
                audio_track,
                None,
                u64::MAX,
                true,
                true,
                &TranscodeOutputPreferences::new(false, false, vec!["h264".to_string()]),
            );

        assert_eq!(method, PlaybackMethod::HlsRemux);
        assert!(candidates.contains(&PlaybackMethod::HlsTranscode));
        assert!(!tone_map_hdr_to_sdr);
    }

    #[test]
    fn interlaced_source_transcodes_when_profile_rejects_interlacing() {
        let mut profile = playback_profile(&["h264"]);
        profile.supports_interlaced_video = Some(false);
        let mut details = h264_sdr_details(24.0, 8);
        details.video_is_interlaced = Some(true);
        let audio_track = details.audio_tracks.first();
        let (method, candidates, _reasons, _summary, _output_codec, tone_map_hdr_to_sdr) =
            decision_for_source(
                &ActorContext::system(),
                &source_record(),
                &details,
                &profile,
                audio_track,
                None,
                u64::MAX,
                true,
                true,
                &TranscodeOutputPreferences::new(false, false, vec!["h264".to_string()]),
            );

        assert_eq!(method, PlaybackMethod::HlsTranscode);
        assert!(!candidates.contains(&PlaybackMethod::HlsRemux));
        assert!(!tone_map_hdr_to_sdr);
    }

    #[test]
    fn anamorphic_source_transcodes_when_profile_rejects_anamorphic_video() {
        let mut profile = playback_profile(&["h264"]);
        profile.supports_anamorphic_video = Some(false);
        let mut details = h264_sdr_details(24.0, 8);
        details.video_sample_aspect_ratio = Some("32:27".to_string());
        details.video_display_aspect_ratio = Some("16:9".to_string());
        details.video_is_anamorphic = Some(true);
        let audio_track = details.audio_tracks.first();
        let (method, candidates, _reasons, _summary, _output_codec, tone_map_hdr_to_sdr) =
            decision_for_source(
                &ActorContext::system(),
                &source_record(),
                &details,
                &profile,
                audio_track,
                None,
                u64::MAX,
                true,
                true,
                &TranscodeOutputPreferences::new(false, false, vec!["h264".to_string()]),
            );

        assert_eq!(method, PlaybackMethod::HlsTranscode);
        assert!(!candidates.contains(&PlaybackMethod::HlsRemux));
        assert!(!tone_map_hdr_to_sdr);
    }

    #[test]
    fn rotated_source_transcodes_when_profile_rejects_rotation_metadata() {
        let mut profile = playback_profile(&["h264"]);
        profile.supports_video_rotation = Some(false);
        let mut details = h264_sdr_details(24.0, 8);
        details.video_rotation_degrees = Some(90);
        let audio_track = details.audio_tracks.first();
        let (method, candidates, _reasons, _summary, _output_codec, tone_map_hdr_to_sdr) =
            decision_for_source(
                &ActorContext::system(),
                &source_record(),
                &details,
                &profile,
                audio_track,
                None,
                u64::MAX,
                true,
                true,
                &TranscodeOutputPreferences::new(false, false, vec!["h264".to_string()]),
            );

        assert_eq!(method, PlaybackMethod::HlsTranscode);
        assert!(!candidates.contains(&PlaybackMethod::HlsRemux));
        assert!(!tone_map_hdr_to_sdr);
    }

    #[test]
    fn source_transcode_summary_targets_profile_resolution_cap() {
        let mut profile = playback_profile(&["h264"]);
        profile.max_width = Some(1280);
        profile.max_height = Some(720);
        let details = h264_sdr_details(24.0, 8);
        let audio_track = details.audio_tracks.first();
        let (method, candidates, _reasons, summary, _output_codec, tone_map_hdr_to_sdr) =
            decision_for_source(
                &ActorContext::system(),
                &source_record(),
                &details,
                &profile,
                audio_track,
                None,
                u64::MAX,
                true,
                true,
                &TranscodeOutputPreferences::new(false, false, vec!["h264".to_string()]),
            );
        let summary = summary.expect("resolution cap should produce a transcode summary");

        assert_eq!(method, PlaybackMethod::HlsTranscode);
        assert!(!candidates.contains(&PlaybackMethod::HlsRemux));
        assert_eq!(summary.target_video_width, Some(1280));
        assert_eq!(summary.target_video_height, Some(720));
        assert!(!tone_map_hdr_to_sdr);
    }

    #[test]
    fn source_transcode_summary_targets_profile_bitrate_cap() {
        let mut profile = playback_profile(&["h264"]);
        profile.max_bitrate_bps = Some(4_000_000);
        let details = h264_sdr_details(24.0, 8);
        let audio_track = details.audio_tracks.first();
        let (method, candidates, _reasons, summary, _output_codec, tone_map_hdr_to_sdr) =
            decision_for_source(
                &ActorContext::system(),
                &source_record(),
                &details,
                &profile,
                audio_track,
                None,
                u64::MAX,
                true,
                true,
                &TranscodeOutputPreferences::new(false, false, vec!["h264".to_string()]),
            );
        let summary = summary.expect("bitrate cap should produce a transcode summary");

        assert_eq!(method, PlaybackMethod::HlsTranscode);
        assert!(!candidates.contains(&PlaybackMethod::HlsRemux));
        assert_eq!(summary.audio_mode, "copy");
        assert_eq!(summary.target_video_bitrate_bps, Some(3_808_000));
        assert!(!tone_map_hdr_to_sdr);
    }

    #[test]
    fn raw_h264_level_from_ffprobe_is_compared_as_decimal_level() {
        let mut profile = playback_profile(&["h264"]);
        profile.supported_video_codecs[0].max_level = Some("5.2".to_string());
        let mut details = h264_sdr_details(24.0, 8);
        details.video_level = Some("41".to_string());
        let audio_track = details.audio_tracks.first();
        let (method, candidates, _reasons, _summary, _output_codec, tone_map_hdr_to_sdr) =
            decision_for_source(
                &ActorContext::system(),
                &source_record(),
                &details,
                &profile,
                audio_track,
                None,
                u64::MAX,
                true,
                true,
                &TranscodeOutputPreferences::new(false, false, vec!["h264".to_string()]),
            );

        assert_eq!(method, PlaybackMethod::HlsRemux);
        assert!(candidates.contains(&PlaybackMethod::HlsRemux));
        assert!(!tone_map_hdr_to_sdr);

        profile.supported_video_codecs[0].max_level = Some("4.0".to_string());
        let (method, candidates, _reasons, summary, _output_codec, tone_map_hdr_to_sdr) =
            decision_for_source(
                &ActorContext::system(),
                &source_record(),
                &details,
                &profile,
                audio_track,
                None,
                u64::MAX,
                true,
                true,
                &TranscodeOutputPreferences::new(false, false, vec!["h264".to_string()]),
            );

        assert_eq!(method, PlaybackMethod::HlsTranscode);
        assert!(!candidates.contains(&PlaybackMethod::HlsRemux));
        assert_eq!(
            summary.and_then(|summary| summary.target_video_level),
            Some("4.0".to_string())
        );
        assert!(!tone_map_hdr_to_sdr);
    }

    #[test]
    fn source_transcodes_when_ref_frames_exceed_profile_cap() {
        let mut profile = playback_profile(&["h264"]);
        profile.max_video_ref_frames = Some(2);
        let details = h264_sdr_details(24.0, 8);
        let audio_track = details.audio_tracks.first();
        let (method, candidates, _reasons, summary, _output_codec, tone_map_hdr_to_sdr) =
            decision_for_source(
                &ActorContext::system(),
                &source_record(),
                &details,
                &profile,
                audio_track,
                None,
                u64::MAX,
                true,
                true,
                &TranscodeOutputPreferences::new(false, false, vec!["h264".to_string()]),
            );

        assert_eq!(method, PlaybackMethod::HlsTranscode);
        assert!(!candidates.contains(&PlaybackMethod::HlsRemux));
        assert_eq!(
            summary.and_then(|summary| summary.target_video_ref_frames),
            Some(2)
        );
        assert!(!tone_map_hdr_to_sdr);
    }

    fn dolby_decision(
        details: &MediaSourceTechnicalDetails,
        profile: &PlaybackProfile,
    ) -> (PlaybackMethod, Option<TranscodePlanSummary>) {
        let (method, _, _, summary, _, _) = decision_for_source(
            &ActorContext::system(),
            &source_record(),
            details,
            profile,
            None,
            None,
            u64::MAX,
            true,
            true,
            &TranscodeOutputPreferences::new(false, false, vec!["h264".into()]),
        );
        (method, summary)
    }

    #[test]
    fn dolby_audio_matrix_preserves_supported_surround_and_falls_back_for_stereo() {
        for codec in ["ac3", "eac3", "truehd"] {
            for channels in [2, 6, 8] {
                for supported in [false, true] {
                    for container in ["mp4", "mkv"] {
                        let mut details = hdr_details();
                        details.container = Some(container.into());
                        details.audio_tracks[0].codec = Some(codec.into());
                        details.audio_tracks[0].channels = Some(channels);
                        let mut profile = playback_profile(&["h264", "hevc"]);
                        profile.supports_hdr = true;
                        profile.supported_direct_play_containers = vec!["mp4".into()];
                        if supported {
                            profile
                                .supported_audio_codecs
                                .push(PlaybackAudioCodecSupport {
                                    codec: codec.into(),
                                    max_channels: Some(6),
                                    max_bitrate_bps: None,
                                    max_sample_rate_hz: None,
                                    max_bit_depth: None,
                                });
                        }
                        let (method, summary) = dolby_decision(&details, &profile);
                        // The HDR picture is never converted for its sound.
                        let sound_plays = supported && channels <= 6;
                        let expected = if sound_plays && container == "mp4" {
                            PlaybackMethod::DirectFile
                        } else {
                            PlaybackMethod::HlsRemux
                        };
                        assert_eq!(
                            method, expected,
                            "{codec} {channels} {container} supported={supported}"
                        );
                        if let Some(summary) = summary {
                            assert_eq!(summary.video_mode, "copy");
                            assert_eq!(summary.video_tone_mapping, None);
                            if sound_plays && codec != "truehd" {
                                assert_eq!(summary.audio_mode, "copy");
                            } else {
                                assert_eq!(summary.audio_mode, "aac");
                                assert_eq!(summary.target_audio_channels, Some(2));
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn sound_is_not_converted_for_someone_without_conversion_rights() {
        let mut details = h264_sdr_details(24.0, 8);
        details.audio_tracks[0].codec = Some("dts".into());
        let mut actor = ActorContext::system();
        actor.transcoding_allowed = false;
        let decide = |actor: &ActorContext| {
            decision_for_source(
                actor,
                &source_record(),
                &details,
                &playback_profile(&["h264"]),
                None,
                None,
                u64::MAX,
                true,
                true,
                &TranscodeOutputPreferences::new(false, false, vec!["h264".into()]),
            )
            .0
        };
        assert_eq!(decide(&actor), PlaybackMethod::Unsupported);
        actor.transcoding_allowed = true;
        assert_eq!(decide(&actor), PlaybackMethod::HlsRemux);
    }

    #[test]
    fn dolby_vision_requires_matching_profile_level_and_positive_hdr_capability() {
        for source_profile in [5, 7, 8] {
            for source_level in [6, 9, 10] {
                for advertised in [false, true] {
                    let mut details = hdr_details();
                    details.container = Some("mp4".into());
                    details.video_dovi_profile = Some(source_profile);
                    details.video_dovi_level = Some(source_level);
                    let mut profile = playback_profile(&["h264", "hevc"]);
                    profile.supports_hdr = true;
                    profile.supports_dolby_vision = advertised;
                    profile.supported_direct_play_containers = vec!["mp4".into()];
                    profile.supported_dolby_vision_profiles = [5, 8]
                        .map(
                            |profile| volt_model::playback::model::PlaybackDolbyVisionSupport {
                                profile,
                                max_level: 9,
                            },
                        )
                        .into();
                    let (method, _) = dolby_decision(&details, &profile);
                    assert_eq!(
                        method,
                        if advertised && source_profile != 7 && source_level <= 9 {
                            PlaybackMethod::DirectFile
                        } else {
                            PlaybackMethod::HlsTranscode
                        }
                    );
                }
            }
        }
        let mut details = hdr_details();
        details.video_color_range_type = Some("dovi".into());
        assert!(!dolby_vision_supports_source(
            &playback_profile(&["hevc"]),
            &details
        ));
    }

    #[test]
    fn generic_dolby_flag_never_means_all_profiles_and_levels() {
        let mut profile = playback_profile(&["hevc"]);
        profile.supports_hdr = true;
        profile.supports_dolby_vision = true;
        let mut details = hdr_details();
        details.video_dovi_profile = Some(5);
        details.video_dovi_level = Some(6);
        assert_eq!(
            dolby_decision(&details, &profile).0,
            PlaybackMethod::HlsTranscode
        );
        details.video_dovi_level = None;
        assert!(!dolby_vision_supports_source(&profile, &details));
    }

    #[test]
    fn native_mkv_truehd_can_play_without_transcoding() {
        let mut profile = playback_profile(&["hevc"]);
        profile.supports_hdr = true;
        profile.supported_direct_play_containers = vec!["mkv".into()];
        profile.supported_audio_codecs[0].codec = "truehd".into();
        profile.supported_audio_codecs[0].max_channels = Some(8);
        let mut details = hdr_details();
        details.audio_tracks[0].codec = Some("truehd".into());
        details.audio_tracks[0].channels = Some(8);
        assert_eq!(
            dolby_decision(&details, &profile).0,
            PlaybackMethod::DirectFile
        );
        profile.max_width = Some(1920);
        assert_eq!(
            dolby_decision(&details, &profile).0,
            PlaybackMethod::HlsTranscode
        );
    }

    #[test]
    fn probed_matroska_with_dolby_vision_81_can_direct_play_its_hdr10_layer() {
        let mut profile = playback_profile(&["hevc"]);
        profile.supports_hdr = true;
        profile.supported_direct_play_containers = vec!["mkv".into()];
        profile.supported_video_codecs[0].profiles = vec!["main10".into()];
        profile.supported_video_codecs[0].max_level = Some("5.2".into());
        let mut details = hdr_details();
        details.container = Some("matroska".into());
        details.video_profile = Some("Main 10".into());
        details.video_level = Some("156".into());
        details.video_dovi_profile = Some(8);
        details.video_dovi_level = Some(6);
        details.video_dovi_bl_signal_compatibility_id = Some(1);
        assert_eq!(
            dolby_decision(&details, &profile).0,
            PlaybackMethod::DirectFile
        );

        profile.supports_hdr = false;
        assert_eq!(
            dolby_decision(&details, &profile).0,
            PlaybackMethod::HlsTranscode
        );
        profile.supports_hdr = true;
        for compatibility in [None, Some(0), Some(2), Some(4)] {
            details.video_dovi_bl_signal_compatibility_id = compatibility;
            assert_eq!(
                dolby_decision(&details, &profile).0,
                PlaybackMethod::HlsTranscode
            );
        }
    }

    #[test]
    fn alternate_audio_selection_remuxes_instead_of_playing_default_language() {
        let mut profile = playback_profile(&["h264"]);
        profile.supported_direct_play_containers = vec!["mp4".into()];
        let mut details = h264_sdr_details(24.0, 8);
        details.container = Some("mp4".into());
        let mut other = details.audio_tracks[0].clone();
        other.stream_index = 3;
        other.is_default = false;
        details.audio_tracks.push(other.clone());
        assert!(!is_direct_file_compatible(
            &source_record(),
            &details,
            &profile,
            Some(&other),
            false,
            u64::MAX
        ));
        assert!(is_hls_copy_video_compatible(&details, &profile));
        assert!(hls_copy_audio_supports_track(&profile, Some(&other)));
        profile.supports_native_audio_tracks = Some(true);
        profile.browser_family = "volt_avplayer".into();
        assert!(is_direct_file_compatible(
            &source_record(),
            &details,
            &profile,
            Some(&other),
            false,
            u64::MAX
        ));
        profile.browser_family = "volt_mpv".into();
        assert!(is_direct_file_compatible(
            &source_record(),
            &details,
            &profile,
            Some(&other),
            false,
            u64::MAX
        ));
    }

    #[test]
    fn hdr_capable_client_still_needs_tone_mapping_when_quality_forces_sdr_encode() {
        let mut profile = playback_profile(&["h264", "hevc"]);
        profile.supports_hdr = true;
        profile.max_width = Some(1920);
        let (method, summary) = dolby_decision(&hdr_details(), &profile);
        assert_eq!(method, PlaybackMethod::HlsTranscode);
        assert_eq!(
            summary.unwrap().video_tone_mapping.as_deref(),
            Some("hdr_to_sdr")
        );
    }

    #[test]
    fn exoplayer_direct_plays_bluray_dolby_vision_7_remux() {
        let mut profile = playback_profile(&["h264", "hevc", "av1", "vp9"]);
        profile.browser_family = "volt_exoplayer".into();
        profile.supported_direct_play_containers = ["mkv", "matroska", "webm", "mp4", "m4v", "mov"]
            .map(String::from)
            .to_vec();
        profile.supported_video_codecs[1].profiles = vec!["main".into(), "main10".into()];
        profile.supported_audio_codecs = ["aac", "ac3", "eac3", "dts", "truehd"]
            .map(|codec| PlaybackAudioCodecSupport {
                codec: codec.into(),
                max_channels: Some(if codec == "ac3" { 6 } else { 8 }),
                max_bitrate_bps: None,
                max_sample_rate_hz: None,
                max_bit_depth: None,
            })
            .to_vec();
        profile.supports_native_audio_tracks = Some(true);
        profile.supports_managed_hls = Some(false);
        profile.supports_hdr = true;
        profile.supports_dolby_vision = true;
        profile.supported_dolby_vision_profiles = [5, 8, 10]
            .map(
                |profile| volt_model::playback::model::PlaybackDolbyVisionSupport {
                    profile,
                    max_level: 9,
                },
            )
            .to_vec();
        profile.max_width = Some(3840);
        profile.max_height = Some(2160);
        profile.max_video_bit_depth = Some(10);
        profile.max_video_frame_rate_millifps = Some(120_000);
        let mut details = hdr_details();
        details.container = Some("matroska".into());
        details.video_profile = Some("Main 10".into());
        details.video_level = Some("153".into());
        details.video_bit_depth = None;
        details.video_dovi_profile = Some(7);
        details.video_dovi_level = Some(6);
        details.video_dovi_bl_signal_compatibility_id = Some(6);
        details.bitrate_bps = Some(61_237_036);
        details.audio_tracks[0].codec = Some("truehd".into());
        details.audio_tracks[0].channels = Some(8);
        details.audio_tracks[0].bitrate_bps = None;
        details.audio_tracks[0].bit_depth = Some(0);
        assert!(is_direct_file_compatible(
            &source_record(),
            &details,
            &profile,
            None,
            false,
            u64::MAX
        ));
        assert_eq!(
            dolby_decision(&details, &profile).0,
            PlaybackMethod::DirectFile
        );
    }
}
