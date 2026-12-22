//! What people may see of each other and of the server, and what they find when they
//! search, on a server with real files.

#[path = "../../volt-server-core/tests/support/datastore.rs"]
mod datastore_runtime;
mod support;

use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{Method, Request, StatusCode};
use datastore_runtime::run_datastore_future;
use serde_json::{Value, json};
use tower::ServiceExt;
use volt_model::library::MediaSourceTechnicalDetails;
use volt_server_api::build_router;
use volt_server_core::identity::model::{DeviceRegistration, SignInCommand};
use volt_server_core::identity::profile::{AgeGroup, PinChange, ViewingRule};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::library::persistence::StoreLibraryRepository;
use volt_server_core::library::repository::LibraryRepository;
use volt_server_core::persistence::sql::runtime::StoreDatastore;
use volt_server_core::{App, AppConfig};

const RUNTIME_MS: u64 = 90_000;
const PASSWORD: &str = "secret-password";
const SEARCH: &str = "query($query: String!) { playerSearch(query: $query) { totalCount libraries { items { title } } } }";
const HOME: &str = "{ playerHome { continueWatching { title playableTitle playableRef } nextUp { playableRef } } }";
const VIEWING: &str = "{ viewingHistory }";
const STREAMING: &str = "{ operationsDashboard { streaming { activeDirectFileSessions activeHlsRemuxSessions activeHlsTranscodeSessions } } }";

fn datastore(app: &App) -> Result<StoreDatastore> {
    if let Some(sqlite) = app.datastore().sqlite_services() {
        return Ok(sqlite.datastore());
    }
    let postgres = app.datastore().postgres_services().context("no datastore")?;
    Ok(postgres.datastore())
}

/// Somebody who is signed in.
struct Person {
    id: String,
    token: String,
}

struct Server {
    app: Arc<App>,
    router: Router,
    client: String,
    owner: Person,
    video: PathBuf,
    root: PathBuf,
}

impl Server {
    fn start(config: AppConfig, root: &Path) -> Result<Self> {
        let app = Arc::new(App::new(config)?);
        let token = support::owner_access_token(&app, "owner-browser")?;
        let id = user_id(&app, &token)?;
        let client = support::approved_client_token(&app)?;
        let router = build_router(app.clone())
            .layer(MockConnectInfo(SocketAddr::from(([127, 0, 0, 1], 8096))));
        // A real film, so that the server can play it: ninety seconds of one colour.
        let video = root.join("video.mp4");
        let status = Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "color=navy:s=640x360:r=5:d=90"])
            .args(["-c:v", "libx264", "-profile:v", "baseline", "-preset", "ultrafast", "-y"])
            .arg(&video)
            .status()?;
        ensure!(status.success(), "ffmpeg could not make a video");
        Ok(Self { app, router, client, owner: Person { id, token }, video, root: root.to_owned() })
    }

    /// Adds a library with a copy of the video at each of `files`, and answers its id.
    fn add_library(&self, name: &str, kind: &str, files: &[&str]) -> Result<String> {
        let folder = self.root.join(name);
        for file in files {
            let path = folder.join(file);
            std::fs::create_dir_all(path.parent().context("folder")?)?;
            if file.ends_with(".srt") {
                std::fs::write(path, "1\n00:00:01,000 --> 00:00:02,000\nHello\n")?;
            } else {
                std::fs::copy(&self.video, path)?;
            }
        }
        let actor = self.app.authenticate_access_token(&self.owner.token, false)?;
        let library = self.app.add_library_root(
            &actor,
            AddLibraryRoot {
                name: name.to_string(),
                path: folder.display().to_string(),
                collection_type: Some(kind.to_string()),
            },
        )?;
        self.app.scan_library_root(&actor, library.id)?;
        let details: MediaSourceTechnicalDetails = serde_json::from_value(json!({
            "duration_ms": RUNTIME_MS, "container": "mp4", "video_codec": "h264",
            "video_profile": "Constrained Baseline", "video_level": "3.0", "video_bit_depth": 8,
            "width": 640, "height": 360, "bitrate_bps": 800_000,
            "audio_tracks": [], "subtitle_tracks": [], "attachment_tracks": [], "chapters": []
        }))?;
        for candidate in self.app.library_ingest_candidates(&actor, Some(library.id))? {
            StoreLibraryRepository::new(datastore(&self.app)?)
                .apply_probe_success(candidate.media_source.id, &details)?;
        }
        tokio::task::block_in_place(|| self.app.resolve_pending_library_metadata(&actor, 50))?;
        Ok(library.id.to_string())
    }

    /// Adds somebody without any special rights, who can watch `libraries`.
    async fn add_member(&self, name: &str, libraries: &[&str]) -> Result<Person> {
        self.ask(
            &self.owner,
            "mutation($input: CreateUserInput!) { createUser(input: $input) { id } }",
            json!({"input": {
                "username": name, "displayName": name, "password": PASSWORD,
                "libraryAccess": {"allLibraries": false, "libraryIds": libraries}
            }}),
        )
        .await?;
        self.sign_in(name, "browser")
    }

    fn sign_in(&self, name: &str, device: &str) -> Result<Person> {
        let session = self.app.sign_in(SignInCommand {
            username: name.to_string(),
            password: PASSWORD.to_string(),
            device: DeviceRegistration {
                client_device_id: format!("{name}-{device}"),
                name: "Browser".to_string(),
                platform: "web".to_string(),
            },
            request_is_remote: false,
        })?;
        Ok(Person { id: user_id(&self.app, &session.access_token)?, token: session.access_token })
    }

    async fn answer(&self, person: &Person, query: &str, variables: Value) -> Result<Value> {
        let request = Request::post("/graphql")
            .header("content-type", "application/json")
            .header("x-volt-client", &self.client)
            .header("authorization", format!("Bearer {}", person.token))
            .body(Body::from(json!({"query": query, "variables": variables}).to_string()))?;
        let response = self.router.clone().oneshot(request).await?;
        Ok(serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await?)?)
    }

    /// The only field of a query that has to succeed.
    async fn ask(&self, person: &Person, query: &str, variables: Value) -> Result<Value> {
        let answer = self.answer(person, query, variables).await?;
        ensure!(answer["errors"].is_null(), "{query}: {answer:#}");
        let data = answer["data"].as_object().context("no data")?;
        Ok(data.values().next().context("no field")?.clone())
    }

    /// The message of a query that has to fail.
    async fn refused(&self, person: &Person, query: &str, variables: Value) -> Result<String> {
        let answer = self.answer(person, query, variables).await?;
        let message = answer["errors"][0]["message"].as_str();
        Ok(message.with_context(|| format!("{answer:#}"))?.to_string())
    }

    /// A request as Jellyfin apps send it.
    async fn send(&self, person: &Person, method: Method, path: &str, body: Value) -> Result<(StatusCode, Value)> {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("x-emby-token", &person.token)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))?;
        let response = self.router.clone().oneshot(request).await?;
        let status = response.status();
        let body = to_bytes(response.into_body(), usize::MAX).await?;
        Ok((status, serde_json::from_slice(&body).unwrap_or_default()))
    }

    async fn get(&self, person: &Person, path: &str) -> Result<Value> {
        let (status, body) = self.send(person, Method::GET, path, Value::Null).await?;
        ensure!(status == StatusCode::OK, "{path}: {status}");
        Ok(body)
    }

    /// The names in a Jellyfin list, in order.
    async fn names(&self, person: &Person, path: &str) -> Result<Vec<String>> {
        let answer = self.get(person, path).await?;
        let items = answer["Items"].as_array().or(answer["SearchHints"].as_array());
        let items = items.with_context(|| format!("{path}: {answer:#}"))?;
        Ok(items.iter().filter_map(|item| item["Name"].as_str()).map(str::to_owned).collect())
    }

    /// The first column of the first row.
    async fn look_up(&self, sql: String) -> Result<String> {
        let datastore = datastore(&self.app)?;
        let missing = format!("nothing found by {sql}");
        let found: Option<String> = run_datastore_future(async move {
            let sql = sqlx::AssertSqlSafe(sql);
            Ok(match datastore {
                StoreDatastore::Sqlite { pool, .. } => sqlx::query_scalar(sql).fetch_optional(&pool).await?,
                StoreDatastore::Postgres { pool } => sqlx::query_scalar(sql).fetch_optional(&pool).await?,
            })
        })?;
        found.context(missing)
    }

    async fn execute(&self, sql: String) -> Result<()> {
        let datastore = datastore(&self.app)?;
        run_datastore_future(async move {
            let sql = sqlx::AssertSqlSafe(sql);
            match datastore {
                StoreDatastore::Sqlite { pool, .. } => drop(sqlx::query(sql).execute(&pool).await?),
                StoreDatastore::Postgres { pool } => drop(sqlx::query(sql).execute(&pool).await?),
            }
            Ok(())
        })
    }

    async fn film(&self, title: &str) -> Result<String> {
        self.look_up(format!("SELECT movie_id FROM movies WHERE title LIKE '{title}%'")).await
    }

    async fn episode(&self, series: &str, number: u32) -> Result<String> {
        self.look_up(format!(
            "SELECT episode_id FROM episodes WHERE episode_number = {number} AND series_id IN \
             (SELECT series_id FROM series WHERE title LIKE '{series}%')"
        ))
        .await
    }

    async fn start_playing(&self, person: &Person, playable: &str) -> Result<String> {
        let input = json!({"input": {"playableRef": playable, "playbackProfile": playback_profile()}});
        let started = self
            .ask(
                person,
                "mutation($input: StartPlaybackForPlayableInputType!) {
                    startPlaybackForPlayable(input: $input) { session { id } } }",
                input,
            )
            .await?;
        Ok(started["session"]["id"].as_str().context("no session")?.to_string())
    }

    async fn report(&self, person: &Person, session: &str, position_ms: u64) -> Result<()> {
        self.ask(
            person,
            "mutation($input: PlaybackProgressInputType!) { reportPlaybackProgress(input: $input) { id } }",
            json!({"input": {"playbackSessionId": session, "positionMs": position_ms, "isPaused": false}}),
        )
        .await
        .map(drop)
    }

    /// Who is watching, as the list, the overview and the dashboard say.
    async fn watching(&self) -> Result<(usize, u64, u64)> {
        let viewings = self.ask(&self.owner, VIEWING, json!({})).await?;
        let viewings = viewings.as_array().context("viewings")?;
        let listed = viewings.iter().filter(|viewing| viewing["active"] == true).count();
        let people = self.ask(&self.owner, "{ viewerOverview }", json!({})).await?;
        let people = people.as_array().context("people")?;
        let streams = people.iter().filter_map(|person| person["activeStreams"].as_u64()).sum();
        let dashboard = self.ask(&self.owner, STREAMING, json!({})).await?;
        let counts = dashboard["streaming"].as_object().context("streaming")?;
        Ok((listed, streams, counts.values().filter_map(Value::as_u64).sum()))
    }
}

fn user_id(app: &App, token: &str) -> Result<String> {
    let actor = app.authenticate_access_token(token, false)?;
    Ok(actor.user_id().context("no account")?.to_string())
}

fn playback_profile() -> Value {
    json!({
        "browserFamily": "chromium",
        "supportedDirectPlayContainers": ["mp4"],
        "supportedVideoCodecs": [{"codec": "h264", "profiles": ["constrained baseline", "high"], "maxLevel": "5.1"}],
        "supportedAudioCodecs": [{"codec": "aac", "maxChannels": 2}],
        "supportsTextSubtitles": true, "supportsImageSubtitles": false,
        "supportsHdr": false, "supportsDolbyVision": false, "supportsHlsFmp4": true
    })
}

fn now_ms() -> Result<u64> {
    Ok(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_millis() as u64)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_viewer_whose_player_went_quiet_is_no_longer_watching() -> Result<()> {
    support::run_datastore_case(|config, root, _| async move {
        let server = Server::start(config, &root)?;
        let films = server.add_library("Films", "movies", &["The Long Road (2001)/The Long Road (2001).mp4"])?;
        let robin = server.add_member("robin", &[&films]).await?;
        let film = format!("movie:{}", server.film("The Long").await?);
        let session = server.start_playing(&robin, &film).await?;
        server.report(&robin, &session, 20_000).await?;
        assert_eq!(server.watching().await?, (1, 1, 1));

        let quiet_for = |ms: u64| -> Result<String> {
            Ok(format!("UPDATE playback_sessions SET last_heartbeat_at_ms = {}", now_ms()? - ms))
        };
        // Browsers slow a hidden tab down to one report a minute.
        server.execute(quiet_for(62_000)?).await?;
        assert_eq!(server.watching().await?, (1, 1, 1));
        server.execute(quiet_for(80_000)?).await?;
        assert_eq!(server.watching().await?, (0, 0, 0));
        // Their own history says the same.
        let history = server
            .ask(&server.owner, "query($user: String!) { viewerHistory(userId: $user) }", json!({"user": robin.id}))
            .await?;
        assert_eq!(history["sessions"][0]["active"], false, "{history:#}");

        // The session is still there, and coming back makes them a viewer again.
        let own = server.ask(&robin, "{ activePlaybackSessions { session { id } } }", json!({})).await?;
        assert_eq!(own, json!([{"session": {"id": session}}]));
        server.report(&robin, &session, 25_000).await?;
        assert_eq!(server.watching().await?, (1, 1, 1));
        Ok(())
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn searches_ignore_accents_capitals_and_apostrophes() -> Result<()> {
    support::run_datastore_case(|config, root, _| async move {
        let server = Server::start(config, &root)?;
        server.add_library(
            "Films",
            "movies",
            &[
                "Amélie (2001)/Amélie (2001).mp4",
                "Ocean’s Eleven (2001)/Ocean’s Eleven (2001).mp4",
                "Paper Boats (2001)/Paper Boats (2001).mp4",
            ],
        )?;
        let owner = &server.owner;
        for (typed, title) in [
            ("amelie", "Amélie"),
            ("AMÉLIE", "Amélie"),
            ("Ame%CC%81lie", "Amélie"),
            ("oceans eleven", "Ocean’s Eleven"),
            ("ocean's", "Ocean’s Eleven"),
            ("OCEAN’S", "Ocean’s Eleven"),
            ("paper", "Paper Boats"),
        ] {
            let in_words = typed.replace("%CC%81", "\u{301}");
            let found = server.ask(owner, SEARCH, json!({"query": in_words})).await?;
            assert_eq!(found["totalCount"], 1, "{typed}: {found:#}");
            assert_eq!(found["libraries"][0]["items"][0]["title"], title, "{typed}");
            let admin = server
                .ask(
                    owner,
                    "query($s: String) { adminTitles(input: {search: $s}) { total items { title } } }",
                    json!({"s": in_words}),
                )
                .await?;
            assert_eq!(admin, json!({"total": 1, "items": [{"title": title}]}), "{typed}");
            let in_address = typed.replace(' ', "%20").replace('é', "%C3%A9").replace('É', "%C3%89").replace('’', "%E2%80%99");
            for path in [
                format!("/Items?recursive=true&includeItemTypes=Movie&searchTerm={in_address}"),
                format!("/Search/Hints?includeItemTypes=Movie&searchTerm={in_address}"),
            ] {
                assert_eq!(server.names(owner, &path).await?, [title], "{path}");
            }
        }
        // A search without a letter or number finds nothing, rather than everything.
        for typed in ["'", "’ '"] {
            let found = server.ask(owner, SEARCH, json!({"query": typed})).await?;
            assert_eq!(found["totalCount"], 0, "{typed}: {found:#}");
        }
        for path in ["/Items?recursive=true&includeItemTypes=Movie&searchTerm='", "/Search/Hints?searchTerm='"] {
            assert_eq!(server.names(owner, path).await?, [""; 0], "{path}");
        }
        // The admin list goes on in pages.
        let page = server
            .ask(owner, "{ adminTitles(input: {search: \"E\", limit: 1, offset: 1}) { total items { title } } }", json!({}))
            .await?;
        assert_eq!(page, json!({"total": 3, "items": [{"title": "Ocean’s Eleven"}]}));
        Ok(())
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_library_managers_see_where_files_are() -> Result<()> {
    support::run_datastore_case(|config, root, _| async move {
        let server = Server::start(config, &root)?;
        let name = "The Long Road (2001)";
        let films = server.add_library("Films", "movies", &[&format!("{name}/{name}.mp4")])?;
        let robin = server.add_member("robin", &[&films]).await?;
        let owner = &server.owner;
        let folder = root.join("Films").display().to_string();
        let film = server.film("The Long").await?;
        let source = server.look_up("SELECT media_source_id FROM media_sources".to_string()).await?;
        let signature = server.look_up("SELECT source_signature_value FROM media_sources".to_string()).await?;
        let size = std::fs::metadata(&server.video)?.len();
        // What reading files leaves behind when it goes wrong.
        server
            .execute(format!(
                "UPDATE media_sources SET probe_error = 'ffprobe: {folder}/{name}: Invalid data'"
            ))
            .await?;
        server
            .execute(format!(
                "INSERT INTO subtitle_artifacts (media_source_id, stream_index, source_revision, subtitle_source_path, \
                 delivery_kind, status, failure_summary, updated_at_ms, failed_at_ms) \
                 VALUES ('{source}', 2, '{signature}', '{folder}/a.srt', 'external_text', 'failed', '{folder}/a.srt: Invalid data', 1, 1)"
            ))
            .await?;

        let details = "id path relativePath displayName fileSizeBytes sourceSignatureValue probeError";
        let subtitles = "query($id: String!) { subtitles(itemId: $id) { status failureSummary } }";
        let candidates = format!("{{ libraryIngestCandidates {{ nodes {{ mediaSource {{ {details} }} }} }} }}");
        let movie = format!("query($id: String!) {{ movie(id: $id) {{ id mediaSources {{ {details} }} }} }}");
        let of_film = json!({"id": film});

        // The owner sees all of it.
        let roots = server.ask(owner, "{ libraryRoots { id path } }", json!({})).await?;
        assert_eq!(roots, json!([{"id": films, "path": folder}]));
        for (query, variables, place) in [
            (&candidates, json!({}), "/nodes/0/mediaSource"),
            (&movie, of_film.clone(), "/mediaSources/0"),
        ] {
            let answer = server.ask(owner, query, variables).await?;
            let file = answer.pointer(place).context("no file")?;
            assert_eq!(file["path"], json!(format!("{folder}/{name}/{name}.mp4")), "{answer:#}");
            assert_eq!(file["relativePath"], json!(format!("{name}/{name}.mp4")));
            assert_eq!(file["fileSizeBytes"], json!(size));
            assert_eq!(file["sourceSignatureValue"], json!(signature));
            assert!(file["probeError"].as_str().context("error")?.contains(&folder));
        }
        let failed = server.ask(owner, subtitles, of_film.clone()).await?;
        assert!(failed[0]["failureSummary"].as_str().context("summary")?.contains(&folder), "{failed:#}");

        // Members see the library and its titles, without any of that.
        let roots = server.ask(&robin, "{ libraryRoots { id path } }", json!({})).await?;
        assert_eq!(roots, json!([{"id": films, "path": ""}]));
        let answer = server.ask(&robin, &movie, of_film.clone()).await?;
        let file = &answer["mediaSources"][0];
        assert_eq!(answer["id"], json!(film), "{answer:#}");
        assert_eq!(file["displayName"], json!(name), "{answer:#}");
        assert_eq!(file["probeError"], Value::Null);
        assert_eq!(file["fileSizeBytes"], 0);
        assert!(!answer.to_string().contains(&signature), "{answer:#}");
        let failed = server.ask(&robin, subtitles, of_film.clone()).await?;
        assert_eq!(failed, json!([{"status": "FAILED", "failureSummary": null}]));

        // Nothing that a member's app can ask for holds the folder, the size or the signature.
        let guid = film.replace('-', "");
        let mut answers = vec![
            server.answer(&robin, &candidates, json!({})).await?.to_string(),
            answer.to_string(),
        ];
        let paths = [
            format!("/Items/{guid}"),
            format!("/Users/{}/Items/{guid}", robin.id.replace('-', "")),
            "/Items?recursive=true&fields=Path,MediaSources,MediaStreams".to_string(),
            "/UserViews".to_string(),
            "/Library/MediaFolders".to_string(),
            "/Library/VirtualFolders".to_string(),
            "/Library/PhysicalPaths".to_string(),
            format!("/Items/{guid}/PlaybackInfo"),
            format!("/Items/{guid}/Ancestors"),
            "/Search/Hints?searchTerm=long".to_string(),
            "/System/Info".to_string(),
            "/Sessions".to_string(),
        ];
        for path in &paths {
            let (_, answer) = server.send(&robin, Method::GET, path, Value::Null).await?;
            answers.push(format!("{path}: {answer}"));
        }
        for answer in &answers {
            for secret in [&root.display().to_string(), &signature, &size.to_string()] {
                assert!(!answer.contains(secret.as_str()), "{secret} in {answer}");
            }
        }
        // They still get what playing needs, and the owner gets everything.
        let path = format!("/Items/{guid}/PlaybackInfo");
        let source = server.get(&robin, &path).await?["MediaSources"][0].clone();
        assert_eq!(source["Path"], json!(format!("{name}.mp4")), "{source:#}");
        assert!(source["ETag"].as_str().is_some_and(|tag| !tag.is_empty()), "{source:#}");
        let source = server.get(owner, &path).await?["MediaSources"][0].clone();
        assert_eq!(source["Path"], json!(format!("{folder}/{name}/{name}.mp4")), "{source:#}");
        assert_eq!(source["Size"], json!(size));

        // The history of a library that moved to another folder.
        let moved = root.join("Moved");
        std::fs::create_dir_all(&moved)?;
        server
            .ask(
                owner,
                "mutation($input: UpdateLibraryRootPathInput!) { updateLibraryRootPath(input: $input) { path } }",
                json!({"input": {"name": "Films", "path": moved.display().to_string()}}),
            )
            .await?;
        let history = "{ libraryEventHistory(input: {limit: 100}) { eventKind previousPath root { path } } }";
        let told = server.ask(owner, history, json!({})).await?.to_string();
        assert!(told.contains(&format!("\"previousPath\":\"{folder}\"")), "{told}");
        assert!(told.contains(&moved.display().to_string()), "{told}");
        let told = server.ask(&robin, history, json!({})).await?.to_string();
        assert!(told.contains("PATH_UPDATED"), "{told}");
        assert!(!told.contains(&root.display().to_string()), "{told}");
        Ok(())
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_title_that_was_only_opened_is_not_continued() -> Result<()> {
    support::run_datastore_case(|config, root, _| async move {
        let server = Server::start(config, &root)?;
        server.add_library(
            "Films",
            "movies",
            &["Paper Boats (2001)/Paper Boats (2001).mp4", "The Long Road (2001)/The Long Road (2001).mp4"],
        )?;
        let episode = |number| format!("Harbour Lights/Season 1/Harbour Lights S01E0{number}.mp4");
        server.add_library("Shows", "tvshows", &[&episode(1), &episode(2)])?;
        let owner = &server.owner;
        let opened = format!("movie:{}", server.film("Paper").await?);
        let watched = format!("movie:{}", server.film("The Long").await?);
        let first = format!("episode:{}", server.episode("Harbour", 1).await?);
        let second = format!("episode:{}", server.episode("Harbour", 2).await?);

        // The tab is closed without a word, as phones and browsers do. Each is another device,
        // because a device that starts something ends what it played before.
        let phone = server.sign_in("owner", "phone")?;
        let tablet = server.sign_in("owner", "tablet")?;
        for (person, playable, position_ms) in
            [(owner, &watched, 40_000), (&phone, &opened, 2_000), (&tablet, &first, 4_900)]
        {
            let session = server.start_playing(person, playable).await?;
            server.report(person, &session, position_ms).await?;
        }
        let kept = "SELECT CAST(COUNT(*) AS TEXT) FROM playback_bookmarks".to_string();
        assert_eq!(server.look_up(kept).await?, "3");
        let home = server.ask(owner, HOME, json!({})).await?;
        let shown = |home: &Value, list: &str| -> Vec<Value> {
            home[list].as_array().into_iter().flatten().map(|entry| entry["playableRef"].clone()).collect()
        };
        assert_eq!(shown(&home, "continueWatching"), [json!(watched)], "{home:#}");
        assert_eq!(shown(&home, "nextUp"), [json!(null); 0], "{home:#}");
        for path in [
            "/UserItems/Resume?mediaTypes=Video",
            "/Items?recursive=true&filters=IsResumable&includeItemTypes=Movie,Episode",
        ] {
            assert_eq!(server.names(owner, path).await?, ["The Long Road"], "{path}");
        }
        // Cards and title pages don't offer to resume it either.
        let found = server
            .ask(
                owner,
                "{ playerSearch(query: \"paper\") { libraries { items { bookmark { positionMs } resumeEntry { playableRef } } } } }",
                json!({}),
            )
            .await?;
        let card = &found["libraries"][0]["items"][0];
        assert_eq!(card, &json!({"bookmark": null, "resumeEntry": null}));

        // Five seconds in, it counts, and a finished episode still leads to the next one.
        let session = server.start_playing(&phone, &opened).await?;
        server.report(&phone, &session, 5_000).await?;
        server
            .ask(
                owner,
                "mutation($input: SetUserItemPlayedForPlayableInputType!) { setUserItemPlayedForPlayable(input: $input) { played } }",
                json!({"input": {"playableRef": first, "played": true}}),
            )
            .await?;
        let home = server.ask(owner, HOME, json!({})).await?;
        let expected = [json!(second), json!(opened), json!(watched)];
        assert_eq!(shown(&home, "continueWatching").len(), 3, "{home:#}");
        assert!(expected.iter().all(|entry| shown(&home, "continueWatching").contains(entry)), "{home:#}");
        assert_eq!(shown(&home, "nextUp"), [json!(second)], "{home:#}");
        assert_eq!(
            server.names(owner, "/UserItems/Resume?mediaTypes=Video").await?,
            // VOLT adds the next episode to this list as well, after the titles in progress.
            ["Paper Boats", "The Long Road", "Episode 2"]
        );
        Ok(())
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn title_pages_list_the_subtitle_files_that_the_player_offers() -> Result<()> {
    support::run_datastore_case(|config, root, _| async move {
        let server = Server::start(config, &root)?;
        let name = "The Long Road (2001)";
        let other = format!("{name}/{name} - Director's Cut");
        server.add_library(
            "Films",
            "movies",
            &[
                &format!("{name}/{name}.mp4"),
                &format!("{name}/{name}.en.srt"),
                &format!("{name}/{name}.fr.forced.srt"),
                &format!("{other}.mp4"),
                &format!("{other}.de.sdh.srt"),
                &format!("{name}/Something Else.nl.srt"),
            ],
        )?;
        let owner = &server.owner;
        let film = format!("movie:{}", server.film("The Long").await?);
        // Language, forced, and for people who are hard of hearing.
        let kinds = |tracks: &Value, language: &str, forced: &str, sdh: &str| -> Vec<(String, bool, bool)> {
            let mut kinds: Vec<_> = tracks
                .as_array()
                .into_iter()
                .flatten()
                .map(|track| (track[language].as_str().unwrap_or("none").to_string(), track[forced] == true, track[sdh] == true))
                .collect();
            kinds.sort();
            kinds
        };
        let versions = server
            .ask(
                owner,
                "query($film: String!, $profile: PlaybackProfileInputType!) {
                    playableVersions(playableRef: $film, playbackProfile: $profile) { mediaSourceId fileName mediaInfo } }",
                json!({"film": film, "profile": playback_profile()}),
            )
            .await?;
        assert_eq!(versions.as_array().map(Vec::len), Some(2), "{versions:#}");
        let mut listed = Vec::new();
        for version in versions.as_array().into_iter().flatten() {
            let subtitles = &version["mediaInfo"]["subtitles"];
            let file = version["fileName"].as_str().context("name")?;
            let mine = kinds(subtitles, "language", "isForced", "isSdh");
            assert_eq!(mine.len(), if file.contains("Director") { 1 } else { 2 }, "{version:#}");
            // The player offers the same ones for this version.
            server
                .ask(
                    owner,
                    "mutation($film: String!, $source: String) { setPlayableVersion(playableRef: $film, mediaSourceId: $source) }",
                    json!({"film": film, "source": version["mediaSourceId"]}),
                )
                .await?;
            let decision = server
                .ask(
                    owner,
                    "query($input: PlaybackDecisionForPlayableInputType!) {
                        playbackDecisionForPlayable(input: $input) { mediaSource { mediaSourceId } subtitleTracks { language isForced isSdh } } }",
                    json!({"input": {"playableRef": film, "playbackProfile": playback_profile()}}),
                )
                .await?;
            assert_eq!(decision["mediaSource"]["mediaSourceId"], version["mediaSourceId"]);
            assert_eq!(kinds(&decision["subtitleTracks"], "language", "isForced", "isSdh"), mine, "{file}");
            listed.extend(mine);
        }
        let languages: BTreeSet<_> = listed.iter().map(|(language, ..)| language.as_str()).collect();
        assert_eq!(languages.len(), 3, "{listed:?}");
        assert_eq!(listed.iter().filter(|(_, forced, _)| *forced).count(), 1);
        assert_eq!(listed.iter().filter(|(_, _, sdh)| *sdh).count(), 1);

        let page = server
            .ask(
                owner,
                "{ playerTitle(librarySlug: \"films\", titleSlug: \"the-long-road\") { metadata } }",
                json!({}),
            )
            .await?;
        let shown = kinds(&page["metadata"]["mediaInfo"]["subtitles"], "language", "isForced", "isSdh");
        assert_eq!(shown.len(), 2, "{page:#}");
        assert!(shown.iter().all(|kind| listed.contains(kind)), "{shown:?}");
        Ok(())
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nobody_can_save_titles_from_a_library_that_is_hidden_from_them() -> Result<()> {
    support::run_datastore_case(|config, root, _| async move {
        let server = Server::start(config, &root)?;
        let episode = |show: &str| format!("{show}/Season 1/{show} S01E01.mp4");
        let films = server.add_library("Films", "movies", &["The Long Road (2001)/The Long Road (2001).mp4"])?;
        let shows = server.add_library("Shows", "tvshows", &[&episode("Harbour Lights")])?;
        server.add_library("Private films", "movies", &["Paper Boats (2001)/Paper Boats (2001).mp4"])?;
        server.add_library("Private shows", "tvshows", &[&episode("Quiet Rooms")])?;
        let robin = server.add_member("robin", &[&films, &shows]).await?;
        let titles = async |film: &str, show: &str| -> Result<Vec<String>> {
            let of_show = format!("(SELECT series_id FROM series WHERE title LIKE '{show}%')");
            anyhow::Ok(vec![
                server.film(film).await?,
                server.look_up(format!("SELECT series_id FROM series WHERE series_id IN {of_show}")).await?,
                server.look_up(format!("SELECT season_id FROM seasons WHERE series_id IN {of_show}")).await?,
                server.episode(show, 1).await?,
            ])
        };
        let hidden = titles("Paper", "Quiet").await?;
        let visible = titles("The Long", "Harbour").await?;
        let song = "a".repeat(64);
        let mut allowed = visible.clone();
        allowed.push(song);

        let create_collection = "mutation($input: CreateCollectionInputType!) { createCollection(input: $input) { id itemIds } }";
        let add_to_collection = "mutation($input: UpdateCollectionItemsInputType!) { addCollectionItems(input: $input) { itemIds } }";
        let create_playlist = "mutation($input: CreatePlaylistInputType!) { createPlaylist(input: $input) { id itemIds } }";
        let add_to_playlist = "mutation($input: UpdatePlaylistItemsInputType!) { addPlaylistItems(input: $input) { itemIds } }";
        let update_playlist = "mutation($input: UpdatePlaylistInputType!) { updatePlaylist(input: $input) { itemIds } }";

        // What they can see can be saved, and so can songs.
        let collection = server.ask(&robin, create_collection, json!({"input": {"name": "Mine", "itemIds": allowed}})).await?;
        assert_eq!(collection["itemIds"], json!(allowed));
        let playlist = server.ask(&robin, create_playlist, json!({"input": {"name": "Mine", "itemIds": allowed}})).await?;
        assert_eq!(playlist["itemIds"], json!(allowed));
        let (collection, playlist) = (&collection["id"], &playlist["id"]);
        let updated = server
            .ask(&robin, update_playlist, json!({"input": {"playlistId": playlist, "itemIds": visible}}))
            .await?;
        assert_eq!(updated["itemIds"], json!(visible));
        let added = server
            .ask(&robin, add_to_playlist, json!({"input": {"playlistId": playlist, "itemIds": [visible[0]]}}))
            .await?;
        assert_eq!(added["itemIds"].as_array().map(Vec::len), Some(visible.len() + 1));
        let kept_in_playlist = added["itemIds"].clone();

        let own = &robin.id.replace('-', "");
        let (collection_guid, playlist_guid) =
            (collection.as_str().context("id")?, playlist.as_str().context("id")?);
        for id in &hidden {
            // Also when it comes along with one they can see, or with its kind in front.
            for ids in [json!([id]), json!([visible[0], id]), json!([format!("movie:{id}")]), json!([id.replace('-', "")])] {
                for (query, input) in [
                    (create_collection, json!({"name": "Theirs", "itemIds": ids})),
                    (add_to_collection, json!({"collectionId": collection, "itemIds": ids})),
                    (create_playlist, json!({"name": "Theirs", "itemIds": ids})),
                    (add_to_playlist, json!({"playlistId": playlist, "itemIds": ids})),
                    (update_playlist, json!({"playlistId": playlist, "itemIds": ids})),
                ] {
                    let message = server.refused(&robin, query, json!({"input": input})).await?;
                    assert!(message.contains("title not found"), "{query}: {message}");
                }
            }
            for (path, body) in [
                (format!("/Collections?name=Theirs&ids={id}"), Value::Null),
                (format!("/Collections/{collection_guid}/Items?ids={},{id}", visible[0]), Value::Null),
                ("/Playlists".to_string(), json!({"Name": "Theirs", "Ids": [id], "UserId": own})),
                (format!("/Playlists/{playlist_guid}/Items?ids={id}&userId={own}"), Value::Null),
                (format!("/Playlists/{playlist_guid}"), json!({"Ids": [id]})),
            ] {
                let (status, _) = server.send(&robin, Method::POST, &path, body).await?;
                assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
            }
        }
        // Nothing was saved along the way.
        let lists = server.ask(&robin, "{ collections { itemIds } }", json!({})).await?;
        assert_eq!(lists, json!([{"itemIds": allowed}]));
        let lists = server.ask(&robin, "{ playlists { itemIds } }", json!({})).await?;
        assert_eq!(lists, json!([{"itemIds": kept_in_playlist}]));

        // Jellyfin apps can save what is visible, and the owner can save everything.
        for (person, id) in visible.iter().map(|id| (&robin, id)).chain(hidden.iter().map(|id| (&server.owner, id))) {
            let own = person.id.replace('-', "");
            let (status, made) = server.send(person, Method::POST, &format!("/Collections?name=More&ids={id}"), Value::Null).await?;
            assert_eq!(status, StatusCode::OK, "{made:#}");
            let made = made["Id"].as_str().context("id")?;
            let (status, _) = server.send(person, Method::POST, &format!("/Collections/{made}/Items?ids={id}"), Value::Null).await?;
            assert_eq!(status, StatusCode::NO_CONTENT);
            let body = json!({"Name": "More", "Ids": [id], "UserId": own});
            let (status, made) = server.send(person, Method::POST, "/Playlists", body).await?;
            assert_eq!(status, StatusCode::OK, "{made:#}");
            let made = made["Id"].as_str().context("id")?;
            let (status, _) = server.send(person, Method::POST, &format!("/Playlists/{made}"), json!({"Ids": [id]})).await?;
            assert_eq!(status, StatusCode::NO_CONTENT);
            let (status, _) = server
                .send(person, Method::POST, &format!("/Playlists/{made}/Items?ids={id}&userId={own}"), Value::Null)
                .await?;
            assert_eq!(status, StatusCode::NO_CONTENT);
        }

        // An account with an age limit can save the seasons it may watch.
        let actor = server.app.authenticate_access_token(&server.owner.token, false)?;
        server.app.set_account_viewing_with_action(
            &server.app.system_action_context(),
            &actor,
            robin.id.parse()?,
            AgeGroup::YoungerTeen,
            PinChange::Keep,
            Some(ViewingRule { maximum: Some(12), hide_unrated: false }),
        )?;
        let seasons = server
            .ask(&robin, create_collection, json!({"input": {"name": "Seasons", "itemIds": visible}}))
            .await?;
        assert_eq!(seasons["itemIds"], json!(visible));
        Ok(())
    })
    .await
}

/// A PNG of one colour, made by ffmpeg.
fn picture(path: &Path, colour: &str) -> Result<Vec<u8>> {
    let status = Command::new("ffmpeg")
        .args(["-v", "error", "-f", "lavfi", "-i", &format!("color={colour}:s=64x64:d=1")])
        .args(["-frames:v", "1", "-y"])
        .arg(path)
        .status()?;
    ensure!(status.success(), "ffmpeg could not make a picture");
    Ok(std::fs::read(path)?)
}

/// A one-second song, with `cover` inside it.
fn song(path: &Path, title: &str, album: &str, cover: Option<&Path>) -> Result<()> {
    std::fs::create_dir_all(path.parent().context("folder")?)?;
    let mut ffmpeg = Command::new("ffmpeg");
    ffmpeg.args(["-v", "error", "-f", "lavfi", "-i", "sine=duration=1"]);
    if let Some(cover) = cover {
        ffmpeg.arg("-i").arg(cover);
        ffmpeg.args(["-map", "0:a", "-map", "1:v", "-c:v", "copy", "-disposition:v", "attached_pic"]);
    }
    let status = ffmpeg
        .args(["-metadata", &format!("title={title}"), "-metadata", &format!("album={album}")])
        .args(["-metadata", "artist=Ada", "-y"])
        .arg(path)
        .status()?;
    ensure!(status.success(), "ffmpeg could not make a song");
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_album_without_a_cover_file_shows_the_picture_inside_its_songs() -> Result<()> {
    support::run_datastore_case(|config, root, _| async move {
        let server = Server::start(config, &root)?;
        let owner = &server.owner;
        let blue = picture(&root.join("blue.png"), "blue")?;
        let red = picture(&root.join("red.png"), "red")?;
        let cover = Some(root.join("blue.png"));
        let music = root.join("Music");
        // Only the second song has a picture.
        song(&music.join("Mixed/1.mp3"), "One", "Mixed", None)?;
        song(&music.join("Mixed/2.mp3"), "Two", "Mixed", cover.as_deref())?;
        song(&music.join("Lossless/1.flac"), "Three", "Lossless", cover.as_deref())?;
        song(&music.join("Bought/1.m4a"), "Four", "Bought", cover.as_deref())?;
        // A file in the folder goes before the picture in the song.
        song(&music.join("Filed/1.mp3"), "Five", "Filed", cover.as_deref())?;
        std::fs::write(music.join("Filed/cover.png"), &red)?;
        song(&music.join("Plain/1.mp3"), "Six", "Plain", None)?;
        let actor = server.app.authenticate_access_token(&owner.token, false)?;
        let library = server.app.add_library_root(
            &actor,
            AddLibraryRoot {
                name: "Music".to_string(),
                path: music.display().to_string(),
                collection_type: Some("music".to_string()),
            },
        )?;

        let fetch = async |method: Method, path: String| -> Result<(StatusCode, String, Vec<u8>)> {
            let request = Request::builder()
                .method(method)
                .uri(path)
                .header("x-volt-client", &server.client)
                .header("x-emby-token", &owner.token)
                .body(Body::empty())?;
            let response = server.router.clone().oneshot(request).await?;
            let kind = response.headers().get("content-type").and_then(|kind| kind.to_str().ok());
            let (status, kind) = (response.status(), kind.unwrap_or_default().to_string());
            anyhow::Ok((status, kind, to_bytes(response.into_body(), usize::MAX).await?.to_vec()))
        };
        let artwork = async |album: &str| -> Result<Option<String>> {
            let albums = server.ask(owner, "{ musicAlbums { title artworkUrl } }", json!({})).await?;
            let albums = albums.as_array().context("albums")?;
            let album = albums.iter().find(|found| found["title"] == album).context("album")?;
            anyhow::Ok(album["artworkUrl"].as_str().map(str::to_owned))
        };
        let listed = server.get(owner, "/Items?recursive=true&includeItemTypes=MusicAlbum").await?;
        let listed = listed["Items"].as_array().context("albums")?;
        assert_eq!(listed.len(), 5, "{listed:#?}");

        for (album, expected) in
            [("Mixed", Some(&blue)), ("Lossless", Some(&blue)), ("Bought", Some(&blue)), ("Filed", Some(&red)), ("Plain", None)]
        {
            let entry = listed.iter().find(|entry| entry["Name"] == album).context("entry")?;
            let id = entry["Id"].as_str().context("id")?;
            let jellyfin = format!("/Items/{id}/Images/Primary");
            let songs = format!("/Items?recursive=true&includeItemTypes=Audio&parentId={id}");
            let song = server.get(owner, &songs).await?["Items"][0]["Id"].as_str().context("song")?.to_string();
            let address = artwork(album).await?;
            let Some(expected) = expected else {
                assert_eq!(address, None);
                assert!(entry["ImageTags"]["Primary"].is_null(), "{entry:#}");
                assert_eq!(fetch(Method::GET, jellyfin).await?.0, StatusCode::NOT_FOUND);
                continue;
            };
            assert!(entry["ImageTags"]["Primary"].is_string(), "{entry:#}");
            let address = address.with_context(|| format!("{album} has no picture"))?;
            assert!(address.starts_with("/media/music/"), "{address}");
            for path in [address, jellyfin.clone(), format!("/Items/{song}/Images/Primary")] {
                let (status, kind, data) = fetch(Method::GET, path.clone()).await?;
                assert_eq!((status, kind.as_str()), (StatusCode::OK, "image/png"), "{album}: {path}");
                assert!(&data == expected, "{album}: another picture at {path}");
            }
            let (status, kind, data) = fetch(Method::HEAD, jellyfin).await?;
            assert_eq!((status, kind.as_str(), data.len()), (StatusCode::OK, "image/png", 0));
        }

        // A new picture in the song gets a new address, so that nothing shows the old one.
        let name = |address: Option<String>| address.and_then(|url| url.rsplit('/').next().map(str::to_owned));
        let before = name(artwork("Lossless").await?);
        assert_eq!(name(artwork("Lossless").await?), before);
        std::fs::write(root.join("green.png"), &red)?;
        song(&music.join("Lossless/1.flac"), "Three", "Lossless", Some(&root.join("green.png")))?;
        server.app.scan_library_root(&actor, library.id)?;
        let address = artwork("Lossless").await?;
        let (_, _, data) = fetch(Method::GET, address.clone().context("picture")?).await?;
        assert!(data == red);
        assert_ne!(name(address), before);

        // Searches in music ignore accents as well.
        song(&music.join("Cafe/1.mp3"), "Déjà Vu", "Café d’Été", None)?;
        server.app.scan_library_root(&actor, library.id)?;
        for (path, name) in [
            ("/Items?recursive=true&includeItemTypes=Audio&searchTerm=deja%20vu", "Déjà Vu"),
            ("/Items?recursive=true&includeItemTypes=MusicAlbum&searchTerm=CAFE%20d%27ete", "Café d’Été"),
            ("/Items?recursive=true&includeItemTypes=MusicAlbum&searchTerm=caf%C3%A9", "Café d’Été"),
        ] {
            assert_eq!(server.names(owner, path).await?, [name], "{path}");
        }
        let nothing = "/Items?recursive=true&includeItemTypes=Audio&searchTerm='";
        assert_eq!(server.names(owner, nothing).await?, [""; 0]);
        Ok(())
    })
    .await
}
