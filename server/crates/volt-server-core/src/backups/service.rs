use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail, ensure};
use chrono::{TimeZone, Utc};
use parking_lot::Mutex;
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection};
use sqlx::{Connection, Row};
use uuid::Uuid;
use volt_model::common::time::TimestampMs;
use volt_model::identity::ids::SessionId;

use super::archive::{self, ArchiveRoot};
use super::model::{
    BACKUP_FORMAT, BACKUP_FORMAT_VERSION, BackupEntry, BackupManifest, BackupSettings,
    BackupTrigger,
};
use super::{
    ARTWORK_ROOTS, BACKUP_EXTENSION, CORE_ROOTS, DATABASE_ENTRY, KODI_ROOT, REMOTE_ACCESS_ROOT,
    REMOTE_ACCESS_SETTINGS, data_dir, live_root, run_database_work,
};
use crate::clients::model::{DEFAULT_SERVER_NAME, SERVER_VERSION};
use crate::configuration::service::ConfigurationService;

pub(crate) const SETTINGS_SECTION: &str = "volt-backups";
const UPLOAD_PREFIX: &str = "uploaded-";
const WORK_PREFIX: &str = ".volt-backup-";
const KODI_STATE: &str = "properties.sqlite";
const KEPT_SAFETY_BACKUPS: usize = 3;
const DOWNLOAD_LIFETIME: Duration = Duration::from_secs(10 * 60);
const STALE_WORK_AGE: Duration = Duration::from_secs(24 * 3600);

/// Makes, lists and removes backup files. Cheap to clone; clones share one lock,
/// so two backups never run at once.
#[derive(Debug, Clone)]
pub struct BackupService {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    database: Option<PathBuf>,
    configuration: ConfigurationService,
    work: Mutex<()>,
    downloads: Mutex<HashMap<String, Download>>,
}

#[derive(Debug, Clone)]
struct Download {
    path: PathBuf,
    session: Option<SessionId>,
    expires: Instant,
}

/// Deletes a half-finished file or folder when the work that made it fails.
pub(super) struct WorkDir(pub PathBuf);

impl Drop for WorkDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl BackupService {
    pub fn new(database: Option<PathBuf>, configuration: ConfigurationService) -> Self {
        Self {
            inner: Arc::new(Inner {
                database,
                configuration,
                work: Mutex::new(()),
                downloads: Mutex::default(),
            }),
        }
    }

    pub fn unsupported_reason(&self) -> Option<String> {
        self.inner.database.is_none().then(|| {
            "This server keeps its data in PostgreSQL. Back it up with your PostgreSQL tools, \
             such as pg_dump, and copy the server's data folder."
                .to_string()
        })
    }

    pub(super) fn database(&self) -> Result<&Path> {
        self.inner
            .database
            .as_deref()
            .ok_or_else(|| anyhow!(self.unsupported_reason().unwrap_or_default()))
    }

    pub fn settings(&self) -> Result<BackupSettings> {
        Ok(self
            .inner
            .configuration
            .override_value(SETTINGS_SECTION)?
            .map(serde_json::from_value)
            .transpose()
            .context("read the backup settings")?
            .unwrap_or_default())
    }

    pub fn save_settings(&self, mut settings: BackupSettings) -> Result<BackupSettings> {
        settings.directory = settings
            .directory
            .map(|directory| directory.trim().to_string())
            .filter(|directory| !directory.is_empty());
        settings.validate()?;
        if let Some(directory) = &settings.directory {
            check_directory(Path::new(directory))?;
        }
        self.inner
            .configuration
            .save_override(SETTINGS_SECTION, serde_json::to_value(&settings)?)?;
        Ok(settings)
    }

    pub fn directory(&self) -> Result<PathBuf> {
        if let Some(directory) = self.settings()?.directory {
            return Ok(PathBuf::from(directory));
        }
        let directory = data_dir(self.database()?).join("backups");
        // A relative path means something else to a person reading it in a browser.
        Ok(std::path::absolute(&directory).unwrap_or(directory))
    }

    pub fn is_running(&self) -> bool {
        self.inner.work.is_locked()
    }

    /// Newest first. Files that cannot be read are listed without a description,
    /// so that nobody counts on a backup that is damaged.
    pub fn list(&self) -> Result<Vec<BackupEntry>> {
        let directory = self.directory()?;
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("open the backup folder {}", directory.display()));
            }
        };
        let mut backups = entries
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let name = entry.file_name().to_str()?.to_string();
                if !entry.file_type().ok()?.is_file() || !is_backup_name(&name) {
                    return None;
                }
                read_entry(&entry.path(), name).ok()
            })
            .collect::<Vec<_>>();
        backups.sort_by(|left, right| {
            right
                .created_at_ms()
                .cmp(&left.created_at_ms())
                .then_with(|| right.file_name.cmp(&left.file_name))
        });
        Ok(backups)
    }

    /// Finds one backup by its file name. Names with folders in them are refused.
    pub fn find(&self, file_name: &str) -> Result<Option<BackupEntry>> {
        let mut parts = Path::new(file_name).components();
        let plain = matches!(
            (parts.next(), parts.next()),
            (Some(Component::Normal(_)), None)
        );
        if !plain || !is_backup_name(file_name) {
            return Ok(None);
        }
        let path = self.directory()?.join(file_name);
        if !fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_file()) {
            return Ok(None);
        }
        read_entry(&path, file_name.to_string()).map(Some)
    }

    pub fn create(
        &self,
        trigger: BackupTrigger,
        include_artwork: Option<bool>,
    ) -> Result<BackupEntry> {
        let database = self.database()?;
        let _guard = self
            .inner
            .work
            .try_lock()
            .ok_or_else(|| anyhow!("A backup is already running."))?;
        let settings = self.settings()?;
        let include_artwork = include_artwork.unwrap_or(settings.include_artwork);
        let directory = self.directory()?;
        archive::create_private_dir(&directory)?;
        remove_stale_work(&directory);
        let work = WorkDir(directory.join(format!("{WORK_PREFIX}{}", Uuid::now_v7())));
        archive::create_private_dir(&work.0)?;

        let snapshot = work.0.join(DATABASE_ENTRY);
        let facts = snapshot_server(database, &snapshot)?;
        let now_ms = TimestampMs::now().0;
        let manifest = BackupManifest {
            format: BACKUP_FORMAT.to_string(),
            format_version: BACKUP_FORMAT_VERSION,
            server_id: facts.server_id,
            server_name: self.server_name()?,
            server_version: SERVER_VERSION.to_string(),
            schema_version: facts.schema_version,
            created_at_ms: now_ms,
            trigger,
            data_dir: std::path::absolute(data_dir(database))?
                .to_string_lossy()
                .into_owned(),
            includes_artwork: include_artwork,
            database_bytes: fs::metadata(&snapshot)?.len(),
            database_sha256: archive::hash_file(&snapshot)?,
            users: facts.users,
            libraries: facts.libraries,
            titles: facts.titles,
        };

        let draft = work.0.join("archive");
        archive::write(
            &draft,
            &manifest,
            &snapshot,
            &archive_roots(database, include_artwork, &work.0)?,
        )?;
        // Read it back before calling it a backup.
        let written = archive::verify(&draft).context("check the finished backup")?;
        ensure!(
            written == manifest,
            "The finished backup could not be read back."
        );

        let stamp = Utc
            .timestamp_millis_opt(now_ms as i64)
            .single()
            .context("read the clock")?
            .format("%Y-%m-%d-%H%M%S");
        let path = unused_path(
            &directory,
            &format!("volt-backup-{stamp}-{}", trigger.as_str()),
        );
        fs::rename(&draft, &path)?;
        if trigger == BackupTrigger::BeforeRestore {
            self.prune_trigger(trigger, KEPT_SAFETY_BACKUPS, &manifest.server_id)?;
        }
        read_entry(&path, file_name(&path))
    }

    /// Removes this server's oldest scheduled backups beyond the number to keep.
    pub fn prune(&self) -> Result<usize> {
        let keep = self.settings()?.keep as usize;
        let database = self.database()?.to_path_buf();
        let server_id = run_database_work(|| async move {
            let mut connection = connect(&database).await?;
            server_id(&mut connection).await
        })?;
        self.prune_trigger(BackupTrigger::Scheduled, keep, &server_id)
    }

    fn prune_trigger(&self, trigger: BackupTrigger, keep: usize, server_id: &str) -> Result<usize> {
        let expired = self
            .list()?
            .into_iter()
            .filter(|backup| {
                // Several servers may share a folder, and an uploaded file was put there on purpose.
                !backup.uploaded
                    && backup.manifest.as_ref().is_some_and(|manifest| {
                        manifest.trigger == trigger && manifest.server_id == server_id
                    })
            })
            .skip(keep)
            .collect::<Vec<_>>();
        for backup in &expired {
            fs::remove_file(&backup.path)
                .with_context(|| format!("remove the old backup {}", backup.path.display()))?;
        }
        Ok(expired.len())
    }

    pub fn delete(&self, file_name: &str) -> Result<BackupEntry> {
        let backup = self
            .find(file_name)?
            .ok_or_else(|| anyhow!("That backup no longer exists."))?;
        fs::remove_file(&backup.path)?;
        Ok(backup)
    }

    /// A fresh private file that an upload can be written to.
    pub fn begin_upload(&self) -> Result<BackupUpload> {
        self.database()?;
        let directory = self.directory()?;
        archive::create_private_dir(&directory)?;
        let work = WorkDir(directory.join(format!("{WORK_PREFIX}{}", Uuid::now_v7())));
        archive::create_private_dir(&work.0)?;
        let path = work.0.join("upload");
        drop(archive::create_private_file(&path)?);
        Ok(BackupUpload {
            directory,
            path,
            _work: work,
        })
    }

    /// Hands out an unguessable, short-lived link for one backup, so that no sign-in
    /// token has to be put in a web address.
    pub fn begin_download(&self, file_name: &str, session: Option<SessionId>) -> Result<String> {
        let backup = self
            .find(file_name)?
            .ok_or_else(|| anyhow!("That backup no longer exists."))?;
        let mut random = [0_u8; 32];
        aws_lc_rs::rand::fill(&mut random)
            .map_err(|_| anyhow!("The server could not create a download link."))?;
        let ticket = random
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let mut downloads = self.inner.downloads.lock();
        downloads.retain(|_, download| download.expires > Instant::now());
        downloads.insert(
            ticket.clone(),
            Download {
                path: backup.path,
                session,
                expires: Instant::now() + DOWNLOAD_LIFETIME,
            },
        );
        Ok(ticket)
    }

    pub fn download(&self, ticket: &str) -> Option<(PathBuf, Option<SessionId>)> {
        self.inner
            .downloads
            .lock()
            .get(ticket)
            .filter(|download| download.expires > Instant::now())
            .map(|download| (download.path.clone(), download.session))
    }

    fn server_name(&self) -> Result<String> {
        Ok(self
            .inner
            .configuration
            .override_value("system")?
            .as_ref()
            .and_then(|value| value.get("ServerName"))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(DEFAULT_SERVER_NAME)
            .to_string())
    }
}

/// An upload in progress. Dropping it removes what arrived so far.
pub struct BackupUpload {
    directory: PathBuf,
    path: PathBuf,
    _work: WorkDir,
}

impl BackupUpload {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Checks the complete file, then adds it to the list of backups.
    pub fn finish(self) -> Result<BackupEntry> {
        let manifest = archive::verify(&self.path)?;
        let created = Utc
            .timestamp_millis_opt(manifest.created_at_ms as i64)
            .single()
            .context("The backup has no valid date.")?
            .format("%Y-%m-%d-%H%M%S");
        let path = unused_path(
            &self.directory,
            &format!("{UPLOAD_PREFIX}volt-backup-{created}"),
        );
        fs::rename(&self.path, &path)?;
        read_entry(&path, file_name(&path))
    }
}

struct ServerFacts {
    server_id: String,
    schema_version: i64,
    users: u64,
    libraries: u64,
    titles: u64,
}

pub(super) async fn connect(path: &Path) -> Result<SqliteConnection> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .busy_timeout(Duration::from_secs(30));
    SqliteConnection::connect_with(&options)
        .await
        .with_context(|| format!("open {}", path.display()))
}

async fn server_id(connection: &mut SqliteConnection) -> Result<String> {
    Ok(sqlx::query_scalar(
        "SELECT secret_value FROM server_secrets WHERE secret_name = 'installation_id'",
    )
    .fetch_one(connection)
    .await?)
}

/// `VACUUM INTO` copies one consistent moment while the server keeps working,
/// including changes that are still only in the write-ahead log.
async fn copy_database(source: &Path, target: &Path) -> Result<()> {
    let mut connection = connect(source).await?;
    let target = target
        .to_str()
        .context("the backup path is not valid text")?;
    sqlx::query("VACUUM INTO ?")
        .bind(target)
        .execute(&mut connection)
        .await
        .with_context(|| format!("copy the database {}", source.display()))?;
    connection.close().await?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(target, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

fn snapshot_server(database: &Path, snapshot: &Path) -> Result<ServerFacts> {
    run_database_work(|| async move {
        copy_database(database, snapshot).await?;
        let mut copy = connect(snapshot).await?;
        let row = sqlx::query(
            "SELECT (SELECT COALESCE(MAX(version), 0) FROM _sqlx_migrations) AS schema_version,
                    (SELECT COUNT(*) FROM users) AS users,
                    (SELECT COUNT(*) FROM library_roots) AS libraries,
                    (SELECT COUNT(*) FROM movies) + (SELECT COUNT(*) FROM series) AS titles",
        )
        .fetch_one(&mut copy)
        .await?;
        let facts = ServerFacts {
            server_id: server_id(&mut copy).await?,
            schema_version: row.try_get("schema_version")?,
            users: row.try_get::<i64, _>("users")? as u64,
            libraries: row.try_get::<i64, _>("libraries")? as u64,
            titles: row.try_get::<i64, _>("titles")? as u64,
        };
        copy.close().await?;
        Ok(facts)
    })
}

fn archive_roots(database: &Path, include_artwork: bool, work: &Path) -> Result<Vec<ArchiveRoot>> {
    let mut roots = CORE_ROOTS
        .iter()
        .chain(
            include_artwork
                .then_some(&ARTWORK_ROOTS)
                .into_iter()
                .flatten(),
        )
        .map(|name| ArchiveRoot {
            name,
            path: live_root(database, name),
            // Dot-names are downloads that are not finished yet.
            skip: |name| name.starts_with('.') || name.ends_with(".tmp"),
            extra: Vec::new(),
        })
        .collect::<Vec<_>>();
    let kodi = live_root(database, KODI_ROOT);
    let mut extra = Vec::new();
    let state = kodi.join(KODI_STATE);
    if state.is_file() {
        // The add-on host may be writing to it, so it needs a consistent copy too.
        let copy = work.join("kodi-state");
        let target = copy.clone();
        run_database_work(|| async move { copy_database(&state, &target).await })?;
        extra.push((KODI_STATE.to_string(), copy));
    }
    roots.push(ArchiveRoot {
        name: KODI_ROOT,
        path: kodi,
        // Leaves out scratch files and VOLT's own host code, which it unpacks again.
        skip: |name| {
            matches!(name, "temp" | "logs")
                || name.starts_with(KODI_STATE)
                || (name.len() == 64 && name.bytes().all(|byte| byte.is_ascii_hexdigit()))
        },
        extra,
    });
    roots.push(ArchiveRoot {
        name: REMOTE_ACCESS_ROOT,
        path: live_root(database, REMOTE_ACCESS_ROOT),
        skip: |name| name != REMOTE_ACCESS_SETTINGS,
        extra: Vec::new(),
    });
    Ok(roots)
}

fn is_backup_name(name: &str) -> bool {
    !name.starts_with('.')
        && Path::new(name)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case(BACKUP_EXTENSION))
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn read_entry(path: &Path, file_name: String) -> Result<BackupEntry> {
    let metadata = fs::metadata(path)?;
    Ok(BackupEntry {
        uploaded: file_name.starts_with(UPLOAD_PREFIX),
        file_name,
        path: path.to_path_buf(),
        size_bytes: metadata.len(),
        modified_at_ms: metadata
            .modified()
            .ok()
            .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |age| age.as_millis() as u64),
        manifest: archive::read_manifest(path).ok(),
    })
}

fn unused_path(directory: &Path, stem: &str) -> PathBuf {
    let mut path = directory.join(format!("{stem}.{BACKUP_EXTENSION}"));
    let mut copy = 2;
    while path.exists() {
        path = directory.join(format!("{stem}-{copy}.{BACKUP_EXTENSION}"));
        copy += 1;
    }
    path
}

fn check_directory(directory: &Path) -> Result<()> {
    if !directory.is_absolute() {
        bail!("Enter the full path of the backup folder.");
    }
    archive::create_private_dir(directory)?;
    let probe = directory.join(format!("{WORK_PREFIX}{}", Uuid::now_v7()));
    drop(
        archive::create_private_file(&probe)
            .with_context(|| format!("VOLT cannot write to {}", directory.display()))?,
    );
    fs::remove_file(probe)?;
    Ok(())
}

/// Clears what an interrupted backup left behind.
fn remove_stale_work(directory: &Path) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let stale = entry.file_name().to_string_lossy().starts_with(WORK_PREFIX)
            && entry.file_type().is_ok_and(|kind| kind.is_dir())
            && entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .ok()
                .and_then(|modified| SystemTime::now().duration_since(modified).ok())
                .is_some_and(|age| age > STALE_WORK_AGE);
        if stale {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}
