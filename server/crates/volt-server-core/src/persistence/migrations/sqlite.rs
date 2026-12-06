use std::collections::HashSet;
use std::time::Instant;

use anyhow::{Result, anyhow, bail};
use sqlx::{Row, SqlitePool};

use super::assets::{
    self, ChecksumAlgorithm, CompiledBaseline, CompiledMigration, CompiledMigrationCatalog,
    CompiledMigrationStep, EngineScope, MigrationInstallKind,
};
use super::{
    MigrationMode, embedded_catalog, embedded_payload_bytes, load_source_migration_catalog,
};

#[derive(Debug, Clone)]
struct MigrationLedgerRow {
    version: i64,
    description: String,
    success: bool,
    checksum_algo: String,
    checksum_algo_inferred: bool,
    checksum: Vec<u8>,
}

pub async fn replay_source_catalog_for_fresh_install(
    pool: &SqlitePool,
    through_version: Option<i64>,
    enable_baselines: bool,
) -> Result<()> {
    let bundle = load_source_migration_catalog()?;
    replay_catalog_into_fresh_db(
        pool,
        &bundle.catalog,
        &bundle.payload_bytes,
        through_version,
        enable_baselines,
    )
    .await
}

pub async fn replay_catalog_into_fresh_db(
    pool: &SqlitePool,
    catalog: &CompiledMigrationCatalog,
    payload_bytes: &[u8],
    through_version: Option<i64>,
    enable_baselines: bool,
) -> Result<()> {
    ensure_migration_ledger_shape(pool).await?;

    let applied = load_applied_migrations(pool).await?;
    if !applied.is_empty() || app_object_count(pool).await? > 0 {
        bail!("replay_catalog_into_fresh_db requires an empty SQLite database");
    }

    let target_version = through_version.unwrap_or_else(|| catalog.max_version());
    if target_version <= 0 {
        return Ok(());
    }

    let mut start_version = 1;
    if enable_baselines
        && let Some(baseline) =
            catalog.latest_baseline_at_or_below(target_version, EngineScope::Sqlite)
    {
        apply_baseline(pool, catalog, payload_bytes, baseline).await?;
        start_version = baseline.through_version + 1;
    }

    apply_version_range(
        pool,
        catalog,
        payload_bytes,
        MigrationInstallKind::FreshInstall,
        start_version,
        target_version,
    )
    .await
}

#[allow(dead_code)]
pub(crate) async fn run_migrations(pool: &SqlitePool, mode: MigrationMode) -> Result<()> {
    let catalog = embedded_catalog()?;
    let payload_bytes = embedded_payload_bytes()?;
    if !matches!(mode, MigrationMode::ValidateOnly) {
        ensure_migration_ledger_shape(pool).await?;
    }

    let applied = load_applied_migrations(pool).await?;
    validate_known_migrations(&applied, &catalog, &payload_bytes)?;
    let pending = list_pending_migrations_from_applied(&applied, &catalog);
    if pending.is_empty() {
        return Ok(());
    }

    if matches!(mode, MigrationMode::ValidateOnly) {
        bail!(
            "database migration check failed; pending SQLite migrations: {}",
            pending.join(", ")
        );
    }

    match detect_install_kind(pool, &applied).await? {
        MigrationInstallKind::FreshInstall => {
            replay_catalog_into_fresh_db(pool, &catalog, &payload_bytes, None, true).await?;
        }
        MigrationInstallKind::Upgrade => {
            apply_version_range(
                pool,
                &catalog,
                &payload_bytes,
                MigrationInstallKind::Upgrade,
                1,
                catalog.max_version(),
            )
            .await?;
        }
    }

    Ok(())
}

async fn ensure_migration_ledger_shape(pool: &SqlitePool) -> Result<()> {
    sqlx::query(
        r#"
CREATE TABLE IF NOT EXISTS _sqlx_migrations (
    version BIGINT PRIMARY KEY,
    description TEXT NOT NULL,
    installed_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
    success BOOLEAN NOT NULL,
    checksum BLOB NOT NULL,
    execution_time BIGINT NOT NULL,
    checksum_algo TEXT NOT NULL DEFAULT ''
)
        "#,
    )
    .execute(pool)
    .await?;

    if !migration_table_has_column(pool, "checksum_algo").await? {
        sqlx::query(
            "ALTER TABLE _sqlx_migrations ADD COLUMN checksum_algo TEXT NOT NULL DEFAULT ''",
        )
        .execute(pool)
        .await?;
    }

    Ok(())
}

async fn migration_table_exists(pool: &SqlitePool) -> Result<bool> {
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)
           FROM sqlite_master
          WHERE type = 'table'
            AND name = '_sqlx_migrations'",
    )
    .fetch_one(pool)
    .await?;

    Ok(count > 0)
}

async fn migration_table_has_column(pool: &SqlitePool, column_name: &str) -> Result<bool> {
    if !migration_table_exists(pool).await? {
        return Ok(false);
    }

    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)
           FROM pragma_table_info('_sqlx_migrations')
          WHERE name = ?1",
    )
    .bind(column_name)
    .fetch_one(pool)
    .await?;

    Ok(count > 0)
}

async fn load_applied_migrations(pool: &SqlitePool) -> Result<Vec<MigrationLedgerRow>> {
    if !migration_table_exists(pool).await? {
        return Ok(Vec::new());
    }

    let has_checksum_algo = migration_table_has_column(pool, "checksum_algo").await?;
    let rows = if has_checksum_algo {
        sqlx::query(
            "SELECT
                 version,
                 description,
                 success,
                 checksum,
                 COALESCE(TRIM(checksum_algo), '') AS checksum_algo,
                 CASE WHEN COALESCE(TRIM(checksum_algo), '') = '' THEN 1 ELSE 0 END AS checksum_algo_inferred
             FROM _sqlx_migrations
             ORDER BY version",
        )
        .fetch_all(pool)
        .await?
    } else {
        sqlx::query(
            "SELECT
                 version,
                 description,
                 success,
                 checksum,
                 '' AS checksum_algo,
                 1 AS checksum_algo_inferred
             FROM _sqlx_migrations
             ORDER BY version",
        )
        .fetch_all(pool)
        .await?
    };

    rows.into_iter()
        .map(|row| {
            Ok(MigrationLedgerRow {
                version: row.try_get("version")?,
                description: row.try_get("description")?,
                success: row.try_get::<i64, _>("success")? != 0,
                checksum: row.try_get("checksum")?,
                checksum_algo: row.try_get("checksum_algo")?,
                checksum_algo_inferred: row.try_get::<i64, _>("checksum_algo_inferred")? != 0,
            })
        })
        .collect()
}

fn list_pending_migrations_from_applied(
    applied: &[MigrationLedgerRow],
    catalog: &CompiledMigrationCatalog,
) -> Vec<String> {
    let applied_versions: HashSet<i64> = applied
        .iter()
        .filter(|row| row.success)
        .map(|row| row.version)
        .collect();

    catalog
        .migrations
        .iter()
        .filter(|migration| !applied_versions.contains(&migration.version))
        .map(|migration| migration.key.clone())
        .collect()
}

fn validate_known_migrations(
    applied: &[MigrationLedgerRow],
    catalog: &CompiledMigrationCatalog,
    payload_bytes: &[u8],
) -> Result<()> {
    let max_supported_version = catalog.max_version();
    let mut unknown = Vec::new();
    let mut too_new = Vec::new();
    let mut invalid_checksum = Vec::new();

    for row in applied {
        if !row.success {
            bail!(
                "migration {} was not applied successfully",
                assets::migration_key_from_version_and_desc(row.version, &row.description)
            );
        }

        let key = assets::migration_key_from_version_and_desc(row.version, &row.description);
        let Some(expected) = catalog.find_migration(row.version) else {
            if row.version > max_supported_version {
                too_new.push(key);
            } else {
                unknown.push(key);
            }
            continue;
        };

        if row.checksum_algo_inferred {
            if row.checksum == expected.checksum
                || legacy_sqlite_checksum_matches(
                    ChecksumAlgorithm::Sha384,
                    &row.checksum,
                    expected,
                    payload_bytes,
                )
            {
                continue;
            }
            invalid_checksum.push(key);
            continue;
        }

        let Some(row_algo) = checksum_algo_from_str(&row.checksum_algo) else {
            invalid_checksum.push(format!("{key} ({})", row.checksum_algo));
            continue;
        };

        if row_algo == expected.checksum_algo && row.checksum == expected.checksum {
            continue;
        }

        if legacy_sqlite_checksum_matches(row_algo, &row.checksum, expected, payload_bytes) {
            continue;
        }

        invalid_checksum.push(key);
    }

    let mut problems = Vec::new();
    if !invalid_checksum.is_empty() {
        problems.push(format!(
            "checksum mismatch for migrations: {}",
            invalid_checksum.join(", ")
        ));
    }
    if !unknown.is_empty() {
        problems.push(format!(
            "unsupported migration keys: {}. Please update Volt or restore a compatible database snapshot.",
            unknown.join(", ")
        ));
    }
    if !too_new.is_empty() {
        problems.push(format!(
            "migrations newer than supported ({max_supported_version}): {}. Please update Volt.",
            too_new.join(", ")
        ));
    }

    if problems.is_empty() {
        Ok(())
    } else {
        bail!("{}", problems.join(" "))
    }
}

fn checksum_algo_from_str(value: &str) -> Option<ChecksumAlgorithm> {
    match value.trim() {
        "sha384" => Some(ChecksumAlgorithm::Sha384),
        "blake3" => Some(ChecksumAlgorithm::Blake3),
        _ => None,
    }
}

fn legacy_sqlite_checksum_matches(
    row_algo: ChecksumAlgorithm,
    row_checksum: &[u8],
    expected: &CompiledMigration,
    payload_bytes: &[u8],
) -> bool {
    if row_algo != ChecksumAlgorithm::Sha384 {
        return false;
    }

    let mut sqlite_sql_step = None;
    for step in &expected.steps {
        match step {
            CompiledMigrationStep::Sql {
                engine, payload, ..
            } if engine.applies_to(EngineScope::Sqlite) => {
                if sqlite_sql_step.is_some() {
                    return false;
                }
                sqlite_sql_step = Some(payload);
            }
            CompiledMigrationStep::Rust { engine, .. }
                if engine.applies_to(EngineScope::Sqlite) =>
            {
                return false;
            }
            _ => {}
        }
    }

    sqlite_sql_step
        .and_then(|payload| payload.bytes(payload_bytes).ok())
        .is_some_and(|bytes| ChecksumAlgorithm::Sha384.digest(bytes) == row_checksum)
}

async fn detect_install_kind(
    pool: &SqlitePool,
    applied: &[MigrationLedgerRow],
) -> Result<MigrationInstallKind> {
    if !applied.is_empty() {
        return Ok(MigrationInstallKind::Upgrade);
    }

    if app_object_count(pool).await? == 0 {
        Ok(MigrationInstallKind::FreshInstall)
    } else {
        bail!("database contains application schema or data but has no applied migration ledger")
    }
}

async fn app_object_count(pool: &SqlitePool) -> Result<i64> {
    sqlx::query_scalar(
        "SELECT COUNT(*)
           FROM sqlite_master
          WHERE name NOT LIKE 'sqlite_%'
            AND name NOT LIKE '_sqlx_%'",
    )
    .fetch_one(pool)
    .await
    .map_err(anyhow::Error::from)
}

async fn apply_baseline(
    pool: &SqlitePool,
    catalog: &CompiledMigrationCatalog,
    payload_bytes: &[u8],
    baseline: &CompiledBaseline,
) -> Result<()> {
    let sql = baseline
        .payload
        .text(payload_bytes)
        .map_err(anyhow::Error::msg)?
        .to_owned();
    let mut tx = pool.begin().await?;

    sqlx::query("PRAGMA defer_foreign_keys = ON")
        .execute(&mut *tx)
        .await?;

    if !sql.trim().is_empty() {
        sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
            .execute(&mut *tx)
            .await?;
    }

    for migration in catalog
        .migrations
        .iter()
        .filter(|migration| migration.version <= baseline.through_version)
    {
        insert_applied_migration(&mut tx, migration, 0).await?;
    }

    tx.commit().await?;
    Ok(())
}

async fn apply_version_range(
    pool: &SqlitePool,
    catalog: &CompiledMigrationCatalog,
    payload_bytes: &[u8],
    install_kind: MigrationInstallKind,
    start_version: i64,
    target_version: i64,
) -> Result<()> {
    if target_version < start_version {
        return Ok(());
    }

    let applied_versions: HashSet<i64> = load_applied_migrations(pool)
        .await?
        .into_iter()
        .filter(|row| row.success)
        .map(|row| row.version)
        .collect();

    for migration in catalog.migrations.iter().filter(|migration| {
        migration.version >= start_version && migration.version <= target_version
    }) {
        if applied_versions.contains(&migration.version) {
            continue;
        }
        apply_single_migration(pool, migration, payload_bytes, install_kind).await?;
    }

    Ok(())
}

async fn apply_single_migration(
    pool: &SqlitePool,
    migration: &CompiledMigration,
    payload_bytes: &[u8],
    install_kind: MigrationInstallKind,
) -> Result<()> {
    let start = Instant::now();
    let mut tx = pool.begin().await?;

    for step in &migration.steps {
        if !step.engine().applies_to(EngineScope::Sqlite) || !step.scope().applies_to(install_kind)
        {
            continue;
        }

        match step {
            CompiledMigrationStep::Sql { payload, .. } => {
                let sql = payload
                    .text(payload_bytes)
                    .map_err(anyhow::Error::msg)?
                    .to_owned();
                if sql.trim().is_empty() {
                    continue;
                }
                sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
                    .execute(&mut *tx)
                    .await
                    .map_err(|error| {
                        anyhow!(
                            "failed to apply SQLite migration {:04}: {error}",
                            migration.version
                        )
                    })?;
            }
            CompiledMigrationStep::Rust { hook_id, .. } => {
                run_rust_hook(hook_id, migration.version).await?;
            }
        }
    }

    let elapsed_ns = start.elapsed().as_nanos().min(i64::MAX as u128) as i64;
    insert_applied_migration(&mut tx, migration, elapsed_ns).await?;
    tx.commit().await?;
    Ok(())
}

async fn insert_applied_migration(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    migration: &CompiledMigration,
    execution_time: i64,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO _sqlx_migrations
            (version, description, success, checksum, execution_time, checksum_algo)
         VALUES (?1, ?2, 1, ?3, ?4, ?5)",
    )
    .bind(migration.version)
    .bind(&migration.description)
    .bind(&migration.checksum)
    .bind(execution_time)
    .bind(migration.checksum_algo.as_str())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn run_rust_hook(hook_id: &str, _version: i64) -> Result<()> {
    super::hook_ids::validate_migration_hook_id(hook_id).map_err(anyhow::Error::msg)?;
    bail!("unknown SQLite migration hook id '{hook_id}'")
}
