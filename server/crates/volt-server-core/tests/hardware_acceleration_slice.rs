use anyhow::{Context, Result};
use tempfile::tempdir;
use volt_model::media_runtime::{EncodingProfile, HardwareAccelerationDecodePolicy, HardwareAccelerationPolicyMode};
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::{App, AppConfig};

fn test_config(database_path: std::path::PathBuf) -> AppConfig {
    let mut config = AppConfig::default();
    let root = database_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .to_path_buf();
    config.database_path = database_path;
    config.search_data_dir = root.join("search-data");
    config.media_ffmpeg_path = Some(root.join("missing-ffmpeg"));
    config.media_ffprobe_path = Some(root.join("missing-ffprobe"));
    config.media_tools_path_fallback_enabled = false;
    config
}

#[test]
fn hardware_acceleration_policy_should_persist_across_app_restart() -> Result<()> {
    let temp = tempdir()?;
    let database_path = temp.path().join("volt.sqlite3");

    hardware_acceleration_policy_persistence_case(
        test_config(database_path),
        DatastoreEngine::Sqlite,
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn hardware_acceleration_policy_should_work_with_postgres_when_env_url_is_available()
-> Result<()> {
    let Some(raw_url) = std::env::var("VOLT_TEST_POSTGRES_URL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    else {
        eprintln!(
            "skipping PostgreSQL hardware acceleration core smoke; VOLT_TEST_POSTGRES_URL is not set"
        );
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("volt_core_hardware_accel_{}", uuid::Uuid::now_v7().simple());

    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&admin_pool)
        .await
        .context("create postgres test schema")?;

    let result: Result<()> = async {
        let temp = tempdir()?;
        let mut config = test_config(temp.path().join("volt.sqlite3"));
        config.datastore_url = Some(postgres_url_with_search_path(&raw_url, &schema)?);
        hardware_acceleration_policy_persistence_case(config, DatastoreEngine::Postgres)
    }
    .await;

    sqlx::query(sqlx::AssertSqlSafe(format!(
        "DROP SCHEMA IF EXISTS {schema} CASCADE"
    )))
    .execute(&admin_pool)
    .await
    .context("drop postgres test schema")?;

    result
}

fn hardware_acceleration_policy_persistence_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let app = App::new(config.clone())?;
    assert_eq!(app.datastore().engine(), expected_engine);
    let decode_policy = HardwareAccelerationDecodePolicy {
        hardware_decoding_codecs: vec!["h264".to_string(), "hevc".to_string(), "vp9".to_string()],
        enable_decoding_color_depth_10_hevc: false,
        enable_decoding_color_depth_10_vp9: false,
        enable_decoding_color_depth_10_hevc_rext: true,
        enable_decoding_color_depth_12_hevc_rext: true,
    };
    assert_eq!(app.hardware_acceleration_status(&app.system_actor())?.encoding_profile, EncodingProfile::Normal);
    let status = app.set_playback_encoding_settings_with_action(
        &app.system_action_context(),
        &app.system_actor(),
        HardwareAccelerationPolicyMode::SoftwareOnly,
        None,
        Some(decode_policy.clone()),
        Some(EncodingProfile::Quality),
    )?;
    assert_eq!(
        status.policy_mode,
        HardwareAccelerationPolicyMode::SoftwareOnly
    );
    assert_eq!(status.decode_policy, decode_policy);
    assert_eq!(status.encoding_profile, EncodingProfile::Quality);
    // Older clients omit this option and must preserve the saved preference.
    let status = app.set_hardware_acceleration_policy_with_action(&app.system_action_context(), &app.system_actor(), HardwareAccelerationPolicyMode::SoftwareOnly, None, None)?;
    assert_eq!(status.encoding_profile, EncodingProfile::Quality);
    drop(app);

    let restarted = App::new(config)?;
    assert_eq!(restarted.datastore().engine(), expected_engine);
    let status = restarted.hardware_acceleration_status(&restarted.system_actor())?;
    assert_eq!(
        status.policy_mode,
        HardwareAccelerationPolicyMode::SoftwareOnly
    );
    assert_eq!(status.decode_policy, decode_policy);
    assert_eq!(status.encoding_profile, EncodingProfile::Quality);
    Ok(())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}
