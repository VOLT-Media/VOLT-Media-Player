//! Recursive, portable change detection for local disks and network library paths.
//! Stable snapshots debounce copies; durable scan jobs own reconciliation and ingest.
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};

use anyhow::Result;
use tokio::sync::watch;

use crate::audit::model::ActionContext;
use crate::authz::model::ActorContext;
use crate::jobs::service::JobsService;
use crate::library::persistence::StoreLibraryRepository;
use crate::library::probe::port::MediaSourceProber;
use crate::library::scanner::filesystem::LocalFilesystemScanner;
use crate::library::scanner::walk::FilesystemWalker;
use crate::library::service::LibraryService;

struct Snapshot {
    observed: Option<u64>,
    queued: Option<u64>,
    reconciled: Instant,
    next_check: Instant,
}

const COPY_SETTLE_INTERVAL: Duration = Duration::from_secs(2);
const IDLE_POLL_INTERVAL: Duration = Duration::from_secs(30);

pub fn spawn<P>(
    library: LibraryService<StoreLibraryRepository, LocalFilesystemScanner, P>,
    jobs: JobsService,
    mut shutdown: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()>
where
    P: MediaSourceProber + Clone + std::fmt::Debug + 'static,
{
    tokio::spawn(async move {
        let mut snapshots = HashMap::<String, Snapshot>::new();
        let mut interval = tokio::time::interval(COPY_SETTLE_INTERVAL);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                changed = shutdown.changed() => { if changed.is_err() || *shutdown.borrow() { break; } }
                _ = interval.tick() => {
                    let library = library.clone(); let jobs = jobs.clone();
                    let work = tokio::task::spawn_blocking(move || {
                        if let Err(error) = scan_changes(&library, &jobs, &mut snapshots) {
                            tracing::warn!(%error, "library change monitor will retry");
                        }
                        snapshots
                    });
                    match work.await {
                        Ok(previous) => snapshots = previous,
                        Err(error) => { tracing::error!(%error, "library monitor worker failed"); snapshots = HashMap::new(); }
                    }
                }
            }
        }
    })
}

fn scan_changes<P>(
    library: &LibraryService<StoreLibraryRepository, LocalFilesystemScanner, P>,
    jobs: &JobsService,
    snapshots: &mut HashMap<String, Snapshot>,
) -> Result<()>
where
    P: MediaSourceProber + Clone + std::fmt::Debug + 'static,
{
    let roots = library.roots()?;
    snapshots.retain(|id, _| {
        roots
            .iter()
            .any(|root| root.enabled && root.id.to_string() == *id)
    });
    for root in roots.into_iter().filter(|root| root.enabled) {
        let key = root.id.to_string();
        let now = Instant::now();
        let previous = snapshots.entry(key).or_insert_with(|| Snapshot {
            observed: None,
            queued: None,
            reconciled: now,
            next_check: now,
        });
        if now < previous.next_check {
            continue;
        }
        let fingerprint = match library
            .root_paths(root.id)
            .and_then(|paths| fingerprint(&paths, root.collection_type.as_deref()))
        {
            Ok(fingerprint) => fingerprint,
            Err(error) => {
                tracing::debug!(root_id = %root.id, %error, "library path temporarily unavailable");
                previous.observed = None;
                previous.next_check = Instant::now() + IDLE_POLL_INTERVAL;
                continue;
            }
        };
        if previous.observed != Some(fingerprint) {
            previous.observed = Some(fingerprint);
            previous.next_check = Instant::now() + COPY_SETTLE_INTERVAL;
            continue;
        }
        previous.next_check = Instant::now() + IDLE_POLL_INTERVAL;
        if previous.queued != Some(fingerprint)
            || previous.reconciled.elapsed() >= Duration::from_secs(300)
        {
            if let Err(error) = jobs.run_job_now(
                &ActionContext::system(),
                &ActorContext::system(),
                &super::jobs::scan_root_job_id(root.id),
            ) {
                tracing::warn!(root_id = %root.id, %error, "could not queue library scan");
                continue;
            }
            previous.queued = Some(fingerprint);
            previous.reconciled = Instant::now();
        }
    }
    Ok(())
}

fn fingerprint(paths: &[String], collection_type: Option<&str>) -> Result<u64> {
    let mut hash = DefaultHasher::new();
    for root in paths {
        root.hash(&mut hash);
        FilesystemWalker::new()
            .skip_unreadable_subdirectories()
            .walk_with(std::path::Path::new(root), |listing, _| {
                listing.path.hash(&mut hash);
                for file in listing.files {
                    let supported = match collection_type {
                        Some("music") => crate::app::music::is_audio(&file),
                        Some(crate::app::games::GAMES_COLLECTION_TYPE) => {
                            crate::app::games::is_game_file(&file, std::path::Path::new(root))
                        }
                        _ => super::scanner::filesystem::looks_like_video(&file),
                    };
                    if !supported {
                        continue;
                    }
                    let metadata = std::fs::metadata(&file)?;
                    file.hash(&mut hash);
                    metadata.len().hash(&mut hash);
                    metadata.modified()?.hash(&mut hash);
                }
                Ok(true)
            })?;
    }
    Ok(hash.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detects_nested_additions_changes_and_removal_but_ignores_unrelated_files() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let folder = temp.path().join("a/b/c/d/e");
        std::fs::create_dir_all(&folder)?;
        let roots = vec![temp.path().to_string_lossy().into_owned()];
        let initial = fingerprint(&roots, None)?;
        std::fs::write(folder.join("note.txt"), b"ignored")?;
        assert_eq!(initial, fingerprint(&roots, None)?);
        std::fs::write(folder.join("Movie.mkv"), b"first")?;
        let added = fingerprint(&roots, None)?;
        assert_ne!(initial, added);
        std::fs::write(folder.join("Movie.mkv"), b"completed copy")?;
        assert_ne!(added, fingerprint(&roots, None)?);
        std::fs::remove_file(folder.join("Movie.mkv"))?;
        assert_eq!(initial, fingerprint(&roots, None)?);
        Ok(())
    }
}
