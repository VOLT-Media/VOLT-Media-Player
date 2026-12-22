//! Real server backups: a consistent copy of the database plus the files VOLT
//! cannot fetch again, in one archive that can be moved to another machine.
//!
//! Media files, DVR recordings, the search index and derived subtitle and seek
//! preview files are left out. The last three are rebuilt after a restore.

mod archive;
pub mod jobs;
pub mod model;
pub mod restore;
mod service;

pub(crate) use service::SETTINGS_SECTION;
pub use service::{BackupService, BackupUpload};

use std::path::{Path, PathBuf};

use crate::config::AppConfig;

pub const BACKUP_EXTENSION: &str = "voltbackup";

/// Folders next to the database that hold uploads and settings. They exist
/// nowhere else, so every backup has them.
const CORE_ROOTS: [&str; 3] = ["user-images", "branding", "item-images"];
/// Downloaded posters and thumbnails. The database points at them by name.
const ARTWORK_ROOTS: [&str; 3] = ["artwork", "local-thumbnails", "channel-avatars"];
/// Installed Kodi add-ons and their settings.
const KODI_ROOT: &str = "kodi";
/// Remote access settings. Its certificates and account keys are left out,
/// because VOLT gets new ones by itself.
const REMOTE_ACCESS_ROOT: &str = "remote-access";
const REMOTE_ACCESS_SETTINGS: &str = "settings.json";

const DATABASE_ENTRY: &str = "database.sqlite3";
const MANIFEST_ENTRY: &str = "manifest.json";

fn data_dir(database: &Path) -> PathBuf {
    database
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf()
}

/// Where a named archive folder lives on this server.
fn live_root(database: &Path, root: &str) -> PathBuf {
    if root == KODI_ROOT {
        return database.with_extension("volt-plugins");
    }
    data_dir(database).join(root)
}

fn is_known_root(root: &str) -> bool {
    root == KODI_ROOT
        || root == REMOTE_ACCESS_ROOT
        || CORE_ROOTS.contains(&root)
        || ARTWORK_ROOTS.contains(&root)
}

/// The SQLite file this server uses, or `None` for PostgreSQL and in-memory servers.
pub fn sqlite_database_path(config: &AppConfig) -> anyhow::Result<Option<PathBuf>> {
    use crate::persistence::datastore::DatastoreEngine;
    use crate::persistence::migrations::MigrationMode;

    let datastore = config.datastore_config(MigrationMode::ValidateOnly)?;
    if datastore.engine != DatastoreEngine::Sqlite {
        return Ok(None);
    }
    let path = datastore
        .database_url
        .strip_prefix("sqlite://")
        .or_else(|| datastore.database_url.strip_prefix("sqlite:"))
        .unwrap_or(&datastore.database_url)
        .split('?')
        .next()
        .unwrap_or_default();
    if path.is_empty() || path.contains(":memory:") {
        return Ok(None);
    }
    Ok(Some(PathBuf::from(path)))
}

/// Runs database work on a thread of its own, so that a long copy never holds up
/// the shared SQL thread that serves requests.
fn run_database_work<T, F>(work: impl FnOnce() -> F + Send) -> anyhow::Result<T>
where
    T: Send,
    F: Future<Output = anyhow::Result<T>>,
{
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?
                    .block_on(work())
            })
            .join()
            .map_err(|_| anyhow::anyhow!("the backup database worker stopped unexpectedly"))?
    })
}
