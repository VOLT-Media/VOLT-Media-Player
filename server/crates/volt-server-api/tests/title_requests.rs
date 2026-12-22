//! Asking for movies and shows, with stand-ins for TMDB, Radarr and Sonarr and a server
//! that runs its real background work.

#[path = "../../volt-server-core/tests/support/datastore.rs"]
mod datastore_runtime;
mod support;

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, Method, Request, StatusCode, Uri};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::{Json, Router};
use datastore_runtime::run_datastore_future;
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::sync::watch;
use tower::ServiceExt;
use volt_model::identity::access::AssignableRole;
use volt_model::library::MediaSourceTechnicalDetails;
use volt_server_api::build_router;
use volt_server_core::identity::model::{CreateUserCommand, DeviceRegistration, SignInCommand};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::library::persistence::StoreLibraryRepository;
use volt_server_core::library::repository::LibraryRepository;
use volt_server_core::persistence::sql::runtime::StoreDatastore;
use volt_server_core::{App, AppConfig};

const TMDB_KEY: &str = "0123456789abcdef0123456789abcdef";
const SERVICE_KEY: &str = "radarr-and-sonarr-key";

const MINE: &str = "{ myTitleRequests }";
const DESK: &str = "{ titleRequestDesk }";
const SEARCH: &str = "query($q: String!) { searchRequestableTitles(query: $q) }";
const ASK: &str = "mutation($kind: TitleRequestKind!, $ref: String!) { requestTitle(kind: $kind, reference: $ref) }";
const WITHDRAW: &str = "mutation($id: String!) { withdrawTitleRequest(id: $id) }";
const APPROVE: &str =
    "mutation($id: String!, $send: Boolean! = true) { approveTitleRequest(id: $id, send: $send) }";
const DECLINE: &str =
    "mutation($id: String!, $reason: String) { declineTitleRequest(id: $id, reason: $reason) }";
const SEND: &str = "mutation($id: String!) { sendTitleRequest(id: $id) }";
const FINISH: &str = "mutation($id: String!) { finishTitleRequest(id: $id) }";
const REMOVE: &str = "mutation($id: String!) { removeTitleRequest(id: $id) }";
const CHECK: &str = "mutation($input: RequestServiceInput!) { checkRequestService(input: $input) }";
const SAVE: &str = "mutation($input: RequestServiceInput!) { saveRequestService(input: $input) }";
const UNLINK: &str = "mutation($kind: TitleRequestKind!) { removeRequestService(kind: $kind) }";
const ACCEPT: &str = "mutation($on: Boolean!) { setAcceptingTitleRequests(accepting: $on) }";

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

async fn listen(router: Router) -> Result<SocketAddr> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    tokio::spawn(async move { axum::serve(listener, router).await });
    Ok(address)
}

fn movie(id: i64) -> Option<Value> {
    let (title, date, certificate) = match id {
        101 => ("Desert Star", "2021-10-22", "12A"),
        102 => ("Desert Blood", "2020-01-01", "18"),
        103 => ("Desert Rain", "2019-01-01", ""),
        _ => return None,
    };
    Some(json!({
        "id": id, "title": title, "original_title": title, "release_date": date,
        "overview": format!("All about {title}."), "poster_path": null, "vote_count": 10,
        "popularity": 1.0, "external_ids": {"imdb_id": format!("tt{id:07}")},
        "release_dates": {"results": [{"iso_3166_1": "GB", "release_dates": [{"certification": certificate}]}]},
        "images": {"posters": [], "backdrops": [], "logos": []}
    }))
}

fn show() -> Value {
    json!({
        "id": 201, "name": "Desert Watch", "original_name": "Desert Watch",
        "first_air_date": "2018-01-05", "overview": "Guards in the sand.", "poster_path": null,
        "vote_count": 9, "popularity": 1.0, "seasons": [], "external_ids": {"tvdb_id": 303},
        "content_ratings": {"results": [{"iso_3166_1": "GB", "rating": "PG"}]},
        "images": {"posters": [], "backdrops": [], "logos": []}
    })
}

async fn tmdb(uri: Uri, Query(query): Query<HashMap<String, String>>) -> Response {
    let term = query
        .get("query")
        .map(|term| term.to_lowercase())
        .unwrap_or_default();
    let matching = |titles: Vec<Value>, name: &str| {
        let results: Vec<_> = titles
            .into_iter()
            .filter(|title| {
                title[name]
                    .as_str()
                    .is_some_and(|title| title.to_lowercase().contains(&term))
            })
            .collect();
        json!({"total_results": results.len(), "results": results})
    };
    let answer = match uri.path() {
        "/configuration" => Some(json!({})),
        "/search/movie" => Some(matching(
            [101, 102, 103].into_iter().filter_map(movie).collect(),
            "title",
        )),
        "/search/tv" => Some(matching(vec![show()], "name")),
        "/find/tt0000101" => Some(json!({"movie_results": [{"id": 101}], "tv_results": []})),
        "/tv/201" => Some(show()),
        path => path
            .strip_prefix("/movie/")
            .and_then(|id| id.parse().ok())
            .and_then(movie),
    };
    answer.map_or_else(
        || StatusCode::NOT_FOUND.into_response(),
        |answer| Json(answer).into_response(),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mood {
    Fine,
    /// Its own problem, which passes.
    Broken,
    /// Refuses new titles.
    Picky,
    /// Something else answers at that address.
    WebPage,
    Moved,
}

/// A Radarr or Sonarr that remembers what it was given.
#[derive(Clone)]
struct Service {
    name: &'static str,
    version: Arc<Mutex<&'static str>>,
    mood: Arc<Mutex<Mood>>,
    titles: Arc<Mutex<Vec<Value>>>,
    url: String,
}

impl Service {
    async fn start(name: &'static str) -> Result<Self> {
        let service = Self {
            name,
            version: Arc::new(Mutex::new("5.26.2.10099")),
            mood: Arc::new(Mutex::new(Mood::Fine)),
            titles: Arc::default(),
            url: String::new(),
        };
        // Behind a URL base, as many people run it.
        let router = Router::new()
            .fallback(Self::answer)
            .with_state(service.clone());
        let address = listen(router).await?;
        Ok(Self {
            url: format!("http://{address}/base"),
            ..service
        })
    }

    async fn answer(
        State(service): State<Self>,
        method: Method,
        uri: Uri,
        Query(query): Query<HashMap<String, String>>,
        headers: HeaderMap,
        body: Bytes,
    ) -> Response {
        match *service.mood.lock() {
            Mood::Broken => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
            Mood::WebPage => return Html("<h1>Hello</h1>").into_response(),
            Mood::Moved => return Redirect::permanent("http://example.com/").into_response(),
            Mood::Fine | Mood::Picky => {}
        }
        if headers
            .get("x-api-key")
            .is_none_or(|key| key != SERVICE_KEY)
        {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        let Some(path) = uri.path().strip_prefix("/base/api/v3/") else {
            return StatusCode::NOT_FOUND.into_response();
        };
        let known = |field: &str| {
            let titles = service.titles.lock();
            let found: Vec<_> = titles
                .iter()
                .filter(|title| {
                    query
                        .get(field)
                        .is_none_or(|id| title[field].to_string() == *id)
                })
                .cloned()
                .collect();
            json!(found)
        };
        let answer = match (method.as_str(), path) {
            ("GET", "system/status") => {
                json!({"appName": service.name, "version": *service.version.lock()})
            }
            ("GET", "qualityprofile") => {
                json!([{"id": 4, "name": "HD-1080p"}, {"id": 6, "name": "Any"}])
            }
            ("GET", "rootfolder") => {
                json!([{"path": "/media/new", "accessible": true, "freeSpace": 5_000_000}])
            }
            ("GET", "movie/lookup/tmdb") if query["tmdbId"] == "101" => {
                json!({"title": "Desert Star", "tmdbId": 101, "titleSlug": "101", "images": []})
            }
            ("GET", "series/lookup") if query["term"] == "tvdb:303" => {
                json!([{"title": "Desert Watch", "tvdbId": 303, "seasons": [{"seasonNumber": 1, "monitored": false}]}])
            }
            ("GET", "series/lookup") => json!([]),
            ("GET", "movie") => known("tmdbId"),
            ("GET", "series") => known("tvdbId"),
            ("POST", "movie" | "series") => {
                if *service.mood.lock() == Mood::Picky {
                    let errors = json!([{"propertyName": "RootFolderPath", "errorMessage": "Root folder is missing."}]);
                    return (StatusCode::BAD_REQUEST, Json(errors)).into_response();
                }
                let title: Value = serde_json::from_slice(&body).unwrap_or_default();
                service.titles.lock().push(title.clone());
                return (StatusCode::CREATED, Json(title)).into_response();
            }
            _ => return StatusCode::NOT_FOUND.into_response(),
        };
        Json(answer).into_response()
    }

    fn input(&self, kind: &str) -> Value {
        json!({"input": {
            "kind": kind, "url": self.url, "apiKey": SERVICE_KEY, "allowHomeNetwork": true,
            "qualityProfileId": 4, "rootFolder": "/media/new"
        }})
    }
}

fn datastore(app: &App) -> Result<StoreDatastore> {
    if let Some(sqlite) = app.datastore().sqlite_services() {
        return Ok(sqlite.datastore());
    }
    let postgres = app
        .datastore()
        .postgres_services()
        .context("no datastore")?;
    Ok(postgres.datastore())
}

struct Server {
    app: Arc<App>,
    router: Router,
    owner: String,
    client: String,
    root: PathBuf,
    port: u16,
    _shutdown: watch::Sender<bool>,
}

impl Server {
    async fn start(mut config: AppConfig, root: &Path) -> Result<Self> {
        let address = listen(Router::new().fallback(tmdb)).await?;
        config.tmdb_base_url = Some(format!("http://{address}"));
        config.tmdb_image_base_url = Some(format!("http://{address}/images"));
        let port = config.listen_addr.port();
        let app = Arc::new(App::new(config)?);
        let owner = support::owner_access_token(&app, "owner-browser")?;
        let client = support::approved_client_token(&app)?;
        let router = build_router(app.clone())
            .layer(MockConnectInfo(SocketAddr::from(([127, 0, 0, 1], 8096))));
        let (shutdown, stopped) = watch::channel(false);
        let server = Self {
            app,
            router,
            owner,
            client,
            root: root.to_path_buf(),
            port,
            _shutdown: shutdown,
        };
        server.app.spawn_server_background_tasks(stopped);
        Ok(server)
    }

    async fn look_up_titles_on_tmdb(&self) -> Result<()> {
        self.ask(
            "mutation($key: String) { setTmdbApiKey(key: $key) { tmdbReady } }",
            json!({"key": TMDB_KEY}),
        )
        .await?;
        Ok(())
    }

    /// Makes a library and scans it. Answers with its id.
    fn add_library(&self, name: &str, kind: &str, file: &str) -> Result<String> {
        let folder = self.root.join(name);
        let path = folder.join(file);
        std::fs::create_dir_all(path.parent().context("folder")?)?;
        std::fs::write(path, file.as_bytes())?;
        let actor = self.app.authenticate_access_token(&self.owner, false)?;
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
            "duration_ms": 90_000, "audio_tracks": [], "subtitle_tracks": [],
            "attachment_tracks": [], "chapters": []
        }))?;
        for candidate in self
            .app
            .library_ingest_candidates(&actor, Some(library.id))?
        {
            StoreLibraryRepository::new(datastore(&self.app)?)
                .apply_probe_success(candidate.media_source.id, &details)?;
        }
        tokio::task::block_in_place(|| self.app.resolve_pending_library_metadata(&actor, 50))?;
        Ok(library.id.to_string())
    }

    /// Adds somebody. Answers with their id and access token.
    fn person(&self, name: &str) -> Result<(String, String)> {
        let actor = self.app.authenticate_access_token(&self.owner, false)?;
        let user = self.app.create_user_as_with_action(
            &self.app.http_action_context(false),
            &actor,
            CreateUserCommand {
                username: name.to_lowercase(),
                display_name: name.to_string(),
                password: "secret-password".to_string(),
                role: AssignableRole::User,
            },
        )?;
        let token = self
            .app
            .sign_in(SignInCommand {
                username: name.to_lowercase(),
                password: "secret-password".to_string(),
                device: DeviceRegistration {
                    client_device_id: format!("{name}-browser"),
                    name: format!("{name}'s browser"),
                    platform: "web".to_string(),
                },
                request_is_remote: false,
            })?
            .access_token;
        Ok((user.profile.id.to_string(), token))
    }

    async fn share(&self, library: &str, user: &str) -> Result<()> {
        self.execute(format!(
            "INSERT INTO scoped_entitlements (user_id, resource_kind, resource_id, entitlement)
             VALUES ('{user}', 'library', '{library}', 'browse') ON CONFLICT DO NOTHING"
        ))
        .await
    }

    async fn unshare(&self, library: &str, user: &str) -> Result<()> {
        self.execute(format!(
            "DELETE FROM scoped_entitlements WHERE user_id = '{user}' AND resource_id = '{library}'"
        ))
        .await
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

    async fn send(&self, token: &str, method: &str, uri: &str, body: Value) -> Result<Value> {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json")
            .header("x-volt-client", &self.client)
            .header("authorization", format!("Bearer {token}"))
            .body(Body::from(body.to_string()))?;
        let response = self.router.clone().oneshot(request).await?;
        Ok(
            serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await?)
                .unwrap_or_default(),
        )
    }

    /// The only field of a query that has to succeed.
    async fn ask_as(&self, token: &str, query: &str, variables: Value) -> Result<Value> {
        let answer = self
            .send(
                token,
                "POST",
                "/graphql",
                json!({"query": query, "variables": variables}),
            )
            .await?;
        ensure!(answer["errors"].is_null(), "{answer:#}");
        let data = answer["data"].as_object().context("no data")?;
        Ok(data.values().next().context("no field")?.clone())
    }

    async fn ask(&self, query: &str, variables: Value) -> Result<Value> {
        self.ask_as(&self.owner, query, variables).await
    }

    /// The message of a query that has to fail.
    async fn refused_as(&self, token: &str, query: &str, variables: Value) -> Result<String> {
        let answer = self
            .send(
                token,
                "POST",
                "/graphql",
                json!({"query": query, "variables": variables}),
            )
            .await?;
        Ok(answer["errors"][0]["message"]
            .as_str()
            .with_context(|| format!("{answer:#}"))?
            .to_string())
    }

    async fn refused(&self, query: &str, variables: Value) -> Result<String> {
        self.refused_as(&self.owner, query, variables).await
    }

    async fn mine(&self, token: &str) -> Result<Vec<Value>> {
        let answer = self.ask_as(token, MINE, json!({})).await?;
        answer["requests"].as_array().cloned().context("requests")
    }

    async fn desk(&self) -> Result<Vec<Value>> {
        let answer = self.ask(DESK, json!({})).await?;
        answer["requests"].as_array().cloned().context("requests")
    }

    /// The titles a search finds, best first.
    async fn found(&self, token: &str, query: &str) -> Result<Vec<Value>> {
        let answer = self.ask_as(token, SEARCH, json!({"q": query})).await?;
        answer.as_array().cloned().context("titles")
    }

    /// Waits for an unread alert about a request.
    async fn alert(&self, token: &str, title: &str) -> Result<Value> {
        Ok(eventually!(
            title,
            self.alerts(token)
                .await?
                .into_iter()
                .find(|alert| { alert["title"] == title && alert["read"] == false })
        ))
    }

    async fn alerts(&self, token: &str) -> Result<Vec<Value>> {
        let inbox = self
            .send(token, "GET", "/api/volt/notifications", json!({}))
            .await?;
        let alerts = inbox["notifications"]
            .as_array()
            .with_context(|| format!("{inbox:#}"))?;
        Ok(alerts
            .iter()
            .filter(|alert| alert["kind"] == "request")
            .cloned()
            .collect())
    }
}

fn names(titles: &[Value]) -> Vec<&str> {
    titles
        .iter()
        .filter_map(|title| title["title"].as_str())
        .collect()
}

fn star() -> Value {
    json!({"kind": "MOVIE", "ref": "tmdb:101"})
}

fn watch_show() -> Value {
    json!({"kind": "SERIES", "ref": "tmdb:201"})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_request_is_answered_and_its_arrival_is_announced() -> Result<()> {
    support::run_datastore_case(|config, root, _| async move {
        let server = Server::start(config, &root).await?;
        let (_, robin) = server.person("Robin")?;
        let (sam_id, sam) = server.person("Sam")?;

        // Without a source there is nothing to look titles up in.
        assert_eq!(server.ask(MINE, json!({})).await?["canSearch"], false);
        assert!(
            server
                .refused_as(&robin, SEARCH, json!({"q": "desert"}))
                .await?
                .contains("can’t look up titles")
        );
        server.look_up_titles_on_tmdb().await?;

        let found = server.found(&robin, "desert").await?;
        assert_eq!(
            names(&found),
            ["Desert Star", "Desert Watch", "Desert Blood", "Desert Rain"]
        );
        assert_eq!(found[0]["reference"], "tmdb:101");
        assert_eq!(
            (&found[0]["year"], &found[0]["state"], &found[0]["itemRef"]),
            (&json!(2021), &Value::Null, &Value::Null)
        );
        assert_eq!(
            names(&server.found(&robin, "tmdb:102").await?),
            ["Desert Blood"]
        );
        assert!(server.found(&robin, "  ").await?.is_empty());

        assert_eq!(server.ask_as(&robin, ASK, star()).await?, "waiting");
        assert_eq!(
            server.found(&robin, "desert star").await?[0]["state"],
            "waiting"
        );
        // The same title under another id is the same request.
        let by_imdb = json!({"kind": "MOVIE", "ref": "imdb:tt0000101"});
        assert_eq!(server.ask_as(&sam, ASK, by_imdb).await?, "waiting");
        let asked = server.desk().await?;
        assert_eq!(names(&asked), ["Desert Star"]);
        assert_eq!(asked[0]["people"][0]["name"], "Robin");
        assert_eq!(asked[0]["people"][1]["name"], "Sam");
        assert_eq!(asked[0]["overview"], "All about Desert Star.");
        let id = asked[0]["id"].clone();

        let alert = server
            .alert(&server.owner, "Sam asks for Desert Star (2021)")
            .await?;
        assert_eq!(alert["link"], "/admin/requests");

        // Nobody but the owner answers, and nobody sees who else asked.
        for (query, variables) in [
            (APPROVE, json!({"id": id})),
            (DECLINE, json!({"id": id})),
            (SEND, json!({"id": id})),
            (FINISH, json!({"id": id})),
            (REMOVE, json!({"id": id})),
            (DESK, json!({})),
            (ACCEPT, json!({"on": false})),
            (UNLINK, json!({"kind": "MOVIE"})),
        ] {
            server.refused_as(&robin, query, variables).await?;
        }
        assert!(!server.mine(&robin).await?[0].to_string().contains("Sam"));

        server.ask(APPROVE, json!({"id": id})).await?;
        for token in [&robin, &sam] {
            assert_eq!(
                server.alert(token, "Approved: Desert Star").await?["link"],
                "/player/requests"
            );
            assert_eq!(server.mine(token).await?[0]["state"], "approved");
        }
        assert!(
            server
                .alerts(&server.owner)
                .await?
                .iter()
                .all(|alert| alert["read"] == true)
        );
        assert!(
            server
                .refused(APPROVE, json!({"id": id}))
                .await?
                .contains("already been answered")
        );
        assert!(
            server
                .refused_as(&robin, WITHDRAW, json!({"id": id}))
                .await?
                .contains("already been answered")
        );

        // It arrives in a library that only Robin can see.
        let library = server.add_library(
            "films",
            "movies",
            "Desert Star (2021)/Desert Star (2021).mp4",
        )?;
        server.unshare(&library, &sam_id).await?;
        let robin_id = asked[0]["people"][0]["userId"].as_str().context("id")?;
        server.share(&library, robin_id).await?;
        let arrived = eventually!("arrival", {
            let request = server.mine(&robin).await?.remove(0);
            (request["state"] == "arrived").then_some(request)
        });
        let item = arrived["itemRef"].as_str().context("item")?;
        assert!(item.starts_with("movie:"), "{item}");
        let alert = server
            .alert(&robin, "Your request is here: Desert Star")
            .await?;
        assert_eq!(alert["link"], format!("/player/open/{item}"));
        assert_eq!(
            server.found(&robin, "desert star").await?[0]["itemRef"],
            item
        );
        assert!(
            server
                .refused_as(&robin, ASK, star())
                .await?
                .contains("can watch this already")
        );

        // Sam isn't told, and learns nothing about the other library.
        assert_eq!(server.mine(&sam).await?[0]["state"], "approved");
        assert_eq!(
            server.found(&sam, "desert star").await?[0]["itemRef"],
            Value::Null
        );
        let people = server.desk().await?[0]["people"].clone();
        assert_eq!(
            (&people[0]["arrived"], &people[0]["cannotSeeIt"]),
            (&json!(true), &json!(false))
        );
        assert_eq!(
            (&people[1]["arrived"], &people[1]["cannotSeeIt"]),
            (&json!(false), &json!(true))
        );
        server.share(&library, &sam_id).await?;
        assert_eq!(server.mine(&sam).await?[0]["state"], "arrived");
        server
            .alert(&sam, "Your request is here: Desert Star")
            .await?;

        server.ask(REMOVE, json!({"id": id})).await?;
        assert!(server.desk().await?.is_empty());
        assert!(server.mine(&sam).await?.is_empty());
        Ok(())
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn requests_can_be_declined_withdrawn_and_turned_off() -> Result<()> {
    support::run_datastore_case(|config, root, _| async move {
        let server = Server::start(config, &root).await?;
        server.look_up_titles_on_tmdb().await?;
        let (_, robin) = server.person("Robin")?;
        let (_, sam) = server.person("Sam")?;

        server.ask_as(&robin, ASK, star()).await?;
        let id = server.desk().await?[0]["id"].clone();
        assert!(
            server
                .refused_as(&sam, WITHDRAW, json!({"id": id}))
                .await?
                .contains("no longer exists")
        );
        server
            .alert(&server.owner, "Robin asks for Desert Star (2021)")
            .await?;
        server.ask_as(&robin, WITHDRAW, json!({"id": id})).await?;
        assert!(server.desk().await?.is_empty());
        eventually!("the owner's alert is settled", {
            let alerts = server.alerts(&server.owner).await?;
            alerts
                .iter()
                .all(|alert| alert["read"] == true)
                .then_some(())
        });

        server.ask_as(&robin, ASK, watch_show()).await?;
        let id = server.desk().await?[0]["id"].clone();
        assert!(
            server
                .refused(DECLINE, json!({"id": id, "reason": "x".repeat(301)}))
                .await?
                .contains("at most 300")
        );
        server
            .ask(DECLINE, json!({"id": id, "reason": " Too long for us. "}))
            .await?;
        assert_eq!(
            server.alert(&robin, "Declined: Desert Watch").await?["body"],
            "Too long for us."
        );
        assert_eq!(server.mine(&robin).await?[0]["reason"], "Too long for us.");
        assert!(
            server
                .refused_as(&robin, ASK, watch_show())
                .await?
                .contains("already declined")
        );
        // Somebody else may still ask, and the owner may change their mind.
        assert_eq!(server.ask_as(&sam, ASK, watch_show()).await?, "waiting");
        server.ask(DECLINE, json!({"id": id})).await?;
        server.ask(APPROVE, json!({"id": id})).await?;
        server.alert(&robin, "Approved: Desert Watch").await?;

        // VOLT doesn't recognise every file, so the owner can say that it's here.
        server.ask(FINISH, json!({"id": id})).await?;
        assert_eq!(
            server
                .alert(&sam, "Your request is here: Desert Watch")
                .await?["link"],
            "/player/requests"
        );
        assert!(
            server
                .refused(FINISH, json!({"id": id}))
                .await?
                .contains("already been told")
        );

        // The owner's own requests need no answer and no alert.
        assert_eq!(server.ask(ASK, star()).await?, "approved");
        assert!(
            !server
                .alerts(&server.owner)
                .await?
                .iter()
                .any(|alert| alert["title"] == "Approved: Desert Star")
        );

        server.ask(ACCEPT, json!({"on": false})).await?;
        assert_eq!(
            server.ask_as(&robin, MINE, json!({})).await?["accepting"],
            false
        );
        assert!(
            server
                .refused_as(&robin, SEARCH, json!({"q": "desert"}))
                .await?
                .contains("isn’t taking requests")
        );
        assert!(
            server
                .refused_as(&robin, ASK, star())
                .await?
                .contains("isn’t taking requests")
        );
        server.found(&server.owner, "desert").await?;
        Ok(())
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn age_limits_apply_to_what_can_be_asked_for() -> Result<()> {
    support::run_datastore_case(|config, root, _| async move {
        let server = Server::start(config, &root).await?;
        server.look_up_titles_on_tmdb().await?;
        let (id, kim) = server.person("Kim")?;
        server
            .ask(
                "mutation($id: ID!) { setAccountProfile(input: {userId: $id, ageGroup: YOUNGER_TEEN}) { ageGroup } }",
                json!({"id": id}),
            )
            .await?;
        // The 18 and the one without a rating are left out.
        assert_eq!(names(&server.found(&kim, "desert").await?), ["Desert Star", "Desert Watch"]);
        for id in ["102", "103"] {
            assert!(server.found(&kim, &format!("tmdb:{id}")).await?.is_empty());
            let asked = json!({"kind": "MOVIE", "ref": format!("tmdb:{id}")});
            assert!(server.refused_as(&kim, ASK, asked).await?.contains("not found"));
        }
        assert_eq!(server.ask_as(&kim, ASK, star()).await?, "waiting");
        Ok(())
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn approved_requests_reach_radarr_and_sonarr() -> Result<()> {
    support::run_datastore_case(|config, root, _| async move {
        let server = Server::start(config, &root).await?;
        server.look_up_titles_on_tmdb().await?;
        let (_, robin) = server.person("Robin")?;
        let radarr = Service::start("Radarr").await?;
        let sonarr = Service::start("Sonarr").await?;

        let offered = server.ask(CHECK, radarr.input("MOVIE")).await?;
        assert_eq!(
            offered,
            json!({
                "version": "5.26.2.10099",
                "qualityProfiles": [{"id": 4, "name": "HD-1080p"}, {"id": 6, "name": "Any"}],
                "rootFolders": [{"path": "/media/new", "freeBytes": 5_000_000}]
            })
        );
        server
            .refused_as(&robin, CHECK, radarr.input("MOVIE"))
            .await?;
        server
            .refused_as(&robin, SAVE, radarr.input("MOVIE"))
            .await?;

        // What can go wrong, in the owner's words.
        let changed = |field: &str, value: Value| {
            let mut input = radarr.input("MOVIE");
            input["input"][field] = value;
            input
        };
        let itself = format!("http://127.0.0.1:{}", server.port);
        for (input, says) in [
            (
                changed("apiKey", json!("wrong")),
                "didn’t accept the API key",
            ),
            (changed("apiKey", Value::Null), "Enter the API key"),
            (
                changed("url", json!(radarr.url.replace("/base", ""))),
                "isn’t Radarr",
            ),
            (changed("url", json!(sonarr.url)), "That is Sonarr"),
            (changed("url", json!("radarr")), ""),
            (changed("url", json!(itself)), "VOLT server itself"),
            (changed("url", json!("http://169.254.169.254")), ""),
            (changed("allowHomeNetwork", json!(false)), ""),
            (
                changed("monitor", json!("everything")),
                "Choose what to look for",
            ),
        ] {
            let message = server.refused(CHECK, input).await?;
            assert!(message.contains(says), "{message}");
        }
        for (mood, says) in [
            (Mood::WebPage, "isn’t Radarr"),
            (Mood::Moved, "another address"),
            (Mood::Broken, "HTTP 503"),
        ] {
            *radarr.mood.lock() = mood;
            let message = server.refused(CHECK, radarr.input("MOVIE")).await?;
            assert!(message.contains(says), "{message}");
        }
        *radarr.mood.lock() = Mood::Fine;
        *sonarr.version.lock() = "3.0.10.1567";
        assert!(
            server
                .refused(CHECK, sonarr.input("SERIES"))
                .await?
                .contains("needs Sonarr 4")
        );
        *sonarr.version.lock() = "4.0.15.2941";
        assert!(
            server
                .refused(SAVE, changed("qualityProfileId", json!(9)))
                .await?
                .contains("quality profile")
        );
        assert!(
            server
                .refused(SAVE, changed("rootFolder", json!("/etc")))
                .await?
                .contains("folder")
        );

        server.ask(SAVE, radarr.input("MOVIE")).await?;
        // The saved key works on its own, but only for the address it was entered for.
        server.ask(SAVE, changed("apiKey", Value::Null)).await?;
        let mut elsewhere = changed("apiKey", Value::Null);
        elsewhere["input"]["url"] = json!(sonarr.url);
        assert!(
            server
                .refused(CHECK, elsewhere)
                .await?
                .contains("Enter the API key")
        );
        let mut input = sonarr.input("SERIES");
        input["input"]["monitor"] = json!("firstSeason");
        server.ask(SAVE, input).await?;
        let desk = server.ask(DESK, json!({})).await?;
        assert_eq!(desk["services"].as_array().context("services")?.len(), 2);
        assert!(!desk.to_string().contains(SERVICE_KEY));

        server.ask_as(&robin, ASK, star()).await?;
        server.ask_as(&robin, ASK, watch_show()).await?;
        for request in server.desk().await? {
            assert_eq!(request["sendState"], Value::Null);
            server.ask(APPROVE, json!({"id": request["id"]})).await?;
        }
        eventually!("both are sent", {
            server
                .desk()
                .await?
                .iter()
                .all(|request| request["sendState"] == "sent")
                .then_some(())
        });
        let film = radarr.titles.lock().clone();
        assert_eq!(film.len(), 1);
        assert_eq!(
            film[0],
            json!({
                "title": "Desert Star", "tmdbId": 101, "titleSlug": "101", "images": [],
                "qualityProfileId": 4, "rootFolderPath": "/media/new", "monitored": true,
                "minimumAvailability": "released",
                "addOptions": {"monitor": "movieOnly", "searchForMovie": true}
            })
        );
        let show = sonarr.titles.lock().clone();
        assert_eq!(
            show[0]["addOptions"],
            json!({"monitor": "firstSeason", "searchForMissingEpisodes": true})
        );
        assert_eq!(
            (&show[0]["seasonFolder"], &show[0]["qualityProfileId"]),
            (&json!(true), &json!(4))
        );

        // Asking again for something that Radarr has already must not add it twice.
        let resent = || {
            let server = &server;
            async move {
                for request in server.desk().await? {
                    server.ask(REMOVE, json!({"id": request["id"]})).await?;
                }
                server.ask(ASK, star()).await?;
                let request = eventually!("an outcome", {
                    let request = server.desk().await?.remove(0);
                    (!request["sendNote"].is_null()).then_some(request)
                });
                anyhow::Ok(request)
            }
        };
        let request = resent().await?;
        assert_eq!(
            (&request["sendState"], &request["sendNote"]),
            (&json!("sent"), &json!("Radarr already had it."))
        );
        assert_eq!(radarr.titles.lock().len(), 1);
        radarr.titles.lock()[0]["monitored"] = json!(false);
        assert!(
            resent().await?["sendNote"]
                .as_str()
                .context("note")?
                .contains("isn’t looking for it")
        );

        // A passing problem is tried again later, and sooner when the owner asks.
        radarr.titles.lock().clear();
        *radarr.mood.lock() = Mood::Broken;
        let request = resent().await?;
        assert_eq!(request["sendState"], "waiting");
        assert!(request["nextSendAtMs"].is_i64());
        *radarr.mood.lock() = Mood::Picky;
        server.ask(SEND, json!({"id": request["id"]})).await?;
        let failed = eventually!("it fails for good", {
            let request = server.desk().await?.remove(0);
            (request["sendState"] == "failed").then_some(request)
        });
        assert_eq!(failed["sendNote"], "Radarr said: Root folder is missing.");
        let alert = server
            .alert(&server.owner, "Radarr didn’t get Desert Star")
            .await?;
        assert_eq!(alert["body"], "Radarr said: Root folder is missing.");
        *radarr.mood.lock() = Mood::Fine;
        server.ask(SEND, json!({"id": request["id"]})).await?;
        eventually!(
            "it is sent",
            (server.desk().await?[0]["sendState"] == "sent").then_some(())
        );
        assert!(
            server
                .refused(SEND, json!({"id": request["id"]}))
                .await?
                .contains("hasn’t been sent yet")
        );

        // Without a link, approving is only a yes.
        server.ask(UNLINK, json!({"kind": "SERIES"})).await?;
        assert_eq!(server.ask(ASK, watch_show()).await?, "approved");
        let request = server
            .desk()
            .await?
            .into_iter()
            .find(|request| request["kind"] == "series")
            .context("show")?;
        assert_eq!(request["sendState"], Value::Null);
        assert!(
            server
                .refused(SEND, json!({"id": request["id"]}))
                .await?
                .contains("Link Sonarr first")
        );
        Ok(())
    })
    .await
}
