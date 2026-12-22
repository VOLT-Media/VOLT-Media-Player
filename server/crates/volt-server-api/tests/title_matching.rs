//! The "Titles & artwork" page and cast lists, against a stand-in for TMDB.

mod support;

use std::net::SocketAddr;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use anyhow::{Context, Result, ensure};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::{HeaderMap, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Value, json};
use tower::ServiceExt;
use volt_model::identity::access::AssignableRole;
use volt_model::library::MediaSourceTechnicalDetails;
use volt_server_api::build_router;
use volt_server_core::identity::model::{CreateUserCommand, DeviceRegistration, SignInCommand};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::library::persistence::StoreLibraryRepository;
use volt_server_core::library::repository::LibraryRepository;
use volt_server_core::{App, AppConfig};

const KEY: &str = "0123456789abcdef0123456789abcdef";

#[derive(Clone)]
struct Tmdb {
    poster: Vec<u8>,
    other_poster: Vec<u8>,
    down: Arc<AtomicBool>,
    load: Arc<Load>,
}

/// What the stand-in saw of the "Film N" titles.
#[derive(Default)]
struct Load {
    now: AtomicUsize,
    most: AtomicUsize,
    refused: AtomicBool,
}

fn picture(color: &str, size: &str) -> Result<Vec<u8>> {
    let output = Command::new("ffmpeg")
        .args(["-v", "error", "-f", "lavfi", "-i"])
        .arg(format!("color={color}:s={size}"))
        .args(["-frames:v", "1", "-f", "image2pipe", "-c:v", "png", "-"])
        .output()?;
    ensure!(output.status.success(), "ffmpeg could not draw a picture");
    Ok(output.stdout)
}

fn movie(id: i64) -> Option<Value> {
    let (title, date, path) = match id {
        884 => ("Crash", "1996-07-17", "/crash-1996.jpg"),
        1640 => ("Crash", "2005-05-06", "/crash-2004.jpg"),
        603 => ("The Matrix", "1999-03-31", "/matrix.jpg"),
        _ => return None,
    };
    Some(json!({
        "id": id, "title": title, "original_title": title, "release_date": date,
        "overview": format!("{title} from {}", &date[..4]), "poster_path": path,
        "backdrop_path": "/backdrop.jpg", "vote_count": 5000, "vote_average": 8.2, "popularity": 20.0,
        "genres": [{"id": 18, "name": "Drama"}], "runtime": 100,
        "external_ids": {"imdb_id": format!("tt{id:07}")},
        "images": {
            "posters": [
                {"file_path": path, "iso_639_1": "en", "width": 2000, "height": 3000},
                {"file_path": "/other.jpg", "iso_639_1": null, "width": 2000, "height": 3000}
            ],
            "backdrops": [{"file_path": "/backdrop.jpg", "iso_639_1": null, "width": 1920, "height": 1080}],
            "logos": []
        }
    }))
}

/// One of many made-up films. Their ids start with 9.
fn film(number: &str) -> Value {
    json!({
        "id": format!("9{number}").parse::<i64>().unwrap_or_default(),
        "title": format!("Film {number}"), "original_title": format!("Film {number}"),
        "release_date": "2001-01-01", "overview": "One of many.",
        "poster_path": format!("/film-{number}.jpg"), "vote_count": 10, "popularity": 1.0,
        "images": {"posters": [], "backdrops": [], "logos": []}
    })
}

fn show() -> Value {
    json!({
        "id": 2224, "name": "The Daily Desk", "original_name": "The Daily Desk",
        "first_air_date": "2015-01-05", "overview": "News, nightly.",
        "poster_path": "/desk.jpg", "backdrop_path": "/backdrop.jpg",
        "vote_count": 900, "popularity": 30.0, "episode_run_time": [30],
        "seasons": [
            {"season_number": 4, "air_date": "2018-01-08"},
            {"season_number": 5, "air_date": "2019-01-07"}
        ],
        "external_ids": {"tvdb_id": 71256},
        "images": {"posters": [], "backdrops": [], "logos": []},
        "season/5": {"episodes": [
            {"id": 9001, "episode_number": 29, "name": "A guest arrives", "air_date": "2019-03-05"},
            {"id": 9002, "episode_number": 30, "name": "The day after", "air_date": "2019-03-06"}
        ]}
    })
}

async fn tmdb_api(
    State(tmdb): State<Tmdb>,
    UrlPath(path): UrlPath<String>,
    Query(query): Query<std::collections::HashMap<String, String>>,
    _headers: HeaderMap,
) -> Response {
    if query.get("api_key").map(String::as_str) != Some(KEY) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if tmdb.down.load(Ordering::SeqCst) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    if let Some(id) = path.strip_prefix("movie/9") {
        let load = &tmdb.load;
        load.most
            .fetch_max(load.now.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        load.now.fetch_sub(1, Ordering::SeqCst);
        if !load.refused.swap(true, Ordering::SeqCst) {
            return (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "1")]).into_response();
        }
        return Json(film(id)).into_response();
    }
    if let Some(number) = query.get("query").and_then(|term| term.strip_prefix("Film ")) {
        return Json(json!({"total_results": 1, "results": [film(number)]})).into_response();
    }
    let year = query.get("year").map(String::as_str);
    let term = query.get("query").map(|term| term.to_lowercase());
    let page = |results: Vec<Value>| json!({"total_results": results.len(), "results": results});
    let person = json!({
        "id": 500, "name": "Alex Rowan", "profile_path": "/alex.jpg",
        "biography": "An actor.", "birthday": "1970-01-02", "place_of_birth": "Leeds"
    });
    let answer = match path.as_str() {
        "configuration" => Some(json!({})),
        "search/movie" => {
            let term = term.unwrap_or_default();
            let found = [1640, 884, 603]
                .into_iter()
                .filter_map(movie)
                .filter(|movie| {
                    movie["title"]
                        .as_str()
                        .is_some_and(|title| term.contains(&title.to_lowercase()))
                })
                .filter(|movie| {
                    year.is_none_or(|year| {
                        movie["release_date"]
                            .as_str()
                            .is_some_and(|date| date.starts_with(year))
                    })
                })
                .collect();
            Some(page(found))
        }
        "search/tv" => Some(page(
            term.filter(|term| term.contains("daily desk"))
                .map(|_| show())
                .into_iter()
                .collect(),
        )),
        "find/tt0000603" => Some(json!({"movie_results": [{"id": 603}], "tv_results": []})),
        "tv/2224" => Some(show()),
        "movie/603/credits" | "movie/884/credits" => Some(json!({
            "cast": [{"id": 500, "name": "Alex Rowan", "profile_path": "/alex.jpg", "character": "Lead", "order": 0}],
            "crew": [{"id": 501, "name": "Sam Vale", "profile_path": null, "job": "Director", "department": "Directing"}]
        })),
        "person/500" => Some(person),
        "movie/884/images" => movie(884).map(|movie| movie["images"].clone()),
        path => path
            .strip_prefix("movie/")
            .and_then(|id| id.parse().ok())
            .and_then(movie),
    };
    match answer {
        Some(answer) => Json(answer).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn tmdb_image(
    State(tmdb): State<Tmdb>,
    UrlPath((_size, name)): UrlPath<(String, String)>,
) -> Response {
    let picture = if name == "other.jpg" {
        tmdb.other_poster
    } else {
        tmdb.poster
    };
    ([("content-type", "image/png")], picture).into_response()
}

/// Starts the stand-in and points `config` at it.
async fn start_tmdb(config: &mut AppConfig) -> Result<Tmdb> {
    let tmdb = Tmdb {
        poster: picture("red", "600x900")?,
        other_poster: picture("blue", "600x900")?,
        down: Arc::default(),
        load: Arc::default(),
    };
    let router = Router::new()
        .route("/3/{*path}", get(tmdb_api))
        .route("/images/{size}/{name}", get(tmdb_image))
        .with_state(tmdb.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let origin = format!("http://{}", listener.local_addr()?);
    tokio::spawn(async move { axum::serve(listener, router).await });
    config.smg_base_url = None;
    config.tmdb_base_url = Some(format!("{origin}/3"));
    config.tmdb_image_base_url = Some(format!("{origin}/images"));
    Ok(tmdb)
}

fn repository(app: &App) -> Result<StoreLibraryRepository> {
    if let Some(sqlite) = app.datastore().sqlite_services() {
        return Ok(StoreLibraryRepository::new(sqlite.datastore()));
    }
    let postgres = app
        .datastore()
        .postgres_services()
        .context("no datastore")?;
    Ok(StoreLibraryRepository::new(postgres.datastore()))
}

struct Server {
    app: Arc<App>,
    router: Router,
    owner: String,
    client: String,
}

impl Server {
    fn start(config: AppConfig) -> Result<Self> {
        let app = Arc::new(App::new(config)?);
        let owner = support::owner_access_token(&app, "owner-browser")?;
        let client = support::approved_client_token(&app)?;
        let router = build_router(app.clone())
            .layer(MockConnectInfo(SocketAddr::from(([127, 0, 0, 1], 8096))));
        Ok(Self {
            app,
            router,
            owner,
            client,
        })
    }

    async fn send(
        &self,
        token: &str,
        method: &str,
        uri: &str,
        kind: &str,
        body: Vec<u8>,
    ) -> Result<(StatusCode, Vec<u8>)> {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", kind)
            .header("x-volt-client", &self.client)
            .header("authorization", format!("Bearer {token}"))
            .body(Body::from(body))?;
        let response = self.router.clone().oneshot(request).await?;
        let status = response.status();
        Ok((
            status,
            to_bytes(response.into_body(), usize::MAX).await?.to_vec(),
        ))
    }

    async fn ask_as(&self, token: &str, query: &str, variables: Value) -> Result<Value> {
        let body = serde_json::to_vec(&json!({"query": query, "variables": variables}))?;
        let (_, body) = self
            .send(token, "POST", "/graphql", "application/json", body)
            .await?;
        Ok(serde_json::from_slice(&body)?)
    }

    /// The data of a query that has to succeed.
    async fn ask(&self, query: &str, variables: Value) -> Result<Value> {
        let answer = self.ask_as(&self.owner, query, variables).await?;
        ensure!(answer["errors"].is_null(), "{answer:#}");
        Ok(answer["data"].clone())
    }

    /// The message of a query that has to fail.
    async fn refused(&self, query: &str, variables: Value) -> Result<String> {
        let answer = self.ask_as(&self.owner, query, variables).await?;
        Ok(answer["errors"][0]["message"]
            .as_str()
            .context("expected an error")?
            .to_string())
    }

    async fn save_key(&self) -> Result<Value> {
        self.ask(
            "mutation($key: String) { setTmdbApiKey(key: $key) { tmdbReady tmdbKeySource } }",
            json!({"key": KEY}),
        )
        .await
    }

    fn add_library(&self, folder: &Path, kind: &str, files: &[&str]) -> Result<()> {
        for file in files {
            let path = folder.join(file);
            std::fs::create_dir_all(path.parent().context("folder")?)?;
            std::fs::write(path, file.as_bytes())?;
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
            "duration_ms": 90000, "audio_tracks": [], "subtitle_tracks": [],
            "attachment_tracks": [], "chapters": []
        }))?;
        for candidate in self
            .app
            .library_ingest_candidates(&actor, Some(library.id))?
        {
            repository(&self.app)?.apply_probe_success(candidate.media_source.id, &details)?;
        }
        self.resolve()
    }

    fn resolve(&self) -> Result<()> {
        let actor = self.app.authenticate_access_token(&self.owner, false)?;
        // Sources are read with a blocking client, as the jobs do.
        tokio::task::block_in_place(|| self.app.resolve_pending_library_metadata(&actor, 50))?;
        Ok(())
    }

    /// Refreshes everything, as the scheduled refresh does.
    fn refresh(&self) -> Result<()> {
        repository(&self.app)?.queue_metadata_hydration("", u64::MAX / 4)?;
        self.resolve()
    }

    async fn titles(&self, needs_match: bool) -> Result<Vec<Value>> {
        let data = self
            .ask(
                "query($n: Boolean!) { adminTitles(input: {needsMatch: $n}) {
                    total items { kind id title year provider posterUrl usesFileDetails libraryName } } }",
                json!({"n": needs_match}),
            )
            .await?;
        let page = &data["adminTitles"];
        let items = page["items"].as_array().cloned().context("titles")?;
        ensure!(page["total"] == items.len(), "{page:#}");
        Ok(items)
    }

    async fn title_id(&self, title: &str) -> Result<String> {
        let titles = self.titles(false).await?;
        titles
            .iter()
            .find(|item| item["title"] == title)
            .and_then(|item| item["id"].as_str())
            .map(str::to_string)
            .with_context(|| format!("{title} is not in {titles:#?}"))
    }

    async fn title(&self, id: &str) -> Result<Value> {
        let query = format!("query($id: String!) {{ adminTitle(id: $id) {{ {TITLE} }} }}");
        Ok(self.ask(&query, json!({"id": id})).await?["adminTitle"].clone())
    }

    async fn match_title(&self, id: &str, reference: Value) -> Result<Value> {
        let query = format!(
            "mutation($id: String!, $r: TitleReferenceInput) {{ matchTitle(id: $id, reference: $r) {{ {TITLE} }} }}"
        );
        Ok(self.ask(&query, json!({"id": id, "r": reference})).await?["matchTitle"].clone())
    }

    /// The bytes behind a picture address.
    async fn picture(&self, url: &Value) -> Result<Vec<u8>> {
        let url = url.as_str().context("no picture address")?;
        let (status, bytes) = self.send(&self.owner, "GET", url, "", Vec::new()).await?;
        ensure!(status == StatusCode::OK, "{url}: {status}");
        Ok(bytes)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn several_titles_are_matched_at_once_and_a_rate_limit_loses_none() -> Result<()> {
    support::run_datastore_case(|mut config, root, _| async move {
        let tmdb = start_tmdb(&mut config).await?;
        let server = Server::start(config)?;
        server.save_key().await?;
        let files = (100..140)
            .map(|number| format!("Film {number} (2001).mkv"))
            .collect::<Vec<_>>();
        let files = files.iter().map(String::as_str).collect::<Vec<_>>();
        server.add_library(&root.join("films"), "movies", &files)?;

        let titles = server.titles(false).await?;
        assert_eq!(titles.len(), 40);
        for title in &titles {
            assert_eq!(title["provider"], "tmdb", "{title:#}");
            assert_eq!(title["usesFileDetails"], false, "{title:#}");
        }
        assert!(tmdb.load.refused.load(Ordering::SeqCst));
        let most = tmdb.load.most.load(Ordering::SeqCst);
        assert!((2..=8).contains(&most), "{most} at once");
        Ok(())
    })
    .await
}

const TITLE: &str = "kind id title sortTitle summary year genres posterUrl backgroundUrl provider
    references { namespace value } matchIsFixed usesFileDetails editedFields files fileCount
    suggestedSearch suggestedYear";

#[tokio::test(flavor = "multi_thread")]
async fn tmdb_fills_in_titles_once_a_key_is_saved() -> Result<()> {
    support::run_datastore_case(|mut config, root, _| async move {
        let _tmdb = start_tmdb(&mut config).await?;
        let server = Server::start(config)?;
        server.add_library(
            &root.join("films"),
            "movies",
            &["The Matrix (1999)/The Matrix (1999).mkv", "Our Holiday.mkv"],
        )?;
        server.add_library(
            &root.join("shows"),
            "tvshows",
            &["The Daily Desk/The.Daily.Desk.2019.03.05.720p.mkv"],
        )?;
        // Without a source every title still plays, with the file's own name.
        assert_eq!(server.titles(true).await?.len(), 3);

        let wrong = server
            .refused(
                "mutation { setTmdbApiKey(key: \"ffffffffffffffffffffffffffffffff\") { tmdbReady } }",
                json!({}),
            )
            .await?;
        assert!(wrong.contains("did not accept the key"), "{wrong}");
        assert_eq!(server.titles(true).await?.len(), 3);

        let desk = server.title_id("The Daily Desk").await?.parse()?;
        let store = repository(&server.app)?;
        let episode = store.list_episodes_for_series(desk)?.remove(0).id;

        let sources = server.save_key().await?;
        assert_eq!(
            sources["setTmdbApiKey"],
            json!({"tmdbReady": true, "tmdbKeySource": "SAVED"})
        );
        server.resolve()?;

        let unmatched = server.titles(true).await?;
        assert_eq!(unmatched.len(), 1, "{unmatched:#?}");
        assert_eq!(unmatched[0]["title"], "Our Holiday");

        let matrix = server.title(&server.title_id("The Matrix").await?).await?;
        assert_eq!(matrix["provider"], "tmdb");
        assert_eq!(matrix["summary"], "The Matrix from 1999");
        assert_eq!(matrix["genres"], json!(["Drama"]));
        assert_eq!(matrix["matchIsFixed"], false);
        assert!(!server.picture(&matrix["posterUrl"]).await?.is_empty());
        assert!(!server.picture(&matrix["backgroundUrl"]).await?.is_empty());

        // A daily show's date becomes a real season and episode. It stays the same
        // episode, so what people watched is kept.
        let seasons = store.list_seasons_for_series(desk)?;
        assert_eq!(seasons.iter().map(|season| season.season_number).collect::<Vec<_>>(), [5]);
        let episodes = store.list_episodes_for_series(desk)?;
        assert_eq!(episodes.len(), 1);
        assert_eq!(episodes[0].id, episode);
        assert_eq!((episodes[0].episode_number, episodes[0].title.as_str()), (29, "A guest arrives"));
        Ok(())
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn an_admins_match_edits_and_artwork_survive_refreshes() -> Result<()> {
    support::run_datastore_case(|mut config, root, _| async move {
        let tmdb = start_tmdb(&mut config).await?;
        let server = Server::start(config)?;
        server.save_key().await?;
        server.add_library(&root.join("films"), "movies", &["Crash (2005).mkv"])?;
        let id = server.title_id("Crash").await?;
        assert_eq!(server.title(&id).await?["year"], 2005);

        // Search, and pick the other film.
        let found = server
            .ask(
                "query($id: String!) { searchTitleMatches(id: $id, query: \"Crash\") {
                    title year posterUrl reference { namespace value } } }",
                json!({"id": id}),
            )
            .await?;
        let found = found["searchTitleMatches"].as_array().context("matches")?;
        assert_eq!(found.len(), 2, "{found:#?}");
        let other = found
            .iter()
            .find(|item| item["year"] == 1996)
            .context("1996")?;
        let title = server.match_title(&id, other["reference"].clone()).await?;
        assert_eq!(title["id"], id.as_str());
        assert_eq!(
            (&title["year"], &title["matchIsFixed"]),
            (&json!(1996), &json!(true))
        );
        server.refresh()?;
        assert_eq!(server.title(&id).await?["year"], 1996);

        // Edit the details.
        let edit = format!(
            "mutation($id: String!, $input: UpdateTitleDetailsInput!) {{
                updateTitleDetails(id: $id, input: $input) {{ {TITLE} }} }}"
        );
        let input =
            json!({"title": "Crash!", "summary": "Mine.", "year": 1996, "genres": ["Drama"]});
        let title =
            server.ask(&edit, json!({"id": id, "input": input})).await?["updateTitleDetails"]
                .clone();
        assert_eq!(title["editedFields"], json!(["title", "summary"]));
        assert!(title["posterUrl"].is_string(), "{title:#}");
        server.refresh()?;
        let title = server.title(&id).await?;
        assert_eq!(
            (&title["title"], &title["summary"]),
            (&json!("Crash!"), &json!("Mine."))
        );
        assert_eq!(title["provider"], "tmdb");

        // Choose another poster. The backdrop stays.
        let options = server
            .ask(
                "query($id: String!) { titleArtworkOptions(id: $id) { slot url previewUrl } }",
                json!({"id": id}),
            )
            .await?;
        let options = options["titleArtworkOptions"]
            .as_array()
            .context("options")?;
        let other = options
            .iter()
            .find(|option| {
                option["url"]
                    .as_str()
                    .is_some_and(|url| url.ends_with("other.jpg"))
            })
            .context("the other poster")?;
        assert_eq!(other["slot"], "POSTER");
        let before = server.picture(&title["posterUrl"]).await?;
        let background = server.picture(&title["backgroundUrl"]).await?;
        let set = format!(
            "mutation($id: String!, $url: String!) {{
                setTitleArtwork(id: $id, slot: POSTER, url: $url) {{ {TITLE} }} }}"
        );
        let title = server
            .ask(&set, json!({"id": id, "url": other["url"]}))
            .await?["setTitleArtwork"]
            .clone();
        let chosen = server.picture(&title["posterUrl"]).await?;
        assert_ne!(chosen, before);
        assert_eq!(server.picture(&title["backgroundUrl"]).await?, background);
        server.refresh()?;
        let title = server.title(&id).await?;
        assert_eq!(server.picture(&title["posterUrl"]).await?, chosen);
        let refused = server
            .refused(&set, json!({"id": id, "url": "http://127.0.0.1:1/x.jpg"}))
            .await?;
        assert!(refused.contains("could not be downloaded"), "{refused}");

        // Upload a background.
        let upload = format!("/artwork/title/{id}/background");
        let green = picture("green", "1280x720")?;
        let (status, _) = server
            .send(&server.owner, "POST", &upload, "image/png", green)
            .await?;
        assert_eq!(status, StatusCode::OK);
        server.refresh()?;
        let title = server.title(&id).await?;
        assert_ne!(server.picture(&title["backgroundUrl"]).await?, background);
        assert_eq!(server.picture(&title["posterUrl"]).await?, chosen);
        let svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>".to_vec();
        let (status, _) = server
            .send(&server.owner, "POST", &upload, "image/svg+xml", svg)
            .await?;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        // Back to the source's pictures.
        let reset =
            format!("mutation($id: String!) {{ resetTitleArtwork(id: $id) {{ {TITLE} }} }}");
        let title = server.ask(&reset, json!({"id": id})).await?["resetTitleArtwork"].clone();
        assert_eq!(server.picture(&title["posterUrl"]).await?, before);
        assert_eq!(title["title"], "Crash!");

        // A source that is down changes nothing.
        tmdb.down.store(true, Ordering::SeqCst);
        let refused = server
            .refused(
                "mutation($id: String!) {
                    matchTitle(id: $id, reference: {namespace: \"tmdb\", value: \"603\"}) { id } }",
                json!({"id": id}),
            )
            .await?;
        assert!(refused.contains("TMDB could not be reached"), "{refused}");
        assert_eq!(server.title(&id).await?["title"], "Crash!");
        tmdb.down.store(false, Ordering::SeqCst);

        // "None of these" keeps the file's own name.
        let title = server.match_title(&id, Value::Null).await?;
        assert_eq!(
            (&title["title"], &title["usesFileDetails"]),
            (&json!("Crash"), &json!(true))
        );
        assert!(title["provider"].is_null());
        server.refresh()?;
        assert!(server.title(&id).await?["provider"].is_null());
        assert!(server.titles(true).await?.is_empty());

        // Start over.
        let reset = format!("mutation($id: String!) {{ resetTitleMatch(id: $id) {{ {TITLE} }} }}");
        let title = server.ask(&reset, json!({"id": id})).await?["resetTitleMatch"].clone();
        assert_eq!(
            (&title["year"], &title["matchIsFixed"]),
            (&json!(2005), &json!(false))
        );
        Ok(())
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn cast_lists_and_people_follow_what_the_viewer_may_see() -> Result<()> {
    support::run_datastore_case(|mut config, root, _| async move {
        let _tmdb = start_tmdb(&mut config).await?;
        let server = Server::start(config)?;
        server.save_key().await?;
        server.add_library(&root.join("films"), "movies", &["The Matrix (1999).mkv"])?;
        let id = server.title_id("The Matrix").await?;
        tokio::task::block_in_place(|| server.app.refresh_credits())?;

        let credits = "query($id: String!) { titleCredits(itemId: $id) {
            kind character job position person { id name photoUrl } } }";
        let cast = server.ask(credits, json!({"id": id})).await?["titleCredits"].clone();
        assert_eq!(
            cast[0]["person"],
            json!({
                "id": "tmdb-500", "name": "Alex Rowan", "photoUrl": "/artwork/person/tmdb-500"
            })
        );
        assert_eq!(
            (&cast[0]["kind"], &cast[0]["character"]),
            (&json!("CAST"), &json!("Lead"))
        );
        assert_eq!(
            (&cast[1]["kind"], &cast[1]["job"]),
            (&json!("CREW"), &json!("Director"))
        );
        assert!(cast[1]["person"]["photoUrl"].is_null());
        assert!(
            !server
                .picture(&cast[0]["person"]["photoUrl"])
                .await?
                .is_empty()
        );

        let person = "query { person(id: \"tmdb-500\") { name biography birthday birthplace
            titles { itemKind itemId title year character librarySlug titleSlug } } }";
        let alex = server.ask(person, json!({})).await?["person"].clone();
        assert_eq!(alex["biography"], "An actor.");
        assert_eq!(alex["titles"][0]["itemId"], id.as_str());
        assert_eq!(alex["titles"][0]["titleSlug"], "the-matrix");
        assert!(
            server
                .ask("{ person(id: \"tmdb-1\") { name } }", json!({}))
                .await?["person"]
                .is_null()
        );

        let search = "query($query: String!) {
            searchPeople(query: $query) { id name photoUrl titleCount } }";
        let found = server.ask(search, json!({"query": "rowan al"})).await?;
        assert_eq!(
            found["searchPeople"],
            json!([{
                "id": "tmdb-500", "name": "Alex Rowan",
                "photoUrl": "/artwork/person/tmdb-500", "titleCount": 1
            }])
        );
        let found = server.ask(search, json!({"query": "owan"})).await?;
        assert_eq!(found["searchPeople"], json!([]));

        let index = "{ playerLibraryIndex(slug: \"movies\") { rating genres year } }";
        let index = server.ask(index, json!({})).await?;
        assert_eq!(
            index["playerLibraryIndex"],
            json!([{"rating": 8.2, "genres": ["Drama"], "year": 1999}])
        );

        // A viewer may look, but not manage.
        let account = server.app.create_user(CreateUserCommand {
            username: "viewer".into(),
            display_name: "Viewer".into(),
            password: "viewer-password".into(),
            role: AssignableRole::User,
        })?;
        let viewer = server
            .app
            .sign_in(SignInCommand {
                username: "viewer".into(),
                password: "viewer-password".into(),
                device: DeviceRegistration {
                    client_device_id: "viewer-browser".into(),
                    name: "Browser".into(),
                    platform: "web".into(),
                },
                request_is_remote: false,
            })?
            .access_token;
        for query in [
            "{ adminTitles(input: {}) { total } }".to_string(),
            "{ metadataSources { tmdbReady } }".to_string(),
            "mutation { setTmdbApiKey { tmdbReady } }".to_string(),
            format!("{{ adminTitle(id: \"{id}\") {{ id }} }}"),
            format!("mutation {{ matchTitle(id: \"{id}\") {{ id }} }}"),
        ] {
            let answer = server.ask_as(&viewer, &query, json!({})).await?;
            assert!(
                answer["errors"][0]["message"].is_string(),
                "{query}: {answer}"
            );
        }
        // Without the library, its cast cannot be found either.
        let limit = "mutation($id: String!) { setUserLibraryAccess(userId: $id,
            access: { allLibraries: false, libraryIds: [] }) { allLibraries } }";
        server
            .ask(limit, json!({"id": account.id.to_string()}))
            .await?;
        let found = server.ask_as(&viewer, search, json!({"query": "alex"})).await?;
        assert_eq!(found["data"]["searchPeople"], json!([]), "{found}");
        let (status, _) = server
            .send(
                &viewer,
                "POST",
                &format!("/artwork/title/{id}/poster"),
                "image/png",
                picture("red", "20x30")?,
            )
            .await?;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(server.title(&id).await?["matchIsFixed"], false);

        let answer = server.ask_as("", credits, json!({"id": id})).await?;
        assert!(answer["errors"][0]["message"].is_string(), "{answer}");
        Ok(())
    })
    .await
}
