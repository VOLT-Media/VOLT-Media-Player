use std::collections::HashSet;
use std::time::Instant;

use anyhow::{Result, anyhow, bail};
use sqlx::{PgPool, Row};

use crate::persistence::migrations::assets::{
    self, CompiledBaseline, CompiledMigration, CompiledMigrationCatalog, CompiledMigrationStep,
    EngineScope, MigrationInstallKind,
};
use crate::persistence::migrations::{
    MigrationMode, embedded_catalog, embedded_payload_bytes, load_source_migration_catalog,
};

#[derive(Debug, Clone)]
struct MigrationLedgerRow {
    version: i64,
    description: String,
    success: bool,
    checksum_algo: String,
    checksum: Vec<u8>,
}

pub async fn replay_source_catalog_for_fresh_install(
    pool: &PgPool,
    through_version: Option<i64>,
) -> Result<()> {
    let bundle = load_source_migration_catalog()?;
    replay_catalog_into_fresh_db(
        pool,
        &bundle.catalog,
        &bundle.payload_bytes,
        through_version,
    )
    .await
}

pub async fn replay_catalog_into_fresh_db(
    pool: &PgPool,
    catalog: &CompiledMigrationCatalog,
    payload_bytes: &[u8],
    through_version: Option<i64>,
) -> Result<()> {
    ensure_migration_ledger_shape(pool).await?;

    let applied = load_applied_migrations(pool).await?;
    if !applied.is_empty() || app_object_count(pool).await? > 0 {
        bail!("replay_catalog_into_fresh_db requires an empty PostgreSQL database");
    }

    let target_version = through_version.unwrap_or_else(|| catalog.max_version());
    if target_version <= 0 {
        return Ok(());
    }

    let baseline = catalog
        .latest_baseline_at_or_below(target_version, EngineScope::Postgres)
        .ok_or_else(|| anyhow!("missing PostgreSQL baseline at or below {target_version:04}"))?;

    apply_postgres_baseline(pool, catalog, payload_bytes, baseline).await?;
    apply_version_range(
        pool,
        catalog,
        payload_bytes,
        MigrationInstallKind::FreshInstall,
        baseline.through_version + 1,
        target_version,
    )
    .await
}

#[allow(dead_code)]
pub(crate) async fn run_migrations(pool: &PgPool, mode: MigrationMode) -> Result<()> {
    let catalog = embedded_catalog()?;
    if !matches!(mode, MigrationMode::ValidateOnly) {
        ensure_migration_ledger_shape(pool).await?;
    }

    let applied = load_applied_migrations(pool).await?;
    validate_known_migrations(&applied, &catalog)?;
    let pending = list_pending_migrations_from_applied(&applied, &catalog);
    if pending.is_empty() {
        return Ok(());
    }

    if matches!(mode, MigrationMode::ValidateOnly) {
        bail!(
            "database migration check failed; pending PostgreSQL migrations: {}",
            pending.join(", ")
        );
    }

    let payload_bytes = embedded_payload_bytes()?;
    match detect_install_kind(pool, &applied).await? {
        MigrationInstallKind::FreshInstall => {
            let target_version = catalog.max_version();
            let baseline = catalog
                .latest_baseline_at_or_below(target_version, EngineScope::Postgres)
                .ok_or_else(|| {
                    anyhow!("missing PostgreSQL baseline through {target_version:04}")
                })?;
            apply_postgres_baseline(pool, &catalog, &payload_bytes, baseline).await?;
            apply_version_range(
                pool,
                &catalog,
                &payload_bytes,
                MigrationInstallKind::FreshInstall,
                baseline.through_version + 1,
                target_version,
            )
            .await?;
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

async fn ensure_migration_ledger_shape(pool: &PgPool) -> Result<()> {
    sqlx::raw_sql(
        r#"
CREATE TABLE IF NOT EXISTS _sqlx_migrations (
    version BIGINT PRIMARY KEY,
    description TEXT NOT NULL,
    installed_on TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    success BOOLEAN NOT NULL,
    checksum BYTEA NOT NULL,
    execution_time BIGINT NOT NULL,
    checksum_algo TEXT NOT NULL DEFAULT 'sha384',
    runtime_version TEXT NOT NULL DEFAULT '',
    error_message TEXT
)
        "#,
    )
    .execute(pool)
    .await?;

    Ok(())
}

async fn migration_table_exists(pool: &PgPool) -> Result<bool> {
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1
              FROM information_schema.tables
             WHERE table_schema = current_schema()
               AND table_name = '_sqlx_migrations'
        )",
    )
    .fetch_one(pool)
    .await?;

    Ok(exists)
}

async fn load_applied_migrations(pool: &PgPool) -> Result<Vec<MigrationLedgerRow>> {
    if !migration_table_exists(pool).await? {
        return Ok(Vec::new());
    }

    let rows = sqlx::query(
        "SELECT
             version,
             description,
             success,
             checksum,
             COALESCE(NULLIF(BTRIM(checksum_algo), ''), 'sha384') AS checksum_algo
         FROM _sqlx_migrations
         ORDER BY version",
    )
    .fetch_all(pool)
    .await?;

    rows.into_iter()
        .map(|row| {
            Ok(MigrationLedgerRow {
                version: row.try_get("version")?,
                description: row.try_get("description")?,
                success: row.try_get("success")?,
                checksum: row.try_get("checksum")?,
                checksum_algo: row.try_get("checksum_algo")?,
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
) -> Result<()> {
    let max_supported_version = catalog.max_version();
    let mut unknown = Vec::new();
    let mut invalid_checksum = Vec::new();

    for row in applied {
        if !row.success {
            bail!(
                "PostgreSQL migration {} was not applied successfully",
                assets::migration_key_from_version_and_desc(row.version, &row.description)
            );
        }

        let key = assets::migration_key_from_version_and_desc(row.version, &row.description);
        let Some(expected) = catalog.find_migration(row.version) else {
            if row.version > max_supported_version {
                unknown.push(key);
            }
            continue;
        };

        if row.checksum_algo != expected.checksum_algo.as_str() || row.checksum != expected.checksum
        {
            invalid_checksum.push(key);
        }
    }

    if !invalid_checksum.is_empty() {
        bail!(
            "checksum mismatch for PostgreSQL migrations: {}",
            invalid_checksum.join(", ")
        );
    }

    if !unknown.is_empty() {
        bail!(
            "PostgreSQL migrations newer than supported ({max_supported_version}): {}. Please update Volt.",
            unknown.join(", ")
        );
    }

    Ok(())
}

async fn detect_install_kind(
    pool: &PgPool,
    applied: &[MigrationLedgerRow],
) -> Result<MigrationInstallKind> {
    if !applied.is_empty() {
        return Ok(MigrationInstallKind::Upgrade);
    }

    if app_object_count(pool).await? == 0 {
        Ok(MigrationInstallKind::FreshInstall)
    } else {
        bail!(
            "PostgreSQL database contains application schema or data but has no applied migration ledger"
        )
    }
}

async fn app_object_count(pool: &PgPool) -> Result<i64> {
    sqlx::query_scalar(
        "SELECT COUNT(*)
           FROM information_schema.tables
          WHERE table_schema = current_schema()
            AND table_name NOT LIKE '_sqlx_%'",
    )
    .fetch_one(pool)
    .await
    .map_err(anyhow::Error::from)
}

async fn apply_postgres_baseline(
    pool: &PgPool,
    catalog: &CompiledMigrationCatalog,
    payload_bytes: &[u8],
    baseline: &CompiledBaseline,
) -> Result<()> {
    let mut tx = pool.begin().await?;
    let baseline_sql = baseline
        .payload
        .text(payload_bytes)
        .map_err(anyhow::Error::msg)?;

    sqlx::raw_sql(sqlx::AssertSqlSafe(baseline_sql.to_owned()))
        .execute(&mut *tx)
        .await?;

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
    pool: &PgPool,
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
    pool: &PgPool,
    migration: &CompiledMigration,
    payload_bytes: &[u8],
    install_kind: MigrationInstallKind,
) -> Result<()> {
    let start = Instant::now();
    let mut tx = pool.begin().await?;

    for step in &migration.steps {
        if !step.engine().applies_to(EngineScope::Postgres)
            || !step.scope().applies_to(install_kind)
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
                            "failed to apply PostgreSQL migration {:04}: {error}",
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
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    migration: &CompiledMigration,
    execution_time: i64,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO _sqlx_migrations
            (version, description, success, checksum, execution_time, checksum_algo)
         VALUES ($1, $2, TRUE, $3, $4, $5)",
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
    crate::persistence::migrations::hook_ids::validate_migration_hook_id(hook_id)
        .map_err(anyhow::Error::msg)?;
    bail!("unknown PostgreSQL migration hook id '{hook_id}'")
}
