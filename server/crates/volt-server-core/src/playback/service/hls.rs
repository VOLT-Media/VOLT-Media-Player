use volt_model::library::{MediaAudioTrack, MediaSourceTechnicalDetails};
use volt_model::playback::model::{
    PlaybackDecision, PlaybackSubtitleTrackOption, PlaybackSubtitleTrackStatus,
    TranscodePlanSummary,
};

use crate::media_runtime::stream::{HlsOutputAudioMode, HlsOutputVideoCodec, HlsSourceVideo};

use super::HlsSubtitleRendition;

#[derive(Debug, Clone, Copy)]
pub(super) struct HlsManifestCodecSource<'a> {
    pub dovi_profile: Option<u32>,
    pub dovi_level: Option<u32>,
    pub video_codec: Option<&'a str>,
    pub video_profile: Option<&'a str>,
    pub video_level: Option<&'a str>,
    pub video_bit_depth: Option<u32>,
    pub audio_tracks_json: &'a str,
    pub selected_audio_track_index: Option<u32>,
}

pub(super) fn hls_source_video_from_details(
    details: &MediaSourceTechnicalDetails,
) -> Option<HlsSourceVideo> {
    if details.video_codec.is_none()
        && details.video_profile.is_none()
        && details.video_bit_depth.is_none()
        && details.video_color_range.is_none()
        && details.video_color_range_type.is_none()
        && details.video_color_transfer.is_none()
        && details.frame_rate.is_none()
        && details.video_is_interlaced.is_none()
        && details.video_rotation_degrees.is_none()
        && details.video_is_anamorphic.is_none()
    {
        return None;
    }
    Some(HlsSourceVideo {
        dovi_profile: details.video_dovi_profile,
        codec: details.video_codec.clone(),
        profile: details.video_profile.clone(),
        bit_depth: details.video_bit_depth,
        color_range: details.video_color_range.clone(),
        color_range_type: details.video_color_range_type.clone(),
        color_transfer: details.video_color_transfer.clone(),
        frame_rate_millihz: details.frame_rate.and_then(frame_rate_millihz),
        is_interlaced: details.video_is_interlaced,
        rotation_degrees: details.video_rotation_degrees,
        is_anamorphic: details.video_is_anamorphic,
    })
}

fn frame_rate_millihz(frame_rate: f64) -> Option<u32> {
    frame_rate
        .is_finite()
        .then_some((frame_rate * 1000.0).round() as u32)
        .filter(|frame_rate| *frame_rate > 0)
}

pub(super) fn hls_output_video_codec_from_decision_json(
    decision_json: &str,
) -> HlsOutputVideoCodec {
    serde_json::from_str::<PlaybackDecision>(decision_json)
        .ok()
        .and_then(|decision| decision.transcode_plan_summary)
        .and_then(|summary| {
            let video_mode = summary.video_mode.trim().trim_end_matches("_burn_in");
            HlsOutputVideoCodec::parse(video_mode)
        })
        .unwrap_or(HlsOutputVideoCodec::H264)
}

pub(super) fn hls_output_audio_mode_from_decision_json(decision_json: &str) -> HlsOutputAudioMode {
    serde_json::from_str::<PlaybackDecision>(decision_json)
        .ok()
        .and_then(|decision| decision.transcode_plan_summary)
        .and_then(|summary| HlsOutputAudioMode::parse(&summary.audio_mode))
        .unwrap_or(HlsOutputAudioMode::Aac)
}

pub(super) fn hls_tone_map_hdr_to_sdr_from_decision_json(decision_json: &str) -> bool {
    serde_json::from_str::<PlaybackDecision>(decision_json)
        .ok()
        .and_then(|decision| decision.transcode_plan_summary)
        .and_then(|summary| summary.video_tone_mapping)
        .is_some_and(|tone_mapping| tone_mapping.eq_ignore_ascii_case("hdr_to_sdr"))
}

pub(super) fn hls_target_video_ref_frames_from_decision_json(decision_json: &str) -> Option<u32> {
    serde_json::from_str::<PlaybackDecision>(decision_json)
        .ok()
        .and_then(|decision| decision.transcode_plan_summary)
        .and_then(|summary| summary.target_video_ref_frames)
        .filter(|ref_frames| *ref_frames > 0)
}

pub(super) fn hls_target_video_level_from_decision_json(decision_json: &str) -> Option<String> {
    serde_json::from_str::<PlaybackDecision>(decision_json)
        .ok()
        .and_then(|decision| decision.transcode_plan_summary)
        .and_then(|summary| summary.target_video_level)
        .map(|level| level.trim().to_string())
        .filter(|level| !level.is_empty())
}

pub(super) fn hls_target_video_width_from_decision_json(decision_json: &str) -> Option<u32> {
    serde_json::from_str::<PlaybackDecision>(decision_json)
        .ok()
        .and_then(|decision| decision.transcode_plan_summary)
        .and_then(|summary| summary.target_video_width)
        .filter(|width| *width > 0)
}

pub(super) fn hls_target_video_height_from_decision_json(decision_json: &str) -> Option<u32> {
    serde_json::from_str::<PlaybackDecision>(decision_json)
        .ok()
        .and_then(|decision| decision.transcode_plan_summary)
        .and_then(|summary| summary.target_video_height)
        .filter(|height| *height > 0)
}

pub(super) fn hls_manifest_dimensions_from_session(
    decision_json: &str,
    source_width: Option<u32>,
    source_height: Option<u32>,
) -> (Option<u32>, Option<u32>) {
    let summary = serde_json::from_str::<PlaybackDecision>(decision_json)
        .ok()
        .and_then(|decision| decision.transcode_plan_summary);
    let Some(summary) = summary.filter(|summary| summary.required) else {
        return (source_width, source_height);
    };
    match (
        summary.target_video_width.filter(|width| *width > 0),
        summary.target_video_height.filter(|height| *height > 0),
    ) {
        (Some(width), Some(height)) => (Some(width), Some(height)),
        _ => (source_width, source_height),
    }
}

pub(super) fn hls_target_video_bitrate_bps_from_decision_json(decision_json: &str) -> Option<u64> {
    serde_json::from_str::<PlaybackDecision>(decision_json)
        .ok()
        .and_then(|decision| decision.transcode_plan_summary)
        .and_then(|summary| summary.target_video_bitrate_bps)
        .filter(|bitrate_bps| *bitrate_bps > 0)
}

pub(super) fn hls_target_audio_bitrate_bps_from_decision_json(decision_json: &str) -> Option<u64> {
    serde_json::from_str::<PlaybackDecision>(decision_json)
        .ok()
        .and_then(|decision| decision.transcode_plan_summary)
        .and_then(|summary| summary.target_audio_bitrate_bps)
        .filter(|bitrate_bps| *bitrate_bps > 0)
}

pub(super) fn hls_target_audio_sample_rate_hz_from_decision_json(
    decision_json: &str,
) -> Option<u32> {
    serde_json::from_str::<PlaybackDecision>(decision_json)
        .ok()
        .and_then(|decision| decision.transcode_plan_summary)
        .and_then(|summary| summary.target_audio_sample_rate_hz)
        .filter(|sample_rate_hz| *sample_rate_hz > 0)
}

pub(super) fn hls_target_audio_channels_from_decision_json(decision_json: &str) -> Option<u32> {
    serde_json::from_str::<PlaybackDecision>(decision_json)
        .ok()
        .and_then(|decision| decision.transcode_plan_summary)
        .and_then(|summary| summary.target_audio_channels)
        .filter(|channels| *channels > 0)
}

pub(super) fn hls_manifest_codecs_from_session(
    decision_json: &str,
    source: HlsManifestCodecSource<'_>,
) -> Vec<String> {
    let summary = serde_json::from_str::<PlaybackDecision>(decision_json)
        .ok()
        .and_then(|decision| decision.transcode_plan_summary);
    let mut codecs = Vec::new();
    if let Some(video_codec) = hls_manifest_video_codec(summary.as_ref(), source) {
        codecs.push(video_codec);
    }
    if let Some(audio_codec) = hls_manifest_audio_codec(summary.as_ref(), source) {
        codecs.push(audio_codec);
    }
    codecs
}

pub(super) fn hls_manifest_bandwidth_bps_from_session(
    decision_json: &str,
    source_bitrate_bps: Option<u64>,
    source: HlsManifestCodecSource<'_>,
) -> Option<u64> {
    let summary = serde_json::from_str::<PlaybackDecision>(decision_json)
        .ok()
        .and_then(|decision| decision.transcode_plan_summary);
    let Some(summary) = summary.filter(|summary| summary.required) else {
        return source_bitrate_bps.filter(|bitrate_bps| *bitrate_bps > 0);
    };

    let video_bitrate_bps = summary
        .target_video_bitrate_bps
        .filter(|bitrate_bps| *bitrate_bps > 0);
    let audio_bitrate_bps =
        if HlsOutputAudioMode::parse(&summary.audio_mode) == Some(HlsOutputAudioMode::Aac) {
            summary
                .target_audio_bitrate_bps
                .filter(|bitrate_bps| *bitrate_bps > 0)
        } else {
            selected_manifest_audio_track(source).and_then(|track| track.bitrate_bps)
        };
    let total_bitrate_bps = video_bitrate_bps
        .unwrap_or_default()
        .saturating_add(audio_bitrate_bps.unwrap_or_default());

    (total_bitrate_bps > 0)
        .then_some(total_bitrate_bps)
        .or_else(|| source_bitrate_bps.filter(|bitrate_bps| *bitrate_bps > 0))
}

pub(super) fn hls_subtitle_renditions_from_session(
    decision_json: &str,
    selected_subtitle_track_index: Option<u32>,
) -> Vec<HlsSubtitleRendition> {
    let Ok(decision) = serde_json::from_str::<PlaybackDecision>(decision_json) else {
        return Vec::new();
    };
    let selected_subtitle_track_index =
        selected_subtitle_track_index.filter(|selected_stream_index| {
            decision.subtitle_tracks.iter().any(|track| {
                track.stream_index == *selected_stream_index
                    && hls_subtitle_track_is_rendition(track)
            })
        });

    decision
        .subtitle_tracks
        .iter()
        .filter(|track| hls_subtitle_track_is_rendition(track))
        .map(|track| HlsSubtitleRendition {
            stream_index: track.stream_index,
            name: subtitle_rendition_name(track),
            language: subtitle_rendition_language(track),
            is_default: selected_subtitle_track_index
                .map(|selected_stream_index| selected_stream_index == track.stream_index)
                .unwrap_or(track.is_default),
            is_forced: track.is_forced,
            is_sdh: track.is_sdh,
        })
        .collect()
}

fn hls_subtitle_track_is_rendition(track: &PlaybackSubtitleTrackOption) -> bool {
    track.status == PlaybackSubtitleTrackStatus::Ready && !track.requires_transcode
}

fn subtitle_rendition_name(track: &PlaybackSubtitleTrackOption) -> String {
    trimmed_non_empty(track.title.as_deref())
        .or_else(|| trimmed_non_empty(track.language.as_deref()))
        .map(str::to_string)
        .unwrap_or_else(|| format!("Subtitle {}", track.stream_index))
}

fn subtitle_rendition_language(track: &PlaybackSubtitleTrackOption) -> String {
    trimmed_non_empty(track.language.as_deref())
        .map(str::to_string)
        .unwrap_or_else(|| "Unknown".to_string())
}

fn trimmed_non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn hls_manifest_video_codec(
    summary: Option<&TranscodePlanSummary>,
    source: HlsManifestCodecSource<'_>,
) -> Option<String> {
    // Profile 5 has no HDR10-compatible base layer. Advertising it as plain
    // HEVC can select the wrong decoder and produce green/purple pictures.
    if !summary.is_some_and(|summary| summary.required) && source.dovi_profile == Some(5) {
        return source.dovi_level.map(|level| format!("dvh1.05.{level:02}"));
    }
    let (codec, profile, level, bit_depth) = match summary {
        Some(summary) if summary.required => {
            let video_mode = summary.video_mode.trim().trim_end_matches("_burn_in");
            let codec = HlsOutputVideoCodec::parse(video_mode)?;
            (
                codec.as_str(),
                transcode_video_profile(codec),
                transcode_video_level(codec, summary.target_video_level.as_deref()),
                Some(8),
            )
        }
        _ => (
            normalize_codec_name(source.video_codec?)?,
            source.video_profile,
            source.video_level.and_then(parse_manifest_video_level),
            source.video_bit_depth,
        ),
    };

    match codec {
        "h264" => h264_codec_string(profile, level?),
        "hevc" => h265_codec_string(profile, level?),
        "av1" => av1_codec_string(profile, level?, bit_depth),
        _ => None,
    }
}

fn hls_manifest_audio_codec(
    summary: Option<&TranscodePlanSummary>,
    source: HlsManifestCodecSource<'_>,
) -> Option<String> {
    if summary
        .is_some_and(|summary| summary.required && summary.audio_mode.eq_ignore_ascii_case("aac"))
    {
        return Some("mp4a.40.2".to_string());
    }

    let track = selected_manifest_audio_track(source)?;
    audio_codec_string(track.codec.as_deref(), track.profile.as_deref())
}

fn selected_manifest_audio_track(source: HlsManifestCodecSource<'_>) -> Option<MediaAudioTrack> {
    let mut tracks = serde_json::from_str::<Vec<MediaAudioTrack>>(source.audio_tracks_json).ok()?;
    if let Some(index) = source.selected_audio_track_index
        && let Some(position) = tracks.iter().position(|track| track.stream_index == index)
    {
        return Some(tracks.swap_remove(position));
    }
    if let Some(position) = tracks.iter().position(|track| track.is_default) {
        return Some(tracks.swap_remove(position));
    }
    tracks.into_iter().next()
}

fn normalize_codec_name(codec: &str) -> Option<&'static str> {
    match codec.trim().to_ascii_lowercase().as_str() {
        "h264" | "avc" | "avc1" => Some("h264"),
        "hevc" | "h265" | "hvc1" | "hev1" => Some("hevc"),
        "av1" | "av01" => Some("av1"),
        _ => None,
    }
}

fn transcode_video_profile(codec: HlsOutputVideoCodec) -> Option<&'static str> {
    match codec {
        HlsOutputVideoCodec::H264 => Some("high"),
        HlsOutputVideoCodec::Hevc | HlsOutputVideoCodec::Av1 => Some("main"),
    }
}

fn transcode_video_level(codec: HlsOutputVideoCodec, level: Option<&str>) -> Option<u32> {
    level
        .and_then(parse_manifest_video_level)
        .or_else(|| match codec {
            HlsOutputVideoCodec::H264 => Some(41),
            HlsOutputVideoCodec::Hevc => Some(120),
            HlsOutputVideoCodec::Av1 => Some(19),
        })
}

fn parse_manifest_video_level(level: &str) -> Option<u32> {
    let trimmed = level.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some((major, minor)) = trimmed.split_once('.') {
        let major = major.trim().parse::<u32>().ok()?;
        let minor = minor.trim().parse::<u32>().ok()?;
        return Some(major.saturating_mul(10).saturating_add(minor));
    }
    trimmed.parse::<u32>().ok()
}

fn h264_codec_string(profile: Option<&str>, level: u32) -> Option<String> {
    let profile_prefix = match profile
        .map(|profile| profile.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("high") => "6400",
        Some("main") => "4D40",
        Some("baseline") => "42E0",
        _ => "4240",
    };
    Some(format!("avc1.{profile_prefix}{:02X}", level.min(255)))
}

fn h265_codec_string(profile: Option<&str>, level: u32) -> Option<String> {
    let profile_part = match profile
        .map(|profile| profile.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("main10") | Some("main 10") => "2.4",
        _ => "1.4",
    };
    Some(format!("hvc1.{profile_part}.L{level}.B0"))
}

fn av1_codec_string(profile: Option<&str>, level: u32, bit_depth: Option<u32>) -> Option<String> {
    let profile_part = match profile
        .map(|profile| profile.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("high") => "1",
        Some("professional") => "2",
        _ => "0",
    };
    let level = if (1..=31).contains(&level) { level } else { 19 };
    let bit_depth = match bit_depth {
        Some(10) => 10,
        Some(12) => 12,
        _ => 8,
    };
    Some(format!("av01.{profile_part}.{level:02}M.{bit_depth:02}"))
}

fn audio_codec_string(codec: Option<&str>, profile: Option<&str>) -> Option<String> {
    match codec?.trim().to_ascii_lowercase().as_str() {
        "aac" => Some(aac_codec_string(profile)),
        "mp3" => Some("mp4a.40.34".to_string()),
        "ac3" | "ac-3" => Some("ac-3".to_string()),
        "eac3" | "eac-3" | "ec-3" => Some("ec-3".to_string()),
        "flac" => Some("fLaC".to_string()),
        "alac" => Some("alac".to_string()),
        "opus" => Some("Opus".to_string()),
        "truehd" => Some("mlpa".to_string()),
        "dts" | "dca" => Some(dts_codec_string(profile)),
        _ => None,
    }
}

fn aac_codec_string(profile: Option<&str>) -> String {
    if profile.is_some_and(|profile| profile.eq_ignore_ascii_case("HE-AAC")) {
        "mp4a.40.5".to_string()
    } else {
        "mp4a.40.2".to_string()
    }
}

fn dts_codec_string(profile: Option<&str>) -> String {
    match profile
        .map(|profile| profile.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("dts-hd hra")
        | Some("dts-hd ma")
        | Some("dts-hd ma + dts:x")
        | Some("dts-hd ma + dts:x imax") => "dtsh",
        Some("dts express") => "dtse",
        _ => "dtsc",
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use volt_model::identity::ids::PlaybackDecisionId;
    use volt_model::library::{MediaSourceTechnicalDetails, SubtitleDeliveryKind};
    use volt_model::playback::model::{
        PlaybackMethod, PlaybackSubtitleRenderMode, PlaybackSubtitleTrackOption,
        PlaybackSubtitleTrackStatus, PlaybackTrackSwitchPolicy,
    };

    use super::*;

    #[test]
    fn dolby_vision_5_manifest_advertises_dolby_not_plain_hevc() {
        let source = HlsManifestCodecSource {
            dovi_profile: Some(5),
            dovi_level: Some(6),
            video_codec: Some("hevc"),
            video_profile: Some("main10"),
            video_level: Some("153"),
            video_bit_depth: Some(10),
            audio_tracks_json: r#"[{"stream_index":1,"codec":"eac3","profile":"Dolby Digital Plus + Dolby Atmos","language":null,"channels":6,"channel_layout":"5.1","is_default":true,"title":null}]"#,
            selected_audio_track_index: Some(1),
        };
        assert_eq!(
            hls_manifest_codecs_from_session("{}", source),
            vec!["dvh1.05.06", "ec-3"]
        );
        assert_eq!(
            hls_manifest_codecs_from_session(
                "{}",
                HlsManifestCodecSource {
                    dovi_profile: Some(8),
                    ..source
                }
            ),
            vec!["hvc1.2.4.L153.B0", "ec-3"]
        );
    }

    #[test]
    fn hls_subtitle_renditions_should_filter_ready_tracks_and_mark_selected_default() {
        let decision_json = serde_json::to_string(&PlaybackDecision {
            id: PlaybackDecisionId("playback-decision-test".to_string()),
            media_id: "movie-test".to_string(),
            recommended_method: PlaybackMethod::HlsRemux,
            candidate_methods: vec![PlaybackMethod::HlsRemux],
            audio_track_switch_policy: PlaybackTrackSwitchPolicy::RestartPlayback,
            reason_codes: Vec::new(),
            media_source: None,
            audio_tracks: Vec::new(),
            subtitle_tracks: vec![
                subtitle_track(2, Some("English"), Some("eng"), true, false, false, false),
                subtitle_track(
                    5,
                    Some("Spanish Forced"),
                    Some("spa"),
                    false,
                    true,
                    false,
                    false,
                ),
                subtitle_track(8, Some("Pending"), Some("fre"), false, false, true, false),
                subtitle_track(9, Some("Image"), Some("jpn"), false, false, false, true),
            ],
            transcode_plan_summary: None,
        })
        .expect("decision should serialize");

        let renditions = hls_subtitle_renditions_from_session(&decision_json, Some(5));

        assert_eq!(
            renditions,
            vec![
                HlsSubtitleRendition {
                    stream_index: 2,
                    name: "English".to_string(),
                    language: "eng".to_string(),
                    is_default: false,
                    is_forced: false,
                    is_sdh: false,
                },
                HlsSubtitleRendition {
                    stream_index: 5,
                    name: "Spanish Forced".to_string(),
                    language: "spa".to_string(),
                    is_default: true,
                    is_forced: true,
                    is_sdh: false,
                },
            ]
        );
    }

    #[test]
    fn hls_source_video_from_details_should_preserve_source_profile() {
        let source_video = hls_source_video_from_details(&MediaSourceTechnicalDetails {
            duration_ms: Some(90_000),
            container: Some("matroska".to_string()),
            video_codec: Some("h264".to_string()),
            video_profile: Some("baseline".to_string()),
            video_level: Some("3.1".to_string()),
            video_bit_depth: Some(8),
            video_ref_frames: Some(2),
            video_is_interlaced: Some(false),
            video_rotation_degrees: None,
            video_sample_aspect_ratio: None,
            video_display_aspect_ratio: None,
            video_is_anamorphic: Some(false),
            video_chroma_subsampling: None,
            video_color_range: Some("sdr".to_string()),
            video_color_range_type: Some("sdr".to_string()),
            video_color_space: Some("bt709".to_string()),
            video_color_transfer: Some("bt709".to_string()),
            video_color_primaries: Some("bt709".to_string()),
            video_dovi_profile: None,
            video_dovi_level: None,
            video_dovi_bl_signal_compatibility_id: None,
            width: Some(1280),
            height: Some(720),
            frame_rate: Some(23.976),
            bitrate_bps: Some(4_000_000),
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            attachment_tracks: Vec::new(),
            chapters: Vec::new(),
        })
        .expect("video details should produce HLS source video");

        assert_eq!(source_video.profile.as_deref(), Some("baseline"));
    }

    #[test]
    fn hls_manifest_codecs_should_format_remux_source_codecs() {
        let codecs = hls_manifest_codecs_from_session(
            "{}",
            HlsManifestCodecSource {
                dovi_profile: None,
                dovi_level: None,
                video_codec: Some("h264"),
                video_profile: Some("high"),
                video_level: Some("4.1"),
                video_bit_depth: Some(8),
                audio_tracks_json: r#"[{"stream_index":1,"codec":"aac","language":null,"channels":2,"channel_layout":"stereo","is_default":true,"title":null}]"#,
                selected_audio_track_index: None,
            },
        );

        assert_eq!(codecs, vec!["avc1.640029", "mp4a.40.2"]);

        let codecs = hls_manifest_codecs_from_session(
            "{}",
            HlsManifestCodecSource {
                dovi_profile: None,
                dovi_level: None,
                video_codec: Some("h264"),
                video_profile: Some("high"),
                video_level: Some("4.1"),
                video_bit_depth: Some(8),
                audio_tracks_json: r#"[{"stream_index":1,"codec":"aac","profile":"HE-AAC","language":null,"channels":2,"channel_layout":"stereo","is_default":true,"title":null}]"#,
                selected_audio_track_index: None,
            },
        );
        assert_eq!(codecs, vec!["avc1.640029", "mp4a.40.5"]);

        let codecs = hls_manifest_codecs_from_session(
            "{}",
            HlsManifestCodecSource {
                dovi_profile: None,
                dovi_level: None,
                video_codec: Some("h264"),
                video_profile: Some("high"),
                video_level: Some("4.1"),
                video_bit_depth: Some(8),
                audio_tracks_json: r#"[{"stream_index":1,"codec":"dts","profile":"DTS-HD MA","language":null,"channels":6,"channel_layout":"5.1","is_default":true,"title":null}]"#,
                selected_audio_track_index: None,
            },
        );
        assert_eq!(codecs, vec!["avc1.640029", "dtsh"]);
    }

    #[test]
    fn hls_manifest_codecs_should_format_transcode_summary_codecs() {
        let decision_json = serde_json::to_string(&PlaybackDecision {
            id: PlaybackDecisionId("playback-decision-test".to_string()),
            media_id: "movie-test".to_string(),
            recommended_method: PlaybackMethod::HlsTranscode,
            candidate_methods: vec![PlaybackMethod::HlsTranscode],
            audio_track_switch_policy: PlaybackTrackSwitchPolicy::RestartPlayback,
            reason_codes: Vec::new(),
            media_source: None,
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            transcode_plan_summary: Some(TranscodePlanSummary {
                required: true,
                video_mode: "hevc_burn_in".to_string(),
                video_tone_mapping: None,
                target_video_ref_frames: None,
                target_video_level: Some("120".to_string()),
                target_video_width: None,
                target_video_height: None,
                target_video_bitrate_bps: None,
                target_audio_bitrate_bps: None,
                target_audio_sample_rate_hz: None,
                target_audio_channels: None,
                audio_mode: "aac".to_string(),
            }),
        })
        .expect("decision should serialize");

        let codecs = hls_manifest_codecs_from_session(
            &decision_json,
            HlsManifestCodecSource {
                dovi_profile: None,
                dovi_level: None,
                video_codec: Some("h264"),
                video_profile: Some("high"),
                video_level: Some("4.1"),
                video_bit_depth: Some(8),
                audio_tracks_json: "[]",
                selected_audio_track_index: None,
            },
        );

        assert_eq!(codecs, vec!["hvc1.1.4.L120.B0", "mp4a.40.2"]);
    }

    #[test]
    fn hls_manifest_bandwidth_should_use_source_bitrate_for_remux() {
        let bandwidth_bps = hls_manifest_bandwidth_bps_from_session(
            "{}",
            Some(8_500_000),
            HlsManifestCodecSource {
                dovi_profile: None,
                dovi_level: None,
                video_codec: Some("h264"),
                video_profile: Some("high"),
                video_level: Some("4.1"),
                video_bit_depth: Some(8),
                audio_tracks_json: "[]",
                selected_audio_track_index: None,
            },
        );

        assert_eq!(bandwidth_bps, Some(8_500_000));
    }

    #[test]
    fn hls_manifest_bandwidth_should_sum_transcode_video_and_aac_targets() {
        let decision_json = transcode_decision_json("h264", "aac", Some(4_000_000), Some(256_000));
        let bandwidth_bps = hls_manifest_bandwidth_bps_from_session(
            &decision_json,
            Some(8_500_000),
            HlsManifestCodecSource {
                dovi_profile: None,
                dovi_level: None,
                video_codec: Some("h264"),
                video_profile: Some("high"),
                video_level: Some("4.1"),
                video_bit_depth: Some(8),
                audio_tracks_json: "[]",
                selected_audio_track_index: None,
            },
        );

        assert_eq!(bandwidth_bps, Some(4_256_000));
    }

    #[test]
    fn hls_manifest_bandwidth_should_sum_transcode_video_and_copied_audio() {
        let decision_json = transcode_decision_json("h264", "copy", Some(4_000_000), None);
        let bandwidth_bps = hls_manifest_bandwidth_bps_from_session(
            &decision_json,
            Some(8_500_000),
            HlsManifestCodecSource {
                dovi_profile: None,
                dovi_level: None,
                video_codec: Some("h264"),
                video_profile: Some("high"),
                video_level: Some("4.1"),
                video_bit_depth: Some(8),
                audio_tracks_json: r#"[{"stream_index":1,"codec":"aac","language":null,"channels":2,"bitrate_bps":192000,"channel_layout":"stereo","is_default":true,"title":null}]"#,
                selected_audio_track_index: None,
            },
        );

        assert_eq!(bandwidth_bps, Some(4_192_000));
    }

    #[test]
    fn hls_manifest_dimensions_should_use_source_dimensions_for_remux() {
        let dimensions = hls_manifest_dimensions_from_session("{}", Some(3840), Some(2160));

        assert_eq!(dimensions, (Some(3840), Some(2160)));
    }

    #[test]
    fn hls_manifest_dimensions_should_use_target_dimensions_for_transcode() {
        let decision_json = transcode_decision_json_with_dimensions(
            "h264",
            "aac",
            Some(4_000_000),
            Some(256_000),
            Some(1920),
            Some(1080),
        );
        let dimensions =
            hls_manifest_dimensions_from_session(&decision_json, Some(3840), Some(2160));

        assert_eq!(dimensions, (Some(1920), Some(1080)));
    }

    #[test]
    fn hls_manifest_dimensions_should_fall_back_to_source_when_target_dimensions_incomplete() {
        let decision_json = transcode_decision_json_with_dimensions(
            "h264",
            "aac",
            Some(4_000_000),
            Some(256_000),
            Some(1920),
            None,
        );
        let dimensions =
            hls_manifest_dimensions_from_session(&decision_json, Some(3840), Some(2160));

        assert_eq!(dimensions, (Some(3840), Some(2160)));
    }

    fn transcode_decision_json(
        video_mode: &str,
        audio_mode: &str,
        target_video_bitrate_bps: Option<u64>,
        target_audio_bitrate_bps: Option<u64>,
    ) -> String {
        transcode_decision_json_with_dimensions(
            video_mode,
            audio_mode,
            target_video_bitrate_bps,
            target_audio_bitrate_bps,
            None,
            None,
        )
    }

    fn transcode_decision_json_with_dimensions(
        video_mode: &str,
        audio_mode: &str,
        target_video_bitrate_bps: Option<u64>,
        target_audio_bitrate_bps: Option<u64>,
        target_video_width: Option<u32>,
        target_video_height: Option<u32>,
    ) -> String {
        serde_json::to_string(&PlaybackDecision {
            id: PlaybackDecisionId("playback-decision-test".to_string()),
            media_id: "movie-test".to_string(),
            recommended_method: PlaybackMethod::HlsTranscode,
            candidate_methods: vec![PlaybackMethod::HlsTranscode],
            audio_track_switch_policy: PlaybackTrackSwitchPolicy::RestartPlayback,
            reason_codes: Vec::new(),
            media_source: None,
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            transcode_plan_summary: Some(TranscodePlanSummary {
                required: true,
                video_mode: video_mode.to_string(),
                video_tone_mapping: None,
                target_video_ref_frames: None,
                target_video_level: None,
                target_video_width,
                target_video_height,
                target_video_bitrate_bps,
                target_audio_bitrate_bps,
                target_audio_sample_rate_hz: None,
                target_audio_channels: None,
                audio_mode: audio_mode.to_string(),
            }),
        })
        .expect("decision should serialize")
    }

    fn subtitle_track(
        stream_index: u32,
        title: Option<&str>,
        language: Option<&str>,
        is_default: bool,
        is_forced: bool,
        pending: bool,
        requires_transcode: bool,
    ) -> PlaybackSubtitleTrackOption {
        PlaybackSubtitleTrackOption {
            stream_index,
            codec: Some("subrip".to_string()),
            language: language.map(str::to_string),
            is_default,
            is_forced,
            is_sdh: false,
            title: title.map(str::to_string),
            delivery_kind: SubtitleDeliveryKind::EmbeddedText,
            status: if pending {
                PlaybackSubtitleTrackStatus::Pending
            } else {
                PlaybackSubtitleTrackStatus::Ready
            },
            requires_transcode,
            render_mode: if requires_transcode {
                PlaybackSubtitleRenderMode::BurnIn
            } else {
                PlaybackSubtitleRenderMode::NativeText
            },
            switch_policy: PlaybackTrackSwitchPolicy::RestartPlayback,
            delivery_url: None,
        }
    }
}
