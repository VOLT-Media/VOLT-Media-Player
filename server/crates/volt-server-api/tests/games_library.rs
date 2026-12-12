mod support;
use anyhow::Result;
use async_graphql::Request;
use axum::{
    body::{Body, to_bytes},
    extract::ConnectInfo,
    http::{Request as HttpRequest, StatusCode},
};
use std::{fs, net::SocketAddr, sync::Arc};
use tower::ServiceExt;
use volt_server_api::{build_router, build_schema, context::RequestActor};
use volt_server_core::{
    App, AppConfig,
    identity::model::{DeviceRegistration, SignInCommand},
    library::commands::AddLibraryRoot,
};

#[tokio::test(flavor = "multi_thread")]
async fn games_library_serves_only_indexed_roms_to_active_sessions() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let base = temp.path();
    let app = Arc::new(App::new(AppConfig {
        database_path: base.join("db.sqlite"),
        search_enabled: false,
        smg_base_url: None,
        search_data_dir: base.join("search"),
        playback_hls_root_dir: base.join("hls"),
        ..Default::default()
    })?);
    app.bootstrap_owner("owner", "Owner", "test-password")?;
    let token = app.sign_in(SignInCommand {
        username: "owner".into(),
        password: "test-password".into(),
        device: DeviceRegistration {
            client_device_id: "test".into(),
            name: "Test".into(),
            platform: "web".into(),
        },
        request_is_remote: false,
    })?;
    let actor = app.authenticate_access_token(&token.access_token, false)?;
    let root = base.join("Games");
    fs::create_dir_all(root.join("PlayStation"))?;
    fs::create_dir_all(root.join("bios"))?;
    fs::write(root.join("Quest (USA).nes"), b"NES\x1a")?;
    fs::write(root.join("PlayStation").join("Racer.zip"), b"PK\x03\x04")?;
    fs::write(root.join("bios").join("scph5501.bin"), b"BIOS")?;
    fs::write(root.join("notes.txt"), b"unlisted")?;
    let library = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Games".into(),
            path: root.to_string_lossy().into(),
            collection_type: Some("games".into()),
        },
    )?;
    assert_eq!(
        app.scan_library_root(&actor, library.id)?
            .discovered_sources,
        2
    );

    let schema = build_schema(app.clone());
    let query = "{ games { title system systemName romUrl biosUrl } }";
    let denied = schema
        .execute(Request::new(query).data(RequestActor {
            actor: app.anonymous_actor(false),
        }))
        .await;
    assert!(!denied.errors.is_empty());
    let reply = schema
        .execute(Request::new(query).data(RequestActor {
            actor: actor.clone(),
        }))
        .await;
    assert!(reply.errors.is_empty(), "{:?}", reply.errors);
    let data = reply.data.into_json()?;
    let games = data["games"].as_array().unwrap();
    assert_eq!(games.len(), 2);
    let nes = games.iter().find(|g| g["system"] == "nes").unwrap();
    assert_eq!(nes["title"], "Quest");
    assert!(nes["biosUrl"].is_null());
    let psx = games.iter().find(|g| g["system"] == "psx").unwrap();
    assert_eq!(psx["systemName"], "PlayStation");
    let bios = psx["biosUrl"].as_str().unwrap();

    let peer: SocketAddr = "127.0.0.1:4000".parse()?;
    let client = support::approved_client_token(&app)?;
    let request = |path: &str| {
        HttpRequest::builder()
            .uri(path)
            .header("X-Volt-Client", &client)
            .extension(ConnectInfo(peer))
            .body(Body::empty())
            .unwrap()
    };
    let router = build_router(app.clone());
    let url = nes["romUrl"].as_str().unwrap();
    let res = router.clone().oneshot(request(url)).await?;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(to_bytes(res.into_body(), 16).await?.as_ref(), b"NES\x1a");
    let res = router.clone().oneshot(request(bios)).await?;
    assert_eq!(to_bytes(res.into_body(), 16).await?.as_ref(), b"BIOS");
    let missing = format!("{}/notes.txt", url.rsplit_once('/').unwrap().0);
    assert_eq!(
        router.clone().oneshot(request(&missing)).await?.status(),
        StatusCode::NOT_FOUND
    );
    app.sign_out(&actor, None)?;
    assert_eq!(
        router.oneshot(request(url)).await?.status(),
        StatusCode::NOT_FOUND
    );
    Ok(())
}
