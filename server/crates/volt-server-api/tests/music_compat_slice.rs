//! Music as Jellyfin apps ask for it: artists, albums, songs, playback and reports.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{Method, Request, StatusCode, header};
use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};
use tower::ServiceExt;
use volt_server_api::build_router;
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::{App, AppConfig};

/// A one-second WAV with a RIFF INFO list, so titles come from tags as in real files.
fn song(path: &Path, tags: &[(&[u8; 4], &str)]) -> Result<()> {
    let mut info = b"INFO".to_vec();
    for (key, value) in tags {
        let mut text = value.as_bytes().to_vec();
        text.push(0);
        info.extend(*key);
        info.extend((text.len() as u32).to_le_bytes());
        info.extend(&text);
        if text.len() % 2 == 1 {
            info.push(0);
        }
    }
    let mut chunks = b"WAVEfmt ".to_vec();
    chunks.extend(16u32.to_le_bytes());
    chunks.extend(1u16.to_le_bytes());
    chunks.extend(1u16.to_le_bytes());
    chunks.extend(8000u32.to_le_bytes());
    chunks.extend(8000u32.to_le_bytes());
    chunks.extend(1u16.to_le_bytes());
    chunks.extend(8u16.to_le_bytes());
    chunks.extend(b"LIST");
    chunks.extend((info.len() as u32).to_le_bytes());
    chunks.extend(info);
    chunks.extend(b"data");
    chunks.extend(8000u32.to_le_bytes());
    chunks.resize(chunks.len() + 8000, 128);
    let mut file = b"RIFF".to_vec();
    file.extend((chunks.len() as u32).to_le_bytes());
    file.extend(chunks);
    fs::create_dir_all(path.parent().unwrap())?;
    Ok(fs::write(path, file)?)
}

struct Server {
    router: Router,
    token: String,
    library: String,
    _files: TempDir,
}
impl Server {
    fn new() -> Result<Self> {
        let files = tempdir()?;
        let app = Arc::new(App::new(AppConfig {
            database_path: files.path().join("volt.sqlite3"),
            search_data_dir: files.path().join("search-data"),
            ..AppConfig::default()
        })?);
        app.bootstrap_owner("owner", "Owner", "secret-password")?;
        let token = app
            .sign_in(SignInCommand {
                username: "owner".into(),
                password: "secret-password".into(),
                request_is_remote: false,
                device: DeviceRegistration {
                    client_device_id: "music-app".into(),
                    name: "Music app".into(),
                    platform: "test".into(),
                },
            })?
            .access_token;
        let actor = app.authenticate_access_token(&token, false)?;
        let music = files.path().join("Music");
        for (file, title, artist, album, genre, number) in [
            ("Ada/First/b.wav", "Beta", "Ada", "First", "Jazz", "2"),
            ("Ada/First/a.wav", "Alpha", "Ada", "First", "Jazz", "1"),
            ("Bo/Second/c.wav", "Gamma", "Bo", "Second", "Rock", "1"),
        ] {
            song(
                &music.join(file),
                &[
                    (b"INAM", title),
                    (b"IART", artist),
                    (b"IPRD", album),
                    (b"IGNR", genre),
                    (b"IPRT", number),
                ],
            )?;
        }
        fs::write(music.join("Ada/First/cover.png"), b"\x89PNG\r\n\x1a\n")?;
        fs::write(music.join("Ada/First/a.lrc"), "[00:01.50]First line")?;
        let library = app.add_library_root(
            &actor,
            AddLibraryRoot {
                name: "Music".into(),
                path: music.to_string_lossy().into(),
                collection_type: Some("music".into()),
            },
        )?;
        Ok(Self {
            router: build_router(app).layer(MockConnectInfo(std::net::SocketAddr::from((
                [127, 0, 0, 1],
                4000,
            )))),
            token,
            library: library.id.to_string(),
            _files: files,
        })
    }
    async fn send(
        &self,
        method: Method,
        path: &str,
        body: Value,
        range: Option<&str>,
    ) -> Result<(StatusCode, header::HeaderMap, Vec<u8>)> {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header("X-Emby-Token", &self.token)
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(range) = range {
            request = request.header(header::RANGE, range);
        }
        let response = self
            .router
            .clone()
            .oneshot(request.body(Body::from(body.to_string()))?)
            .await?;
        let (parts, body) = response.into_parts();
        Ok((
            parts.status,
            parts.headers,
            to_bytes(body, 1024 * 1024).await?.to_vec(),
        ))
    }
    async fn get(&self, path: &str) -> Result<Value> {
        let (status, _, body) = self.send(Method::GET, path, Value::Null, None).await?;
        assert_eq!(status, StatusCode::OK, "{path}");
        Ok(serde_json::from_slice(&body)?)
    }
    async fn names(&self, path: &str) -> Result<Vec<String>> {
        let value = self.get(path).await?;
        let items = value.as_array().or(value["Items"].as_array()).unwrap();
        Ok(items
            .iter()
            .map(|item| item["Name"].as_str().unwrap().to_owned())
            .collect())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_music_app_can_browse_play_and_report() -> Result<()> {
    let server = Server::new()?;
    let library = &server.library;

    let views = server.get("/UserViews").await?;
    assert_eq!(views["Items"][0]["CollectionType"], "music");
    let folder = server.get(&format!("/Items/{library}")).await?;
    assert_eq!(folder["CollectionType"], "music");
    assert_eq!(folder["RecursiveItemCount"], 3);

    assert_eq!(server.names("/Artists/AlbumArtists").await?, ["Ada", "Bo"]);
    let query = format!(
        "/Items?ParentId={library}&IncludeItemTypes=MusicAlbum&Recursive=true&SortBy=SortName&SortOrder=Descending"
    );
    assert_eq!(server.names(&query).await?, ["Second", "First"]);
    let latest = server
        .names(&format!("/Items/Latest?ParentId={library}"))
        .await?;
    assert_eq!(latest.len(), 2);

    let albums = server
        .get("/Items?includeItemTypes=MusicAlbum&recursive=true")
        .await?;
    let album = &albums["Items"][0];
    assert_eq!(album["Name"], "First");
    assert_eq!(album["AlbumArtist"], "Ada");
    assert_eq!(album["ChildCount"], 2);
    let album_id = album["Id"].as_str().unwrap();
    // Opening an album lists its songs in playing order.
    assert_eq!(
        server.names(&format!("/Items?ParentId={album_id}")).await?,
        ["Alpha", "Beta"]
    );
    let artist = album["AlbumArtists"][0]["Id"].as_str().unwrap();
    assert_eq!(
        server
            .names(&format!(
                "/Items?AlbumArtistIds={artist}&IncludeItemTypes=MusicAlbum&Recursive=true"
            ))
            .await?,
        ["First"]
    );
    assert_eq!(
        server.get(&format!("/Items/{artist}")).await?["Type"],
        "MusicArtist"
    );
    assert_eq!(
        server
            .names("/Items?IncludeItemTypes=Audio&Recursive=true&SearchTerm=gam")
            .await?,
        ["Gamma"]
    );
    assert_eq!(
        server
            .names("/Items?IncludeItemTypes=Audio&Recursive=true&Genres=Rock")
            .await?,
        ["Gamma"]
    );
    assert_eq!(
        server
            .names("/Items?IncludeItemTypes=Audio&Recursive=true&StartIndex=1&Limit=1")
            .await?,
        ["Beta"]
    );
    assert_eq!(server.names("/MusicGenres").await?, ["Jazz", "Rock"]);
    let counts = server.get("/Items/Counts").await?;
    assert_eq!(counts["SongCount"], 3);
    assert_eq!(counts["AlbumCount"], 2);

    let songs = server.get(&format!("/Items?ParentId={album_id}")).await?;
    let song = &songs["Items"][0];
    let id = song["Id"].as_str().unwrap();
    assert_eq!(song["Album"], "First");
    assert_eq!(song["IndexNumber"], 1);
    assert_eq!(song["RunTimeTicks"], 10_000_000);
    assert_eq!(server.names(&format!("/Items?Ids={id}")).await?, ["Alpha"]);

    let (status, _, body) = server
        .send(
            Method::POST,
            &format!("/Items/{id}/PlaybackInfo"),
            json!({}),
            None,
        )
        .await?;
    assert_eq!(status, StatusCode::OK);
    let info: Value = serde_json::from_slice(&body)?;
    assert_eq!(info["MediaSources"][0]["SupportsDirectPlay"], true);
    assert_eq!(info["MediaSources"][0]["MediaStreams"][0]["Type"], "Audio");
    for path in [
        format!("/Audio/{id}/universal?Container=mp3,wav"),
        format!("/Audio/{id}/stream.wav?static=true"),
        format!("/Items/{id}/Download"),
    ] {
        let (status, headers, body) = server
            .send(Method::GET, &path, Value::Null, Some("bytes=0-3"))
            .await?;
        assert_eq!(status, StatusCode::PARTIAL_CONTENT, "{path}");
        assert_eq!(headers[header::CONTENT_TYPE], "audio/wav");
        assert_eq!(body, b"RIFF");
    }
    let (status, _, body) = server
        .send(
            Method::GET,
            &format!("/Items/{album_id}/Images/Primary"),
            Value::Null,
            None,
        )
        .await?;
    assert_eq!(status, StatusCode::OK);
    assert!(body.starts_with(b"\x89PNG"));
    let lyrics = server.get(&format!("/Audio/{id}/Lyrics")).await?;
    assert_eq!(lyrics["Lyrics"][0]["Text"], "First line");
    let mix = server.names(&format!("/Items/{id}/InstantMix")).await?;
    assert_eq!(mix.len(), 3);
    assert_eq!(mix[0], "Alpha");
    assert_eq!(mix[1], "Beta");

    for report in ["", "/Progress", "/Stopped"] {
        let (status, ..) = server
            .send(
                Method::POST,
                &format!("/Sessions/Playing{report}"),
                json!({"ItemId": id, "PlaySessionId": info["PlaySessionId"], "PositionTicks": 5}),
                None,
            )
            .await?;
        assert_eq!(status, StatusCode::NO_CONTENT, "{report}");
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn music_needs_a_sign_in_and_leaves_other_requests_alone() -> Result<()> {
    let mut server = Server::new()?;
    // A film-only request never contains music, and unknown music is simply missing.
    assert!(
        server
            .names("/Items?IncludeItemTypes=Movie&Recursive=true")
            .await?
            .is_empty()
    );
    let unknown = "00000000000080008000000000000000";
    let (status, ..) = server
        .send(Method::GET, &format!("/Items/{unknown}"), Value::Null, None)
        .await?;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let songs = server
        .get("/Items?IncludeItemTypes=Audio&Recursive=true")
        .await?;
    let id = songs["Items"][0]["Id"].as_str().unwrap().to_owned();
    server.token = "wrong".into();
    for path in [
        format!("/Audio/{id}/stream"),
        format!("/Items/{id}"),
        "/Artists".to_owned(),
        "/Items?IncludeItemTypes=Audio&Recursive=true".to_owned(),
    ] {
        let (status, ..) = server.send(Method::GET, &path, Value::Null, None).await?;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{path}");
    }
    Ok(())
}
