use std::ffi::OsString;

use volt_model::media_runtime::MediaHardwareAcceleration;

use crate::media_runtime::stream::HlsOutputVideoCodec;

const MAX_SANE_VIDEO_BITRATE_BPS: u64 = 400_000_000;

pub(crate) fn h264_hardware_encoder(
    acceleration: MediaHardwareAcceleration,
) -> Option<&'static str> {
    hardware_video_encoder(HlsOutputVideoCodec::H264, acceleration)
}

pub(crate) fn software_video_encoder(codec: HlsOutputVideoCodec) -> &'static str {
    match codec {
        HlsOutputVideoCodec::H264 => "libx264",
        HlsOutputVideoCodec::Hevc => "libx265",
        HlsOutputVideoCodec::Av1 => "libsvtav1",
    }
}

pub(crate) fn hardware_video_encoder(
    codec: HlsOutputVideoCodec,
    acceleration: MediaHardwareAcceleration,
) -> Option<&'static str> {
    match (codec, acceleration) {
        (_, MediaHardwareAcceleration::None) => None,
        (HlsOutputVideoCodec::H264, MediaHardwareAcceleration::Amf) => Some("h264_amf"),
        (HlsOutputVideoCodec::H264, MediaHardwareAcceleration::Qsv) => Some("h264_qsv"),
        (HlsOutputVideoCodec::H264, MediaHardwareAcceleration::Nvenc) => Some("h264_nvenc"),
        (HlsOutputVideoCodec::H264, MediaHardwareAcceleration::V4l2m2m) => Some("h264_v4l2m2m"),
        (HlsOutputVideoCodec::H264, MediaHardwareAcceleration::Vaapi) => Some("h264_vaapi"),
        (HlsOutputVideoCodec::H264, MediaHardwareAcceleration::VideoToolbox) => {
            Some("h264_videotoolbox")
        }
        (HlsOutputVideoCodec::H264, MediaHardwareAcceleration::Rkmpp) => Some("h264_rkmpp"),
        (HlsOutputVideoCodec::Hevc, MediaHardwareAcceleration::Amf) => Some("hevc_amf"),
        (HlsOutputVideoCodec::Hevc, MediaHardwareAcceleration::Qsv) => Some("hevc_qsv"),
        (HlsOutputVideoCodec::Hevc, MediaHardwareAcceleration::Nvenc) => Some("hevc_nvenc"),
        (HlsOutputVideoCodec::Hevc, MediaHardwareAcceleration::V4l2m2m) => Some("hevc_v4l2m2m"),
        (HlsOutputVideoCodec::Hevc, MediaHardwareAcceleration::Vaapi) => Some("hevc_vaapi"),
        (HlsOutputVideoCodec::Hevc, MediaHardwareAcceleration::VideoToolbox) => {
            Some("hevc_videotoolbox")
        }
        (HlsOutputVideoCodec::Hevc, MediaHardwareAcceleration::Rkmpp) => Some("hevc_rkmpp"),
        (HlsOutputVideoCodec::Av1, MediaHardwareAcceleration::Amf) => Some("av1_amf"),
        (HlsOutputVideoCodec::Av1, MediaHardwareAcceleration::Qsv) => Some("av1_qsv"),
        (HlsOutputVideoCodec::Av1, MediaHardwareAcceleration::Nvenc) => Some("av1_nvenc"),
        (HlsOutputVideoCodec::Av1, MediaHardwareAcceleration::Vaapi) => Some("av1_vaapi"),
        (HlsOutputVideoCodec::Av1, MediaHardwareAcceleration::VideoToolbox) => {
            Some("av1_videotoolbox")
        }
        (HlsOutputVideoCodec::Av1, MediaHardwareAcceleration::Rkmpp) => Some("av1_rkmpp"),
        (HlsOutputVideoCodec::Av1, _) => None,
    }
}

pub(crate) fn hardware_decode_args_for_acceleration(
    acceleration: MediaHardwareAcceleration,
    output_hardware_surface: bool,
    allow_profile_mismatch: bool,
) -> Vec<OsString> {
    let Some(hwaccel) = hardware_decode_hwaccel_name(acceleration) else {
        return Vec::new();
    };
    let mut args = vec![OsString::from("-hwaccel"), OsString::from(hwaccel)];
    if output_hardware_surface
        && let Some(output_format) = hardware_decode_output_format(acceleration)
    {
        args.extend([
            OsString::from("-hwaccel_output_format"),
            OsString::from(output_format),
        ]);
    }
    if allow_profile_mismatch {
        args.extend([
            OsString::from("-hwaccel_flags"),
            OsString::from("+allow_profile_mismatch"),
        ]);
    }
    match acceleration {
        MediaHardwareAcceleration::Amf => args.extend([
            OsString::from("-threads"),
            OsString::from("2"),
            OsString::from("-noautorotate"),
        ]),
        MediaHardwareAcceleration::Nvenc => {
            if output_hardware_surface {
                args.extend([
                    OsString::from("-hwaccel_flags"),
                    OsString::from("+unsafe_output"),
                ]);
            }
            args.extend([
                OsString::from("-threads"),
                OsString::from("1"),
                OsString::from("-noautorotate"),
            ]);
        }
        MediaHardwareAcceleration::Qsv
        | MediaHardwareAcceleration::Vaapi
        | MediaHardwareAcceleration::VideoToolbox
        | MediaHardwareAcceleration::Rkmpp => args.push(OsString::from("-noautorotate")),
        MediaHardwareAcceleration::None | MediaHardwareAcceleration::V4l2m2m => {}
    }
    args
}

pub(crate) fn hardware_decoder_for_acceleration(
    acceleration: MediaHardwareAcceleration,
    codec: &str,
    supported_hardware_decoders: &[String],
) -> Option<&'static str> {
    let codec = normalize_video_codec(codec);
    let decoder = match (acceleration, codec.as_str()) {
        (MediaHardwareAcceleration::Qsv, "h264") => "h264_qsv",
        (MediaHardwareAcceleration::Qsv, "hevc") => "hevc_qsv",
        (MediaHardwareAcceleration::Qsv, "mpeg2video") => "mpeg2_qsv",
        (MediaHardwareAcceleration::Qsv, "vc1") => "vc1_qsv",
        (MediaHardwareAcceleration::Qsv, "vp8") => "vp8_qsv",
        (MediaHardwareAcceleration::Qsv, "vp9") => "vp9_qsv",
        (MediaHardwareAcceleration::Qsv, "av1") => "av1_qsv",
        (MediaHardwareAcceleration::Nvenc, "h264") => "h264_cuvid",
        (MediaHardwareAcceleration::Nvenc, "hevc") => "hevc_cuvid",
        (MediaHardwareAcceleration::Nvenc, "mpeg2video") => "mpeg2_cuvid",
        (MediaHardwareAcceleration::Nvenc, "vc1") => "vc1_cuvid",
        (MediaHardwareAcceleration::Nvenc, "mpeg4") => "mpeg4_cuvid",
        (MediaHardwareAcceleration::Nvenc, "vp8") => "vp8_cuvid",
        (MediaHardwareAcceleration::Nvenc, "vp9") => "vp9_cuvid",
        (MediaHardwareAcceleration::Nvenc, "av1") => "av1_cuvid",
        (MediaHardwareAcceleration::Rkmpp, "h264") => "h264_rkmpp",
        (MediaHardwareAcceleration::Rkmpp, "hevc") => "hevc_rkmpp",
        (MediaHardwareAcceleration::Rkmpp, "mpeg1video") => "mpeg1_rkmpp",
        (MediaHardwareAcceleration::Rkmpp, "mpeg2video") => "mpeg2_rkmpp",
        (MediaHardwareAcceleration::Rkmpp, "mpeg4") => "mpeg4_rkmpp",
        (MediaHardwareAcceleration::Rkmpp, "vp8") => "vp8_rkmpp",
        (MediaHardwareAcceleration::Rkmpp, "vp9") => "vp9_rkmpp",
        (MediaHardwareAcceleration::Rkmpp, "av1") => "av1_rkmpp",
        _ => return None,
    };
    supported_hardware_decoders
        .iter()
        .any(|supported| supported == decoder)
        .then_some(decoder)
}

fn hardware_decode_hwaccel_name(acceleration: MediaHardwareAcceleration) -> Option<&'static str> {
    match acceleration {
        MediaHardwareAcceleration::Amf => Some("d3d11va"),
        MediaHardwareAcceleration::Qsv => Some("qsv"),
        MediaHardwareAcceleration::Nvenc => Some("cuda"),
        MediaHardwareAcceleration::Vaapi => Some("vaapi"),
        MediaHardwareAcceleration::VideoToolbox => Some("videotoolbox"),
        MediaHardwareAcceleration::Rkmpp => Some("rkmpp"),
        MediaHardwareAcceleration::None | MediaHardwareAcceleration::V4l2m2m => None,
    }
}

fn hardware_decode_output_format(acceleration: MediaHardwareAcceleration) -> Option<&'static str> {
    match acceleration {
        MediaHardwareAcceleration::Amf => Some("d3d11"),
        MediaHardwareAcceleration::Qsv => Some("qsv"),
        MediaHardwareAcceleration::Nvenc => Some("cuda"),
        MediaHardwareAcceleration::Vaapi => Some("vaapi"),
        MediaHardwareAcceleration::VideoToolbox => Some("videotoolbox_vld"),
        MediaHardwareAcceleration::Rkmpp => Some("drm_prime"),
        MediaHardwareAcceleration::None | MediaHardwareAcceleration::V4l2m2m => None,
    }
}

pub(crate) fn hardware_decode_supports_codec(
    acceleration: MediaHardwareAcceleration,
    codec: &str,
    bit_depth: Option<u32>,
) -> bool {
    let bit_depth = bit_depth.unwrap_or(8);
    match acceleration {
        MediaHardwareAcceleration::None | MediaHardwareAcceleration::V4l2m2m => false,
        MediaHardwareAcceleration::Amf => match codec {
            "h264" | "mpeg2video" | "vc1" => bit_depth <= 8,
            "hevc" | "vp9" | "av1" => bit_depth <= 10,
            _ => false,
        },
        MediaHardwareAcceleration::Qsv | MediaHardwareAcceleration::Vaapi => match codec {
            "h264" | "mpeg2video" | "vc1" | "vp8" => bit_depth <= 8,
            "vp9" | "av1" => bit_depth <= 10,
            "hevc" => bit_depth <= 12,
            _ => false,
        },
        MediaHardwareAcceleration::Nvenc => match codec {
            "h264" | "mpeg2video" | "vc1" | "mpeg4" | "vp8" => bit_depth <= 8,
            "vp9" | "av1" => bit_depth <= 10,
            "hevc" => bit_depth <= 12,
            _ => false,
        },
        MediaHardwareAcceleration::VideoToolbox => match codec {
            "vp8" => bit_depth <= 8,
            "h264" | "vp9" => bit_depth <= 10,
            "hevc" | "av1" => bit_depth <= 12,
            _ => false,
        },
        MediaHardwareAcceleration::Rkmpp => match codec {
            "mpeg1video" | "mpeg2video" | "mpeg4" | "vp8" => bit_depth <= 8,
            "h264" | "hevc" | "vp9" | "av1" => bit_depth <= 10,
            _ => false,
        },
    }
}

pub(crate) fn normalize_video_codec(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "avc" => "h264".to_string(),
        "h265" => "hevc".to_string(),
        "mpeg2" => "mpeg2video".to_string(),
        other => other.to_string(),
    }
}

pub(crate) fn video_encoder_args(
    encoder: &str,
    target_ref_frames: Option<u32>,
    target_video_level: Option<&str>,
    target_video_bitrate_bps: Option<u64>,
) -> Vec<OsString> {
    let target_video_bitrate_bps = normalized_video_bitrate_bps(target_video_bitrate_bps);
    let mut args = match encoder {
        "libx264" => vec![
            OsString::from("-preset"),
            OsString::from("veryfast"),
            OsString::from("-profile:v"),
            OsString::from("high"),
            OsString::from("-pix_fmt"),
            OsString::from("yuv420p"),
        ],
        "libx265" => vec![
            OsString::from("-preset"),
            OsString::from("veryfast"),
            OsString::from("-pix_fmt"),
            OsString::from("yuv420p"),
        ],
        "libsvtav1" => vec![
            OsString::from("-preset"),
            OsString::from("8"),
            OsString::from("-pix_fmt"),
            OsString::from("yuv420p"),
        ],
        "h264_qsv" if target_video_bitrate_bps.is_some() => {
            vec![OsString::from("-preset"), OsString::from("veryfast")]
        }
        "h264_amf" => vec![
            OsString::from("-quality"),
            OsString::from("balanced"),
            OsString::from("-usage"),
            OsString::from("transcoding"),
        ],
        "h264_qsv" => vec![
            OsString::from("-preset"),
            OsString::from("veryfast"),
            OsString::from("-global_quality"),
            OsString::from("23"),
        ],
        "h264_nvenc" if target_video_bitrate_bps.is_some() => vec![
            OsString::from("-preset"),
            OsString::from("p4"),
            OsString::from("-profile:v"),
            OsString::from("high"),
            OsString::from("-rc:v"),
            OsString::from("vbr"),
        ],
        "h264_nvenc" => vec![
            OsString::from("-preset"),
            OsString::from("p4"),
            OsString::from("-profile:v"),
            OsString::from("high"),
            OsString::from("-rc:v"),
            OsString::from("vbr"),
            OsString::from("-cq:v"),
            OsString::from("23"),
            OsString::from("-b:v"),
            OsString::from("0"),
        ],
        "h264_vaapi" if target_video_bitrate_bps.is_some() => Vec::new(),
        "h264_vaapi" => vec![OsString::from("-qp"), OsString::from("23")],
        "h264_videotoolbox" => vec![
            OsString::from("-profile:v"),
            OsString::from("high"),
            OsString::from("-allow_sw"),
            OsString::from("1"),
        ],
        "hevc_amf" | "av1_amf" => vec![
            OsString::from("-quality"),
            OsString::from("balanced"),
            OsString::from("-usage"),
            OsString::from("transcoding"),
        ],
        "hevc_qsv" | "av1_qsv" if target_video_bitrate_bps.is_some() => {
            vec![OsString::from("-preset"), OsString::from("veryfast")]
        }
        "hevc_qsv" | "av1_qsv" => vec![
            OsString::from("-preset"),
            OsString::from("veryfast"),
            OsString::from("-global_quality"),
            OsString::from("28"),
        ],
        "hevc_nvenc" | "av1_nvenc" if target_video_bitrate_bps.is_some() => vec![
            OsString::from("-preset"),
            OsString::from("p4"),
            OsString::from("-rc:v"),
            OsString::from("vbr"),
        ],
        "hevc_nvenc" | "av1_nvenc" => vec![
            OsString::from("-preset"),
            OsString::from("p4"),
            OsString::from("-rc:v"),
            OsString::from("vbr"),
            OsString::from("-cq:v"),
            OsString::from("28"),
            OsString::from("-b:v"),
            OsString::from("0"),
        ],
        "hevc_vaapi" | "av1_vaapi" if target_video_bitrate_bps.is_some() => Vec::new(),
        "hevc_vaapi" | "av1_vaapi" => vec![OsString::from("-qp"), OsString::from("28")],
        "hevc_videotoolbox" => vec![OsString::from("-allow_sw"), OsString::from("1")],
        _ => Vec::new(),
    };
    if let Some(bitrate_bps) = target_video_bitrate_bps {
        args.extend(video_bitrate_args(encoder, bitrate_bps));
    }
    if let Some(ref_frames) = target_ref_frames.filter(|ref_frames| *ref_frames > 0) {
        args.extend(video_ref_frame_args(encoder, ref_frames));
    }
    if let Some(level) = target_video_level.or_else(|| (encoder == "libx264").then_some("4.1")) {
        args.extend(video_level_args(encoder, level));
    }
    args
}

pub(crate) fn hls_video_keyframe_args(
    encoder: &str,
    segment_duration_secs: u64,
    frame_rate_millihz: Option<u32>,
) -> Vec<OsString> {
    let segment_duration_secs = segment_duration_secs.max(1);
    let mut keyframe_args = vec![
        OsString::from("-force_key_frames:0"),
        OsString::from(format!("expr:gte(t,n_forced*{segment_duration_secs})")),
    ];
    if encoder.eq_ignore_ascii_case("libx264") {
        keyframe_args.extend([OsString::from("-sc_threshold:v:0"), OsString::from("0")]);
    }

    let gop_args = frame_rate_millihz
        .filter(|frame_rate_millihz| *frame_rate_millihz > 0)
        .map(|frame_rate_millihz| {
            let gop_frames = segment_duration_secs
                .saturating_mul(u64::from(frame_rate_millihz))
                .saturating_add(999)
                / 1000;
            vec![
                OsString::from("-g:v:0"),
                OsString::from(gop_frames.max(1).to_string()),
                OsString::from("-keyint_min:v:0"),
                OsString::from(gop_frames.max(1).to_string()),
            ]
        })
        .unwrap_or_default();

    if hls_encoder_uses_gop_keyframes(encoder) {
        return gop_args;
    }
    if hls_encoder_uses_forced_keyframes(encoder) {
        return keyframe_args;
    }
    keyframe_args.extend(gop_args);
    keyframe_args
}

fn hls_encoder_uses_gop_keyframes(encoder: &str) -> bool {
    matches!(
        encoder.to_ascii_lowercase().as_str(),
        "h264_qsv"
            | "h264_nvenc"
            | "h264_amf"
            | "h264_rkmpp"
            | "hevc_qsv"
            | "hevc_nvenc"
            | "hevc_rkmpp"
            | "av1_qsv"
            | "av1_nvenc"
            | "av1_amf"
            | "av1_rkmpp"
            | "libsvtav1"
    )
}

fn hls_encoder_uses_forced_keyframes(encoder: &str) -> bool {
    matches!(
        encoder.to_ascii_lowercase().as_str(),
        "libx264" | "libx265" | "h264_vaapi" | "hevc_vaapi" | "av1_vaapi"
    )
}

fn normalized_video_bitrate_bps(target_video_bitrate_bps: Option<u64>) -> Option<u64> {
    target_video_bitrate_bps
        .filter(|bitrate_bps| *bitrate_bps > 0)
        .map(|bitrate_bps| bitrate_bps.min(MAX_SANE_VIDEO_BITRATE_BPS))
}

fn video_bitrate_args(encoder: &str, bitrate_bps: u64) -> Vec<OsString> {
    let bitrate = OsString::from(bitrate_bps.to_string());
    let bufsize = OsString::from(bitrate_bps.saturating_mul(2).to_string());
    match encoder {
        "libx264" | "libx265" => vec![
            OsString::from("-maxrate"),
            bitrate,
            OsString::from("-bufsize"),
            bufsize,
        ],
        "libsvtav1" => vec![
            OsString::from("-b:v"),
            bitrate,
            OsString::from("-bufsize"),
            bufsize,
        ],
        "h264_qsv" | "hevc_qsv" | "av1_qsv" => {
            let mut args = vec![
                OsString::from("-b:v"),
                bitrate.clone(),
                OsString::from("-maxrate"),
                OsString::from(bitrate_bps.saturating_add(1).to_string()),
                OsString::from("-rc_init_occupancy"),
                bitrate,
                OsString::from("-bufsize"),
                bufsize,
            ];
            if matches!(encoder, "h264_qsv" | "hevc_qsv") {
                args.extend([OsString::from("-mbbrc"), OsString::from("1")]);
            }
            args
        }
        "h264_amf" | "hevc_amf" | "av1_amf" => vec![
            OsString::from("-rc"),
            OsString::from("cbr"),
            OsString::from("-qmin"),
            OsString::from("0"),
            OsString::from("-qmax"),
            OsString::from("32"),
            OsString::from("-b:v"),
            bitrate.clone(),
            OsString::from("-maxrate"),
            bitrate,
            OsString::from("-bufsize"),
            bufsize,
        ],
        "h264_vaapi" | "hevc_vaapi" | "av1_vaapi" => vec![
            OsString::from("-rc_mode"),
            OsString::from("VBR"),
            OsString::from("-b:v"),
            bitrate.clone(),
            OsString::from("-maxrate"),
            bitrate,
            OsString::from("-bufsize"),
            bufsize,
        ],
        "h264_videotoolbox" | "hevc_videotoolbox" | "av1_videotoolbox" => vec![
            OsString::from("-b:v"),
            bitrate,
            OsString::from("-qmin"),
            OsString::from("-1"),
            OsString::from("-qmax"),
            OsString::from("-1"),
        ],
        _ => vec![
            OsString::from("-b:v"),
            bitrate.clone(),
            OsString::from("-maxrate"),
            bitrate,
            OsString::from("-bufsize"),
            bufsize,
        ],
    }
}

pub(crate) fn audio_encoder_args(
    target_bitrate_bps: Option<u64>,
    target_sample_rate_hz: Option<u32>,
    target_channels: Option<u32>,
) -> Vec<OsString> {
    let mut args = vec![
        OsString::from("-b:a"),
        OsString::from(format_audio_bitrate(target_bitrate_bps.unwrap_or(256_000))),
        OsString::from("-ac"),
        OsString::from(target_channels.unwrap_or(2).to_string()),
    ];
    if let Some(sample_rate_hz) = target_sample_rate_hz.filter(|sample_rate_hz| *sample_rate_hz > 0)
    {
        args.extend([
            OsString::from("-ar"),
            OsString::from(sample_rate_hz.to_string()),
        ]);
    }
    args
}

fn format_audio_bitrate(bitrate_bps: u64) -> String {
    if bitrate_bps.is_multiple_of(1000) {
        format!("{}k", bitrate_bps / 1000)
    } else {
        bitrate_bps.to_string()
    }
}

fn video_ref_frame_args(encoder: &str, ref_frames: u32) -> Vec<OsString> {
    match encoder {
        "libx264" => vec![
            OsString::from("-x264-params"),
            OsString::from(format!("ref={ref_frames}")),
        ],
        "libx265" => vec![
            OsString::from("-x265-params"),
            OsString::from(format!("ref={ref_frames}")),
        ],
        "h264_videotoolbox" | "hevc_videotoolbox" => vec![
            OsString::from("-max_ref_frames"),
            OsString::from(ref_frames.to_string()),
        ],
        _ => Vec::new(),
    }
}

pub(crate) fn video_encoder_supports_ref_frame_cap(encoder: &str) -> bool {
    !video_ref_frame_args(encoder, 1).is_empty()
}

fn video_level_args(encoder: &str, level: &str) -> Vec<OsString> {
    let Some(level) = format_video_level_for_encoder(encoder, level) else {
        return Vec::new();
    };
    match encoder {
        "libx264" | "libx265" | "h264_qsv" | "h264_nvenc" | "h264_amf" | "hevc_qsv"
        | "hevc_nvenc" | "hevc_amf" => vec![OsString::from("-level:v"), OsString::from(level)],
        _ => Vec::new(),
    }
}

pub(crate) fn video_encoder_supports_level_cap(encoder: &str) -> bool {
    !video_level_args(encoder, "4.1").is_empty()
}

fn format_video_level_for_encoder(encoder: &str, level: &str) -> Option<String> {
    let tenths = parse_video_level_tenths_for_encoder(encoder, level)?;
    match encoder {
        "libx264" | "libx265" => Some(format!("{}.{}", tenths / 10, tenths % 10)),
        "h264_qsv" | "h264_nvenc" | "h264_amf" | "hevc_qsv" | "hevc_nvenc" | "hevc_amf" => {
            Some(tenths.to_string())
        }
        _ => None,
    }
}

fn parse_video_level_tenths_for_encoder(encoder: &str, level: &str) -> Option<u32> {
    let level = level.trim();
    if level.is_empty() {
        return None;
    }
    if let Some((major, minor)) = level.split_once('.') {
        let major = major.parse::<u32>().ok()?;
        let minor = minor.parse::<u32>().ok()?;
        return (minor < 10).then_some((major * 10) + minor);
    }
    if level.chars().all(|ch| ch.is_ascii_digit()) {
        let raw = level.parse::<u32>().ok()?;
        if encoder.starts_with("hevc_") && level.len() == 3 {
            return (raw % 3 == 0).then_some(raw / 3);
        }
        return (level.len() == 2).then_some(raw);
    }
    None
}

pub(crate) fn output_video_codec_container_args(codec: HlsOutputVideoCodec) -> Vec<OsString> {
    match codec {
        HlsOutputVideoCodec::Hevc => {
            vec![OsString::from("-tag:v"), OsString::from("hvc1")]
        }
        HlsOutputVideoCodec::H264 | HlsOutputVideoCodec::Av1 => Vec::new(),
    }
}

fn video_encoder_available(
    codec: HlsOutputVideoCodec,
    encoders_text: &str,
    hardware_acceleration: MediaHardwareAcceleration,
    hardware_encoding_enabled: bool,
) -> bool {
    if hardware_encoding_enabled
        && let Some(encoder) = hardware_video_encoder(codec, hardware_acceleration)
    {
        return encoders_text.contains(encoder);
    }
    encoders_text.contains(software_video_encoder(codec))
}

pub(crate) fn supported_hls_transcode_video_codecs(
    encoders_text: &str,
    hardware_acceleration: MediaHardwareAcceleration,
    hardware_encoding_enabled: bool,
) -> Vec<String> {
    [
        HlsOutputVideoCodec::H264,
        HlsOutputVideoCodec::Hevc,
        HlsOutputVideoCodec::Av1,
    ]
    .into_iter()
    .filter(|codec| {
        video_encoder_available(
            *codec,
            encoders_text,
            hardware_acceleration,
            hardware_encoding_enabled,
        )
    })
    .map(|codec| codec.as_str().to_string())
    .collect()
}

pub(crate) fn supported_hardware_decoders(decoders_text: &str) -> Vec<String> {
    [
        "h264_qsv",
        "hevc_qsv",
        "mpeg2_qsv",
        "vc1_qsv",
        "vp8_qsv",
        "vp9_qsv",
        "av1_qsv",
        "h264_cuvid",
        "hevc_cuvid",
        "mpeg2_cuvid",
        "vc1_cuvid",
        "mpeg4_cuvid",
        "vp8_cuvid",
        "vp9_cuvid",
        "av1_cuvid",
        "h264_rkmpp",
        "hevc_rkmpp",
        "mpeg1_rkmpp",
        "mpeg2_rkmpp",
        "mpeg4_rkmpp",
        "vp8_rkmpp",
        "vp9_rkmpp",
        "av1_rkmpp",
    ]
    .into_iter()
    .filter(|decoder| decoders_text.contains(*decoder))
    .map(ToOwned::to_owned)
    .collect()
}

pub(crate) fn supported_hardware_filters(filters_text: &str) -> Vec<String> {
    [
        "scale_qsv",
        "vpp_qsv",
        "deinterlace_qsv",
        "overlay_qsv",
        "scale_cuda",
        "yadif_cuda",
        "bwdif_cuda",
        "tonemap_cuda",
        "overlay_cuda",
        "transpose_cuda",
        "hwupload_cuda",
        "scale_opencl",
        "tonemap_opencl",
        "overlay_opencl",
        "transpose_opencl",
        "yadif_opencl",
        "bwdif_opencl",
        "scale_vaapi",
        "deinterlace_vaapi",
        "tonemap_vaapi",
        "procamp_vaapi",
        "overlay_vaapi",
        "transpose_vaapi",
        "hwupload_vaapi",
        "libplacebo",
        "scale_vulkan",
        "overlay_vulkan",
        "transpose_vulkan",
        "flip_vulkan",
        "yadif_videotoolbox",
        "bwdif_videotoolbox",
        "scale_vt",
        "transpose_vt",
        "overlay_videotoolbox",
        "tonemap_videotoolbox",
        "scale_rkrga",
        "vpp_rkrga",
        "overlay_rkrga",
    ]
    .into_iter()
    .filter(|filter| filters_text.contains(*filter))
    .map(ToOwned::to_owned)
    .collect()
}

pub(crate) fn supported_software_filters(filters_text: &str) -> Vec<String> {
    ["tonemapx", "zscale", "tonemap"]
        .into_iter()
        .filter(|filter| ffmpeg_filter_available(filters_text, filter))
        .map(ToOwned::to_owned)
        .collect()
}

fn ffmpeg_filter_available(filters_text: &str, filter: &str) -> bool {
    filters_text.split_whitespace().any(|token| token == filter)
}

pub(crate) fn software_tonemap_available(supported_software_filters: &[String]) -> bool {
    software_filter_available(supported_software_filters, "tonemapx")
        || (software_filter_available(supported_software_filters, "zscale")
            && software_filter_available(supported_software_filters, "tonemap"))
}

fn software_filter_available(supported_software_filters: &[String], filter: &str) -> bool {
    supported_software_filters
        .iter()
        .any(|value| value == filter)
}

pub(crate) fn hardware_tone_map_filter_available(
    filters_text: &str,
    hardware_acceleration: MediaHardwareAcceleration,
    hardware_encoding_enabled: bool,
    hardware_tonemapping_enabled: bool,
) -> bool {
    if !hardware_encoding_enabled || !hardware_tonemapping_enabled {
        return false;
    }
    match hardware_acceleration {
        MediaHardwareAcceleration::Vaapi => filters_text.contains("tonemap_vaapi"),
        MediaHardwareAcceleration::Qsv => filters_text.contains("vpp_qsv"),
        MediaHardwareAcceleration::Nvenc => {
            filters_text.contains("tonemap_cuda") && filters_text.contains("hwupload_cuda")
        }
        MediaHardwareAcceleration::VideoToolbox => {
            filters_text.contains("scale_vt") || filters_text.contains("tonemap_videotoolbox")
        }
        MediaHardwareAcceleration::Rkmpp => filters_text.contains("tonemap_opencl"),
        MediaHardwareAcceleration::None
        | MediaHardwareAcceleration::Amf
        | MediaHardwareAcceleration::V4l2m2m => false,
    }
}

pub(crate) fn supported_hardware_h264_accelerations(
    encoders_text: &str,
) -> Vec<MediaHardwareAcceleration> {
    [
        MediaHardwareAcceleration::Amf,
        MediaHardwareAcceleration::Qsv,
        MediaHardwareAcceleration::Nvenc,
        MediaHardwareAcceleration::V4l2m2m,
        MediaHardwareAcceleration::Vaapi,
        MediaHardwareAcceleration::VideoToolbox,
        MediaHardwareAcceleration::Rkmpp,
    ]
    .into_iter()
    .filter(|acceleration| {
        h264_hardware_encoder(*acceleration).is_some_and(|encoder| encoders_text.contains(encoder))
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        hardware_decode_args_for_acceleration, hardware_decoder_for_acceleration,
        hardware_tone_map_filter_available, hls_video_keyframe_args, software_tonemap_available,
        supported_hls_transcode_video_codecs, supported_software_filters, video_encoder_args,
    };
    use volt_model::media_runtime::MediaHardwareAcceleration;

    fn hardware_decode_args(
        acceleration: MediaHardwareAcceleration,
        output_hardware_surface: bool,
    ) -> Vec<String> {
        hardware_decode_args_for_acceleration(acceleration, output_hardware_surface, false)
            .into_iter()
            .map(|arg| arg.to_string_lossy().to_string())
            .collect()
    }

    fn hardware_decode_args_allowing_profile_mismatch(
        acceleration: MediaHardwareAcceleration,
    ) -> Vec<String> {
        hardware_decode_args_for_acceleration(acceleration, false, true)
            .into_iter()
            .map(|arg| arg.to_string_lossy().to_string())
            .collect()
    }

    fn encoder_args(encoder: &str, target_video_bitrate_bps: Option<u64>) -> Vec<String> {
        video_encoder_args(encoder, None, None, target_video_bitrate_bps)
            .into_iter()
            .map(|arg| arg.to_string_lossy().to_string())
            .collect()
    }

    #[test]
    fn supported_software_filters_matches_exact_ffmpeg_filter_names() {
        let filters = supported_software_filters(
            "
            ... tonemapx
            ... zscale
            ",
        );

        assert_eq!(filters, vec!["tonemapx".to_string(), "zscale".to_string()]);
    }

    #[test]
    fn software_tonemap_available_with_tonemapx_or_zscale_tonemap_pair() {
        assert!(software_tonemap_available(&["tonemapx".to_string()]));
        assert!(software_tonemap_available(&[
            "zscale".to_string(),
            "tonemap".to_string(),
        ]));
        assert!(!software_tonemap_available(&["zscale".to_string()]));
    }

    #[test]
    fn hardware_tonemap_available_requires_config_flag() {
        let filters = "... tonemap_vaapi";

        assert!(hardware_tone_map_filter_available(
            filters,
            MediaHardwareAcceleration::Vaapi,
            true,
            true
        ));
        assert!(!hardware_tone_map_filter_available(
            filters,
            MediaHardwareAcceleration::Vaapi,
            true,
            false
        ));
        assert!(hardware_tone_map_filter_available(
            "... tonemap_opencl",
            MediaHardwareAcceleration::Rkmpp,
            true,
            true
        ));
    }

    #[test]
    fn hardware_decode_args_emit_surface_format_when_hardware_pipeline_needs_it() {
        for (acceleration, hwaccel, output_format) in [
            (MediaHardwareAcceleration::Amf, "d3d11va", "d3d11"),
            (MediaHardwareAcceleration::Qsv, "qsv", "qsv"),
            (MediaHardwareAcceleration::Nvenc, "cuda", "cuda"),
            (MediaHardwareAcceleration::Vaapi, "vaapi", "vaapi"),
            (
                MediaHardwareAcceleration::VideoToolbox,
                "videotoolbox",
                "videotoolbox_vld",
            ),
            (MediaHardwareAcceleration::Rkmpp, "rkmpp", "drm_prime"),
        ] {
            let args = hardware_decode_args(acceleration, true);

            assert!(args.windows(2).any(|pair| pair == ["-hwaccel", hwaccel]));
            assert!(
                args.windows(2)
                    .any(|pair| pair == ["-hwaccel_output_format", output_format])
            );
        }
    }

    #[test]
    fn hardware_decode_args_keep_cpu_transfer_when_hardware_surface_is_not_needed() {
        let args = hardware_decode_args(MediaHardwareAcceleration::Vaapi, false);

        assert_eq!(args, vec!["-hwaccel", "vaapi", "-noautorotate"]);
    }

    #[test]
    fn hardware_decode_args_use_cuda_unsafe_output_for_hardware_surfaces() {
        let surface_args = hardware_decode_args(MediaHardwareAcceleration::Nvenc, true);
        let cpu_transfer_args = hardware_decode_args(MediaHardwareAcceleration::Nvenc, false);

        assert!(
            surface_args
                .windows(2)
                .any(|pair| pair == ["-hwaccel_flags", "+unsafe_output"])
        );
        assert!(
            !cpu_transfer_args
                .windows(2)
                .any(|pair| pair == ["-hwaccel_flags", "+unsafe_output"])
        );
    }

    #[test]
    fn hardware_decode_args_can_allow_profile_mismatch_for_baseline_h264() {
        let args = hardware_decode_args_allowing_profile_mismatch(MediaHardwareAcceleration::Vaapi);

        assert!(
            args.windows(2)
                .any(|pair| pair == ["-hwaccel_flags", "+allow_profile_mismatch"])
        );
    }

    #[test]
    fn video_encoder_args_apply_software_bitrate_cap() {
        let args = encoder_args("libx264", Some(4_000_000));

        assert!(args.windows(2).any(|pair| pair == ["-maxrate", "4000000"]));
        assert!(args.windows(2).any(|pair| pair == ["-bufsize", "8000000"]));
    }

    #[test]
    fn video_encoder_args_use_rate_control_for_nvenc_target_bitrate() {
        let args = encoder_args("h264_nvenc", Some(4_000_000));

        assert!(args.windows(2).any(|pair| pair == ["-b:v", "4000000"]));
        assert!(args.windows(2).any(|pair| pair == ["-maxrate", "4000000"]));
        assert!(!args.windows(2).any(|pair| pair == ["-cq:v", "23"]));
        assert!(!args.windows(2).any(|pair| pair == ["-b:v", "0"]));
    }

    #[test]
    fn supported_hls_transcode_video_codecs_include_videotoolbox_av1_when_encoder_exists() {
        let encoders = " V..... h264_videotoolbox\n V..... hevc_videotoolbox\n V..... av1_videotoolbox\n A..... aac ";

        assert_eq!(
            supported_hls_transcode_video_codecs(
                encoders,
                MediaHardwareAcceleration::VideoToolbox,
                true
            ),
            vec!["h264".to_string(), "hevc".to_string(), "av1".to_string()]
        );
    }

    #[test]
    fn supported_hls_transcode_video_codecs_include_rkmpp_av1_when_encoder_exists() {
        let encoders = " V..... h264_rkmpp\n V..... hevc_rkmpp\n V..... av1_rkmpp\n A..... aac ";

        assert_eq!(
            supported_hls_transcode_video_codecs(encoders, MediaHardwareAcceleration::Rkmpp, true),
            vec!["h264".to_string(), "hevc".to_string(), "av1".to_string()]
        );
    }

    #[test]
    fn hls_video_keyframe_args_match_jellyfin_rkmpp_av1_gop_shape() {
        let args = hls_video_keyframe_args("av1_rkmpp", 4, Some(23_976))
            .into_iter()
            .map(|arg| arg.to_string_lossy().to_string())
            .collect::<Vec<_>>();

        assert!(args.windows(2).any(|pair| pair == ["-g:v:0", "96"]));
        assert!(!args.iter().any(|arg| arg == "-force_key_frames:0"));
    }

    #[test]
    fn hls_video_keyframe_args_match_jellyfin_software_encoder_shape() {
        let args = hls_video_keyframe_args("libx264", 4, Some(23_976))
            .into_iter()
            .map(|arg| arg.to_string_lossy().to_string())
            .collect::<Vec<_>>();

        assert!(
            args.windows(2)
                .any(|pair| pair == ["-force_key_frames:0", "expr:gte(t,n_forced*4)"])
        );
        assert!(
            args.windows(2)
                .any(|pair| pair == ["-sc_threshold:v:0", "0"])
        );
        assert!(!args.iter().any(|arg| arg == "-g:v:0"));
    }

    #[test]
    fn hls_video_keyframe_args_match_jellyfin_hardware_gop_shape() {
        let args = hls_video_keyframe_args("h264_rkmpp", 4, Some(23_976))
            .into_iter()
            .map(|arg| arg.to_string_lossy().to_string())
            .collect::<Vec<_>>();

        assert!(args.windows(2).any(|pair| pair == ["-g:v:0", "96"]));
        assert!(
            args.windows(2)
                .any(|pair| pair == ["-keyint_min:v:0", "96"])
        );
        assert!(!args.iter().any(|arg| arg == "-force_key_frames:0"));
    }

    #[test]
    fn hardware_decoder_for_acceleration_matches_jellyfin_decoder_names() {
        let supported_decoders = vec![
            "h264_qsv".to_string(),
            "hevc_qsv".to_string(),
            "h264_cuvid".to_string(),
            "hevc_cuvid".to_string(),
            "hevc_rkmpp".to_string(),
            "mpeg2_rkmpp".to_string(),
        ];

        assert_eq!(
            hardware_decoder_for_acceleration(
                MediaHardwareAcceleration::Qsv,
                "h265",
                &supported_decoders
            ),
            Some("hevc_qsv")
        );
        assert_eq!(
            hardware_decoder_for_acceleration(
                MediaHardwareAcceleration::Nvenc,
                "avc",
                &supported_decoders
            ),
            Some("h264_cuvid")
        );
        assert_eq!(
            hardware_decoder_for_acceleration(
                MediaHardwareAcceleration::Rkmpp,
                "h265",
                &supported_decoders
            ),
            Some("hevc_rkmpp")
        );
        assert_eq!(
            hardware_decoder_for_acceleration(
                MediaHardwareAcceleration::Rkmpp,
                "mpeg2",
                &supported_decoders
            ),
            Some("mpeg2_rkmpp")
        );
        assert_eq!(
            hardware_decoder_for_acceleration(
                MediaHardwareAcceleration::Vaapi,
                "h264",
                &supported_decoders
            ),
            None
        );
    }
}
