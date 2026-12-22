use std::sync::Arc;

use anyhow::{Context, Result};
use async_graphql::Request;
use serde_json::{Value, json};
use volt_client_core::saved_lists::graphql::{
    SAVED_LIST_OPERATIONS, saved_collection_query, saved_list_mutation, saved_lists_query,
    saved_playlist_query,
};
use volt_model::identity::access::AssignableRole;
use volt_model::library::MediaSourceTechnicalDetails;
use volt_server_api::build_schema;
use volt_server_api::context::{RequestAction, RequestActor};
use volt_server_core::authz::model::ActorContext;
use volt_server_core::identity::model::{CreateUserCommand, DeviceRegistration, SignInCommand};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::library::persistence::StoreLibraryRepository;
use volt_server_core::library::repository::LibraryRepository;
use volt_server_core::{App, AppConfig};

struct Fixture {
    app: Arc<App>,
    owner: ActorContext,
    viewer: ActorContext,
    movie: String,
    series: String,
    episodes: Vec<String>,
    _temp: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Result<Self> {
        let temp = tempfile::tempdir()?;
        let mut config = AppConfig::default();
        config.database_path = temp.path().join("volt.sqlite3");
        config.search_data_dir = temp.path().join("search");
        config.smg_base_url = None;
        let app = Arc::new(App::new(config)?);
        let system = app.system_actor();
        let sqlite = app.datastore().sqlite_services().context("sqlite")?;
        let repository = StoreLibraryRepository::new(sqlite.datastore());
        for (name, files) in [
            ("Movies", vec!["Arrival (2016).mp4"]),
            (
                "Shows",
                vec![
                    "Station Eleven/Season 01/S01E01 - One.mkv",
                    "Station Eleven/Season 01/S01E02 - Two.mkv",
                ],
            ),
        ] {
            let root = temp.path().join(name);
            for file in files {
                let path = root.join(file);
                std::fs::create_dir_all(path.parent().context("parent")?)?;
                std::fs::write(path, file)?;
            }
            let root = app.add_library_root(
                &system,
                AddLibraryRoot {
                    name: name.to_string(),
                    path: root.canonicalize()?.to_string_lossy().into_owned(),
                    collection_type: None,
                },
            )?;
            app.scan_library_root(&system, root.id)?;
            for candidate in app.library_ingest_candidates(&system, Some(root.id))? {
                let details: MediaSourceTechnicalDetails = serde_json::from_value(
                    json!({ "duration_ms": 90_000, "container": "mp4", "audio_tracks": [], "subtitle_tracks": [] }),
                )?;
                repository.apply_probe_success(candidate.media_source.id, &details)?;
            }
        }
        app.resolve_pending_library_metadata(&system, 10)?;

        app.bootstrap_owner("owner", "Owner", "secret-password")?;
        app.create_user(CreateUserCommand {
            username: "viewer".to_string(),
            display_name: "Viewer".to_string(),
            password: "secret-password".to_string(),
            role: AssignableRole::User,
        })?;
        let sign_in = |username: &str| {
            let auth = app.sign_in(SignInCommand {
                username: username.to_string(),
                password: "secret-password".to_string(),
                device: DeviceRegistration {
                    client_device_id: format!("{username}-device"),
                    name: "Browser".to_string(),
                    platform: "test".to_string(),
                },
                request_is_remote: false,
            })?;
            app.authenticate_access_token(&auth.access_token, false)
        };
        let (owner, viewer) = (sign_in("owner")?, sign_in("viewer")?);

        let (mut movie, mut series, mut episodes) = (None, None, Vec::new());
        for library in app.player_libraries(&owner)? {
            let page = app
                .player_library(&owner, &library.slug, Default::default())?
                .context("library")?;
            for item in page.items {
                if item.playable_ref.is_some() {
                    movie = Some(item.title_ref);
                    continue;
                }
                let detail = app
                    .player_title(&owner, &library.slug, &item.title_slug)?
                    .context("title")?;
                let season = app
                    .player_season(
                        &owner,
                        &library.slug,
                        &item.title_slug,
                        &detail.seasons[0].season_slug,
                    )?
                    .context("season")?;
                episodes = season
                    .episodes
                    .into_iter()
                    .map(|e| e.playable_ref)
                    .collect();
                series = Some(item.title_ref);
            }
        }
        Ok(Self {
            app,
            owner,
            viewer,
            movie: movie.context("movie")?,
            series: series.context("series")?,
            episodes,
            _temp: temp,
        })
    }

    async fn run(&self, actor: &ActorContext, query: &str, variables: Value) -> Result<Value> {
        let response = build_schema(self.app.clone())
            .execute(
                Request::new(query)
                    .variables(async_graphql::Variables::from_json(variables))
                    .data(RequestActor {
                        actor: actor.clone(),
                    })
                    .data(RequestAction {
                        action: self.app.graphql_action_context(false),
                    }),
            )
            .await;
        anyhow::ensure!(response.errors.is_empty(), "{:?}", response.errors);
        Ok(response.data.into_json()?)
    }

    async fn change(&self, actor: &ActorContext, operation: &str, input: Value) -> Result<Value> {
        let document = saved_list_mutation(operation).context("known operation")?;
        let data = self.run(actor, document, json!({ "input": input })).await?;
        Ok(data[operation].clone())
    }
}

#[test]
fn every_saved_list_change_has_a_document() {
    for operation in SAVED_LIST_OPERATIONS {
        assert!(saved_list_mutation(operation).is_some_and(|text| text.contains(operation)));
    }
    assert!(saved_list_mutation("deleteUser").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn collections_hold_movies_and_shows_once_and_can_be_renamed_and_deleted() -> Result<()> {
    let f = Fixture::new()?;
    let made = f
        .change(
            &f.owner,
            "createCollection",
            json!({ "name": " Favourites ", "itemIds": [f.movie, f.movie] }),
        )
        .await?;
    assert_eq!(made["name"], "Favourites");
    assert_eq!(made["itemIds"], json!([f.movie]));
    let id = made["id"].clone();

    // Adding what is already there keeps one of each instead of failing.
    let added = f
        .change(
            &f.owner,
            "addCollectionItems",
            json!({ "collectionId": id, "itemIds": [f.movie, f.series, "movie:removed"] }),
        )
        .await?;
    assert_eq!(
        added["itemIds"],
        json!([f.movie, f.series, "movie:removed"])
    );

    let renamed = f
        .change(
            &f.owner,
            "renameCollection",
            json!({ "collectionId": id, "name": "Rainy days" }),
        )
        .await?;
    assert_eq!(renamed["name"], "Rainy days");
    let blank = json!({ "collectionId": id, "name": "  " });
    assert!(f.change(&f.owner, "renameCollection", blank).await.is_err());

    // Titles that no longer exist are left out; shows open by their address.
    let loaded = f
        .run(&f.owner, &saved_collection_query(), json!({ "id": id }))
        .await?;
    let titles = loaded["collection"]["titles"]
        .as_array()
        .context("titles")?;
    assert_eq!(titles.len(), 2);
    assert_eq!(titles[0]["kind"], "MOVIE");
    assert_eq!(titles[0]["playableRef"], json!(f.movie));
    assert_eq!(titles[1]["kind"], "SERIES");
    assert_eq!(titles[1]["title"], "Station Eleven");
    assert_eq!(titles[1]["playableRef"], Value::Null);
    assert_eq!(titles[1]["titleSlug"], "station-eleven");

    // Nobody else can see, change or delete it.
    for (operation, input) in [
        (
            "renameCollection",
            json!({ "collectionId": id, "name": "Mine" }),
        ),
        ("deleteCollection", id.clone()),
    ] {
        assert!(f.change(&f.viewer, operation, input).await.is_err());
    }
    let theirs = f.run(&f.viewer, &saved_lists_query(), json!({})).await?;
    assert_eq!(theirs, json!({ "collections": [], "playlists": [] }));

    assert_eq!(
        f.change(&f.owner, "deleteCollection", id.clone()).await?,
        true
    );
    let after = f.run(&f.owner, &saved_lists_query(), json!({})).await?;
    assert_eq!(after["collections"], json!([]));
    assert!(f.change(&f.owner, "deleteCollection", id).await.is_err());
    assert!(
        f.app
            .player_libraries(&f.owner)?
            .iter()
            .any(|library| library.name == "Movies")
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn playlists_keep_their_order_and_only_their_owner_deletes_them() -> Result<()> {
    let f = Fixture::new()?;
    // Jellyfin apps save bare ids, which name the same titles.
    let bare = f.episodes[1].trim_start_matches("episode:").to_string();
    let made = f
        .change(
            &f.owner,
            "createPlaylist",
            json!({ "name": "Tonight", "itemIds": [f.movie, f.episodes[0], bare] }),
        )
        .await?;
    let id = made["id"].clone();
    let load = || async {
        let data = f
            .run(&f.owner, &saved_playlist_query(), json!({ "id": id }))
            .await?;
        anyhow::Ok(data["playlist"].clone())
    };
    let playlist = load().await?;
    let titles = &playlist["titles"];
    assert_eq!(titles[1]["episodeTitle"], "One");
    assert_eq!(titles[1]["subtitle"], "S1 E1");
    assert_eq!(titles[2]["itemId"], json!(bare));
    assert_eq!(titles[2]["playableRef"], json!(f.episodes[1]));

    let last = playlist["items"][2]["id"].clone();
    f.change(
        &f.owner,
        "movePlaylistItem",
        json!({ "playlistId": id, "playlistItemId": last, "newIndex": 0 }),
    )
    .await?;
    assert_eq!(
        load().await?["itemIds"],
        json!([bare, f.movie, f.episodes[0]])
    );

    // Someone it is shared with can edit the list but not delete it.
    let viewer = f.viewer.user_id().context("viewer")?.to_string();
    let share = json!({ "userId": viewer, "canEdit": true });
    f.change(
        &f.owner,
        "updatePlaylist",
        json!({ "playlistId": id, "name": "Friday", "shares": [share] }),
    )
    .await?;
    let removal = json!({ "playlistId": id, "entryIds": [last] });
    let removed = f.change(&f.viewer, "removePlaylistItems", removal).await?;
    assert_eq!(removed["name"], "Friday");
    assert_eq!(removed["itemIds"].as_array().map(Vec::len), Some(2));
    assert!(
        f.change(&f.viewer, "deletePlaylist", id.clone())
            .await
            .is_err()
    );

    assert_eq!(
        f.change(&f.owner, "deletePlaylist", id.clone()).await?,
        true
    );
    assert_eq!(load().await?, Value::Null);
    Ok(())
}
