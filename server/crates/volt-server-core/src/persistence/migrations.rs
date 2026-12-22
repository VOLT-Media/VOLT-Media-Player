pub mod assets;
pub mod hook_ids;
pub mod sqlite;

use std::path::PathBuf;

use anyhow::{Result, anyhow};

use self::assets::{CompiledMigrationBundle, CompiledMigrationCatalog};

const CURRENT_MIGRATION_VERSION: u32 = 55;
const EMBEDDED_MIGRATION_CATALOG: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/migration_catalog.json.zst"));
const EMBEDDED_MIGRATION_PAYLOAD: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/migration_payload.bin.zst"));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MigrationMode {
    Apply,
    ValidateOnly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddedMigrationDescriptor {
    pub filename: String,
    pub key: String,
    pub checksum_algo: String,
    pub checksum: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationPlan {
    pub expected_version: u32,
}

impl Default for MigrationPlan {
    fn default() -> Self {
        Self {
            expected_version: CURRENT_MIGRATION_VERSION,
        }
    }
}

pub fn list_embedded_migrations() -> Result<Vec<EmbeddedMigrationDescriptor>> {
    let catalog = embedded_catalog()?;
    Ok(catalog
        .migrations
        .iter()
        .map(|migration| EmbeddedMigrationDescriptor {
            filename: migration.filename.clone(),
            key: migration.key.clone(),
            checksum_algo: migration.checksum_algo.as_str().to_string(),
            checksum: assets::checksum_hex(&migration.checksum),
        })
        .collect())
}

pub fn list_embedded_migration_keys() -> Vec<String> {
    embedded_catalog()
        .map(|catalog| {
            catalog
                .migrations
                .iter()
                .map(|migration| migration.key.clone())
                .collect()
        })
        .unwrap_or_default()
}

pub fn load_source_migration_catalog() -> Result<CompiledMigrationBundle> {
    assets::compile_source_bundle(&source_db_root()).map_err(anyhow::Error::msg)
}

pub(crate) fn embedded_catalog() -> Result<CompiledMigrationCatalog> {
    let bytes = zstd::stream::decode_all(EMBEDDED_MIGRATION_CATALOG)
        .map_err(|error| anyhow!("failed to decompress migration catalog: {error}"))?;
    assets::decode_catalog(&bytes).map_err(anyhow::Error::msg)
}

pub(crate) fn embedded_payload_bytes() -> Result<Vec<u8>> {
    zstd::stream::decode_all(EMBEDDED_MIGRATION_PAYLOAD)
        .map_err(|error| anyhow!("failed to decompress migration payload: {error}"))
}

fn source_db_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/persistence/db")
}

#[cfg(test)]
mod catalog_tests {
    use super::*;
    use crate::persistence::migrations::assets::EngineScope;

    #[test]
    fn source_catalog_registers_sqlite_and_postgres_baselines() -> Result<()> {
        let bundle = load_source_migration_catalog()?;

        assert_eq!(bundle.catalog.max_version(), i64::from(CURRENT_MIGRATION_VERSION));
        assert!(
            bundle
                .catalog
                .latest_baseline_at_or_below(10, EngineScope::Sqlite)
                .is_some_and(|baseline| baseline.file == "baselines/0010_sqlite_baseline.sql")
        );
        assert!(
            bundle
                .catalog
                .latest_baseline_at_or_below(10, EngineScope::Postgres)
                .is_some_and(|baseline| baseline.file == "baselines/0010_postgres_baseline.sql")
        );

        Ok(())
    }

    /// Branches number their migrations independently, so two can pick the same number or
    /// leave a file out of the manifest while merging. Either one must fail here.
    #[test]
    fn every_migration_file_has_one_manifest_entry_with_its_number() -> Result<()> {
        use std::collections::BTreeMap;

        let root = source_db_root();
        let manifest = assets::load_source_manifest(&root).map_err(anyhow::Error::msg)?;
        let mut listed = BTreeMap::new();
        for migration in &manifest.migrations {
            for step in &migration.steps {
                let assets::SourceMigrationStep::Sql { file, .. } = step else {
                    continue;
                };
                let name = file.trim_start_matches("migrations/").to_string();
                assert!(
                    name.starts_with(&format!("{:04}_", migration.version)),
                    "{name} is listed under migration {:04}",
                    migration.version
                );
                assert!(
                    listed.insert(name.clone(), migration.version).is_none(),
                    "{name} is listed twice in migration_manifest.toml"
                );
            }
        }
        for entry in std::fs::read_dir(root.join("migrations"))? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            let Some(version) = name.get(..4).and_then(|prefix| prefix.parse::<i64>().ok()) else {
                continue;
            };
            assert!(
                version <= manifest.legacy_sql.through_version || listed.contains_key(&name),
                "{name} is missing from migration_manifest.toml; use the next free number"
            );
        }
        Ok(())
    }

    #[test]
    fn embedded_catalog_exposes_current_migration_keys() {
        let keys = list_embedded_migration_keys();

        assert_eq!(keys.len(), CURRENT_MIGRATION_VERSION as usize);
        assert_eq!(keys[0], "0001_initial_schema");
        assert_eq!(keys[9], "0010_metadata_enrichment_schema");
        assert_eq!(keys[10], "0011_search_projection_schema");
        assert_eq!(keys[11], "0012_operations_metrics_schema");
        assert_eq!(keys[12], "0013_user_item_data_schema");
        assert_eq!(keys[13], "0014_hardware_acceleration_state_schema");
        assert_eq!(keys[14], "0015_playback_transcode_execution_path_state");
        assert_eq!(keys[15], "0016_playback_player_state");
        assert_eq!(keys[16], "0017_device_client_capabilities");
        assert_eq!(keys[17], "0018_plugin_repositories");
        assert_eq!(keys[18], "0019_configuration_overrides");
        assert_eq!(keys[19], "0020_api_keys");
        assert_eq!(keys[20], "0021_playlists");
        assert_eq!(keys[21], "0022_collections");
        assert_eq!(keys[22], "0023_trickplay_artifacts");
        assert_eq!(keys[23], "0024_movie_genres");
        assert_eq!(keys[24], "0025_user_item_rating");
        assert_eq!(keys[25], "0026_device_custom_name");
        assert_eq!(keys[26], "0027_display_preferences");
        assert_eq!(keys[27], "0028_library_root_paths");
        assert_eq!(keys[28], "0029_library_root_collection_type");
        assert_eq!(keys[29], "0030_movie_version_links");
        assert_eq!(keys[30], "0031_library_root_enabled");
        assert_eq!(keys[31], "0032_smg_pq_enrollment");
        assert_eq!(keys[32], "0033_media_source_owner_index");
        assert_eq!(keys[33], "0034_adaptive_recommendations");
        assert_eq!(keys[34], "0035_authorized_clients");
        assert_eq!(keys[37], "0038_external_library_videos");
        assert_eq!(keys[38], "0039_server_ownership");
        assert_eq!(keys[39], "0040_owner_authenticator");
        assert_eq!(keys[40], "0041_account_viewing_policy");
        assert_eq!(keys[41], "0042_youtube_link_metadata");
        assert_eq!(keys[42], "0043_local_video_artwork");
        assert_eq!(keys[43], "0044_media_segments");
        assert_eq!(keys[44], "0045_movie_release_date");
        assert_eq!(keys[45], "0046_account_links");
        assert_eq!(keys[46], "0047_title_matching");
        assert_eq!(keys[47], "0048_library_integrity");
        assert_eq!(keys[48], "0049_notifications");
        assert_eq!(keys[49], "0050_integrations");
        assert_eq!(keys[50], "0051_offline_downloads");
        assert_eq!(keys[51], "0052_playback_version_choices");
        assert_eq!(keys[52], "0053_single_sign_on");
        assert_eq!(keys[53], "0054_book_progress");
        assert_eq!(keys[54], "0055_plugins");
    }
}
