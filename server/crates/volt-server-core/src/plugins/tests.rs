use std::sync::Arc;

use anyhow::Result;
use serde_json::{Value, json};
use uuid::Uuid;
use volt_model::identity::access::AssignableRole;
use volt_model::identity::ids::UserId;
use volt_test_support::plugin::Script;

use super::installed::{Person, PluginRuntime};
use crate::AppConfig;
use crate::identity::model::CreateUserCommand;
use crate::identity::profile::{AgeGroup, ViewingRule};
use crate::identity::service::IdentityService;
use crate::library::persistence::StoreLibraryRepository;
use crate::metadata::model::{
    EnrichmentOutcome, EpisodeSeed, MovieSeed, ResolvedEpisodeMetadata, ResolvedMovieMetadata,
    TitleKind, TitleMatch, TitleRef, WantedTitle,
};
use crate::metadata::service::{MetadataEnrichmentProvider, MetadataService};
use crate::notifications::service::NotificationService;
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{SqlArg, SqlRuntime, StoreDatastore};
use crate::persistence::test_databases::on_each_database;

/// Knows a movie for everybody, a movie for adults, and a show.
#[derive(Debug)]
struct Titles;

fn known(kind: TitleKind) -> Vec<(&'static str, &'static str, &'static str)> {
    match kind {
        TitleKind::Movie => vec![("1", "Mild", "PG"), ("2", "Wild", "18")],
        TitleKind::Series => vec![("3", "Mild Show", "PG")],
    }
}

fn title(id: &str, name: &str) -> TitleMatch {
    TitleMatch {
        reference: TitleRef::new("tmdb", id),
        title: name.into(),
        original_title: None,
        year: Some(2020),
        overview: None,
        poster_url: None,
    }
}

impl MetadataEnrichmentProvider for Titles {
    fn enrich_movies(
        &self,
        _: &[MovieSeed],
    ) -> Result<(Vec<EnrichmentOutcome<ResolvedMovieMetadata>>, u32, u32)> {
        Ok((Vec::new(), 0, 0))
    }

    fn enrich_episodes(
        &self,
        _: &[EpisodeSeed],
    ) -> Result<(Vec<EnrichmentOutcome<ResolvedEpisodeMetadata>>, u32, u32)> {
        Ok((Vec::new(), 0, 0))
    }

    fn search_titles(&self, kind: TitleKind, _: &str, _: Option<u16>) -> Result<Vec<TitleMatch>> {
        Ok(known(kind).into_iter().map(|(id, name, _)| title(id, name)).collect())
    }

    fn wanted_title(&self, kind: TitleKind, reference: &TitleRef) -> Result<Option<WantedTitle>> {
        Ok(known(kind).into_iter().find(|(id, ..)| *id == reference.value).map(
            |(id, name, certificate)| WantedTitle {
                details: title(id, name),
                references: vec![reference.clone(), TitleRef::new("imdb", format!("tt{id}"))],
                certificate: Some(certificate.into()),
            },
        ))
    }
}

struct Home {
    datastore: StoreDatastore,
    config: AppConfig,
    plugins: PluginRuntime,
    owner: Person,
    member: Person,
}

fn text(value: impl ToString) -> SqlArg {
    SqlArg::Text(value.to_string())
}

fn at_home(case: impl Fn(Home)) {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _runtime = runtime.enter();
    on_each_database(|config, datastore| {
        case(Home::new(config, datastore));
        Ok(())
    })
    .unwrap();
}

fn plugins(config: &AppConfig, datastore: &StoreDatastore) -> PluginRuntime {
    let identity = IdentityService::new(datastore.clone());
    let library = StoreLibraryRepository::new(datastore.clone());
    let notifications = NotificationService::new(
        datastore.clone(),
        identity.clone(),
        Arc::new(library.clone()),
        config.clone(),
    )
    .unwrap();
    let metadata = MetadataService::with_providers(library, vec![Arc::new(Titles)]);
    PluginRuntime::new(datastore.clone(), identity, notifications, metadata, 8096).unwrap()
}

fn person(id: UserId, is_owner: bool) -> Person {
    Person {
        id: id.to_string(),
        name: "Somebody".into(),
        is_owner,
        at_television: false,
        language: "de".into(),
        rule: ViewingRule::default(),
    }
}

impl Home {
    fn new(config: AppConfig, datastore: StoreDatastore) -> Self {
        let plugins = plugins(&config, &datastore);
        let owner = plugins.identity.bootstrap_owner("owner", "Owner", "secret-password").unwrap().id;
        let member = plugins
            .identity
            .create_user(CreateUserCommand {
                username: "member".into(),
                display_name: "Member".into(),
                password: "secret-password".into(),
                role: AssignableRole::User,
            })
            .unwrap()
            .id;
        Self { owner: person(owner, true), member: person(member, false), plugins, config, datastore }
    }

    fn sql(&self, statement: &'static str, args: Vec<SqlArg>) {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "test", move |tx| {
                let args = args.clone();
                Box::pin(async move { tx.execute(statement, &args).await })
            })
            .await
        })
        .unwrap();
    }

    /// What VOLT says when a plugin of this person's asks for something.
    fn ask_as(&self, person: &Person, method: &'static str, input: Value) -> Result<Value, String> {
        self.run(person, Script::new("demo").asks(method, input))
    }

    fn ask(&self, method: &'static str, input: Value) -> Result<Value, String> {
        self.ask_as(&self.member, method, input)
    }

    fn run(&self, person: &Person, script: Script) -> Result<Value, String> {
        self.plugins.install(&script.repeats_volt().zip()).unwrap();
        self.plugins
            .answer("demo", "main", person)
            .map_err(|error| error.to_string())
    }

    fn inbox(&self, person: &Person) -> Vec<(String, String)> {
        let user: UserId = person.id.parse().unwrap();
        let actor = self.plugins.identity.background_actor_for(user).unwrap().unwrap();
        self.plugins
            .notifications
            .list(&actor, user)
            .unwrap()
            .into_iter()
            .filter(|message| !message.read)
            .map(|message| (message.title, message.link))
            .collect()
    }
}

#[test]
fn a_plugin_is_installed_updated_switched_off_and_removed() {
    at_home(|home| {
        let plugins = &home.plugins;
        let first = Script::new("demo").asks("storage.set", json!({ "key": "a", "value": { "title": "Kept" } }));
        assert_eq!(plugins.inspect(&first.zip()).unwrap().installed_version, None);
        assert_eq!(plugins.install(&first.zip()).unwrap(), ("demo".to_string(), false));
        assert_eq!(plugins.open_page("demo", "main", &json!({}), &home.member).unwrap().title, "");

        let second = Script::new("demo")
            .with("version", json!("2.0.0"))
            .asks("storage.get", json!({ "key": "a" }))
            .repeats_volt();
        assert_eq!(plugins.inspect(&second.zip()).unwrap().installed_version.as_deref(), Some("1.0.0"));
        assert_eq!(plugins.install(&second.zip()).unwrap(), ("demo".to_string(), true));

        // It is still there after a restart, with what it stored.
        let restarted = self::plugins(&home.config, &home.datastore);
        let open = |plugins: &PluginRuntime| plugins.open_page("demo", "main", &json!({}), &home.member);
        assert_eq!(open(&restarted).unwrap().title, "Kept");
        assert_eq!(restarted.list()[0].manifest.version, "2.0.0");

        plugins.set_enabled("demo", false).unwrap();
        assert!(plugins.pages("en", true).is_empty());
        assert!(open(plugins).is_err());
        assert!(!self::plugins(&home.config, &home.datastore).list()[0].enabled);
        // An update must not turn it on again.
        plugins.install(&second.zip()).unwrap();
        assert!(!plugins.list()[0].enabled);
        plugins.set_enabled("demo", true).unwrap();
        assert_eq!(open(plugins).unwrap().title, "Kept");

        plugins.remove("demo").unwrap();
        assert!(plugins.remove("demo").is_err());
        plugins.install(&second.zip()).unwrap();
        assert!(open(plugins).is_err() || open(plugins).unwrap().title.is_empty());
        assert!(plugins.install(b"not a zip").is_err());
        assert_eq!(plugins.list().len(), 1);
    });
}

#[test]
fn pages_are_named_in_the_persons_language_and_the_owners_stay_private() {
    at_home(|home| {
        home.plugins.install(&Script::new("demo").zip()).unwrap();
        let titles = |language, is_owner| {
            home.plugins.pages(language, is_owner).into_iter().map(|page| page.title).collect::<Vec<_>>()
        };
        assert_eq!(titles("de", false), ["Vorführseite"]);
        assert_eq!(titles("en", true), ["Demo page", "Manage"]);
        let manage = |person| home.plugins.open_page("demo", "manage", &json!({}), person);
        assert!(manage(&home.owner).is_ok());
        assert!(manage(&home.member).unwrap_err().to_string().contains("owner"));
        let act = |page, person| home.plugins.act("demo", page, "x", &json!({}), &json!({}), person);
        assert!(act("manage", &home.member).is_err());
        assert!(act("main", &home.member).unwrap().view.is_some());
        assert!(act("other", &home.owner).is_err());
    });
}

#[test]
fn a_refusal_changes_nothing_and_a_crash_is_reported_to_the_owner() {
    at_home(|home| {
        let store = |answer| {
            Script::new("demo").asks("storage.set", json!({ "key": "a", "value": 1 })).answers(answer)
        };
        let open = || home.plugins.open_page("demo", "main", &json!({}), &home.member);
        home.plugins.install(&store(json!({ "error": "Not today." })).zip()).unwrap();
        assert_eq!(open().unwrap_err().to_string(), "Not today.");
        assert_eq!(home.plugins.list()[0].problem, None);
        assert_eq!(home.ask("storage.get", json!({ "key": "a" })), Ok(Value::Null));

        home.plugins.install(&store(json!("nonsense")).zip()).unwrap();
        assert!(open().unwrap_err().to_string().contains("had a problem"));
        assert!(home.plugins.list()[0].problem.is_some());
        assert_eq!(home.ask("storage.get", json!({ "key": "a" })), Ok(Value::Null));

        home.plugins.install(&store(json!({ "ok": {} })).zip()).unwrap();
        open().unwrap();
        assert_eq!(home.ask("storage.get", json!({ "key": "a" })), Ok(json!(1)));
    });
}

#[test]
fn stored_values_are_found_by_the_start_of_their_key() {
    at_home(|home| {
        let mut script = Script::new("demo");
        for key in ["a:1", "a:2", "A:3", "a%4", "b:1"] {
            script = script.asks("storage.set", json!({ "key": key, "value": key }));
        }
        home.run(&home.member, script).unwrap();
        let changed = Script::new("demo")
            .asks("storage.delete", json!({ "key": "a:1" }))
            .asks("storage.set", json!({ "key": "a:5", "value": 5 }))
            .asks("storage.list", json!({ "prefix": "a:" }));
        // What the same call changed counts already.
        assert_eq!(home.run(&home.member, changed), Ok(json!({ "a:2": "a:2", "a:5": 5 })));
        assert_eq!(home.ask("storage.list", json!({ "prefix": "a:" })), Ok(json!({ "a:2": "a:2", "a:5": 5 })));
        assert_eq!(home.ask("storage.list", json!({})).unwrap().as_object().unwrap().len(), 5);
        assert!(home.ask("storage.set", json!({ "key": "", "value": 1 })).is_err());

        // One plugin can't read another's.
        let other = Script::new("other").asks("storage.list", json!({})).repeats_volt();
        home.plugins.install(&other.zip()).unwrap();
        assert_eq!(home.plugins.answer("other", "main", &home.member).unwrap(), json!({}));
    });
}

#[test]
fn titles_above_a_persons_age_are_never_shown() {
    at_home(|home| {
        let names = |person: &Person| {
            let found = home.ask_as(person, "titles.search", json!({ "query": "mild" })).unwrap();
            let found = found.as_array().unwrap().iter();
            found.map(|title| title["title"].as_str().unwrap().to_string()).collect::<Vec<_>>()
        };
        let mut kid = home.member.clone();
        kid.rule = AgeGroup::Kid.into();
        assert_eq!(names(&home.member), ["Mild", "Mild Show", "Wild"]);
        assert_eq!(names(&kid), ["Mild", "Mild Show"]);
        let get = |person, reference: &str| {
            home.ask_as(person, "titles.get", json!({ "kind": "movie", "reference": reference })).unwrap()
        };
        assert_eq!(get(&home.member, "tmdb:2")["references"], json!(["tmdb:2", "imdb:tt2"]));
        assert_eq!(get(&kid, "tmdb:2"), Value::Null);
        assert_eq!(get(&home.member, "tmdb:9"), Value::Null);
    });
}

#[test]
fn a_title_in_a_library_is_found_for_those_who_can_watch_it() {
    at_home(|home| {
        let (library, movie, source) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        home.sql(
            "INSERT INTO library_roots (library_root_id, name, path, created_at_ms)
             VALUES ({}, 'Films', '/films', 0)",
            vec![text(library)],
        );
        home.sql(
            "INSERT INTO movies (movie_id, library_root_id, title, metadata_complete, created_at_ms, updated_at_ms)
             VALUES ({}, {}, 'Mild', {}, 0, 0)",
            vec![text(movie), text(library), SqlArg::Bool(true)],
        );
        home.sql(
            "INSERT INTO metadata_external_refs (owner_kind, owner_id, namespace, value)
             VALUES ('movie', {}, 'tmdb', '1')",
            vec![text(movie)],
        );
        let find = || {
            let titles = json!([
                { "kind": "movie", "references": ["imdb:tt1", "tmdb:1"] },
                { "kind": "series", "references": ["tmdb:1"] },
            ]);
            home.ask("library.find", json!({ "titles": titles, "people": [home.owner.id, home.member.id] }))
        };
        // Its file isn't readable yet.
        assert_eq!(find(), Ok(json!([[], []])));
        home.sql(
            "INSERT INTO media_sources (media_source_id, library_root_id, owner_kind, owner_id, absolute_path,
                relative_path, display_name, file_size_bytes, modified_at_ms, availability_status, probe_status,
                audio_tracks_json, subtitle_tracks_json, created_at_ms, updated_at_ms, last_seen_at_ms)
             VALUES ({}, {}, 'movie', {}, '/films/a.mkv', 'a.mkv', 'a', 1, 0, 'available', 'ready', '[]', '[]', 0, 0, 0)",
            vec![text(source), text(library), text(movie)],
        );
        let item = format!("movie:{movie}");
        assert_eq!(find(), Ok(json!([[{ "item": item, "people": [home.owner.id] }], []])));
        home.sql(
            "INSERT INTO scoped_entitlements (user_id, resource_kind, resource_id, entitlement)
             VALUES ({}, 'library', {}, 'browse')",
            vec![text(&home.member.id), text(library)],
        );
        let both = json!([home.owner.id, home.member.id]);
        assert_eq!(find(), Ok(json!([[{ "item": item, "people": both }], []])));
    });
}

#[test]
fn messages_reach_people_until_they_are_settled_or_turned_off() {
    at_home(|home| {
        let send = |to: Value, page: &str| {
            let message = json!({ "to": to, "key": "k", "title": "Hello", "body": "There", "page": page });
            home.ask("messages.send", message).unwrap();
        };
        send(Value::Null, "manage");
        assert_eq!(home.inbox(&home.owner), [("Hello".into(), "/admin/plugins/demo/manage".into())]);
        assert!(home.inbox(&home.member).is_empty());
        send(json!([home.member.id, Uuid::now_v7().to_string()]), "main");
        send(json!([home.member.id]), "main");
        assert_eq!(home.inbox(&home.member), [("Hello".into(), "/player/plugins/demo/main".into())]);
        home.ask("messages.settle", json!({ "key": "k" })).unwrap();
        assert!(home.inbox(&home.member).is_empty());

        let user = home.member.id.parse().unwrap();
        let mut preferences = home.plugins.notifications.preferences(user).unwrap();
        preferences.plugins = false;
        home.plugins.notifications.save_preferences(user, preferences).unwrap();
        send(json!([home.member.id]), "main");
        assert!(home.inbox(&home.member).is_empty());

        // Its links lead nowhere once it is gone.
        send(Value::Null, "manage");
        home.plugins.remove("demo").unwrap();
        assert!(home.inbox(&home.owner).is_empty());
    });
}

#[test]
fn a_plugin_only_gets_what_it_said_it_needs() {
    at_home(|home| {
        for (method, input) in [
            ("titles.search", json!({ "query": "a" })),
            ("library.find", json!({ "titles": [] })),
            ("people.list", json!({})),
            ("messages.send", json!({ "key": "a", "title": "A" })),
            ("http.request", json!({ "url": "https://example.com" })),
            ("http.request", json!({ "url": "http://127.0.0.1:1", "home_network": true })),
        ] {
            let script = Script::new("demo").with("permissions", json!([])).asks(method, input);
            let refused = home.run(&home.member, script).unwrap_err();
            assert!(refused.contains("didn’t say that it needs this"), "{method}: {refused}");
        }
        assert!(home.ask("files.read", json!({})).unwrap_err().contains("doesn’t know"));
        assert_eq!(home.ask("people.list", json!({})).unwrap().as_array().unwrap().len(), 2);
    });
}

#[test]
fn requests_stay_away_from_volt_itself_and_from_home_without_permission() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let service = axum::Router::new().route(
        "/",
        axum::routing::post(|headers: axum::http::HeaderMap, body: String| async move {
            axum::Json(json!({ "key": headers["x-key"].to_str().unwrap(), "body": body }))
        }),
    );
    let listener = runtime.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
    let port = listener.local_addr().unwrap().port();
    runtime.spawn(async move { axum::serve(listener, service).await.unwrap() });
    at_home(|home| {
        let request = |change: Value| {
            let mut request = json!({
                "method": "POST", "url": format!("http://127.0.0.1:{port}/"), "headers": { "X-Key": "k" },
                "body": { "a": 1 }, "home_network": true,
            });
            for (key, value) in change.as_object().unwrap() {
                request[key] = value.clone();
            }
            request
        };
        assert_eq!(
            home.ask("http.request", request(json!({}))),
            Ok(json!({ "status": 200, "body": { "key": "k", "body": "{\"a\":1}" } }))
        );
        for (change, reason) in [
            (json!({ "home_network": false }), "home network"),
            (json!({ "url": "http://127.0.0.1:8096/" }), "VOLT server itself"),
            (json!({ "url": "http://169.254.169.254/" }), "can’t send"),
            (json!({ "headers": { "Host": "a" } }), "header"),
            (json!({ "headers": { "X": "a\r\nb" } }), "header"),
            (json!({ "method": "CONNECT" }), "kind of request"),
        ] {
            let refused = home.ask("http.request", request(change)).unwrap_err();
            assert!(refused.contains(reason), "{refused}");
        }
        let home_only = Script::new("demo")
            .with("permissions", json!(["home_network"]))
            .asks("http.request", request(json!({ "url": "https://1.1.1.1/" })));
        assert!(home.run(&home.member, home_only).unwrap_err().contains("devices at home"));
        let internet_only = Script::new("demo")
            .with("permissions", json!(["internet"]))
            .asks("http.request", request(json!({})));
        assert!(home.run(&home.member, internet_only).unwrap_err().contains("home network"));
    });
}

#[test]
fn background_work_runs_when_its_time_has_come() {
    at_home(|home| {
        let script = || {
            Script::new("demo").with("every_seconds", json!(60)).asks("new_id", json!({})).asks(
                "messages.send",
                json!({ "key": "k", "title": "Ran" }),
            )
        };
        home.plugins.install(&script().zip()).unwrap();
        let ran = |now: i64| {
            home.plugins.run_due(now);
            let ran = !home.inbox(&home.owner).is_empty();
            home.plugins.notifications.forget_plugin("demo").unwrap();
            ran
        };
        assert!(ran(1_000_000));
        assert!(!ran(1_059_000));
        assert!(ran(1_060_000));
        home.plugins.set_enabled("demo", false).unwrap();
        assert!(!ran(9_000_000));
        // Titles depend on a person's age limit, and nobody is asking here.
        let lookup = script().asks("titles.search", json!({ "query": "a" })).repeats_volt();
        home.plugins.install(&lookup.zip()).unwrap();
        home.plugins.set_enabled("demo", true).unwrap();
        assert!(!ran(9_000_000));
        // Asking to run soon doesn't wait for the time to pass.
        home.plugins.install(&script().asks("run_soon", json!({})).zip()).unwrap();
        assert!(ran(9_000_001) && ran(9_000_002));
    });
}
