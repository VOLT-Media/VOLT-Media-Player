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
async fn music_library_streams_only_indexed_assets_for_active_sessions() -> Result<()> {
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
    let root = base.join("Music");
    let album = root.join("Artist").join("Album");
    fs::create_dir_all(&album)?;
    // One second of unsigned mono PCM at 8 kHz with a real RIFF header.
    let mut wav = b"RIFF".to_vec();
    wav.extend(8036u32.to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(8000u32.to_le_bytes());
    wav.extend(8000u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(8u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(8000u32.to_le_bytes());
    wav.resize(8044, 128);
    fs::write(album.join("private.txt"), b"unlisted")?;
    let library = app.add_library_root(
        &actor,
        AddLibraryRoot {
            name: "Music".into(),
            path: root.to_string_lossy().into(),
            collection_type: Some("music".into()),
        },
    )?;
    assert!(app.music_albums(&actor)?.is_empty());
    fs::write(album.join("Track.wav"), &wav)?;
    let nested = root.join("Another artist").join("Singles");
    fs::create_dir_all(&nested)?;
    fs::write(nested.join("Single.OPUS"), b"OggS")?;
    assert_eq!(app.scan_library_root(&actor, library.id)?.discovered_sources, 2);
    let inventory = app.library_music_inventory(&actor, library.id)?;
    assert!(inventory.iter().flat_map(|a| &a.tracks).any(|t| t.title == "Single" && t.format == "OPUS"));
    let overview = app.viewer_overview(&actor)?;
    assert!(overview.iter().any(|viewer| viewer.username == "owner"
        && viewer.plays_last_30_days == 0
        && viewer.measured_watch_ms.is_none()));
    let schema = build_schema(app.clone());
    let query = "{ musicAlbums { title artist tracks { title durationMs streamUrl } } }";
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
    let albums = data["musicAlbums"].as_array().unwrap();
    assert_eq!(albums.len(), 2);
    let a = albums.iter().find(|album| album["title"] == "Album").unwrap();
    assert_eq!(a["artist"], "Artist");
    assert_eq!(a["title"], "Album");
    let t = &a["tracks"][0];
    assert_eq!(t["durationMs"], 1000);
    assert_eq!(t["title"], "Track");
    let url = t["streamUrl"].as_str().unwrap();
    let peer: SocketAddr = "127.0.0.1:4000".parse()?;
    let client = support::approved_client_token(&app)?;
    let request = |path: &str| {
        HttpRequest::builder()
            .uri(path)
            .header("X-Volt-Client", &client)
            .header("Range", "bytes=0-3")
            .extension(ConnectInfo(peer))
            .body(Body::empty())
            .unwrap()
    };
    let router = build_router(app.clone());
    let res = router.clone().oneshot(request(url)).await?;
    assert_eq!(res.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(to_bytes(res.into_body(), 8).await?.as_ref(), b"RIFF");
    let missing = format!("{}/private.txt", url.rsplit_once('/').unwrap().0);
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
