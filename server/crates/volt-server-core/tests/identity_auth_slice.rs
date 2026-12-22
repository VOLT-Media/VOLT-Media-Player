#[path = "support/datastore.rs"]
mod datastore;

use datastore::run_datastore_future;
use anyhow::{Context, Result};
use tempfile::tempdir;
use volt_model::common::time::TimestampMs;
use volt_model::identity::access::{AssignableRole, GlobalEntitlement, ScopedResourceKind};
use volt_model::identity::events::{
    JWT_SIGNING_KEY_ROTATED_TOPIC, PASSWORD_CHANGED_TOPIC, SESSION_STARTED_TOPIC,
    USER_BOOTSTRAPPED_TOPIC, USER_POLICY_UPDATED_TOPIC, USER_SESSIONS_REVOKED_TOPIC,
};
use volt_model::identity::policy::UserPolicy;
use volt_server_core::identity::model::{
    AdminGuardError, CreateUserCommand, DeviceRegistration, GrantScopedEntitlementCommand,
    IdentityAuthError, REFRESH_SESSION_MAX_LIFETIME_MS, RefreshSessionCommand, ScopedEntitlement, SignInCommand,
};
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::{App, AppConfig};

fn test_config(database_path: std::path::PathBuf) -> AppConfig {
    let mut config = AppConfig::default();
    let root = database_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."));
    config.search_data_dir = root.join("search-data");
    config.database_path = database_path;
    config
}

fn app_for_config(config: AppConfig, expected_engine: Option<DatastoreEngine>) -> Result<App> {
    let app = App::new(config)?;
    if let Some(expected_engine) = expected_engine {
        assert_eq!(app.datastore().engine(), expected_engine);
    }
    Ok(app)
}

fn run_postgres_case<F>(case: F) -> Result<()>
where
    F: FnOnce(AppConfig, &std::path::Path) -> Result<()>,
{
    let Some(raw_url) = std::env::var("VOLT_TEST_POSTGRES_URL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    else {
        eprintln!(
            "skipping PostgreSQL identity auth core smoke; VOLT_TEST_POSTGRES_URL is not set"
        );
        return Ok(());
    };

    let admin_pool = run_datastore_future({
        let raw_url = raw_url.clone();
        async move {
            sqlx::PgPool::connect(&raw_url)
                .await
                .context("connect to postgres admin URL")
        }
    })?;
    let schema = format!("volt_core_identity_auth_{}", uuid::Uuid::now_v7().simple());

    run_datastore_future({
        let admin_pool = admin_pool.clone();
        let schema = schema.clone();
        async move {
            sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
                .execute(&admin_pool)
                .await
                .context("create postgres test schema")?;
            Ok(())
        }
    })?;

    let result = (|| {
        let temp = tempdir()?;
        let mut config = test_config(temp.path().join("volt.sqlite3"));
        config.datastore_url = Some(postgres_url_with_search_path(&raw_url, &schema)?);
        case(config, temp.path())
    })();

    run_datastore_future({
        let schema = schema.clone();
        async move {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "DROP SCHEMA IF EXISTS {schema} CASCADE"
            )))
            .execute(&admin_pool)
            .await
            .context("drop postgres test schema")?;
            Ok(())
        }
    })?;

    result
}

fn event_topics(app: &App) -> Result<Vec<String>> {
    let event_log = app.datastore().event_log_store();
    run_datastore_future(async move { event_log.list_topics().await })
}

fn set_session_created_at(app: &App, session_id: impl ToString, created_at_ms: u64) -> Result<()> {
    set_session_time(app, "sessions set created_at_ms", session_id, created_at_ms)
}

fn expire_refresh_tokens(app: &App, session_id: impl ToString) -> Result<()> {
    set_session_time(app, "refresh_tokens set expires_at_ms", session_id, 1)
}

fn set_session_time(
    app: &App,
    column: &str,
    session_id: impl ToString,
    time_ms: u64,
) -> Result<()> {
    let column = column.to_string();
    let session_id = session_id.to_string();
    if let Some(sqlite) = app.datastore().sqlite_services() {
        let pool = sqlite.pool().clone();
        return run_datastore_future(async move {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "update {column} = ? where session_id = ?"
            )))
                .bind(i64::try_from(time_ms)?)
                .bind(session_id)
                .execute(&pool)
                .await?;
            Ok(())
        });
    }
    if let Some(postgres) = app.datastore().postgres_services() {
        let pool = postgres.pool().clone();
        return run_datastore_future(async move {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "update {column} = $1 where session_id = $2"
            )))
                .bind(i64::try_from(time_ms)?)
                .bind(session_id)
                .execute(&pool)
                .await?;
            Ok(())
        });
    }
    anyhow::bail!("no active datastore service");
}

fn sign_in_command(username: &str, password: &str, request_is_remote: bool) -> SignInCommand {
    SignInCommand {
        username: username.to_string(),
        password: password.to_string(),
        device: DeviceRegistration {
            client_device_id: "device-1".to_string(),
            name: "Living Room".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote,
    }
}

fn sign_in_command_for_device(
    username: &str,
    password: &str,
    request_is_remote: bool,
    client_device_id: &str,
) -> SignInCommand {
    SignInCommand {
        username: username.to_string(),
        password: password.to_string(),
        device: DeviceRegistration {
            client_device_id: client_device_id.to_string(),
            name: format!("Device {client_device_id}"),
            platform: "web".to_string(),
        },
        request_is_remote,
    }
}

fn create_library_path(base: &std::path::Path, name: &str) -> Result<String> {
    let path = base.join("media").join(name);
    std::fs::create_dir_all(&path)?;
    Ok(path.canonicalize()?.to_string_lossy().into_owned())
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}

#[test]
fn sign_in_creates_tokens_and_access_tokens_authenticate() -> Result<()> {
    let temp = tempdir()?;
    sign_in_creates_tokens_and_access_tokens_authenticate_case(
        test_config(temp.path().join("volt.sqlite3")),
        temp.path(),
        None,
    )
}

#[test]
fn sign_in_creates_tokens_and_access_tokens_authenticate_with_postgres_when_env_url_is_available()
-> Result<()> {
    run_postgres_case(|config, root| {
        sign_in_creates_tokens_and_access_tokens_authenticate_case(
            config,
            root,
            Some(DatastoreEngine::Postgres),
        )
    })
}

fn sign_in_creates_tokens_and_access_tokens_authenticate_case(
    config: AppConfig,
    _root: &std::path::Path,
    expected_engine: Option<DatastoreEngine>,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    let owner = app.bootstrap_owner("owner", "Owner", "secret-password")?;

    let payload = app.sign_in(sign_in_command("owner", "secret-password", false))?;
    let actor = app.authenticate_access_token(&payload.access_token, false)?;

    assert_eq!(payload.viewer.profile.id, owner.id);
    assert_eq!(payload.session.user_id, owner.id);
    assert_eq!(actor.user.as_ref().map(|user| user.id), Some(owner.id));
    assert!(actor.is_admin());
    assert!(
        actor
            .global_entitlements
            .contains(&GlobalEntitlement::LibraryAdmin)
    );
    Ok(())
}

#[test]
fn wrong_password_is_rejected() -> Result<()> {
    let temp = tempdir()?;
    wrong_password_is_rejected_case(
        test_config(temp.path().join("volt.sqlite3")),
        temp.path(),
        None,
    )
}

#[test]
fn wrong_password_is_rejected_with_postgres_when_env_url_is_available() -> Result<()> {
    run_postgres_case(|config, root| {
        wrong_password_is_rejected_case(config, root, Some(DatastoreEngine::Postgres))
    })
}

fn wrong_password_is_rejected_case(
    config: AppConfig,
    _root: &std::path::Path,
    expected_engine: Option<DatastoreEngine>,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;

    let error = app
        .sign_in(sign_in_command("owner", "wrong-password", false))
        .expect_err("sign-in should fail");

    assert!(error.to_string().contains("invalid username or password"));
    Ok(())
}

#[test]
fn password_change_invalidates_existing_access_tokens() -> Result<()> {
    let temp = tempdir()?;
    password_change_invalidates_existing_access_tokens_case(
        test_config(temp.path().join("volt.sqlite3")),
        temp.path(),
        None,
    )
}

#[test]
fn password_change_invalidates_existing_access_tokens_with_postgres_when_env_url_is_available()
-> Result<()> {
    run_postgres_case(|config, root| {
        password_change_invalidates_existing_access_tokens_case(
            config,
            root,
            Some(DatastoreEngine::Postgres),
        )
    })
}

fn password_change_invalidates_existing_access_tokens_case(
    config: AppConfig,
    _root: &std::path::Path,
    expected_engine: Option<DatastoreEngine>,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let authenticated = app.sign_in(sign_in_command("owner", "secret-password", false))?;
    let old_access_token = authenticated.access_token.clone();
    let actor = app.authenticate_access_token(&old_access_token, false)?;

    app.change_my_password(&actor, "secret-password", "next-password")?;

    assert!(
        app.authenticate_access_token(&old_access_token, false)
            .is_err()
    );
    assert!(
        app.sign_in(sign_in_command("owner", "secret-password", false))
            .is_err()
    );
    assert!(
        app.sign_in(sign_in_command("owner", "next-password", false))
            .is_ok()
    );
    Ok(())
}

#[test]
fn refresh_rotates_tokens_and_sign_out_revokes_the_session() -> Result<()> {
    let temp = tempdir()?;
    refresh_rotates_tokens_and_sign_out_revokes_the_session_case(
        test_config(temp.path().join("volt.sqlite3")),
        temp.path(),
        None,
    )
}

#[test]
fn refresh_rotates_tokens_and_sign_out_revokes_the_session_with_postgres_when_env_url_is_available()
-> Result<()> {
    run_postgres_case(|config, root| {
        refresh_rotates_tokens_and_sign_out_revokes_the_session_case(
            config,
            root,
            Some(DatastoreEngine::Postgres),
        )
    })
}

fn refresh_rotates_tokens_and_sign_out_revokes_the_session_case(
    config: AppConfig,
    _root: &std::path::Path,
    expected_engine: Option<DatastoreEngine>,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;

    let first = app.sign_in(sign_in_command("owner", "secret-password", false))?;
    let refreshed = app.refresh_session(RefreshSessionCommand {
        refresh_token: first.refresh_token.clone(),
        request_is_remote: false,
    })?;

    assert_ne!(refreshed.access_token, first.access_token);
    assert_ne!(refreshed.refresh_token, first.refresh_token);

    let actor = app.authenticate_access_token(&refreshed.access_token, false)?;
    assert!(app.sign_out(&actor, None)?);
    assert!(
        app.refresh_session(RefreshSessionCommand {
            refresh_token: refreshed.refresh_token,
            request_is_remote: false,
        })
        .is_err()
    );
    Ok(())
}

#[test]
fn refresh_session_rejects_sessions_past_the_absolute_lifetime_cap() -> Result<()> {
    let temp = tempdir()?;
    refresh_session_rejects_sessions_past_the_absolute_lifetime_cap_case(
        test_config(temp.path().join("volt.sqlite3")),
        temp.path(),
        None,
    )
}

#[test]
fn refresh_session_rejects_sessions_past_the_absolute_lifetime_cap_with_postgres_when_env_url_is_available()
-> Result<()> {
    run_postgres_case(|config, root| {
        refresh_session_rejects_sessions_past_the_absolute_lifetime_cap_case(
            config,
            root,
            Some(DatastoreEngine::Postgres),
        )
    })
}

fn refresh_session_rejects_sessions_past_the_absolute_lifetime_cap_case(
    config: AppConfig,
    _root: &std::path::Path,
    expected_engine: Option<DatastoreEngine>,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;

    let first = app.sign_in(sign_in_command("owner", "secret-password", false))?;
    let stale_created_at = TimestampMs::now()
        .0
        .saturating_sub(REFRESH_SESSION_MAX_LIFETIME_MS + 1);
    set_session_created_at(&app, first.session.id, stale_created_at)?;

    let error = app
        .refresh_session(RefreshSessionCommand {
            refresh_token: first.refresh_token,
            request_is_remote: false,
        })
        .expect_err("refresh should fail once the absolute lifetime is exhausted");

    assert!(
        error
            .to_string()
            .contains("session refresh window has expired")
    );
    Ok(())
}

#[test]
fn remote_access_policy_blocks_remote_sign_in() -> Result<()> {
    let temp = tempdir()?;
    remote_access_policy_blocks_remote_sign_in_case(
        test_config(temp.path().join("volt.sqlite3")),
        temp.path(),
        None,
    )
}

#[test]
fn remote_access_policy_blocks_remote_sign_in_with_postgres_when_env_url_is_available() -> Result<()>
{
    run_postgres_case(|config, root| {
        remote_access_policy_blocks_remote_sign_in_case(
            config,
            root,
            Some(DatastoreEngine::Postgres),
        )
    })
}

fn remote_access_policy_blocks_remote_sign_in_case(
    config: AppConfig,
    _root: &std::path::Path,
    expected_engine: Option<DatastoreEngine>,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    let user = app.create_user(CreateUserCommand {
        username: "remote-blocked".to_string(),
        display_name: "Remote Blocked".to_string(),
        password: "secret-password".to_string(),
        role: AssignableRole::User,
    })?;

    app.set_user_policy(
        &app.system_actor(),
        user.id,
        UserPolicy {
            remote_access_allowed: false,
            ..UserPolicy::default()
        },
    )?;

    let error = app
        .sign_in(sign_in_command("remote-blocked", "secret-password", true))
        .expect_err("remote sign-in should fail");
    assert!(error.to_string().contains("remote access is not allowed"));
    Ok(())
}

#[test]
fn device_limit_counts_only_other_devices_still_signed_in() -> Result<()> {
    let temp = tempdir()?;
    device_limit_case(
        test_config(temp.path().join("volt.sqlite3")),
        temp.path(),
        None,
    )
}

#[test]
fn device_limit_counts_only_other_devices_still_signed_in_with_postgres_when_env_url_is_available()
-> Result<()> {
    run_postgres_case(|config, root| {
        device_limit_case(
            config,
            root,
            Some(DatastoreEngine::Postgres),
        )
    })
}

fn device_limit_case(
    config: AppConfig,
    _root: &std::path::Path,
    expected_engine: Option<DatastoreEngine>,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let user = app.create_user(CreateUserCommand {
        username: "limited".to_string(),
        display_name: "Limited".to_string(),
        password: "secret-password".to_string(),
        role: AssignableRole::User,
    })?;

    let limit = |devices| {
        app.set_user_policy(
            &app.system_actor(),
            user.id,
            UserPolicy {
                max_active_sessions: devices,
                ..UserPolicy::default()
            },
        )
    };
    let sign_in = |device: &str| {
        app.sign_in(sign_in_command_for_device(
            "limited",
            "secret-password",
            false,
            device,
        ))
    };
    let limit_reached = |error: anyhow::Error| {
        error.downcast_ref::<IdentityAuthError>()
            == Some(&IdentityAuthError::MaxActiveSessionsExceeded)
    };
    let refresh = |refresh_token: &str| {
        app.refresh_session(RefreshSessionCommand {
            refresh_token: refresh_token.to_string(),
            request_is_remote: false,
        })
    };

    // Signing in again on the same device never uses up another place.
    limit(Some(1))?;
    sign_in("phone")?;
    let phone = sign_in("phone")?;
    assert!(limit_reached(sign_in("tablet").unwrap_err()));
    let phone = refresh(&phone.refresh_token)?;

    // Signing the phone out everywhere makes room.
    app.revoke_user_sessions(&app.system_actor(), user.id)?;
    assert!(refresh(&phone.refresh_token).is_err());
    let tablet = sign_in("tablet")?;

    // So does a sign-in that has run out without anybody signing out.
    expire_refresh_tokens(&app, tablet.session.id)?;
    sign_in("phone")?;
    app.revoke_user_sessions(&app.system_actor(), user.id)?;
    let tablet = sign_in("tablet")?;

    // Once the limit is lowered, the device used last stays and the other goes.
    limit(Some(2))?;
    std::thread::sleep(std::time::Duration::from_millis(5));
    let laptop = sign_in("laptop")?;
    limit(Some(1))?;
    assert!(limit_reached(refresh(&tablet.refresh_token).unwrap_err()));
    refresh(&laptop.refresh_token)?;

    limit(Some(0))?;
    assert!(limit_reached(sign_in("laptop").unwrap_err()));
    Ok(())
}

#[test]
fn scoped_library_grants_control_library_visibility() -> Result<()> {
    let temp = tempdir()?;
    scoped_library_grants_control_library_visibility_case(
        test_config(temp.path().join("volt.sqlite3")),
        temp.path(),
        None,
    )
}

#[test]
fn scoped_library_grants_control_library_visibility_with_postgres_when_env_url_is_available()
-> Result<()> {
    run_postgres_case(|config, root| {
        scoped_library_grants_control_library_visibility_case(
            config,
            root,
            Some(DatastoreEngine::Postgres),
        )
    })
}

fn scoped_library_grants_control_library_visibility_case(
    config: AppConfig,
    root_path: &std::path::Path,
    expected_engine: Option<DatastoreEngine>,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    let system_actor = app.system_actor();
    let movies_path = create_library_path(root_path, "movies")?;
    let root = app.add_library_root(
        &system_actor,
        volt_server_core::library::commands::AddLibraryRoot {
            name: "Movies".to_string(),
            path: movies_path,
            collection_type: None,
        },
    )?;
    let user = app.create_user(CreateUserCommand {
        username: "viewer".to_string(),
        display_name: "Viewer".to_string(),
        password: "secret-password".to_string(),
        role: AssignableRole::User,
    })?;

    let payload = app.sign_in(sign_in_command("viewer", "secret-password", false))?;
    let actor = app.authenticate_access_token(&payload.access_token, false)?;
    assert!(app.library_roots(&actor)?.is_empty());

    app.grant_scoped_entitlement(GrantScopedEntitlementCommand {
        user_id: user.id,
        resource_kind: ScopedResourceKind::Library,
        resource_id: root.id.to_string(),
        entitlement: ScopedEntitlement::Library(
            volt_model::identity::access::LibraryAction::Browse,
        ),
    })?;

    let actor = app.authenticate_access_token(&payload.access_token, false)?;
    let visible = app.library_roots(&actor)?;
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].id, root.id);
    Ok(())
}

#[test]
fn identity_events_are_written_to_event_log() -> Result<()> {
    let temp = tempdir()?;
    identity_events_are_written_to_event_log_case(
        test_config(temp.path().join("volt.sqlite3")),
        temp.path(),
        None,
    )
}

#[test]
fn identity_events_are_written_to_event_log_with_postgres_when_env_url_is_available() -> Result<()>
{
    run_postgres_case(|config, root| {
        identity_events_are_written_to_event_log_case(config, root, Some(DatastoreEngine::Postgres))
    })
}

fn identity_events_are_written_to_event_log_case(
    config: AppConfig,
    _root: &std::path::Path,
    expected_engine: Option<DatastoreEngine>,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;

    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    app.sign_in(sign_in_command("owner", "secret-password", false))?;

    let topics = event_topics(&app)?;

    assert!(topics.iter().any(|topic| topic == USER_BOOTSTRAPPED_TOPIC));
    assert!(topics.iter().any(|topic| topic == SESSION_STARTED_TOPIC));
    Ok(())
}

#[test]
fn set_user_policy_persists_and_emits_user_policy_updated_event() -> Result<()> {
    let temp = tempdir()?;
    set_user_policy_persists_and_emits_user_policy_updated_event_case(
        test_config(temp.path().join("volt.sqlite3")),
        temp.path(),
        None,
    )
}

#[test]
fn set_user_policy_persists_and_emits_user_policy_updated_event_with_postgres_when_env_url_is_available()
-> Result<()> {
    run_postgres_case(|config, root| {
        set_user_policy_persists_and_emits_user_policy_updated_event_case(
            config,
            root,
            Some(DatastoreEngine::Postgres),
        )
    })
}

fn set_user_policy_persists_and_emits_user_policy_updated_event_case(
    config: AppConfig,
    _root: &std::path::Path,
    expected_engine: Option<DatastoreEngine>,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    let system_actor = app.system_actor();
    let user = app.create_user(CreateUserCommand {
        username: "policy-user".to_string(),
        display_name: "Policy User".to_string(),
        password: "secret-password".to_string(),
        role: AssignableRole::User,
    })?;

    let updated = app.set_user_policy(
        &system_actor,
        user.id,
        UserPolicy {
            remote_access_allowed: false,
            playback_allowed: true,
            download_allowed: false,
            transcoding_allowed: false,
            max_active_sessions: Some(3),
        },
    )?;

    assert!(!updated.policy.remote_access_allowed);
    assert!(!updated.policy.download_allowed);
    assert_eq!(updated.policy.max_active_sessions, Some(3));

    let fetched = app
        .user(&system_actor, user.id)?
        .expect("user should exist after update");
    assert_eq!(fetched.policy, updated.policy);

    let topics = event_topics(&app)?;
    assert!(
        topics
            .iter()
            .any(|topic| topic == USER_POLICY_UPDATED_TOPIC)
    );
    Ok(())
}

#[test]
fn last_enabled_admin_cannot_be_disabled_or_demoted() -> Result<()> {
    let temp = tempdir()?;
    last_enabled_admin_cannot_be_disabled_or_demoted_case(
        test_config(temp.path().join("volt.sqlite3")),
        temp.path(),
        None,
    )
}

#[test]
fn last_enabled_admin_cannot_be_disabled_or_demoted_with_postgres_when_env_url_is_available()
-> Result<()> {
    run_postgres_case(|config, root| {
        last_enabled_admin_cannot_be_disabled_or_demoted_case(
            config,
            root,
            Some(DatastoreEngine::Postgres),
        )
    })
}

fn last_enabled_admin_cannot_be_disabled_or_demoted_case(
    config: AppConfig,
    _root: &std::path::Path,
    expected_engine: Option<DatastoreEngine>,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    let owner = app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let system_actor = app.system_actor();

    assert_eq!(app.owner_user_id()?, Some(owner.id));

    // The owner is the last enabled admin here too; owner protection wins.
    let disable_error = app
        .set_user_disabled(&system_actor, owner.id, true)
        .expect_err("disabling the owner should fail");
    assert_eq!(
        disable_error.downcast_ref::<AdminGuardError>(),
        Some(&AdminGuardError::OwnerProtected)
    );

    let demote_error = app
        .set_user_role(&system_actor, owner.id, AssignableRole::User)
        .expect_err("demoting the owner should fail");
    assert_eq!(
        demote_error.downcast_ref::<AdminGuardError>(),
        Some(&AdminGuardError::OwnerProtected)
    );
    Ok(())
}

#[test]
fn last_enabled_admin_guard_applies_when_the_owner_is_not_an_admin() -> Result<()> {
    let temp = tempdir()?;
    // Legacy data: the first account was created as a plain user, so the only
    // admin is a later account and the last-admin guard is what protects it.
    let app = app_for_config(test_config(temp.path().join("volt.sqlite3")), None)?;
    let first = app.create_user(CreateUserCommand {
        username: "first".to_string(),
        display_name: "First".to_string(),
        password: "secret-password".to_string(),
        role: AssignableRole::User,
    })?;
    let admin = app.create_user(CreateUserCommand {
        username: "admin".to_string(),
        display_name: "Admin".to_string(),
        password: "secret-password".to_string(),
        role: AssignableRole::Admin,
    })?;
    assert_eq!(app.owner_user_id()?, Some(first.id));
    let system_actor = app.system_actor();

    let disable_error = app
        .set_user_disabled(&system_actor, admin.id, true)
        .expect_err("disabling the last enabled admin should fail");
    assert_eq!(
        disable_error.downcast_ref::<AdminGuardError>(),
        Some(&AdminGuardError::LastAdmin)
    );
    let demote_error = app
        .set_user_role(&system_actor, admin.id, AssignableRole::User)
        .expect_err("demoting the last enabled admin should fail");
    assert_eq!(
        demote_error.downcast_ref::<AdminGuardError>(),
        Some(&AdminGuardError::LastAdmin)
    );

    // Promoting the owner back to admin is always allowed, and then the other
    // admin may be demoted.
    app.set_user_role(&system_actor, first.id, AssignableRole::Admin)?;
    let demoted = app.set_user_role(&system_actor, admin.id, AssignableRole::User)?;
    assert_eq!(demoted.profile.role, volt_model::identity::access::Role::User);
    Ok(())
}

#[test]
fn change_my_password_revokes_other_sessions_and_rotates_current_credentials() -> Result<()> {
    let temp = tempdir()?;
    change_my_password_revokes_other_sessions_and_rotates_current_credentials_case(
        test_config(temp.path().join("volt.sqlite3")),
        temp.path(),
        None,
    )
}

#[test]
fn change_my_password_revokes_other_sessions_and_rotates_current_credentials_with_postgres_when_env_url_is_available()
-> Result<()> {
    run_postgres_case(|config, root| {
        change_my_password_revokes_other_sessions_and_rotates_current_credentials_case(
            config,
            root,
            Some(DatastoreEngine::Postgres),
        )
    })
}

fn change_my_password_revokes_other_sessions_and_rotates_current_credentials_case(
    config: AppConfig,
    _root: &std::path::Path,
    expected_engine: Option<DatastoreEngine>,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    let owner = app.bootstrap_owner("owner", "Owner", "secret-password")?;

    let first = app.sign_in(sign_in_command_for_device(
        "owner",
        "secret-password",
        false,
        "web-1",
    ))?;
    let second = app.sign_in(sign_in_command_for_device(
        "owner",
        "secret-password",
        false,
        "web-2",
    ))?;
    let current_actor = app.authenticate_access_token(&second.access_token, false)?;

    let rotated = app.change_my_password(&current_actor, "secret-password", "next-password")?;
    let refreshed_actor = app.authenticate_access_token(&rotated.access_token, false)?;

    assert_eq!(refreshed_actor.user_id(), Some(owner.id));
    assert!(
        app.authenticate_access_token(&first.access_token, false)
            .is_err()
    );
    assert!(
        app.authenticate_access_token(&second.access_token, false)
            .is_err()
    );
    assert_ne!(rotated.access_token, second.access_token);
    assert_ne!(rotated.refresh_token, second.refresh_token);
    assert!(
        app.sign_in(sign_in_command("owner", "secret-password", false))
            .is_err()
    );
    assert!(
        app.sign_in(sign_in_command("owner", "next-password", false))
            .is_ok()
    );

    let first_session = app
        .find_session(first.session.id)?
        .expect("first session should still exist");
    let second_session = app
        .find_session(second.session.id)?
        .expect("current session should still exist");
    assert!(first_session.revoked);
    assert!(!second_session.revoked);

    let topics = event_topics(&app)?;
    assert!(topics.iter().any(|topic| topic == PASSWORD_CHANGED_TOPIC));
    assert!(
        topics
            .iter()
            .any(|topic| topic == USER_SESSIONS_REVOKED_TOPIC)
    );
    Ok(())
}

#[test]
fn max_active_sessions_does_not_block_existing_authenticated_requests() -> Result<()> {
    let temp = tempdir()?;
    max_active_sessions_does_not_block_existing_authenticated_requests_case(
        test_config(temp.path().join("volt.sqlite3")),
        temp.path(),
        None,
    )
}

#[test]
fn max_active_sessions_does_not_block_existing_authenticated_requests_with_postgres_when_env_url_is_available()
-> Result<()> {
    run_postgres_case(|config, root| {
        max_active_sessions_does_not_block_existing_authenticated_requests_case(
            config,
            root,
            Some(DatastoreEngine::Postgres),
        )
    })
}

fn max_active_sessions_does_not_block_existing_authenticated_requests_case(
    config: AppConfig,
    _root: &std::path::Path,
    expected_engine: Option<DatastoreEngine>,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    let system_actor = app.system_actor();
    // The owner can never be limited to zero sessions, so test with another account.
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let user = app.create_user(CreateUserCommand {
        username: "existing-session".to_string(),
        display_name: "Existing Session".to_string(),
        password: "secret-password".to_string(),
        role: AssignableRole::User,
    })?;

    let payload = app.sign_in(sign_in_command(
        "existing-session",
        "secret-password",
        false,
    ))?;
    app.set_user_policy(
        &system_actor,
        user.id,
        UserPolicy {
            remote_access_allowed: true,
            playback_allowed: true,
            download_allowed: true,
            transcoding_allowed: true,
            max_active_sessions: Some(0),
        },
    )?;

    let actor = app.authenticate_access_token(&payload.access_token, false)?;
    let sessions = app.sessions(&actor)?;
    assert_eq!(sessions.len(), 1);
    Ok(())
}

#[test]
fn rotating_jwt_signing_key_invalidates_existing_access_tokens() -> Result<()> {
    let temp = tempdir()?;
    rotating_jwt_signing_key_invalidates_existing_access_tokens_case(
        test_config(temp.path().join("volt.sqlite3")),
        temp.path(),
        None,
    )
}

#[test]
fn rotating_jwt_signing_key_invalidates_existing_access_tokens_with_postgres_when_env_url_is_available()
-> Result<()> {
    run_postgres_case(|config, root| {
        rotating_jwt_signing_key_invalidates_existing_access_tokens_case(
            config,
            root,
            Some(DatastoreEngine::Postgres),
        )
    })
}

fn rotating_jwt_signing_key_invalidates_existing_access_tokens_case(
    config: AppConfig,
    _root: &std::path::Path,
    expected_engine: Option<DatastoreEngine>,
) -> Result<()> {
    let app = app_for_config(config, expected_engine)?;
    let system_actor = app.system_actor();
    app.bootstrap_owner("owner", "Owner", "secret-password")?;

    let payload = app.sign_in(sign_in_command("owner", "secret-password", false))?;
    assert!(
        app.authenticate_access_token(&payload.access_token, false)
            .is_ok()
    );

    assert!(app.rotate_jwt_signing_key(&system_actor)?);
    assert!(
        app.authenticate_access_token(&payload.access_token, false)
            .is_err()
    );
    assert!(
        app.sign_in(sign_in_command("owner", "secret-password", false))
            .is_ok()
    );

    let topics = event_topics(&app)?;
    assert!(
        topics
            .iter()
            .any(|topic| topic == JWT_SIGNING_KEY_ROTATED_TOPIC)
    );
    Ok(())
}

#[test]
fn owner_authenticator_requires_confirmation_and_spends_each_code_once() -> Result<()> {
    use aws_lc_rs::hmac;
    use volt_server_core::audit::model::ActionContext;
    use volt_server_core::identity::service::authenticator::FactorError;
    let root=tempdir()?;
    let app=App::new(test_config(root.path().join("owner-mfa.sqlite3")))?;
    let password="a-long-fixture-password";
    app.bootstrap_owner("owner","Owner",password)?;
    let login=||sign_in_command("owner",password,false);
    let first=app.sign_in(login())?;
    let actor=app.authenticate_access_token(&first.access_token,false)?;
    assert!(app.begin_authenticator(&actor,"wrong-password").is_err());
    let setup=app.begin_authenticator(&actor,password)?;
    assert_eq!(setup.recovery_codes.len(),8);
    assert!(!app.authenticator_enabled(&actor)?);
    let other=app.sign_in(login())?;
    let seed=data_encoding::BASE32_NOPAD.decode(setup.secret.as_bytes())?;
    let key=hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY,&seed);
    let counter=TimestampMs::now().0 / 30_000;
    let mac=hmac::sign(&key,&counter.to_be_bytes());
    let offset=(mac.as_ref()[19]&15) as usize;
    let bytes:[u8;4]=mac.as_ref()[offset..offset+4].try_into()?;
    let token=format!("{:06}",(u32::from_be_bytes(bytes)&0x7fff_ffff)%1_000_000);
    let other_actor=app.authenticate_access_token(&other.access_token,false)?;
    assert!(app.confirm_authenticator(&other_actor,password,token.clone()).is_err());
    // Authenticator apps show the code in two halves.
    app.confirm_authenticator(&actor,password,format!("{} {}",&token[..3],&token[3..]))?;
    assert!(app.authenticator_enabled(&actor)?);
    assert!(app.authenticate_access_token(&other.access_token,false).is_err());
    let reason=app.sign_in(login()).expect_err("password alone must be refused");
    assert!(matches!(reason.downcast_ref::<FactorError>(),Some(FactorError::Required)));
    let context=ActionContext::system();
    let with_factor=|code:&str|app.sign_in_with_factors(&context,login(),None,Some(code));
    assert!(with_factor(&token).is_err());
    assert!(with_factor(&setup.recovery_codes[0]).is_ok());
    assert!(with_factor(&setup.recovery_codes[0]).is_err());
    assert!(with_factor(&setup.recovery_codes[2].to_lowercase().replace('-'," ")).is_ok());
    assert!(app.disable_authenticator(&actor,"incorrect",setup.recovery_codes[1].clone()).is_err());
    app.disable_authenticator(&actor,password,setup.recovery_codes[1].clone())?;
    assert!(!app.authenticator_enabled(&actor)?);
    assert!(app.sign_in(login()).is_ok());
    let second_setup=app.begin_authenticator(&actor,password)?;
    for _ in 0..4 {
        assert!(app.confirm_authenticator(&actor,password,"invalid".into()).is_err());
    }
    let failure=app.confirm_authenticator(&actor,password,"invalid".into()).expect_err("fifth failed verification must lock");
    assert!(matches!(failure.downcast_ref::<FactorError>(),Some(FactorError::RateLimited)));
    let locked=app.confirm_authenticator(&actor,password,second_setup.recovery_codes[0].clone()).expect_err("lock must persist");
    assert!(matches!(locked.downcast_ref::<FactorError>(),Some(FactorError::RateLimited)));
    // Only the server computer can remove it without a code.
    let owner=actor.user_id().expect("owner");
    assert!(app.reset_authenticator_with_action(&context,&actor,owner).is_err());
    assert!(app.reset_authenticator_with_action(&context,&app.system_actor(),owner)?);
    assert!(!app.reset_authenticator_with_action(&context,&app.system_actor(),owner)?);
    Ok(())
}
