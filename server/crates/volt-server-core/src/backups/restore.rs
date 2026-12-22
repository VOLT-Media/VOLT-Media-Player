//! Restoring happens in two steps, so that a bad backup never costs the running
//! server its data.
//!
//! 1. While the server runs, [`BackupService::stage_restore`] unpacks the backup
//!    beside the live data, checks it, and upgrades its database.
//! 2. When the server next starts, [`apply_pending`] swaps the folders by renaming
//!    them. The old data stays until the server has opened the restored database;
//!    if that fails, [`AppliedRestore::roll_back`] puts it back.
//!
//! Every rename can be repeated, so a power cut in the middle is finished on the
//! next start.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use uuid::Uuid;
use volt_model::common::time::TimestampMs;

use super::model::{BackupEntry, BackupManifest, RestoreResult};
use super::service::{WorkDir, connect};
use super::{
    ARTWORK_ROOTS, BackupService, CORE_ROOTS, DATABASE_ENTRY, KODI_ROOT, REMOTE_ACCESS_ROOT,
    archive, data_dir, live_root, run_database_work, sqlite_database_path,
};
use crate::config::AppConfig;
use crate::persistence::migrations::{MigrationMode, MigrationPlan};
use crate::persistence::sqlite::services::SqliteServices;

const PENDING_DIR: &str = "restore-pending";
const PREVIOUS_DIR: &str = "restore-previous";
const STAGING_PREFIX: &str = ".volt-restore-";
const PLAN_FILE: &str = "restore.json";
const RESULT_FILE: &str = "restore-result.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RestorePlan {
    backup_file_name: String,
    backup_created_at_ms: u64,
    roots: Vec<String>,
}

impl BackupService {
    /// Prepares `backup` to replace this server's data on the next start.
    /// `keep_client` is the approved device that asked, so that it is not locked
    /// out when the backup does not know it.
    pub fn stage_restore(&self, backup: &BackupEntry, keep_client: Option<Uuid>) -> Result<()> {
        let database = self.database()?;
        let home = data_dir(database);
        let pending = home.join(PENDING_DIR);
        ensure!(
            !pending.exists(),
            "Another restore is already waiting for the server to restart."
        );
        let staging = WorkDir(home.join(format!("{STAGING_PREFIX}{}", Uuid::now_v7())));
        archive::create_private_dir(&staging.0)?;
        let manifest = archive::extract(&backup.path, &staging.0)?;
        let newest = i64::from(MigrationPlan::default().expected_version);
        ensure!(
            manifest.schema_version <= newest,
            "This backup was made by a newer version of VOLT ({}). Update this server first.",
            manifest.server_version
        );
        prepare_database(
            &staging.0.join(DATABASE_ENTRY),
            &manifest,
            database,
            keep_client,
        )?;

        let mut roots = CORE_ROOTS.to_vec();
        roots.push(KODI_ROOT);
        if manifest.includes_artwork {
            roots.extend(ARTWORK_ROOTS);
        }
        // Backups from before remote access existed leave the current settings alone.
        if staging.0.join("files").join(REMOTE_ACCESS_ROOT).is_dir() {
            roots.push(REMOTE_ACCESS_ROOT);
        }
        for root in &roots {
            fs::create_dir_all(staging.0.join("files").join(root))?;
        }
        write_durably(
            &staging.0.join(PLAN_FILE),
            &serde_json::to_vec_pretty(&RestorePlan {
                backup_file_name: backup.file_name.clone(),
                backup_created_at_ms: manifest.created_at_ms,
                roots: roots.into_iter().map(str::to_string).collect(),
            })?,
        )?;
        remove_dir_if_present(&home.join(PREVIOUS_DIR))?;
        fs::rename(&staging.0, &pending)?;
        Ok(())
    }

    /// Forgets a prepared restore. The live data has not been touched yet.
    pub fn cancel_restore(&self) -> Result<()> {
        discard_pending(&data_dir(self.database()?))
    }

    pub fn restore_pending(&self) -> bool {
        self.database()
            .is_ok_and(|database| data_dir(database).join(PENDING_DIR).exists())
    }

    pub fn last_restore(&self) -> Option<RestoreResult> {
        let home = data_dir(self.database().ok()?);
        serde_json::from_slice(&fs::read(home.join(RESULT_FILE)).ok()?).ok()
    }
}

/// Upgrades the unpacked database and makes it fit this server.
fn prepare_database(
    staged: &Path,
    manifest: &BackupManifest,
    live: &Path,
    keep_client: Option<Uuid>,
) -> Result<()> {
    let old_home = manifest.data_dir.clone();
    let new_home = std::path::absolute(data_dir(live))?
        .to_string_lossy()
        .into_owned();
    run_database_work(|| async move {
        let mut check = connect(staged).await?;
        let health: String = sqlx::query_scalar("PRAGMA integrity_check(1)")
            .fetch_one(&mut check)
            .await
            .context("The database in this backup is damaged.")?;
        ensure!(health == "ok", "The database in this backup is damaged.");
        sqlx::Connection::close(check).await?;

        let services = SqliteServices::new_with_mode(
            format!("sqlite://{}", staged.display()),
            MigrationMode::Apply,
        )
        .await
        .context("This backup could not be upgraded for this version of VOLT.")?;
        let pool = services.pool();

        move_branding_path(pool, &old_home, &new_home).await?;
        forget_missing_artifacts(pool).await?;
        // The search index is not in the backup. Queue every title to be indexed again.
        let mut tx = pool.begin().await?;
        sqlx::query("DELETE FROM search_changes")
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO search_changes (document_id, change_kind, occurred_at_ms)
             SELECT document_id, 'upsert', ? FROM search_documents",
        )
        .bind(TimestampMs::now().0 as i64)
        .execute(&mut *tx)
        .await?;
        sqlx::query("UPDATE search_sync_state SET last_applied_change_id = 0")
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        if let Some(client) = keep_client {
            keep_approved_client(pool, live, client).await?;
        }

        sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
            .execute(pool)
            .await?;
        pool.close().await;
        Ok(())
    })?;
    for suffix in ["-wal", "-shm"] {
        let leftover = with_suffix(staged, suffix);
        ensure!(
            fs::metadata(&leftover).map_or(true, |file| suffix == "-shm" || file.len() == 0),
            "The restored database could not be finished."
        );
        remove_file_if_present(&leftover)?;
    }
    Ok(())
}

/// The custom sign-in picture is stored with its full path, which differs when the
/// backup comes from another machine.
async fn move_branding_path(pool: &sqlx::SqlitePool, old_home: &str, new_home: &str) -> Result<()> {
    let Some(value) = sqlx::query_scalar::<_, String>(
        "SELECT value_json FROM configuration_overrides WHERE section_key = 'branding'",
    )
    .fetch_optional(pool)
    .await?
    else {
        return Ok(());
    };
    let mut value: serde_json::Value = serde_json::from_str(&value)?;
    let Some(location) = value
        .get("SplashscreenLocation")
        .and_then(serde_json::Value::as_str)
    else {
        return Ok(());
    };
    // The backup may come from Windows, so compare text rather than native paths.
    let name = location.rsplit(['/', '\\']).next().unwrap_or_default();
    if old_home == new_home || name.is_empty() {
        return Ok(());
    }
    let moved = Path::new(new_home).join("branding").join(name);
    value["SplashscreenLocation"] = moved.to_string_lossy().into_owned().into();
    sqlx::query("UPDATE configuration_overrides SET value_json = ? WHERE section_key = 'branding'")
        .bind(serde_json::to_string(&value)?)
        .execute(pool)
        .await?;
    Ok(())
}

/// Extracted subtitles and seek previews are not in the backup. Forget the ones this
/// machine does not have, so that VOLT makes them again instead of failing to open them.
async fn forget_missing_artifacts(pool: &sqlx::SqlitePool) -> Result<()> {
    let subtitles = sqlx::query(
        "SELECT rowid AS id, artifact_path AS path FROM subtitle_artifacts
          WHERE artifact_path IS NOT NULL",
    )
    .fetch_all(pool)
    .await?;
    let previews = sqlx::query("SELECT rowid AS id, output_dir AS path FROM trickplay_artifacts")
        .fetch_all(pool)
        .await?;
    let mut tx = pool.begin().await?;
    for (rows, delete) in [
        (subtitles, "DELETE FROM subtitle_artifacts WHERE rowid = ?"),
        (previews, "DELETE FROM trickplay_artifacts WHERE rowid = ?"),
    ] {
        for row in rows {
            if !Path::new(&row.try_get::<String, _>("path")?).exists() {
                sqlx::query(delete)
                    .bind(row.try_get::<i64, _>("id")?)
                    .execute(&mut *tx)
                    .await?;
            }
        }
    }
    tx.commit().await?;
    Ok(())
}

async fn keep_approved_client(pool: &sqlx::SqlitePool, live: &Path, client: Uuid) -> Result<()> {
    let mut source = connect(live).await?;
    let row = sqlx::query(
        "SELECT client_id, client_device_id, name, platform, token_hash, requested_at_ms,
                decided_at_ms, last_seen_at_ms, remote_address
           FROM authorized_clients WHERE client_id = ? AND state = 'approved'",
    )
    .bind(client.to_string())
    .fetch_optional(&mut source)
    .await?;
    let Some(row) = row else {
        return Ok(());
    };
    let mut tx = pool.begin().await?;
    sqlx::query(
        "DELETE FROM authorized_clients
          WHERE client_id = ?1 OR client_device_id = ?2 OR token_hash = ?3",
    )
    .bind(row.try_get::<String, _>("client_id")?)
    .bind(row.try_get::<String, _>("client_device_id")?)
    .bind(row.try_get::<Option<String>, _>("token_hash")?)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO authorized_clients (client_id, client_device_id, name, platform, state,
                token_hash, token_issued, requested_at_ms, decided_at_ms, last_seen_at_ms,
                remote_address)
         VALUES (?, ?, ?, ?, 'approved', ?, 1, ?, ?, ?, ?)",
    )
    .bind(row.try_get::<String, _>("client_id")?)
    .bind(row.try_get::<String, _>("client_device_id")?)
    .bind(row.try_get::<String, _>("name")?)
    .bind(row.try_get::<String, _>("platform")?)
    .bind(row.try_get::<Option<String>, _>("token_hash")?)
    .bind(row.try_get::<i64, _>("requested_at_ms")?)
    .bind(row.try_get::<Option<i64>, _>("decided_at_ms")?)
    .bind(row.try_get::<Option<i64>, _>("last_seen_at_ms")?)
    .bind(row.try_get::<Option<String>, _>("remote_address")?)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// One file or folder to swap. `staged` is `None` for database side files, which only
/// have to get out of the way.
struct Swap {
    live: PathBuf,
    staged: Option<PathBuf>,
    previous: PathBuf,
}

const ROLLING_BACK_FILE: &str = "rolling-back";

/// Restored data that is in place but not yet proven to open.
#[must_use = "commit or roll back the restore"]
pub struct AppliedRestore {
    home: PathBuf,
    plan: RestorePlan,
    swaps: Vec<Swap>,
    search_index: PathBuf,
}

/// Puts a staged restore in place. Call this only before the database is opened.
///
/// When the files cannot be swapped, the old data is put back, the failure is saved
/// for the admin to see, and the server starts as before.
pub fn apply_pending(config: &AppConfig) -> Result<Option<AppliedRestore>> {
    let Some(database) = sqlite_database_path(config)? else {
        return Ok(None);
    };
    let home = data_dir(&database);
    let pending = home.join(PENDING_DIR);
    if !pending.exists() {
        remove_leftovers(&home)?;
        return Ok(None);
    }
    let plan: RestorePlan = serde_json::from_slice(
        &fs::read(pending.join(PLAN_FILE)).context("read the waiting restore")?,
    )
    .context("read the waiting restore")?;
    let restore = AppliedRestore {
        swaps: swaps(&database, &home, &plan),
        search_index: config.search_data_dir.clone(),
        home,
        plan,
    };
    let previous = restore.home.join(PREVIOUS_DIR);
    if let Ok(reason) = fs::read_to_string(previous.join(ROLLING_BACK_FILE)) {
        restore.roll_back(&reason)?;
        return Ok(None);
    }
    archive::create_private_dir(&previous.join("files"))?;
    let sides_moved = restore.database_installed();
    for swap in &restore.swaps {
        // Once the restored database is in place, side files belong to it.
        if sides_moved && swap.staged.is_none() {
            continue;
        }
        if let Err(error) = swap.apply() {
            tracing::error!(%error, "the restore could not be put in place");
            restore.roll_back(&format!(
                "VOLT could not replace {}: {error}",
                swap.live.display()
            ))?;
            return Ok(None);
        }
    }
    Ok(Some(restore))
}

/// What a power cut right after a restore, or during its preparation, leaves behind.
fn remove_leftovers(home: &Path) -> Result<()> {
    remove_dir_if_present(&home.join(PREVIOUS_DIR))?;
    let Ok(entries) = fs::read_dir(home) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with(STAGING_PREFIX)
        {
            remove_dir_if_present(&entry.path())?;
        }
    }
    Ok(())
}

fn swaps(database: &Path, home: &Path, plan: &RestorePlan) -> Vec<Swap> {
    let pending = home.join(PENDING_DIR);
    let previous = home.join(PREVIOUS_DIR);
    let mut swaps = ["-wal", "-shm"]
        .into_iter()
        .map(|suffix| Swap {
            live: with_suffix(database, suffix),
            staged: None,
            previous: previous.join(format!("{DATABASE_ENTRY}{suffix}")),
        })
        .collect::<Vec<_>>();
    swaps.push(Swap {
        live: database.to_path_buf(),
        staged: Some(pending.join(DATABASE_ENTRY)),
        previous: previous.join(DATABASE_ENTRY),
    });
    swaps.extend(plan.roots.iter().map(|root| Swap {
        live: live_root(database, root),
        staged: Some(pending.join("files").join(root)),
        previous: previous.join("files").join(root),
    }));
    swaps
}

impl Swap {
    fn apply(&self) -> io::Result<()> {
        if self.staged.as_ref().is_some_and(|staged| !staged.exists()) {
            return Ok(());
        }
        if self.live.exists() {
            rename_patiently(&self.live, &self.previous)?;
        }
        match &self.staged {
            Some(staged) => rename_patiently(staged, &self.live),
            None => Ok(()),
        }
    }

    /// Moves the restored copy back out before the old one returns, so that repeating
    /// this after a power cut never touches the old copy.
    fn undo(&self) -> io::Result<()> {
        if let Some(staged) = &self.staged
            && !staged.exists()
            && self.live.exists()
        {
            rename_patiently(&self.live, staged)?;
        }
        if self.previous.exists() {
            rename_patiently(&self.previous, &self.live)?;
        }
        Ok(())
    }
}

impl AppliedRestore {
    /// Keeps the restored data and deletes what it replaced.
    pub fn commit(self) -> Result<RestoreResult> {
        remove_dir_if_present(&self.search_index).context("clear the old search index")?;
        let result = self.result(None);
        self.save(&result)?;
        // The waiting folder goes first: while it exists, a start would restore again.
        discard_pending(&self.home)?;
        if let Err(error) = remove_dir_if_present(&self.home.join(PREVIOUS_DIR)) {
            tracing::warn!(%error, "the data from before the restore could not be deleted yet");
        }
        Ok(result)
    }

    /// Puts the old data back and saves why.
    pub fn roll_back(&self, reason: &str) -> Result<()> {
        write_durably(
            &self.home.join(PREVIOUS_DIR).join(ROLLING_BACK_FILE),
            reason.as_bytes(),
        )?;
        if self.database_installed() {
            // These belong to the restored database, not to the one coming back.
            for swap in self.swaps.iter().filter(|swap| swap.staged.is_none()) {
                remove_file_if_present(&swap.live)?;
            }
        }
        // Side files are first in the list, and must return after their database.
        for swap in self.swaps.iter().rev() {
            swap.undo().with_context(|| {
                format!(
                    "put back {} (the original is in {})",
                    swap.live.display(),
                    swap.previous.display()
                )
            })?;
        }
        self.save(&self.result(Some(reason.to_string())))?;
        discard_pending(&self.home)?;
        remove_dir_if_present(&self.home.join(PREVIOUS_DIR))?;
        Ok(())
    }

    fn database_installed(&self) -> bool {
        !self.home.join(PENDING_DIR).join(DATABASE_ENTRY).exists()
    }

    fn result(&self, failure: Option<String>) -> RestoreResult {
        RestoreResult {
            succeeded: failure.is_none(),
            backup_file_name: self.plan.backup_file_name.clone(),
            backup_created_at_ms: self.plan.backup_created_at_ms,
            finished_at_ms: TimestampMs::now().0,
            message: failure,
        }
    }

    fn save(&self, result: &RestoreResult) -> Result<()> {
        write_durably(
            &self.home.join(RESULT_FILE),
            &serde_json::to_vec_pretty(result)?,
        )
    }
}

/// Renames before deleting, so that a half-deleted folder never looks like a restore.
fn discard_pending(home: &Path) -> Result<()> {
    let trash = home.join(format!("{STAGING_PREFIX}{}", Uuid::now_v7()));
    fs::rename(home.join(PENDING_DIR), &trash)?;
    if let Err(error) = remove_dir_if_present(&trash) {
        tracing::warn!(%error, "a used restore folder could not be deleted yet");
    }
    Ok(())
}

/// On Windows a virus scanner or a stopping helper process can hold a file briefly.
fn rename_patiently(from: &Path, to: &Path) -> io::Result<()> {
    let mut attempt = 0;
    loop {
        match fs::rename(from, to) {
            Err(error) if cfg!(windows) && attempt < 20 => {
                tracing::debug!(%error, path = %from.display(), "waiting to move a file");
                attempt += 1;
                std::thread::sleep(Duration::from_millis(250));
            }
            result => return result,
        }
    }
}

fn remove_file_if_present(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

fn remove_dir_if_present(path: &Path) -> Result<()> {
    match fs::remove_dir_all(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            Err(error).with_context(|| format!("remove {}", path.display()))
        }
        _ => Ok(()),
    }
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

fn write_durably(path: &Path, contents: &[u8]) -> Result<()> {
    let draft = path.with_extension("tmp");
    remove_file_if_present(&draft)?;
    let mut file = archive::create_private_file(&draft)?;
    io::Write::write_all(&mut file, contents)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&draft, path)?;
    Ok(())
}
