mod support;
use anyhow::{Context, Result};
use async_graphql::{Request, Variables};
use axum::{
    body::{Body, to_bytes},
    extract::ConnectInfo,
    http::{HeaderMap, Request as HttpRequest, StatusCode},
};
use serde_json::{Value, json};
use std::{fs, io::Write, net::SocketAddr, path::Path, sync::Arc};
use tower::ServiceExt;
use volt_server_api::{VoltSchema, build_router, build_schema, context::RequestActor};
use volt_server_core::{
    App, AppConfig,
    authz::model::ActorContext,
    identity::model::{DeviceRegistration, SignInCommand},
    library::commands::AddLibraryRoot,
};

const PAGE: &str = "<html xmlns='http://www.w3.org/1999/xhtml'><body><p>Once.</p></body></html>";

fn zip(path: &Path, files: &[(&str, &str)]) -> Result<()> {
    let mut writer = zip::ZipWriter::new(fs::File::create(path)?);
    for (name, text) in files {
        writer.start_file(*name, zip::write::SimpleFileOptions::default())?;
        writer.write_all(text.as_bytes())?;
    }
    writer.finish()?;
    Ok(())
}

fn epub(path: &Path) -> Result<()> {
    zip(path, &[
        ("META-INF/container.xml", "<container><rootfiles><rootfile full-path='OPS/book.opf'/></rootfiles></container>"),
        ("OPS/book.opf", "<package xmlns:dc='d'><metadata><dc:title>The Quiet Harbour</dc:title>\
            <dc:creator>Mara Ellison</dc:creator></metadata><manifest>\
            <item id='nav' href='nav.xhtml' properties='nav' media-type='application/xhtml+xml'/>\
            <item id='one' href='text/chapter%20one.xhtml' media-type='application/xhtml+xml'/>\
            <item id='two' href='text/two.xhtml' media-type='application/xhtml+xml'/>\
            <item id='front' href='front.png' properties='cover-image' media-type='image/png'/>\
            </manifest><spine><itemref idref='one'/><itemref idref='two'/></spine></package>"),
        ("OPS/nav.xhtml", "<html xmlns:epub='e'><body><nav epub:type='toc'><ol>\
            <li><a href='text/chapter%20one.xhtml'>Departure</a><ol><li><a href='text/two.xhtml#storm'>Storm</a></li></ol></li>\
            </ol></nav></body></html>"),
        ("OPS/text/chapter one.xhtml", PAGE),
        ("OPS/text/two.xhtml", "<html><body><p>Sloppy<br></body></html>"),
        ("OPS/front.png", "picture"),
        ("OPS/script.js", "alert(1)"),
    ])
}

fn app(base: &Path) -> Result<Arc<App>> {
    Ok(Arc::new(App::new(AppConfig {
        database_path: base.join("db.sqlite"),
        search_enabled: false,
        smg_base_url: None,
        search_data_dir: base.join("search"),
        playback_hls_root_dir: base.join("hls"),
        ..Default::default()
    })?))
}

fn sign_in(app: &App, device: &str) -> Result<ActorContext> {
    let tokens = app.sign_in(SignInCommand {
        username: "owner".into(),
        password: "test-password".into(),
        device: DeviceRegistration {
            client_device_id: device.into(),
            name: device.into(),
            platform: "web".into(),
        },
        request_is_remote: false,
    })?;
    Ok(app.authenticate_access_token(&tokens.access_token, false)?)
}

async fn ask(schema: &VoltSchema, actor: &ActorContext, query: &str, variables: Value) -> Result<Value> {
    let request = Request::new(query)
        .variables(Variables::from_json(variables))
        .data(RequestActor { actor: actor.clone() });
    let reply = schema.execute(request).await;
    anyhow::ensure!(reply.errors.is_empty(), "{:?}", reply.errors);
    Ok(reply.data.into_json()?)
}

struct Browser {
    router: axum::Router,
    client: String,
}

impl Browser {
    async fn get(&self, path: &str) -> Result<(StatusCode, HeaderMap, Vec<u8>)> {
        let peer: SocketAddr = "127.0.0.1:4000".parse()?;
        let request = HttpRequest::builder()
            .uri(path)
            .header("X-Volt-Client", &self.client)
            .extension(ConnectInfo(peer))
            .body(Body::empty())?;
        let response = self.router.clone().oneshot(request).await?;
        let (parts, body) = response.into_parts();
        Ok((parts.status, parts.headers, to_bytes(body, 1 << 20).await?.to_vec()))
    }
}

const SHELF: &str = "query($started: Boolean!) { books(started: $started) { id title author format coverUrl progress { locator fraction speed } } }";
const OPEN: &str = "query($id: String!) { book(id: $id) { parts { id url } chapters { title part startMs } \
    sections { url weight } contents { title section fragment depth } } }";
const SAVE: &str = "mutation($input: SaveBookProgressInput!) { saveBookProgress(input: $input) { updatedAtMs } }";

#[tokio::test(flavor = "multi_thread")]
async fn books_open_and_keep_their_place_on_every_device() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let base = temp.path();
    let app = app(base)?;
    app.bootstrap_owner("owner", "Owner", "test-password")?;
    let computer = sign_in(&app, "computer")?;
    let phone = sign_in(&app, "phone")?;
    let root = base.join("Books");
    let recordings = root.join("Mara Ellison").join("Low Tide");
    fs::create_dir_all(&recordings)?;
    for number in [1, 2, 10] {
        fs::write(recordings.join(format!("Chapter {number}.mp3")), b"recording")?;
    }
    epub(&root.join("harbour.epub"))?;
    zip(&root.join("Comic.cbz"), &[("p10.jpg", "ten"), ("p2.jpg", "two"), ("notes.txt", "no")])?;
    fs::write(root.join("private.txt"), b"unlisted")?;
    let library = app.add_library_root(&computer, AddLibraryRoot {
        name: "Books".into(),
        path: root.to_string_lossy().into(),
        collection_type: Some("books".into()),
    })?;
    assert_eq!(app.scan_library_root(&computer, library.id)?.discovered_sources, 5);

    let schema = build_schema(app.clone());
    let browser = Browser { router: build_router(app.clone()), client: support::approved_client_token(&app)? };
    assert!(ask(&schema, &app.anonymous_actor(false), SHELF, json!({"started": false})).await.is_err());

    let shelf = ask(&schema, &computer, SHELF, json!({"started": false})).await?;
    let listed: Vec<_> = shelf["books"].as_array().context("books")?.iter()
        .map(|b| (b["title"].as_str().unwrap(), b["author"].as_str().unwrap(), b["format"].as_str().unwrap()))
        .collect();
    assert_eq!(listed, [
        ("Comic", "", "COMIC"), ("Low Tide", "Mara Ellison", "AUDIO"), ("The Quiet Harbour", "Mara Ellison", "EPUB"),
    ]);
    let id = |at: usize| shelf["books"][at]["id"].as_str().unwrap().to_owned();
    let (comic, audiobook, novel) = (id(0), id(1), id(2));

    let opened = ask(&schema, &computer, OPEN, json!({"id": novel})).await?;
    assert_eq!(opened["book"]["contents"], json!([
        {"title": "Departure", "section": 0, "fragment": null, "depth": 0},
        {"title": "Storm", "section": 1, "fragment": "storm", "depth": 1},
    ]));
    let first = opened["book"]["sections"][0]["url"].as_str().unwrap();
    let (status, headers, body) = browser.get(first).await?;
    assert_eq!((status, body.as_slice()), (StatusCode::OK, PAGE.as_bytes()));
    assert_eq!(headers["content-type"], "application/xhtml+xml");
    let policy = headers["content-security-policy"].to_str()?.to_owned();
    assert!(policy.contains("default-src 'none'") && policy.contains("sandbox") && !policy.contains("script"));
    let (_, headers, _) = browser.get(opened["book"]["sections"][1]["url"].as_str().unwrap()).await?;
    assert_eq!(headers["content-type"], "text/html; charset=utf-8");
    assert_eq!(headers["content-security-policy"].to_str()?, policy);
    let inside = first.split("/OPS/").next().unwrap();
    for hidden in ["OPS/script.js", "OPS/missing.xhtml", "../private.txt", "%2E%2E/private.txt"] {
        assert_eq!(browser.get(&format!("{inside}/{hidden}")).await?.0, StatusCode::NOT_FOUND, "{hidden}");
    }
    let (status, headers, body) = browser.get(shelf["books"][2]["coverUrl"].as_str().unwrap()).await?;
    assert_eq!((status, &headers["content-type"], body.as_slice()), (StatusCode::OK, &"image/png".parse()?, &b"picture"[..]));

    let pages = ask(&schema, &computer, OPEN, json!({"id": comic})).await?;
    let pages: Vec<_> = pages["book"]["sections"].as_array().unwrap().iter()
        .map(|page| page["url"].as_str().unwrap().rsplit('/').next().unwrap().to_owned()).collect();
    assert_eq!(pages, ["p2.jpg", "p10.jpg"]);

    let opened = ask(&schema, &computer, OPEN, json!({"id": audiobook})).await?;
    let chapters: Vec<_> = opened["book"]["chapters"].as_array().unwrap().iter()
        .map(|c| (c["title"].as_str().unwrap(), c["part"].as_u64().unwrap())).collect();
    assert_eq!(chapters, [("Chapter 1", 0), ("Chapter 2", 1), ("Chapter 10", 2)]);
    let recording = opened["book"]["parts"][1]["url"].as_str().unwrap().to_owned();
    assert_eq!(browser.get(&recording).await?.2, b"recording");

    let place = json!({"bookId": audiobook, "locator": "part:61000", "fraction": 0.4, "finished": false, "speed": 1.5});
    ask(&schema, &computer, SAVE, json!({"input": place})).await?;
    let started = ask(&schema, &phone, SHELF, json!({"started": true})).await?;
    assert_eq!(started["books"].as_array().unwrap().len(), 1);
    assert_eq!(started["books"][0]["progress"], json!({"locator": "part:61000", "fraction": 0.4, "speed": 1.5}));
    for (field, wrong) in [("fraction", json!(1.5)), ("speed", json!(9.0)), ("bookId", json!("unknown"))] {
        let mut place = place.clone();
        place[field] = wrong;
        assert!(ask(&schema, &computer, SAVE, json!({"input": place})).await.is_err(), "{field}");
    }
    // Finding another book must not lose anyone's place.
    fs::write(root.join("New.pdf"), b"%PDF")?;
    let report = app.scan_library_root(&computer, library.id)?;
    assert_eq!((report.discovered_sources, report.unchanged_sources), (1, 5));
    let started = ask(&schema, &phone, SHELF, json!({"started": true})).await?;
    assert_eq!(started["books"][0]["id"], audiobook.as_str());
    ask(&schema, &phone, "mutation($id: String!) { forgetBookProgress(bookId: $id) }", json!({"id": audiobook})).await?;
    assert_eq!(ask(&schema, &computer, SHELF, json!({"started": true})).await?["books"], json!([]));

    app.sign_out(&computer, None)?;
    assert_eq!(browser.get(&recording).await?.0, StatusCode::NOT_FOUND);
    Ok(())
}
