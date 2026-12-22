use super::{
    BookChapter,
    scan::{Index, scan},
};
use crate::app::media_grants::MediaGrants;
use crate::library::model::{LibraryScanReport, LibraryWalkProgress, LibraryWalkSummary};
use crate::library::service::{LibraryScanExecutionReport, LibraryScanObserver};
use anyhow::{Result, bail};
use parking_lot::Mutex;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};
use volt_model::identity::ids::LibraryId;

#[derive(Debug, Default)]
struct Shelf {
    current: Mutex<Option<Arc<Index>>>,
    /// One scan at a time. Readers keep using the last result meanwhile.
    scanning: Mutex<()>,
}

/// The books of every library folder, kept up to date by library scans.
#[derive(Debug, Default)]
pub(crate) struct BookCatalog {
    shelves: Mutex<HashMap<(LibraryId, PathBuf), Arc<Shelf>>>,
    pub(crate) grants: MediaGrants<Index>,
    /// Chapters by recording. Reading them starts ffprobe, so only opened books have them.
    pub(crate) chapters: Mutex<HashMap<String, Arc<Vec<BookChapter>>>>,
}

impl BookCatalog {
    fn shelf(&self, library: LibraryId, dir: &Path) -> Arc<Shelf> {
        self.shelves.lock().entry((library, dir.to_owned())).or_default().clone()
    }

    pub(crate) fn index(&self, library: LibraryId, dir: &Path) -> Result<Arc<Index>> {
        let shelf = self.shelf(library, dir);
        if let Some(index) = &*shelf.current.lock() {
            return Ok(index.clone());
        }
        let _scanning = shelf.scanning.lock();
        if let Some(index) = &*shelf.current.lock() {
            return Ok(index.clone());
        }
        let mut progress = LibraryWalkProgress::default();
        let index = Arc::new(scan(library, dir, None, &mut progress, &mut |_| Ok(()))?);
        if progress.unreadable_directories == 0 {
            *shelf.current.lock() = Some(index.clone());
        }
        Ok(index)
    }

    pub(crate) fn refresh(
        &self,
        library: LibraryId,
        paths: &[String],
        observer: &mut impl LibraryScanObserver,
    ) -> Result<LibraryScanExecutionReport> {
        let mut progress = LibraryWalkProgress::default();
        let (mut discovered, mut unchanged, mut unavailable) = (0, 0, 0);
        for path in paths {
            let dir = fs::canonicalize(path)?;
            let shelf = self.shelf(library, &dir);
            let _scanning = shelf.scanning.lock();
            let previous = shelf.current.lock().clone();
            let unreadable_before = progress.unreadable_directories;
            let index = scan(library, &dir, previous.as_deref(), &mut progress, &mut |progress| {
                if observer.is_cancel_requested()? {
                    bail!("library scan cancelled");
                }
                observer.on_progress(progress)
            })?;
            // Part of the folder is out of reach: keep what was there before.
            if progress.unreadable_directories > unreadable_before {
                continue;
            }
            let known = |index: &Index, id: &str| index.assets.contains_key(id);
            for part in index.books.iter().flat_map(|book| &book.parts) {
                if previous.as_ref().is_some_and(|old| known(old, &part.id)) {
                    unchanged += 1;
                } else {
                    discovered += 1;
                }
            }
            if let Some(old) = &previous {
                let parts = old.books.iter().flat_map(|book| &book.parts);
                unavailable += parts.filter(|part| !known(&index, &part.id)).count() as u32;
            }
            *shelf.current.lock() = Some(Arc::new(index));
        }
        self.chapters.lock().clear();
        Ok(LibraryScanExecutionReport {
            walk_summary: LibraryWalkSummary {
                directories_visited: progress.directories_visited,
                files_examined: progress.files_examined,
                candidates_accepted: progress.candidates_accepted,
                items_ignored: progress.items_ignored,
                unreadable_directories: progress.unreadable_directories,
                depth_cap_hits: 0,
            },
            report: LibraryScanReport {
                root_id: library,
                discovered_sources: discovered,
                unchanged_sources: unchanged,
                unavailable_sources: unavailable,
                changed_sources: 0,
                moved_sources: 0,
                pending_probe_sources: 0,
                ambiguous_move_fallbacks_attempted: 0,
                ambiguous_move_fallbacks_resolved: 0,
            },
        })
    }
}
