use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use volt_model::server_events::{
    AddedTitleKind, LIBRARY_TITLES_ADDED_TOPIC, LibraryTitlesAdded, RECORDING_COMPLETED_TOPIC,
    RECORDING_FAILED_TOPIC, SERVER_PROBLEM_CLEARED_TOPIC, SERVER_PROBLEM_RAISED_TOPIC,
    ServerProblem, ServerProblemCode,
};

use super::ServerEventsService;
use super::problems::{DriveSpace, ProblemMonitor, low_disk_problems};
use super::titles::Settling;
use crate::configuration::service::ConfigurationService;
use crate::event_bus::EventBus;
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{SqlArg, SqlRuntime, StoreDatastore};
use crate::persistence::test_databases::on_each_database;

const MINUTE: u64 = 60_000;

struct Fixture {
    datastore: StoreDatastore,
    events: ServerEventsService,
}

impl Fixture {
    fn new(datastore: StoreDatastore) -> Self {
        let fixture = Self {
            events: ServerEventsService::new(datastore.clone(), Arc::new(EventBus::default())),
            datastore,
        };
        fixture.sql(
            "INSERT INTO library_roots (library_root_id, name, path, created_at_ms)
             VALUES ('lib', 'Shows', '/shows', 0)",
        );
        fixture
    }

    fn sql(&self, statement: &str) {
        let datastore = self.datastore.clone();
        let statement = statement.to_string();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "test", move |tx| {
                let statement = statement.clone();
                Box::pin(async move { tx.execute(&statement, &[]).await })
            })
            .await
        })
        .unwrap();
    }

    fn show(&self, id: &str) {
        self.sql(&format!(
            "INSERT INTO series (series_id, library_root_id, title, metadata_complete, created_at_ms, updated_at_ms)
             VALUES ('{id}', 'lib', 'Show {id}', TRUE, 0, 0)"
        ));
        self.sql(&format!(
            "INSERT INTO seasons (season_id, series_id, season_number, title, created_at_ms, updated_at_ms)
             VALUES ('{id}-s1', '{id}', 1, 'Season 1', 0, 0)"
        ));
    }

    fn episode(&self, show: &str, number: u32, at: u64) -> String {
        let id = format!("{show}-e{number}");
        self.sql(&format!(
            "INSERT INTO episodes (episode_id, series_id, season_id, title, episode_number, metadata_complete, created_at_ms, updated_at_ms)
             VALUES ('{id}', '{show}', '{show}-s1', 'Part {number}', {number}, TRUE, {at}, {at})"
        ));
        id
    }

    fn file(&self, id: &str, owner: Option<&str>, at: u64) {
        let owner = owner.map_or("NULL, NULL".to_string(), |owner| {
            format!("'episode', '{owner}'")
        });
        let state = if owner.starts_with("NULL") {
            "pending"
        } else {
            "ready"
        };
        self.sql(&format!(
            "INSERT INTO media_sources (media_source_id, library_root_id, owner_kind, owner_id, absolute_path,
                relative_path, display_name, file_size_bytes, modified_at_ms, availability_status, probe_status,
                audio_tracks_json, subtitle_tracks_json, created_at_ms, updated_at_ms, last_seen_at_ms)
             VALUES ('{id}', 'lib', {owner}, '/shows/{id}', '{id}', '{id}', 1, 1, 'available', '{state}',
                '[]', '[]', {at}, {at}, {at})"
        ));
    }

    fn announce(&self, now: u64) -> Vec<LibraryTitlesAdded> {
        let before = self.recorded(LIBRARY_TITLES_ADDED_TOPIC).len();
        self.events
            .announce_new_titles(Settling::default(), now)
            .unwrap();
        self.recorded(LIBRARY_TITLES_ADDED_TOPIC)
            .split_off(before)
            .into_iter()
            .map(|payload| serde_json::from_value(payload).unwrap())
            .collect()
    }

    fn recorded(&self, topic: &str) -> Vec<serde_json::Value> {
        self.events
            .event_log
            .list_events_after_topics(0, &[topic], 1_000)
            .unwrap()
            .into_iter()
            .map(|event| event.payload)
            .collect()
    }

    fn finish_import(&self) {
        self.show("old");
        let episode = self.episode("old", 1, 0);
        self.file("old.mkv", Some(&episode), 0);
        assert!(self.announce(2 * MINUTE)[0].first_import);
    }
}

#[test]
fn a_first_import_is_one_event_and_later_episodes_are_another() -> Result<()> {
    on_each_database(|_, datastore| {
        let fixture = Fixture::new(datastore);
        fixture.finish_import();
        assert!(fixture.announce(3 * MINUTE).is_empty());

        for number in [3, 2] {
            let episode = fixture.episode("old", number, 10 * MINUTE);
            fixture.file(&format!("new{number}.mkv"), Some(&episode), 10 * MINUTE);
        }
        assert!(
            fixture.announce(10 * MINUTE + 30_000).is_empty(),
            "still settling"
        );
        let events = fixture.announce(11 * MINUTE);
        assert_eq!(events.len(), 1);
        let event = &events[0];
        assert!(!event.first_import);
        assert_eq!(event.total_count, 2);
        assert_eq!(event.items[0].item_kind, AddedTitleKind::Episode);
        assert_eq!(event.items[0].episode_number, Some(2));
        assert_eq!(event.items[0].season_number, Some(1));
        assert_eq!(event.items[0].series_title.as_deref(), Some("Show old"));
        assert!(
            fixture.announce(20 * MINUTE).is_empty(),
            "announced only once"
        );
        Ok(())
    })
}

#[test]
fn better_files_and_corrected_matches_are_not_new_titles() -> Result<()> {
    on_each_database(|_, datastore| {
        let fixture = Fixture::new(datastore);
        fixture.finish_import();
        fixture.file("old-4k.mkv", Some("old-e1"), 10 * MINUTE);
        assert!(fixture.announce(12 * MINUTE).is_empty());

        fixture.show("right");
        let corrected = fixture.episode("right", 1, 13 * MINUTE);
        fixture.sql(&format!(
            "UPDATE media_sources SET owner_id = '{corrected}'"
        ));
        assert!(fixture.announce(15 * MINUTE).is_empty());
        // The corrected title is known too, so replacing its file stays quiet.
        fixture.file("right-remux.mkv", Some(&corrected), 16 * MINUTE);
        assert!(fixture.announce(18 * MINUTE).is_empty());
        Ok(())
    })
}

#[test]
fn unmatched_files_hold_a_batch_back_but_not_for_ever() -> Result<()> {
    on_each_database(|_, datastore| {
        let fixture = Fixture::new(datastore);
        fixture.finish_import();
        let episode = fixture.episode("old", 2, 10 * MINUTE);
        fixture.file("two.mkv", Some(&episode), 10 * MINUTE);
        fixture.file("unread.mkv", None, 10 * MINUTE);
        assert!(fixture.announce(15 * MINUTE).is_empty());
        assert_eq!(fixture.announce(40 * MINUTE)[0].total_count, 1);
        Ok(())
    })
}

#[test]
fn an_empty_library_has_its_first_import_behind_it_once_scanned() -> Result<()> {
    on_each_database(|_, datastore| {
        let fixture = Fixture::new(datastore);
        assert!(fixture.announce(MINUTE).is_empty());
        fixture.job("library.scan_root.lib", &["succeeded"]);
        assert!(fixture.announce(2 * MINUTE).is_empty());
        fixture.show("a");
        let episode = fixture.episode("a", 1, 10 * MINUTE);
        fixture.file("a.mkv", Some(&episode), 10 * MINUTE);
        assert!(!fixture.announce(12 * MINUTE)[0].first_import);
        Ok(())
    })
}

#[test]
fn long_batches_list_a_hundred_titles_and_count_them_all() -> Result<()> {
    on_each_database(|_, datastore| {
        let fixture = Fixture::new(datastore);
        fixture.show("long");
        for number in 1..=130 {
            let episode = fixture.episode("long", number, 0);
            fixture.file(&format!("{number}.mkv"), Some(&episode), 0);
        }
        let events = fixture.announce(2 * MINUTE);
        assert_eq!(events[0].total_count, 130);
        assert_eq!(events[0].items.len(), 100);
        Ok(())
    })
}

impl Fixture {
    fn job(&self, id: &str, states: &[&str]) {
        let name = id.to_string();
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "test", move |tx| {
                let name = name.clone();
                Box::pin(async move {
                    tx.execute(
                        "INSERT INTO job_definitions (job_id, display_name, owner_kind, owner_id, family_key,
                            schedule_json, enabled, supports_cancellation, concurrency_policy,
                            registration_state, created_at_ms, updated_at_ms)
                         VALUES ({}, 'Job', 'first_party', 'volt-core', 'x', 'manual', {}, {}, 'singleton', 'registered', 0, 0)
                         ON CONFLICT (job_id) DO NOTHING",
                        &[SqlArg::Text(name), SqlArg::Bool(true), SqlArg::Bool(false)],
                    )
                    .await
                })
            })
            .await
        })
        .unwrap();
        for state in states {
            let run = uuid::Uuid::now_v7();
            self.sql(&format!(
                "INSERT INTO job_runs (job_run_id, job_id, trigger_kind, requester_is_system, state,
                    queued_at_ms, supports_cancellation, error_message)
                 VALUES ('{run}', '{id}', 'schedule', TRUE, '{state}',
                    (SELECT COUNT(*) FROM job_runs), FALSE, 'It broke')"
            ));
        }
    }

    fn check(&self) -> Result<Vec<ServerProblemCode>> {
        self.events
            .check_problems(&mut ProblemMonitor::default(), &[])?;
        Ok(self
            .events
            .open_problems()?
            .into_iter()
            .map(|open| open.problem.code)
            .collect())
    }
}

#[test]
fn a_backup_failure_is_reported_at_once_and_other_jobs_get_a_second_chance() -> Result<()> {
    on_each_database(|_, datastore| {
        let fixture = Fixture::new(datastore);
        fixture.job("backups.create", &["failed"]);
        fixture.job("library.other", &["succeeded", "failed"]);
        assert_eq!(fixture.check()?, [ServerProblemCode::BackupFailed]);
        fixture.check()?;
        assert_eq!(fixture.recorded(SERVER_PROBLEM_RAISED_TOPIC).len(), 1);

        fixture.job("backups.create", &["succeeded"]);
        fixture.job("library.other", &["failed", "running"]);
        assert_eq!(fixture.check()?, [ServerProblemCode::JobFailed]);
        let cleared: ServerProblem =
            serde_json::from_value(fixture.recorded(SERVER_PROBLEM_CLEARED_TOPIC).remove(0))?;
        assert_eq!(cleared.key, "job:backups.create");
        Ok(())
    })
}

#[test]
fn a_missing_library_folder_is_reported_after_a_while() -> Result<()> {
    on_each_database(|_, datastore| {
        let fixture = Fixture::new(datastore);
        fixture.sql(
            "INSERT INTO library_root_paths (library_root_id, path, position_index)
         VALUES ('lib', '/nowhere/shows', 0)",
        );
        fixture.job("library.scan_root.lib", &["failed", "failed"]);
        let mut monitor = ProblemMonitor::default();
        fixture.events.check_problems(&mut monitor, &[])?;
        assert_eq!(fixture.events.open_problems()?.len(), 1, "the failing scan");
        monitor.backdate(Duration::from_secs(301));
        fixture.events.check_problems(&mut monitor, &[])?;
        let open = fixture.events.open_problems()?;
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].problem.code, ServerProblemCode::LibraryUnavailable);
        assert_eq!(open[0].problem.title, "Shows can't be reached");
        Ok(())
    })
}

#[test]
fn low_disk_alerts_need_real_recovery_and_scale_with_small_drives() {
    let drive = |available, total| DriveSpace {
        mount: "/data".into(),
        available,
        total,
    };
    const GIB: u64 = 1024 * 1024 * 1024;
    assert_eq!(
        low_disk_problems(&[drive(4 * GIB, 500 * GIB)], |_| false).len(),
        1
    );
    assert!(low_disk_problems(&[drive(6 * GIB, 500 * GIB)], |_| false).is_empty());
    assert_eq!(
        low_disk_problems(&[drive(6 * GIB, 500 * GIB)], |_| true).len(),
        1
    );
    assert!(low_disk_problems(&[drive(8 * GIB, 500 * GIB)], |_| true).is_empty());
    assert!(low_disk_problems(&[drive(2 * GIB, 10 * GIB)], |_| false).is_empty());
    assert!(low_disk_problems(&[drive(0, 0)], |_| false).is_empty());
}

#[test]
fn a_finished_recording_is_recorded_once() -> Result<()> {
    on_each_database(|_, datastore| {
        let fixture = Fixture::new(datastore);
        let store = ConfigurationService::new(fixture.datastore.clone());
        let job = |id: &str, status: &str, unreported: Option<bool>| {
            let mut job = serde_json::json!({
                "id": id, "owner": "user", "source": "tuner", "channelId": "1", "channelName": "One",
                "title": "News", "startsAt": 0, "endsAt": 1, "captureStart": 0, "captureEnd": 1,
                "directory": "/recordings", "expiresAt": null, "status": status,
                "message": (status == "failed").then_some("No signal"),
            });
            // Recordings saved by an older server have no such field.
            if let Some(unreported) = unreported {
                job["unreported"] = unreported.into();
            }
            job
        };
        store.save_override(
            "volt-live-tv-recordings",
            serde_json::json!([
                job("old", "completed", None),
                job("good", "completed", Some(true)),
                job("bad", "failed", Some(true)),
            ]),
        )?;
        for _ in 0..2 {
            crate::live_tv::dvr::report_finished(&store, &fixture.events)?;
        }
        let completed = fixture.recorded(RECORDING_COMPLETED_TOPIC);
        assert_eq!(completed.len(), 1);
        assert_eq!(completed[0]["recording_id"], "good");
        let failed = fixture.recorded(RECORDING_FAILED_TOPIC);
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0]["error"], "No signal");
        Ok(())
    })
}
