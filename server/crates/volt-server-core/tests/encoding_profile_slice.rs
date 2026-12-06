use anyhow::{Context, Result, ensure};
use std::path::{Path, PathBuf};
use std::process::Command;
use volt_model::media_runtime::{
    EncodingProfile, HardwareAccelerationExecutionMode, HardwareAccelerationPolicyMode,
    HardwareAccelerationStackKind, TranscodeExecutionPath,
};
use volt_model::playback::model::PlaybackMethod;
use volt_server_core::AppConfig;
use volt_server_core::media_runtime::stream::{
    HlsOutputAudioMode, HlsOutputVideoCodec, HlsWorkerPlan,
};
use volt_server_core::transcode::service::TranscodeService;

fn plan(root: &Path) -> HlsWorkerPlan {
    HlsWorkerPlan {
        method: PlaybackMethod::HlsTranscode,
        source_path: root.join("source.mkv"),
        work_dir: root.join("output"),
        start_position_ms: 0,
        source_video: None,
        output_video_codec: HlsOutputVideoCodec::H264,
        target_video_ref_frames: Some(3),
        target_video_level: Some("4.1".into()),
        target_video_width: None,
        target_video_height: None,
        target_video_bitrate_bps: Some(500_000),
        output_audio_mode: HlsOutputAudioMode::Aac,
        target_audio_bitrate_bps: Some(128_000),
        target_audio_sample_rate_hz: None,
        target_audio_channels: Some(2),
        tone_map_hdr_to_sdr: false,
        selected_audio_track_index: None,
        selected_subtitle_track: None,
        transcode_execution_path: None,
    }
}

#[test]
fn saved_profile_reaches_primary_fallback_and_direct_compilation_without_changing_remux()
-> Result<()> {
    let root = tempfile::tempdir()?;
    let ffmpeg = root.path().join("ffmpeg");
    std::fs::write(&ffmpeg, [])?;
    let mut config = AppConfig::default();
    config.media_ffmpeg_path = Some(ffmpeg);
    config.media_tools_path_fallback_enabled = false;
    let service = TranscodeService::new(&config);
    let plan = plan(root.path());
    let mut remux = plan.clone();
    remux.method = PlaybackMethod::HlsRemux;
    let original_remux = service.compile_hls_worker(&remux)?.debug_args;
    for (profile, expected) in [
        (EncodingProfile::Normal, "veryfast"),
        (EncodingProfile::Performance, "ultrafast"),
        (EncodingProfile::Quality, "medium"),
    ] {
        service.hardware_acceleration().set_policy_with_profile(
            HardwareAccelerationPolicyMode::SoftwareOnly,
            None,
            None,
            Some(profile),
        )?;
        let primary = service
            .compile_hls_worker_with_derived_requirements(&plan)?
            .compilation;
        let fallback =
            service.compile_hls_worker_for_path(&plan, TranscodeExecutionPath::software())?;
        let direct = service.compile_hls_worker(&plan)?;
        for compiled in [primary, fallback, direct] {
            let args = compiled
                .debug_args
                .iter()
                .map(|s| s.to_string_lossy().into_owned())
                .collect::<Vec<_>>();
            assert!(args.windows(2).any(|pair| pair == ["-preset", expected]));
            assert_eq!(compiled.process.args, compiled.debug_args);
        }
        assert_eq!(
            service.compile_hls_worker(&remux)?.debug_args,
            original_remux
        );
    }
    Ok(())
}

fn run(mut command: Command) -> Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let output = command.output()?;
    ensure!(
        output.status.success(),
        "ffmpeg failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

/// Opt-in real playback fixture: never reads the user's media or database.
#[test]
#[ignore = "requires VOLT_TEST_FFMPEG_PATH; optionally VOLT_TEST_NVENC=1"]
fn real_profiles_encode_and_decode_hls() -> Result<()> {
    let ffmpeg =
        PathBuf::from(std::env::var("VOLT_TEST_FFMPEG_PATH").context("set VOLT_TEST_FFMPEG_PATH")?);
    let root = tempfile::tempdir()?;
    let mut generate = Command::new(&ffmpeg);
    generate
        .args([
            "-nostdin",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=24",
            "-t",
            "2",
            "-an",
            "-c:v",
            "ffv1",
        ])
        .arg(root.path().join("source.mkv"));
    run(generate)?;
    let mut config = AppConfig::default();
    config.media_ffmpeg_path = Some(ffmpeg.clone());
    let service = TranscodeService::new(&config);
    let mut paths = vec![("cpu", TranscodeExecutionPath::software())];
    if std::env::var("VOLT_TEST_NVENC").as_deref() == Ok("1") {
        paths.push((
            "nvidia",
            TranscodeExecutionPath {
                mode: HardwareAccelerationExecutionMode::EncodeOnlyHybrid,
                stack_kind: Some(HardwareAccelerationStackKind::Nvenc),
                device_name: None,
                device_path: None,
            },
        ));
    }
    for (device, path) in paths {
        for profile in [
            EncodingProfile::Normal,
            EncodingProfile::Performance,
            EncodingProfile::Quality,
        ] {
            service.hardware_acceleration().set_policy_with_profile(
                HardwareAccelerationPolicyMode::SoftwareOnly,
                None,
                None,
                Some(profile),
            )?;
            let mut plan = plan(root.path());
            plan.work_dir = root.path().join(format!("{device}-{}", profile.as_str()));
            std::fs::create_dir_all(&plan.work_dir)?;
            let compiled = service.compile_hls_worker_for_path(&plan, path.clone())?;
            let mut encode = Command::new(&compiled.process.program);
            encode
                .args(&compiled.process.args)
                .current_dir(compiled.process.current_dir.as_ref().unwrap());
            run(encode).with_context(|| format!("{device} {} encode", profile.as_str()))?;
            let manifest = plan.work_dir.join("variant.m3u8");
            ensure!(
                std::fs::read_to_string(&manifest)?.contains("#EXTINF:"),
                "missing video segments"
            );
            let mut decode = Command::new(&ffmpeg);
            decode
                .args(["-nostdin", "-v", "error", "-i"])
                .arg(manifest)
                .args(["-f", "null", "-"]);
            run(decode).with_context(|| format!("{device} {} decode", profile.as_str()))?;
            println!("{device} {}: encoded and decoded HLS", profile.as_str());
        }
    }
    Ok(())
}
