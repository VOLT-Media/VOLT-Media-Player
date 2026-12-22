//! A Chromecast on the network, and what it can play.

use std::net::SocketAddr;

use volt_model::playback::model::{
    PlaybackAudioCodecSupport, PlaybackProfile, PlaybackVideoCodecSupport,
};

use super::CHROMECAST_FAMILY;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CastDevice {
    /// Stable id from the device, or derived from the address for a manual entry.
    pub id: String,
    pub name: String,
    pub model: String,
    pub address: SocketAddr,
}

/// <https://developers.google.com/cast/docs/media>
struct Decoder {
    h264_level: &'static str,
    /// HEVC and HDR up to 4K60.
    ultra_hd: bool,
    max_height: u32,
}

impl CastDevice {
    fn decoder(&self) -> Decoder {
        let model = self.model.to_ascii_lowercase();
        if model.contains("google tv streamer") {
            Decoder { h264_level: "5.2", ultra_hd: true, max_height: 2160 }
        } else if model.contains("ultra") {
            Decoder { h264_level: "4.2", ultra_hd: true, max_height: 2160 }
        } else if model.contains("nest hub") || model.contains("home hub") {
            Decoder { h264_level: "4.1", ultra_hd: false, max_height: 720 }
        } else {
            // Every other device, including TVs with Chromecast built in and the
            // "Chromecast HD" / "Google TV" sticks whose 4K support can't be told
            // apart by name. 1080p H.264 plays on all of them.
            Decoder { h264_level: "4.1", ultra_hd: false, max_height: 1080 }
        }
    }

    /// What Volt may send this device without converting it. Deliberately
    /// conservative: a file outside it is converted, which always plays.
    pub fn playback_profile(&self) -> PlaybackProfile {
        let decoder = self.decoder();
        let video = |codec: &str, profiles: &[&str], level: &str| PlaybackVideoCodecSupport {
            codec: codec.into(),
            profiles: profiles.iter().map(|profile| profile.to_string()).collect(),
            max_level: Some(level.into()),
        };
        let mut supported_video_codecs = vec![video(
            "h264",
            &["constrained baseline", "baseline", "main", "high"],
            decoder.h264_level,
        )];
        if decoder.ultra_hd {
            supported_video_codecs.push(video("hevc", &["main", "main 10", "main10"], "5.1"));
        }
        PlaybackProfile {
            browser_family: CHROMECAST_FAMILY.into(),
            browser_version: None,
            supported_direct_play_containers: vec!["mp4".into(), "m4v".into()],
            supported_video_codecs,
            // Surround formats only play when the TV or soundbar behind the
            // Chromecast decodes them, which it does not report, so they become AAC.
            supported_audio_codecs: ["aac", "mp3"]
                .into_iter()
                .map(|codec| PlaybackAudioCodecSupport {
                    codec: codec.into(),
                    max_channels: Some(2),
                    max_bitrate_bps: None,
                    max_sample_rate_hz: Some(48_000),
                    max_bit_depth: None,
                })
                .collect(),
            // A finite playlist: the TV gets a duration and can seek on its own.
            supports_native_hls: Some(true),
            supports_managed_hls: Some(false),
            supports_playback_rate: Some(false),
            supports_picture_in_picture: Some(false),
            supports_air_play: Some(false),
            supports_native_audio_tracks: Some(false),
            supports_text_subtitles: true,
            supports_image_subtitles: false,
            supports_hdr: decoder.ultra_hd,
            supports_dolby_vision: false,
            supported_dolby_vision_profiles: Vec::new(),
            max_width: Some(decoder.max_height * 16 / 9),
            max_height: Some(decoder.max_height),
            max_video_bit_depth: Some(if decoder.ultra_hd { 10 } else { 8 }),
            max_video_frame_rate_millifps: Some(if decoder.max_height > 1080 {
                60_000
            } else {
                30_000
            }),
            max_video_ref_frames: None,
            supports_interlaced_video: Some(false),
            supports_video_rotation: Some(false),
            supports_anamorphic_video: Some(true),
            max_bitrate_bps: None,
            bandwidth_hint_bps: None,
            supports_hls_fmp4: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(model: &str) -> PlaybackProfile {
        CastDevice {
            id: "id".into(),
            name: "TV".into(),
            model: model.into(),
            address: "192.168.1.5:8009".parse().unwrap(),
        }
        .playback_profile()
    }

    #[test]
    fn only_known_4k_devices_are_offered_hevc() {
        for model in ["Chromecast Ultra", "Google TV Streamer"] {
            let profile = profile(model);
            assert!(profile.supported_video_codecs.iter().any(|c| c.codec == "hevc"));
            assert_eq!(profile.max_height, Some(2160));
        }
        for model in ["Chromecast", "Chromecast HD", "BRAVIA 4K", ""] {
            let profile = profile(model);
            assert!(profile.supported_video_codecs.iter().all(|c| c.codec == "h264"));
            assert_eq!((profile.max_width, profile.max_height), (Some(1920), Some(1080)));
        }
        assert_eq!(profile("Google Nest Hub").max_height, Some(720));
    }
}
