//! Backups end to end: make one, download it, move it to an empty server, restore it.

mod support;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::header::{AUTHORIZATION, CONTENT_DISPOSITION};
use axum::http::{Method, Request, StatusCode};
use serde_json::{Value, json};
use tempfile::tempdir;
use tower::ServiceExt;
use volt_model::identity::access::AssignableRole;
use volt_server_api::build_router;
use volt_server_core::backups::model::{BackupFrequency, BackupSettings, BackupTrigger};
use volt_server_core::backups::restore::apply_pending;
use volt_server_core::identity::model::{CreateUserCommand, DeviceRegistration, SignInCommand};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::{App, AppConfig};

const PASSWORD: &str = "secret-password";

fn config(root: &Path) -> AppConfig {
    AppConfig {
        database_path: root.join("volt.sqlite3"),
        search_data_dir: root.join("search-data"),
        playback_hls_root_dir: root.join("hls"),
        search_enabled: false,
        smg_base_url: None,
        ..AppConfig::default()
    }
}

struct Server {
    app: Arc<App>,
    router: Router,
    token: String,
    client: String,
    root: PathBuf,
}

impl Server {
    fn new(root: &Path, owner: &str) -> Result<Self> {
        let app = Arc::new(App::new(config(root))?);
        app.bootstrap_owner(owner, owner, PASSWORD)?;
        Ok(Self {
            router: router(&app),
            token: sign_in(&app, owner)?,
            client: support::approved_client_token(&app)?,
            app,
            root: root.to_path_buf(),
        })
    }

    async fn graphql(&self, token: &str, query: &str, variables: Value) -> Result<Value> {
        let response = self
            .router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/graphql")
                    .header("content-type", "application/json")
                    .header("X-Volt-Client", &self.client)
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::from(
                        json!({ "query": query, "variables": variables }).to_string(),
                    ))?,
            )
            .await?;
        let body = to_bytes(response.into_body(), 1024 * 1024).await?;
        Ok(serde_json::from_slice(&body)?)
    }

    async fn upload(&self, token: &str, contents: Vec<u8>) -> Result<(StatusCode, Value)> {
        let response = self
            .router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/volt/backups/upload")
                    .header("X-Volt-Client", &self.client)
                    .header(AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::from(contents))?,
            )
            .await?;
        let status = response.status();
        let body = to_bytes(response.into_body(), 64 * 1024).await?;
        Ok((status, serde_json::from_slice(&body)?))
    }

    async fn download(&self, file_name: &str) -> Result<Vec<u8>> {
        let answer = self
            .graphql(
                &self.token,
                "mutation($f: String!, $p: String!) { createBackupDownload(fileName: $f, password: $p) }",
                json!({ "f": file_name, "p": PASSWORD }),
            )
            .await?;
        let url = answer["data"]["createBackupDownload"]
            .as_str()
            .with_context(|| answer.to_string())?;
        let response = self
            .router
            .clone()
            .oneshot(
                Request::builder()
                    .uri(url)
                    .header("X-Volt-Client", &self.client)
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[CONTENT_DISPOSITION].to_str()?,
            format!("attachment; filename=\"{file_name}\"")
        );
        Ok(to_bytes(response.into_body(), usize::MAX).await?.to_vec())
    }

    fn make_backup(&self) -> Result<String> {
        Ok(self
            .app
            .create_backup_with_action(
                &self.app.system_action_context(),
                &self.app.system_actor(),
                None,
            )?
            .file_name)
    }

    fn stage(&self, file_name: &str) -> Result<()> {
        self.app.restore_backup_with_action(
            &self.app.system_action_context(),
            &self.app.system_actor(),
            file_name,
            None,
            None,
        )
    }

    /// Stops the server and returns its settings, ready to be started again.
    async fn stop(self) -> AppConfig {
        self.app.close_datastore().await;
        config(&self.root)
    }
}

fn router(app: &Arc<App>) -> Router {
    build_router(app.clone()).layer(MockConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4607))))
}

fn sign_in(app: &App, username: &str) -> Result<String> {
    Ok(app
        .sign_in(SignInCommand {
            username: username.to_string(),
            password: PASSWORD.to_string(),
            device: DeviceRegistration {
                client_device_id: format!("backup-{username}"),
                name: "Backup test".to_string(),
                platform: "web".to_string(),
            },
            request_is_remote: false,
        })?
        .access_token)
}

fn add_user(app: &App, username: &str, role: AssignableRole) -> Result<()> {
    app.create_user(CreateUserCommand {
        username: username.to_string(),
        display_name: username.to_string(),
        password: PASSWORD.to_string(),
        role,
    })?;
    Ok(())
}

fn write(path: PathBuf, contents: &[u8]) -> Result<()> {
    std::fs::create_dir_all(path.parent().context("parent")?)?;
    Ok(std::fs::write(path, contents)?)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_downloaded_backup_restores_into_an_empty_server() -> Result<()> {
    let home = tempdir()?;
    let old = Server::new(&home.path().join("old"), "alice")?;
    add_user(&old.app, "kid", AssignableRole::User)?;
    let media = home.path().join("Movies");
    std::fs::create_dir_all(&media)?;
    old.app.add_library_root(
        &old.app.system_actor(),
        AddLibraryRoot {
            name: "Family films".into(),
            path: media.to_string_lossy().into(),
            collection_type: Some("movies".into()),
        },
    )?;
    write(old.root.join("user-images/a/profile.png"), b"face")?;
    write(old.root.join("item-images/b/poster.png"), b"poster")?;
    write(old.root.join("artwork/c/poster.webp"), b"downloaded")?;
    write(old.root.join("artwork/.unfinished/poster.webp"), b"half")?;
    write(
        old.root.join("volt.volt-plugins/userdata/settings.xml"),
        b"add-on settings",
    )?;
    write(old.root.join("volt.volt-plugins/logs/kodi.log"), b"noise")?;
    write(old.root.join("remote-access/settings.json"), b"{}")?;
    write(old.root.join("remote-access/certificate.pem"), b"key")?;

    let backup = old.make_backup()?;
    let archive = old.download(&backup).await?;

    let new = Server::new(&home.path().join("new"), "bob")?;
    write(new.root.join("user-images/z/profile.png"), b"bob")?;
    write(new.root.join("search-data/index"), b"stale")?;
    let (status, uploaded) = new.upload(&new.token, archive).await?;
    assert_eq!(status, StatusCode::OK, "{uploaded}");
    let uploaded = uploaded["fileName"].as_str().context("name")?.to_string();
    assert!(uploaded.starts_with("uploaded-"));

    let restore =
        "mutation($f: String!, $p: String!) { restoreBackup(fileName: $f, password: $p) }";
    let refused = new
        .graphql(&new.token, restore, json!({ "f": uploaded, "p": "wrong" }))
        .await?;
    assert_eq!(
        refused["errors"][0]["message"],
        "That password is not right."
    );
    let accepted = new
        .graphql(&new.token, restore, json!({ "f": uploaded, "p": PASSWORD }))
        .await?;
    assert_eq!(accepted["data"]["restoreBackup"], true, "{accepted}");
    // The answer comes first, then the server is asked to restart.
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        new.app.restart_requested(),
    )
    .await?;
    // Until then the running server keeps its own data.
    assert!(sign_in(&new.app, "bob").is_ok());

    let client = new.client.clone();
    let root = new.root.clone();
    let config = new.stop().await;
    let restore = apply_pending(&config)?.context("a restore should be waiting")?;
    let app = Arc::new(App::new(config.clone())?);
    assert!(restore.commit()?.succeeded);

    sign_in(&app, "alice")?;
    sign_in(&app, "kid")?;
    assert!(sign_in(&app, "bob").is_err());
    assert_eq!(
        app.library_roots(&app.system_actor())?[0].name,
        "Family films"
    );
    let read = |path: &str| std::fs::read(root.join(path)).ok();
    assert_eq!(
        read("user-images/a/profile.png").as_deref(),
        Some(&b"face"[..])
    );
    assert_eq!(
        read("item-images/b/poster.png").as_deref(),
        Some(&b"poster"[..])
    );
    assert_eq!(
        read("artwork/c/poster.webp").as_deref(),
        Some(&b"downloaded"[..])
    );
    assert_eq!(
        read("volt.volt-plugins/userdata/settings.xml").as_deref(),
        Some(&b"add-on settings"[..])
    );
    assert_eq!(
        read("remote-access/settings.json").as_deref(),
        Some(&b"{}"[..])
    );
    for gone in [
        "remote-access/certificate.pem",
        "user-images/z/profile.png",
        "artwork/.unfinished/poster.webp",
        "volt.volt-plugins/logs/kodi.log",
        "search-data/index",
        "restore-pending/restore.json",
        "restore-previous/database.sqlite3",
    ] {
        assert!(!root.join(gone).exists(), "{gone} should be gone");
    }
    // The browser that asked is still let in, although the backup never knew it.
    assert!(app.authorized_client_for_token(&client)?.is_some());
    // The replaced server can be brought back.
    let backups = app.backups(&app.system_actor())?;
    assert!(backups.iter().any(|backup| {
        backup.manifest.as_ref().is_some_and(|manifest| {
            manifest.trigger == BackupTrigger::BeforeRestore && manifest.users == 1
        })
    }));
    assert!(apply_pending(&config)?.is_none());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_owner_can_take_backup_files_in_or_out() -> Result<()> {
    let home = tempdir()?;
    let server = Server::new(home.path(), "alice")?;
    add_user(&server.app, "helper", AssignableRole::Admin)?;
    add_user(&server.app, "kid", AssignableRole::User)?;
    let helper = sign_in(&server.app, "helper")?;
    let kid = sign_in(&server.app, "kid")?;
    let backup = server.make_backup()?;

    let list = "{ serverBackups { viewerIsOwner backups { fileName details { users } } } }";
    let seen = server.graphql(&helper, list, json!({})).await?;
    assert_eq!(seen["data"]["serverBackups"]["viewerIsOwner"], false);
    assert_eq!(
        seen["data"]["serverBackups"]["backups"][0]["details"]["users"],
        3
    );
    assert!(server.graphql(&kid, list, json!({})).await?["errors"].is_array());

    for mutation in ["createBackupDownload", "restoreBackup"] {
        let answer = server
            .graphql(
                &helper,
                &format!("mutation($f: String!, $p: String!) {{ {mutation}(fileName: $f, password: $p) }}"),
                json!({ "f": backup, "p": PASSWORD }),
            )
            .await?;
        assert!(answer["errors"].is_array(), "{mutation}: {answer}");
    }
    assert_eq!(
        server.upload(&helper, b"x".to_vec()).await?.0,
        StatusCode::FORBIDDEN
    );
    let elsewhere = BackupSettings {
        directory: Some(home.path().join("elsewhere").to_string_lossy().into()),
        ..BackupSettings::default()
    };
    let helper = server.app.authenticate_access_token(&helper, false)?;
    let action = server.app.system_action_context();
    assert!(
        server
            .app
            .save_backup_settings_with_action(&action, &helper, elsewhere)
            .is_err()
    );

    for name in ["../volt.sqlite3", "volt.sqlite3", "/etc/passwd", ""] {
        assert!(server.app.backup(&helper, name)?.is_none(), "{name}");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: PathBuf| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(home.path().join("backups")), 0o700);
        assert_eq!(mode(home.path().join("backups").join(backup)), 0o600);
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_backup_is_refused_and_changes_nothing() -> Result<()> {
    let home = tempdir()?;
    let server = Server::new(home.path(), "alice")?;
    let backup = server.make_backup()?;
    let good = server.download(&backup).await?;

    let mut flipped = good.clone();
    let middle = flipped.len() / 2;
    flipped[middle] ^= 0xff;
    let cut = good[..good.len() - 40].to_vec();
    for damaged in [flipped.clone(), cut, b"not a backup".to_vec(), Vec::new()] {
        let (status, answer) = server.upload(&server.token, damaged).await?;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    }
    let (_, answer) = server
        .upload(&server.token, b"not a backup".to_vec())
        .await?;
    assert_eq!(answer["message"], "This file is not a VOLT backup.");
    assert_eq!(server.app.backups(&server.app.system_actor())?.len(), 1);

    std::fs::write(home.path().join("backups").join(&backup), flipped)?;
    assert!(server.stage(&backup).is_err());
    let config = server.stop().await;
    assert!(apply_pending(&config)?.is_none());
    assert!(
        !std::fs::read_dir(home.path())?
            .flatten()
            .any(|entry| entry.file_name().to_string_lossy().contains("restore"))
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_restore_puts_the_previous_data_back() -> Result<()> {
    let home = tempdir()?;
    let server = Server::new(home.path(), "alice")?;
    let backup = server.make_backup()?;
    add_user(&server.app, "later", AssignableRole::User)?;
    write(home.path().join("user-images/a/new.png"), b"new")?;
    server.stage(&backup)?;
    let config = server.stop().await;

    let restore = apply_pending(&config)?.context("a restore should be waiting")?;
    assert!(!home.path().join("user-images/a/new.png").exists());
    // As if the restored database had been opened and then failed.
    std::fs::write(
        home.path().join("volt.sqlite3-wal"),
        b"from the restored copy",
    )?;
    restore.roll_back("it did not open")?;

    let app = App::new(config.clone())?;
    sign_in(&app, "later")?;
    assert!(home.path().join("user-images/a/new.png").exists());
    let result = app
        .backup_overview(&app.system_actor())?
        .last_restore
        .context("the failure should be shown")?;
    assert!(!result.succeeded);
    assert_eq!(result.message.as_deref(), Some("it did not open"));
    assert!(apply_pending(&config)?.is_none());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restore_cut_off_half_way_is_finished_at_the_next_start() -> Result<()> {
    let home = tempdir()?;
    let server = Server::new(home.path(), "alice")?;
    write(home.path().join("user-images/a/old.png"), b"old")?;
    let backup = server.make_backup()?;
    add_user(&server.app, "later", AssignableRole::User)?;
    server.stage(&backup)?;
    let config = server.stop().await;

    // Power was lost after the old database moved out and before the new one moved in.
    let previous = home.path().join("restore-previous");
    std::fs::create_dir_all(previous.join("files"))?;
    std::fs::rename(&config.database_path, previous.join("database.sqlite3"))?;
    drop(apply_pending(&config)?.context("a restore should be waiting")?);
    // And again after everything moved in, before the server could confirm it.
    let restore = apply_pending(&config)?.context("a restore should still be waiting")?;

    let app = App::new(config.clone())?;
    restore.commit()?;
    sign_in(&app, "alice")?;
    assert!(sign_in(&app, "later").is_err());
    assert!(home.path().join("user-images/a/old.png").exists());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_schedule_survives_a_restart_and_catches_up_on_a_missed_run() -> Result<()> {
    let home = tempdir()?;
    let server = Server::new(home.path(), "alice")?;
    let system = server.app.system_actor();
    let action = server.app.system_action_context();
    let settings = BackupSettings {
        frequency: BackupFrequency::Weekly,
        hour: 4,
        minute: 30,
        timezone: "Europe/London".into(),
        keep: 2,
        ..BackupSettings::default()
    };
    server
        .app
        .save_backup_settings_with_action(&action, &system, settings.clone())?;
    let due = server.app.backup_overview(&system)?.next_run_at_ms;
    assert!(due.is_some());
    let config = server.stop().await;

    let app = App::new(config.clone())?;
    let overview = app.backup_overview(&system)?;
    assert_eq!(overview.settings, settings);
    assert_eq!(overview.next_run_at_ms, due);

    // The server was off when a backup came due.
    let pool = app.datastore().sqlite_services().context("sqlite")?.pool();
    sqlx::query("UPDATE job_definitions SET next_run_at_ms = 1000 WHERE job_id = 'backups.create'")
        .execute(pool)
        .await?;
    app.close_datastore().await;
    let app = App::new(config)?;
    assert_eq!(app.backup_overview(&system)?.next_run_at_ms, Some(1000));

    app.jobs_service().scheduler_tick()?;
    let (_stop, stopped) = tokio::sync::watch::channel(false);
    app.jobs_service().dispatcher_tick(stopped)?;
    for _ in 0..100 {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        if !app.backup_overview(&system)?.running {
            break;
        }
    }
    let overview = app.backup_overview(&system)?;
    assert_eq!(overview.last_error, None);
    assert_eq!(
        overview.backups[0].manifest.as_ref().map(|m| m.trigger),
        Some(BackupTrigger::Scheduled)
    );
    assert!(overview.next_run_at_ms > Some(1000));
    Ok(())
}
