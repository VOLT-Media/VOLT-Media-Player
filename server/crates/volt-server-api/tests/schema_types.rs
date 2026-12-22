//! The schema says what the server really sends: values of up to 64 bits are `Long`, and
//! answers that used to be plain JSON have typed fields that hold the same data and refuse
//! the same callers.
mod support;

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::Arc;

use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::Request;
use serde_json::{Value, json};
use tower::ServiceExt;
use volt_server_api::context::RequestActor;
use volt_model::identity::access::AssignableRole;
use volt_server_core::identity::model::{CreateUserCommand, DeviceRegistration, SignInCommand};
use volt_server_core::{App, AppConfig};

/// `Int` output fields and arguments that look large but cannot pass 32 bits: they are
/// lengths of, or places in, one title. 2,147,483,647 ms is more than 24 days.
const SHORT_ENOUGH_FOR_INT: &[&str] = &[
    // Places in a title.
    "bookmarkPositionMs",
    "clientStartOffsetMs",
    "endPositionMs",
    "firstKeyframeMs",
    "lastKeyframeMs",
    "mediaTimeOriginMs",
    "positionMs",
    "requestedPositionMs",
    "startPositionMs",
    // Lengths.
    "durationMs",
    "intervalMs",
    "maxKeyframeGapMs",
    "runtimeMs",
    // Asks for devices and sessions seen within the last few minutes or days.
    "activeWithinMs",
    // Where a chapter starts in an audiobook. Other fields called `startMs` are moments.
    "BookChapter.startMs",
];

/// Names that stand for a moment, a size in bytes, a bit rate or an ever growing counter.
fn can_pass_32_bits(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    name.ends_with("Ms")
        || name.ends_with("At")
        || name.ends_with("Bps")
        || lower.ends_with("time")
        || lower.ends_with("sequence")
        || lower.ends_with("size")
        || lower.contains("bytes")
}

/// The JSON fields that have a typed replacement: which root they are on, their name, and
/// the name of the replacement.
const REPLACED: &[(&str, &str, &str)] = &[
    ("Query", "liveTv", "liveTvStatus"),
    ("Query", "liveTvSettings", "liveTvConfiguration"),
    ("Query", "liveTvRecordings", "liveTvRecordingList"),
    ("Query", "kodiMenu", "kodiMenuEntries"),
    ("Query", "viewingHistory", "viewingSessions"),
    ("Query", "viewerHistory", "viewerSessions"),
    ("Query", "viewerOverview", "viewerSummaries"),
    ("Query", "uploadHistory", "uploadSamples"),
    ("Query", "playStatistics", "playReport"),
    ("Mutation", "configureLiveTv", "saveLiveTvConfiguration"),
    ("Mutation", "addLiveTvSource", "connectLiveTvSource"),
    ("Mutation", "removeLiveTvSource", "disconnectLiveTvSource"),
    ("Mutation", "refreshLiveTv", "refreshLiveTvSources"),
    ("Mutation", "startLiveTv", "startLiveTvSession"),
    ("Mutation", "configureLiveTvDvr", "saveLiveTvDvrSettings"),
    ("Mutation", "scheduleLiveTvRecording", "recordLiveTvProgramme"),
    ("Mutation", "cancelLiveTvRecording", "stopLiveTvRecording"),
];

const INTROSPECTION: &str = "{ __schema {
    queryType { name } mutationType { name }
    types { name kind description
      fields(includeDeprecated: true) { name isDeprecated deprecationReason type { ...T } args { name type { ...T } } }
      inputFields { name type { ...T } } } } }
  fragment T on __Type { kind name ofType { kind name ofType { kind name ofType { kind name } } } }";

fn config(root: &std::path::Path) -> AppConfig {
    AppConfig {
        database_path: root.join("volt.sqlite3"),
        search_data_dir: root.join("search"),
        playback_hls_root_dir: root.join("hls"),
        smg_base_url: None,
        ..AppConfig::default()
    }
}

async fn schema_types() -> Result<BTreeMap<String, Value>> {
    let directory = tempfile::tempdir()?;
    let app = Arc::new(App::new(config(directory.path()))?);
    let response = volt_server_api::build_schema(app).execute(INTROSPECTION).await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let schema = response.data.into_json()?;
    let roots = [("queryType", "Query"), ("mutationType", "Mutation")]
        .map(|(key, name)| (schema["__schema"][key]["name"].clone(), name));
    Ok(list(&schema["__schema"]["types"])
        .iter()
        .map(|entry| {
            let name = roots
                .iter()
                .find(|(root, _)| *root == entry["name"])
                .map_or(entry["name"].as_str().unwrap(), |(_, name)| *name);
            (name.to_owned(), entry.clone())
        })
        .collect())
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

/// The name inside any `!` and `[]`.
fn base_name(mut kind: &Value) -> &str {
    while kind["ofType"].is_object() {
        kind = &kind["ofType"];
    }
    kind["name"].as_str().unwrap()
}

fn field<'a>(types: &'a BTreeMap<String, Value>, owner: &str, name: &str) -> Option<&'a Value> {
    list(&types.get(owner)?["fields"])
        .iter()
        .find(|field| field["name"] == name)
}

#[tokio::test]
async fn values_of_up_to_64_bits_are_not_announced_as_int() -> Result<()> {
    let types = schema_types().await?;
    let mut wrong = Vec::new();
    let mut excused = std::collections::BTreeSet::new();
    let mut check = |path: String, name: &str, kind: &Value| {
        if base_name(kind) != "Int" || !can_pass_32_bits(name) {
            return;
        }
        match SHORT_ENOUGH_FOR_INT
            .iter()
            .find(|known| **known == name || path == **known)
        {
            Some(known) => drop(excused.insert(*known)),
            None => wrong.push(path),
        }
    };
    for (owner, entry) in types.iter().filter(|(owner, _)| !owner.starts_with("__")) {
        for field in list(&entry["fields"]) {
            let name = field["name"].as_str().unwrap();
            check(format!("{owner}.{name}"), name, &field["type"]);
            for argument in list(&field["args"]) {
                let argument_name = argument["name"].as_str().unwrap();
                check(format!("{owner}.{name}({argument_name})"), argument_name, &argument["type"]);
            }
        }
        for field in list(&entry["inputFields"]) {
            let name = field["name"].as_str().unwrap();
            check(format!("{owner}.{name}"), name, &field["type"]);
        }
    }
    assert!(
        wrong.is_empty(),
        "these can need more than the 32 bits of Int; use crate::long::Long for them, or list \
         them in SHORT_ENOUGH_FOR_INT when they cannot: {wrong:#?}"
    );
    let unused: Vec<_> = SHORT_ENOUGH_FOR_INT
        .iter()
        .filter(|name| !excused.contains(*name))
        .collect();
    assert!(unused.is_empty(), "no longer needed: {unused:?}");

    // The reported examples, by name.
    for (owner, name) in [
        ("Backup", "createdAtMs"),
        ("Backup", "sizeBytes"),
        ("RestoreResult", "backupCreatedAtMs"),
        ("MediaSourceType", "fileSizeBytes"),
        ("LiveTvProgramme", "startsAt"),
        ("PlayReport", "totalWatchedMs"),
    ] {
        let field = field(&types, owner, name).with_context(|| format!("{owner}.{name}"))?;
        assert_eq!(base_name(&field["type"]), "Long", "{owner}.{name}");
    }
    assert!(types["Long"]["description"].as_str().unwrap().contains("64 bits"));
    Ok(())
}

#[tokio::test]
async fn json_fields_stay_for_installed_apps_and_name_their_typed_replacement() -> Result<()> {
    let types = schema_types().await?;
    for (root, old, new) in REPLACED {
        let old_field = field(&types, root, old).with_context(|| format!("{old} is gone"))?;
        assert_eq!(base_name(&old_field["type"]), "JSON", "{old}");
        assert_eq!(old_field["isDeprecated"], true, "{old}");
        let reason = old_field["deprecationReason"].as_str().unwrap();
        assert!(reason.contains(&format!("`{new}`")), "{old}: {reason}");
        let new_field = field(&types, root, new).with_context(|| format!("{new} is missing"))?;
        assert_eq!(new_field["isDeprecated"], false, "{new}");
        let answer = &types[base_name(&new_field["type"])];
        assert_eq!(answer["kind"], "OBJECT", "{new}");
    }
    Ok(())
}

/// A player page that was opened before an update keeps asking the way it did then.
#[tokio::test]
async fn requests_that_declare_a_long_number_as_int_are_still_answered() -> Result<()> {
    let server = Server::start().await?;
    let member = server.app.authenticate_access_token(&server.member, false)?;
    let schema = volt_server_api::build_schema(server.app.clone());
    for declared in ["Int!", "Long!"] {
        let request = async_graphql::Request::new(format!(
            "mutation($now: {declared}) {{ syncDownloads(deviceNowMs: $now, entries: []) {{ itemRef }} }}"
        ))
        .variables(async_graphql::Variables::from_json(json!({ "now": 1_797_944_030_267_i64 })))
        .data(RequestActor { actor: member.clone() });
        let answer = schema.execute(request).await;
        assert!(answer.errors.is_empty(), "{declared}: {:?}", answer.errors);
    }
    Ok(())
}

/// Every field of a typed answer, so a comparison with the JSON leaves nothing out.
fn selection(types: &BTreeMap<String, Value>, kind: &Value) -> String {
    let fields: Vec<_> = list(&types[base_name(kind)]["fields"])
        .iter()
        .map(|field| {
            let name = field["name"].as_str().unwrap();
            format!("{name}{}", selection(types, &field["type"]))
        })
        .collect();
    if fields.is_empty() {
        String::new()
    } else {
        format!("{{{}}}", fields.join(" "))
    }
}

/// What the JSON answer left out reads as null, false or an empty list in the typed one.
fn assert_same(old: &Value, new: &Value, path: &str) {
    match (old, new) {
        (Value::Object(old), Value::Object(new)) => {
            for key in old.keys() {
                assert!(new.contains_key(key), "{path}.{key} is missing from the typed answer");
            }
            for (key, value) in new {
                match old.get(key) {
                    Some(known) => assert_same(known, value, &format!("{path}.{key}")),
                    None => assert!(
                        [Value::Null, json!(false), json!([])].contains(value),
                        "{path}.{key} is {value}, which the JSON answer does not have"
                    ),
                }
            }
        }
        (Value::Array(old), Value::Array(new)) => {
            assert_eq!(old.len(), new.len(), "{path}");
            for (index, (old, new)) in old.iter().zip(new).enumerate() {
                assert_same(old, new, &format!("{path}[{index}]"));
            }
        }
        _ => assert_eq!(old, new, "{path}"),
    }
}

struct Server {
    app: Arc<App>,
    router: axum::Router,
    types: BTreeMap<String, Value>,
    client: String,
    owner: String,
    member: String,
    directory: tempfile::TempDir,
}

impl Server {
    async fn start() -> Result<Self> {
        let directory = tempfile::tempdir()?;
        let app = Arc::new(App::new(config(directory.path()))?);
        let owner = support::owner_access_token(&app, "owner")?;
        app.create_user(CreateUserCommand {
            username: "member".into(),
            display_name: "Member".into(),
            password: "member-password".into(),
            role: AssignableRole::User,
        })?;
        let member = app
            .sign_in(SignInCommand {
                username: "member".into(),
                password: "member-password".into(),
                device: DeviceRegistration {
                    client_device_id: "member".into(),
                    name: "Member Web".into(),
                    platform: "web".into(),
                },
                request_is_remote: false,
            })?
            .access_token;
        let client = support::approved_client_token(&app)?;
        let router = volt_server_api::build_router(app.clone())
            .layer(MockConnectInfo("127.0.0.1:58001".parse::<SocketAddr>()?));
        Ok(Self {
            app,
            router,
            types: schema_types().await?,
            client,
            owner,
            member,
            directory,
        })
    }

    async fn ask(&self, token: Option<&str>, query: &str) -> Result<Value> {
        let mut request = Request::post("/graphql")
            .header("content-type", "application/json")
            .header("x-volt-client", &self.client);
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let response = self
            .router
            .clone()
            .oneshot(request.body(Body::from(json!({ "query": query }).to_string()))?)
            .await?;
        Ok(serde_json::from_slice(&to_bytes(response.into_body(), 10 << 20).await?)?)
    }

    /// Asks one of the `REPLACED` pairs. The answers come back under the same key.
    async fn both(&self, token: Option<&str>, old: &str, arguments: [&str; 2]) -> Result<[Value; 2]> {
        let (root, old, new) = REPLACED.iter().find(|entry| entry.1 == old).context("not listed")?;
        let operation = if *root == "Query" { "query" } else { "mutation" };
        let kind = &field(&self.types, root, new).context("missing")?["type"];
        let typed = format!("{operation}{{answer:{new}{}{}}}", arguments[1], selection(&self.types, kind));
        let json = format!("{operation}{{answer:{old}{}}}", arguments[0]);
        Ok([self.ask(token, &json).await?, self.ask(token, &typed).await?])
    }

    async fn assert_same_answer(&self, token: &str, old: &str, arguments: [&str; 2]) -> Result<Value> {
        let [json, typed] = self.both(Some(token), old, arguments).await?;
        assert!(json["errors"].is_null() && typed["errors"].is_null(), "{old}: {json} {typed}");
        assert_same(&json["data"]["answer"], &typed["data"]["answer"], old);
        Ok(typed["data"]["answer"].clone())
    }
}

fn reasons(answer: &Value) -> Vec<(Value, Value)> {
    list(&answer["errors"])
        .iter()
        .map(|error| (error["message"].clone(), error["extensions"].clone()))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn typed_fields_refuse_the_same_callers_for_the_same_reasons() -> Result<()> {
    let server = Server::start().await?;
    let nobody = "00000000-0000-0000-0000-000000000001";
    let same = |arguments: &str| [arguments.to_owned(), arguments.to_owned()];
    // Arguments of the old and the new field, and whether a member is refused as well.
    let cases = [
        ("liveTv", same("(guide:true,refresh:true)"), false),
        ("liveTvSettings", same(""), true),
        ("liveTvRecordings", same(""), false),
        ("kodiMenu", same(r#"(sourceId:"missing",folder:"root")"#), true),
        ("viewingHistory", same(""), true),
        ("viewerHistory", same(&format!("(userId:\"{nobody}\")")), true),
        ("viewerOverview", same(""), true),
        ("uploadHistory", same("(input:{})"), true),
        ("playStatistics", same("(days:7)"), true),
        ("configureLiveTv", same(r#"(enabled:true,freeProvider:"")"#), true),
        (
            "addLiveTvSource",
            same(r#"(name:"Tuner",kind:"m3u",url:"http://127.0.0.1:9/list")"#),
            true,
        ),
        ("removeLiveTvSource", same(r#"(sourceId:"missing")"#), true),
        ("refreshLiveTv", same(""), true),
        (
            "configureLiveTvDvr",
            same(r#"(directory:"",prePaddingMinutes:1,postPaddingMinutes:1,retentionDays:1)"#),
            true,
        ),
        ("startLiveTv", same(r#"(channelId:"missing")"#), true),
        (
            "scheduleLiveTvRecording",
            [
                r#"(channelId:"missing",startsAt:"1797944030267")"#.to_owned(),
                r#"(channelId:"missing",startsAt:1797944030267)"#.to_owned(),
            ],
            true,
        ),
        ("cancelLiveTvRecording", same(r#"(id:"missing")"#), true),
    ];
    assert_eq!(cases.len(), REPLACED.len(), "a replaced field is not covered");
    for (old, arguments, member_refused) in &cases {
        let arguments = [arguments[0].as_str(), arguments[1].as_str()];
        let [json, typed] = server.both(None, old, arguments).await?;
        assert!(!reasons(&json).is_empty(), "{old} answers a signed-out caller: {json}");
        assert_eq!(reasons(&json), reasons(&typed), "{old}, signed out");
        assert!(typed["data"]["answer"].is_null(), "{old}: {typed}");

        let [json, typed] = server.both(Some(&server.member), old, arguments).await?;
        assert_eq!(!reasons(&json).is_empty(), *member_refused, "{old}, member: {json}");
        assert_eq!(reasons(&json), reasons(&typed), "{old}, member");
        if !member_refused {
            assert_same(&json["data"]["answer"], &typed["data"]["answer"], old);
        }
    }
    // None of the refused calls changed anything.
    let settings = server.app.live_tv_settings(&server.app.system_actor())?;
    assert_eq!(settings["enabled"], false);
    assert_eq!(settings["sources"], json!([]));
    Ok(())
}

/// A tuner that lists one channel with two programmes and has no picture.
fn tuner() -> Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let url = format!("http://{}", listener.local_addr()?);
    let base = url.clone();
    std::thread::spawn(move || {
        for socket in listener.incoming() {
            let Ok(mut socket) = socket else { return };
            let mut request = [0; 8192];
            let size = socket.read(&mut request).unwrap_or(0);
            let text = String::from_utf8_lossy(&request[..size]);
            let now = chrono::Utc::now();
            let at = |hours| (now + chrono::Duration::hours(hours)).format("%Y%m%d%H%M%S +0000");
            let body = if text.starts_with("GET /discover.json ") {
                json!({"FriendlyName":"Tuner","TunerCount":2}).to_string()
            } else if text.starts_with("GET /lineup.json ") {
                json!([{"GuideNumber":"7.1","GuideName":"News & more","URL":format!("{base}/auto/v7.1")}])
                    .to_string()
            } else {
                format!(
                    r#"<tv><channel id="news"><display-name>7.1</display-name></channel>
                    <programme channel="news" start="{}" stop="{}"><title>Now</title><desc>On now</desc><category>News</category><new/></programme>
                    <programme channel="news" start="{}" stop="{}"><title>Later</title></programme></tv>"#,
                    at(-1), at(1), at(1), at(2)
                )
            };
            let head = "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length:";
            let _ = write!(socket, "{head} {}\r\n\r\n{body}", body.len());
        }
    });
    Ok(url)
}

#[tokio::test(flavor = "multi_thread")]
async fn typed_fields_hold_the_same_data_as_the_json_fields() -> Result<()> {
    let server = Server::start().await?;
    let owner = &server.owner;
    let url = tuner()?;
    let settings = r#"(enabled:true,freeProvider:"pluto")"#;
    let saved = server.assert_same_answer(owner, "configureLiveTv", [settings; 2]).await?;
    assert_eq!(saved["freeProvider"], "pluto");

    let kind = &field(&server.types, "Mutation", "connectLiveTvSource").unwrap()["type"];
    let added = server
        .ask(
            Some(owner),
            &format!(
                r#"mutation{{connectLiveTvSource(name:"Den",kind:"hdhomerun",url:"{url}",guideUrl:"{url}/guide.xml"){}}}"#,
                selection(&server.types, kind)
            ),
        )
        .await?;
    let source = &added["data"]["connectLiveTvSource"]["sources"][0];
    assert_eq!(source["channelCount"], 1, "{added}");
    assert!(source["refreshedAt"].as_i64().unwrap() > i64::from(i32::MAX));

    let folder = server.directory.path().display().to_string();
    let dvr = format!(
        "(directory:{},prePaddingMinutes:1,postPaddingMinutes:2,retentionDays:3)",
        json!(folder)
    );
    let saved = server.assert_same_answer(owner, "configureLiveTvDvr", [&dvr; 2]).await?;
    assert_eq!(saved["dvr"]["retentionDays"], 3);
    let saved = server.assert_same_answer(owner, "liveTvSettings", [""; 2]).await?;
    assert_eq!(saved["sources"][0]["tunerCount"], 2);

    // The server's clock moves between the two questions, so it is compared by itself.
    let [json, typed] = server.both(Some(owner), "liveTv", ["(guide:true)"; 2]).await?;
    let [mut json, mut typed] = [json, typed].map(|mut value| value["data"]["answer"].take());
    let clocks = [&mut json, &mut typed].map(|value| value["serverTime"].take().as_i64().unwrap());
    assert!((clocks[1] - clocks[0]).abs() < 60_000 && clocks[0] > i64::from(i32::MAX));
    assert_same(&json, &typed, "liveTv");
    let channel = &typed["channels"][0];
    assert_eq!(channel["programs"][0]["title"], "Now", "{typed}");
    assert_eq!(channel["programs"][0]["isNew"], true);
    assert_eq!(typed["dvrSupported"], true);
    assert_eq!(typed["provider"]["name"], "Pluto TV");

    // Asking twice for the same programme answers with the same recording.
    let id = channel["id"].as_str().unwrap();
    let start = &channel["programs"][1]["startsAt"];
    let arguments = [
        format!("(channelId:\"{id}\",startsAt:\"{start}\")"),
        format!("(channelId:\"{id}\",startsAt:{start})"),
    ];
    let recording = server
        .assert_same_answer(owner, "scheduleLiveTvRecording", [&arguments[0], &arguments[1]])
        .await?;
    assert_eq!(recording["status"], "scheduled");
    assert_eq!(recording["startsAt"], *start);
    let recordings = server.assert_same_answer(owner, "liveTvRecordings", [""; 2]).await?;
    assert_eq!(recordings, json!([recording]));
    let arguments = format!("(id:{})", recording["id"]);
    let recording = server.assert_same_answer(owner, "cancelLiveTvRecording", [&arguments; 2]).await?;
    assert_eq!(recording["status"], "cancelled");

    // Each refresh writes down when it ran, and each of these two questions is one.
    let [json, typed] = server.both(Some(owner), "refreshLiveTv", [""; 2]).await?;
    let [mut json, mut typed] = [json, typed].map(|mut value| value["data"]["answer"].take());
    for time in ["refreshedAt", "guideCheckedAt"] {
        let times = [&mut json, &mut typed]
            .map(|value| value["sources"][0][time].take().as_i64().unwrap());
        assert!(times[1] >= times[0] && times[0] > i64::from(i32::MAX), "{time}: {times:?}");
    }
    assert_same(&json, &typed, "refreshLiveTv");

    let arguments = format!("(sourceId:{})", source["id"]);
    let left = server.assert_same_answer(owner, "removeLiveTvSource", [&arguments; 2]).await?;
    assert_eq!(left["sources"], json!([]));

    let viewers = server.assert_same_answer(owner, "viewerOverview", [""; 2]).await?;
    assert_eq!(viewers.as_array().unwrap().len(), 2, "{viewers}");
    let arguments = format!("(userId:{})", viewers[0]["userId"]);
    server.assert_same_answer(owner, "viewerHistory", [&arguments; 2]).await?;
    server.assert_same_answer(owner, "viewingHistory", [""; 2]).await?;
    server.assert_same_answer(owner, "uploadHistory", ["(input:{})"; 2]).await?;
    let report = server.assert_same_answer(owner, "playStatistics", ["(days:7)"; 2]).await?;
    assert_eq!(report["days"].as_array().unwrap().len(), 7);
    Ok(())
}
