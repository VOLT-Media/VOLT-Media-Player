mod support;
use anyhow::Result;
use axum::{
    body::{Body, to_bytes},
    extract::connect_info::MockConnectInfo,
    http::{Request, StatusCode},
};
use serde_json::json;
use std::{fs, net::SocketAddr, sync::Arc};
use tower::ServiceExt;
use volt_model::identity::access::{AssignableRole, LibraryAction, ScopedResourceKind};
use volt_server_core::{
    App, AppConfig,
    identity::{
        model::{
            CreateUserCommand, DeviceRegistration, GrantScopedEntitlementCommand,
            ScopedEntitlement, SignInCommand,
        },
        profile::{AgeGroup, PinChange},
    },
    library::commands::AddLibraryRoot,
    trailers::{TrailerCache, TrailerIdentity, TrailerManifest, TrailerSource},
};
#[tokio::test(flavor = "multi_thread")]
async fn local_cache_range_requests_and_current_profile_permissions() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut c = AppConfig::default();
    c.database_path = dir.path().join("volt.sqlite3");
    c.search_data_dir = dir.path().join("search");
    c.playback_hls_root_dir = dir.path().join("hls");
    c.smg_base_url = None;
    let app = Arc::new(App::new(c.clone())?);
    let owner = support::owner_access_token(&app, "owner")?;
    let admin = app.system_actor();
    let action = app.system_action_context();
    let client = support::approved_client_token(&app)?;
    let user = app.create_user(CreateUserCommand {
        username: "viewer".into(),
        display_name: "Viewer".into(),
        password: "test-password".into(),
        role: AssignableRole::User,
    })?;
    let media = dir.path().join("library");
    fs::create_dir(&media)?;
    let root = app.add_library_root(
        &admin,
        AddLibraryRoot {
            name: "Movies".into(),
            path: media.display().to_string(),
            collection_type: Some("movies".into()),
        },
    )?;
    for entitlement in [LibraryAction::Browse, LibraryAction::Play] {
        app.grant_scoped_entitlement(GrantScopedEntitlementCommand {
            user_id: user.id,
            resource_kind: ScopedResourceKind::Library,
            resource_id: root.id.to_string(),
            entitlement: ScopedEntitlement::Library(entitlement),
        })?;
    }
    let signed = app.sign_in(SignInCommand {
        username: "viewer".into(),
        password: "test-password".into(),
        device: DeviceRegistration {
            client_device_id: "viewer-device".into(),
            name: "Viewer".into(),
            platform: "web".into(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&signed.access_token, false)?;
    let id = uuid::Uuid::now_v7().to_string();
    let key = "a".repeat(64);
    let art = dir.path().join("artwork").join(&key);
    fs::create_dir_all(&art)?;
    fs::write(
        art.join("presentation.json"),
        serde_json::to_vec(
            &json!({"officialRating":"15","recommendationMetadata":{"imdb_id":"tt1234567"}}),
        )?,
    )?;
    let pool = app.datastore().sqlite_services().unwrap().pool().clone();
    sqlx::query("INSERT INTO movies(movie_id,library_root_id,title,poster_url,metadata_complete,created_at_ms,updated_at_ms) VALUES (?,?,?, ?,1,1,1)").bind(&id).bind(root.id.to_string()).bind("Test movie").bind(format!("/artwork/cache/{key}/poster.webp")).execute(&pool).await?;
    let item = format!("movie:{id}");
    let identity = TrailerIdentity {
        kind: "movie".into(),
        title: "Test movie".into(),
        language: "en".into(),
        imdb_id: Some("tt1234567".into()),
        tmdb_id: None,
        tvdb_id: None,
        candidates: vec![],
    };
    let cache = TrailerCache::new(&c);
    let directory = cache.key(&identity);
    fs::create_dir_all(&directory)?;
    let bytes = (0..=255u8).collect::<Vec<_>>();
    fs::write(directory.join("trailer.mp4"), &bytes)?;
    let manifest = TrailerManifest {
        source: TrailerSource {
            provider: "IMDb".into(),
            url: "https://www.imdb.com/video/vi12345/".into(),
            language: "en".into(),
        },
        title: "Test movie".into(),
        duration_seconds: 90.,
        bytes: 256,
    };
    fs::write(
        directory.join("complete.json"),
        serde_json::to_vec(&manifest)?,
    )?;
    let prepared = app.prepare_trailer(&actor, &item)?;
    assert_eq!(prepared.state, "READY");
    let url = prepared.stream_url.unwrap();
    assert_eq!(
        app.prepare_trailer(&actor, &item)?.stream_url.as_deref(),
        Some(url.as_str()),
        "readiness checks reuse the current per-session grant"
    );
    let ticket = url.split('/').nth(3).unwrap();
    assert_eq!(
        app.trailer_file(ticket, false)?,
        directory.join("trailer.mp4")
    );
    assert!(
        app.prepare_trailer(
            &volt_server_core::authz::model::ActorContext::anonymous(false),
            &item
        )
        .is_err()
    );
    let router = volt_server_api::build_router(app.clone())
        .layer(MockConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4000))));
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(&url)
                .header("x-volt-client", &client)
                .header("range", "bytes=80-99")
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(response.headers()["content-range"], "bytes 80-99/256");
    assert_eq!(
        &to_bytes(response.into_body(), 1024).await?[..],
        &bytes[80..100]
    );
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method("HEAD")
                .uri(&url)
                .header("x-volt-client", &client)
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.headers()["content-length"], "256");
    assert!(to_bytes(response.into_body(), 1024).await?.is_empty());
    let response = router
        .clone()
        .oneshot(Request::builder().uri(&url).body(Body::empty())?)
        .await?;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    app.set_account_profile_with_action(&action, &admin, user.id, AgeGroup::Kid, PinChange::Keep)?;
    assert!(app.trailer_file(ticket, false).is_err());
    assert!(app.prepare_trailer(&actor, &item).is_err());
    app.set_account_profile_with_action(
        &action,
        &admin,
        user.id,
        AgeGroup::Adult,
        PinChange::Set("1234".into()),
    )?;
    assert!(app.trailer_file(ticket, false).is_err());
    app.set_account_profile_with_action(
        &action,
        &admin,
        user.id,
        AgeGroup::Adult,
        PinChange::Remove,
    )?;
    assert!(app.trailer_file(ticket, false).is_ok());
    fs::write(
        art.join("presentation.json"),
        serde_json::to_vec(
            &json!({"officialRating":"15","recommendationMetadata":{"imdb_id":"tt7654321"}}),
        )?,
    )?;
    assert!(app.trailer_file(ticket, false).is_err());
    fs::write(
        art.join("presentation.json"),
        serde_json::to_vec(
            &json!({"officialRating":"15","recommendationMetadata":{"imdb_id":"tt1234567"}}),
        )?,
    )?;
    app.sign_out(&actor, Some(signed.session.id))?;
    assert!(app.trailer_file(ticket, false).is_err());
    let sessions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM playback_sessions")
        .fetch_one(&pool)
        .await?;
    assert_eq!(sessions, 0, "Trailers must not create movie watch sessions");
    drop(owner);
    Ok(())
}
