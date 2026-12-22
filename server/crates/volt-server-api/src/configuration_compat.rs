use std::net::SocketAddr;
use std::path::Path;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path as AxumPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use tracing::warn;
use volt_model::media_runtime::{
    HardwareAccelerationDecodePolicy, HardwareAccelerationPolicyMode,
    HardwareAccelerationStackKind, MediaHardwareAcceleration,
};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::config::AppConfig;
use volt_server_core::plugins::model::PluginRepository;

use crate::schema::{ApiState, is_away_from_home, request_actor};

pub(crate) async fn system_configuration_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    let startup_wizard_completed = match startup_wizard_completed(&state) {
        Ok(completed) => completed,
        Err(response) => return response,
    };

    let plugin_repositories = match plugin_repositories_for_configuration(&state, &actor) {
        Ok(repositories) => repositories,
        Err(response) => return response,
    };
    let value = match merged_configuration_value(
        &state,
        &actor,
        "system",
        server_configuration(state.app.config(), startup_wizard_completed),
    ) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let value = with_plugin_repositories(value, plugin_repositories);
    let value = redact_server_paths_for(&actor, value);

    (StatusCode::OK, Json(value)).into_response()
}

/// Viewers may read client-facing settings, but server folders, encoder and device
/// locations are for administrators only.
fn redact_server_paths_for(actor: &ActorContext, value: Value) -> Value {
    if actor.is_system || actor.is_admin() {
        return value;
    }
    redact_server_paths(value)
}

fn redact_server_paths(value: Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .filter(|(key, _)| {
                    !["Path", "Location", "Directory", "Device"]
                        .iter()
                        .any(|marker| key.contains(marker))
                })
                .map(|(key, value)| (key, redact_server_paths(value)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.into_iter().map(redact_server_paths).collect()),
        other => other,
    }
}

pub(crate) async fn update_system_configuration_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    body: Bytes,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let value = match required_json_value_body(&body, "system configuration") {
        Ok(value) => value,
        Err(response) => return response,
    };

    save_configuration_value(&state, &actor, "system", value)
}

pub(crate) async fn named_configuration_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(key): AxumPath<String>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    let section_key = match normalized_configuration_key(&key) {
        Some(section_key) => section_key,
        None => return StatusCode::NOT_FOUND.into_response(),
    };
    let default = match named_configuration_value(state.app.config(), section_key) {
        Some(default) => default,
        None => return StatusCode::NOT_FOUND.into_response(),
    };
    let value = match merged_configuration_value(&state, &actor, section_key, default) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let value = redact_server_paths_for(&actor, value);

    (StatusCode::OK, Json(value)).into_response()
}

pub(crate) async fn update_named_configuration_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    AxumPath(key): AxumPath<String>,
    body: Bytes,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let value = match required_json_value_body(&body, "named configuration") {
        Ok(value) => value,
        Err(response) => return response,
    };

    let section_key = match normalized_configuration_key(&key) {
        Some(section_key) => section_key,
        None => return StatusCode::NOT_FOUND.into_response(),
    };
    save_configuration_value(&state, &actor, section_key, value)
}

pub(crate) async fn default_metadata_options_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
) -> Response {
    let _actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };

    (StatusCode::OK, Json(metadata_options(None))).into_response()
}

pub(crate) async fn update_branding_configuration_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    body: Bytes,
) -> Response {
    let actor = match elevated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let value = match required_json_value_body(&body, "branding configuration") {
        Ok(value) => value,
        Err(response) => return response,
    };

    let Some(incoming) = value.as_object() else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let mut branding =
        match merged_configuration_value(&state, &actor, "branding", branding_configuration()) {
            Ok(Value::Object(body)) => body,
            Ok(_) => serde_json::Map::new(),
            Err(response) => return response,
        };
    for (key, camel_key) in [
        ("LoginDisclaimer", "loginDisclaimer"),
        ("CustomCss", "customCss"),
        ("SplashscreenEnabled", "splashscreenEnabled"),
    ] {
        if let Some(value) = incoming.get(key).or_else(|| incoming.get(camel_key)) {
            branding.insert(key.to_string(), value.clone());
        }
    }
    save_configuration_value(&state, &actor, "branding", Value::Object(branding))
}

fn required_json_value_body(
    body: &[u8],
    description: &str,
) -> std::result::Result<Value, Response> {
    if body.is_empty() {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    serde_json::from_slice(body).map_err(|error| {
        warn!(%error, description, "failed to parse jellyfin-compatible configuration body");
        StatusCode::BAD_REQUEST.into_response()
    })
}

fn normalized_configuration_key(key: &str) -> Option<&'static str> {
    match key.trim().to_ascii_lowercase().as_str() {
        "branding" => Some("branding"),
        "encoding" => Some("encoding"),
        "metadata" => Some("metadata"),
        _ => None,
    }
}

fn named_configuration_value(config: &AppConfig, section_key: &str) -> Option<Value> {
    match section_key {
        "branding" => Some(branding_configuration()),
        "encoding" => Some(encoding_configuration(config)),
        "metadata" => Some(json!({
            "UseFileCreationTimeForDateAdded": false,
        })),
        _ => None,
    }
}

fn merged_configuration_value(
    state: &ApiState,
    actor: &ActorContext,
    section_key: &'static str,
    default: Value,
) -> std::result::Result<Value, Response> {
    state
        .app
        .configuration_override(actor, section_key)
        .map(|override_value| merge_configuration(default, override_value))
        .map_err(|error| {
            warn!(%error, section_key = %section_key, "failed to load configuration override");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        })
}

fn save_configuration_value(
    state: &ApiState,
    actor: &ActorContext,
    section_key: &'static str,
    mut value: Value,
) -> Response {
    if section_key == "system" {
        if let Err(response) = save_system_plugin_repositories(state, actor, &mut value) {
            return response;
        }
    }
    if section_key == "encoding"
        && let Err(response) = sync_hardware_acceleration_policy_from_encoding(state, actor, &value)
    {
        return response;
    }

    state
        .app
        .save_configuration_override(actor, section_key, value)
        .map(|_| StatusCode::NO_CONTENT.into_response())
        .unwrap_or_else(|error| {
            warn!(%error, section_key = %section_key, "failed to save configuration override");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        })
}

fn sync_hardware_acceleration_policy_from_encoding(
    state: &ApiState,
    actor: &ActorContext,
    value: &Value,
) -> std::result::Result<(), Response> {
    let Some(body) = value.as_object() else {
        return Ok(());
    };
    let policy_mode = body
        .get("HardwareAccelerationType")
        .map(jellyfin_hardware_policy_mode)
        .transpose()?;
    let update_decode_policy = encoding_decode_policy_present(body);
    if policy_mode.is_none() && !update_decode_policy {
        return Ok(());
    }

    let status = state.app.hardware_acceleration_status(actor).map_err(|error| {
        warn!(%error, "failed to load hardware acceleration policy for jellyfin-compatible encoding config");
        StatusCode::INTERNAL_SERVER_ERROR.into_response()
    })?;
    let (policy_mode, forced_stack_kind) =
        policy_mode.unwrap_or((status.policy_mode, status.forced_stack_kind));
    let decode_policy = if update_decode_policy {
        Some(decode_policy_from_encoding(body, status.decode_policy)?)
    } else {
        None
    };
    let action = state.app.http_action_context(actor.request_is_remote);
    state
        .app
        .set_hardware_acceleration_policy_with_action(
            &action,
            actor,
            policy_mode,
            forced_stack_kind,
            decode_policy,
        )
        .map(|_| ())
        .map_err(|error| {
            warn!(%error, "failed to save hardware acceleration policy from jellyfin-compatible encoding config");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        })
}

fn encoding_decode_policy_present(body: &serde_json::Map<String, Value>) -> bool {
    [
        "HardwareDecodingCodecs",
        "EnableDecodingColorDepth10Hevc",
        "EnableDecodingColorDepth10Vp9",
        "EnableDecodingColorDepth10HevcRext",
        "EnableDecodingColorDepth12HevcRext",
    ]
    .into_iter()
    .any(|key| body.contains_key(key))
}

fn decode_policy_from_encoding(
    body: &serde_json::Map<String, Value>,
    mut policy: HardwareAccelerationDecodePolicy,
) -> std::result::Result<HardwareAccelerationDecodePolicy, Response> {
    if let Some(value) = body.get("HardwareDecodingCodecs") {
        policy.hardware_decoding_codecs = string_array(value)?;
    }
    if let Some(value) = body.get("EnableDecodingColorDepth10Hevc") {
        policy.enable_decoding_color_depth_10_hevc = bool_value(value)?;
    }
    if let Some(value) = body.get("EnableDecodingColorDepth10Vp9") {
        policy.enable_decoding_color_depth_10_vp9 = bool_value(value)?;
    }
    if let Some(value) = body.get("EnableDecodingColorDepth10HevcRext") {
        policy.enable_decoding_color_depth_10_hevc_rext = bool_value(value)?;
    }
    if let Some(value) = body.get("EnableDecodingColorDepth12HevcRext") {
        policy.enable_decoding_color_depth_12_hevc_rext = bool_value(value)?;
    }
    Ok(policy)
}

fn jellyfin_hardware_policy_mode(
    value: &Value,
) -> std::result::Result<
    (
        HardwareAccelerationPolicyMode,
        Option<HardwareAccelerationStackKind>,
    ),
    Response,
> {
    let Some(value) = value.as_str() else {
        return Err(StatusCode::BAD_REQUEST.into_response());
    };
    match value.trim().to_ascii_lowercase().as_str() {
        "auto" | "automatic" => Ok((HardwareAccelerationPolicyMode::Automatic, None)),
        "" | "none" => Ok((HardwareAccelerationPolicyMode::SoftwareOnly, None)),
        "amf" => Ok((
            HardwareAccelerationPolicyMode::ForceStack,
            Some(HardwareAccelerationStackKind::Amf),
        )),
        "qsv" => Ok((
            HardwareAccelerationPolicyMode::ForceStack,
            Some(HardwareAccelerationStackKind::Qsv),
        )),
        "nvenc" => Ok((
            HardwareAccelerationPolicyMode::ForceStack,
            Some(HardwareAccelerationStackKind::Nvenc),
        )),
        "v4l2m2m" => Ok((
            HardwareAccelerationPolicyMode::ForceStack,
            Some(HardwareAccelerationStackKind::V4l2m2m),
        )),
        "vaapi" => Ok((
            HardwareAccelerationPolicyMode::ForceStack,
            Some(HardwareAccelerationStackKind::Vaapi),
        )),
        "videotoolbox" => Ok((
            HardwareAccelerationPolicyMode::ForceStack,
            Some(HardwareAccelerationStackKind::Videotoolbox),
        )),
        "rkmpp" => Ok((
            HardwareAccelerationPolicyMode::ForceStack,
            Some(HardwareAccelerationStackKind::Rkmpp),
        )),
        _ => Err(StatusCode::BAD_REQUEST.into_response()),
    }
}

fn string_array(value: &Value) -> std::result::Result<Vec<String>, Response> {
    let Some(values) = value.as_array() else {
        return Err(StatusCode::BAD_REQUEST.into_response());
    };
    values
        .iter()
        .map(|value| {
            value
                .as_str()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .ok_or_else(|| StatusCode::BAD_REQUEST.into_response())
        })
        .collect()
}

fn bool_value(value: &Value) -> std::result::Result<bool, Response> {
    value
        .as_bool()
        .ok_or_else(|| StatusCode::BAD_REQUEST.into_response())
}

fn plugin_repositories_for_configuration(
    state: &ApiState,
    actor: &ActorContext,
) -> std::result::Result<Vec<Value>, Response> {
    if !actor.is_system && !actor.is_admin() {
        return Ok(Vec::new());
    }
    state
        .app
        .plugin_repositories(actor)
        .map(|repositories| {
            repositories
                .into_iter()
                .map(plugin_repository_value)
                .collect()
        })
        .map_err(|error| {
            warn!(%error, "failed to load plugin repositories for system configuration");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        })
}

fn with_plugin_repositories(mut value: Value, repositories: Vec<Value>) -> Value {
    if let Value::Object(body) = &mut value {
        body.insert("PluginRepositories".to_string(), Value::Array(repositories));
    }
    value
}

fn save_system_plugin_repositories(
    state: &ApiState,
    actor: &ActorContext,
    value: &mut Value,
) -> std::result::Result<(), Response> {
    let Some(body) = value.as_object_mut() else {
        return Ok(());
    };
    let Some(repositories) = body.remove("PluginRepositories") else {
        return Ok(());
    };
    let repositories = plugin_repositories_from_value(&repositories)?;
    state
        .app
        .replace_plugin_repositories(actor, repositories)
        .map(|_| ())
        .map_err(|error| {
            warn!(%error, "failed to save plugin repositories from system configuration");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        })
}

fn plugin_repositories_from_value(
    value: &Value,
) -> std::result::Result<Vec<PluginRepository>, Response> {
    let Some(repositories) = value.as_array() else {
        return Err(StatusCode::BAD_REQUEST.into_response());
    };
    repositories
        .iter()
        .map(plugin_repository_from_value)
        .collect()
}

fn plugin_repository_from_value(value: &Value) -> std::result::Result<PluginRepository, Response> {
    let Some(body) = value.as_object() else {
        return Err(StatusCode::BAD_REQUEST.into_response());
    };
    Ok(PluginRepository {
        name: optional_string_field(body, "Name")?,
        url: optional_string_field(body, "Url")?,
        enabled: optional_bool_field(body, "Enabled")?.unwrap_or(true),
    })
}

fn plugin_repository_value(repository: PluginRepository) -> Value {
    json!({
        "Name": repository.name,
        "Url": repository.url,
        "Enabled": repository.enabled,
    })
}

fn optional_string_field(
    body: &serde_json::Map<String, Value>,
    key: &str,
) -> std::result::Result<Option<String>, Response> {
    match body.get(key) {
        Some(Value::String(value)) => Ok(normalized_string(value)),
        Some(Value::Null) | None => Ok(None),
        Some(_) => Err(StatusCode::BAD_REQUEST.into_response()),
    }
}

fn optional_bool_field(
    body: &serde_json::Map<String, Value>,
    key: &str,
) -> std::result::Result<Option<bool>, Response> {
    match body.get(key) {
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(Value::Null) | None => Ok(None),
        Some(_) => Err(StatusCode::BAD_REQUEST.into_response()),
    }
}

fn normalized_string(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn merge_configuration(mut default: Value, override_value: Option<Value>) -> Value {
    match (&mut default, override_value) {
        (Value::Object(default), Some(Value::Object(override_value))) => {
            for (key, value) in override_value {
                default.insert(key, value);
            }
            Value::Object(default.clone())
        }
        (_, Some(override_value)) => override_value,
        (_, None) => default,
    }
}

fn server_configuration(config: &AppConfig, startup_wizard_completed: bool) -> Value {
    let data_dir = data_dir(config);
    let mut body = serde_json::Map::new();
    put(&mut body, "LogFileRetentionDays", json!(3));
    put(
        &mut body,
        "IsStartupWizardCompleted",
        json!(startup_wizard_completed),
    );
    put(
        &mut body,
        "CachePath",
        json!(path_to_string(&data_dir.join("cache"))),
    );
    put(&mut body, "PreviousVersion", Value::Null);
    put(&mut body, "PreviousVersionStr", Value::Null);
    put(
        &mut body,
        "EnableMetrics",
        json!(config.metrics_export_enabled),
    );
    put(&mut body, "EnableNormalizedItemByNameIds", json!(true));
    put(&mut body, "IsPortAuthorized", json!(true));
    put(&mut body, "QuickConnectAvailable", json!(false));
    put(&mut body, "EnableCaseSensitiveItemIds", json!(true));
    put(&mut body, "DisableLiveTvChannelUserDataName", json!(true));
    put(
        &mut body,
        "MetadataPath",
        json!(path_to_string(&data_dir.join("metadata"))),
    );
    put(
        &mut body,
        "PreferredMetadataLanguage",
        json!(metadata_language(&config.smg_default_language)),
    );
    put(&mut body, "MetadataCountryCode", json!("US"));
    put(&mut body, "SortReplaceCharacters", json!([".", "+", "%"]));
    put(
        &mut body,
        "SortRemoveCharacters",
        json!([",", "&", "-", "{", "}", "'"]),
    );
    put(&mut body, "SortRemoveWords", json!(["the", "a", "an"]));
    put(&mut body, "MinResumePct", json!(5));
    put(&mut body, "MaxResumePct", json!(90));
    put(&mut body, "MinResumeDurationSeconds", json!(300));
    put(&mut body, "MinAudiobookResume", json!(5));
    put(&mut body, "MaxAudiobookResume", json!(5));
    put(&mut body, "InactiveSessionThreshold", json!(0));
    put(&mut body, "LibraryMonitorDelay", json!(60));
    put(&mut body, "LibraryUpdateDuration", json!(30));
    put(&mut body, "CacheSize", json!(0));
    put(&mut body, "ImageSavingConvention", json!("Compatible"));
    put(
        &mut body,
        "MetadataOptions",
        json!(default_metadata_options()),
    );
    put(&mut body, "SkipDeserializationForBasicTypes", json!(true));
    put(&mut body, "ServerName", json!("Volt"));
    put(&mut body, "UICulture", json!("en-US"));
    put(&mut body, "SaveMetadataHidden", json!(false));
    put(&mut body, "ContentTypes", json!([]));
    put(
        &mut body,
        "RemoteClientBitrateLimit",
        json!(config.playback_remote_bitrate_cap_bps),
    );
    put(&mut body, "EnableFolderView", json!(false));
    put(
        &mut body,
        "EnableGroupingMoviesIntoCollections",
        json!(false),
    );
    put(
        &mut body,
        "EnableGroupingShowsIntoCollections",
        json!(false),
    );
    put(&mut body, "DisplaySpecialsWithinSeasons", json!(true));
    put(&mut body, "CodecsUsed", json!([]));
    put(&mut body, "PluginRepositories", json!([]));
    put(
        &mut body,
        "EnableExternalContentInSuggestions",
        json!(false),
    );
    put(&mut body, "ImageExtractionTimeoutMs", json!(0));
    put(&mut body, "PathSubstitutions", json!([]));
    put(&mut body, "EnableSlowResponseWarning", json!(true));
    put(&mut body, "SlowResponseThresholdMs", json!(500));
    put(&mut body, "CorsHosts", json!(config.web_allowed_origins));
    put(&mut body, "ActivityLogRetentionDays", json!(30));
    put(
        &mut body,
        "LibraryScanFanoutConcurrency",
        json!(config.jobs_max_concurrent_runs),
    );
    put(
        &mut body,
        "LibraryMetadataRefreshConcurrency",
        json!(config.jobs_max_concurrent_runs),
    );
    put(&mut body, "AllowClientLogUpload", json!(false));
    put(&mut body, "DummyChapterDuration", json!(0));
    put(&mut body, "ChapterImageResolution", json!("MatchSource"));
    put(&mut body, "ParallelImageEncodingLimit", json!(0));
    put(&mut body, "CastReceiverApplications", json!([]));
    put(
        &mut body,
        "TrickplayOptions",
        json!({
            "EnableHwAcceleration": config.media_hardware_acceleration != MediaHardwareAcceleration::None,
            "EnableHwEncoding": config.media_hardware_encoding_enabled,
            "Interval": volt_server_core::artifacts::service::DEFAULT_TRICKPLAY_INTERVAL_MS,
            "WidthResolutions": [volt_server_core::artifacts::service::DEFAULT_TRICKPLAY_WIDTH],
            "TileWidth": volt_server_core::artifacts::service::DEFAULT_TRICKPLAY_TILE_WIDTH,
            "TileHeight": volt_server_core::artifacts::service::DEFAULT_TRICKPLAY_TILE_HEIGHT,
            "Qscale": volt_server_core::artifacts::service::DEFAULT_TRICKPLAY_QSCALE,
            "JpegQuality": 90,
            "ProcessThreads": 1,
        }),
    );
    put(&mut body, "EnableLegacyAuthorization", json!(true));
    put(
        &mut body,
        "Volt",
        json!({
            "DatabasePath": path_to_string(&config.database_path),
            "SearchEnabled": config.search_enabled,
            "SearchDataDir": path_to_string(&config.search_data_dir),
            "PlaybackHlsRootDir": path_to_string(&config.playback_hls_root_dir),
            "SubtitleArtifactsDir": path_to_string(&config.subtitle_artifacts_dir),
            "MediaProbeBackend": format!("{:?}", config.media_probe_backend),
            "MediaStreamBackend": format!("{:?}", config.media_stream_backend),
            "MediaSubtitleBackend": format!("{:?}", config.media_subtitle_backend),
        }),
    );

    Value::Object(body)
}

fn put(body: &mut serde_json::Map<String, Value>, key: &'static str, value: Value) {
    body.insert(key.to_string(), value);
}

fn branding_configuration() -> Value {
    json!({
        "LoginDisclaimer": "",
        "CustomCss": "",
        "SplashscreenEnabled": false,
        "SplashscreenLocation": "",
    })
}

fn encoding_configuration(config: &AppConfig) -> Value {
    let mut body = serde_json::Map::new();
    put(&mut body, "EncodingThreadCount", json!(-1));
    put(
        &mut body,
        "TranscodingTempPath",
        json!(path_to_string(&config.playback_hls_root_dir)),
    );
    put(&mut body, "FallbackFontPath", json!(""));
    put(&mut body, "EnableFallbackFont", json!(false));
    put(&mut body, "EnableAudioVbr", json!(false));
    put(&mut body, "DownMixAudioBoost", json!(2.0));
    put(&mut body, "DownMixStereoAlgorithm", json!("None"));
    put(&mut body, "MaxMuxingQueueSize", json!(2048));
    put(&mut body, "EnableThrottling", json!(false));
    put(&mut body, "ThrottleDelaySeconds", json!(180));
    put(&mut body, "EnableSegmentDeletion", json!(true));
    put(
        &mut body,
        "SegmentKeepSeconds",
        json!(config.playback_worker_idle_ttl_secs),
    );
    put(
        &mut body,
        "HardwareAccelerationType",
        json!(jellyfin_hardware_acceleration(
            config.media_hardware_acceleration
        )),
    );
    put(
        &mut body,
        "EncoderAppPath",
        json!(optional_path_to_string(config.media_ffmpeg_path.as_deref()).unwrap_or_default()),
    );
    put(
        &mut body,
        "EncoderAppPathDisplay",
        json!(
            optional_path_to_string(config.media_ffmpeg_path.as_deref())
                .unwrap_or_else(|| "ffmpeg".to_string())
        ),
    );
    put(
        &mut body,
        "VaapiDevice",
        json!(path_to_string(&config.media_vaapi_device)),
    );
    put(
        &mut body,
        "QsvDevice",
        json!(config.media_qsv_device.clone().unwrap_or_default()),
    );
    put(
        &mut body,
        "EnableTonemapping",
        json!(config.media_hardware_tonemapping_enabled),
    );
    put(&mut body, "EnableVppTonemapping", json!(false));
    put(
        &mut body,
        "EnableVideoToolboxTonemapping",
        json!(
            config.media_hardware_tonemapping_enabled
                && config.media_hardware_acceleration == MediaHardwareAcceleration::VideoToolbox
        ),
    );
    put(&mut body, "TonemappingAlgorithm", json!("bt2390"));
    put(&mut body, "TonemappingMode", json!("auto"));
    put(&mut body, "TonemappingRange", json!("auto"));
    put(&mut body, "TonemappingDesat", json!(0.0));
    put(&mut body, "TonemappingPeak", json!(100.0));
    put(&mut body, "TonemappingParam", json!(0.0));
    put(&mut body, "VppTonemappingBrightness", json!(16.0));
    put(&mut body, "VppTonemappingContrast", json!(1.0));
    put(&mut body, "H264Crf", json!(23));
    put(&mut body, "H265Crf", json!(28));
    put(&mut body, "EncoderPreset", json!("auto"));
    put(&mut body, "DeinterlaceDoubleRate", json!(false));
    put(&mut body, "DeinterlaceMethod", json!("yadif"));
    put(&mut body, "EnableDecodingColorDepth10Hevc", json!(true));
    put(&mut body, "EnableDecodingColorDepth10Vp9", json!(true));
    put(
        &mut body,
        "EnableDecodingColorDepth10HevcRext",
        json!(false),
    );
    put(
        &mut body,
        "EnableDecodingColorDepth12HevcRext",
        json!(false),
    );
    put(
        &mut body,
        "EnableEnhancedNvdecDecoder",
        json!(config.media_hardware_acceleration == MediaHardwareAcceleration::Nvenc),
    );
    put(&mut body, "PreferSystemNativeHwDecoder", json!(true));
    put(&mut body, "EnableIntelLowPowerH264HwEncoder", json!(false));
    put(&mut body, "EnableIntelLowPowerHevcHwEncoder", json!(false));
    put(
        &mut body,
        "EnableHardwareEncoding",
        json!(config.media_hardware_encoding_enabled),
    );
    put(
        &mut body,
        "AllowHevcEncoding",
        json!(config.media_allow_hevc_encoding),
    );
    put(
        &mut body,
        "AllowAv1Encoding",
        json!(config.media_allow_av1_encoding),
    );
    put(&mut body, "EnableSubtitleExtraction", json!(true));
    put(&mut body, "SubtitleExtractionTimeoutMinutes", json!(30));
    put(
        &mut body,
        "HardwareDecodingCodecs",
        json!(config.media_hardware_decoding_codecs),
    );
    put(
        &mut body,
        "AllowOnDemandMetadataBasedKeyframeExtractionForExtensions",
        json!(["mkv"]),
    );
    put(&mut body, "HlsAudioSeekStrategy", json!("TrimCopiedAudio"));

    Value::Object(body)
}

fn default_metadata_options() -> Vec<Value> {
    let empty: &[&str] = &[];
    let open_movie_database = &["The Open Movie Database"];
    let the_audio_db = &["TheAudioDB"];

    [
        ("Book", empty, empty),
        ("Movie", empty, empty),
        (
            "MusicVideo",
            open_movie_database.as_slice(),
            open_movie_database.as_slice(),
        ),
        ("Series", empty, empty),
        ("MusicAlbum", the_audio_db.as_slice(), empty),
        ("MusicArtist", the_audio_db.as_slice(), empty),
        ("BoxSet", empty, empty),
        ("Season", empty, empty),
        ("Episode", empty, empty),
    ]
    .into_iter()
    .map(
        |(item_type, disabled_metadata_fetchers, disabled_image_fetchers)| {
            metadata_options_with_fetchers(
                Some(item_type),
                disabled_metadata_fetchers,
                disabled_image_fetchers,
            )
        },
    )
    .collect()
}

fn metadata_options(item_type: Option<&str>) -> Value {
    metadata_options_with_fetchers(item_type, &[], &[])
}

fn metadata_options_with_fetchers(
    item_type: Option<&str>,
    disabled_metadata_fetchers: &[&str],
    disabled_image_fetchers: &[&str],
) -> Value {
    json!({
        "ItemType": item_type,
        "DisabledMetadataSavers": [],
        "LocalMetadataReaderOrder": [],
        "DisabledMetadataFetchers": disabled_metadata_fetchers,
        "MetadataFetcherOrder": [],
        "DisabledImageFetchers": disabled_image_fetchers,
        "ImageFetcherOrder": [],
    })
}

fn startup_wizard_completed(state: &ApiState) -> std::result::Result<bool, Response> {
    state
        .app
        .owner_bootstrap_allowed()
        .map(|allowed| !allowed)
        .map_err(|error| {
            warn!(%error, "failed to resolve first-time setup state for system configuration");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        })
}

fn data_dir(config: &AppConfig) -> std::path::PathBuf {
    config
        .database_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| ".".into())
}

fn metadata_language(language: &str) -> String {
    let trimmed = language.trim();
    if trimmed.len() >= 2 {
        trimmed.chars().take(2).collect()
    } else {
        "en".to_string()
    }
}

fn jellyfin_hardware_acceleration(value: MediaHardwareAcceleration) -> &'static str {
    match value {
        MediaHardwareAcceleration::None => "none",
        MediaHardwareAcceleration::Amf => "amf",
        MediaHardwareAcceleration::Qsv => "qsv",
        MediaHardwareAcceleration::Nvenc => "nvenc",
        MediaHardwareAcceleration::V4l2m2m => "v4l2m2m",
        MediaHardwareAcceleration::Vaapi => "vaapi",
        MediaHardwareAcceleration::VideoToolbox => "videotoolbox",
        MediaHardwareAcceleration::Rkmpp => "rkmpp",
    }
}

fn path_to_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn optional_path_to_string(path: Option<&Path>) -> Option<String> {
    path.map(path_to_string)
}

fn authenticated_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> std::result::Result<ActorContext, Response> {
    let request_is_remote = is_away_from_home(peer_addr);
    let actor = request_actor(&state.app, headers, request_is_remote)?;
    if !actor.is_authenticated() && !actor.is_system {
        return Err(StatusCode::UNAUTHORIZED.into_response());
    }
    Ok(actor)
}

fn elevated_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> std::result::Result<ActorContext, Response> {
    let request_is_remote = is_away_from_home(peer_addr);
    let actor = request_actor(&state.app, headers, request_is_remote)?;
    if actor.is_system || (actor.is_authenticated() && actor.is_admin()) {
        return Ok(actor);
    }
    if actor.is_authenticated() {
        return Err(StatusCode::FORBIDDEN.into_response());
    }
    Err(StatusCode::UNAUTHORIZED.into_response())
}
