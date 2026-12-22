//! Watches for the few things an owner has to fix, and says so once each.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use volt_model::common::time::TimestampMs;
use volt_model::server_events::{
    SERVER_PROBLEM_CLEARED_TOPIC, SERVER_PROBLEM_RAISED_TOPIC, ServerProblem, ServerProblemCode,
};

use super::ServerEventsService;
use crate::backups::jobs::SERVER_BACKUP_JOB_ID;
use crate::persistence::event_store::insert_event_log_row_tx;
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{SqlArg, SqlRow, SqlRuntime, StoreDatastore};

const GIB: u64 = 1024 * 1024 * 1024;
/// Below this VOLT soon can't save anything. Small drives use a tenth of their size.
const LOW_DISK_BYTES: u64 = 5 * GIB;
/// A folder on another computer can drop out for a moment without anything being wrong.
const LIBRARY_GRACE: Duration = Duration::from_secs(5 * 60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenProblem {
    pub problem: ServerProblem,
    pub raised_at_ms: u64,
}

#[derive(Debug, Default)]
pub(super) struct ProblemMonitor {
    missing_since: HashMap<String, Instant>,
}

pub(super) struct DriveSpace {
    pub mount: PathBuf,
    pub available: u64,
    pub total: u64,
}

struct LibraryFolder {
    library: String,
    name: String,
    path: String,
}

impl ServerEventsService {
    /// Newest first.
    pub fn open_problems(&self) -> Result<Vec<OpenProblem>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::fetch_all(
                datastore.read_exec(),
                "SELECT problem_key, code, title, message, raised_at_ms FROM server_problems
                  ORDER BY raised_at_ms DESC, problem_key",
                &[],
            )
            .await?
            .iter()
            .map(open_problem)
            .collect()
        })
    }

    pub(super) fn check_problems(
        &self,
        monitor: &mut ProblemMonitor,
        storage: &[PathBuf],
    ) -> Result<()> {
        let open = self.open_problems()?;
        let is_open = |key: &str| open.iter().any(|open| open.problem.key == key);
        let mut found = low_disk_problems(&drives(storage), is_open);
        let datastore = self.datastore.clone();
        let (folders, mut failed_jobs) = wait_for_sql(async move {
            Ok((
                library_folders(&datastore).await?,
                failed_jobs(&datastore).await?,
            ))
        })?;
        let missing = monitor.missing_libraries(folders, Instant::now(), is_open);
        // A scan can't succeed while its folder is away; one alert is enough.
        failed_jobs.retain(|job| {
            !missing.iter().any(|library| {
                job.key
                    .ends_with(library.key.trim_start_matches("library:"))
            })
        });
        found.extend(missing);
        found.extend(failed_jobs);
        self.save_problems(found)
    }

    /// Makes `found` the open problems, and records an event for each change.
    pub(super) fn save_problems(&self, found: Vec<ServerProblem>) -> Result<()> {
        let open = self.open_problems()?;
        let found_keys: HashSet<_> = found.iter().map(|problem| problem.key.clone()).collect();
        let open_keys: HashSet<_> = open.iter().map(|open| open.problem.key.clone()).collect();
        let cleared = open
            .into_iter()
            .map(|open| open.problem)
            .filter(|problem| !found_keys.contains(&problem.key))
            .map(|problem| (SERVER_PROBLEM_CLEARED_TOPIC, problem));
        let raised = found
            .into_iter()
            .filter(|problem| !open_keys.contains(&problem.key))
            .map(|problem| (SERVER_PROBLEM_RAISED_TOPIC, problem));
        for (topic, problem) in cleared.chain(raised).collect::<Vec<_>>() {
            let datastore = self.datastore.clone();
            let event = wait_for_sql(async move {
                SqlRuntime::run_in_transaction(&datastore, "save_server_problem", move |tx| {
                    let problem = problem.clone();
                    Box::pin(async move {
                        if topic == SERVER_PROBLEM_RAISED_TOPIC {
                            tx.execute(
                                "INSERT INTO server_problems
                                    (problem_key, code, title, message, raised_at_ms)
                                 VALUES ({}, {}, {}, {}, {})",
                                &[
                                    SqlArg::Text(problem.key.clone()),
                                    SqlArg::Text(problem.code.as_str().to_string()),
                                    SqlArg::Text(problem.title.clone()),
                                    SqlArg::Text(problem.message.clone()),
                                    SqlArg::I64(i64::try_from(TimestampMs::now().0)?),
                                ],
                            )
                            .await?;
                        } else {
                            tx.execute(
                                "DELETE FROM server_problems WHERE problem_key = {}",
                                &[SqlArg::Text(problem.key.clone())],
                            )
                            .await?;
                        }
                        insert_event_log_row_tx(
                            tx,
                            topic.to_string(),
                            None,
                            serde_json::to_value(problem)?,
                        )
                        .await
                    })
                })
                .await
            })?;
            self.event_bus.publish_committed(event)?;
        }
        Ok(())
    }
}

impl ProblemMonitor {
    fn missing_libraries(
        &mut self,
        folders: Vec<LibraryFolder>,
        now: Instant,
        is_open: impl Fn(&str) -> bool,
    ) -> Vec<ServerProblem> {
        let mut problems = Vec::<ServerProblem>::new();
        let mut missing = HashSet::new();
        for folder in folders {
            if std::fs::read_dir(&folder.path).is_ok() {
                continue;
            }
            let key = format!("library:{}", folder.library);
            missing.insert(key.clone());
            let since = *self.missing_since.entry(key.clone()).or_insert(now);
            // Already reported before a restart: nothing to wait for.
            if (now.duration_since(since) < LIBRARY_GRACE && !is_open(&key))
                || problems.iter().any(|problem| problem.key == key)
            {
                continue;
            }
            problems.push(ServerProblem {
                code: ServerProblemCode::LibraryUnavailable,
                key,
                title: format!("{} can't be reached", folder.name),
                message: format!(
                    "VOLT can't open {}. Check that the drive or network folder is connected.",
                    folder.path
                ),
            });
        }
        self.missing_since.retain(|key, _| missing.contains(key));
        problems
    }
}

#[cfg(test)]
impl ProblemMonitor {
    pub(super) fn backdate(&mut self, by: Duration) {
        for since in self.missing_since.values_mut() {
            *since = since
                .checked_sub(by)
                .expect("the clock goes back far enough");
        }
    }
}

fn drives(storage: &[PathBuf]) -> Vec<DriveSpace> {
    let disks = sysinfo::Disks::new_with_refreshed_list();
    let mut drives = Vec::<DriveSpace>::new();
    for folder in storage {
        // Folders are made when they are first needed, so ask about the nearest one there is.
        let Some(folder) = std::path::absolute(folder)
            .ok()
            .and_then(|path| path.ancestors().find_map(|path| path.canonicalize().ok()))
        else {
            continue;
        };
        let folder = comparable(&folder);
        let Some(disk) = disks
            .iter()
            .filter(|disk| folder.starts_with(comparable(disk.mount_point())))
            .max_by_key(|disk| disk.mount_point().as_os_str().len())
        else {
            continue;
        };
        if !drives.iter().any(|drive| drive.mount == disk.mount_point()) {
            drives.push(DriveSpace {
                mount: disk.mount_point().to_path_buf(),
                available: disk.available_space(),
                total: disk.total_space(),
            });
        }
    }
    drives
}

/// Windows adds `\\?\` to resolved paths and ignores case.
fn comparable(path: &Path) -> PathBuf {
    if cfg!(windows) {
        let text = path.to_string_lossy();
        PathBuf::from(text.trim_start_matches(r"\\?\").to_lowercase())
    } else {
        path.to_path_buf()
    }
}

pub(super) fn low_disk_problems(
    drives: &[DriveSpace],
    is_open: impl Fn(&str) -> bool,
) -> Vec<ServerProblem> {
    drives
        .iter()
        .filter(|drive| drive.total > 0)
        .filter_map(|drive| {
            let key = format!("disk:{}", drive.mount.display());
            let limit = LOW_DISK_BYTES.min(drive.total / 10);
            // Ask for more room than the limit before calling it fixed, so that a drive
            // hovering around the limit doesn't alert again and again.
            let limit = if is_open(&key) { limit + limit / 2 } else { limit };
            (drive.available < limit).then(|| ServerProblem {
                code: ServerProblemCode::LowDisk,
                key,
                title: "The server is running out of space".to_string(),
                message: format!(
                    "Only {:.1} GB is free on {}. Playback, recordings and backups can fail until you free some space.",
                    drive.available as f64 / 1e9,
                    drive.mount.display()
                ),
            })
        })
        .collect()
}

async fn library_folders(datastore: &StoreDatastore) -> Result<Vec<LibraryFolder>> {
    SqlRuntime::fetch_all(
        datastore.read_exec(),
        "SELECT r.library_root_id, r.name, p.path FROM library_roots r
           JOIN library_root_paths p ON p.library_root_id = r.library_root_id
          WHERE r.enabled = {} ORDER BY r.name, p.path",
        &[SqlArg::Bool(true)],
    )
    .await?
    .iter()
    .map(|row| {
        Ok(LibraryFolder {
            library: row.text("library_root_id")?,
            name: row.text("name")?,
            path: row.text("path")?,
        })
    })
    .collect()
}

/// Jobs whose latest finished runs failed. Most jobs try again soon and get a second
/// chance; a backup that didn't happen matters at once.
async fn failed_jobs(datastore: &StoreDatastore) -> Result<Vec<ServerProblem>> {
    // One index lookup per job: a busy server keeps millions of old runs.
    const FINISHED: &str = "FROM job_runs r
        WHERE r.job_id = d.job_id AND r.state IN ('succeeded', 'failed')
        ORDER BY r.queued_at_ms DESC, r.job_run_id DESC LIMIT 1";
    let sql = format!(
        "SELECT d.job_id, d.display_name,
                (SELECT r.state {FINISHED}) AS latest_state,
                (SELECT r.state {FINISHED} OFFSET 1) AS previous_state,
                (SELECT r.error_message {FINISHED}) AS error_message
           FROM job_definitions d
          WHERE d.enabled = {{}} AND d.registration_state = 'registered'
          ORDER BY d.job_id"
    );
    let rows = SqlRuntime::fetch_all(datastore.read_exec(), &sql, &[SqlArg::Bool(true)]).await?;
    let mut problems = Vec::new();
    for row in &rows {
        let failed = |column| anyhow::Ok(row.opt_text(column)?.as_deref() == Some("failed"));
        let job = row.text("job_id")?;
        let backup = job == SERVER_BACKUP_JOB_ID;
        if !failed("latest_state")? || !(backup || failed("previous_state")?) {
            continue;
        }
        let name = row.text("display_name")?;
        problems.push(ServerProblem {
            code: if backup {
                ServerProblemCode::BackupFailed
            } else {
                ServerProblemCode::JobFailed
            },
            key: format!("job:{job}"),
            title: if backup {
                "The server backup failed".to_string()
            } else {
                format!("A server task keeps failing: {name}")
            },
            message: row
                .opt_text("error_message")?
                .filter(|message| !message.trim().is_empty())
                .unwrap_or_else(|| "No reason was given.".to_string()),
        });
    }
    Ok(problems)
}

fn open_problem(row: &SqlRow) -> Result<OpenProblem> {
    let code = row.text("code")?;
    Ok(OpenProblem {
        problem: ServerProblem {
            code: ServerProblemCode::parse(&code)
                .with_context(|| format!("unknown server problem {code}"))?,
            key: row.text("problem_key")?,
            title: row.text("title")?,
            message: row.text("message")?,
        },
        raised_at_ms: u64::try_from(row.i64("raised_at_ms")?)?,
    })
}
