use anyhow::Result;
use assert_cmd::Command;
use tempfile::tempdir;
use volt_server_core::identity::model::SignInCommand;
use volt_server_core::{App, AppConfig};

fn command_for(database_path: &std::path::Path) -> Result<Command> {
    let mut command = Command::cargo_bin("volt")?;
    command.env("VOLT_DATABASE_PATH", database_path);
    Ok(command)
}

fn test_config(database_path: std::path::PathBuf) -> AppConfig {
    let mut config = AppConfig::default();
    config.database_path = database_path;
    config
}

#[test]
fn bootstrap_owner_creates_the_first_owner_and_list_shows_it() -> Result<()> {
    let temp = tempdir()?;
    let database_path = temp.path().join("volt.sqlite3");

    command_for(&database_path)?
        .args([
            "users",
            "bootstrap-owner",
            "--username",
            "owner",
            "--display-name",
            "Owner",
            "--password-stdin",
        ])
        .write_stdin("secret-password\n")
        .assert()
        .success();

    let output = command_for(&database_path)?
        .args(["users", "list"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let stdout = String::from_utf8(output)?;

    assert!(stdout.contains("owner"));
    assert!(stdout.contains("Owner"));
    assert!(stdout.contains("admin"));
    Ok(())
}

#[test]
fn a_password_that_is_easy_to_guess_is_refused_with_the_reason() -> Result<()> {
    let temp = tempdir()?;
    let database_path = temp.path().join("volt.sqlite3");

    let output = command_for(&database_path)?
        .args([
            "users",
            "bootstrap-owner",
            "--username",
            "owner",
            "--display-name",
            "Owner",
            "--password-stdin",
        ])
        .write_stdin("password1\n")
        .assert()
        .failure()
        .get_output()
        .stderr
        .clone();
    let stderr = String::from_utf8(output)?;

    assert!(stderr.contains("That password is easy to guess."), "{stderr}");
    let app = App::new(test_config(database_path))?;
    assert!(app.owner_bootstrap_allowed()?);
    Ok(())
}

#[test]
fn create_and_grant_global_commands_accept_exact_values() -> Result<()> {
    let temp = tempdir()?;
    let database_path = temp.path().join("volt.sqlite3");

    command_for(&database_path)?
        .args([
            "users",
            "bootstrap-owner",
            "--username",
            "owner",
            "--display-name",
            "Owner",
            "--password-stdin",
        ])
        .write_stdin("secret-password\n")
        .assert()
        .success();

    let output = command_for(&database_path)?
        .args([
            "users",
            "create",
            "--username",
            "viewer",
            "--display-name",
            "Viewer",
            "--password-stdin",
        ])
        .write_stdin("secret-password\n")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let user_id = String::from_utf8(output)?
        .split_whitespace()
        .next()
        .expect("user id")
        .to_string();

    command_for(&database_path)?
        .args([
            "users",
            "grant-global",
            "--user-id",
            &user_id,
            "--entitlement",
            "library_admin",
        ])
        .assert()
        .success();

    command_for(&database_path)?
        .args([
            "users",
            "grant-global",
            "--user-id",
            &user_id,
            "--entitlement",
            "api_keys_manage",
        ])
        .assert()
        .failure();

    command_for(&database_path)?
        .args([
            "users",
            "grant-global",
            "--user-id",
            &user_id,
            "--entitlement",
            "not_a_real_entitlement",
        ])
        .assert()
        .failure();

    Ok(())
}

#[test]
fn grant_scoped_rejects_invalid_kind_entitlement_pairs() -> Result<()> {
    let temp = tempdir()?;
    let database_path = temp.path().join("volt.sqlite3");

    let output = command_for(&database_path)?
        .args([
            "users",
            "bootstrap-owner",
            "--username",
            "owner",
            "--display-name",
            "Owner",
            "--password-stdin",
        ])
        .write_stdin("secret-password\n")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let user_id = String::from_utf8(output)?
        .split_whitespace()
        .next()
        .expect("user id")
        .to_string();

    command_for(&database_path)?
        .args([
            "users",
            "grant-scoped",
            "--user-id",
            &user_id,
            "--resource-kind",
            "device",
            "--resource-id",
            "abc",
            "--entitlement",
            "browse",
        ])
        .assert()
        .failure();

    Ok(())
}

#[test]
fn revoke_session_revokes_existing_session_tokens() -> Result<()> {
    let temp = tempdir()?;
    let database_path = temp.path().join("volt.sqlite3");
    let app = App::new(test_config(database_path.clone()))?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let payload = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: volt_server_core::identity::model::DeviceRegistration {
            client_device_id: "cli-device".to_string(),
            name: "CLI".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;

    command_for(&database_path)?
        .args([
            "users",
            "revoke-session",
            "--session-id",
            &payload.session.id.to_string(),
        ])
        .assert()
        .success();

    assert!(
        app.authenticate_access_token(&payload.access_token, false)
            .is_err()
    );
    Ok(())
}

#[test]
fn show_and_set_policy_round_trip_full_policy_state() -> Result<()> {
    let temp = tempdir()?;
    let database_path = temp.path().join("volt.sqlite3");

    command_for(&database_path)?
        .args([
            "users",
            "bootstrap-owner",
            "--username",
            "owner",
            "--display-name",
            "Owner",
            "--password-stdin",
        ])
        .write_stdin("secret-password\n")
        .assert()
        .success();

    let output = command_for(&database_path)?
        .args([
            "users",
            "create",
            "--username",
            "viewer",
            "--display-name",
            "Viewer",
            "--password-stdin",
        ])
        .write_stdin("secret-password\n")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let user_id = String::from_utf8(output)?
        .split_whitespace()
        .next()
        .expect("user id")
        .to_string();

    command_for(&database_path)?
        .args([
            "users",
            "set-policy",
            "--user-id",
            &user_id,
            "--remote-access-allowed",
            "false",
            "--playback-allowed",
            "true",
            "--download-allowed",
            "false",
            "--transcoding-allowed",
            "false",
            "--max-active-sessions",
            "unlimited",
        ])
        .assert()
        .success();

    let show_output = command_for(&database_path)?
        .args(["users", "show", "--user-id", &user_id])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let stdout = String::from_utf8(show_output)?;

    assert!(stdout.contains("username: viewer"));
    assert!(stdout.contains("remote_access_allowed: false"));
    assert!(stdout.contains("download_allowed: false"));
    assert!(stdout.contains("max_active_sessions: unlimited"));
    Ok(())
}

#[test]
fn set_password_revokes_existing_user_sessions() -> Result<()> {
    let temp = tempdir()?;
    let database_path = temp.path().join("volt.sqlite3");
    let app = App::new(test_config(database_path.clone()))?;
    let owner = app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let _ = owner;
    let user = app.create_user(volt_server_core::identity::model::CreateUserCommand {
        username: "viewer".to_string(),
        display_name: "Viewer".to_string(),
        password: "secret-password".to_string(),
        role: volt_model::identity::access::AssignableRole::User,
    })?;
    let payload = app.sign_in(SignInCommand {
        username: "viewer".to_string(),
        password: "secret-password".to_string(),
        device: volt_server_core::identity::model::DeviceRegistration {
            client_device_id: "cli-device".to_string(),
            name: "CLI".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;

    command_for(&database_path)?
        .args([
            "users",
            "set-password",
            "--user-id",
            &user.id.to_string(),
            "--password-stdin",
        ])
        .write_stdin("next-password\n")
        .assert()
        .success();

    assert!(
        app.authenticate_access_token(&payload.access_token, false)
            .is_err()
    );
    Ok(())
}

#[test]
fn last_enabled_admin_guardrails_are_enforced_in_cli_flows() -> Result<()> {
    let temp = tempdir()?;
    let database_path = temp.path().join("volt.sqlite3");

    let output = command_for(&database_path)?
        .args([
            "users",
            "bootstrap-owner",
            "--username",
            "owner",
            "--display-name",
            "Owner",
            "--password-stdin",
        ])
        .write_stdin("secret-password\n")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let owner_id = String::from_utf8(output)?
        .split_whitespace()
        .next()
        .expect("owner id")
        .to_string();

    command_for(&database_path)?
        .args([
            "users",
            "set-role",
            "--user-id",
            &owner_id,
            "--role",
            "user",
        ])
        .assert()
        .failure();

    command_for(&database_path)?
        .args([
            "users",
            "set-disabled",
            "--user-id",
            &owner_id,
            "--disabled",
            "true",
        ])
        .assert()
        .failure();

    Ok(())
}
