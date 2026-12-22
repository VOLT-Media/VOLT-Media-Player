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
    command.env("VOLT_PLAYBACK_HLS_ROOT_DIR", root.join("playback-hls"));
    command.env("VOLT_MEDIA_TOOLS_PATH_FALLBACK_ENABLED", "false");
    Ok(command)
}

#[test]
fn media_tools_status_and_validate_commands_print_runtime_state() -> Result<()> {
    let temp = tempdir()?;
    let database_path = temp.path().join("volt.sqlite3");

    let status_stdout = String::from_utf8(
        command_for(&database_path)?
            .args(["media-tools", "status"])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone(),
    )?;
    assert!(status_stdout.contains("media_runtime state="));
    assert!(status_stdout.contains("probe state="));
    assert!(status_stdout.contains("can_tonemap_hdr_to_sdr="));
    assert!(status_stdout.contains("hardware_acceleration="));
    assert!(status_stdout.contains("supported_hardware_accelerations="));
    assert!(status_stdout.contains("supported_hardware_decoders="));
    assert!(status_stdout.contains("supported_hardware_filters="));
    assert!(status_stdout.contains("supported_software_filters="));
    assert!(status_stdout.contains("supported_hls_transcode_video_codecs="));

    let validate_stdout = String::from_utf8(
        command_for(&database_path)?
            .args(["media-tools", "validate"])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone(),
    )?;
    assert!(validate_stdout.contains("media_runtime state="));
    Ok(())
}

#[test]
fn playback_cleanup_command_reports_removed_workdirs() -> Result<()> {
    let temp = tempdir()?;
    let database_path = temp.path().join("volt.sqlite3");
    let hls_root = temp.path().join("playback-hls");
    std::fs::create_dir_all(hls_root.join("orphan-session"))?;
    std::fs::write(
        hls_root.join("orphan-session").join("variant.m3u8"),
        "#EXTM3U\n",
    )?;

    let stdout = String::from_utf8(
        command_for(&database_path)?
            .args(["playback", "cleanup"])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone(),
    )?;
    assert!(stdout.contains("playback_cleanup"));
    assert!(stdout.contains("removed_work_directories="));
    assert!(!hls_root.join("orphan-session").exists());
    Ok(())
}

#[test]
fn logs_sent_to_a_file_or_pipe_have_no_color_codes() -> Result<()> {
    let temp = tempdir()?;
    let output = command_for(&temp.path().join("volt.sqlite3"))?
        .env("RUST_LOG", "debug")
        .env_remove("NO_COLOR")
        .arg("db")
        .output()?;

    assert!(output.status.success());
    assert!(!output.stderr.is_empty(), "nothing was logged");
    assert!(!output.stderr.contains(&0x1b), "the log has colour codes");
    Ok(())
}
