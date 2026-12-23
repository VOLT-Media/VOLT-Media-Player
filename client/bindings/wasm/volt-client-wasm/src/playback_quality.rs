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

/// The profile allows 4K so that originals play untouched. When Auto has to convert the
/// picture anyway, more detail than the screen shows only makes the server fall behind.
pub fn profile_for_conversion(
    profile: &Value, limits: &Value, decision: &Value, quality: &str,
) -> Option<Value> {
    let converts = decision["recommendedMethod"] == "HLS_TRANSCODE"
        && decision["transcodePlanSummary"]["videoMode"].as_str().is_some_and(|mode| mode != "copy");
    if !matches!(quality, "auto" | "convert") || !converts {
        return None;
    }
    let mut reduced = profile.clone();
    for field in ["maxWidth", "maxHeight"] {
        if let Some(limit) = limits[field].as_u64().filter(|limit| *limit > 0) {
            reduced[field] = json!(profile[field].as_u64().map_or(limit, |value| value.min(limit)));
        }
    }
    (reduced != *profile).then_some(reduced)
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
    fn auto_converts_to_the_screen_size_but_leaves_originals_and_chosen_qualities_alone() {
        let profile = json!({"maxWidth": 3840, "maxHeight": 2160});
        let screen = json!({"maxWidth": 1920, "maxHeight": 1080});
        let convert = json!({"recommendedMethod": "HLS_TRANSCODE", "transcodePlanSummary": {"videoMode": "h264"}});
        let copy = json!({"recommendedMethod": "HLS_TRANSCODE", "transcodePlanSummary": {"videoMode": "copy"}});
        let direct = json!({"recommendedMethod": "DIRECT_FILE", "transcodePlanSummary": null});
        assert_eq!(profile_for_conversion(&profile, &screen, &convert, "auto"), Some(screen.clone()));
        assert_eq!(profile_for_conversion(&profile, &screen, &convert, "convert"), Some(screen.clone()));
        assert_eq!(profile_for_conversion(&profile, &screen, &convert, "2160"), None);
        assert_eq!(profile_for_conversion(&profile, &screen, &copy, "auto"), None);
        assert_eq!(profile_for_conversion(&profile, &screen, &direct, "auto"), None);
        assert_eq!(profile_for_conversion(&screen, &screen, &convert, "auto"), None);
        assert_eq!(profile_for_conversion(&profile, &Value::Null, &convert, "auto"), None);
    }

    #[test]
    fn direct_play_never_silently_becomes_a_transcode() {
        assert!(validate_decision(&json!({"recommendedMethod":"DIRECT_FILE"}), "direct").is_ok());
        assert!(validate_decision(&json!({"recommendedMethod":"HLS_TRANSCODE"}), "direct").is_err());
        assert!(validate_decision(&json!({"recommendedMethod":"HLS_REMUX"}), "direct").is_err());
        assert!(validate_decision(&json!({"recommendedMethod":"UNSUPPORTED"}), "auto").is_err());
    }
}
