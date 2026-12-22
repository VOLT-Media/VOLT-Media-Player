//! What a Jellyfin app says it can play. Apps send this with each playback request, and
//! the server's answer decides between the original file and a converted stream.

use serde::Deserialize;
use volt_model::playback::model::{
    PlaybackAudioCodecSupport, PlaybackProfile, PlaybackVideoCodecSupport,
};

/// Only the parts that affect how a video is delivered. The rest is ignored.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub(super) struct ClientDeviceProfile {
    #[serde(rename = "MaxStreamingBitrate", alias = "maxStreamingBitrate")]
    pub(super) max_streaming_bitrate: Option<i64>,
    #[serde(rename = "DirectPlayProfiles", alias = "directPlayProfiles")]
    direct_play_profiles: Option<Vec<DirectPlayProfile>>,
    #[serde(rename = "CodecProfiles", alias = "codecProfiles")]
    codec_profiles: Option<Vec<CodecProfile>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
struct DirectPlayProfile {
    #[serde(rename = "Container", alias = "container")]
    container: Option<String>,
    #[serde(rename = "Type", alias = "type")]
    kind: Option<String>,
    #[serde(rename = "VideoCodec", alias = "videoCodec")]
    video_codec: Option<String>,
    #[serde(rename = "AudioCodec", alias = "audioCodec")]
    audio_codec: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
struct CodecProfile {
    #[serde(rename = "Type", alias = "type")]
    kind: Option<String>,
    #[serde(rename = "Codec", alias = "codec")]
    codec: Option<String>,
    #[serde(rename = "Container", alias = "container")]
    container: Option<String>,
    #[serde(rename = "Conditions", alias = "conditions")]
    conditions: Option<Vec<ProfileCondition>>,
    #[serde(rename = "ApplyConditions", alias = "applyConditions")]
    apply_conditions: Option<Vec<ProfileCondition>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
struct ProfileCondition {
    #[serde(rename = "Condition", alias = "condition")]
    condition: Option<String>,
    #[serde(rename = "Property", alias = "property")]
    property: Option<String>,
    #[serde(rename = "Value", alias = "value")]
    value: Option<String>,
}

impl ClientDeviceProfile {
    /// Narrows a permissive profile to what the app supports. An app that lists no video
    /// formats keeps the permissive one.
    pub(super) fn apply(&self, profile: &mut PlaybackProfile) {
        let direct = self
            .direct_play_profiles
            .iter()
            .flatten()
            .filter(|direct| is_kind(direct.kind.as_deref(), "video"))
            .collect::<Vec<_>>();
        if direct.is_empty() {
            return;
        }

        if let Some(containers) = named_everywhere(direct.iter().map(|direct| &direct.container)) {
            profile
                .supported_direct_play_containers
                .retain(|container| containers.iter().any(|name| same_format(name, container)));
        }
        if let Some(codecs) = named_everywhere(direct.iter().map(|direct| &direct.video_codec)) {
            profile
                .supported_video_codecs
                .retain(|support| codecs.iter().any(|name| same_format(name, &support.codec)));
        }
        if let Some(codecs) = named_everywhere(direct.iter().map(|direct| &direct.audio_codec)) {
            // Formats such as DTS and TrueHD play only where the app names them.
            let limits = profile
                .supported_audio_codecs
                .first()
                .map(|support| support.max_channels);
            if let Some(max_channels) = limits {
                profile.supported_audio_codecs = codecs
                    .iter()
                    .map(|codec| audio_support(codec, max_channels))
                    .collect();
            }
        }
        self.apply_limits(profile);
    }

    fn apply_limits(&self, profile: &mut PlaybackProfile) {
        for limits in self.codec_profiles.iter().flatten() {
            // Limits for one container or for some streams only cannot be expressed here,
            // and applying them everywhere would convert files that play as they are.
            if limits
                .container
                .as_deref()
                .is_some_and(|name| !name.is_empty())
                || limits
                    .apply_conditions
                    .as_ref()
                    .is_some_and(|conditions| !conditions.is_empty())
            {
                continue;
            }
            let codecs = names(limits.codec.as_deref());
            let conditions = limits.conditions.iter().flatten();
            match limits
                .kind
                .as_deref()
                .map(str::to_ascii_lowercase)
                .as_deref()
            {
                Some("video") => {
                    for condition in conditions {
                        apply_video_limit(profile, &codecs, condition);
                    }
                }
                Some("videoaudio") => {
                    for condition in conditions {
                        apply_audio_limit(profile, &codecs, condition);
                    }
                }
                _ => {}
            }
        }
    }
}

fn apply_video_limit(
    profile: &mut PlaybackProfile,
    codecs: &[String],
    condition: &ProfileCondition,
) {
    let applies = |support: &PlaybackVideoCodecSupport| {
        codecs.is_empty()
            || codecs
                .iter()
                .any(|codec| same_format(codec, &support.codec))
    };
    match condition.property_name().as_str() {
        "videoprofile" => {
            if let Some(allowed) = condition.allowed_values() {
                for support in &mut profile.supported_video_codecs {
                    if applies(support) {
                        support.profiles.clone_from(&allowed);
                    }
                }
            }
        }
        // Each codec has its own rule, and HDR video needs it from HEVC, AV1 or VP9.
        "videorangetype" => {
            if let Some(allowed) = condition.allowed_values()
                && !allowed.iter().any(|range| range != "sdr")
                && !codecs.iter().any(|codec| same_format(codec, "h264"))
            {
                profile.supports_hdr = false;
                profile.supports_dolby_vision = false;
            }
        }
        "videolevel" => {
            if let Some(level) = condition.maximum() {
                for support in &mut profile.supported_video_codecs {
                    if applies(support) {
                        support.max_level = Some(level.to_string());
                    }
                }
            }
        }
        // The remaining limits cover the whole stream, so they only hold when they are
        // set for every codec.
        "width" if codecs.is_empty() => lower(&mut profile.max_width, condition.maximum()),
        "height" if codecs.is_empty() => lower(&mut profile.max_height, condition.maximum()),
        "videobitdepth" if codecs.is_empty() => {
            lower(&mut profile.max_video_bit_depth, condition.maximum());
        }
        _ => {}
    }
}

fn apply_audio_limit(
    profile: &mut PlaybackProfile,
    codecs: &[String],
    condition: &ProfileCondition,
) {
    let maximum = condition.maximum();
    for support in &mut profile.supported_audio_codecs {
        if !codecs.is_empty()
            && !codecs
                .iter()
                .any(|codec| same_format(codec, &support.codec))
        {
            continue;
        }
        match condition.property_name().as_str() {
            "audiochannels" => lower(&mut support.max_channels, maximum),
            "audiosamplerate" => lower(&mut support.max_sample_rate_hz, maximum),
            "audiobitdepth" => lower(&mut support.max_bit_depth, maximum),
            _ => {}
        }
    }
}

impl ProfileCondition {
    fn property_name(&self) -> String {
        self.property
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase()
    }

    fn is(&self, condition: &str) -> bool {
        self.condition
            .as_deref()
            .is_some_and(|value| value.eq_ignore_ascii_case(condition))
    }

    fn maximum(&self) -> Option<u32> {
        self.is("LessThanEqual")
            .then(|| self.value.as_deref()?.trim().parse().ok())
            .flatten()
    }

    fn allowed_values(&self) -> Option<Vec<String>> {
        if !self.is("EqualsAny") && !self.is("Equals") {
            return None;
        }
        let values = self
            .value
            .as_deref()?
            .split('|')
            .map(|value| value.trim().to_ascii_lowercase())
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>();
        (!values.is_empty()).then_some(values)
    }
}

fn lower(limit: &mut Option<u32>, maximum: Option<u32>) {
    if let Some(maximum) = maximum {
        *limit = Some(limit.map_or(maximum, |limit| limit.min(maximum)));
    }
}

fn audio_support(codec: &str, max_channels: Option<u32>) -> PlaybackAudioCodecSupport {
    PlaybackAudioCodecSupport {
        codec: codec.to_string(),
        max_channels,
        max_bitrate_bps: None,
        max_sample_rate_hz: None,
        max_bit_depth: None,
    }
}

fn is_kind(kind: Option<&str>, expected: &str) -> bool {
    kind.is_some_and(|kind| kind.eq_ignore_ascii_case(expected))
}

/// Every name listed across the entries, or `None` when an entry leaves the list out,
/// which means it accepts anything.
fn named_everywhere<'a>(lists: impl Iterator<Item = &'a Option<String>>) -> Option<Vec<String>> {
    let mut all = Vec::new();
    for list in lists {
        let listed = names(list.as_deref());
        if listed.is_empty() {
            return None;
        }
        for name in listed {
            if !all.contains(&name) {
                all.push(name);
            }
        }
    }
    Some(all)
}

fn names(list: Option<&str>) -> Vec<String> {
    list.unwrap_or_default()
        .split(',')
        .map(|name| name.trim().to_ascii_lowercase())
        .filter(|name| !name.is_empty())
        .collect()
}

fn same_format(left: &str, right: &str) -> bool {
    canonical(left) == canonical(right)
}

fn canonical(name: &str) -> &str {
    match name {
        "matroska" => "mkv",
        "m4v" => "mp4",
        "h265" | "hev1" | "hvc1" => "hevc",
        "avc" | "avc1" => "h264",
        "av01" => "av1",
        name => name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn permissive() -> PlaybackProfile {
        super::super::playback_profile(&super::super::EffectivePlaybackInfo {
            enable_direct_play: true,
            enable_direct_stream: true,
            enable_transcoding: true,
            allow_video_stream_copy: true,
            allow_audio_stream_copy: true,
            ..Default::default()
        })
    }

    fn applied(profile: serde_json::Value) -> PlaybackProfile {
        let mut result = permissive();
        serde_json::from_value::<ClientDeviceProfile>(profile)
            .unwrap()
            .apply(&mut result);
        result
    }

    fn video_codecs(profile: &PlaybackProfile) -> Vec<&str> {
        profile
            .supported_video_codecs
            .iter()
            .map(|support| support.codec.as_str())
            .collect()
    }

    #[test]
    fn keeps_only_what_the_app_can_play() {
        let profile = applied(serde_json::json!({
            "DirectPlayProfiles": [
                {"Container": "mp4,m4v", "Type": "Video", "VideoCodec": "h264", "AudioCodec": "aac,dts"},
                {"Container": "webm", "Type": "Video", "VideoCodec": "vp9", "AudioCodec": "opus"},
                {"Container": "mkv", "Type": "Audio"}
            ]
        }));
        assert_eq!(profile.supported_direct_play_containers, ["mp4", "webm"]);
        assert_eq!(video_codecs(&profile), ["h264", "vp9"]);
        let audio = profile
            .supported_audio_codecs
            .iter()
            .map(|support| support.codec.as_str());
        assert_eq!(audio.collect::<Vec<_>>(), ["aac", "dts", "opus"]);
    }

    #[test]
    fn a_missing_list_accepts_every_format() {
        let profile = applied(serde_json::json!({
            "DirectPlayProfiles": [{"Container": "mkv", "Type": "Video"}]
        }));
        assert_eq!(
            profile.supported_direct_play_containers,
            ["mkv", "matroska"]
        );
        assert_eq!(video_codecs(&profile).len(), 5);
        assert_eq!(applied(serde_json::json!({})), permissive());
    }

    #[test]
    fn reads_codec_limits() {
        let profile = applied(serde_json::json!({
            "DirectPlayProfiles": [{"Container": "mp4", "Type": "Video"}],
            "CodecProfiles": [
                {"Type": "Video", "Codec": "h264", "Conditions": [
                    {"Condition": "EqualsAny", "Property": "VideoProfile", "Value": "high|main"},
                    {"Condition": "LessThanEqual", "Property": "VideoLevel", "Value": "42"},
                    {"Condition": "EqualsAny", "Property": "VideoRangeType", "Value": "SDR"}
                ]},
                {"Type": "Video", "Conditions": [
                    {"Condition": "LessThanEqual", "Property": "Width", "Value": "1920"}
                ]},
                {"Type": "VideoAudio", "Codec": "aac", "Conditions": [
                    {"Condition": "LessThanEqual", "Property": "AudioChannels", "Value": "2"}
                ]}
            ]
        }));
        let h264 = &profile.supported_video_codecs[0];
        assert_eq!(h264.profiles, ["high", "main"]);
        assert_eq!(h264.max_level.as_deref(), Some("42"));
        assert_eq!(profile.max_width, Some(1920));
        assert_eq!(profile.supported_audio_codecs[0].max_channels, Some(2));
        assert_eq!(profile.supported_audio_codecs[1].max_channels, None);
        assert!(profile.supports_hdr);
    }

    #[test]
    fn an_sdr_only_screen_does_not_get_hdr() {
        let profile = applied(serde_json::json!({
            "DirectPlayProfiles": [{"Container": "mp4", "Type": "Video"}],
            "CodecProfiles": [{"Type": "Video", "Codec": "hevc", "Conditions": [
                {"Condition": "EqualsAny", "Property": "VideoRangeType", "Value": "SDR"}
            ]}]
        }));
        assert!(!profile.supports_hdr);
    }
}
