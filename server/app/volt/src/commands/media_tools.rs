use anyhow::Result;
use clap::{Args, Subcommand};
use volt_model::media_runtime::{
    MediaBackendStatus, MediaHardwareAcceleration, MediaRuntimeStatus,
};
use volt_server_core::App;

#[derive(Debug, Clone, Args)]
pub struct MediaToolsArgs {
    #[command(subcommand)]
    pub command: MediaToolsCommand,
}

#[derive(Debug, Clone, Subcommand)]
pub enum MediaToolsCommand {
    /// Show whether FFmpeg is ready and what it can do on this computer.
    Status,
    /// Test FFmpeg again from scratch, then show the result.
    Validate,
}

pub fn run(app: &App, args: MediaToolsArgs) -> Result<()> {
    let actor = app.system_actor();
    let status = match args.command {
        MediaToolsCommand::Status => app.media_runtime_status(&actor)?,
        MediaToolsCommand::Validate => app.validate_media_runtime_status(&actor)?,
    };
    print_status(&status);
    Ok(())
}

fn print_status(status: &MediaRuntimeStatus) {
    println!(
        "media_runtime state={} validated_at_ms={}",
        runtime_state(status),
        status.last_validated_at_ms
    );
    print_backend("probe", &status.probe);
    print_backend("subtitle_artifacts", &status.subtitle_artifacts);
    print_backend("stream_worker", &status.stream_worker);
}

fn print_backend(label: &str, status: &MediaBackendStatus) {
    println!(
        "{} state={} kind={} path={} version={} can_probe_sources={} can_extract_embedded_text_subtitles={} can_hls_remux={} can_hls_transcode={} can_hardware_accelerate_hls_transcode={} can_tonemap_hdr_to_sdr={} can_software_tonemap_hdr_to_sdr={} hardware_acceleration={} supported_hardware_accelerations={} supported_hardware_decoders={} supported_hardware_filters={} supported_software_filters={} supported_hls_transcode_video_codecs={} last_error={}",
        label,
        backend_state(status),
        backend_kind(status),
        status.binary_path.as_deref().unwrap_or("-"),
        status.version.as_deref().unwrap_or("-"),
        status.capabilities.can_probe_sources,
        status.capabilities.can_extract_embedded_text_subtitles,
        status.capabilities.can_hls_remux,
        status.capabilities.can_hls_transcode,
        status.capabilities.can_hardware_accelerate_hls_transcode,
        status.capabilities.can_tonemap_hdr_to_sdr,
        status.capabilities.can_software_tonemap_hdr_to_sdr,
        status.hardware_acceleration.as_str(),
        hardware_accelerations(&status.capabilities.supported_hardware_accelerations),
        string_list(&status.capabilities.supported_hardware_decoders),
        string_list(&status.capabilities.supported_hardware_filters),
        string_list(&status.capabilities.supported_software_filters),
        string_list(&status.capabilities.supported_hls_transcode_video_codecs),
        status.last_error_summary.as_deref().unwrap_or("-"),
    );
}

fn hardware_accelerations(values: &[MediaHardwareAcceleration]) -> String {
    if values.is_empty() {
        return "-".to_string();
    }
    values
        .iter()
        .map(|value| value.as_str())
        .collect::<Vec<_>>()
        .join(",")
}

fn string_list(values: &[String]) -> String {
    if values.is_empty() {
        return "-".to_string();
    }
    values.join(",")
}

fn runtime_state(status: &MediaRuntimeStatus) -> &'static str {
    match status.state {
        volt_model::media_runtime::MediaRuntimeState::Ready => "ready",
        volt_model::media_runtime::MediaRuntimeState::Degraded => "degraded",
        volt_model::media_runtime::MediaRuntimeState::Unavailable => "unavailable",
    }
}

fn backend_state(status: &MediaBackendStatus) -> &'static str {
    match status.state {
        volt_model::media_runtime::MediaRuntimeState::Ready => "ready",
        volt_model::media_runtime::MediaRuntimeState::Degraded => "degraded",
        volt_model::media_runtime::MediaRuntimeState::Unavailable => "unavailable",
    }
}

fn backend_kind(status: &MediaBackendStatus) -> &'static str {
    match status.backend_kind {
        volt_model::media_runtime::MediaBackendKind::FfprobeProcess => "ffprobe_process",
        volt_model::media_runtime::MediaBackendKind::FfmpegProcess => "ffmpeg_process",
        volt_model::media_runtime::MediaBackendKind::RustInProcess => "rust_in_process",
        volt_model::media_runtime::MediaBackendKind::Unconfigured => "unconfigured",
    }
}
