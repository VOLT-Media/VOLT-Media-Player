use anyhow::{Context, Result};
use serde::Serialize;
use serde_json::{Value, json};
use volt_model::playback::model::{
    PlaybackAudioCodecSupport, PlaybackProfile, PlaybackVideoCodecSupport,
};

pub use crate::transport::delivery::absolute_url;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackStreamKind {
    DirectFile,
    Hls,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackStreamDescriptor {
    pub kind: PlaybackStreamKind,
    pub url: String,
    pub position_ms: u64,
    pub media_time_origin_ms: u64,
    pub client_start_offset_ms: u64,
}

pub fn flutter_native_playback_profile() -> PlaybackProfile {
    PlaybackProfile {
        browser_family: "flutter_native".to_string(),
        browser_version: None,
        supported_direct_play_containers: ["mp4", "m4v", "mov", "mkv", "webm", "avi"]
            .into_iter()
            .map(str::to_string)
            .collect(),
        supported_video_codecs: vec![
            PlaybackVideoCodecSupport {
                codec: "h264".to_string(),
                profiles: ["baseline", "main", "high"]
                    .into_iter()
                    .map(str::to_string)
                    .collect(),
                max_level: Some("5.2".to_string()),
            },
            PlaybackVideoCodecSupport {
                codec: "hevc".to_string(),
                profiles: ["main", "main10"].into_iter().map(str::to_string).collect(),
                max_level: Some("5.2".to_string()),
            },
            PlaybackVideoCodecSupport {
                codec: "av1".to_string(),
                profiles: vec!["main".to_string()],
                max_level: None,
            },
            PlaybackVideoCodecSupport {
                codec: "vp9".to_string(),
                profiles: ["profile0", "profile2"]
                    .into_iter()
                    .map(str::to_string)
                    .collect(),
                max_level: None,
            },
        ],
        supported_audio_codecs: vec![
            PlaybackAudioCodecSupport {
                codec: "aac".to_string(),
                max_channels: Some(8),
                max_bitrate_bps: None,
                max_sample_rate_hz: None,
                max_bit_depth: None,
            },
            PlaybackAudioCodecSupport {
                codec: "mp3".to_string(),
                max_channels: Some(2),
                max_bitrate_bps: None,
                max_sample_rate_hz: None,
                max_bit_depth: None,
            },
            PlaybackAudioCodecSupport {
                codec: "opus".to_string(),
                max_channels: Some(8),
                max_bitrate_bps: None,
                max_sample_rate_hz: None,
                max_bit_depth: None,
            },
            PlaybackAudioCodecSupport {
                codec: "vorbis".to_string(),
                max_channels: Some(8),
                max_bitrate_bps: None,
                max_sample_rate_hz: None,
                max_bit_depth: None,
            },
            PlaybackAudioCodecSupport {
                codec: "flac".to_string(),
                max_channels: Some(8),
                max_bitrate_bps: None,
                max_sample_rate_hz: None,
                max_bit_depth: None,
            },
            PlaybackAudioCodecSupport {
                codec: "ac3".to_string(),
                max_channels: Some(6),
                max_bitrate_bps: None,
                max_sample_rate_hz: None,
                max_bit_depth: None,
            },
            PlaybackAudioCodecSupport {
                codec: "eac3".to_string(),
                max_channels: Some(8),
                max_bitrate_bps: None,
                max_sample_rate_hz: None,
                max_bit_depth: None,
            },
            PlaybackAudioCodecSupport {
                codec: "truehd".to_string(),
                max_channels: Some(8),
                max_bitrate_bps: None,
                max_sample_rate_hz: None,
                max_bit_depth: None,
            },
        ],
        supports_native_hls: Some(true),
        supports_managed_hls: Some(false),
        supports_playback_rate: Some(true),
        supports_picture_in_picture: Some(true),
        supports_air_play: Some(false),
        supports_native_audio_tracks: Some(true),
        supports_text_subtitles: true,
        supports_image_subtitles: false,
        supports_hdr: true,
        supports_dolby_vision: false,
        supported_dolby_vision_profiles: Vec::new(),
        max_width: None,
        max_height: None,
        max_video_bit_depth: Some(12),
        max_video_frame_rate_millifps: Some(120_000),
        max_video_ref_frames: None,
        supports_interlaced_video: Some(false),
        supports_video_rotation: Some(true),
        supports_anamorphic_video: Some(false),
        max_bitrate_bps: None,
        bandwidth_hint_bps: None,
        supports_hls_fmp4: true,
    }
}

pub fn flutter_native_playback_profile_input() -> Value {
    playback_profile_input(&flutter_native_playback_profile())
}

pub fn playback_profile_input(profile: &PlaybackProfile) -> Value {
    let supported_video_codecs = profile
        .supported_video_codecs
        .iter()
        .map(|codec| {
            json!({
                "codec": codec.codec,
                "profiles": codec.profiles,
                "maxLevel": codec.max_level,
            })
        })
        .collect::<Vec<_>>();
    let supported_audio_codecs = profile
        .supported_audio_codecs
        .iter()
        .map(|codec| {
            json!({
                "codec": codec.codec,
                "maxChannels": codec.max_channels,
                "maxBitrateBps": codec.max_bitrate_bps,
                "maxSampleRateHz": codec.max_sample_rate_hz,
                "maxBitDepth": codec.max_bit_depth,
            })
        })
        .collect::<Vec<_>>();

    json!({
        "browserFamily": profile.browser_family,
        "browserVersion": profile.browser_version,
        "supportedDirectPlayContainers": profile.supported_direct_play_containers,
        "supportedVideoCodecs": supported_video_codecs,
        "supportedAudioCodecs": supported_audio_codecs,
        "supportsNativeHls": profile.supports_native_hls,
        "supportsManagedHls": profile.supports_managed_hls,
        "supportsPlaybackRate": profile.supports_playback_rate,
        "supportsPictureInPicture": profile.supports_picture_in_picture,
        "supportsAirPlay": profile.supports_air_play,
        "supportsNativeAudioTracks": profile.supports_native_audio_tracks,
        "supportsTextSubtitles": profile.supports_text_subtitles,
        "supportsImageSubtitles": profile.supports_image_subtitles,
        "supportsHdr": profile.supports_hdr,
        "supportsDolbyVision": profile.supports_dolby_vision,
        "supportedDolbyVisionProfiles": profile.supported_dolby_vision_profiles.iter()
            .map(|support| json!({"profile": support.profile, "maxLevel": support.max_level}))
            .collect::<Vec<_>>(),
        "maxWidth": profile.max_width,
        "maxHeight": profile.max_height,
        "maxVideoBitDepth": profile.max_video_bit_depth,
        "maxVideoFrameRateMillifps": profile.max_video_frame_rate_millifps,
        "maxVideoRefFrames": profile.max_video_ref_frames,
        "supportsInterlacedVideo": profile.supports_interlaced_video,
        "supportsVideoRotation": profile.supports_video_rotation,
        "supportsAnamorphicVideo": profile.supports_anamorphic_video,
        "maxBitrateBps": profile.max_bitrate_bps,
        "bandwidthHintBps": profile.bandwidth_hint_bps,
        "supportsHlsFmp4": profile.supports_hls_fmp4,
    })
}

pub fn resolve_watch_start_position_ms(
    requested_start_position_ms: Option<u64>,
    start_mode: &str,
    playable: &Value,
) -> u64 {
    if let Some(position_ms) = requested_start_position_ms {
        return position_ms;
    }
    if start_mode == "beginning" {
        return 0;
    }
    playable
        .pointer("/bookmark/positionMs")
        .and_then(Value::as_u64)
        .filter(|_| {
            playable
                .pointer("/bookmark/resumable")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        })
        .unwrap_or(0)
}

pub fn playback_stream_value(endpoint: &str, playback: &Value) -> Result<Value> {
    serde_json::to_value(playback_stream_descriptor(endpoint, playback)?)
        .context("failed to serialize playback stream descriptor")
}

pub fn playback_stream_descriptor(
    endpoint: &str,
    playback: &Value,
) -> Result<PlaybackStreamDescriptor> {
    let delivery = playback
        .get("delivery")
        .context("playback payload is missing delivery")?;
    let selected_method = playback
        .pointer("/session/selectedMethod")
        .and_then(Value::as_str)
        .unwrap_or("UNSUPPORTED");
    let file_url = delivery.get("fileUrl").and_then(Value::as_str);
    let variant_manifest_url = delivery.get("variantManifestUrl").and_then(Value::as_str);
    let master_manifest_url = delivery.get("masterManifestUrl").and_then(Value::as_str);
    let (kind, url) = if selected_method == "DIRECT_FILE" {
        (PlaybackStreamKind::DirectFile, file_url)
    } else {
        (
            PlaybackStreamKind::Hls,
            // Native decoders need the master CODECS / SUPPLEMENTAL-CODECS
            // declarations to select Dolby Vision and Dolby audio correctly.
            master_manifest_url.or(variant_manifest_url),
        )
    };
    let url = url
        .filter(|value| !value.is_empty())
        .context("playback payload does not include a playable stream URL")?;

    Ok(PlaybackStreamDescriptor {
        kind,
        url: absolute_url(endpoint, url),
        position_ms: playback
            .pointer("/lease/requestedPositionMs")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        media_time_origin_ms: playback
            .pointer("/lease/mediaTimeOriginMs")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        client_start_offset_ms: playback
            .get("clientStartOffsetMs")
            .and_then(Value::as_u64)
            .unwrap_or(0),
    })
}

pub fn absolutize_playback_payload(endpoint: &str, playback: Option<&mut Value>) {
    let Some(delivery) = playback.and_then(|playback| playback.get_mut("delivery")) else {
        return;
    };
    for key in ["fileUrl", "masterManifestUrl", "variantManifestUrl"] {
        if let Some(value) = delivery.get_mut(key)
            && let Some(url) = value.as_str()
            && !url.is_empty()
        {
            *value = Value::String(absolute_url(endpoint, url));
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{
        PlaybackStreamKind, absolute_url, flutter_native_playback_profile_input,
        playback_stream_descriptor, resolve_watch_start_position_ms,
    };

    #[test]
    fn absolute_url_keeps_full_urls() {
        assert_eq!(
            absolute_url("http://volt.local", "https://cdn.example/media.m3u8"),
            "https://cdn.example/media.m3u8"
        );
    }

    #[test]
    fn absolute_url_resolves_server_relative_urls() {
        assert_eq!(
            absolute_url("http://volt.local/", "/media/leases/123/file"),
            "http://volt.local/media/leases/123/file"
        );
    }

    #[test]
    fn playback_stream_prefers_direct_file_for_direct_sessions() {
        let stream = playback_stream_descriptor(
            "http://volt.local",
            &json!({
                "delivery": {
                    "fileUrl": "/media/leases/file/file",
                    "variantManifestUrl": "/media/leases/hls/variant.m3u8"
                },
                "session": { "selectedMethod": "DIRECT_FILE" },
                "lease": { "requestedPositionMs": 42, "mediaTimeOriginMs": 0 }
            }),
        )
        .expect("stream should resolve");

        assert_eq!(stream.kind, PlaybackStreamKind::DirectFile);
        assert_eq!(stream.url, "http://volt.local/media/leases/file/file");
        assert_eq!(stream.position_ms, 42);
    }

    #[test]
    fn playback_stream_uses_hls_for_transcoded_sessions() {
        let stream = playback_stream_descriptor(
            "http://volt.local",
            &json!({
                "delivery": {
                    "fileUrl": null,
                    "variantManifestUrl": "/media/leases/hls/variant.m3u8"
                },
                "session": { "selectedMethod": "HLS_TRANSCODE" },
                "lease": { "requestedPositionMs": 5000, "mediaTimeOriginMs": 5000 }
            }),
        )
        .expect("stream should resolve");

        assert_eq!(stream.kind, PlaybackStreamKind::Hls);
        assert_eq!(
            stream.url,
            "http://volt.local/media/leases/hls/variant.m3u8"
        );
    }

    #[test]
    fn native_hls_preserves_master_codec_declarations() {
        let stream = playback_stream_descriptor("http://volt.local", &json!({
            "delivery": {
                "masterManifestUrl": "/lease/master.m3u8",
                "variantManifestUrl": "/lease/variant.m3u8"
            },
            "session": { "selectedMethod": "HLS_REMUX" }
        })).expect("native master stream");
        assert_eq!(stream.url, "http://volt.local/lease/master.m3u8");
    }

    #[test]
    fn requested_start_position_overrides_resume_bookmark() {
        let playable = json!({
            "bookmark": {
                "positionMs": 12_000,
                "resumable": true
            }
        });

        assert_eq!(
            resolve_watch_start_position_ms(Some(3500), "resume", &playable),
            3500
        );
    }

    #[test]
    fn beginning_start_mode_ignores_resume_bookmark() {
        let playable = json!({
            "bookmark": {
                "positionMs": 12_000,
                "resumable": true
            }
        });

        assert_eq!(
            resolve_watch_start_position_ms(None, "beginning", &playable),
            0
        );
    }

    #[test]
    fn resume_start_mode_uses_resumable_bookmark() {
        let playable = json!({
            "bookmark": {
                "positionMs": 12_000,
                "resumable": true
            }
        });

        assert_eq!(
            resolve_watch_start_position_ms(None, "resume", &playable),
            12_000
        );
    }

    #[test]
    fn resume_start_mode_ignores_non_resumable_bookmark() {
        let playable = json!({
            "bookmark": {
                "positionMs": 12_000,
                "resumable": false
            }
        });

        assert_eq!(
            resolve_watch_start_position_ms(None, "resume", &playable),
            0
        );
    }

    #[test]
    fn flutter_native_profile_serializes_for_graphql_input() {
        let profile = flutter_native_playback_profile_input();

        assert_eq!(profile["browserFamily"], "flutter_native");
        assert!(profile["supportedDirectPlayContainers"].is_array());
        assert!(profile["supportedVideoCodecs"][0]["maxLevel"].is_string());
        assert!(profile["supportedAudioCodecs"][0]["maxChannels"].is_number());
        assert_eq!(profile["supportsInterlacedVideo"], false);
        assert_eq!(profile["supportsVideoRotation"], true);
        assert_eq!(profile["supportsAnamorphicVideo"], false);
        assert!(profile["maxVideoRefFrames"].is_null());
        assert_eq!(profile["supportsDolbyVision"], false);
        assert_eq!(profile["supportedDolbyVisionProfiles"], json!([]));
        for codec in ["ac3", "eac3", "truehd"] {
            assert!(
                profile["supportedAudioCodecs"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|support| support["codec"] == codec)
            );
        }
    }
}
