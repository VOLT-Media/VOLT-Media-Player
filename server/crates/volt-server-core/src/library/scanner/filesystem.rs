use std::fs::{self, File, Metadata};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::{Result, anyhow, bail};
use sha2::{Digest, Sha256};
use tracing::warn;

use crate::library::model::{
    LibraryRoot, LibraryWalkProgress, LibraryWalkSummary, ScannedMediaFile,
};
use crate::library::scanner::port::{LibraryScanSink, LibraryScanner};
use crate::metadata::filename::is_extra;
use crate::library::scanner::walk::{FilesystemWalker, should_skip_sample_file};

const SAMPLE_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Default)]
pub struct LocalFilesystemScanner;

impl LibraryScanner for LocalFilesystemScanner {
    fn walk_root(
        &self,
        root: &LibraryRoot,
        sink: &mut dyn LibraryScanSink,
    ) -> Result<LibraryWalkSummary> {
        let root_path = PathBuf::from(&root.path);
        let mut progress = LibraryWalkProgress::default();
        let mut scanner_items_ignored = 0_u64;
        let mut partially_read_directories = 0_u64;
        let summary = FilesystemWalker::new()
            .skip_unreadable_subdirectories()
            .walk_with(&root_path, |listing, walker_summary| {
                if sink.is_cancel_requested()? {
                    bail!("library scan cancelled");
                }

                progress.directories_visited = walker_summary.directories_visited;
                progress.unreadable_directories = walker_summary.unreadable_directories;
                progress.depth_cap_hits = walker_summary.depth_cap_hits;
                progress.items_ignored = walker_summary.items_ignored + scanner_items_ignored;

                let mut batch = Vec::new();
                let mut incomplete = false;
                for (index, path) in listing.files.into_iter().enumerate() {
                    if index > 0 && index % 64 == 0 {
                        sink.report_progress(&progress)?;
                        if sink.is_cancel_requested()? {
                            bail!("library scan cancelled");
                        }
                    }
                    progress.files_examined += 1;
                    let extra = path
                        .strip_prefix(&root_path)
                        .is_ok_and(|relative| is_extra(&relative.to_string_lossy()));
                    if !looks_like_video(&path) || should_skip_sample_file(&path) || extra {
                        scanner_items_ignored += 1;
                        progress.items_ignored =
                            walker_summary.items_ignored + scanner_items_ignored;
                        continue;
                    }
                    match scanned_media_file(&root_path, &path) {
                        Ok(scanned) => {
                            progress.candidates_accepted += 1;
                            batch.push(scanned);
                        }
                        Err(error) => {
                            incomplete = true;
                            scanner_items_ignored += 1;
                            progress.items_ignored =
                                walker_summary.items_ignored + scanner_items_ignored;
                            warn!(
                                path = %path.display(),
                                error = %error,
                                "skipping library file during walk"
                            );
                        }
                    }
                }

                partially_read_directories += u64::from(incomplete);
                if !batch.is_empty() {
                    sink.push_batch(batch)?;
                }
                sink.report_progress(&progress)?;
                Ok(true)
            })?;
        Ok(LibraryWalkSummary {
            directories_visited: progress.directories_visited,
            files_examined: progress.files_examined,
            candidates_accepted: progress.candidates_accepted,
            items_ignored: summary.items_ignored + scanner_items_ignored,
            unreadable_directories: summary.unreadable_directories + partially_read_directories,
            depth_cap_hits: progress.depth_cap_hits.max(summary.depth_cap_hits),
        })
    }
}

fn scanned_media_file(root_path: &Path, path: &Path) -> Result<ScannedMediaFile> {
    let metadata = fs::metadata(path)?;
    if !metadata.is_file() {
        bail!("path is not a regular file");
    }
    let absolute_path = path
        .canonicalize()
        .map_err(|error| anyhow!("could not canonicalize {}: {error}", path.display()))?;
    // A symlink inside the library must not pull in a file from elsewhere on the
    // server: playback, sidecars and deletes all act on the resolved path.
    let canonical_root = root_path
        .canonicalize()
        .map_err(|error| anyhow!("could not canonicalize {}: {error}", root_path.display()))?;
    if !absolute_path.starts_with(&canonical_root) {
        bail!("resolved path is outside the library folder");
    }
    let relative_path = path
        .strip_prefix(root_path)
        .map_err(|error| anyhow!("invalid root-relative path: {error}"))?
        .to_string_lossy()
        .into_owned();
    let modified_at_ms = metadata_modified_at_ms(&metadata)?;
    let (source_signature_scheme, source_signature_value) =
        source_signature_from_metadata(&metadata)?;
    Ok(ScannedMediaFile {
        absolute_path: absolute_path.to_string_lossy().into_owned(),
        relative_path,
        display_name: path
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or("unknown")
            .to_string(),
        file_size_bytes: metadata.len(),
        modified_at_ms,
        source_signature_scheme,
        source_signature_value,
    })
}

fn metadata_modified_at_ms(metadata: &Metadata) -> Result<u64> {
    let modified_at = metadata.modified()?;
    let duration = modified_at
        .duration_since(UNIX_EPOCH)
        .map_err(|error| anyhow!("invalid modification time: {error}"))?;
    Ok(duration.as_millis() as u64)
}

pub(crate) fn looks_like_video(path: &Path) -> bool {
    let Some(extension) = path.extension().and_then(|value| value.to_str()) else {
        return false;
    };

    matches!(
        extension.to_ascii_lowercase().as_str(),
        "mp4" | "m4v" | "mkv" | "mov" | "avi" | "mpg" | "mpeg" | "ts" | "m2ts" | "webm"
    )
}

fn source_signature_from_metadata(metadata: &Metadata) -> Result<(String, String)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;

        return Ok((
            "unix_size_mtime_nsec_v1".to_string(),
            format!(
                "{}:{}:{}",
                metadata.len(),
                metadata.mtime(),
                metadata.mtime_nsec()
            ),
        ));
    }

    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;

        return Ok((
            "windows_size_last_write_100ns_v1".to_string(),
            format!("{}:{}", metadata.len(), metadata.last_write_time()),
        ));
    }

    #[allow(unreachable_code)]
    {
        let duration = metadata
            .modified()?
            .duration_since(UNIX_EPOCH)
            .map_err(|error| anyhow!("invalid modification time: {error}"))?;
        Ok((
            "system_time_size_nsec_v1".to_string(),
            format!(
                "{}:{}:{}",
                metadata.len(),
                duration.as_secs(),
                duration.subsec_nanos()
            ),
        ))
    }
}

pub(crate) fn deep_fingerprint_file(path: &Path, file_size_bytes: u64) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    hasher.update(file_size_bytes.to_le_bytes());

    let mut prefix = vec![0_u8; SAMPLE_BYTES.min(file_size_bytes as usize)];
    let prefix_read = file.read(&mut prefix)?;
    hasher.update(&prefix[..prefix_read]);

    if file_size_bytes > SAMPLE_BYTES as u64 {
        let suffix_size = SAMPLE_BYTES.min(file_size_bytes as usize);
        file.seek(SeekFrom::End(-(suffix_size as i64)))?;
        let mut suffix = vec![0_u8; suffix_size];
        let suffix_read = file.read(&mut suffix)?;
        hasher.update(&suffix[..suffix_read]);
    }

    Ok(format!("{:x}", hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use anyhow::Result;
    use tempfile::tempdir;
    use volt_model::identity::ids::LibraryId;

    use super::LocalFilesystemScanner;
    use crate::library::model::{LibraryRoot, LibraryWalkProgress, ScannedMediaFile};
    use crate::library::scanner::port::{LibraryScanSink, LibraryScanner};

    #[derive(Default)]
    struct CollectingSink {
        files: Vec<ScannedMediaFile>,
        progress_updates: Vec<LibraryWalkProgress>,
        cancel_after_first_progress: bool,
    }

    impl LibraryScanSink for CollectingSink {
        fn push_batch(&mut self, batch: Vec<ScannedMediaFile>) -> Result<()> {
            self.files.extend(batch);
            Ok(())
        }

        fn report_progress(&mut self, progress: &LibraryWalkProgress) -> Result<()> {
            self.progress_updates.push(progress.clone());
            Ok(())
        }

        fn is_cancel_requested(&mut self) -> Result<bool> {
            Ok(self.cancel_after_first_progress && !self.progress_updates.is_empty())
        }
    }

    #[test]
    fn walk_root_should_continue_when_a_nested_directory_is_unreadable() -> Result<()> {
        let temp = tempdir()?;
        let root_path = temp.path().join("library");
        fs::create_dir_all(root_path.join("readable"))?;
        fs::create_dir_all(root_path.join("blocked"))?;
        fs::write(
            root_path.join("readable").join("movie.mp4"),
            b"video payload",
        )?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            let blocked = root_path.join("blocked");
            let mut permissions = fs::metadata(&blocked)?.permissions();
            permissions.set_mode(0o000);
            fs::set_permissions(&blocked, permissions)?;
        }

        let mut sink = CollectingSink::default();
        let summary = LocalFilesystemScanner.walk_root(&library_root(&root_path)?, &mut sink)?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            let blocked = root_path.join("blocked");
            let mut permissions = fs::metadata(&blocked)?.permissions();
            permissions.set_mode(0o755);
            fs::set_permissions(&blocked, permissions)?;
        }

        assert_eq!(sink.files.len(), 1);
        assert!(Path::new(&sink.files[0].relative_path).ends_with(Path::new("readable").join("movie.mp4")));
        assert!(summary.directories_visited >= 2);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn walk_root_should_follow_symbolic_links_without_looping() -> Result<()> {
        use std::os::unix::fs::symlink;

        let temp = tempdir()?;
        let root_path = temp.path().join("library");
        let season_path = root_path.join("Season 01");
        fs::create_dir_all(&season_path)?;
        fs::write(season_path.join("Episode 01.mkv"), b"video payload")?;
        symlink(&root_path, season_path.join("loop"))?;

        let mut sink = CollectingSink::default();
        let _ = LocalFilesystemScanner.walk_root(&library_root(&root_path)?, &mut sink)?;

        assert_eq!(sink.files.len(), 1);
        assert!(sink.files[0].relative_path.ends_with("Episode 01.mkv"));
        Ok(())
    }

    #[test]
    fn walk_root_skips_hidden_junk_and_sample_files() -> Result<()> {
        let temp = tempdir()?;
        let root_path = temp.path().join("library");
        fs::create_dir_all(root_path.join("@eaDir"))?;
        fs::create_dir_all(root_path.join("Movies"))?;
        fs::write(root_path.join(".DS_Store"), b"junk")?;
        fs::write(root_path.join("Movies").join("Movie.Sample.mkv"), b"sample")?;
        fs::write(
            root_path.join("Movies").join("Movie.Feature.mkv"),
            b"feature",
        )?;

        let mut sink = CollectingSink::default();
        let summary = LocalFilesystemScanner.walk_root(&library_root(&root_path)?, &mut sink)?;

        assert_eq!(sink.files.len(), 1);
        assert!(sink.files[0].relative_path.ends_with("Movie.Feature.mkv"));
        assert!(summary.items_ignored >= 2);
        Ok(())
    }

    #[test]
    fn walk_root_uses_metadata_signature_not_content_fingerprint() -> Result<()> {
        let temp = tempdir()?;
        let root_path = temp.path().join("library");
        fs::create_dir_all(&root_path)?;
        fs::write(root_path.join("movie.mp4"), b"video payload")?;

        let mut sink = CollectingSink::default();
        let _ = LocalFilesystemScanner.walk_root(&library_root(&root_path)?, &mut sink)?;

        assert_eq!(sink.files.len(), 1);
        #[cfg(unix)]
        assert_eq!(
            sink.files[0].source_signature_scheme,
            "unix_size_mtime_nsec_v1"
        );
        #[cfg(windows)]
        assert_eq!(
            sink.files[0].source_signature_scheme,
            "windows_size_last_write_100ns_v1"
        );
        #[cfg(not(any(unix, windows)))]
        assert_eq!(
            sink.files[0].source_signature_scheme,
            "system_time_size_nsec_v1"
        );
        assert!(sink.files[0].source_signature_value.contains(':'));
        Ok(())
    }

    #[test]
    fn walk_root_is_cooperatively_cancellable_between_directories() -> Result<()> {
        let temp = tempdir()?;
        let root_path = temp.path().join("library");
        fs::create_dir_all(root_path.join("Season 01"))?;
        fs::create_dir_all(root_path.join("Season 02"))?;
        fs::write(
            root_path.join("Season 01").join("Episode 01.mkv"),
            b"episode one",
        )?;
        fs::write(
            root_path.join("Season 02").join("Episode 02.mkv"),
            b"episode two",
        )?;

        let mut sink = CollectingSink {
            cancel_after_first_progress: true,
            ..CollectingSink::default()
        };
        let error = LocalFilesystemScanner
            .walk_root(&library_root(&root_path)?, &mut sink)
            .expect_err("scan should cancel before finishing");

        assert!(error.to_string().contains("cancelled"));
        assert!(sink.files.len() <= 1);
        assert_eq!(sink.progress_updates.len(), 1);
        Ok(())
    }

    #[test]
    fn walk_root_can_cancel_inside_a_single_large_folder() -> Result<()> {
        let temp = tempdir()?;
        for index in 0..100 {
            fs::write(temp.path().join(format!("{index}.mkv")), b"movie")?;
        }
        let mut sink = CollectingSink {
            cancel_after_first_progress: true,
            ..CollectingSink::default()
        };
        let error = LocalFilesystemScanner
            .walk_root(&library_root(temp.path())?, &mut sink)
            .expect_err("expected cancellation during the folder");
        assert!(error.to_string().contains("cancelled"));
        assert!(sink.progress_updates[0].files_examined < 100);
        Ok(())
    }

    fn library_root(path: &Path) -> Result<LibraryRoot> {
        Ok(LibraryRoot {
            id: LibraryId::new(),
            name: "Library".to_string(),
            path: path.canonicalize()?.to_string_lossy().into_owned(),
            collection_type: None,
            enabled: true,
        })
    }
}
