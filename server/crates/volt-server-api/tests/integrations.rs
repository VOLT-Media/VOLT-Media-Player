//! Webhooks and Trakt from the outside: a stand-in receiver, a stand-in Trakt, and a
//! server that runs its real background work.

#[path = "../../volt-server-core/tests/support/datastore.rs"]
mod datastore_runtime;
mod support;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::State;
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{HeaderMap, Method, Request, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use datastore_runtime::run_datastore_future;
use parking_lot::Mutex;
use serde_json::{Value, json};
use sqlx::Connection;
use tokio::sync::watch;
use tower::ServiceExt;
use volt_model::identity::access::AssignableRole;
use volt_model::library::MediaSourceTechnicalDetails;
use volt_model::server_events::SERVER_PROBLEM_RAISED_TOPIC;
use volt_server_api::build_router;
use volt_server_core::identity::model::{CreateUserCommand, DeviceRegistration, SignInCommand};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::library::persistence::StoreLibraryRepository;
use volt_server_core::library::repository::LibraryRepository;
use volt_server_core::persistence::datastore::DatastoreEngine;
use volt_server_core::persistence::sql::runtime::StoreDatastore;
use volt_server_core::{App, AppConfig};

const RUNTIME_MS: u64 = 90_000;
const FILM: &str = "The Long Road";
const OTHER_FILM: &str = "Paper Boats";
const HOME_VIDEO: &str = "Our Holiday";
const SHOW: &str = "Harbour Lights";

const WEBHOOKS: &str = "{ webhooks }";
const CREATE: &str = "mutation($input: WebhookInput!) { createWebhook(input: $input) }";
const TRAKT: &str = "{ traktStatus }";

fn datastore(app: &App) -> Result<StoreDatastore> {
    if let Some(sqlite) = app.datastore().sqlite_services() {
        return Ok(sqlite.datastore());
    }
    let postgres = app.datastore().postgres_services().context("no datastore")?;
    Ok(postgres.datastore())
}

/// Asks until the answer is there, for work that happens in the background.
macro_rules! eventually {
    ($what:expr, $check:expr) => {
        async {
            for _ in 0..200 {
                if let Some(found) = $check {
                    return anyhow::Ok(found);
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            anyhow::bail!("never happened: {}", $what)
        }
        .await?
    };
}

struct Server {
    app: Arc<App>,
    router: Router,
    owner: String,
    client: String,
    _shutdown: watch::Sender<bool>,
}

impl Server {
    fn start(config: AppConfig, root: &Path) -> Result<Self> {
        let app = Arc::new(App::new(config)?);
        let owner = support::owner_access_token(&app, "owner-browser")?;
        let client = support::approved_client_token(&app)?;
        let router = build_router(app.clone())
            .layer(MockConnectInfo(SocketAddr::from(([127, 0, 0, 1], 8096))));
        let (shutdown, stopped) = watch::channel(false);
        let server = Self { app, router, owner, client, _shutdown: shutdown };
        let film = |name: &str| format!("{name} (2001)/{name} (2001).mp4");
        let home = format!("{HOME_VIDEO}.mp4");
        server.add_library(&root.join("films"), "movies", &[&film(FILM), &film(OTHER_FILM), &home])?;
        let episode = |number| format!("{SHOW}/Season 1/{SHOW} S01E0{number}.mp4");
        server.add_library(&root.join("shows"), "tvshows", &[&episode(1), &episode(2)])?;
        server.app.spawn_server_background_tasks(stopped);
        Ok(server)
    }

    fn add_library(&self, folder: &Path, kind: &str, files: &[&str]) -> Result<()> {
        let video = video(folder)?;
        for file in files {
            let path = folder.join(file);
            std::fs::create_dir_all(path.parent().context("folder")?)?;
            std::fs::copy(&video, path)?;
        }
        let actor = self.app.authenticate_access_token(&self.owner, false)?;
        let library = self.app.add_library_root(
            &actor,
            AddLibraryRoot {
                name: kind.to_string(),
                path: folder.display().to_string(),
                collection_type: Some(kind.to_string()),
            },
        )?;
        self.app.scan_library_root(&actor, library.id)?;
        let details: MediaSourceTechnicalDetails = serde_json::from_value(json!({
            "duration_ms": RUNTIME_MS, "container": "mp4", "video_codec": "h264",
            "video_profile": "Constrained Baseline", "video_level": "3.0", "video_bit_depth": 8, "width": 640, "height": 360, "bitrate_bps": 800_000,
            "audio_tracks": [], "subtitle_tracks": [], "attachment_tracks": [], "chapters": []
        }))?;
        for candidate in self.app.library_ingest_candidates(&actor, Some(library.id))? {
            StoreLibraryRepository::new(datastore(&self.app)?)
                .apply_probe_success(candidate.media_source.id, &details)?;
        }
        tokio::task::block_in_place(|| self.app.resolve_pending_library_metadata(&actor, 50))?;
        Ok(())
    }

    async fn answer(&self, token: &str, query: &str, variables: Value) -> Result<Value> {
        let request = Request::post("/graphql")
            .header("content-type", "application/json")
            .header("x-volt-client", &self.client)
            .header("authorization", format!("Bearer {token}"))
            .body(Body::from(json!({"query": query, "variables": variables}).to_string()))?;
        let response = self.router.clone().oneshot(request).await?;
        Ok(serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await?)?)
    }

    /// The only field of a query that has to succeed.
    async fn ask(&self, query: &str, variables: Value) -> Result<Value> {
        let answer = self.answer(&self.owner, query, variables).await?;
        ensure!(answer["errors"].is_null(), "{answer:#}");
        let data = answer["data"].as_object().context("no data")?;
        Ok(data.values().next().context("no field")?.clone())
    }

    /// The message of a query that has to fail.
    async fn refused_as(&self, token: &str, query: &str, variables: Value) -> Result<String> {
        let answer = self.answer(token, query, variables).await?;
        Ok(answer["errors"][0]["message"].as_str().with_context(|| format!("{answer:#}"))?.to_string())
    }

    async fn refused(&self, query: &str, variables: Value) -> Result<String> {
        self.refused_as(&self.owner, query, variables).await
    }

    fn add_member(&self) -> Result<String> {
        let actor = self.app.authenticate_access_token(&self.owner, false)?;
        self.app.create_user_as_with_action(
            &self.app.http_action_context(false),
            &actor,
            CreateUserCommand {
                username: "robin".to_string(),
                display_name: "Robin".to_string(),
                password: "secret-password".to_string(),
                role: AssignableRole::Admin,
            },
        )?;
        Ok(self.app.sign_in(sign_in("robin", "secret-password"))?.access_token)
    }

    /// The first column of the first row.
    async fn look_up(&self, sql: &'static str) -> Result<Option<String>> {
        let datastore = datastore(&self.app)?;
        run_datastore_future(async move {
            Ok(match datastore {
                StoreDatastore::Sqlite { pool, .. } => sqlx::query_scalar(sql).fetch_optional(&pool).await?,
                StoreDatastore::Postgres { pool } => sqlx::query_scalar(sql).fetch_optional(&pool).await?,
            })
        })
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

    async fn start_playing(&self, playable: &str) -> Result<String> {
        let started = self
            .ask(
                "mutation($input: StartPlaybackForPlayableInputType!) {
                    startPlaybackForPlayable(input: $input) { session { id } } }",
                json!({"input": {"playableRef": playable, "playbackProfile": {
                    "browserFamily": "chromium",
                    "supportedDirectPlayContainers": ["mp4"],
                    "supportedVideoCodecs": [{"codec": "h264", "profiles": ["constrained baseline", "high"], "maxLevel": "5.1"}],
                    "supportedAudioCodecs": [{"codec": "aac", "maxChannels": 2}],
                    "supportsTextSubtitles": true, "supportsImageSubtitles": false,
                    "supportsHdr": false, "supportsDolbyVision": false, "supportsHlsFmp4": true
                }}}),
            )
            .await?;
        Ok(started["session"]["id"].as_str().context("no session")?.to_string())
    }

    async fn report(&self, session: &str, position_ms: u64, is_paused: bool) -> Result<()> {
        self.ask(
            "mutation($input: PlaybackProgressInputType!) { reportPlaybackProgress(input: $input) { id } }",
            json!({"input": {"playbackSessionId": session, "positionMs": position_ms, "isPaused": is_paused}}),
        )
        .await
        .map(drop)
    }

    async fn stop_playing(&self, session: &str, position_ms: u64) -> Result<()> {
        self.ask(
            "mutation($input: EndPlaybackSessionInputType!) { endPlaybackSession(input: $input) { id } }",
            json!({"input": {"playbackSessionId": session, "positionMs": position_ms}}),
        )
        .await
        .map(drop)
    }

    async fn mark(&self, item: &str, played: bool, at_ms: Option<u64>) -> Result<()> {
        self.ask(
            "mutation($input: SetUserItemPlayedForPlayableInputType!) {
                setUserItemPlayedForPlayable(input: $input) { played } }",
            json!({"input": {"playableRef": item, "played": played, "lastPlayedAtMs": at_ms}}),
        )
        .await
        .map(drop)
    }

    async fn mark_of(&self, item: &str) -> Result<Value> {
        self.ask(
            "query($item: String!) { userItemDataForPlayable(playableRef: $item) { played lastPlayedAtMs } }",
            json!({"item": item}),
        )
        .await
    }
}

/// A real film, so that the server can play it: ninety seconds of one colour.
fn video(folder: &Path) -> Result<PathBuf> {
    let path = folder.with_extension("mp4");
    let status = Command::new("ffmpeg")
        .args(["-v", "error", "-f", "lavfi", "-i", "color=navy:s=640x360:r=5:d=90"])
        .args(["-c:v", "libx264", "-profile:v", "baseline", "-preset", "ultrafast", "-y"])
        .arg(&path)
        .status()?;
    ensure!(status.success(), "ffmpeg could not make a video");
    Ok(path)
}

fn sign_in(username: &str, password: &str) -> SignInCommand {
    SignInCommand {
        username: username.to_string(),
        password: password.to_string(),
        device: DeviceRegistration {
            client_device_id: format!("{username}-browser"),
            name: "Browser".to_string(),
            platform: "web".to_string(),
        },
        request_is_remote: false,
    }
}

async fn listen(router: Router) -> Result<SocketAddr> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    tokio::spawn(async move { axum::serve(listener, router).await });
    Ok(address)
}

#[derive(Clone)]
struct Received {
    path: String,
    headers: HeaderMap,
    body: String,
}

impl Received {
    fn header(&self, name: &str) -> &str {
        self.headers.get(name).and_then(|value| value.to_str().ok()).unwrap_or_default()
    }

    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_default()
    }
}

#[derive(Clone)]
struct Receiver {
    messages: Arc<Mutex<Vec<Received>>>,
    status: Arc<Mutex<StatusCode>>,
}

impl Receiver {
    async fn start() -> Result<(Self, String)> {
        let receiver = Self { messages: Arc::default(), status: Arc::new(Mutex::new(StatusCode::NO_CONTENT)) };
        let router = Router::new().fallback(Self::take).with_state(receiver.clone());
        let address = listen(router).await?;
        Ok((receiver, format!("http://{address}")))
    }

    async fn take(State(receiver): State<Self>, uri: Uri, headers: HeaderMap, body: Bytes) -> StatusCode {
        receiver.messages.lock().push(Received {
            path: uri.path().to_string(),
            headers,
            body: String::from_utf8_lossy(&body).into_owned(),
        });
        *receiver.status.lock()
    }

    fn of_type(&self, event_type: &str) -> Vec<Received> {
        let messages = self.messages.lock();
        messages.iter().filter(|message| message.json()["type"] == event_type).cloned().collect()
    }

    async fn wait_for(&self, event_type: &str) -> Result<Received> {
        Ok(eventually!(event_type, self.of_type(event_type).pop()))
    }
}

/// What a receiver computes to check that a message is from this server.
fn signature(secret: &str, message: &Received) -> Result<String> {
    let key = secret.strip_prefix("whsec_").context("unexpected secret")?;
    let signed = format!(
        "{}.{}.{}",
        message.header("webhook-id"),
        message.header("webhook-timestamp"),
        message.body
    );
    let key = jsonwebtoken::EncodingKey::from_base64_secret(key)?;
    Ok(jsonwebtoken::crypto::sign(signed.as_bytes(), &key, jsonwebtoken::Algorithm::HS256)?)
}

fn webhook(url: &str, events: &[&str]) -> Value {
    json!({"input": {
        "name": "Home automation", "url": url, "format": "JSON", "events": events,
        "allowHomeNetwork": true
    }})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn webhooks_tell_a_receiver_what_happens() -> Result<()> {
    support::run_datastore_case(|config, root, _| async move {
        let own_port = config.listen_addr.port();
        let server = Server::start(config, &root)?;
        let (receiver, address) = Receiver::start().await?;
        let film = item(&server, "movie", FILM).await?;
        let everything = [
            "playback.started", "playback.paused", "playback.resumed", "playback.stopped",
            "user.created", "user.sign_in_failed",
        ];

        // Addresses that must not work.
        let mut input = webhook(&address, &everything);
        input["input"]["allowHomeNetwork"] = json!(false);
        let refused = server.refused(CREATE, input).await?;
        assert!(refused.contains("home network"), "{refused}");
        for (url, reason) in [
            (format!("http://localhost:{own_port}/graphql"), "this VOLT server"),
            ("http://169.254.169.254/latest".to_string(), "can’t send"),
            ("http://1.1.1.1/".to_string(), "https://"),
            ("file:///etc/passwd".to_string(), "https://"),
        ] {
            let refused = server.refused(CREATE, webhook(&url, &everything)).await?;
            assert!(refused.contains(reason), "{url}: {refused}");
        }
        let refused = server.refused(CREATE, webhook(&address, &["everything"])).await?;
        assert!(refused.contains("everything"), "{refused}");
        assert_eq!(server.ask(WEBHOOKS, json!({})).await?, json!([]));

        let created = server.ask(CREATE, webhook(&format!("{address}/hook?key=abc"), &everything)).await?;
        let id = created["id"].as_str().context("id")?.to_string();
        let secret = created["secret"].as_str().context("secret")?.to_string();

        // The secret is shown once, and other administrators see nothing at all.
        let listed = server.ask(WEBHOOKS, json!({})).await?;
        assert_eq!(listed[0]["enabled"], true);
        assert!(!listed.to_string().contains(&secret), "{listed}");
        let member = server.add_member()?;
        for (query, variables) in [
            (WEBHOOKS, json!({})),
            (CREATE, webhook(&address, &everything)),
            ("mutation($id: String!) { deleteWebhook(id: $id) }", json!({"id": id})),
            ("mutation($id: String!) { testWebhook(id: $id) }", json!({"id": id})),
            ("{ traktServerSettings }", json!({})),
        ] {
            let refused = server.refused_as(&member, query, variables).await?;
            assert!(refused.contains("owner"), "{query}: {refused}");
        }
        let joined = receiver.wait_for("user.created").await?;
        assert_eq!(joined.path, "/hook");
        assert_eq!(joined.json()["data"]["user"]["name"], "Robin");
        assert_eq!(joined.json()["timestamp"].as_str().map(str::len), Some(24));

        let test = "mutation($id: String!) { testWebhook(id: $id) }";
        let tested = server.ask(test, json!({"id": id})).await?;
        assert_eq!((&tested["state"], &tested["responseStatus"]), (&json!("delivered"), &json!(204)));
        let message = receiver.wait_for("webhook.test").await?;
        let sent = message.header("webhook-signature").strip_prefix("v1,").context("signature")?;
        let sent = sent.trim_end_matches('=').replace('+', "-").replace('/', "_");
        assert_eq!(sent, signature(&secret, &message)?);

        let session = server.start_playing(&film).await?;
        server.report(&session, 20_000, false).await?;
        server.report(&session, 21_000, true).await?;
        receiver.wait_for("playback.paused").await?;
        server.report(&session, 21_000, false).await?;
        receiver.wait_for("playback.resumed").await?;
        server.stop_playing(&session, RUNTIME_MS).await?;
        let stopped = receiver.wait_for("playback.stopped").await?;
        let text = stopped.json()["summary"].as_str().unwrap_or_default().to_string();
        assert_eq!(text, "Owner finished The Long Road (2001) on Owner Web");
        assert_eq!(receiver.of_type("playback.started").len(), 1);
        assert_eq!(receiver.of_type("playback.paused").len(), 1);
        // Nothing about where a file is or who asked for it leaves the server.
        assert!(!stopped.body.contains(".mp4") && !stopped.body.contains("127.0.0.1"), "{}", stopped.body);

        // A closed tab never says that it stopped, and may come back.
        let session = server.start_playing(&film).await?;
        server.report(&session, 30_000, false).await?;
        eventually!("the second start", Some(()).filter(|()| receiver.of_type("playback.started").len() == 2));
        server
            .execute(format!(
                "UPDATE playback_sessions SET last_heartbeat_at_ms = last_heartbeat_at_ms - 100000
                  WHERE playback_session_id = '{session}'"
            ))
            .await?;
        let gone = eventually!("the end of a silent play", {
            let mut all = receiver.of_type("playback.stopped");
            (all.len() == 2).then(|| all.pop()).flatten()
        });
        assert_eq!(gone.json()["data"]["position_ms"], 30_000);
        // Players keep reporting, and a report that changes only the position is not logged
        // within ten seconds of the last one.
        eventually!("the play carrying on", {
            server.report(&session, 31_000, false).await?;
            Some(()).filter(|()| receiver.of_type("playback.started").len() == 3)
        });
        server.stop_playing(&session, 32_000).await?;
        eventually!("the real end", Some(()).filter(|()| receiver.of_type("playback.stopped").len() == 3));

        // People sometimes type their password into the name field.
        assert!(server.app.sign_in(sign_in("hunter2-my-password", "wrong-password")).is_err());
        let failed = receiver.wait_for("user.sign_in_failed").await?;
        assert!(!failed.body.contains("hunter2"), "{}", failed.body);

        // A receiver that is down gets the message again later, with the same id.
        *receiver.status.lock() = StatusCode::BAD_GATEWAY;
        assert!(server.app.sign_in(sign_in("owner", "wrong-password")).is_err());
        let failures = eventually!("the second sign-in", Some(receiver.of_type("user.sign_in_failed")).filter(|all| all.len() == 2));
        let history = "query($id: String!) { webhookDeliveries(id: $id) }";
        let waiting = eventually!("a planned retry", {
            let newest = server.ask(history, json!({"id": id})).await?[0].clone();
            (newest["attempts"] == 1).then_some(newest)
        });
        assert_eq!(waiting["state"], "pending");
        assert!(waiting["error"].as_str().is_some_and(|error| error.contains("HTTP 502")), "{waiting}");
        *receiver.status.lock() = StatusCode::OK;
        let retried = eventually!("the retry", Some(receiver.of_type("user.sign_in_failed")).filter(|all| all.len() == 3));
        assert_eq!(retried[2].header("webhook-id"), failures[1].header("webhook-id"));
        assert_eq!(retried[2].body, failures[1].body);

        // Sending one again by hand, in the form Discord reads.
        let update = "mutation($id: String!, $input: WebhookInput!) { updateWebhook(id: $id, input: $input) }";
        let mut input = webhook(&format!("{address}/discord"), &everything);
        input["input"]["format"] = json!("DISCORD");
        input["id"] = json!(id);
        server.ask(update, input.clone()).await?;
        let resend = "mutation($id: String!) { resendWebhookDelivery(deliveryId: $id) }";
        server.ask(resend, json!({"id": stopped.header("webhook-id")})).await?;
        let discord = eventually!("a Discord message", {
            receiver.messages.lock().iter().find(|message| message.path == "/discord").cloned()
        });
        assert!(discord.json()["content"].as_str().is_some_and(|text| text.contains("finished The Long Road")));

        // Off means off, and a deleted one is gone with its history.
        input["input"]["enabled"] = json!(false);
        server.ask(update, input).await?;
        let before = receiver.messages.lock().len();
        let session = server.start_playing(&film).await?;
        server.stop_playing(&session, 1_000).await?;
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(receiver.messages.lock().len(), before);
        server.ask("mutation($id: String!) { deleteWebhook(id: $id) }", json!({"id": id})).await?;
        assert_eq!(server.ask(history, json!({"id": id})).await?, json!([]));
        let audit = server.look_up("SELECT CAST(COUNT(*) AS TEXT) FROM audit_log WHERE action LIKE 'webhook_%'").await?;
        assert_eq!(audit.as_deref(), Some("4"));
        Ok(())
    })
    .await
}

const CLIENT_ID: &str = "stand-in-client";
const USER_CODE: &str = "5055CC52";

#[derive(Default)]
struct TraktState {
    approved: bool,
    access: String,
    refresh: String,
    renewals: usize,
    posts: Vec<(String, Value)>,
    watched_movies: Value,
    watched_shows: Value,
    last_activity: String,
}

#[derive(Clone, Default)]
struct Trakt(Arc<Mutex<TraktState>>);

impl Trakt {
    async fn start(config: &mut AppConfig) -> Result<Self> {
        let trakt = Self::default();
        let address = listen(Router::new().fallback(Self::answer).with_state(trakt.clone())).await?;
        config.trakt_api_base_url = Some(format!("http://{address}"));
        config.trakt_auth_base_url = Some(format!("http://{address}"));
        Ok(trakt)
    }

    fn new_tokens(state: &mut TraktState) -> Response {
        state.renewals += 1;
        state.access = format!("access-{}", state.renewals);
        state.refresh = format!("refresh-{}", state.renewals);
        Json(json!({
            "access_token": state.access, "refresh_token": state.refresh, "token_type": "bearer",
            "expires_in": 604_800, "scope": "public", "created_at": chrono::Utc::now().timestamp()
        }))
        .into_response()
    }

    async fn answer(State(trakt): State<Self>, method: Method, uri: Uri, headers: HeaderMap, body: Bytes) -> Response {
        let mut state = trakt.0.lock();
        let body: Value = serde_json::from_slice(&body).unwrap_or_default();
        let header = |name: &str| headers.get(name).and_then(|value| value.to_str().ok()).unwrap_or_default();
        if header("trakt-api-key") != CLIENT_ID || header("trakt-api-version") != "2" {
            return StatusCode::FORBIDDEN.into_response();
        }
        match uri.path() {
            "/oauth/device/code" => {
                return Json(json!({
                    "device_code": "device", "user_code": USER_CODE, "expires_in": 600, "interval": 1,
                    "verification_url": "https://trakt.tv/activate"
                }))
                .into_response();
            }
            "/oauth/device/token" if !state.approved => return StatusCode::BAD_REQUEST.into_response(),
            "/oauth/device/token" => return Self::new_tokens(&mut state),
            // A refresh token works once.
            "/oauth/token" if body["refresh_token"] == state.refresh => return Self::new_tokens(&mut state),
            "/oauth/token" => return StatusCode::BAD_REQUEST.into_response(),
            "/oauth/revoke" => {
                state.posts.push(("/oauth/revoke".to_string(), body));
                return Json(json!({})).into_response();
            }
            _ => {}
        }
        if header("authorization") != format!("Bearer {}", state.access) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        if method == Method::POST {
            state.posts.push((uri.path().to_string(), body));
            return (StatusCode::CREATED, Json(json!({}))).into_response();
        }
        let at = &state.last_activity;
        Json(match uri.path() {
            "/users/settings" => json!({"user": {"username": "film-fan"}}),
            "/sync/last_activities" => json!({"movies": {"watched_at": at}, "episodes": {"watched_at": at}}),
            "/sync/watched/movies" => state.watched_movies.clone(),
            "/sync/watched/shows" => state.watched_shows.clone(),
            _ => return StatusCode::NOT_FOUND.into_response(),
        })
        .into_response()
    }

    fn posts(&self, path: &str) -> Vec<Value> {
        let state = self.0.lock();
        state.posts.iter().filter(|(to, _)| to == path).map(|(_, body)| body.clone()).collect()
    }

    async fn wait_for(&self, path: &str, count: usize) -> Result<Value> {
        let all = eventually!(path, Some(self.posts(path)).filter(|all| all.len() >= count));
        ensure!(all.len() == count, "{path} was called {} times: {all:#?}", all.len());
        Ok(all[count - 1].clone())
    }
}

/// How the apps name a title.
async fn item(server: &Server, kind: &str, title: &str) -> Result<String> {
    let id = match kind {
        "movie" if title == FILM => server.look_up("SELECT movie_id FROM movies WHERE title LIKE 'The Long%'").await?,
        "movie" if title == OTHER_FILM => server.look_up("SELECT movie_id FROM movies WHERE title LIKE 'Paper%'").await?,
        "movie" => server.look_up("SELECT movie_id FROM movies WHERE title LIKE 'Our%'").await?,
        "series" => server.look_up("SELECT series_id FROM series").await?,
        _ => server.look_up("SELECT episode_id FROM episodes WHERE episode_number = 2").await?,
    };
    Ok(format!("{kind}:{}", id.with_context(|| format!("no {title}"))?))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn trakt_and_volt_keep_each_other_up_to_date() -> Result<()> {
    support::run_datastore_case(|mut config, root, _| async move {
        let trakt = Trakt::start(&mut config).await?;
        let server = Server::start(config, &root)?;
        let film = item(&server, "movie", FILM).await?;
        let other = item(&server, "movie", OTHER_FILM).await?;
        let home_video = item(&server, "movie", HOME_VIDEO).await?;
        let show = item(&server, "series", SHOW).await?;
        let episode = item(&server, "episode", SHOW).await?;
        for (owner, namespace, value) in
            [(&film, "tmdb", "101"), (&other, "imdb", "tt0000202"), (&show, "tvdb", "303")]
        {
            let (kind, id) = owner.split_once(':').context("reference")?;
            server
                .execute(format!(
                    "INSERT INTO metadata_external_refs (owner_kind, owner_id, namespace, value)
                     VALUES ('{kind}', '{id}', '{namespace}', '{value}')"
                ))
                .await?;
        }

        // The owner sets it up once.
        let start = "mutation { startTraktLink }";
        assert_eq!(server.ask(TRAKT, json!({})).await?["available"], false);
        assert!(server.refused(start, json!({})).await?.contains("isn’t set up"));
        let set = "mutation($id: String!) { setTraktClientId(clientId: $id) }";
        let refused = server.refused(set, json!({"id": "somebody-elses"})).await?;
        assert!(refused.contains("doesn’t know"), "{refused}");
        let saved = server.ask(set, json!({"id": format!(" {CLIENT_ID} ")})).await?;
        assert_eq!(saved["clientId"], CLIENT_ID);
        let member = server.add_member()?;
        assert!(server.refused_as(&member, set, json!({"id": ""})).await?.contains("owner"));

        // Each side already has something the other doesn't.
        server.mark(&film, true, Some(1_600_000_000_000)).await?;
        server.mark(&home_video, true, Some(1_600_000_000_000)).await?;
        {
            let mut state = trakt.0.lock();
            state.last_activity = "2020-01-02T00:00:00.000Z".to_string();
            state.watched_movies = json!([{
                "plays": 1, "last_watched_at": "2019-05-01T20:00:00.000Z",
                "movie": {"title": OTHER_FILM, "year": 2001, "ids": {"trakt": 2, "imdb": "tt0000202"}}
            }]);
            state.watched_shows = json!([{
                "plays": 1, "last_watched_at": "2020-01-01T20:00:00.000Z",
                "show": {"title": SHOW, "ids": {"trakt": 3, "tvdb": 303}},
                "seasons": [{"number": 1, "episodes": [
                    {"number": 2, "plays": 1, "last_watched_at": "2020-01-01T20:00:00.000Z"}
                ]}]
            }]);
        }

        let link = server.ask(start, json!({})).await?["link"].clone();
        assert_eq!((&link["state"], &link["userCode"]), (&json!("waiting"), &json!(USER_CODE)));
        assert_eq!(link["verificationUrl"], "https://trakt.tv/activate");
        // A code belongs to the person who asked for it.
        assert_eq!(server.answer(&member, TRAKT, json!({})).await?["data"]["traktStatus"]["link"], Value::Null);
        trakt.0.lock().approved = true;
        let linked = eventually!("the first sync", {
            let status = server.ask(TRAKT, json!({})).await?;
            status["account"]["lastSyncedAtMs"].is_number().then_some(status)
        });
        assert_eq!(linked["account"]["username"], "film-fan");
        assert_eq!(linked["account"]["lastError"], Value::Null);
        assert!(!linked.to_string().contains("access-1"), "{linked}");

        let sent = trakt.wait_for("/sync/history", 1).await?;
        assert_eq!(sent["movies"].as_array().map(Vec::len), Some(1), "{sent:#}");
        assert_eq!(sent["movies"][0]["ids"]["tmdb"], 101);
        assert_eq!(sent["movies"][0]["watched_at"], "2020-09-13T12:26:40.000Z");
        let imported = server.mark_of(&other).await?;
        assert_eq!(imported, json!({"played": true, "lastPlayedAtMs": 1_556_740_800_000_u64}));
        assert_eq!(server.mark_of(&episode).await?["played"], true);

        // Watching something reports it once, as a play.
        let session = server.start_playing(&film).await?;
        server.report(&session, 30_000, false).await?;
        let started = trakt.wait_for("/scrobble/start", 1).await?;
        assert_eq!(started["movie"]["ids"]["tmdb"], 101);
        server.report(&session, 45_000, true).await?;
        assert_eq!(trakt.wait_for("/scrobble/pause", 1).await?["progress"], 50.0);
        server.stop_playing(&session, RUNTIME_MS).await?;
        assert_eq!(trakt.wait_for("/scrobble/stop", 1).await?["progress"], 100.0);

        // A rating, and an unwatched mark that stays here unless asked otherwise.
        server
            .ask(
                "mutation($input: SetUserItemRatingForPlayableInputType!) {
                    setUserItemRatingForPlayable(input: $input) { personalRating } }",
                json!({"input": {"playableRef": film, "personalRating": 8.0}}),
            )
            .await?;
        assert_eq!(trakt.wait_for("/sync/ratings", 1).await?["movies"][0]["rating"], 8);
        server.mark(&other, false, None).await?;
        let options = "mutation($options: TraktOptionsInput!) { setTraktOptions(options: $options) }";
        let mut choice = json!({"options": {
            "scrobble": true, "syncWatched": true, "removeUnwatched": true, "syncRatings": true
        }});
        tokio::time::sleep(Duration::from_secs(1)).await;
        let changed = server.ask(options, choice.clone()).await?;
        assert_eq!(changed["account"]["removeUnwatched"], true);
        server.mark(&episode, false, None).await?;
        let removed = trakt.wait_for("/sync/history/remove", 1).await?;
        assert_eq!(removed["movies"], Value::Null, "{removed:#}");

        // Syncing again brings neither of them back, and sends nothing twice.
        trakt.0.lock().last_activity = "2020-01-03T00:00:00.000Z".to_string();
        let sync = "mutation { syncTraktNow }";
        let before = server.ask(sync, json!({})).await?["account"]["lastSyncedAtMs"].clone();
        eventually!("another sync", {
            let now = server.ask(TRAKT, json!({})).await?["account"]["lastSyncedAtMs"].clone();
            (now != before).then_some(())
        });
        assert_eq!(server.mark_of(&other).await?["played"], false);
        assert_eq!(server.mark_of(&episode).await?["played"], false);
        trakt.wait_for("/sync/history", 1).await?;

        // Nothing is sent for a choice that is turned off.
        choice["options"]["scrobble"] = json!(false);
        server.ask(options, choice).await?;
        let session = server.start_playing(&other).await?;
        server.report(&session, 30_000, false).await?;
        server.stop_playing(&session, 31_000).await?;

        // A token that stops working is renewed by itself; only a refused renewal asks
        // the person to connect again.
        trakt.0.lock().access = "replaced".to_string();
        server.mark(&other, true, Some(1_700_000_000_000)).await?;
        let sent = trakt.wait_for("/sync/history", 2).await?;
        assert_eq!(sent["movies"][0]["ids"]["imdb"], "tt0000202");
        assert_eq!(trakt.0.lock().renewals, 2);
        trakt.wait_for("/scrobble/start", 1).await?;
        {
            let mut state = trakt.0.lock();
            state.access = "gone".to_string();
            state.refresh = "gone".to_string();
        }
        server.mark(&film, false, None).await?;
        eventually!("a request to connect again", {
            let account = server.ask(TRAKT, json!({})).await?["account"].clone();
            (account["needsRelink"] == true).then_some(())
        });

        // The home video was never mentioned.
        assert!(!format!("{:?}", trakt.0.lock().posts).contains("Holiday"));

        // Connecting again works, and disconnecting tells Trakt and forgets everything.
        server.ask(start, json!({})).await?;
        eventually!("a new link", {
            let account = server.ask(TRAKT, json!({})).await?["account"].clone();
            (account["needsRelink"] == false).then_some(())
        });
        let gone = server.ask("mutation { unlinkTrakt }", json!({})).await?;
        assert_eq!(gone, json!({"available": true, "account": null, "link": null}));
        trakt.wait_for("/oauth/revoke", 1).await?;
        for table in ["trakt_accounts", "trakt_items", "trakt_queue"] {
            let left = match table {
                "trakt_accounts" => server.look_up("SELECT user_id FROM trakt_accounts").await?,
                "trakt_items" => server.look_up("SELECT user_id FROM trakt_items").await?,
                _ => server.look_up("SELECT user_id FROM trakt_queue").await?,
            };
            assert_eq!(left, None, "{table}");
        }
        Ok(())
    })
    .await
}

/// PostgreSQL numbers an event when it is written, but shows it when its transaction ends.
/// The command line is a second program that writes events, so a later event can show first.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_event_that_shows_up_late_still_arrives() -> Result<()> {
    support::run_datastore_case(|config, root, engine| async move {
        if engine != DatastoreEngine::Postgres {
            return Ok(());
        }
        let database = config.datastore_url.clone().context("no database address")?;
        let server = Server::start(config, &root)?;
        let (receiver, address) = Receiver::start().await?;
        server.ask(CREATE, webhook(&address, &["server.problem"])).await?;
        // The first look at the log only remembers where it ends.
        let cursors = "SELECT CAST(COUNT(*) AS TEXT) FROM integration_cursors";
        eventually!("the first look", server.look_up(cursors).await?.filter(|count| count == "1"));

        let write = |title: &str| {
            let problem = json!({"code": "low_disk", "key": title, "title": title, "message": "Full"});
            sqlx::AssertSqlSafe(format!(
                "INSERT INTO event_log (event_id, topic, occurred_at_ms, payload_json)
                 VALUES ('{}', '{SERVER_PROBLEM_RAISED_TOPIC}', 1, '{problem}')",
                uuid::Uuid::now_v7()
            ))
        };
        let (early, late) = (write("Early"), write("Late"));
        let slow = run_datastore_future(async move {
            let mut slow = sqlx::PgConnection::connect(&database).await?;
            sqlx::query("BEGIN").execute(&mut slow).await?;
            sqlx::query(early).execute(&mut slow).await?;
            let mut quick = sqlx::PgConnection::connect(&database).await?;
            sqlx::query(late).execute(&mut quick).await?;
            Ok(slow)
        })?;
        // Both readers of the log look at it at least once meanwhile.
        tokio::time::sleep(Duration::from_secs(12)).await;
        run_datastore_future(async move {
            let mut slow = slow;
            Ok(drop(sqlx::query("COMMIT").execute(&mut slow).await?))
        })?;

        // The machine that runs the test may have problems of its own.
        let ours = |sent: &Received| {
            let summary = sent.json()["summary"].as_str()?.to_string();
            ["Problem: Early", "Problem: Late"].contains(&summary.as_str()).then_some(summary)
        };
        let told = eventually!("both problems", {
            let told = receiver.of_type("server.problem").iter().filter_map(ours).collect::<Vec<_>>();
            (told.len() == 2).then_some(told)
        });
        assert_eq!(told, ["Problem: Early", "Problem: Late"]);
        let alerts = "SELECT CAST(COUNT(DISTINCT title) AS TEXT) FROM notifications WHERE title IN ('Early', 'Late')";
        eventually!("both alerts", server.look_up(alerts).await?.filter(|count| count == "2"));
        Ok(())
    })
    .await
}
