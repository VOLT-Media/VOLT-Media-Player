use anyhow::{Context, Result, anyhow};
use volt_model::media_runtime::{
    EncodingProfile, HardwareAccelerationDecodePolicy, HardwareAccelerationPolicyMode,
    HardwareAccelerationStackKind, HardwareAccelerationStatus,
};

use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{SqlArg, SqlExec, SqlRuntime, StoreDatastore};

use super::{
    HardwareAccelerationPolicySettings, PersistedHardwareAccelerationState,
    VALIDATION_SCHEMA_VERSION,
};

const SINGLETON_ROW_ID: i32 = 1;

#[derive(Clone)]
pub(crate) struct HardwareAccelerationStore {
    datastore: StoreDatastore,
}

impl std::fmt::Debug for HardwareAccelerationStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HardwareAccelerationStore")
            .finish_non_exhaustive()
    }
}

impl HardwareAccelerationStore {
    pub(crate) fn new(datastore: StoreDatastore) -> Self {
        Self { datastore }
    }

    pub(super) fn load_policy_settings(&self) -> Result<HardwareAccelerationPolicySettings> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            let Some(row) = SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "
                SELECT policy_mode, encoding_profile,
                       forced_stack_kind,
                       hardware_decoding_codecs_json,
                       enable_decoding_color_depth_10_hevc,
                       enable_decoding_color_depth_10_vp9,
                       enable_decoding_color_depth_10_hevc_rext,
                       enable_decoding_color_depth_12_hevc_rext,
                       updated_at_ms
                  FROM hardware_acceleration_policy
                 WHERE singleton_id = {}
                ",
                &[SqlArg::I32(SINGLETON_ROW_ID)],
            )
            .await?
            else {
                return Ok(HardwareAccelerationPolicySettings::default());
            };

            Ok(HardwareAccelerationPolicySettings {
                encoding_profile: match row.text("encoding_profile")?.as_str() {
                    "normal" => EncodingProfile::Normal,
                    "performance" => EncodingProfile::Performance,
                    "quality" => EncodingProfile::Quality,
                    _ => return Err(anyhow!("invalid stored encoding profile")),
                },
                policy_mode: parse_policy_mode(&row.text("policy_mode")?)?,
                forced_stack_kind: row
                    .opt_text("forced_stack_kind")?
                    .map(|value| parse_stack_kind(&value))
                    .transpose()?,
                decode_policy: HardwareAccelerationDecodePolicy {
                    hardware_decoding_codecs: serde_json::from_str(
                        &row.text("hardware_decoding_codecs_json")?,
                    )
                    .context("parse hardware_decoding_codecs_json")?,
                    enable_decoding_color_depth_10_hevc: row
                        .bool("enable_decoding_color_depth_10_hevc")?,
                    enable_decoding_color_depth_10_vp9: row
                        .bool("enable_decoding_color_depth_10_vp9")?,
                    enable_decoding_color_depth_10_hevc_rext: row
                        .bool("enable_decoding_color_depth_10_hevc_rext")?,
                    enable_decoding_color_depth_12_hevc_rext: row
                        .bool("enable_decoding_color_depth_12_hevc_rext")?,
                },
                updated_at_ms: u64_from_i64(row.i64("updated_at_ms")?, "updated_at_ms")?,
            })
        })
    }

    pub(super) fn save_policy_settings(
        &self,
        settings: &HardwareAccelerationPolicySettings,
    ) -> Result<()> {
        let datastore = self.datastore.clone();
        let settings = settings.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "save_hardware_acceleration_policy", |tx| {
                let settings = settings.clone();
                Box::pin(async move {
                    let decoding_codecs_json =
                        serde_json::to_string(&settings.decode_policy.hardware_decoding_codecs)
                            .context("serialize hardware decoding codecs")?;
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "
                        INSERT INTO hardware_acceleration_policy (
                            singleton_id,
                            policy_mode,
                            encoding_profile,
                            forced_stack_kind,
                            hardware_decoding_codecs_json,
                            enable_decoding_color_depth_10_hevc,
                            enable_decoding_color_depth_10_vp9,
                            enable_decoding_color_depth_10_hevc_rext,
                            enable_decoding_color_depth_12_hevc_rext,
                            updated_at_ms
                        ) VALUES ({}, {}, {}, {}, {}, {}, {}, {}, {}, {})
                        ON CONFLICT(singleton_id) DO UPDATE SET
                            policy_mode = excluded.policy_mode,
                            encoding_profile = excluded.encoding_profile,
                            forced_stack_kind = excluded.forced_stack_kind,
                            hardware_decoding_codecs_json = excluded.hardware_decoding_codecs_json,
                            enable_decoding_color_depth_10_hevc = excluded.enable_decoding_color_depth_10_hevc,
                            enable_decoding_color_depth_10_vp9 = excluded.enable_decoding_color_depth_10_vp9,
                            enable_decoding_color_depth_10_hevc_rext = excluded.enable_decoding_color_depth_10_hevc_rext,
                            enable_decoding_color_depth_12_hevc_rext = excluded.enable_decoding_color_depth_12_hevc_rext,
                            updated_at_ms = excluded.updated_at_ms
                        ",
                        &[
                            SqlArg::I32(SINGLETON_ROW_ID),
                            SqlArg::Text(settings.policy_mode.as_str().to_string()),
                            SqlArg::Text(settings.encoding_profile.as_str().to_string()),
                            SqlArg::OptText(
                                settings
                                    .forced_stack_kind
                                    .map(|kind| kind.as_str().to_string()),
                            ),
                            SqlArg::Text(decoding_codecs_json),
                            SqlArg::Bool(
                                settings
                                    .decode_policy
                                    .enable_decoding_color_depth_10_hevc,
                            ),
                            SqlArg::Bool(
                                settings
                                    .decode_policy
                                    .enable_decoding_color_depth_10_vp9,
                            ),
                            SqlArg::Bool(
                                settings
                                    .decode_policy
                                    .enable_decoding_color_depth_10_hevc_rext,
                            ),
                            SqlArg::Bool(
                                settings
                                    .decode_policy
                                    .enable_decoding_color_depth_12_hevc_rext,
                            ),
                            SqlArg::I64(i64_from_u64(settings.updated_at_ms, "updated_at_ms")?),
                        ],
                    )
                    .await?;
                    Ok(())
                })
            })
            .await
        })
    }

    pub(super) fn load_persisted_state(
        &self,
    ) -> Result<Option<PersistedHardwareAccelerationState>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            let Some(row) = SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "
                SELECT host_fingerprint,
                       ffmpeg_version,
                       fixture_bundle_digest,
                       validation_schema_version,
                       status_json
                  FROM hardware_acceleration_validation_state
                 WHERE singleton_id = {}
                ",
                &[SqlArg::I32(SINGLETON_ROW_ID)],
            )
            .await?
            else {
                return Ok(None);
            };

            let status_json = row
                .opt_json("status_json")?
                .ok_or_else(|| anyhow!("hardware acceleration status_json was null"))?;
            let status = serde_json::from_value::<HardwareAccelerationStatus>(status_json)
                .context("failed to decode persisted hardware acceleration status")?;

            Ok(Some(PersistedHardwareAccelerationState {
                host_fingerprint: row.text("host_fingerprint")?,
                ffmpeg_version: row.opt_text("ffmpeg_version")?,
                fixture_bundle_digest: row.opt_text("fixture_bundle_digest")?,
                validation_schema_version: u32_from_i64(
                    row.i64("validation_schema_version")?,
                    "validation_schema_version",
                )?,
                status,
            }))
        })
    }

    pub(super) fn save_persisted_state(&self, status: &HardwareAccelerationStatus) -> Result<()> {
        let datastore = self.datastore.clone();
        let status = status.clone();
        wait_for_sql(async move {
            let status_json = serde_json::to_value(&status)
                .context("failed to encode hardware acceleration status")?;
            let host_fingerprint = status.host_fingerprint.clone();
            let ffmpeg_version = status.ffmpeg_version.clone();
            let fixture_bundle_digest = status.fixture_bundle_digest.clone();
            let updated_at_ms = i64_from_u64(
                status.last_completed_validation_at_ms.unwrap_or(0),
                "updated_at_ms",
            )?;
            SqlRuntime::run_in_transaction(
                &datastore,
                "save_hardware_acceleration_validation_state",
                |tx| {
                    let host_fingerprint = host_fingerprint.clone();
                    let ffmpeg_version = ffmpeg_version.clone();
                    let fixture_bundle_digest = fixture_bundle_digest.clone();
                    let status_json = status_json.clone();
                    Box::pin(async move {
                        SqlRuntime::execute(
                            SqlExec::Tx(tx),
                            "
                            INSERT INTO hardware_acceleration_validation_state (
                                singleton_id,
                                host_fingerprint,
                                ffmpeg_version,
                                fixture_bundle_digest,
                                validation_schema_version,
                                status_json,
                                updated_at_ms
                            ) VALUES ({}, {}, {}, {}, {}, {}, {})
                            ON CONFLICT(singleton_id) DO UPDATE SET
                                host_fingerprint = excluded.host_fingerprint,
                                ffmpeg_version = excluded.ffmpeg_version,
                                fixture_bundle_digest = excluded.fixture_bundle_digest,
                                validation_schema_version = excluded.validation_schema_version,
                                status_json = excluded.status_json,
                                updated_at_ms = excluded.updated_at_ms
                            ",
                            &[
                                SqlArg::I32(SINGLETON_ROW_ID),
                                SqlArg::Text(host_fingerprint),
                                SqlArg::OptText(ffmpeg_version),
                                SqlArg::OptText(fixture_bundle_digest),
                                SqlArg::I64(i64::from(VALIDATION_SCHEMA_VERSION)),
                                SqlArg::Json(status_json),
                                SqlArg::I64(updated_at_ms),
                            ],
                        )
                        .await?;
                        Ok(())
                    })
                },
            )
            .await
        })
    }
}

fn parse_policy_mode(value: &str) -> Result<HardwareAccelerationPolicyMode> {
    match value {
        "automatic" => Ok(HardwareAccelerationPolicyMode::Automatic),
        "software_only" => Ok(HardwareAccelerationPolicyMode::SoftwareOnly),
        "force_stack" => Ok(HardwareAccelerationPolicyMode::ForceStack),
        _ => Err(anyhow!(
            "unknown hardware acceleration policy mode `{value}`"
        )),
    }
}

fn parse_stack_kind(value: &str) -> Result<HardwareAccelerationStackKind> {
    match value {
        "qsv" => Ok(HardwareAccelerationStackKind::Qsv),
        "vaapi" => Ok(HardwareAccelerationStackKind::Vaapi),
        "nvenc" => Ok(HardwareAccelerationStackKind::Nvenc),
        "amf" => Ok(HardwareAccelerationStackKind::Amf),
        "v4l2m2m" => Ok(HardwareAccelerationStackKind::V4l2m2m),
        "videotoolbox" => Ok(HardwareAccelerationStackKind::Videotoolbox),
        "rkmpp" => Ok(HardwareAccelerationStackKind::Rkmpp),
        _ => Err(anyhow!(
            "unknown hardware acceleration stack kind `{value}`"
        )),
    }
}

fn i64_from_u64(value: u64, column: &str) -> Result<i64> {
    i64::try_from(value).with_context(|| format!("{column} exceeds i64 range"))
}

fn u64_from_i64(value: i64, column: &str) -> Result<u64> {
    u64::try_from(value).with_context(|| format!("{column} was negative"))
}

fn u32_from_i64(value: i64, column: &str) -> Result<u32> {
    u32::try_from(value).with_context(|| format!("{column} exceeds u32 range"))
}
