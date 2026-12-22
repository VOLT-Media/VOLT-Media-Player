use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};

use tracing::warn;
use volt_model::media_runtime::MediaHardwareAcceleration;

use crate::persistence::datastore::{DatastoreConfig, resolve_datastore_config_with_default};
use crate::persistence::migrations::MigrationMode;

const DEFAULT_SMG_BASE_URL: &str = "https://smg.scryer.media";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaProbeBackendConfig {
    FfprobeProcess,
    RustInProcess,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaSubtitleBackendConfig {
    FfmpegProcess,
    RustInProcess,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaStreamBackendConfig {
    FfmpegProcess,
    RustInProcess,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaTrickplayBackendConfig {
    FfmpegProcess,
    RustInProcess,
}

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub listen_addr: SocketAddr,
    pub database_path: PathBuf,
    pub datastore_url: Option<String>,
    pub search_enabled: bool,
    pub search_binary_path: Option<PathBuf>,
    pub search_data_dir: PathBuf,
    pub search_bind_addr: SocketAddr,
    pub web_asset_dir: Option<PathBuf>,
    pub web_allowed_origins: Vec<String>,
    /// Certificate service to use instead of Let's Encrypt.
    pub acme_directory_url: Option<String>,
    pub acme_test_directory_url: Option<String>,
    /// PEM roots to trust, besides the public ones, when talking to that service and
    /// when testing this server's public address. For networks with their own authority.
    pub remote_access_root_certificate_path: Option<PathBuf>,
    pub metrics_sampling_interval_secs: u64,
    pub metrics_flush_interval_secs: u64,
    pub metrics_export_enabled: bool,
    pub metrics_export_bearer_token: Option<String>,
    pub jobs_max_concurrent_runs: u32,
    pub smg_base_url: Option<String>,
    pub smg_timeout_secs: u64,
    pub smg_default_language: String,
    /// Where TMDB is reached, when not directly (a mirror or a test server).
    pub tmdb_base_url: Option<String>,
    pub tmdb_image_base_url: Option<String>,
    /// Where Trakt is. Only tests and local development change these.
    pub trakt_api_base_url: Option<String>,
    pub trakt_auth_base_url: Option<String>,
    pub media_tools_bundle_dir: PathBuf,
    pub media_fixture_dir: PathBuf,
    pub media_tools_path_fallback_enabled: bool,
    pub media_probe_backend: MediaProbeBackendConfig,
    pub media_subtitle_backend: MediaSubtitleBackendConfig,
    pub media_stream_backend: MediaStreamBackendConfig,
    pub media_trickplay_backend: MediaTrickplayBackendConfig,
    pub media_ffmpeg_path: Option<PathBuf>,
    pub media_ffprobe_path: Option<PathBuf>,
    pub media_ffprobe_timeout_secs: u64,
    pub media_hardware_acceleration: MediaHardwareAcceleration,
    pub media_hardware_encoding_enabled: bool,
    pub media_hardware_decoding_enabled: bool,
    pub media_hardware_tonemapping_enabled: bool,
    pub media_vaapi_device: PathBuf,
    pub media_qsv_device: Option<String>,
    pub media_cuda_device_index: u32,
    pub media_d3d11va_device_index: u32,
    pub media_allow_hevc_encoding: bool,
    pub media_allow_av1_encoding: bool,
    pub media_hardware_decoding_codecs: Vec<String>,
    pub subtitle_artifacts_dir: PathBuf,
    pub trickplay_artifacts_dir: PathBuf,
    pub playback_grant_ttl_secs: u64,
    pub playback_stale_timeout_secs: u64,
    pub playback_remote_bitrate_cap_bps: u64,
    pub playback_hls_root_dir: PathBuf,
    pub playback_worker_idle_ttl_secs: u64,
    pub playback_session_resume_ttl_secs: u64,
    pub playback_worker_startup_timeout_secs: u64,
    pub playback_lease_grace_window_secs: u64,
    pub playback_max_concurrent_workers: u32,
    pub playback_hls_workspace_budget_bytes: u64,
}

impl AppConfig {
    pub fn datastore_config(
        &self,
        migration_mode: MigrationMode,
    ) -> anyhow::Result<DatastoreConfig> {
        let data_dir = self
            .database_path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        resolve_datastore_config_with_default(
            self.datastore_url.clone(),
            self.database_path.clone(),
            data_dir,
            migration_mode,
        )
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        let database_path = std::env::var_os("VOLT_DATABASE_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("./data/volt.sqlite3"));
        let search_data_dir = std::env::var_os("VOLT_SEARCH_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("./data/search/meili"));
        let playback_hls_root_dir = std::env::var_os("VOLT_PLAYBACK_HLS_ROOT_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("./data/playback/hls"));
        let subtitle_artifacts_dir = std::env::var_os("VOLT_SUBTITLE_ARTIFACTS_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("./data/artifacts/subtitles"));
        let trickplay_artifacts_dir = std::env::var_os("VOLT_TRICKPLAY_ARTIFACTS_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("./data/artifacts/trickplay"));
        let media_tools_bundle_dir = std::env::var_os("VOLT_MEDIA_TOOLS_BUNDLE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("./resources/media-tools"));
        let media_fixture_dir = std::env::var_os("VOLT_MEDIA_FIXTURE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("./resources/media-fixtures"));

        Self {
            listen_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 7070),
            database_path,
            datastore_url: None,
            search_enabled: env_bool("VOLT_SEARCH_ENABLED", true),
            search_binary_path: std::env::var_os("VOLT_SEARCH_BINARY_PATH").map(PathBuf::from),
            search_data_dir,
            search_bind_addr: env_socket_addr(
                "VOLT_SEARCH_BIND_ADDR",
                SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 7710),
            ),
            web_asset_dir: std::env::var_os("VOLT_WEB_ASSET_DIR").map(PathBuf::from),
            web_allowed_origins: env_string_list(
                "VOLT_WEB_ALLOWED_ORIGINS",
                &[
                    "http://localhost:5173",
                    "http://127.0.0.1:5173",
                    "http://localhost:4173",
                    "http://127.0.0.1:4173",
                ],
            ),
            acme_directory_url: env_optional_string("VOLT_ACME_DIRECTORY_URL"),
            acme_test_directory_url: env_optional_string("VOLT_ACME_TEST_DIRECTORY_URL"),
            remote_access_root_certificate_path: std::env::var_os(
                "VOLT_REMOTE_ACCESS_ROOT_CERTIFICATE_PATH",
            )
            .map(PathBuf::from),
            metrics_sampling_interval_secs: env_u64("VOLT_METRICS_SAMPLING_INTERVAL_SECS", 5),
            metrics_flush_interval_secs: env_u64("VOLT_METRICS_FLUSH_INTERVAL_SECS", 10),
            metrics_export_enabled: env_bool("VOLT_METRICS_EXPORT_ENABLED", false),
            metrics_export_bearer_token: std::env::var("VOLT_METRICS_EXPORT_BEARER_TOKEN").ok(),
            jobs_max_concurrent_runs: env_u32("VOLT_JOBS_MAX_CONCURRENT_RUNS", 2),
            smg_base_url: smg_base_url(
                std::env::var("VOLT_SMG_BASE_URL").ok(),
                crate::metadata::smg::can_enroll(),
            ),
            smg_timeout_secs: env_u64("VOLT_SMG_TIMEOUT_SECS", 30),
            tmdb_base_url: env_optional_string("VOLT_TMDB_BASE_URL"),
            tmdb_image_base_url: env_optional_string("VOLT_TMDB_IMAGE_BASE_URL"),
            trakt_api_base_url: env_optional_string("VOLT_TRAKT_API_BASE_URL"),
            trakt_auth_base_url: env_optional_string("VOLT_TRAKT_AUTH_BASE_URL"),
            smg_default_language: std::env::var("VOLT_SMG_DEFAULT_LANGUAGE")
                .ok()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| "eng".to_string()),
            media_tools_bundle_dir,
            media_fixture_dir,
            media_tools_path_fallback_enabled: env_bool(
                "VOLT_MEDIA_TOOLS_PATH_FALLBACK_ENABLED",
                true,
            ),
            media_probe_backend: env_media_probe_backend(
                "VOLT_MEDIA_PROBE_BACKEND",
                MediaProbeBackendConfig::FfprobeProcess,
            ),
            media_subtitle_backend: env_media_subtitle_backend(
                "VOLT_MEDIA_SUBTITLE_BACKEND",
                MediaSubtitleBackendConfig::FfmpegProcess,
            ),
            media_stream_backend: env_media_stream_backend(
                "VOLT_MEDIA_STREAM_BACKEND",
                MediaStreamBackendConfig::FfmpegProcess,
            ),
            media_trickplay_backend: env_media_trickplay_backend(
                "VOLT_MEDIA_TRICKPLAY_BACKEND",
                MediaTrickplayBackendConfig::FfmpegProcess,
            ),
            media_ffmpeg_path: std::env::var_os("VOLT_MEDIA_FFMPEG_PATH").map(PathBuf::from),
            media_ffprobe_path: std::env::var_os("VOLT_MEDIA_FFPROBE_PATH").map(PathBuf::from),
            media_ffprobe_timeout_secs: env_u64("VOLT_MEDIA_FFPROBE_TIMEOUT_SECS", 30),
            media_hardware_acceleration: env_media_hardware_acceleration(
                "VOLT_MEDIA_HARDWARE_ACCELERATION",
                MediaHardwareAcceleration::None,
            ),
            media_hardware_encoding_enabled: env_bool("VOLT_MEDIA_HARDWARE_ENCODING_ENABLED", true),
            media_hardware_decoding_enabled: env_bool("VOLT_MEDIA_HARDWARE_DECODING_ENABLED", true),
            media_hardware_tonemapping_enabled: env_bool(
                "VOLT_MEDIA_HARDWARE_TONEMAPPING_ENABLED",
                false,
            ),
            media_vaapi_device: std::env::var_os("VOLT_MEDIA_VAAPI_DEVICE")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/dev/dri/renderD128")),
            media_qsv_device: std::env::var("VOLT_MEDIA_QSV_DEVICE")
                .ok()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty()),
            media_cuda_device_index: env_u32_allow_zero("VOLT_MEDIA_CUDA_DEVICE_INDEX", 0),
            media_d3d11va_device_index: env_u32_allow_zero("VOLT_MEDIA_D3D11VA_DEVICE_INDEX", 0),
            media_allow_hevc_encoding: env_bool("VOLT_MEDIA_ALLOW_HEVC_ENCODING", false),
            media_allow_av1_encoding: env_bool("VOLT_MEDIA_ALLOW_AV1_ENCODING", false),
            media_hardware_decoding_codecs: env_string_list(
                "VOLT_MEDIA_HARDWARE_DECODING_CODECS",
                &["h264", "vc1"],
            ),
            subtitle_artifacts_dir,
            trickplay_artifacts_dir,
            playback_grant_ttl_secs: env_u64("VOLT_PLAYBACK_GRANT_TTL_SECS", 900),
            playback_stale_timeout_secs: env_u64("VOLT_PLAYBACK_STALE_TIMEOUT_SECS", 45),
            playback_remote_bitrate_cap_bps: env_u64(
                "VOLT_PLAYBACK_REMOTE_BITRATE_CAP_BPS",
                12_000_000,
            ),
            playback_hls_root_dir,
            playback_worker_idle_ttl_secs: env_u64("VOLT_PLAYBACK_WORKER_IDLE_TTL_SECS", 90),
            playback_session_resume_ttl_secs: env_u64(
                "VOLT_PLAYBACK_SESSION_RESUME_TTL_SECS",
                1800,
            ),
            playback_worker_startup_timeout_secs: env_u64(
                "VOLT_PLAYBACK_WORKER_STARTUP_TIMEOUT_SECS",
                15,
            ),
            playback_lease_grace_window_secs: env_u64("VOLT_PLAYBACK_LEASE_GRACE_WINDOW_SECS", 15),
            playback_max_concurrent_workers: env_u32(
                "VOLT_PLAYBACK_MAX_CONCURRENT_WORKERS",
                default_concurrent_workers(),
            ),
            playback_hls_workspace_budget_bytes: env_u64(
                "VOLT_PLAYBACK_HLS_WORKSPACE_BUDGET_BYTES",
                20 * 1024 * 1024 * 1024,
            ),
        }
    }
}

/// The metadata service to use. A release build carries what it needs to enroll, so it
/// uses the public service unless the setting names another one. An empty value or `off`
/// turns the service off.
fn smg_base_url(setting: Option<String>, can_enroll: bool) -> Option<String> {
    match setting {
        Some(value) => Some(value.trim().to_string())
            .filter(|value| !value.is_empty() && !value.eq_ignore_ascii_case("off")),
        None => can_enroll.then(|| DEFAULT_SMG_BASE_URL.to_string()),
    }
}

fn env_optional_string(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn env_u64(name: &str, default: u64) -> u64 {
    let Some(value) = std::env::var(name).ok() else {
        return default;
    };
    match value.parse::<u64>().ok().filter(|value| *value > 0) {
        Some(parsed) => parsed,
        None => {
            warn_invalid_env(name, &value, "a positive integer");
            default
        }
    }
}

fn env_bool(name: &str, default: bool) -> bool {
    let Some(value) = std::env::var(name).ok() else {
        return default;
    };
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
    .unwrap_or_else(|| {
        warn_invalid_env(name, &value, "a boolean (true/false, yes/no, 1/0)");
        default
    })
}

/// Most streams only repackage the video, which costs little, so a small server can still
/// serve a household. Bigger machines can convert more at once.
fn default_concurrent_workers() -> u32 {
    let cores = std::thread::available_parallelism().map_or(4, |cores| cores.get());
    u32::try_from(cores.clamp(4, 16)).unwrap_or(4)
}

fn env_u32(name: &str, default: u32) -> u32 {
    let Some(value) = std::env::var(name).ok() else {
        return default;
    };
    match value.parse::<u32>().ok().filter(|value| *value > 0) {
        Some(parsed) => parsed,
        None => {
            warn_invalid_env(name, &value, "a positive integer");
            default
        }
    }
}

fn env_u32_allow_zero(name: &str, default: u32) -> u32 {
    let Some(value) = std::env::var(name).ok() else {
        return default;
    };
    match value.parse::<u32>().ok() {
        Some(parsed) => parsed,
        None => {
            warn_invalid_env(name, &value, "a non-negative integer");
            default
        }
    }
}

fn env_string_list(name: &str, default: &[&str]) -> Vec<String> {
    let Some(value) = std::env::var(name).ok() else {
        return default.iter().map(|value| (*value).to_string()).collect();
    };
    let values = value
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .collect::<Vec<_>>();
    if values.is_empty() {
        warn_invalid_env(name, &value, "a comma-separated list of values");
        return default.iter().map(|value| (*value).to_string()).collect();
    }
    values
}

fn env_socket_addr(name: &str, default: SocketAddr) -> SocketAddr {
    let Some(value) = std::env::var(name).ok() else {
        return default;
    };
    match value.parse::<SocketAddr>() {
        Ok(parsed) => parsed,
        Err(_) => {
            warn_invalid_env(name, &value, "a socket address like 127.0.0.1:7070");
            default
        }
    }
}

fn env_media_probe_backend(
    name: &str,
    default: MediaProbeBackendConfig,
) -> MediaProbeBackendConfig {
    let Some(value) = std::env::var(name).ok() else {
        return default;
    };
    match value.trim().to_ascii_lowercase().as_str() {
        "ffprobe_process" | "ffprobe" => Some(MediaProbeBackendConfig::FfprobeProcess),
        "rust_in_process" | "rust_probe" | "rust" => Some(MediaProbeBackendConfig::RustInProcess),
        _ => None,
    }
    .unwrap_or_else(|| {
        warn_invalid_env(name, &value, "one of ffprobe_process or rust_in_process");
        default
    })
}

fn env_media_subtitle_backend(
    name: &str,
    default: MediaSubtitleBackendConfig,
) -> MediaSubtitleBackendConfig {
    let Some(value) = std::env::var(name).ok() else {
        return default;
    };
    match value.trim().to_ascii_lowercase().as_str() {
        "ffmpeg_process" | "ffmpeg" => Some(MediaSubtitleBackendConfig::FfmpegProcess),
        "rust_in_process" | "rust_subtitle" | "rust" => {
            Some(MediaSubtitleBackendConfig::RustInProcess)
        }
        _ => None,
    }
    .unwrap_or_else(|| {
        warn_invalid_env(name, &value, "one of ffmpeg_process or rust_in_process");
        default
    })
}

fn env_media_stream_backend(
    name: &str,
    default: MediaStreamBackendConfig,
) -> MediaStreamBackendConfig {
    let Some(value) = std::env::var(name).ok() else {
        return default;
    };
    match value.trim().to_ascii_lowercase().as_str() {
        "ffmpeg_process" | "ffmpeg" => Some(MediaStreamBackendConfig::FfmpegProcess),
        "rust_in_process" | "rust_stream" | "rust" => Some(MediaStreamBackendConfig::RustInProcess),
        _ => None,
    }
    .unwrap_or_else(|| {
        warn_invalid_env(name, &value, "one of ffmpeg_process or rust_in_process");
        default
    })
}

fn env_media_trickplay_backend(
    name: &str,
    default: MediaTrickplayBackendConfig,
) -> MediaTrickplayBackendConfig {
    let Some(value) = std::env::var(name).ok() else {
        return default;
    };
    match value.trim().to_ascii_lowercase().as_str() {
        "ffmpeg_process" | "ffmpeg" => Some(MediaTrickplayBackendConfig::FfmpegProcess),
        "rust_in_process" | "rust_trickplay" | "rust" => {
            Some(MediaTrickplayBackendConfig::RustInProcess)
        }
        _ => None,
    }
    .unwrap_or_else(|| {
        warn_invalid_env(name, &value, "one of ffmpeg_process or rust_in_process");
        default
    })
}

fn env_media_hardware_acceleration(
    name: &str,
    default: MediaHardwareAcceleration,
) -> MediaHardwareAcceleration {
    let Some(value) = std::env::var(name).ok() else {
        return default;
    };
    match value.trim().to_ascii_lowercase().as_str() {
        "none" | "off" | "disabled" => Some(MediaHardwareAcceleration::None),
        "amf" | "amd_amf" => Some(MediaHardwareAcceleration::Amf),
        "qsv" | "quick_sync" | "quicksync" | "intel_qsv" => Some(MediaHardwareAcceleration::Qsv),
        "nvenc" | "nvidia" | "nvidia_nvenc" => Some(MediaHardwareAcceleration::Nvenc),
        "v4l2m2m" | "v4l2" => Some(MediaHardwareAcceleration::V4l2m2m),
        "vaapi" => Some(MediaHardwareAcceleration::Vaapi),
        "videotoolbox" | "video_toolbox" => Some(MediaHardwareAcceleration::VideoToolbox),
        "rkmpp" | "rockchip" => Some(MediaHardwareAcceleration::Rkmpp),
        _ => None,
    }
    .unwrap_or_else(|| {
        warn_invalid_env(
            name,
            &value,
            "one of none, amf, qsv, nvenc, v4l2m2m, vaapi, videotoolbox, or rkmpp",
        );
        default
    })
}

fn warn_invalid_env(name: &str, value: &str, expected: &str) {
    warn!(
        env_var = name,
        env_value = value,
        expected,
        "ignoring invalid environment override and falling back to the default"
    );
}

#[cfg(test)]
mod metadata_service_tests {
    use super::*;

    #[test]
    fn release_builds_use_the_public_metadata_service_unless_told_otherwise() {
        let public = Some(DEFAULT_SMG_BASE_URL.to_string());
        assert_eq!(smg_base_url(None, true), public);
        assert_eq!(smg_base_url(None, false), None);
        assert_eq!(smg_base_url(Some(String::new()), true), None);
        assert_eq!(smg_base_url(Some(" Off ".into()), true), None);
        assert_eq!(
            smg_base_url(Some("https://smg.example/".into()), false).as_deref(),
            Some("https://smg.example/")
        );
    }
}
