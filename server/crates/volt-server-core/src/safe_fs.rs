//! File writes next to library media. Media folders can hold symlinks planted by
//! anyone with write access to the share, so these helpers never write through one.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

fn refuse_symlink(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("refusing to write through symbolic link {}", path.display()),
        )),
        _ => Ok(()),
    }
}

/// Creates `path` with `bytes`, failing if anything (a file or a symlink, even a
/// dangling one) is already there.
pub fn create_new_no_follow(path: &Path, bytes: &[u8]) -> io::Result<()> {
    refuse_symlink(path)?;
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    if let Err(error) = file.write_all(bytes) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(error);
    }
    Ok(())
}

/// Replaces `path` with `bytes` by writing a new file beside it and renaming it into
/// place. A symlink at `path` is refused rather than followed.
pub fn replace_file_no_follow(path: &Path, bytes: &[u8]) -> io::Result<()> {
    refuse_symlink(path)?;
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?;
    let temporary = parent.join(format!(
        ".{}.{}.tmp",
        name.to_string_lossy(),
        uuid::Uuid::now_v7().simple()
    ));
    create_new_no_follow(&temporary, bytes)?;
    fs::rename(&temporary, path).inspect_err(|_| {
        let _ = fs::remove_file(&temporary);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn refuses_symlinks_including_dangling_ones() {
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("outside.txt");
        fs::write(&outside, b"keep").unwrap();
        let link = dir.path().join("song.lrc");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        assert!(replace_file_no_follow(&link, b"new").is_err());
        assert!(create_new_no_follow(&link, b"new").is_err());
        assert_eq!(fs::read(&outside).unwrap(), b"keep");

        let dangling = dir.path().join("movie.en.srt");
        let target = dir.path().join("created-elsewhere.txt");
        std::os::unix::fs::symlink(&target, &dangling).unwrap();
        assert!(create_new_no_follow(&dangling, b"new").is_err());
        assert!(!target.exists());
    }

    #[test]
    fn replaces_regular_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("song.lrc");
        replace_file_no_follow(&path, b"one").unwrap();
        replace_file_no_follow(&path, b"two").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"two");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
