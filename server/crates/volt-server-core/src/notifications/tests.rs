use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use serde_json::{Value, json};
use tempfile::TempDir;
use uuid::Uuid;
use volt_model::identity::access::AssignableRole;
use volt_model::identity::ids::{SessionId, UserId};
use volt_model::server_events::{
    AddedTitle, AddedTitleKind, LIBRARY_TITLES_ADDED_TOPIC, LibraryTitlesAdded,
    RECORDING_COMPLETED_TOPIC, RECORDING_FAILED_TOPIC, RecordingFinished,
    SERVER_PROBLEM_CLEARED_TOPIC, SERVER_PROBLEM_RAISED_TOPIC, ServerProblem, ServerProblemCode,
};

use super::model::{DeviceOwner, EpisodeAlerts, Notification, NotificationPreferences};
use super::service::{AppFeed, NotificationService};
use super::store::KEPT_PER_USER;
use super::web_push::WebPushSender;
use crate::AppConfig;
use crate::event_bus::EventBus;
use crate::identity::model::CreateUserCommand;
use crate::identity::profile::{AgeGroup, PinChange};
use crate::identity::service::IdentityService;
use crate::library::persistence::StoreLibraryRepository;
use crate::persistence::assembly::DatastoreAssembly;
use crate::persistence::migrations::MigrationMode;
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{SqlArg, SqlRuntime, StoreDatastore};
use crate::server_events::ServerEventsService;

const HOUR: u64 = 60 * 60 * 1000;
const NOW: u64 = 1_800_000_000_000;

fn text(value: impl ToString) -> SqlArg {
    SqlArg::Text(value.to_string())
}

struct Home {
    datastore: StoreDatastore,
    events: ServerEventsService,
    service: NotificationService,
    owner: UserId,
    member: UserId,
    library: String,
    series: String,
    season: String,
    _root: TempDir,
}

/// Runs `case` on SQLite and, when a test server is set up, on PostgreSQL.
fn on_each_database(case: impl Fn(Home)) {
    case(Home::new(None));
    let Ok(url) = std::env::var("VOLT_TEST_POSTGRES_URL") else {
        return;
    };
    let schema = format!("volt_notifications_{}", Uuid::now_v7().simple());
    let admin = |statement: String| {
        let url = url.clone();
        wait_for_sql(async move {
            let pool = sqlx::PgPool::connect(&url).await?;
            sqlx::query(sqlx::AssertSqlSafe(statement))
                .execute(&pool)
                .await?;
            pool.close().await;
            Ok(())
        })
        .unwrap();
    };
    admin(format!("CREATE SCHEMA {schema}"));
    let mut scoped = url::Url::parse(&url).unwrap();
    scoped
        .query_pairs_mut()
        .append_pair("options", &format!("-csearch_path={schema}"));
    case(Home::new(Some(scoped.to_string())));
    admin(format!("DROP SCHEMA {schema} CASCADE"));
}

impl Home {
    fn new(datastore_url: Option<String>) -> Self {
        let root = tempfile::tempdir().unwrap();
        let config = AppConfig {
            database_path: root.path().join("volt.sqlite3"),
            datastore_url,
            ..Default::default()
        };
        let connection = config.datastore_config(MigrationMode::Apply).unwrap();
        let datastore =
            wait_for_sql(
                async move { Ok(DatastoreAssembly::connect(connection).await?.datastore()) },
            )
            .unwrap();
        let identity = IdentityService::new(datastore.clone());
        let owner = identity
            .bootstrap_owner("owner", "Owner", "secret-password")
            .unwrap()
            .id;
        let service = NotificationService::new(
            datastore.clone(),
            identity,
            Arc::new(StoreLibraryRepository::new(datastore.clone())),
            config,
        )
        .unwrap();
        let mut home = Self {
            events: ServerEventsService::new(datastore.clone(), Arc::new(EventBus::default())),
            datastore,
            service,
            owner,
            member: owner,
            library: Uuid::now_v7().to_string(),
            series: Uuid::now_v7().to_string(),
            season: Uuid::now_v7().to_string(),
            _root: root,
        };
        home.sql(
            "INSERT INTO library_roots (library_root_id, name, path, created_at_ms)
             VALUES ({}, 'Shows', '/shows', 0)",
            vec![text(&home.library)],
        );
        home.sql(
            "INSERT INTO series (series_id, library_root_id, title, metadata_complete, created_at_ms, updated_at_ms)
             VALUES ({}, {}, 'Severance', {}, 0, 0)",
            vec![text(&home.series), text(&home.library), SqlArg::Bool(true)],
        );
        home.sql(
            "INSERT INTO seasons (season_id, series_id, season_number, title, created_at_ms, updated_at_ms)
             VALUES ({}, {}, 1, 'Season 1', 0, 0)",
            vec![text(&home.season), text(&home.series)],
        );
        home.member = home.person("member", true);
        home
    }

    fn person(&self, name: &str, sees_library: bool) -> UserId {
        let user = self
            .service
            .identity
            .create_user(CreateUserCommand {
                username: name.into(),
                display_name: name.into(),
                password: "secret-password".into(),
                role: AssignableRole::User,
            })
            .unwrap()
            .id;
        if sees_library {
            self.sql(
                "INSERT INTO scoped_entitlements (user_id, resource_kind, resource_id, entitlement)
                 VALUES ({}, 'library', {}, 'browse')",
                vec![text(user), text(&self.library)],
            );
        }
        user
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

    /// Signs someone in on a new device.
    fn device(&self, user: UserId) -> DeviceOwner {
        let (device, session) = (Uuid::now_v7(), SessionId::new());
        self.sql(
            "INSERT INTO devices (device_id, client_device_id, name, platform, created_at_ms, updated_at_ms, last_seen_at_ms)
             VALUES ({}, {}, 'Phone', 'web', 0, 0, 0)",
            vec![text(device), text(device)],
        );
        self.sql(
            "INSERT INTO sessions (session_id, user_id, device_id, authentication_method, created_at_ms, last_seen_at_ms)
             VALUES ({}, {}, {}, 'local_password', 0, 0)",
            vec![text(session), text(user), text(device)],
        );
        DeviceOwner {
            user_id: user,
            session_id: session,
        }
    }

    fn likes_the_show(&self, user: UserId) {
        self.sql(
            "INSERT INTO user_item_data (user_id, item_kind, item_id, is_favorite, played, play_count, updated_at_ms)
             VALUES ({}, 'series', {}, {}, {}, 0, 0)",
            vec![
                text(user),
                text(&self.series),
                SqlArg::Bool(true),
                SqlArg::Bool(false),
            ],
        );
    }

    fn prefers(&self, user: UserId, preferences: NotificationPreferences) {
        self.service.save_preferences(user, preferences).unwrap();
    }

    fn add_titles(&self, first_import: bool, items: Vec<AddedTitle>) {
        self.events
            .record(
                LIBRARY_TITLES_ADDED_TOPIC,
                &LibraryTitlesAdded {
                    library_root_id: self.library.clone(),
                    first_import,
                    total_count: items.len() as u64,
                    batch_id: "batch".into(),
                    items,
                },
            )
            .unwrap();
    }

    fn add_episodes(&self, numbers: &[i32]) {
        let episodes = numbers.iter().map(|number| AddedTitle {
            item_kind: AddedTitleKind::Episode,
            item_id: format!("episode-{number}"),
            title: format!("Part {number}"),
            year: None,
            series_id: Some(self.series.clone()),
            series_title: Some("Severance".into()),
            season_number: Some(1),
            episode_number: Some(*number),
        });
        self.add_titles(false, episodes.collect());
    }

    fn movie(&self, title: &str) -> AddedTitle {
        let id = Uuid::now_v7().to_string();
        self.sql(
            "INSERT INTO movies (movie_id, library_root_id, title, metadata_complete, created_at_ms, updated_at_ms)
             VALUES ({}, {}, {}, {}, 0, 0)",
            vec![text(&id), text(&self.library), text(title), SqlArg::Bool(true)],
        );
        AddedTitle {
            item_kind: AddedTitleKind::Movie,
            item_id: id,
            title: title.into(),
            year: Some(1999),
            series_id: None,
            series_title: None,
            season_number: None,
            episode_number: None,
        }
    }

    fn inbox(&self, user: UserId) -> Vec<Notification> {
        let actor = self
            .service
            .identity
            .background_actor_for(user)
            .unwrap()
            .unwrap();
        self.service.list(&actor, user).unwrap()
    }

    fn unread_titles(&self, user: UserId) -> Vec<String> {
        self.inbox(user)
            .into_iter()
            .filter(|notification| !notification.read)
            .map(|notification| notification.title)
            .collect()
    }

    fn dispatch(&self, now: u64) {
        self.service.dispatch(now).unwrap();
    }
}

#[test]
fn new_episodes_reach_the_people_who_watch_the_show() {
    on_each_database(|home| {
        home.likes_the_show(home.member);
        home.add_episodes(&[1]);
        home.dispatch(NOW);
        home.dispatch(NOW);

        let inbox = home.inbox(home.member);
        assert_eq!(inbox.len(), 1);
        assert_eq!(inbox[0].title, "New episode of Severance");
        assert_eq!(inbox[0].body, "Season 1, episode 1: Part 1");
        assert_eq!(
            inbox[0].link,
            format!("/player/open/series:{}", home.series)
        );
        assert!(home.inbox(home.owner).is_empty());

        // More of the same show joins the unread one, but not one that was read.
        home.add_episodes(&[2, 3]);
        home.dispatch(NOW + HOUR);
        assert_eq!(
            home.unread_titles(home.member),
            ["3 new episodes of Severance"]
        );
        assert_eq!(home.inbox(home.member)[0].body, "Season 1, episodes 1 to 3");
        home.service.mark_read(home.member, None).unwrap();
        home.add_episodes(&[4]);
        home.dispatch(NOW + 2 * HOUR);
        assert_eq!(
            home.unread_titles(home.member),
            ["New episode of Severance"]
        );
        assert_eq!(home.inbox(home.member).len(), 2);

        // Nor does it join yesterday's.
        home.add_episodes(&[5]);
        home.dispatch(NOW + 27 * HOUR);
        assert_eq!(home.unread_titles(home.member).len(), 2);
    });
}

#[test]
fn a_persons_choices_decide_what_they_hear() {
    on_each_database(|home| {
        let series = home.series.as_str();
        let follows = |user| home.service.series_alerts(user, series).unwrap();
        assert!(!follows(home.owner).following);
        home.service
            .follow_series(home.owner, series, true)
            .unwrap();
        assert!(follows(home.owner).following && follows(home.owner).chosen);

        home.likes_the_show(home.member);
        assert!(follows(home.member).following && !follows(home.member).chosen);
        home.service
            .follow_series(home.member, series, false)
            .unwrap();
        home.add_episodes(&[1]);
        home.dispatch(NOW);
        assert_eq!(home.inbox(home.owner).len(), 1);
        assert!(home.inbox(home.member).is_empty());

        // "All shows" still leaves out one that was muted.
        let all = NotificationPreferences {
            new_episodes: EpisodeAlerts::All,
            ..Default::default()
        };
        home.prefers(home.member, all);
        let other = home.person("other", true);
        home.prefers(other, all);
        home.add_episodes(&[2]);
        home.dispatch(NOW);
        assert!(home.inbox(home.member).is_empty());
        assert_eq!(home.inbox(other).len(), 1);

        let off = NotificationPreferences {
            new_episodes: EpisodeAlerts::Off,
            ..Default::default()
        };
        home.prefers(other, off);
        assert!(!follows(other).following);
        home.service.follow_series(other, series, true).unwrap();
        assert_eq!(
            home.service.preferences(other).unwrap().new_episodes,
            EpisodeAlerts::Following
        );
    });
}

#[test]
fn nobody_hears_about_titles_they_may_not_see() {
    on_each_database(|home| {
        let outsider = home.person("outsider", false);
        let child = home.person("child", true);
        home.service
            .identity
            .set_profile_settings(child, AgeGroup::Kid, PinChange::Keep, None)
            .unwrap();
        for user in [outsider, child, home.member] {
            home.prefers(
                user,
                NotificationPreferences {
                    new_episodes: EpisodeAlerts::All,
                    new_movies: true,
                    ..Default::default()
                },
            );
        }
        home.add_episodes(&[1]);
        home.add_titles(false, vec![home.movie("The Matrix")]);
        home.dispatch(NOW);
        assert!(home.inbox(outsider).is_empty());
        assert!(home.inbox(child).is_empty());
        assert_eq!(home.inbox(home.member).len(), 2);

        // Losing the library also hides what is already in the inbox.
        home.sql(
            "DELETE FROM scoped_entitlements WHERE user_id = {}",
            vec![text(home.member)],
        );
        assert!(home.inbox(home.member).is_empty());
    });
}

#[test]
fn new_movies_are_opt_in_and_a_first_import_is_silent() {
    on_each_database(|home| {
        home.add_titles(false, vec![home.movie("Heat")]);
        home.dispatch(NOW);
        assert!(home.inbox(home.member).is_empty());

        home.prefers(
            home.member,
            NotificationPreferences {
                new_movies: true,
                ..Default::default()
            },
        );
        home.add_titles(true, vec![home.movie("Alien")]);
        home.dispatch(NOW);
        assert!(home.inbox(home.member).is_empty());

        let matrix = home.movie("The Matrix");
        home.add_titles(false, vec![matrix.clone()]);
        home.dispatch(NOW);
        let inbox = home.inbox(home.member);
        assert_eq!(inbox[0].title, "New movie: The Matrix");
        assert_eq!(
            inbox[0].link,
            format!("/player/open/movie:{}", matrix.item_id)
        );

        home.add_titles(false, vec![home.movie("Ronin")]);
        home.dispatch(NOW);
        let inbox = home.inbox(home.member);
        assert_eq!(inbox.len(), 1);
        assert_eq!(inbox[0].title, "2 new movies");
        assert_eq!(inbox[0].body, "The Matrix (1999) and Ronin (1999)");
        assert_eq!(
            inbox[0].link,
            format!("/player/open/library:{}", home.library)
        );
    });
}

#[test]
fn recordings_tell_only_their_owner() {
    on_each_database(|home| {
        let recording = |id: &str, error: Option<&str>| RecordingFinished {
            recording_id: id.into(),
            owner_user_id: home.member.to_string(),
            title: "News".into(),
            channel_name: "One".into(),
            error: error.map(Into::into),
        };
        home.events
            .record(RECORDING_COMPLETED_TOPIC, &recording("a", None))
            .unwrap();
        home.events
            .record(
                RECORDING_FAILED_TOPIC,
                &recording("b", Some("The disk is full.")),
            )
            .unwrap();
        home.dispatch(NOW);
        let mut titles = home.unread_titles(home.member);
        titles.sort();
        assert_eq!(titles, ["Recorded: News", "Recording failed: News"]);
        assert!(home.inbox(home.owner).is_empty());
    });
}

#[test]
fn server_problems_reach_admins_until_they_clear() {
    on_each_database(|home| {
        let problem = ServerProblem {
            code: ServerProblemCode::LowDisk,
            key: "disk:/".into(),
            title: "The server is running out of space".into(),
            message: "Only 1 GB is free.".into(),
        };
        // One unreadable event must not stop the ones after it.
        home.events
            .record(SERVER_PROBLEM_RAISED_TOPIC, &json!({ "code": "later" }))
            .unwrap();
        home.events
            .record(SERVER_PROBLEM_RAISED_TOPIC, &problem)
            .unwrap();
        home.dispatch(NOW);
        assert_eq!(home.unread_titles(home.owner), [problem.title.as_str()]);
        assert_eq!(home.inbox(home.owner)[0].link, "/admin/operations");
        assert!(home.inbox(home.member).is_empty());

        home.events
            .record(SERVER_PROBLEM_CLEARED_TOPIC, &problem)
            .unwrap();
        home.dispatch(NOW);
        assert!(home.unread_titles(home.owner).is_empty());
        assert_eq!(home.inbox(home.owner).len(), 1);
    });
}

#[test]
fn an_app_collects_each_alert_until_it_has_shown_it() {
    on_each_database(|home| {
        home.likes_the_show(home.member);
        home.add_episodes(&[1]);
        home.dispatch(NOW);
        let phone = home.device(home.member);
        let secret = home.service.register_app(phone).unwrap();
        let collect = |shown: Vec<String>| match home.service.app_feed(&secret, shown, false) {
            Ok(AppFeed::Alerts(alerts)) => alerts,
            other => panic!("{other:?}"),
        };
        assert!(collect(vec![]).is_empty(), "old alerts are not news");

        home.add_episodes(&[2]);
        home.dispatch(NOW);
        let alerts = collect(vec![]);
        assert_eq!(alerts.len(), 1);
        assert_eq!(
            collect(vec![]),
            alerts,
            "an answer that got lost comes again"
        );
        assert!(collect(vec![alerts[0].id.clone()]).is_empty());

        home.add_episodes(&[3]);
        home.dispatch(NOW);
        home.service.mark_read(home.member, None).unwrap();
        assert!(collect(vec![]).is_empty(), "read elsewhere");

        home.sql(
            "UPDATE user_policies SET remote_access_allowed = {} WHERE user_id = {}",
            vec![SqlArg::Bool(false), text(home.member)],
        );
        assert_eq!(
            home.service.app_feed(&secret, vec![], true).unwrap(),
            AppFeed::AwayFromHome
        );
        assert_eq!(
            home.service.app_feed("guess", vec![], false).unwrap(),
            AppFeed::Unknown
        );
        home.sql(
            "UPDATE sessions SET revoked_at_ms = 1 WHERE session_id = {}",
            vec![text(phone.session_id)],
        );
        assert_eq!(
            home.service.app_feed(&secret, vec![], false).unwrap(),
            AppFeed::Unknown
        );
    });
}

/// A push service on this computer that gives one answer after another.
struct PushService {
    address: SocketAddr,
    answers: Arc<Mutex<Vec<&'static str>>>,
    requests: Receiver<String>,
}

impl PushService {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let answers = Arc::new(Mutex::new(Vec::new()));
        let (sender, requests) = channel();
        let next = answers.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut request = Vec::new();
                let mut buffer = [0; 4096];
                // The body is binary, so only the head is kept as text.
                let head = loop {
                    let read = stream.read(&mut buffer).unwrap();
                    request.extend(&buffer[..read]);
                    let text = String::from_utf8_lossy(&request).to_lowercase();
                    let Some(end) = text.find("\r\n\r\n") else {
                        continue;
                    };
                    let length: usize = text
                        .lines()
                        .find_map(|line| line.strip_prefix("content-length: "))
                        .unwrap()
                        .parse()
                        .unwrap();
                    let start = request.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
                    if request.len() >= start + length {
                        break text[..end].to_string();
                    }
                };
                let answer = next.lock().unwrap().remove(0);
                sender.send(head).unwrap();
                write!(
                    stream,
                    "HTTP/1.1 {answer}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                )
                .unwrap();
            }
        });
        Self {
            address,
            answers,
            requests,
        }
    }

    fn answer(&self, answer: &'static str) {
        self.answers.lock().unwrap().push(answer);
    }

    fn calls(&self) -> Vec<String> {
        self.requests.try_iter().collect()
    }
}

fn this_computer(url: &reqwest::Url) -> Result<Vec<SocketAddr>> {
    Ok(url.socket_addrs(|| None)?)
}

#[test]
fn browsers_get_alerts_and_failures_are_handled() {
    on_each_database(|mut home| {
        home.service.push = Arc::new(
            WebPushSender::with_resolver(&WebPushSender::generate_key().unwrap(), this_computer)
                .unwrap(),
        );
        let push = PushService::start();
        home.likes_the_show(home.member);
        let laptop = home.device(home.member);
        home.service
            .store
            .save_endpoint(
                laptop,
                "web_push",
                format!("http://{}/one", push.address),
                Some((
                    "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4".into(),
                    "BTBZMqHH6r4Tts7J_aSIgg".into(),
                )),
                NOW,
            )
            .unwrap();
        let deliver = |now| home.service.deliver(now).unwrap();

        // A busy service is asked again, when it says.
        home.add_episodes(&[1]);
        home.dispatch(NOW);
        push.answer("429 Too Many Requests\r\nRetry-After: 600");
        deliver(NOW);
        let calls = push.calls();
        assert_eq!(calls.len(), 1);
        assert!(calls[0].starts_with("post /one http/1.1"), "{}", calls[0]);
        assert!(calls[0].contains("authorization: vapid t="), "{}", calls[0]);
        assert!(calls[0].contains("content-encoding: aes128gcm"));
        deliver(NOW + 599_000);
        assert!(push.calls().is_empty());
        push.answer("201 Created");
        deliver(NOW + 600_000);
        assert_eq!(push.calls().len(), 1);
        deliver(NOW + HOUR);
        assert!(push.calls().is_empty());

        // It gives up after a while.
        home.service.mark_read(home.member, None).unwrap();
        home.add_episodes(&[2]);
        home.dispatch(NOW);
        for day in 0..7 {
            push.answer("500 Oops");
            deliver(NOW + day * 24 * HOUR);
        }
        assert_eq!(push.calls().len(), 5);
        push.answers.lock().unwrap().clear();

        assert!({
            push.answer("201 Created");
            home.service.test_browser(laptop.session_id).unwrap()
        });

        // A browser that turned alerts off is forgotten.
        home.service.mark_read(home.member, None).unwrap();
        home.add_episodes(&[3]);
        home.dispatch(NOW);
        push.answer("410 Gone");
        deliver(NOW);
        assert!(!home.service.browser_registered(laptop.session_id).unwrap());
        assert!(!home.service.test_browser(laptop.session_id).unwrap());
    });
}

#[test]
fn a_shared_browser_belongs_to_whoever_signed_in_last() {
    on_each_database(|home| {
        let subscription = || {
            serde_json::from_value(json!({
                "endpoint": "https://push.example.com/shared",
                "expirationTime": Value::Null,
                "keys": {
                    "p256dh": "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4",
                    "auth": "BTBZMqHH6r4Tts7J_aSIgg",
                },
            }))
            .unwrap()
        };
        home.likes_the_show(home.member);
        let (first, second) = (home.device(home.member), home.device(home.owner));
        home.service
            .register_browser(first, subscription())
            .unwrap();
        home.add_episodes(&[1]);
        home.dispatch(NOW);
        assert_eq!(home.service.store.due_web_pushes(NOW, 10).unwrap().len(), 1);

        home.service
            .register_browser(second, subscription())
            .unwrap();
        assert!(!home.service.browser_registered(first.session_id).unwrap());
        assert!(home.service.browser_registered(second.session_id).unwrap());
        assert!(
            home.service
                .store
                .due_web_pushes(NOW, 10)
                .unwrap()
                .is_empty()
        );
    });
}

#[test]
fn old_notifications_are_cleaned_up() {
    on_each_database(|home| {
        let recording = |id: u64| RecordingFinished {
            recording_id: id.to_string(),
            owner_user_id: home.member.to_string(),
            title: "News".into(),
            channel_name: "One".into(),
            error: None,
        };
        for id in 0..KEPT_PER_USER as u64 + 5 {
            home.events
                .record(RECORDING_COMPLETED_TOPIC, &recording(id))
                .unwrap();
        }
        home.dispatch(NOW);
        let phone = home.device(home.member);
        home.service.register_app(phone).unwrap();
        home.service.store.prune(NOW).unwrap();
        assert_eq!(home.inbox(home.member).len(), KEPT_PER_USER as usize);

        home.sql(
            "UPDATE sessions SET revoked_at_ms = 1 WHERE session_id = {}",
            vec![text(phone.session_id)],
        );
        home.service.store.prune(NOW + 91 * 24 * HOUR).unwrap();
        assert!(home.inbox(home.member).is_empty());
        assert!(!home.service.app_registered(phone.session_id).unwrap());
    });
}
