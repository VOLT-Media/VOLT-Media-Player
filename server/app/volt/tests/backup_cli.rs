use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use tempfile::tempdir;

fn volt(database_path: &Path) -> std::process::Command {
    let root = database_path.parent().unwrap_or_else(|| Path::new("."));
    let mut command = std::process::Command::new(assert_cmd::cargo::cargo_bin("volt"));
    command
        .env("VOLT_DATABASE_PATH", database_path)
        .env("VOLT_SEARCH_DATA_DIR", root.join("search-data"))
        .env("VOLT_PLAYBACK_HLS_ROOT_DIR", root.join("playback-hls"))
        .env("VOLT_MEDIA_TOOLS_PATH_FALLBACK_ENABLED", "false");
    command
}

fn run(database_path: &Path, args: &[&str], stdin: Option<&str>) -> Result<String> {
    let mut child = volt(database_path)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut input = child.stdin.take().context("stdin")?;
    if let Some(text) = stdin {
        input.write_all(text.as_bytes())?;
    }
    drop(input);
    let output = child.wait_with_output()?;
    ensure!(
        output.status.success(),
        "volt {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8(output.stdout)?)
}

/// Stops the server even when an assertion fails first.
struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn is_healthy(address: SocketAddr) -> bool {
    let Ok(mut stream) = TcpStream::connect_timeout(&address, Duration::from_secs(1)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let request = format!("GET /health HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n");
    let mut response = String::new();
    stream.write_all(request.as_bytes()).is_ok()
        && stream.read_to_string(&mut response).is_ok()
        && response.starts_with("HTTP/1.1 200")
}

#[test]
fn a_backup_restores_into_an_empty_server_from_the_command_line() -> Result<()> {
    let old = tempdir()?;
    let new = tempdir()?;
    let old_database = old.path().join("volt.sqlite3");
    let new_database = new.path().join("volt.sqlite3");
    let copy = old.path().join("copy.voltbackup");
    let copy_text = copy.to_str().context("path")?;

    run(
        &old_database,
        &[
            "users",
            "bootstrap-owner",
            "--username",
            "restored-owner",
            "--display-name",
            "Restored Owner",
            "--password-stdin",
        ],
        Some("secret-password\n"),
    )?;
    run(
        &old_database,
        &["backup", "create", "--output", copy_text],
        None,
    )?;
    assert!(run(&old_database, &["backup", "list"], None)?.contains("readable=true"));

    run(&new_database, &["backup", "restore", copy_text], None)?;
    assert!(
        !run(&new_database, &["users", "list"], None)?.contains("restored-owner"),
        "a restore waits for the server to start"
    );

    let address = TcpListener::bind("127.0.0.1:0")?.local_addr()?;
    let server = Server(
        volt(&new_database)
            .args(["serve", "--listen", &address.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?,
    );
    let started = Instant::now();
    while !is_healthy(address) {
        ensure!(
            started.elapsed() < Duration::from_secs(60),
            "the server did not start"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    drop(server);

    assert!(run(&new_database, &["users", "list"], None)?.contains("restored-owner"));
    Ok(())
}

#[test]
fn a_file_that_is_not_a_backup_is_refused() -> Result<()> {
    let temp = tempdir()?;
    let database = temp.path().join("volt.sqlite3");
    let file = temp.path().join("holiday.voltbackup");
    std::fs::write(&file, b"not a backup")?;
    assert!(
        run(
            &database,
            &["backup", "restore", file.to_str().context("path")?],
            None
        )
        .is_err()
    );
    Ok(())
}
