use anyhow::Result;
use assert_cmd::Command;
use tempfile::tempdir;

fn command_for(database_path: &std::path::Path) -> Result<Command> {
    let mut command = Command::cargo_bin("volt")?;
    command.env("VOLT_DATABASE_PATH", database_path);
    let root = database_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."));
    command.env("VOLT_SEARCH_DATA_DIR", root.join("search-data"));
    Ok(command)
}

fn create_library_path(base: &std::path::Path, name: &str) -> Result<String> {
    let path = base.join("media").join(name);
    std::fs::create_dir_all(&path)?;
    Ok(path.canonicalize()?.to_string_lossy().into_owned())
}

fn create_media_file(root: &str, relative_path: &str, bytes: &[u8]) -> Result<()> {
    let path = std::path::Path::new(root).join(relative_path);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, bytes)?;
    Ok(())
}

#[test]
fn library_add_succeeds_and_prints_the_created_root() -> Result<()> {
    let temp = tempdir()?;
    let database_path = temp.path().join("volt.sqlite3");
    let movies_path = create_library_path(temp.path(), "movies")?;

    let output = command_for(&database_path)?
        .args(["library", "add", "--name", "Movies", "--path", &movies_path])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();

    let stdout = String::from_utf8(output)?;
    let parts: Vec<_> = stdout.split_whitespace().collect();
    assert_eq!(parts.len(), 3);
    assert_eq!(parts[1], "Movies");
    assert_eq!(parts[2], movies_path);
    Ok(())
}

#[test]
fn library_list_shows_the_created_root_and_keeps_the_same_id() -> Result<()> {
    let temp = tempdir()?;
    let database_path = temp.path().join("volt.sqlite3");
    let movies_path = create_library_path(temp.path(), "movies")?;

    let add_output = command_for(&database_path)?
        .args(["library", "add", "--name", "Movies", "--path", &movies_path])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let add_stdout = String::from_utf8(add_output)?;
    let created_id = add_stdout
        .split_whitespace()
        .next()
        .expect("created id")
        .to_string();

    let list_output = command_for(&database_path)?
        .args(["library", "list"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let list_stdout = String::from_utf8(list_output)?;

    assert!(list_stdout.contains(&created_id));
    assert!(list_stdout.contains("Movies"));
    assert!(list_stdout.contains(&movies_path));
    Ok(())
}

#[test]
fn bare_library_behaves_like_list() -> Result<()> {
    let temp = tempdir()?;
    let database_path = temp.path().join("volt.sqlite3");
    let tv_path = create_library_path(temp.path(), "tv")?;

    command_for(&database_path)?
        .args(["library", "add", "--name", "TV", "--path", &tv_path])
        .assert()
        .success();

    let bare_output = command_for(&database_path)?
        .args(["library"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let list_output = command_for(&database_path)?
        .args(["library", "list"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();

    assert_eq!(
        String::from_utf8(bare_output)?,
        String::from_utf8(list_output)?
    );
    Ok(())
}

#[test]
fn library_scan_and_ingest_commands_surface_discovered_media() -> Result<()> {
    let temp = tempdir()?;
    let database_path = temp.path().join("volt.sqlite3");
    let movies_path = create_library_path(temp.path(), "movies")?;
    create_media_file(&movies_path, "Discovered Movie.mp4", b"video payload")?;

    let add_output = command_for(&database_path)?
        .args(["library", "add", "--name", "Movies", "--path", &movies_path])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let add_stdout = String::from_utf8(add_output)?;
    let root_id = add_stdout
        .split_whitespace()
        .next()
        .expect("created root id")
        .to_string();

    let scan_output = command_for(&database_path)?
        .args(["library", "scan", "--root-id", &root_id])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let scan_stdout = String::from_utf8(scan_output)?;
    let scan_parts: Vec<_> = scan_stdout.split_whitespace().collect();
    assert_eq!(scan_parts[0], root_id);
    assert_eq!(scan_parts[1], "1");

    let ingest_output = command_for(&database_path)?
        .args(["library", "ingest", "--root-id", &root_id])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let ingest_stdout = String::from_utf8(ingest_output)?;
    assert!(ingest_stdout.contains("discovered"));
    assert!(ingest_stdout.contains("pending"));
    assert!(ingest_stdout.contains("Discovered Movie.mp4"));
    Ok(())
}
