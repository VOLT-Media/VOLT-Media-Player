//! Turns server events into notifications for the people they concern.

use std::collections::{BTreeMap, HashMap};

use anyhow::Result;
use serde::de::DeserializeOwned;
use volt_model::events::envelope::EventEnvelope;
use volt_model::identity::ids::LibraryId;
use volt_model::server_events::{
    AddedTitle, AddedTitleKind, LIBRARY_TITLES_ADDED_TOPIC, LibraryTitlesAdded,
    RECORDING_COMPLETED_TOPIC, RECORDING_FAILED_TOPIC, RecordingFinished,
    SERVER_PROBLEM_CLEARED_TOPIC, SERVER_PROBLEM_RAISED_TOPIC, ServerProblem, ServerProblemCode,
};

use super::model::{EpisodeAlerts, NotificationKind, NotificationPreferences};
use super::service::NotificationService;
use super::store::{Draft, DraftText};
use super::wording::TitleLine;
use crate::authz::model::ActorContext;

const TOPICS: [&str; 5] = [
    LIBRARY_TITLES_ADDED_TOPIC,
    RECORDING_COMPLETED_TOPIC,
    RECORDING_FAILED_TOPIC,
    SERVER_PROBLEM_RAISED_TOPIC,
    SERVER_PROBLEM_CLEARED_TOPIC,
];
const EVENTS_PER_READ: u32 = 50;

/// Everyone who may be told something, with what they want to hear.
struct Audience {
    actors: Vec<ActorContext>,
    preferences: HashMap<String, NotificationPreferences>,
}

impl Audience {
    fn members(&self) -> impl Iterator<Item = (&ActorContext, String, NotificationPreferences)> {
        self.actors.iter().filter_map(|actor| {
            let id = actor.user_id()?.to_string();
            let preferences = self.preferences.get(&id).copied().unwrap_or_default();
            Some((actor, id, preferences))
        })
    }
}

impl NotificationService {
    /// Works through every event since the last run.
    pub(super) fn dispatch(&self, now_ms: u64) -> Result<()> {
        loop {
            let events = self.event_log.list_settled_events_after_topics(
                self.store.cursor()?,
                &TOPICS,
                EVENTS_PER_READ,
            )?;
            if events.is_empty() {
                return Ok(());
            }
            let audience = Audience {
                actors: self.identity.background_actors()?,
                preferences: self.store.preferences()?,
            };
            for event in &events {
                self.dispatch_event(event, &audience, now_ms)?;
            }
        }
    }

    fn dispatch_event(
        &self,
        event: &EventEnvelope,
        audience: &Audience,
        now_ms: u64,
    ) -> Result<()> {
        let drafts = match event.topic.0.as_str() {
            LIBRARY_TITLES_ADDED_TOPIC => match decode::<LibraryTitlesAdded>(event) {
                Some(added) => self.new_titles(added, audience)?,
                None => Vec::new(),
            },
            RECORDING_COMPLETED_TOPIC | RECORDING_FAILED_TOPIC => decode(event)
                .map(|recording| finished_recording(recording, audience))
                .unwrap_or_default(),
            SERVER_PROBLEM_RAISED_TOPIC => decode(event)
                .map(|problem| self.problem(&problem, audience))
                .unwrap_or_default(),
            _ => {
                if let Some(problem) = decode::<ServerProblem>(event) {
                    return self
                        .store
                        .settle(problem_group(&problem), Some(event.sequence), now_ms);
                }
                Vec::new()
            }
        };
        self.store.save(drafts, Some(event.sequence), now_ms)
    }

    fn new_titles(&self, added: LibraryTitlesAdded, audience: &Audience) -> Result<Vec<Draft>> {
        // Filling a new library is not news.
        if added.first_import {
            return Ok(Vec::new());
        }
        let library: LibraryId = added.library_root_id.parse()?;
        let titles = if added.total_count > added.items.len() as u64 {
            self.store.batch(&added.batch_id)?
        } else {
            added.items
        };
        let mut movies = Vec::new();
        let mut shows: BTreeMap<String, Vec<AddedTitle>> = BTreeMap::new();
        for title in titles {
            match (title.item_kind, title.series_id.clone()) {
                (AddedTitleKind::Movie, _) => movies.push(title),
                (AddedTitleKind::Episode, Some(series)) => {
                    shows.entry(series).or_default().push(title)
                }
                (AddedTitleKind::Episode, None) => {}
            }
        }

        let mut drafts = Vec::new();
        for (series_id, episodes) in shows {
            let choices = self.store.series_choices(&series_id)?;
            let watchers = self.store.series_audience(&series_id)?;
            let item = format!("series:{series_id}");
            let text = DraftText::Episodes {
                series: episodes[0].series_title.clone().unwrap_or_default(),
                lines: episodes.iter().map(TitleLine::from).collect(),
                series_id: series_id.clone(),
            };
            for (actor, user, preferences) in audience.members() {
                let wanted = match preferences.new_episodes {
                    EpisodeAlerts::Off => false,
                    EpisodeAlerts::All => choices.get(&user) != Some(&false),
                    EpisodeAlerts::Following => choices
                        .get(&user)
                        .copied()
                        .unwrap_or_else(|| watchers.contains(&user)),
                };
                if wanted && self.may_see(actor, Some(library), Some(&item))? {
                    drafts.extend(draft(
                        actor,
                        NotificationKind::NewEpisodes,
                        item.clone(),
                        text.clone(),
                        Some(library),
                    ));
                }
            }
        }
        if movies.is_empty() {
            return Ok(drafts);
        }
        for (actor, _, preferences) in audience.members() {
            if !preferences.new_movies {
                continue;
            }
            let mut lines = Vec::new();
            for movie in &movies {
                if self.may_see(
                    actor,
                    Some(library),
                    Some(&format!("movie:{}", movie.item_id)),
                )? {
                    lines.push(TitleLine::from(movie));
                }
            }
            if !lines.is_empty() {
                drafts.extend(draft(
                    actor,
                    NotificationKind::NewMovies,
                    format!("movies:{library}"),
                    DraftText::Movies {
                        library_id: library,
                        lines,
                    },
                    Some(library),
                ));
            }
        }
        Ok(drafts)
    }

    fn problem(&self, problem: &ServerProblem, audience: &Audience) -> Vec<Draft> {
        audience
            .members()
            .filter(|(actor, _, preferences)| {
                preferences.server_problems && self.authz.can_read_operations(actor).is_ok()
            })
            .filter_map(|(actor, ..)| {
                let link = match problem.code {
                    ServerProblemCode::BackupFailed
                        if self.authz.can_manage_backups(actor).is_ok() =>
                    {
                        "/admin/backups"
                    }
                    ServerProblemCode::LibraryUnavailable
                        if self.authz.can_manage_library_roots(actor).is_ok() =>
                    {
                        "/admin/library"
                    }
                    ServerProblemCode::JobFailed => "/admin/tasks",
                    _ => "/admin/operations",
                };
                draft(
                    actor,
                    NotificationKind::ServerProblem,
                    problem_group(problem),
                    DraftText::Fixed {
                        title: problem.title.clone(),
                        body: problem.message.clone(),
                        link: link.to_string(),
                        item: None,
                    },
                    None,
                )
            })
            .collect()
    }
}

fn finished_recording(recording: RecordingFinished, audience: &Audience) -> Vec<Draft> {
    let (title, body) = match recording.error {
        None => (
            format!("Recorded: {}", recording.title),
            format!("From {}. It is ready to watch.", recording.channel_name),
        ),
        Some(reason) => (
            format!("Recording failed: {}", recording.title),
            format!("From {}. {reason}", recording.channel_name),
        ),
    };
    audience
        .members()
        .filter(|(_, user, preferences)| *user == recording.owner_user_id && preferences.recordings)
        .filter_map(|(actor, ..)| {
            draft(
                actor,
                NotificationKind::Recording,
                format!("recording:{}", recording.recording_id),
                DraftText::Fixed {
                    title: title.clone(),
                    body: body.clone(),
                    link: "/player/live-tv".to_string(),
                    item: None,
                },
                None,
            )
        })
        .collect()
}

fn problem_group(problem: &ServerProblem) -> String {
    format!("problem:{}:{}", problem.code.as_str(), problem.key)
}

fn draft(
    actor: &ActorContext,
    kind: NotificationKind,
    group_key: String,
    text: DraftText,
    library_id: Option<LibraryId>,
) -> Option<Draft> {
    Some(Draft {
        user_id: actor.user_id()?,
        kind,
        group_key,
        text,
        library_id,
    })
}

/// An event this version can't read is skipped, so that it doesn't hold up the rest.
fn decode<T: DeserializeOwned>(event: &EventEnvelope) -> Option<T> {
    serde_json::from_value(event.payload.clone())
        .inspect_err(|error| {
            tracing::warn!(topic = %event.topic.0, %error, "skipped an unreadable server event")
        })
        .ok()
}
