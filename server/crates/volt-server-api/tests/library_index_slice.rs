use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};
use async_graphql::Request;
use serde_json::{Value, json};
use volt_client_core::library::graphql::LOAD_PLAYER_LIBRARY_TITLES_QUERY;
use volt_model::identity::access::AssignableRole;
use volt_model::library::MediaSourceTechnicalDetails;
use volt_server_api::build_schema;
use volt_server_api::context::{RequestAction, RequestActor};
use volt_server_core::App;
use volt_server_core::authz::model::ActorContext;
use volt_server_core::identity::model::{CreateUserCommand, DeviceRegistration, SignInCommand};
use volt_server_core::library::commands::AddLibraryRoot;
use volt_server_core::library::persistence::StoreLibraryRepository;
use volt_server_core::library::repository::LibraryRepository;

mod support;

const INDEX_QUERY: &str = "query($slug: String!) { playerLibraryIndex(slug: $slug) {
    titleRef title year addedAtMs resolution played } }";

/// Adds a library whose files have the given video widths.
fn add_library(app: &App, folder: &Path, name: &str, files: &[(&str, u32)]) -> Result<()> {
    let system = app.system_actor();
    let folder = folder.join(name);
    for (file, _) in files {
        let path = folder.join(file);
        std::fs::create_dir_all(path.parent().context("parent")?)?;
        std::fs::write(path, file)?;
    }
    let root = app.add_library_root(
        &system,
        AddLibraryRoot {
            name: name.to_string(),
            path: folder.canonicalize()?.to_string_lossy().into_owned(),
            collection_type: None,
        },
    )?;
    app.scan_library_root(&system, root.id)?;
    let datastore = match app.datastore().sqlite_services() {
        Some(sqlite) => sqlite.datastore(),
        None => app
            .datastore()
            .postgres_services()
            .context("datastore")?
            .datastore(),
    };
    let repository = StoreLibraryRepository::new(datastore);
    for candidate in app.library_ingest_candidates(&system, Some(root.id))? {
        let path = candidate.media_source.path.replace('\\', "/");
        let width = files
            .iter()
            .find(|(file, _)| path.ends_with(file))
            .map(|(_, width)| *width);
        let details: MediaSourceTechnicalDetails = serde_json::from_value(json!({
            "duration_ms": 90_000, "container": "mp4", "width": width, "height": 720,
            "audio_tracks": [], "subtitle_tracks": []
        }))?;
        repository.apply_probe_success(candidate.media_source.id, &details)?;
    }
    app.resolve_pending_library_metadata(&system, 50)?;
    Ok(())
}

fn sign_in(app: &App, username: &str) -> Result<ActorContext> {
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
}

async fn ask(app: &Arc<App>, actor: &ActorContext, query: &str, variables: Value) -> Result<Value> {
    let response = build_schema(app.clone())
        .execute(
            Request::new(query)
                .variables(async_graphql::Variables::from_json(variables))
                .data(RequestActor {
                    actor: actor.clone(),
                })
                .data(RequestAction {
                    action: app.graphql_action_context(false),
                }),
        )
        .await;
    anyhow::ensure!(response.errors.is_empty(), "{:?}", response.errors);
    Ok(response.data.into_json()?)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_library_can_be_sorted_and_filtered_from_its_index() -> Result<()> {
    support::run_datastore_case(|mut config, root, _| async move {
        config.smg_base_url = None;
        let app = Arc::new(App::new(config)?);
        add_library(
            &app,
            &root,
            "Films",
            &[
                ("Arrival (2016).mp4", 3840),
                ("Moon (2009).mp4", 1920),
                ("Primer (2004).mp4", 720),
            ],
        )?;
        add_library(
            &app,
            &root,
            "Shows",
            &[
                ("Station Eleven/Season 01/S01E01 - One.mkv", 1280),
                ("Station Eleven/Season 01/S01E02 - Two.mkv", 1920),
            ],
        )?;
        app.bootstrap_owner("owner", "Owner", "secret-password")?;
        let viewer = app.create_user(CreateUserCommand {
            username: "viewer".to_string(),
            display_name: "Viewer".to_string(),
            password: "secret-password".to_string(),
            role: AssignableRole::User,
        })?;
        let owner = sign_in(&app, "owner")?;
        let index = |slug: &str| json!({ "slug": slug });

        let films = ask(&app, &owner, INDEX_QUERY, index("films")).await?
            ["playerLibraryIndex"]
            .clone();
        let facts = films
            .as_array()
            .context("films")?
            .iter()
            .map(|film| (film["title"].clone(), film["year"].clone(), film["resolution"].clone()))
            .collect::<Vec<_>>();
        assert_eq!(
            facts,
            [
                (json!("Arrival"), json!(2016), json!("4K")),
                (json!("Moon"), json!(2009), json!("1080p")),
                (json!("Primer"), json!(2004), json!("SD")),
            ]
        );
        assert!(films[0]["addedAtMs"].as_u64().is_some_and(|added| added > 0));
        assert_eq!(films[0]["played"], false);

        // A show counts as its best episode.
        let shows = ask(&app, &owner, INDEX_QUERY, index("shows")).await?;
        assert_eq!(shows["playerLibraryIndex"][0]["resolution"], "1080p");

        // Cards come back in the order asked for, without titles of other libraries.
        let refs = json!([
            films[2]["titleRef"],
            shows["playerLibraryIndex"][0]["titleRef"],
            films[0]["titleRef"],
            "movie:unknown"
        ]);
        let cards = ask(
            &app,
            &owner,
            LOAD_PLAYER_LIBRARY_TITLES_QUERY,
            json!({ "slug": "films", "titleRefs": refs }),
        )
        .await?["playerLibraryTitles"]
            .clone();
        let titles = cards
            .as_array()
            .context("cards")?
            .iter()
            .map(|card| card["title"].clone())
            .collect::<Vec<_>>();
        assert_eq!(titles, [json!("Primer"), json!("Arrival")]);

        let missing = ask(&app, &owner, INDEX_QUERY, index("nothing")).await?;
        assert!(missing["playerLibraryIndex"].is_null());

        // Someone without access to the library learns nothing about it.
        ask(
            &app,
            &owner,
            "mutation($id: String!) { setUserLibraryAccess(userId: $id,
                access: { allLibraries: false, libraryIds: [] }) { allLibraries } }",
            json!({ "id": viewer.id.to_string() }),
        )
        .await?;
        let viewer = sign_in(&app, "viewer")?;
        let hidden = ask(&app, &viewer, INDEX_QUERY, index("films")).await?;
        assert!(hidden["playerLibraryIndex"].is_null());
        let hidden = ask(
            &app,
            &viewer,
            LOAD_PLAYER_LIBRARY_TITLES_QUERY,
            json!({ "slug": "films", "titleRefs": [films[0]["titleRef"]] }),
        )
        .await?;
        assert_eq!(hidden["playerLibraryTitles"], json!([]));
        Ok(())
    })
    .await
}
