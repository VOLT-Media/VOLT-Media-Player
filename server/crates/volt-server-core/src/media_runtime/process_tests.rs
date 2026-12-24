use super::{
    FfmpegStreamWorkerBackend, ResolvedMediaTool, SEEK_ARTIFACT_ANALYZE_DURATION_US,
    SEEK_ARTIFACT_PROBE_SIZE_BYTES, run_ffmpeg_extract_font_attachments,
    seek_artifact_ffprobe_args,
};
use crate::config::AppConfig;
use crate::media_runtime::ffmpeg_args::{
    supported_hardware_decoders, supported_hardware_filters, supported_hardware_h264_accelerations,
};
use crate::media_runtime::stream::{
    HlsOutputAudioMode, HlsOutputVideoCodec, HlsSourceVideo, HlsWorkerPlan, StreamWorkerBackend,
};
use crate::media_runtime::subtitle::{
    SubtitleFontAttachment, SubtitleFontAttachmentExtractionRequest,
};
use std::path::PathBuf;
use volt_model::media_runtime::{
    HardwareAccelerationExecutionMode, HardwareAccelerationStackKind, MediaBackendCapabilities,
    MediaBackendKind, MediaBackendStatus, MediaHardwareAcceleration, MediaRuntimeState,
    TranscodeExecutionPath,
};
use volt_model::playback::model::PlaybackMethod;

#[test]
fn dolby_remux_preserves_configuration_and_uses_the_correct_sample_entry() {
    let backend = FfmpegStreamWorkerBackend::new(&AppConfig::default());
    for (profile, tag) in [(Some(5), "dvh1"), (Some(8), "hvc1"), (None, "hvc1")] {
        let compilation = backend
            .compile_hls_worker(&HlsWorkerPlan {
                method: PlaybackMethod::HlsRemux,
                source_path: PathBuf::from("/tmp/dolby.mkv"),
                work_dir: PathBuf::from("/tmp/dolby-test"),
                start_position_ms: 0,
                source_video: Some(HlsSourceVideo {
                    dovi_profile: profile,
                    codec: Some("hevc".into()),
                    profile: Some("main10".into()),
                    bit_depth: Some(10),
                    color_range: Some("hdr".into()),
                    color_range_type: Some("dovi".into()),
                    color_transfer: Some("smpte2084".into()),
                    frame_rate_millihz: Some(24_000),
                    is_interlaced: Some(false),
                    rotation_degrees: None,
                    is_anamorphic: Some(false),
                }),
                output_video_codec: HlsOutputVideoCodec::Hevc,
                target_video_ref_frames: None,
                target_video_level: None,
                target_video_width: None,
                target_video_height: None,
                target_video_bitrate_bps: None,
                output_audio_mode: HlsOutputAudioMode::Copy,
                target_audio_bitrate_bps: None,
                target_audio_sample_rate_hz: None,
                target_audio_channels: None,
                tone_map_hdr_to_sdr: false,
                selected_audio_track_index: Some(2),
                selected_subtitle_track: None,
                transcode_execution_path: None,
            })
            .unwrap();
        let args: Vec<_> = compilation
            .debug_args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert!(args.windows(2).any(|pair| pair == ["-tag:v", tag]));
        assert!(args.windows(2).any(|pair| pair == ["-c:a", "copy"]));
        assert!(args.windows(2).any(|pair| pair == ["-c:v", "copy"]));
        assert!(!args.iter().any(|arg| arg == "-ac" || arg == "-vf"));
        assert!(args.windows(2).any(|pair| pair == ["-map", "0:2"]));
        assert_eq!(
            args.iter().any(|arg| arg.contains("strict=unofficial")),
            profile.is_some()
        );
    }
}

#[test]
fn compile_hls_worker_uses_relative_output_paths_with_workdir() {
    let backend = FfmpegStreamWorkerBackend::new(&AppConfig::default());
    let work_dir = PathBuf::from("./data/playback/hls/test-session/hls_transcode");
    let compilation = backend
        .compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path: PathBuf::from("/tmp/source.mkv"),
            work_dir: work_dir.clone(),
            start_position_ms: 0,
            source_video: None,
            output_video_codec: HlsOutputVideoCodec::H264,
            target_video_ref_frames: None,
            target_video_level: None,
            target_video_width: None,
            target_video_height: None,
            target_video_bitrate_bps: None,
            output_audio_mode: HlsOutputAudioMode::Aac,
            target_audio_bitrate_bps: None,
            target_audio_sample_rate_hz: None,
            target_audio_channels: None,
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: None,
            selected_subtitle_track: None,
            transcode_execution_path: None,
        })
        .expect("compilation should succeed");

    assert_eq!(
        compilation.process.current_dir.as_deref(),
        Some(work_dir.as_path())
    );

    let debug_args = compilation
        .debug_args
        .iter()
        .map(|arg| arg.to_string_lossy().to_string())
        .collect::<Vec<_>>();

    assert!(debug_args.contains(&"segment_%05d.m4s".to_string()));
    assert!(debug_args.contains(&"variant.m3u8".to_string()));
    assert!(
        debug_args
            .windows(2)
            .any(|pair| pair == ["-map_metadata", "-1"])
    );
    assert!(
        debug_args
            .windows(2)
            .any(|pair| pair == ["-map_chapters", "-1"])
    );
    assert!(
        debug_args
            .windows(2)
            .any(|pair| pair == ["-max_muxing_queue_size", "128"])
    );
    assert!(debug_args.windows(2).any(|pair| pair == ["-threads", "0"]));
    assert!(
        debug_args
            .windows(2)
            .any(|pair| pair == ["-max_delay", "5000000"])
    );
    assert!(debug_args.iter().any(|arg| arg == "-copyts"));
    assert!(
        debug_args
            .windows(2)
            .any(|pair| pair == ["-avoid_negative_ts", "make_non_negative"])
    );
    assert!(
        debug_args
            .windows(2)
            .any(|pair| pair == ["-hls_list_size", "0"])
    );
    assert!(
        debug_args
            .windows(2)
            .any(|pair| pair == ["-hls_segment_options", "movflags=+frag_discont"])
    );
    assert!(
        !debug_args
            .iter()
            .any(|arg| arg.contains("/segment_%05d.m4s"))
    );
    assert!(!debug_args.iter().any(|arg| arg.ends_with("/variant.m3u8")));
}

#[test]
fn compile_hls_worker_starts_hls_sequence_from_seek_position() {
    let backend = FfmpegStreamWorkerBackend::new(&AppConfig::default());
    let compilation = backend
        .compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path: PathBuf::from("/tmp/source.mkv"),
            work_dir: PathBuf::from("/tmp/work"),
            start_position_ms: 12_500,
            source_video: None,
            output_video_codec: HlsOutputVideoCodec::H264,
            target_video_ref_frames: None,
            target_video_level: None,
            target_video_width: None,
            target_video_height: None,
            target_video_bitrate_bps: None,
            output_audio_mode: HlsOutputAudioMode::Aac,
            target_audio_bitrate_bps: None,
            target_audio_sample_rate_hz: None,
            target_audio_channels: None,
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: None,
            selected_subtitle_track: None,
            transcode_execution_path: None,
        })
        .expect("compilation should succeed");
    let debug_args = compilation
        .debug_args
        .iter()
        .map(|arg| arg.to_string_lossy().to_string())
        .collect::<Vec<_>>();

    assert!(debug_args.windows(2).any(|pair| pair == ["-ss", "12.500"]));
    assert!(debug_args.windows(2).any(|pair| pair == ["-hls_time", "2"]));
    assert!(
        debug_args
            .windows(2)
            .any(|pair| pair == ["-start_number", "7"])
    );
}

#[test]
fn compile_hls_worker_applies_target_video_bitrate() {
    let backend = FfmpegStreamWorkerBackend::new(&AppConfig::default());
    let compilation = backend
        .compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path: PathBuf::from("/tmp/source.mkv"),
            work_dir: PathBuf::from("/tmp/work"),
            start_position_ms: 0,
            source_video: None,
            output_video_codec: HlsOutputVideoCodec::H264,
            target_video_ref_frames: None,
            target_video_level: None,
            target_video_width: None,
            target_video_height: None,
            target_video_bitrate_bps: Some(4_000_000),
            output_audio_mode: HlsOutputAudioMode::Aac,
            target_audio_bitrate_bps: None,
            target_audio_sample_rate_hz: None,
            target_audio_channels: None,
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: None,
            selected_subtitle_track: None,
            transcode_execution_path: None,
        })
        .expect("compilation should succeed");
    let debug_args = compilation
        .debug_args
        .iter()
        .map(|arg| arg.to_string_lossy().to_string())
        .collect::<Vec<_>>();

    assert!(
        debug_args
            .windows(2)
            .any(|pair| pair == ["-maxrate", "4000000"])
    );
    assert!(
        debug_args
            .windows(2)
            .any(|pair| pair == ["-bufsize", "8000000"])
    );
}

#[test]
fn compile_hls_worker_can_copy_audio_during_video_transcode() {
    let backend = FfmpegStreamWorkerBackend::new(&AppConfig::default());
    let compilation = backend
        .compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path: PathBuf::from("/tmp/source.mkv"),
            work_dir: PathBuf::from("/tmp/work"),
            start_position_ms: 0,
            source_video: None,
            output_video_codec: HlsOutputVideoCodec::H264,
            target_video_ref_frames: None,
            target_video_level: None,
            target_video_width: None,
            target_video_height: None,
            target_video_bitrate_bps: None,
            output_audio_mode: HlsOutputAudioMode::Copy,
            target_audio_bitrate_bps: Some(160_000),
            target_audio_sample_rate_hz: Some(48_000),
            target_audio_channels: Some(2),
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: None,
            selected_subtitle_track: None,
            transcode_execution_path: None,
        })
        .expect("compilation should succeed");
    let debug_args = compilation
        .debug_args
        .iter()
        .map(|arg| arg.to_string_lossy().to_string())
        .collect::<Vec<_>>();

    assert!(debug_args.windows(2).any(|pair| pair == ["-c:a", "copy"]));
    assert!(!debug_args.windows(2).any(|pair| pair == ["-c:a", "aac"]));
    assert!(!debug_args.iter().any(|arg| arg == "-b:a"));
    assert!(!debug_args.iter().any(|arg| arg == "-ar"));
    assert!(!debug_args.iter().any(|arg| arg == "-ac"));
}

#[test]
fn compile_hls_worker_adds_tonemap_filter_for_hdr_to_sdr_plan() {
    let backend = tonemap_backend(MediaHardwareAcceleration::None, &[]);
    let video_filter = compile_tonemap_filter(&backend);

    assert!(video_filter.contains("tonemapx=tonemap=bt2390"));
    assert!(video_filter.contains("format=yuv420p"));
}

#[test]
fn compile_hls_worker_prefers_vaapi_tonemap_filter_when_available() {
    let backend = tonemap_backend(MediaHardwareAcceleration::Vaapi, &["tonemap_vaapi"]);
    let video_filter = compile_tonemap_filter(&backend);

    assert!(video_filter.contains("format=p010,hwupload,tonemap_vaapi"));
    assert!(!video_filter.contains("tonemapx"));
}

#[test]
fn compile_hls_worker_skips_hardware_tonemap_when_config_disabled() {
    let mut backend = tonemap_backend(MediaHardwareAcceleration::Vaapi, &["tonemap_vaapi"]);
    backend.hardware_tonemapping_enabled = false;
    let debug_args = compile_tonemap_debug_args(&backend);

    assert!(!debug_args.iter().any(|arg| arg.contains("tonemap_vaapi")));
    assert!(!debug_args.iter().any(|arg| arg.contains("tonemapx")));
    assert!(!debug_args.iter().any(|arg| arg.contains("tonemap=")));
}

#[test]
fn compile_hls_worker_prefers_qsv_tonemap_filter_when_available() {
    let backend = tonemap_backend(MediaHardwareAcceleration::Qsv, &["vpp_qsv"]);
    let video_filter = compile_tonemap_filter(&backend);

    assert!(video_filter.contains("format=p010,hwupload=extra_hw_frames=64,format=qsv"));
    assert!(video_filter.contains("vpp_qsv=tonemap=1"));
    assert!(!video_filter.contains("tonemapx"));
}

#[test]
fn compile_hls_worker_prefers_cuda_tonemap_filter_for_nvenc_when_available() {
    let backend = tonemap_backend(
        MediaHardwareAcceleration::Nvenc,
        &["tonemap_cuda", "hwupload_cuda"],
    );
    let video_filter = compile_tonemap_filter(&backend);

    assert!(video_filter.contains("hwupload_cuda,tonemap_cuda"));
    assert!(!video_filter.contains("tonemapx"));
}

fn nvenc_path(mode: HardwareAccelerationExecutionMode) -> Option<TranscodeExecutionPath> {
    Some(TranscodeExecutionPath {
        mode,
        stack_kind: Some(HardwareAccelerationStackKind::Nvenc),
        device_name: Some("nvenc".to_string()),
        device_path: None,
    })
}

fn value_after<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    let index = args.iter().position(|arg| arg == name)?;
    args.get(index + 1).map(String::as_str)
}

#[test]
fn compile_hls_worker_converts_hdr_with_libplacebo_on_nvenc() {
    let backend = tonemap_backend(
        MediaHardwareAcceleration::None,
        &["libplacebo", "scale_cuda", "hwupload_cuda"],
    );
    let args = compile_tonemap_debug_args_with(&backend, |plan| {
        plan.target_video_width = Some(1920);
        plan.target_video_height = Some(1080);
        plan.transcode_execution_path = nvenc_path(HardwareAccelerationExecutionMode::FullHardware);
    });

    let filter = value_after(&args, "-vf").expect("video filter");
    assert!(filter.starts_with(
        "scale_cuda=w=1920:h=1080:format=p010,hwdownload,format=p010,libplacebo=format=yuv420p:"
    ));
    assert!(!filter.contains("tonemapx"));
    assert_eq!(value_after(&args, "-filter_hw_device"), Some("vulkan"));
    assert_eq!(value_after(&args, "-hwaccel_output_format"), Some("cuda"));
    assert!(args.windows(2).any(|pair| pair == ["-c:v", "h264_nvenc"]));
    assert!(!args.iter().any(|arg| arg == "hevc_cuvid"));
}

#[test]
fn compile_hls_worker_uploads_software_frames_to_libplacebo() {
    let backend = tonemap_backend(MediaHardwareAcceleration::None, &["libplacebo"]);
    let args = compile_tonemap_debug_args_with(&backend, |plan| {
        plan.target_video_width = Some(1920);
        plan.target_video_height = Some(1080);
        plan.transcode_execution_path =
            nvenc_path(HardwareAccelerationExecutionMode::EncodeOnlyHybrid);
    });

    let filter = value_after(&args, "-vf").expect("video filter");
    assert!(filter.starts_with("libplacebo=w=1920:h=1080:format=yuv420p:"));
    assert!(!args.iter().any(|arg| arg == "-hwaccel"));
}

#[test]
fn compile_hls_worker_leaves_libplacebo_out_of_other_conversions() {
    let backend = tonemap_backend(
        MediaHardwareAcceleration::None,
        &["libplacebo", "tonemap_cuda", "hwupload_cuda"],
    );
    let with_cuda_filter = compile_tonemap_debug_args_with(&backend, |plan| {
        plan.transcode_execution_path = nvenc_path(HardwareAccelerationExecutionMode::FullHardware);
    });
    assert!(!with_cuda_filter.iter().any(|arg| arg.contains("libplacebo")));

    let backend = tonemap_backend(MediaHardwareAcceleration::None, &["libplacebo"]);
    let software = compile_tonemap_debug_args_with(&backend, |plan| {
        plan.transcode_execution_path = Some(TranscodeExecutionPath::software());
    });
    assert!(value_after(&software, "-vf").is_some_and(|filter| filter.contains("tonemapx")));

    let sdr = compile_tonemap_debug_args_with(&backend, |plan| {
        plan.tone_map_hdr_to_sdr = false;
        plan.transcode_execution_path = nvenc_path(HardwareAccelerationExecutionMode::FullHardware);
    });
    assert!(!sdr.iter().any(|arg| arg.contains("libplacebo") || arg.contains("vulkan")));
}

#[test]
fn compile_hls_worker_prefers_videotoolbox_scale_tonemap_when_available() {
    let backend = tonemap_backend(MediaHardwareAcceleration::VideoToolbox, &["scale_vt"]);
    let video_filter = compile_tonemap_filter(&backend);

    assert!(video_filter.contains("scale_vt=color_matrix=bt709"));
    assert!(!video_filter.contains("tonemapx"));
}

#[test]
fn compile_hls_worker_maps_rkmpp_decode_through_opencl_tonemap() {
    let mut backend =
        hardware_decode_backend(MediaHardwareAcceleration::Rkmpp, &["hevc_rkmpp"], &["hevc"]);
    backend.status.capabilities.can_tonemap_hdr_to_sdr = true;
    backend.status.capabilities.supported_hardware_filters = vec!["tonemap_opencl".to_string()];
    let compilation = backend
        .compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path: PathBuf::from("/tmp/source.mkv"),
            work_dir: PathBuf::from("/tmp/volt-hls"),
            start_position_ms: 0,
            source_video: Some(HlsSourceVideo {
                dovi_profile: None,
                codec: Some("hevc".to_string()),
                profile: None,
                bit_depth: Some(10),
                color_range: Some("hdr".to_string()),
                color_range_type: Some("hdr10".to_string()),
                color_transfer: Some("smpte2084".to_string()),
                frame_rate_millihz: Some(24_000),
                is_interlaced: Some(false),
                rotation_degrees: None,
                is_anamorphic: Some(false),
            }),
            output_video_codec: HlsOutputVideoCodec::H264,
            target_video_ref_frames: None,
            target_video_level: None,
            target_video_width: None,
            target_video_height: None,
            target_video_bitrate_bps: None,
            output_audio_mode: HlsOutputAudioMode::Aac,
            target_audio_bitrate_bps: None,
            target_audio_sample_rate_hz: None,
            target_audio_channels: None,
            tone_map_hdr_to_sdr: true,
            selected_audio_track_index: None,
            selected_subtitle_track: None,
            transcode_execution_path: None,
        })
        .expect("compilation should succeed");
    let debug_args = compilation
        .debug_args
        .iter()
        .map(|arg| arg.to_string_lossy().to_string())
        .collect::<Vec<_>>();

    assert!(
        debug_args
            .windows(2)
            .any(|pair| pair == ["-vf", "hwmap=derive_device=opencl,tonemap_opencl=format=nv12:p=bt709:t=bt709:m=bt709:tonemap=bt2390:peak=100:desat=0,hwmap=derive_device=rkmpp:reverse=1,format=drm_prime"])
    );
}

#[test]
fn compile_hls_worker_selects_supported_qsv_decoder_before_input() {
    let backend = hardware_decode_backend(
        MediaHardwareAcceleration::Qsv,
        &["h264_qsv", "hevc_qsv"],
        &["h264", "hevc"],
    );
    let compilation = backend
        .compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path: PathBuf::from("/tmp/source.mkv"),
            work_dir: PathBuf::from("/tmp/volt-hls"),
            start_position_ms: 0,
            source_video: Some(HlsSourceVideo {
                dovi_profile: None,
                codec: Some("avc".to_string()),
                profile: None,
                bit_depth: Some(8),
                color_range: None,
                color_range_type: None,
                color_transfer: None,
                frame_rate_millihz: Some(24_000),
                is_interlaced: Some(false),
                rotation_degrees: None,
                is_anamorphic: Some(false),
            }),
            output_video_codec: HlsOutputVideoCodec::H264,
            target_video_ref_frames: None,
            target_video_level: None,
            target_video_width: None,
            target_video_height: None,
            target_video_bitrate_bps: None,
            output_audio_mode: HlsOutputAudioMode::Aac,
            target_audio_bitrate_bps: None,
            target_audio_sample_rate_hz: None,
            target_audio_channels: None,
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: None,
            selected_subtitle_track: None,
            transcode_execution_path: None,
        })
        .expect("compilation should succeed");
    let debug_args = compilation
        .debug_args
        .iter()
        .map(|arg| arg.to_string_lossy().to_string())
        .collect::<Vec<_>>();
    let decoder_index = debug_args
        .windows(2)
        .position(|window| window == ["-c:v", "h264_qsv"])
        .expect("QSV decoder should be selected");
    let input_index = debug_args
        .iter()
        .position(|arg| arg == "-i")
        .expect("input arg should be present");

    assert!(decoder_index < input_index);
}

#[test]
fn compile_hls_worker_uses_cuda_unsafe_output_when_nvdec_feeds_nvenc() {
    let backend =
        hardware_decode_backend(MediaHardwareAcceleration::Nvenc, &["h264_cuvid"], &["h264"]);
    let compilation = backend
        .compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path: PathBuf::from("/tmp/source.mkv"),
            work_dir: PathBuf::from("/tmp/volt-hls"),
            start_position_ms: 0,
            source_video: Some(HlsSourceVideo {
                dovi_profile: None,
                codec: Some("h264".to_string()),
                profile: None,
                bit_depth: Some(8),
                color_range: None,
                color_range_type: None,
                color_transfer: None,
                frame_rate_millihz: Some(24_000),
                is_interlaced: Some(false),
                rotation_degrees: None,
                is_anamorphic: Some(false),
            }),
            output_video_codec: HlsOutputVideoCodec::H264,
            target_video_ref_frames: None,
            target_video_level: None,
            target_video_width: None,
            target_video_height: None,
            target_video_bitrate_bps: None,
            output_audio_mode: HlsOutputAudioMode::Aac,
            target_audio_bitrate_bps: None,
            target_audio_sample_rate_hz: None,
            target_audio_channels: None,
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: None,
            selected_subtitle_track: None,
            transcode_execution_path: None,
        })
        .expect("compilation should succeed");
    let debug_args = compilation
        .debug_args
        .iter()
        .map(|arg| arg.to_string_lossy().to_string())
        .collect::<Vec<_>>();
    let flags_index = debug_args
        .windows(2)
        .position(|window| window == ["-hwaccel_flags", "+unsafe_output"])
        .expect("CUDA hardware-surface decode should avoid the extra internal copy");
    let input_index = debug_args
        .iter()
        .position(|arg| arg == "-i")
        .expect("input arg should be present");

    assert!(flags_index < input_index);
    assert!(
        debug_args
            .windows(2)
            .any(|pair| pair == ["-hwaccel_output_format", "cuda"])
    );
    assert!(
        debug_args
            .windows(2)
            .any(|pair| pair == ["-c:v", "h264_cuvid"])
    );
    assert!(
        debug_args
            .windows(2)
            .any(|pair| pair == ["-c:v", "h264_nvenc"])
    );
}

#[test]
fn compile_hls_worker_allows_h264_baseline_profile_mismatch_for_vaapi() {
    let backend = hardware_decode_backend(MediaHardwareAcceleration::Vaapi, &[], &["h264"]);
    let compilation = backend
        .compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path: PathBuf::from("/tmp/source.mkv"),
            work_dir: PathBuf::from("/tmp/volt-hls"),
            start_position_ms: 0,
            source_video: Some(HlsSourceVideo {
                dovi_profile: None,
                codec: Some("h264".to_string()),
                profile: Some("baseline".to_string()),
                bit_depth: Some(8),
                color_range: None,
                color_range_type: None,
                color_transfer: None,
                frame_rate_millihz: Some(24_000),
                is_interlaced: Some(false),
                rotation_degrees: None,
                is_anamorphic: Some(false),
            }),
            output_video_codec: HlsOutputVideoCodec::H264,
            target_video_ref_frames: None,
            target_video_level: None,
            target_video_width: None,
            target_video_height: None,
            target_video_bitrate_bps: None,
            output_audio_mode: HlsOutputAudioMode::Aac,
            target_audio_bitrate_bps: None,
            target_audio_sample_rate_hz: None,
            target_audio_channels: None,
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: None,
            selected_subtitle_track: None,
            transcode_execution_path: None,
        })
        .expect("compilation should succeed");
    let debug_args = compilation
        .debug_args
        .iter()
        .map(|arg| arg.to_string_lossy().to_string())
        .collect::<Vec<_>>();
    let flags_index = debug_args
        .windows(2)
        .position(|window| window == ["-hwaccel_flags", "+allow_profile_mismatch"])
        .expect("VAAPI H.264 baseline decode should allow profile mismatch");
    let input_index = debug_args
        .iter()
        .position(|arg| arg == "-i")
        .expect("input arg should be present");

    assert!(flags_index < input_index);
    assert!(
        debug_args
            .windows(2)
            .any(|pair| pair == ["-hwaccel", "vaapi"])
    );
}

#[test]
fn compile_hls_worker_aligns_software_transcode_keyframes_to_hls_segments() {
    let backend = hardware_decode_backend(MediaHardwareAcceleration::None, &[], &[]);
    let compilation = backend
        .compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path: PathBuf::from("/tmp/source.mkv"),
            work_dir: PathBuf::from("/tmp/volt-hls"),
            start_position_ms: 0,
            source_video: Some(HlsSourceVideo {
                dovi_profile: None,
                codec: Some("h264".to_string()),
                profile: None,
                bit_depth: Some(8),
                color_range: None,
                color_range_type: None,
                color_transfer: None,
                frame_rate_millihz: Some(24_000),
                is_interlaced: Some(false),
                rotation_degrees: None,
                is_anamorphic: Some(false),
            }),
            output_video_codec: HlsOutputVideoCodec::H264,
            target_video_ref_frames: None,
            target_video_level: None,
            target_video_width: None,
            target_video_height: None,
            target_video_bitrate_bps: None,
            output_audio_mode: HlsOutputAudioMode::Aac,
            target_audio_bitrate_bps: None,
            target_audio_sample_rate_hz: None,
            target_audio_channels: None,
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: None,
            selected_subtitle_track: None,
            transcode_execution_path: None,
        })
        .expect("compilation should succeed");
    let debug_args = compilation
        .debug_args
        .iter()
        .map(|arg| arg.to_string_lossy().to_string())
        .collect::<Vec<_>>();

    assert!(
        debug_args
            .windows(2)
            .any(|pair| pair == ["-force_key_frames:0", "expr:gte(t,n_forced*2)"])
    );
    assert!(
        debug_args
            .windows(2)
            .any(|pair| pair == ["-sc_threshold:v:0", "0"])
    );
}

#[test]
fn compile_hls_worker_aligns_v4l2m2m_keyframes_with_forced_keyframes_and_gop_bounds() {
    let backend =
        hardware_decode_backend(MediaHardwareAcceleration::V4l2m2m, &["h264_v4l2m2m"], &[]);
    let compilation = backend
        .compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path: PathBuf::from("/tmp/source.mkv"),
            work_dir: PathBuf::from("/tmp/volt-hls"),
            start_position_ms: 0,
            source_video: Some(HlsSourceVideo {
                dovi_profile: None,
                codec: Some("h264".to_string()),
                profile: None,
                bit_depth: Some(8),
                color_range: None,
                color_range_type: None,
                color_transfer: None,
                frame_rate_millihz: Some(24_000),
                is_interlaced: Some(false),
                rotation_degrees: None,
                is_anamorphic: Some(false),
            }),
            output_video_codec: HlsOutputVideoCodec::H264,
            target_video_ref_frames: None,
            target_video_level: None,
            target_video_width: None,
            target_video_height: None,
            target_video_bitrate_bps: None,
            output_audio_mode: HlsOutputAudioMode::Aac,
            target_audio_bitrate_bps: None,
            target_audio_sample_rate_hz: None,
            target_audio_channels: None,
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: None,
            selected_subtitle_track: None,
            transcode_execution_path: None,
        })
        .expect("compilation should succeed");
    let debug_args = compilation
        .debug_args
        .iter()
        .map(|arg| arg.to_string_lossy().to_string())
        .collect::<Vec<_>>();

    assert!(debug_args.windows(2).any(|pair| pair == ["-g:v:0", "48"]));
    assert!(
        debug_args
            .windows(2)
            .any(|pair| pair == ["-keyint_min:v:0", "48"])
    );
    assert!(
        debug_args
            .windows(2)
            .any(|pair| pair == ["-force_key_frames:0", "expr:gte(t,n_forced*2)"])
    );
}

#[test]
fn compile_hls_worker_selects_supported_rkmpp_decoder_before_input() {
    let mut backend =
        hardware_decode_backend(MediaHardwareAcceleration::Rkmpp, &["hevc_rkmpp"], &["hevc"]);
    backend.status.capabilities.supported_hardware_filters = vec!["vpp_rkrga".to_string()];
    let compilation = backend
        .compile_hls_worker(&HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path: PathBuf::from("/tmp/source.mkv"),
            work_dir: PathBuf::from("/tmp/volt-hls"),
            start_position_ms: 0,
            source_video: Some(HlsSourceVideo {
                dovi_profile: None,
                codec: Some("h265".to_string()),
                profile: None,
                bit_depth: Some(10),
                color_range: None,
                color_range_type: None,
                color_transfer: None,
                frame_rate_millihz: Some(24_000),
                is_interlaced: Some(false),
                rotation_degrees: None,
                is_anamorphic: Some(false),
            }),
            output_video_codec: HlsOutputVideoCodec::H264,
            target_video_ref_frames: None,
            target_video_level: None,
            target_video_width: Some(1280),
            target_video_height: Some(720),
            target_video_bitrate_bps: None,
            output_audio_mode: HlsOutputAudioMode::Aac,
            target_audio_bitrate_bps: None,
            target_audio_sample_rate_hz: None,
            target_audio_channels: None,
            tone_map_hdr_to_sdr: false,
            selected_audio_track_index: None,
            selected_subtitle_track: None,
            transcode_execution_path: None,
        })
        .expect("compilation should succeed");
    let debug_args = compilation
        .debug_args
        .iter()
        .map(|arg| arg.to_string_lossy().to_string())
        .collect::<Vec<_>>();
    let decoder_index = debug_args
        .windows(2)
        .position(|window| window == ["-c:v", "hevc_rkmpp"])
        .expect("RKMPP decoder should be selected");
    let input_index = debug_args
        .iter()
        .position(|arg| arg == "-i")
        .expect("input arg should be present");

    assert!(
        debug_args
            .windows(2)
            .any(|pair| pair == ["-hwaccel", "rkmpp"])
    );
    assert!(
        debug_args
            .windows(2)
            .any(|pair| pair == ["-hwaccel_output_format", "drm_prime"])
    );
    assert!(
        debug_args
            .windows(2)
            .any(|pair| pair == ["-vf", "vpp_rkrga=w=1280:h=720:format=nv12"])
    );
    assert!(decoder_index < input_index);
}

#[test]
fn compile_hls_worker_initializes_jellyfin_hardware_encoder_devices() {
    for (acceleration, encoder, device_arg, filter_device) in [
        (
            MediaHardwareAcceleration::Nvenc,
            "h264_nvenc",
            "cuda=cuda:0",
            Some("cuda"),
        ),
        (
            MediaHardwareAcceleration::Amf,
            "h264_amf",
            "d3d11va=d3d11va:0,vendor=0x1002",
            None,
        ),
        (
            MediaHardwareAcceleration::Vaapi,
            "h264_vaapi",
            "vaapi=va:/dev/dri/renderD128",
            Some("va"),
        ),
        (
            MediaHardwareAcceleration::VideoToolbox,
            "h264_videotoolbox",
            "videotoolbox=videotoolbox",
            None,
        ),
        (
            MediaHardwareAcceleration::Rkmpp,
            "h264_rkmpp",
            "rkmpp=rkmpp",
            None,
        ),
    ] {
        let backend = hardware_decode_backend(acceleration, &[], &[]);
        let compilation = backend
            .compile_hls_worker(&HlsWorkerPlan {
                method: PlaybackMethod::HlsTranscode,
                source_path: PathBuf::from("/tmp/source.mkv"),
                work_dir: PathBuf::from("/tmp/volt-hls"),
                start_position_ms: 0,
                source_video: None,
                output_video_codec: HlsOutputVideoCodec::H264,
                target_video_ref_frames: None,
                target_video_level: None,
                target_video_width: None,
                target_video_height: None,
                target_video_bitrate_bps: None,
                output_audio_mode: HlsOutputAudioMode::Aac,
                target_audio_bitrate_bps: None,
                target_audio_sample_rate_hz: None,
                target_audio_channels: None,
                tone_map_hdr_to_sdr: false,
                selected_audio_track_index: None,
                selected_subtitle_track: None,
                transcode_execution_path: None,
            })
            .expect("compilation should succeed");
        let debug_args = compilation
            .debug_args
            .iter()
            .map(|arg| arg.to_string_lossy().to_string())
            .collect::<Vec<_>>();

        assert!(
            debug_args
                .windows(2)
                .any(|pair| pair == ["-init_hw_device", device_arg]),
            "{acceleration:?} should initialize its Jellyfin hardware device"
        );
        if let Some(filter_device) = filter_device {
            assert!(
                debug_args
                    .windows(2)
                    .any(|pair| pair == ["-filter_hw_device", filter_device]),
                "{acceleration:?} should select its ffmpeg filter hardware device"
            );
        }
        assert!(
            debug_args.windows(2).any(|pair| pair == ["-c:v", encoder]),
            "{acceleration:?} should use the matching hardware encoder"
        );
    }
}

fn tonemap_backend(
    hardware_acceleration: MediaHardwareAcceleration,
    supported_hardware_filters: &[&str],
) -> FfmpegStreamWorkerBackend {
    FfmpegStreamWorkerBackend {
        ffmpeg: ResolvedMediaTool {
            path: Some(PathBuf::from("/tmp/ffmpeg")),
            resolution_error: None,
        },
        status: MediaBackendStatus {
            state: MediaRuntimeState::Ready,
            backend_kind: MediaBackendKind::FfmpegProcess,
            binary_path: Some("/tmp/ffmpeg".to_string()),
            version: None,
            hardware_acceleration,
            capabilities: MediaBackendCapabilities {
                can_tonemap_hdr_to_sdr: true,
                can_software_tonemap_hdr_to_sdr: hardware_acceleration
                    == MediaHardwareAcceleration::None,
                supported_hardware_filters: supported_hardware_filters
                    .iter()
                    .map(|filter| (*filter).to_string())
                    .collect(),
                supported_software_filters: (hardware_acceleration
                    == MediaHardwareAcceleration::None)
                    .then(|| vec!["tonemapx".to_string()])
                    .unwrap_or_default(),
                ..MediaBackendCapabilities::default()
            },
            last_error_summary: None,
        },
        hardware_acceleration,
        hardware_encoding_enabled: hardware_acceleration != MediaHardwareAcceleration::None,
        hardware_tonemapping_enabled: hardware_acceleration != MediaHardwareAcceleration::None,
        hardware_decoding_enabled: false,
        hardware_decoding_codecs: Vec::new(),
        vaapi_device: PathBuf::from("/dev/dri/renderD128"),
        qsv_device: None,
        cuda_device_index: 0,
        d3d11va_device_index: 0,
    }
}

fn hardware_decode_backend(
    hardware_acceleration: MediaHardwareAcceleration,
    supported_hardware_decoders: &[&str],
    hardware_decoding_codecs: &[&str],
) -> FfmpegStreamWorkerBackend {
    FfmpegStreamWorkerBackend {
        ffmpeg: ResolvedMediaTool {
            path: Some(PathBuf::from("/tmp/ffmpeg")),
            resolution_error: None,
        },
        status: MediaBackendStatus {
            state: MediaRuntimeState::Ready,
            backend_kind: MediaBackendKind::FfmpegProcess,
            binary_path: Some("/tmp/ffmpeg".to_string()),
            version: None,
            hardware_acceleration,
            capabilities: MediaBackendCapabilities {
                can_hls_remux: true,
                can_hls_transcode: true,
                can_hardware_accelerate_hls_transcode: true,
                supported_hardware_decoders: supported_hardware_decoders
                    .iter()
                    .map(|decoder| (*decoder).to_string())
                    .collect(),
                ..MediaBackendCapabilities::default()
            },
            last_error_summary: None,
        },
        hardware_acceleration,
        hardware_encoding_enabled: true,
        hardware_tonemapping_enabled: true,
        hardware_decoding_enabled: true,
        hardware_decoding_codecs: hardware_decoding_codecs
            .iter()
            .map(|codec| (*codec).to_string())
            .collect(),
        vaapi_device: PathBuf::from("/dev/dri/renderD128"),
        qsv_device: None,
        cuda_device_index: 0,
        d3d11va_device_index: 0,
    }
}

fn compile_tonemap_filter(backend: &FfmpegStreamWorkerBackend) -> String {
    let debug_args = compile_tonemap_debug_args(backend);
    debug_args
        .windows(2)
        .find_map(|window| (window[0] == "-vf").then(|| window[1].clone()))
        .expect("HDR to SDR plan should emit a video filter")
}

fn compile_tonemap_debug_args(backend: &FfmpegStreamWorkerBackend) -> Vec<String> {
    compile_tonemap_debug_args_with(backend, |_| {})
}

fn compile_tonemap_debug_args_with(
    backend: &FfmpegStreamWorkerBackend,
    change: impl FnOnce(&mut HlsWorkerPlan),
) -> Vec<String> {
    let mut plan = HlsWorkerPlan {
            method: PlaybackMethod::HlsTranscode,
            source_path: PathBuf::from("/tmp/source.mkv"),
            work_dir: PathBuf::from("/tmp/work"),
            start_position_ms: 0,
            source_video: Some(HlsSourceVideo {
                dovi_profile: None,
                codec: Some("hevc".to_string()),
                profile: None,
                bit_depth: Some(10),
                color_range: Some("hdr".to_string()),
                color_range_type: Some("hdr10".to_string()),
                color_transfer: Some("smpte2084".to_string()),
                frame_rate_millihz: Some(24_000),
                is_interlaced: Some(false),
                rotation_degrees: None,
                is_anamorphic: Some(false),
            }),
            output_video_codec: HlsOutputVideoCodec::H264,
            target_video_ref_frames: None,
            target_video_level: None,
            target_video_width: None,
            target_video_height: None,
            target_video_bitrate_bps: None,
            output_audio_mode: HlsOutputAudioMode::Aac,
            target_audio_bitrate_bps: None,
            target_audio_sample_rate_hz: None,
            target_audio_channels: None,
            tone_map_hdr_to_sdr: true,
            selected_audio_track_index: None,
            selected_subtitle_track: None,
            transcode_execution_path: None,
    };
    change(&mut plan);
    backend
        .compile_hls_worker(&plan)
        .expect("compilation should succeed")
        .debug_args
        .iter()
        .map(|arg| arg.to_string_lossy().to_string())
        .collect()
}

#[test]
fn seek_artifact_ffprobe_argv_sets_analysis_caps() {
    let args = seek_artifact_ffprobe_args(PathBuf::from("/tmp/source.mkv").as_path());
    assert!(args.windows(2).any(|window| {
        window
            == [
                "-analyzeduration".to_string(),
                SEEK_ARTIFACT_ANALYZE_DURATION_US.to_string(),
            ]
    }));
    assert!(args.windows(2).any(|window| {
        window
            == [
                "-probesize".to_string(),
                SEEK_ARTIFACT_PROBE_SIZE_BYTES.to_string(),
            ]
    }));
}

#[cfg(unix)]
#[test]
fn subtitle_font_attachment_extraction_tolerates_attachment_only_exit_code() -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;

    let temp = tempfile::tempdir()?;
    let ffmpeg_path = temp.path().join("ffmpeg");
    std::fs::write(
        &ffmpeg_path,
        r#"#!/bin/sh
printf '%s\n' "$@" > "$0.args"
while [ "$#" -gt 0 ]; do
  case "$1" in
-dump_attachment:*)
  shift
  mkdir -p "$(dirname "$1")"
  printf 'font' > "$1"
  ;;
  esac
  shift || true
done
exit 1
"#,
    )?;
    let mut permissions = std::fs::metadata(&ffmpeg_path)?.permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&ffmpeg_path, permissions)?;
    let source_path = temp.path().join("source.mks");
    std::fs::write(&source_path, b"subtitle")?;
    let font_path = temp.path().join("fonts").join("Arial.ttf");

    run_ffmpeg_extract_font_attachments(
        &ffmpeg_path,
        &SubtitleFontAttachmentExtractionRequest {
            source_path,
            attachments: vec![SubtitleFontAttachment {
                stream_index: 5,
                output_path: font_path.clone(),
            }],
            has_video_or_audio_streams: false,
        },
        std::time::Duration::from_secs(5),
    )?;
    let args_path = PathBuf::from(format!("{}.args", ffmpeg_path.display()));
    let args = std::fs::read_to_string(args_path)?;
    let args = args.lines().collect::<Vec<_>>();
    let font_path = font_path.display().to_string();

    assert!(
        args.windows(2)
            .any(|window| window == ["-dump_attachment:5", font_path.as_str()])
    );
    assert!(!args.windows(2).any(|window| window == ["-f", "null"]));
    Ok(())
}

#[test]
fn supported_hardware_h264_accelerations_matches_jellyfin_families() {
    let encoders = "
        V..... h264_amf           AMD AMF H.264 encoder
        V..... h264_qsv           H.264 / AVC / MPEG-4 AVC / MPEG-4 part 10 (Intel Quick Sync Video acceleration)
        V..... h264_nvenc         NVIDIA NVENC H.264 encoder
        V..... h264_v4l2m2m       V4L2 mem2mem H.264 encoder wrapper
        V..... h264_vaapi         H.264/AVC (VAAPI)
        V..... h264_videotoolbox  VideoToolbox H.264 Encoder
        V..... h264_rkmpp         Rockchip MPP H.264 encoder
    ";

    assert_eq!(
        supported_hardware_h264_accelerations(encoders),
        vec![
            MediaHardwareAcceleration::Amf,
            MediaHardwareAcceleration::Qsv,
            MediaHardwareAcceleration::Nvenc,
            MediaHardwareAcceleration::V4l2m2m,
            MediaHardwareAcceleration::Vaapi,
            MediaHardwareAcceleration::VideoToolbox,
            MediaHardwareAcceleration::Rkmpp,
        ]
    );
}

#[test]
fn hardware_decoder_and_filter_capabilities_match_jellyfin_validator_families() {
    let decoders = "
        V..... h264_qsv
        V..... hevc_qsv
        V..... av1_qsv
        V..... h264_cuvid
        V..... hevc_cuvid
        V..... av1_cuvid
        V..... h264_rkmpp
        V..... hevc_rkmpp
        V..... av1_rkmpp
    ";
    let filters = "
        ... scale_qsv
        ... tonemap_cuda
        ... overlay_opencl
        ... tonemap_vaapi
        ... libplacebo
        ... scale_vulkan
        ... scale_vt
        ... tonemap_videotoolbox
        ... vpp_rkrga
    ";

    assert_eq!(
        supported_hardware_decoders(decoders),
        vec![
            "h264_qsv".to_string(),
            "hevc_qsv".to_string(),
            "av1_qsv".to_string(),
            "h264_cuvid".to_string(),
            "hevc_cuvid".to_string(),
            "av1_cuvid".to_string(),
            "h264_rkmpp".to_string(),
            "hevc_rkmpp".to_string(),
            "av1_rkmpp".to_string(),
        ]
    );
    assert_eq!(
        supported_hardware_filters(filters),
        vec![
            "scale_qsv".to_string(),
            "tonemap_cuda".to_string(),
            "overlay_opencl".to_string(),
            "tonemap_vaapi".to_string(),
            "libplacebo".to_string(),
            "scale_vulkan".to_string(),
            "scale_vt".to_string(),
            "tonemap_videotoolbox".to_string(),
            "vpp_rkrga".to_string(),
        ]
    );
}
