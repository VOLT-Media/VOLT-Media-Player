use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};

use super::model::{BACKUP_FORMAT, BACKUP_FORMAT_VERSION, BackupManifest};
use super::{DATABASE_ENTRY, MANIFEST_ENTRY, is_known_root};

const FILES_PREFIX: &str = "files";
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;

pub(super) struct ArchiveRoot {
    pub name: &'static str,
    pub path: PathBuf,
    /// Top-level names inside the folder to leave out.
    pub skip: fn(&str) -> bool,
    /// Files to add from elsewhere, as (name inside the folder, source file).
    pub extra: Vec<(String, PathBuf)>,
}

pub(super) fn write(
    target: &Path,
    manifest: &BackupManifest,
    database: &Path,
    roots: &[ArchiveRoot],
) -> Result<()> {
    let file = create_private_file(target)?;
    let mut encoder = zstd::Encoder::new(BufWriter::new(file), 3)?;
    encoder.include_checksum(true)?;
    let mut builder = tar::Builder::new(encoder);

    append_bytes(
        &mut builder,
        MANIFEST_ENTRY,
        &serde_json::to_vec_pretty(manifest)?,
    )?;
    let mut database_file = File::open(database).context("open the database copy")?;
    let mut header = header(manifest.database_bytes);
    builder
        .append_data(&mut header, DATABASE_ENTRY, &mut database_file)
        .context("add the database to the backup")?;
    for root in roots {
        let prefix = PathBuf::from(FILES_PREFIX).join(root.name);
        append_directory(&mut builder, &prefix)?;
        append_tree(&mut builder, &root.path, &prefix, Some(root.skip))
            .with_context(|| format!("add {} to the backup", root.path.display()))?;
        for (name, source) in &root.extra {
            append_bytes(&mut builder, prefix.join(name), &fs::read(source)?)?;
        }
    }

    let mut writer = builder.into_inner()?.finish()?;
    writer.flush()?;
    writer
        .into_inner()
        .map_err(|error| error.into_error())?
        .sync_all()?;
    Ok(())
}

fn append_tree(
    builder: &mut tar::Builder<impl Write>,
    source: &Path,
    prefix: &Path,
    skip: Option<fn(&str) -> bool>,
) -> Result<()> {
    let entries = match fs::read_dir(source) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error).with_context(|| format!("read {}", source.display())),
    };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        if skip.is_some_and(|skip| skip(&name.to_string_lossy())) {
            continue;
        }
        let path = entry.path();
        let target = prefix.join(&name);
        // Links are never followed: they could pull in files from outside VOLT's folder.
        let kind = entry.file_type()?;
        if kind.is_dir() {
            append_directory(builder, &target)?;
            append_tree(builder, &path, &target, None)?;
        } else if kind.is_file() {
            match fs::read(&path) {
                Ok(contents) => append_bytes(builder, &target, &contents)?,
                // The live server may delete a file while the backup runs.
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(error).with_context(|| format!("read {}", path.display()));
                }
            }
        }
    }
    Ok(())
}

fn header(size: u64) -> tar::Header {
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::Regular);
    header.set_size(size);
    header.set_mode(0o600);
    header.set_mtime(0);
    header
}

fn append_bytes(
    builder: &mut tar::Builder<impl Write>,
    path: impl AsRef<Path>,
    contents: &[u8],
) -> Result<()> {
    builder.append_data(&mut header(contents.len() as u64), path, contents)?;
    Ok(())
}

fn append_directory(builder: &mut tar::Builder<impl Write>, path: &Path) -> Result<()> {
    let mut header = header(0);
    header.set_entry_type(tar::EntryType::Directory);
    header.set_mode(0o700);
    builder.append_data(&mut header, path, io::empty())?;
    Ok(())
}

type ArchiveReader = tar::Archive<zstd::Decoder<'static, BufReader<File>>>;

fn open(path: &Path) -> Result<ArchiveReader> {
    let file = File::open(path).with_context(|| format!("open {}", path.display()))?;
    Ok(tar::Archive::new(zstd::Decoder::new(file)?))
}

/// Reads the description at the start of an archive without unpacking the rest.
pub(super) fn read_manifest(path: &Path) -> Result<BackupManifest> {
    let mut archive = open(path)?;
    let first = archive
        .entries()?
        .next()
        .context("The file is empty.")?
        .context("This file is not a VOLT backup.")?;
    parse_manifest(first)
}

fn parse_manifest(entry: tar::Entry<'_, impl Read>) -> Result<BackupManifest> {
    ensure!(
        entry.path()?.as_ref() == Path::new(MANIFEST_ENTRY) && entry.size() <= MAX_MANIFEST_BYTES,
        "This file is not a VOLT backup."
    );
    let manifest: BackupManifest =
        serde_json::from_reader(entry).context("This file is not a VOLT backup.")?;
    ensure!(
        manifest.format == BACKUP_FORMAT,
        "This file is not a VOLT backup."
    );
    ensure!(
        manifest.format_version <= BACKUP_FORMAT_VERSION,
        "This backup was made by a newer version of VOLT. Update this server first."
    );
    Ok(manifest)
}

/// Reads the whole archive and checks it against its description.
pub(super) fn verify(path: &Path) -> Result<BackupManifest> {
    read_all(path, None)
}

/// Unpacks a checked archive into `target`, which must be a new folder.
pub(super) fn extract(path: &Path, target: &Path) -> Result<BackupManifest> {
    read_all(path, Some(target))
}

fn read_all(path: &Path, target: Option<&Path>) -> Result<BackupManifest> {
    let mut archive = open(path)?;
    let mut entries = archive.entries()?;
    let manifest = parse_manifest(
        entries
            .next()
            .context("The file is empty.")?
            .context("This file is not a VOLT backup.")?,
    )?;
    let mut database_seen = false;

    for entry in entries {
        let mut entry = entry.context("The backup file is damaged or incomplete.")?;
        let name = entry.path()?.into_owned();
        let kind = entry.header().entry_type();
        if name == Path::new(DATABASE_ENTRY) {
            ensure!(
                kind.is_file() && !database_seen,
                "The backup file is damaged."
            );
            database_seen = true;
            ensure!(
                entry.size() == manifest.database_bytes,
                "The database in this backup is incomplete."
            );
            let digest = match target {
                Some(target) => copy_hashed(
                    &mut entry,
                    &mut create_private_file(&target.join(DATABASE_ENTRY))?,
                )?,
                None => copy_hashed(&mut entry, &mut io::sink())?,
            };
            ensure!(
                digest == manifest.database_sha256,
                "The database in this backup is damaged."
            );
            continue;
        }
        let relative = checked_file_path(&name)?;
        ensure!(
            kind.is_file() || kind.is_dir(),
            "The backup contains an unsupported kind of file."
        );
        match target {
            Some(target) => {
                let destination = target.join(FILES_PREFIX).join(relative);
                if kind.is_dir() {
                    fs::create_dir_all(&destination)?;
                } else {
                    if let Some(parent) = destination.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    let mut file = File::create_new(&destination)?;
                    io::copy(&mut entry, &mut file)
                        .context("The backup file is damaged or incomplete.")?;
                }
            }
            None => {
                io::copy(&mut entry, &mut io::sink())
                    .context("The backup file is damaged or incomplete.")?;
            }
        }
    }
    ensure!(database_seen, "This backup has no database in it.");
    // Reading to the very end makes zstd compare its own checksum.
    io::copy(&mut archive.into_inner(), &mut io::sink())
        .context("The backup file is damaged or incomplete.")?;
    Ok(manifest)
}

/// Accepts only plain paths inside a folder that VOLT itself backs up.
fn checked_file_path(name: &Path) -> Result<PathBuf> {
    let relative = name
        .strip_prefix(FILES_PREFIX)
        .ok()
        .filter(|path| {
            path.components()
                .all(|part| matches!(part, Component::Normal(_)))
        })
        .filter(|path| {
            path.components()
                .next()
                .and_then(|part| part.as_os_str().to_str())
                .is_some_and(is_known_root)
        });
    match relative {
        Some(relative) => Ok(relative.to_path_buf()),
        None => bail!("The backup contains an unexpected file: {}", name.display()),
    }
}

fn copy_hashed(reader: &mut impl Read, writer: &mut impl Write) -> Result<String> {
    let mut digest = Sha256::new();
    let mut buffer = vec![0_u8; 128 * 1024];
    loop {
        let read = reader
            .read(&mut buffer)
            .context("The backup file is damaged or incomplete.")?;
        if read == 0 {
            break;
        }
        digest.update(&buffer[..read]);
        writer.write_all(&buffer[..read])?;
    }
    writer.flush()?;
    Ok(format!("{:x}", digest.finalize()))
}

pub(super) fn hash_file(path: &Path) -> Result<String> {
    copy_hashed(&mut File::open(path)?, &mut io::sink())
}

/// Backups hold password hashes and signing keys, so only the server's own
/// account may read them.
pub(super) fn create_private_file(path: &Path) -> Result<File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(path)
        .with_context(|| format!("create {}", path.display()))
}

pub(super) fn create_private_dir(path: &Path) -> Result<()> {
    if path.is_dir() {
        return Ok(());
    }
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(path)
        .with_context(|| format!("create the folder {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_paths_inside_known_folders_are_accepted() {
        assert!(checked_file_path(Path::new("files/user-images/a/profile.png")).is_ok());
        for name in [
            "files/../volt.sqlite3",
            "files/user-images/../../x",
            "files/unknown/x",
            "files",
            "/etc/passwd",
            "volt.sqlite3",
        ] {
            assert!(checked_file_path(Path::new(name)).is_err(), "{name}");
        }
    }
}
