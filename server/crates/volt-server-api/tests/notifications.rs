//! The notifications API, as the player and the phone apps use it.

mod support;

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;
use volt_model::identity::access::AssignableRole;
use volt_server_api::build_router;
use volt_server_core::App;
use volt_server_core::identity::model::{CreateUserCommand, DeviceRegistration, SignInCommand};
use volt_server_core::library::commands::AddLibraryRoot;

struct Server {
    app: Arc<App>,
    /// An approved Volt client.
    client: Router,
    /// A device that has no client approval.
    stranger: Router,
}

impl Server {
    async fn post(&self, path: &str, token: &str, body: Value) -> Result<(StatusCode, Value)> {
        send(&self.client, "POST", path, token, body).await
    }

    async fn get(&self, path: &str, token: &str) -> Result<(StatusCode, Value)> {
        send(&self.client, "GET", path, token, Value::Null).await
    }

    async fn sql(&self, statement: String) -> Result<()> {
        let statement = sqlx::AssertSqlSafe(statement);
        if let Some(sqlite) = self.app.datastore().sqlite_services() {
            sqlx::query(statement).execute(sqlite.pool()).await?;
        } else {
            let postgres = self.app.datastore().postgres_services();
            let pool = postgres.context("no datastore")?.pool();
            sqlx::query(statement).execute(pool).await?;
        }
        Ok(())
    }

    fn sign_in(&self, username: &str) -> Result<String> {
        Ok(self
            .app
            .sign_in(SignInCommand {
                username: username.into(),
                password: "secret-password".into(),
                device: DeviceRegistration {
                    client_device_id: format!("{username}-phone"),
                    name: "Phone".into(),
                    platform: "web".into(),
                },
                request_is_remote: false,
            })?
            .access_token)
    }
}

async fn send(
    router: &Router,
    method: &str,
    path: &str,
    token: &str,
    body: Value,
) -> Result<(StatusCode, Value)> {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json");
    if !token.is_empty() {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::from(body.to_string()))?)
        .await?;
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await?;
    Ok((status, serde_json::from_slice(&bytes).unwrap_or_default()))
}

const INBOX: &str = "/api/volt/notifications";
const FEED: &str = "/api/volt/notifications/feed";

#[tokio::test(flavor = "multi_thread")]
async fn new_episodes_reach_the_inbox_and_the_phone() -> Result<()> {
    support::run_datastore_case(|config, root, _| async move {
        let app = Arc::new(App::new(config)?);
        app.bootstrap_owner("owner", "Owner", "secret-password")?;
        app.create_user(CreateUserCommand {
            username: "member".into(),
            display_name: "Member".into(),
            password: "secret-password".into(),
            role: AssignableRole::User,
        })?;
        let router = build_router(app.clone())
            .layer(MockConnectInfo(std::net::SocketAddr::from(([127, 0, 0, 1], 4000))));
        let server = Server {
            client: support::with_approved_client(&app, router.clone())?,
            stranger: router,
            app,
        };
        let folder = root.join("shows");
        std::fs::create_dir_all(&folder)?;
        let library = server
            .app
            .add_library_root(
                &server.app.system_actor(),
                AddLibraryRoot {
                    name: "Shows".into(),
                    path: folder.display().to_string(),
                    collection_type: None,
                },
            )?
            .id;
        let series = uuid::Uuid::now_v7();
        server
            .sql(format!(
                "INSERT INTO series (series_id, library_root_id, title, metadata_complete, created_at_ms, updated_at_ms)
                 VALUES ('{series}', '{library}', 'Severance', TRUE, 1, 1)"
            ))
            .await?;
        let (season, episode) = (uuid::Uuid::now_v7(), uuid::Uuid::now_v7());
        let file = folder.join("s01e02.mkv").display().to_string();
        for statement in [
            format!(
                "INSERT INTO seasons (season_id, series_id, season_number, title, created_at_ms, updated_at_ms)
                 VALUES ('{season}', '{series}', 1, 'Season 1', 1, 1)"
            ),
            format!(
                "INSERT INTO episodes (episode_id, series_id, season_id, title, episode_number, metadata_complete, created_at_ms, updated_at_ms)
                 VALUES ('{episode}', '{series}', '{season}', 'Half Loop', 2, TRUE, 1, 1)"
            ),
            format!(
                "INSERT INTO media_sources (media_source_id, library_root_id, owner_kind, owner_id, absolute_path,
                    relative_path, display_name, file_size_bytes, modified_at_ms, availability_status, probe_status,
                    audio_tracks_json, subtitle_tracks_json, created_at_ms, updated_at_ms, last_seen_at_ms)
                 VALUES ('{}', '{library}', 'episode', '{episode}', '{file}', 's01e02.mkv', 's01e02', 1, 1,
                    'available', 'ready', '[]', '[]', 1, 1, 1)",
                uuid::Uuid::now_v7()
            ),
        ] {
            server.sql(statement).await?;
        }
        let owner = server.sign_in("owner")?;
        let member = server.sign_in("member")?;

        // Only signed-in people on approved clients get in.
        assert_eq!(server.get(INBOX, "").await?.0, StatusCode::UNAUTHORIZED);
        let refused = send(&server.stranger, "GET", INBOX, &owner, Value::Null).await?;
        assert!(refused.0.is_client_error(), "{refused:?}");

        let (status, inbox) = server.get(INBOX, &owner).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(inbox["notifications"], json!([]));
        assert_eq!(inbox["hearsServerProblems"], true);
        assert_eq!(inbox["hearsPlugins"], false);
        assert_eq!(
            inbox["preferences"],
            json!({ "newEpisodes": "following", "newMovies": false, "recordings": true, "serverProblems": true, "plugins": true })
        );
        assert_eq!(server.get(INBOX, &member).await?.1["hearsServerProblems"], false);
        assert_eq!(server.get("/api/volt/server-problems", &member).await?.0, StatusCode::FORBIDDEN);
        assert_eq!(
            server.get("/api/volt/server-problems", &owner).await?,
            (StatusCode::OK, json!({ "problems": [] }))
        );

        let show = format!("{INBOX}/series/{series}");
        assert_eq!(server.get(&show, &owner).await?.1, json!({ "following": false, "chosen": false }));
        assert_eq!(server.post(&show, &owner, json!({ "following": true })).await?.0, StatusCode::NO_CONTENT);
        assert_eq!(server.get(&show, &owner).await?.1, json!({ "following": true, "chosen": true }));
        let unknown = format!("{INBOX}/series/{}", uuid::Uuid::now_v7());
        assert_eq!(server.get(&unknown, &owner).await?.0, StatusCode::NOT_FOUND);

        let secret = server.post(&format!("{INBOX}/app"), &owner, Value::Null).await?.1["token"]
            .as_str()
            .context("the app gets a key")?
            .to_string();
        assert_eq!(server.get(INBOX, &owner).await?.1["appRegistered"], true);

        let event = json!({
            "library_root_id": library, "first_import": false, "total_count": 1, "batch_id": "b",
            "items": [{
                "item_kind": "episode", "item_id": "e", "title": "Half Loop", "year": null,
                "series_id": series, "series_title": "Severance", "season_number": 1, "episode_number": 2,
            }],
        });
        server
            .sql(format!(
                "INSERT INTO event_log (event_id, topic, occurred_at_ms, payload_json)
                 VALUES ('{}', 'library.titles_added', 1, '{event}')",
                uuid::Uuid::now_v7()
            ))
            .await?;
        let (stop, stopped) = tokio::sync::watch::channel(false);
        let _tasks = server.app.spawn_server_background_tasks(stopped);

        // The phone needs nothing but its key.
        let ask = |body: Value| send(&server.stranger, "POST", FEED, "", body);
        let mut alerts = Value::Null;
        for _ in 0..100 {
            alerts = ask(json!({ "token": secret })).await?.1["notifications"].clone();
            if alerts != json!([]) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(alerts[0]["title"], "New episode of Severance");
        let id = alerts[0]["id"].clone();
        let after = ask(json!({ "token": secret, "shown": [id] })).await?;
        assert_eq!(after.1, json!({ "notifications": [] }));
        assert_eq!(ask(json!({ "token": "guess" })).await?.0, StatusCode::UNAUTHORIZED);

        let inbox = server.get(INBOX, &owner).await?.1;
        assert_eq!(inbox["notifications"][0]["id"], id);
        assert_eq!(inbox["notifications"][0]["read"], false);
        let link = inbox["notifications"][0]["link"].as_str().context("a link")?;
        let item = link.strip_prefix("/player/open/").context("a title link")?;
        let page = server.get(&format!("/api/volt/player-page/{item}"), &owner).await?;
        assert_eq!(page.0, StatusCode::OK, "{page:?}");
        assert_eq!(page.1["path"], "/player/shows/severance");

        // Nobody can touch someone else's inbox.
        server.post(&format!("{INBOX}/remove"), &member, json!({ "id": id })).await?;
        server.post(&format!("{INBOX}/read"), &member, json!({})).await?;
        let read = || async {
            anyhow::Ok(server.get(INBOX, &owner).await?.1["notifications"][0]["read"].clone())
        };
        assert_eq!(read().await?, false);
        server.post(&format!("{INBOX}/read"), &owner, json!({ "id": id })).await?;
        assert_eq!(read().await?, true);
        server.post(&format!("{INBOX}/remove"), &owner, json!({})).await?;
        assert_eq!(server.get(INBOX, &owner).await?.1["notifications"], json!([]));

        let local = json!({ "endpoint": "https://192.168.1.1/", "keys": { "p256dh": "a", "auth": "b" } });
        assert_eq!(server.post(&format!("{INBOX}/browser"), &owner, local).await?.0, StatusCode::BAD_REQUEST);
        assert_eq!(server.post(&format!("{INBOX}/browser/test"), &owner, json!({})).await?.0, StatusCode::CONFLICT);

        server.post(&format!("{INBOX}/app/remove"), &owner, json!({})).await?;
        assert_eq!(ask(json!({ "token": secret })).await?.0, StatusCode::UNAUTHORIZED);
        stop.send(true)?;
        Ok(())
    })
    .await
}
