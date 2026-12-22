use serde_json::{Value, json};

/// Quality is a ceiling; never advertise capabilities the browser does not have.
pub fn profile_for_quality(mut profile: Value, quality: &str) -> Result<Value, &'static str> {
    let (width, height, bitrate) = match quality {
        "auto" | "direct" => return Ok(profile),
        // The original file failed in this player, whatever its profile promised.
        "convert" => {
            profile["supportedDirectPlayContainers"] = json!([]);
            return Ok(profile);
        }
        "2160" => (3840, 2160, 40_000_000),
        "1080" => (1920, 1080, 10_000_000),
        "720" => (1280, 720, 4_000_000),
        "480" => (854, 480, 1_500_000),
        _ => return Err("Unknown playback quality."),
    };
    for (field, ceiling) in [("maxWidth", width), ("maxHeight", height), ("maxBitrateBps", bitrate)] {
        let limit = profile[field].as_u64().map_or(ceiling, |value| value.min(ceiling));
        profile[field] = json!(limit);
    }
    Ok(profile)
}

pub fn validate_decision(decision: &Value, quality: &str) -> Result<(), &'static str> {
    match decision["recommendedMethod"].as_str() {
        Some("UNSUPPORTED") | None => Err("This quality is not available for this media on your device."),
        Some(method) if quality == "direct" && method != "DIRECT_FILE" =>
            Err("Direct play is unavailable with this file, browser or selected tracks. Use Auto or a quality limit."),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quality_preserves_codec_and_device_limits() {
        let profile = json!({"maxWidth": 1280, "maxHeight": 720, "maxBitrateBps": 3_000_000,
            "supportedVideoCodecs": [{"codec": "h264"}], "supportsHdr": false});
        assert_eq!(profile_for_quality(profile.clone(), "2160").unwrap(), profile);
        let reduced = profile_for_quality(profile.clone(), "480").unwrap();
        assert_eq!(reduced["maxHeight"], 480);
        assert_eq!(reduced["maxBitrateBps"], 1_500_000);
        assert_eq!(reduced["supportedVideoCodecs"], profile["supportedVideoCodecs"]);
        assert_eq!(profile_for_quality(profile.clone(), "auto").unwrap(), profile);
        assert_eq!(profile_for_quality(profile.clone(), "direct").unwrap(), profile);
        assert!(profile_for_quality(profile, "garbage").is_err());
        let converted = profile_for_quality(json!({"supportedDirectPlayContainers": ["mp4"], "maxWidth": 1920}), "convert").unwrap();
        assert_eq!(converted, json!({"supportedDirectPlayContainers": [], "maxWidth": 1920}));
    }

    #[test]
    fn unlimited_profile_gets_real_resolution_and_bandwidth_caps() {
        for (quality, height, bitrate) in [("2160", 2160, 40_000_000), ("1080", 1080, 10_000_000),
            ("720", 720, 4_000_000), ("480", 480, 1_500_000)] {
            let result = profile_for_quality(json!({}), quality).unwrap();
            assert_eq!(result["maxHeight"], height);
            assert_eq!(result["maxBitrateBps"], bitrate);
        }
    }

    #[test]
    fn direct_play_never_silently_becomes_a_transcode() {
        assert!(validate_decision(&json!({"recommendedMethod":"DIRECT_FILE"}), "direct").is_ok());
        assert!(validate_decision(&json!({"recommendedMethod":"HLS_TRANSCODE"}), "direct").is_err());
        assert!(validate_decision(&json!({"recommendedMethod":"HLS_REMUX"}), "direct").is_err());
        assert!(validate_decision(&json!({"recommendedMethod":"UNSUPPORTED"}), "auto").is_err());
    }
}
