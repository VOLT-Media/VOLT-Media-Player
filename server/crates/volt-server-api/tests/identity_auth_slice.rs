use std::future::Future;
use std::sync::Arc;

use anyhow::{Context, Result};
use async_graphql::Request;
use tempfile::tempdir;
use volt_model::identity::access::AssignableRole;
use volt_server_api::build_schema;
use volt_server_api::context::RequestActor;
use volt_server_core::identity::model::{
    CreateUserCommand, GrantScopedEntitlementCommand, ScopedEntitlement,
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

fn test_schema_with_config(config: AppConfig) -> Result<(Arc<App>, volt_server_api::VoltSchema)> {
    let app = Arc::new(App::new(config)?);
    let schema = build_schema(app.clone());
    Ok((app, schema))
}

fn assert_datastore_engine(app: &App, expected_engine: DatastoreEngine) {
    assert_eq!(app.datastore().engine(), expected_engine);
}

fn request_with_actor(
    app: &Arc<App>,
    query: &str,
    actor: volt_server_core::authz::model::ActorContext,
) -> Request {
    let _ = app;
    Request::new(query).data(RequestActor { actor })
}

fn create_library_path(base: &std::path::Path, name: &str) -> Result<String> {
    let path = base.join("media").join(name);
    std::fs::create_dir_all(&path)?;
    Ok(path.canonicalize()?.to_string_lossy().into_owned())
}

#[tokio::test(flavor = "multi_thread")]
async fn viewer_is_null_unauthenticated_and_auth_providers_are_public() -> Result<()> {
    run_datastore_case(
        "volt_api_identity_public",
        "identity public auth",
        |config, expected_engine| async move {
            viewer_is_null_unauthenticated_and_auth_providers_are_public_case(
                config,
                expected_engine,
            )
            .await
        },
    )
    .await
}

async fn viewer_is_null_unauthenticated_and_auth_providers_are_public_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, schema) = test_schema_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);

    let response = schema
        .execute(Request::new(
            r#"
            query {
              viewer {
                id
              }
              authProviders
            }
            "#,
        ))
        .await;

    assert!(response.errors.is_empty());
    let json = response.data.into_json()?;
    assert!(json["viewer"].is_null());
    assert_eq!(json["authProviders"][0], "LOCAL_PASSWORD");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn bootstrap_owner_returns_refreshable_native_payload() -> Result<()> {
    run_datastore_case(
        "volt_api_identity_bootstrap",
        "identity bootstrap owner",
        |config, expected_engine| async move {
            bootstrap_owner_returns_refreshable_native_payload_case(config, expected_engine).await
        },
    )
    .await
}

async fn bootstrap_owner_returns_refreshable_native_payload_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, schema) = test_schema_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);

    let response = schema
        .execute(Request::new(
            r#"
            mutation {
              bootstrapOwner(input: {
                username: "owner",
                displayName: "Owner",
                password: "secret-password",
                device: { clientDeviceId: "native-1", name: "Native", platform: "flutter_macos" }
              }) {
                viewer {
                  username
                  role
                }
                session {
                  id
                  authentication
                }
                accessToken
                refreshToken
                accessTokenExpiresAtMs
              }
            }
            "#,
        ))
        .await;

    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let json = response.data.into_json()?;
    assert_eq!(json["bootstrapOwner"]["viewer"]["username"], "owner");
    assert_eq!(json["bootstrapOwner"]["viewer"]["role"], "ADMIN");
    assert_eq!(
        json["bootstrapOwner"]["session"]["authentication"],
        "LOCAL_PASSWORD"
    );
    assert!(
        json["bootstrapOwner"]["refreshToken"]
            .as_str()
            .is_some_and(|token| !token.is_empty())
    );
    assert!(json["bootstrapOwner"]["accessToken"].as_str().is_some());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn sign_in_returns_payload_and_authenticated_viewer_can_be_queried() -> Result<()> {
    run_datastore_case(
        "volt_api_identity_sign_in",
        "identity sign in",
        |config, expected_engine| async move {
            sign_in_returns_payload_and_authenticated_viewer_can_be_queried_case(
                config,
                expected_engine,
            )
            .await
        },
    )
    .await
}

async fn sign_in_returns_payload_and_authenticated_viewer_can_be_queried_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, schema) = test_schema_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    app.bootstrap_owner("owner", "Owner", "secret-password")?;

    let response = schema
        .execute(Request::new(
            r#"
            mutation {
              signIn(input: {
                username: "owner",
                password: "secret-password",
                device: { clientDeviceId: "web-1", name: "Web", platform: "web" }
              }) {
                viewer {
                  username
                  role
                  session {
                    id
                    authentication
                  }
                  access {
                    global
                  }
                }
                session {
                  id
                  authentication
                }
                accessToken
                refreshToken
                accessTokenExpiresAtMs
              }
            }
            "#,
        ))
        .await;

    assert!(response.errors.is_empty());
    let json = response.data.into_json()?;
    assert_eq!(json["signIn"]["viewer"]["username"], "owner");
    assert_eq!(json["signIn"]["viewer"]["role"], "ADMIN");
    assert_eq!(
        json["signIn"]["viewer"]["session"]["id"],
        json["signIn"]["session"]["id"]
    );
    assert_eq!(
        json["signIn"]["viewer"]["session"]["authentication"],
        "LOCAL_PASSWORD"
    );
    assert!(
        json["signIn"]["viewer"]["access"]["global"]
            .as_array()
            .unwrap()
            .iter()
            .any(|value| value == "LIBRARY_ADMIN")
    );

    let access_token = json["signIn"]["accessToken"]
        .as_str()
        .expect("access token")
        .to_string();
    let actor = app.authenticate_access_token(&access_token, false)?;
    let viewer_response = schema
        .execute(request_with_actor(
            &app,
            r#"
            query {
              viewer {
                username
                session {
                  id
                  authentication
                  deviceId
                }
                device {
                  id
                  name
                  platform
                }
                access {
                  global
                }
              }
              session {
                id
                authentication
              }
            }
            "#,
            actor,
        ))
        .await;

    assert!(viewer_response.errors.is_empty());
    let viewer_json = viewer_response.data.into_json()?;
    assert_eq!(viewer_json["viewer"]["username"], "owner");
    assert_eq!(
        viewer_json["viewer"]["session"]["id"],
        viewer_json["session"]["id"]
    );
    assert_eq!(
        viewer_json["viewer"]["session"]["authentication"],
        "LOCAL_PASSWORD"
    );
    assert_eq!(
        viewer_json["viewer"]["device"]["id"],
        viewer_json["viewer"]["session"]["deviceId"]
    );
    assert_eq!(viewer_json["viewer"]["device"]["name"], "Web");
    assert_eq!(viewer_json["viewer"]["device"]["platform"], "web");
    assert_eq!(viewer_json["session"]["authentication"], "LOCAL_PASSWORD");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn refresh_session_rotates_credentials_and_sign_out_revokes_current_session() -> Result<()> {
    run_datastore_case(
        "volt_api_identity_refresh_session",
        "identity refresh session",
        |config, expected_engine| async move {
            refresh_session_rotates_credentials_and_sign_out_revokes_current_session_case(
                config,
                expected_engine,
            )
            .await
        },
    )
    .await
}

async fn refresh_session_rotates_credentials_and_sign_out_revokes_current_session_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, schema) = test_schema_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    app.bootstrap_owner("owner", "Owner", "secret-password")?;

    let sign_in = schema
        .execute(Request::new(
            r#"
            mutation {
              signIn(input: {
                username: "owner",
                password: "secret-password",
                device: { clientDeviceId: "web-1", name: "Web", platform: "web" }
              }) {
                accessToken
                refreshToken
              }
            }
            "#,
        ))
        .await;
    assert!(sign_in.errors.is_empty());
    let sign_in_json = sign_in.data.into_json()?;
    let first_access = sign_in_json["signIn"]["accessToken"]
        .as_str()
        .unwrap()
        .to_string();
    let first_refresh = sign_in_json["signIn"]["refreshToken"]
        .as_str()
        .unwrap()
        .to_string();

    let refresh = schema
        .execute(Request::new(format!(
            r#"
            mutation {{
              refreshSession(input: {{ refreshToken: "{first_refresh}" }}) {{
                accessToken
                refreshToken
              }}
            }}
            "#
        )))
        .await;
    assert!(refresh.errors.is_empty());
    let refresh_json = refresh.data.into_json()?;
    let refreshed_access = refresh_json["refreshSession"]["accessToken"]
        .as_str()
        .unwrap()
        .to_string();
    let refreshed_refresh = refresh_json["refreshSession"]["refreshToken"]
        .as_str()
        .unwrap()
        .to_string();

    assert_ne!(refreshed_access, first_access);
    assert_ne!(refreshed_refresh, first_refresh);

    let actor = app.authenticate_access_token(&refreshed_access, false)?;
    let sign_out = schema
        .execute(request_with_actor(
            &app,
            r#"
            mutation {
              signOut
            }
            "#,
            actor,
        ))
        .await;
    assert!(sign_out.errors.is_empty());
    assert_eq!(sign_out.data.into_json()?["signOut"], true);
    assert!(
        app.authenticate_access_token(&refreshed_access, false)
            .is_err()
    );
    Ok(())
}

async fn run_datastore_case<F, Fut>(schema_prefix: &str, skip_label: &str, run: F) -> Result<()>
where
    F: Fn(AppConfig, DatastoreEngine) -> Fut + Copy,
    Fut: Future<Output = Result<()>>,
{
    let temp = tempdir()?;
    run(
        test_config(temp.path().join("volt.sqlite3")),
        DatastoreEngine::Sqlite,
    )
    .await?;

    run_postgres_case(schema_prefix, skip_label, run).await
}

async fn run_postgres_case<F, Fut>(schema_prefix: &str, skip_label: &str, run: F) -> Result<()>
where
    F: FnOnce(AppConfig, DatastoreEngine) -> Fut,
    Fut: Future<Output = Result<()>>,
{
    let Some(raw_url) = std::env::var("VOLT_TEST_POSTGRES_URL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    else {
        eprintln!("skipping PostgreSQL {skip_label} smoke; VOLT_TEST_POSTGRES_URL is not set");
        return Ok(());
    };

    let admin_pool = sqlx::PgPool::connect(&raw_url)
        .await
        .context("connect to postgres admin URL")?;
    let schema = format!("{schema_prefix}_{}", uuid::Uuid::now_v7().simple());

    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&admin_pool)
        .await
        .context("create postgres test schema")?;

    let result: Result<()> = async {
        let temp = tempdir()?;
        let mut config = test_config(temp.path().join("volt.sqlite3"));
        config.datastore_url = Some(postgres_url_with_search_path(&raw_url, &schema)?);
        run(config, DatastoreEngine::Postgres).await
    }
    .await;

    sqlx::query(sqlx::AssertSqlSafe(format!(
        "DROP SCHEMA IF EXISTS {schema} CASCADE"
    )))
    .execute(&admin_pool)
    .await
    .context("drop postgres test schema")?;

    result
}

fn postgres_url_with_search_path(raw_url: &str, schema: &str) -> Result<String> {
    let mut url = url::Url::parse(raw_url).context("parse postgres URL")?;
    url.query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    Ok(url.to_string())
}

#[tokio::test(flavor = "multi_thread")]
async fn library_queries_are_filtered_by_scoped_access_and_mutations_are_denied_without_manage()
-> Result<()> {
    run_datastore_case(
        "volt_api_identity_scoped_library",
        "identity scoped library access",
        |config, expected_engine| async move {
            library_queries_are_filtered_by_scoped_access_and_mutations_are_denied_without_manage_case(
                config,
                expected_engine,
            )
            .await
        },
    )
    .await
}

async fn library_queries_are_filtered_by_scoped_access_and_mutations_are_denied_without_manage_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let library_base = config
        .database_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .to_path_buf();
    let (app, schema) = test_schema_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let system_actor = app.system_actor();
    let movies_path = create_library_path(&library_base, "movies")?;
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

    let sign_in = schema
        .execute(Request::new(
            r#"
            mutation {
              signIn(input: {
                username: "viewer",
                password: "secret-password",
                device: { clientDeviceId: "web-1", name: "Web", platform: "web" }
              }) {
                accessToken
              }
            }
            "#,
        ))
        .await;
    assert!(sign_in.errors.is_empty());
    let access_token = sign_in.data.into_json()?["signIn"]["accessToken"]
        .as_str()
        .unwrap()
        .to_string();
    let actor = app.authenticate_access_token(&access_token, false)?;

    let denied_query = schema
        .execute(request_with_actor(
            &app,
            r#"
            query {
              libraryRoots {
                id
              }
            }
            "#,
            actor.clone(),
        ))
        .await;
    assert!(denied_query.errors.is_empty());
    assert_eq!(
        denied_query.data.into_json()?["libraryRoots"]
            .as_array()
            .unwrap()
            .len(),
        0
    );

    let denied_mutation = schema
        .execute(request_with_actor(
            &app,
            r#"
            mutation {
              addLibraryRoot(input: { name: "TV", path: "/srv/media/tv" }) {
                id
              }
            }
            "#,
            actor.clone(),
        ))
        .await;
    assert!(!denied_mutation.errors.is_empty());

    app.grant_scoped_entitlement(GrantScopedEntitlementCommand {
        user_id: user.id,
        resource_kind: volt_model::identity::access::ScopedResourceKind::Library,
        resource_id: root.id.to_string(),
        entitlement: ScopedEntitlement::Library(
            volt_model::identity::access::LibraryAction::Browse,
        ),
    })?;

    let actor = app.authenticate_access_token(&access_token, false)?;
    let allowed_query = schema
        .execute(request_with_actor(
            &app,
            r#"
            query {
              libraryRoots {
                id
                name
              }
            }
            "#,
            actor,
        ))
        .await;
    assert!(allowed_query.errors.is_empty());
    let allowed_json = allowed_query.data.into_json()?;
    assert_eq!(allowed_json["libraryRoots"][0]["name"], "Movies");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn users_queries_include_policy_and_user_lookup_requires_users_read() -> Result<()> {
    run_datastore_case(
        "volt_api_identity_user_policy",
        "identity user policy",
        |config, expected_engine| async move {
            users_queries_include_policy_and_user_lookup_requires_users_read_case(
                config,
                expected_engine,
            )
            .await
        },
    )
    .await
}

async fn users_queries_include_policy_and_user_lookup_requires_users_read_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, schema) = test_schema_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let owner = app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let owner_sign_in = app.sign_in(volt_server_core::identity::model::SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: volt_server_core::identity::model::DeviceRegistration {
            client_device_id: "web-owner".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let owner_actor = app.authenticate_access_token(&owner_sign_in.access_token, false)?;

    let viewer_user = app.create_user(CreateUserCommand {
        username: "viewer".to_string(),
        display_name: "Viewer".to_string(),
        password: "secret-password".to_string(),
        role: AssignableRole::User,
    })?;
    app.set_user_policy(
        &app.system_actor(),
        viewer_user.id,
        volt_model::identity::policy::UserPolicy {
            remote_access_allowed: false,
            playback_allowed: true,
            download_allowed: false,
            transcoding_allowed: false,
            max_active_sessions: Some(2),
        },
    )?;

    let response = schema
        .execute(request_with_actor(
            &app,
            &format!(
                r#"
                query {{
                  users {{
                    username
                    policy {{
                      remoteAccessAllowed
                      playbackAllowed
                      downloadAllowed
                      transcodingAllowed
                      maxActiveSessions
                    }}
                  }}
                  user(id: "{}") {{
                    username
                    role
                    policy {{
                      remoteAccessAllowed
                      maxActiveSessions
                    }}
                  }}
                }}
                "#,
                viewer_user.id
            ),
            owner_actor,
        ))
        .await;

    assert!(response.errors.is_empty());
    let json = response.data.into_json()?;
    assert_eq!(json["user"]["username"], "viewer");
    assert_eq!(json["user"]["policy"]["remoteAccessAllowed"], false);
    assert_eq!(json["user"]["policy"]["maxActiveSessions"], 2);
    assert!(
        json["users"]
            .as_array()
            .unwrap()
            .iter()
            .any(|user| user["username"] == "viewer")
    );

    let anonymous_denied = schema
        .execute(Request::new(format!(
            r#"
            query {{
              user(id: "{}") {{
                username
              }}
            }}
            "#,
            owner.id
        )))
        .await;
    assert!(!anonymous_denied.errors.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn change_my_password_rotates_current_credentials_and_revokes_other_sessions() -> Result<()> {
    run_datastore_case(
        "volt_api_identity_change_password",
        "identity change password",
        |config, expected_engine| async move {
            change_my_password_rotates_current_credentials_and_revokes_other_sessions_case(
                config,
                expected_engine,
            )
            .await
        },
    )
    .await
}

async fn change_my_password_rotates_current_credentials_and_revokes_other_sessions_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, schema) = test_schema_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    app.bootstrap_owner("owner", "Owner", "secret-password")?;

    let first = app.sign_in(volt_server_core::identity::model::SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: volt_server_core::identity::model::DeviceRegistration {
            client_device_id: "web-1".to_string(),
            name: "Web 1".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let second = app.sign_in(volt_server_core::identity::model::SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: volt_server_core::identity::model::DeviceRegistration {
            client_device_id: "web-2".to_string(),
            name: "Web 2".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let second_actor = app.authenticate_access_token(&second.access_token, false)?;

    let response = schema
        .execute(request_with_actor(
            &app,
            r#"
            mutation {
              changeMyPassword(input: {
                currentPassword: "secret-password",
                newPassword: "next-password"
              }) {
                accessToken
                refreshToken
                viewer {
                  username
                  policy {
                    remoteAccessAllowed
                  }
                }
              }
            }
            "#,
            second_actor,
        ))
        .await;

    assert!(response.errors.is_empty());
    let json = response.data.into_json()?;
    let rotated_access = json["changeMyPassword"]["accessToken"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(json["changeMyPassword"]["viewer"]["username"], "owner");
    assert!(
        app.authenticate_access_token(&rotated_access, false)
            .is_ok()
    );
    assert!(
        app.authenticate_access_token(&first.access_token, false)
            .is_err()
    );
    assert!(
        app.authenticate_access_token(&second.access_token, false)
            .is_err()
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn set_user_disabled_rejects_disabling_the_last_enabled_admin() -> Result<()> {
    run_datastore_case(
        "volt_api_identity_disable_user",
        "identity disable user",
        |config, expected_engine| async move {
            set_user_disabled_rejects_disabling_the_last_enabled_admin_case(config, expected_engine)
                .await
        },
    )
    .await
}

async fn set_user_disabled_rejects_disabling_the_last_enabled_admin_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, schema) = test_schema_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let owner = app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let sign_in = app.sign_in(volt_server_core::identity::model::SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: volt_server_core::identity::model::DeviceRegistration {
            client_device_id: "web-owner".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let owner_actor = app.authenticate_access_token(&sign_in.access_token, false)?;

    let response = schema
        .execute(request_with_actor(
            &app,
            &format!(
                r#"
                mutation {{
                  setUserDisabled(userId: "{}", disabled: true) {{
                    id
                  }}
                }}
                "#,
                owner.id
            ),
            owner_actor,
        ))
        .await;

    // The only enabled admin is the owner, so owner protection answers first.
    assert!(!response.errors.is_empty());
    let error = serde_json::to_value(&response.errors[0])?;
    assert_eq!(error["extensions"]["code"], "OWNER_PROTECTED");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn rotate_jwt_signing_key_requires_admin_and_invalidates_access_tokens() -> Result<()> {
    run_datastore_case(
        "volt_api_identity_rotate_jwt",
        "identity JWT rotation",
        |config, expected_engine| async move {
            rotate_jwt_signing_key_requires_admin_and_invalidates_access_tokens_case(
                config,
                expected_engine,
            )
            .await
        },
    )
    .await
}

async fn rotate_jwt_signing_key_requires_admin_and_invalidates_access_tokens_case(
    config: AppConfig,
    expected_engine: DatastoreEngine,
) -> Result<()> {
    let (app, schema) = test_schema_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    app.bootstrap_owner("owner", "Owner", "secret-password")?;
    let owner_sign_in = app.sign_in(volt_server_core::identity::model::SignInCommand {
        username: "owner".to_string(),
        password: "secret-password".to_string(),
        device: volt_server_core::identity::model::DeviceRegistration {
            client_device_id: "web-owner".to_string(),
            name: "Owner Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let owner_actor = app.authenticate_access_token(&owner_sign_in.access_token, false)?;

    let viewer = app.create_user(CreateUserCommand {
        username: "viewer".to_string(),
        display_name: "Viewer".to_string(),
        password: "secret-password".to_string(),
        role: AssignableRole::User,
    })?;
    let viewer_sign_in = app.sign_in(volt_server_core::identity::model::SignInCommand {
        username: "viewer".to_string(),
        password: "secret-password".to_string(),
        device: volt_server_core::identity::model::DeviceRegistration {
            client_device_id: "web-viewer".to_string(),
            name: "Viewer Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let viewer_actor = app.authenticate_access_token(&viewer_sign_in.access_token, false)?;

    let denied = schema
        .execute(request_with_actor(
            &app,
            r#"
            mutation {
              rotateJwtSigningKey
            }
            "#,
            viewer_actor,
        ))
        .await;
    assert!(!denied.errors.is_empty());

    let rotated = schema
        .execute(request_with_actor(
            &app,
            r#"
            mutation {
              rotateJwtSigningKey
            }
            "#,
            owner_actor,
        ))
        .await;
    assert!(rotated.errors.is_empty());
    assert_eq!(rotated.data.into_json()?["rotateJwtSigningKey"], true);

    assert!(
        app.authenticate_access_token(&owner_sign_in.access_token, false)
            .is_err()
    );
    assert!(
        app.authenticate_access_token(&viewer_sign_in.access_token, false)
            .is_err()
    );
    assert!(
        app.sign_in(volt_server_core::identity::model::SignInCommand {
            username: viewer.username,
            password: "secret-password".to_string(),
            device: volt_server_core::identity::model::DeviceRegistration {
                client_device_id: "web-viewer-next".to_string(),
                name: "Viewer Web Next".to_string(),
                platform: "web".to_string(),
            },
            request_is_remote: false,
        })
        .is_ok()
    );
    Ok(())
}
#[tokio::test(flavor = "multi_thread")]
async fn ownership_transfer_requires_current_owner_and_preserves_admin_access() -> Result<()> {
    use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};

    run_datastore_case("volt_api_transfer_owner", "ownership transfer", |config, engine| async move {
        let (app, schema) = test_schema_with_config(config)?;
        assert_datastore_engine(&app, engine);
        let owner = app.bootstrap_owner("owner", "Owner", "password-one")?;
        let admin = app.create_user(CreateUserCommand { username: "next".into(), display_name: "New owner".into(), password: "password-two".into(), role: AssignableRole::Admin })?;
        let viewer = app.create_user(CreateUserCommand { username: "viewer".into(), display_name: "Viewer".into(), password: "password-three".into(), role: AssignableRole::User })?;
        let login = |username:&str,password:&str| -> Result<_> {
            let payload=app.sign_in(SignInCommand {username:username.into(),password:password.into(),request_is_remote:false,
                device:DeviceRegistration {client_device_id:format!("browser-{username}"),name:"Test browser".into(),platform:"web".into()} })?;
            app.authenticate_access_token(&payload.access_token,false)
        };
        let owner_actor=login("owner","password-one")?;
        let admin_actor=login("next","password-two")?;
        let transfer=|actor,recipient,password:&str| request_with_actor(&app,
            &format!("mutation {{ transferOwnership(recipientId: \"{recipient}\", currentPassword: \"{password}\") }}"),actor);
        for request in [
            transfer(admin_actor.clone(),admin.id,"password-two"),
            transfer(owner_actor.clone(),admin.id,"incorrect"),
            transfer(owner_actor.clone(),viewer.id,"password-one"),
            transfer(owner_actor.clone(),owner.id,"password-one"),
        ] {
            assert!(!schema.execute(request).await.errors.is_empty());
            assert_eq!(app.owner_user_id()?,Some(owner.id));
        }
        let success=schema.execute(transfer(owner_actor.clone(),admin.id,"password-one")).await;
        assert!(success.errors.is_empty(),"{:?}",success.errors);
        assert_eq!(app.owner_user_id()?,Some(admin.id));
        assert!(login("owner","password-one")?.is_admin());
        assert!(app.set_user_disabled(&owner_actor,admin.id,true).is_err());
        assert!(app.set_user_role(&owner_actor,admin.id,AssignableRole::User).is_err());
        assert!(!schema.execute(transfer(owner_actor,owner.id,"password-one")).await.errors.is_empty());
        assert!(schema.execute(transfer(admin_actor,owner.id,"password-two")).await.errors.is_empty());
        assert_eq!(app.owner_user_id()?,Some(owner.id));
        Ok(())
    }).await
}
#[tokio::test(flavor = "multi_thread")]
async fn owner_rotation_revokes_existing_credentials_and_allows_new_sign_in() -> Result<()> {
    use volt_server_core::identity::model::{
        DeviceRegistration, RefreshSessionCommand, SignInCommand,
    };

    run_datastore_case(
        "volt_api_owner_rotation",
        "server credential rotation",
        |config, engine| async move {
            let (app, schema) = test_schema_with_config(config)?;
            assert_datastore_engine(&app, engine);
            app.bootstrap_owner("owner", "Owner", "secret-password")?;
            app.create_user(CreateUserCommand {
                username: "admin".into(),
                display_name: "Admin".into(),
                password: "secret-password".into(),
                role: AssignableRole::Admin,
            })?;
            let sign_in = |username: &str| {
                app.sign_in(SignInCommand {
                    username: username.into(),
                    password: "secret-password".into(),
                    request_is_remote: false,
                    device: DeviceRegistration {
                        client_device_id: format!("browser-{username}"),
                        name: "Test".into(),
                        platform: "web".into(),
                    },
                })
            };
            let owner = sign_in("owner")?;
            let admin = sign_in("admin")?;
            let owner_actor = app.authenticate_access_token(&owner.access_token, false)?;
            let admin_actor = app.authenticate_access_token(&admin.access_token, false)?;
            let previous_key = app
                .signing_key_status(&owner_actor)?
                .context("owner key fingerprint")?
                .0;
            assert!(app.signing_key_status(&admin_actor)?.is_none());
            let rotate = |actor, password: &str| {
                request_with_actor(
                    &app,
                    &format!(
                        "mutation {{ rotateServerCredentials(currentPassword: \"{password}\") }}"
                    ),
                    actor,
                )
            };
            assert!(
                !schema
                    .execute(rotate(admin_actor, "secret-password"))
                    .await
                    .errors
                    .is_empty()
            );
            assert!(
                !schema
                    .execute(rotate(owner_actor.clone(), "incorrect"))
                    .await
                    .errors
                    .is_empty()
            );
            assert_eq!(
                app.signing_key_status(&owner_actor)?
                    .context("unchanged fingerprint")?
                    .0,
                previous_key
            );
            let response = schema.execute(rotate(owner_actor, "secret-password")).await;
            assert!(response.errors.is_empty(), "{:?}", response.errors);
            for session in [owner, admin] {
                assert!(
                    app.authenticate_access_token(&session.access_token, false)
                        .is_err()
                );
                assert!(
                    app.refresh_session(RefreshSessionCommand {
                        refresh_token: session.refresh_token,
                        request_is_remote: false
                    })
                    .is_err()
                );
            }
            let fresh = sign_in("owner")?;
            let actor = app.authenticate_access_token(&fresh.access_token, false)?;
            assert_ne!(
                app.signing_key_status(&actor)?
                    .context("rotated fingerprint")?
                    .0,
                previous_key
            );
            Ok(())
        },
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn forced_reset_and_independent_viewing_rules() -> Result<()> {
    use volt_server_core::identity::{model::{SignInCommand,DeviceRegistration,RefreshSessionCommand},profile::{AgeGroup,PinChange,ViewingRule}};
    run_datastore_case("volt_api_account_policy", "account policy", |config, engine| async move {
        let (app, schema)=test_schema_with_config(config)?;
        assert_datastore_engine(&app, engine);
        app.bootstrap_owner("owner", "Owner", "owner-password")?;
        let user=app.create_user(CreateUserCommand {username:"viewer".into(),display_name:"Viewer".into(),password:"first-password".into(),role:AssignableRole::User})?;
        let command=|username:&str,password:&str| SignInCommand {username:username.into(),password:password.into(),device:DeviceRegistration{client_device_id:format!("web-{username}"),name:"Test".into(),platform:"web".into()},request_is_remote:false};
        let owner=app.sign_in(command("owner","owner-password"))?;
        let actor=app.authenticate_access_token(&owner.access_token,false)?;
        let old=app.sign_in(command("viewer","first-password"))?;
        let action=app.system_action_context();
        app.reset_password_with_action(&action,&actor,user.id,"temporary-password",true)?;
        assert!(app.authenticate_access_token(&old.access_token,false).is_err());
        assert!(app.refresh_session(RefreshSessionCommand{refresh_token:old.refresh_token,request_is_remote:false}).is_err());
        let err=app.sign_in(command("viewer","temporary-password")).unwrap_err();
        assert!(err.is::<volt_server_core::identity::service::PasswordChangeRequired>());
        assert!(app.complete_required_password_change(&action,"viewer","wrong","updated-password",None,false).is_err());
        assert!(app.complete_required_password_change(&action,"viewer","temporary-password","temporary-password",None,false).is_err());
        assert!(app.complete_required_password_change(&action,"viewer","temporary-password","updated-password",None,false)?);
        assert!(app.complete_required_password_change(&action,"viewer","temporary-password","another-password",None,false).is_err());
        assert!(app.sign_in(command("viewer","temporary-password")).is_err());
        app.sign_in(command("viewer","updated-password"))?;
        let query=format!("mutation {{setAccountProfile(input:{{userId:\"{}\",ageGroup:KID,maxUkAge:12,hideUnrated:false}}){{maxUkAge hideUnrated}}}}",user.id);
        let response=schema.execute(request_with_actor(&app,&query,actor.clone())).await;
        assert!(response.errors.is_empty(),"{:?}",response.errors);
        let rule=app.account_profile_settings(&actor,user.id)?.rule;
        assert!(rule.allows(None)); assert!(rule.allows(Some("12A"))); assert!(!rule.allows(Some("15")));
        app.set_account_profile_with_action(&action,&actor,user.id,AgeGroup::Kid,PinChange::Keep)?;
        assert_eq!(app.account_profile_settings(&actor,user.id)?.rule,rule);
        app.set_account_profile_with_action(&action,&actor,user.id,AgeGroup::OlderTeen,PinChange::Keep)?;
        assert_eq!(app.account_profile_settings(&actor,user.id)?.rule,ViewingRule::from(AgeGroup::OlderTeen));
        let only_rated=ViewingRule{maximum:None,hide_unrated:true};
        app.set_account_viewing_with_action(&action,&actor,user.id,AgeGroup::Adult,PinChange::Keep,Some(only_rated))?;
        assert!(!only_rated.allows(None)); assert!(only_rated.allows(Some("18")));
        Ok(())
    }).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_password_that_is_easy_to_guess_is_refused_wherever_it_is_set() -> Result<()> {
    run_datastore_case("volt_api_easy_passwords", "easy passwords", |config, engine| async move {
        easy_passwords_case(config, engine).await
    })
    .await
}

async fn easy_passwords_case(config: AppConfig, expected_engine: DatastoreEngine) -> Result<()> {
    use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};

    const DEVICE: &str = r#"{ clientDeviceId: "web-1", name: "Web", platform: "web" }"#;
    let (app, schema) = test_schema_with_config(config)?;
    assert_datastore_engine(&app, expected_engine);
    let refusals = async |mutation: String, actor| {
        let response = schema.execute(request_with_actor(&app, &mutation, actor)).await;
        let body = serde_json::to_value(&response)?;
        assert_eq!(body["errors"].as_array().map(Vec::len), Some(1), "{mutation}: {body}");
        anyhow::Ok(body["errors"][0]["extensions"]["code"].as_str().unwrap_or_default().to_string())
    };
    let anonymous = || volt_server_core::authz::model::ActorContext::anonymous(false);
    let set_up = |password: &str| {
        format!(r#"mutation {{ bootstrapOwner(input: {{ username: "owner", displayName: "Owner", password: "{password}", device: {DEVICE} }}) {{ accessToken }} }}"#)
    };
    assert_eq!(refusals(set_up("short"), anonymous()).await?, "PASSWORD_TOO_SHORT");
    assert_eq!(refusals(set_up("password"), anonymous()).await?, "PASSWORD_TOO_COMMON");
    assert!(app.owner_bootstrap_allowed()?, "the owner can try again");

    app.bootstrap_owner("owner", "Owner", "owner-password")?;
    let owner = app.sign_in(SignInCommand {
        username: "owner".to_string(),
        password: "owner-password".to_string(),
        device: DeviceRegistration {
            client_device_id: "web-1".to_string(),
            name: "Web".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    })?;
    let owner = app.authenticate_access_token(&owner.access_token, false)?;
    let viewer = app.create_user(CreateUserCommand {
        username: "viewer-olga".to_string(),
        display_name: "Olga".to_string(),
        password: "first-password".to_string(),
        role: AssignableRole::User,
    })?;
    app.reset_password_with_action(
        &app.system_action_context(),
        &owner,
        viewer.id,
        "temporary-password",
        true,
    )?;

    for (password, code) in [("short", "PASSWORD_TOO_SHORT"), ("Password1", "PASSWORD_TOO_COMMON")] {
        for mutation in [
            format!(r#"mutation {{ createUser(input: {{ username: "sam", displayName: "Sam", password: "{password}" }}) {{ id }} }}"#),
            format!(r#"mutation {{ setUserPassword(input: {{ userId: "{}", newPassword: "{password}" }}) }}"#, viewer.id),
            format!(r#"mutation {{ changeMyPassword(input: {{ currentPassword: "owner-password", newPassword: "{password}" }}) {{ accessToken }} }}"#),
            format!(r#"mutation {{ completeRequiredPasswordChange(username: "viewer-olga", currentPassword: "temporary-password", newPassword: "{password}") }}"#),
        ] {
            assert_eq!(refusals(mutation.clone(), owner.clone()).await?, code, "{mutation}");
        }
    }
    let own_name = format!(r#"mutation {{ setUserPassword(input: {{ userId: "{}", newPassword: "Viewer-Olga" }}) }}"#, viewer.id);
    assert_eq!(refusals(own_name, owner.clone()).await?, "PASSWORD_TOO_COMMON");
    assert_eq!(app.users(&owner)?.len(), 2, "no account came from a refused password");
    Ok(())
}
