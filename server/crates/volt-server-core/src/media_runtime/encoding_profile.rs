use std::ffi::OsString;
use volt_model::media_runtime::EncodingProfile;

/// Change encoder effort only. Device limits, bitrates, resolution, codecs,
/// HDR handling and stream-copy decisions remain owned by the playback plan.
pub(super) fn apply_profile(args: &mut Vec<OsString>, encoder: &str, profile: EncodingProfile) {
    let performance = match profile {
        EncodingProfile::Normal => return,
        EncodingProfile::Performance => true,
        EncodingProfile::Quality => false,
    };
    let setting = match encoder {
        "libx264" | "libx265" => {
            Some(("-preset", if performance { "ultrafast" } else { "medium" }))
        }
        "libsvtav1" => Some(("-preset", if performance { "10" } else { "6" })),
        // Quick Sync's existing Normal preset already uses its fastest setting.
        "h264_qsv" | "hevc_qsv" | "av1_qsv" => {
            Some(("-preset", if performance { "veryfast" } else { "medium" }))
        }
        "h264_nvenc" | "hevc_nvenc" | "av1_nvenc" => {
            Some(("-preset", if performance { "p1" } else { "p6" }))
        }
        "h264_amf" | "hevc_amf" | "av1_amf" => {
            Some(("-quality", if performance { "speed" } else { "quality" }))
        }
        "h264_vaapi" | "hevc_vaapi" | "av1_vaapi" => {
            Some(("-compression_level", if performance { "7" } else { "1" }))
        }
        "h264_videotoolbox" | "hevc_videotoolbox" => {
            Some(("-prio_speed", if performance { "1" } else { "0" }))
        }
        // Fixed-function backends without a portable effort setting keep their defaults.
        _ => None,
    };
    if let Some((key, value)) = setting {
        if let Some(index) = args.iter().position(|arg| arg == key) {
            args[index + 1] = OsString::from(value);
        } else {
            args.extend([OsString::from(key), OsString::from(value)]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media_runtime::ffmpeg_args::video_encoder_args;

    #[test]
    fn profiles_preserve_normal_and_client_limits_across_encoder_families() {
        for (encoder, key, fast, quality) in [
            ("libx264", "-preset", "ultrafast", "medium"),
            ("libx265", "-preset", "ultrafast", "medium"),
            ("libsvtav1", "-preset", "10", "6"),
            ("h264_nvenc", "-preset", "p1", "p6"),
            ("hevc_nvenc", "-preset", "p1", "p6"),
            ("av1_nvenc", "-preset", "p1", "p6"),
            ("h264_qsv", "-preset", "veryfast", "medium"),
            ("hevc_qsv", "-preset", "veryfast", "medium"),
            ("av1_qsv", "-preset", "veryfast", "medium"),
            ("h264_amf", "-quality", "speed", "quality"),
            ("hevc_amf", "-quality", "speed", "quality"),
            ("av1_amf", "-quality", "speed", "quality"),
            ("h264_vaapi", "-compression_level", "7", "1"),
            ("hevc_vaapi", "-compression_level", "7", "1"),
            ("av1_vaapi", "-compression_level", "7", "1"),
            ("h264_videotoolbox", "-prio_speed", "1", "0"),
            ("hevc_videotoolbox", "-prio_speed", "1", "0"),
        ] {
            for bitrate in [None, Some(4_000_000)] {
                let original = video_encoder_args(encoder, Some(3), Some("4.1"), bitrate);
                let mut normal = original.clone();
                apply_profile(&mut normal, encoder, EncodingProfile::Normal);
                assert_eq!(normal, original);
                for (profile, expected) in [
                    (EncodingProfile::Performance, fast),
                    (EncodingProfile::Quality, quality),
                ] {
                    let mut args = original.clone();
                    apply_profile(&mut args, encoder, profile);
                    assert_eq!(args.iter().filter(|arg| *arg == key).count(), 1);
                    assert!(
                        args.windows(2)
                            .any(|pair| pair == [OsString::from(key), OsString::from(expected)])
                    );
                    let without_effort = |values: &[OsString]| {
                        values
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .filter(|pair| pair[0] != key)
                            .map(|pair| pair.to_vec())
                            .collect::<Vec<_>>()
                    };
                    assert_eq!(
                        without_effort(&args),
                        without_effort(&original),
                        "{encoder}: changed a playback constraint"
                    );
                }
            }
        }
    }
}
