use std::collections::HashSet;
use std::fs;
use std::fs::DirEntry;
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow};

use crate::library::model::LibraryWalkSummary;

const IGNORED_DIRECTORY_NAMES: &[&str] = &["@eadir", ".@__thumb", "plex versions"];
const IGNORED_FILE_NAMES: &[&str] = &[".ds_store", "thumbs.db"];
const IGNORED_FILE_PREFIXES: &[&str] = &["._", ".unmanic"];
const MAX_WALK_DEPTH: usize = usize::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WalkEntryKind {
    Directory { via_symlink: bool },
    File,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WalkReadBehavior {
    Fail,
    SkipUnreadableSubdirectories,
}

#[derive(Clone, Debug, Default)]
pub struct WalkedDirectory {
    pub path: PathBuf,
    pub subdirs: Vec<PathBuf>,
    pub files: Vec<PathBuf>,
    symlinked_subdirs: HashSet<PathBuf>,
}

impl WalkedDirectory {
    pub fn subdir_is_symlinked(&self, path: &Path) -> bool {
        self.symlinked_subdirs.contains(path)
    }
}

#[derive(Clone, Debug)]
pub struct FilesystemWalker {
    read_behavior: WalkReadBehavior,
    max_depth: usize,
}

impl Default for FilesystemWalker {
    fn default() -> Self {
        Self::new()
    }
}

impl FilesystemWalker {
    pub fn new() -> Self {
        Self {
            read_behavior: WalkReadBehavior::Fail,
            max_depth: MAX_WALK_DEPTH,
        }
    }

    pub fn skip_unreadable_subdirectories(mut self) -> Self {
        self.read_behavior = WalkReadBehavior::SkipUnreadableSubdirectories;
        self
    }

    pub fn max_depth(mut self, max_depth: usize) -> Self {
        self.max_depth = max_depth;
        self
    }

    pub fn walk_with<F>(&self, root: &Path, mut visitor: F) -> Result<LibraryWalkSummary>
    where
        F: FnMut(WalkedDirectory, &LibraryWalkSummary) -> Result<bool>,
    {
        let root_visit_key = fs::canonicalize(root)
            .map_err(|error| anyhow!("failed to resolve directory {}: {error}", root.display()))?;
        let mut stack = vec![(root.to_path_buf(), root_visit_key, 0usize)];
        let mut visited = HashSet::new();
        let mut visited_root = false;
        let mut summary = LibraryWalkSummary::default();

        while let Some((dir, visit_key, depth)) = stack.pop() {
            if !visited.insert(visit_key.clone()) {
                continue;
            }

            let mut listing = match self.read_directory(root, &dir, &mut summary) {
                Ok(listing) => listing,
                Err(error)
                    if visited_root
                        && self.read_behavior == WalkReadBehavior::SkipUnreadableSubdirectories =>
                {
                    tracing::warn!(
                        path = %dir.display(),
                        error = %error,
                        "skipping unreadable path during library walk"
                    );
                    summary.unreadable_directories += 1;
                    continue;
                }
                Err(error) => return Err(error),
            };

            visited_root = true;
            summary.directories_visited += 1;
            if depth >= self.max_depth {
                summary.depth_cap_hits += listing.subdirs.len() as u64;
                listing.subdirs.clear();
                listing.symlinked_subdirs.clear();
            } else {
                stack.extend(listing.subdirs.iter().rev().cloned().map(|path| {
                    let child_visit_key =
                        visit_key_for_child(&visit_key, &path, listing.subdir_is_symlinked(&path))
                            .unwrap_or_else(|_| path.clone());
                    (path, child_visit_key, depth.saturating_add(1))
                }));
            }

            if !visitor(listing, &summary)? {
                break;
            }
        }

        Ok(summary)
    }

    fn read_directory(
        &self,
        root: &Path,
        dir: &Path,
        summary: &mut LibraryWalkSummary,
    ) -> Result<WalkedDirectory> {
        let entries = fs::read_dir(dir)
            .map_err(|error| anyhow!("failed to read directory {}: {error}", dir.display()))?;
        let mut subdirs = Vec::new();
        let mut files = Vec::new();
        let mut symlinked_subdirs = HashSet::new();
        let mut incomplete = false;

        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    tracing::warn!(
                        path = %dir.display(),
                        error = %error,
                        "skipping unreadable library directory entry"
                    );
                    incomplete = true;
                    summary.items_ignored += 1;
                    continue;
                }
            };
            let path = entry.path();
            if entry_is_hidden(&entry, &path) {
                summary.items_ignored += 1;
                continue;
            }
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(error) => {
                    tracing::warn!(
                        path = %path.display(),
                        error = %error,
                        "skipping filesystem entry that could not be inspected"
                    );
                    incomplete = true;
                    summary.items_ignored += 1;
                    continue;
                }
            };
            let Some(kind) = classify_entry_kind(&path, &file_type) else {
                summary.items_ignored += 1;
                continue;
            };

            match kind {
                WalkEntryKind::Directory { via_symlink } => {
                    if should_skip_library_subpath(root, &path, true) {
                        summary.items_ignored += 1;
                        continue;
                    }
                    if via_symlink {
                        symlinked_subdirs.insert(path.clone());
                    }
                    subdirs.push(path);
                }
                WalkEntryKind::File => {
                    if should_skip_library_subpath(root, &path, false) {
                        summary.items_ignored += 1;
                        continue;
                    }
                    files.push(path);
                }
            }
        }

        summary.unreadable_directories += u64::from(incomplete);
        subdirs.sort();
        files.sort();

        Ok(WalkedDirectory {
            path: dir.to_path_buf(),
            subdirs,
            files,
            symlinked_subdirs,
        })
    }
}

pub fn should_skip_sample_file(path: &Path) -> bool {
    path.file_stem()
        .and_then(|value| value.to_str())
        .map(|value| value.to_ascii_lowercase())
        .is_some_and(|stem| stem.contains("sample"))
}

fn should_skip_library_subpath(root: &Path, path: &Path, is_dir: bool) -> bool {
    let Ok(relative_path) = path.strip_prefix(root) else {
        return false;
    };
    let mut components = relative_path.components().peekable();
    while let Some(component) = components.next() {
        let name = component.as_os_str().to_string_lossy();
        let lowered = name.to_ascii_lowercase();
        let is_leaf = components.peek().is_none();

        if lowered.starts_with('.') {
            return true;
        }
        if is_dir && lowered.ends_with(".trickplay") {
            return true;
        }
        if IGNORED_DIRECTORY_NAMES.contains(&lowered.as_str()) {
            return true;
        }
        if !is_dir && is_leaf {
            if IGNORED_FILE_NAMES.contains(&lowered.as_str()) {
                return true;
            }
            if IGNORED_FILE_PREFIXES
                .iter()
                .any(|prefix| lowered.starts_with(prefix))
            {
                return true;
            }
        }
    }
    false
}

fn entry_is_hidden(entry: &DirEntry, path: &Path) -> bool {
    path.file_name()
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.starts_with('.'))
        || windows_hidden_attribute(entry)
}

#[cfg(windows)]
fn windows_hidden_attribute(entry: &DirEntry) -> bool {
    use std::os::windows::fs::MetadataExt;

    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;

    entry
        .metadata()
        .is_ok_and(|metadata| metadata.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0)
}

#[cfg(not(windows))]
fn windows_hidden_attribute(_entry: &DirEntry) -> bool {
    false
}

fn classify_entry_kind(path: &Path, file_type: &fs::FileType) -> Option<WalkEntryKind> {
    if file_type.is_dir() {
        return Some(WalkEntryKind::Directory { via_symlink: false });
    }
    if file_type.is_file() {
        return Some(WalkEntryKind::File);
    }
    if !file_type.is_symlink() {
        return None;
    }

    let metadata = fs::metadata(path).ok()?;
    if metadata.is_dir() {
        Some(WalkEntryKind::Directory { via_symlink: true })
    } else if metadata.is_file() {
        Some(WalkEntryKind::File)
    } else {
        None
    }
}

fn visit_key_for_child(
    parent_visit_key: &Path,
    path: &Path,
    via_symlink: bool,
) -> std::io::Result<PathBuf> {
    if via_symlink {
        fs::canonicalize(path)
    } else {
        Ok(match path.file_name() {
            Some(name) => parent_visit_key.join(name),
            None => path.to_path_buf(),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use anyhow::Result;
    use tempfile::tempdir;

    use super::{FilesystemWalker, WalkedDirectory, should_skip_sample_file};

    fn walk_paths(root: &Path) -> Result<Vec<WalkedDirectory>> {
        let mut walked = Vec::new();
        FilesystemWalker::new()
            .skip_unreadable_subdirectories()
            .walk_with(root, |listing, _summary| {
                walked.push(listing);
                Ok(true)
            })?;
        Ok(walked)
    }

    use std::path::Path;

    #[cfg(unix)]
    #[test]
    fn walker_follows_symlinked_directories_without_looping() -> Result<()> {
        use std::os::unix::fs::symlink;

        let temp = tempdir()?;
        let root = temp.path().join("library");
        let season = root.join("Season 01");
        fs::create_dir_all(&season)?;
        fs::write(season.join("Episode 01.mkv"), b"episode")?;
        symlink(&root, season.join("loop"))?;

        let walked = walk_paths(&root)?;
        let files = walked
            .iter()
            .flat_map(|entry| entry.files.iter())
            .cloned()
            .collect::<Vec<_>>();

        assert_eq!(files.len(), 1);
        assert!(files[0].ends_with("Episode 01.mkv"));
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn walker_follows_symlinked_directories_without_looping() -> Result<()> {
        use std::os::windows::fs::symlink_dir;

        let temp = tempdir()?;
        let root = temp.path().join("library");
        let season = root.join("Season 01");
        fs::create_dir_all(&season)?;
        fs::write(season.join("Episode 01.mkv"), b"episode")?;
        let symlink_result = symlink_dir(&root, season.join("loop"));
        if let Err(error) = symlink_result {
            if error.kind() == std::io::ErrorKind::PermissionDenied || error.raw_os_error() == Some(1314) {
                eprintln!("Skipping symlink fixture: Windows requires Developer Mode or symlink privilege");
                return Ok(());
            }
            return Err(error.into());
        }

        let walked = walk_paths(&root)?;
        let files = walked
            .iter()
            .flat_map(|entry| entry.files.iter())
            .cloned()
            .collect::<Vec<_>>();

        assert_eq!(files.len(), 1);
        assert!(files[0].ends_with("Episode 01.mkv"));
        Ok(())
    }

    #[test]
    fn walker_skips_universal_junk() -> Result<()> {
        let temp = tempdir()?;
        let root = temp.path().join("library");
        fs::create_dir_all(root.join("@eaDir"))?;
        fs::create_dir_all(root.join(".hidden"))?;
        fs::create_dir_all(root.join("Show"))?;
        fs::write(root.join(".DS_Store"), b"junk")?;
        fs::write(root.join("Show").join("Episode 01.mkv"), b"episode")?;

        let walked = walk_paths(&root)?;
        let files = walked
            .iter()
            .flat_map(|entry| entry.files.iter())
            .cloned()
            .collect::<Vec<_>>();

        assert_eq!(files.len(), 1);
        assert!(files[0].ends_with("Episode 01.mkv"));
        Ok(())
    }

    #[test]
    fn default_walk_reaches_media_beyond_three_levels() -> Result<()> {
        let temp = tempdir()?;
        let deep = temp.path().join("one/two/three/four/five/six");
        fs::create_dir_all(&deep)?;
        fs::write(deep.join("Movie.mkv"), b"movie")?;
        let walked = walk_paths(temp.path())?;
        assert_eq!(walked.iter().flat_map(|entry| &entry.files).count(), 1);
        Ok(())
    }

    #[test]
    fn sample_file_heuristic_is_filename_based() {
        assert!(should_skip_sample_file(Path::new(
            "/library/Movie.Sample.mkv"
        )));
        assert!(!should_skip_sample_file(Path::new(
            "/library/Movie.Special.mkv"
        )));
    }
}
