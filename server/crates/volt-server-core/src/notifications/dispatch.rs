//! Turns server events into notifications for the people they concern.

use std::collections::{BTreeMap, HashMap};

use anyhow::Result;
use serde::de::DeserializeOwned;
use volt_model::events::envelope::EventEnvelope;
use volt_model::identity::ids::LibraryId;
use volt_model::server_events::{
    AddedTitle, AddedTitleKind, LIBRARY_TITLES_ADDED_TOPIC, LibraryTitlesAdded,
    RECORDING_COMPLETED_TOPIC, RECORDING_FAILED_TOPIC, RecordingFinished,
    RequestedTitle, SERVER_PROBLEM_CLEARED_TOPIC, SERVER_PROBLEM_RAISED_TOPIC, ServerProblem,
    ServerProblemCode, TITLE_REQUEST_ARRIVED_TOPIC, TITLE_REQUEST_DECIDED_TOPIC,
    TITLE_REQUEST_SEND_FAILED_TOPIC, TITLE_REQUEST_WITHDRAWN_TOPIC, TITLE_REQUESTED_TOPIC,
    TitleRequestArrived, TitleRequestDecided, TitleRequestSendFailed, TitleRequestWithdrawn,
    TitleRequested,
};

use super::model::{EpisodeAlerts, NotificationKind, NotificationPreferences};
use super::service::NotificationService;
use super::store::{Draft, DraftText};
use super::wording::{self, TitleLine};
use crate::authz::model::ActorContext;

const TOPICS: [&str; 10] = [
    LIBRARY_TITLES_ADDED_TOPIC,
    RECORDING_COMPLETED_TOPIC,
    RECORDING_FAILED_TOPIC,
    SERVER_PROBLEM_RAISED_TOPIC,
    SERVER_PROBLEM_CLEARED_TOPIC,
    TITLE_REQUESTED_TOPIC,
    TITLE_REQUEST_WITHDRAWN_TOPIC,
    TITLE_REQUEST_DECIDED_TOPIC,
    TITLE_REQUEST_SEND_FAILED_TOPIC,
    TITLE_REQUEST_ARRIVED_TOPIC,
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
            TITLE_REQUESTED_TOPIC => match decode(event) {
                Some(asked) => self.new_request(asked, audience)?,
                None => Vec::new(),
            },
            TITLE_REQUEST_WITHDRAWN_TOPIC => {
                if let Some(TitleRequestWithdrawn { request }) = decode(event) {
                    self.store.settle(owner_group(&request), None, now_ms)?;
                }
                Vec::new()
            }
            TITLE_REQUEST_DECIDED_TOPIC => match decode::<TitleRequestDecided>(event) {
                Some(decided) => {
                    self.store.settle(owner_group(&decided.request), None, now_ms)?;
                    self.decided_request(decided, audience)?
                }
                None => Vec::new(),
            },
            TITLE_REQUEST_SEND_FAILED_TOPIC => match decode(event) {
                Some(failed) => self.unsent_request(failed, audience)?,
                None => Vec::new(),
            },
            TITLE_REQUEST_ARRIVED_TOPIC => match decode::<TitleRequestArrived>(event) {
                Some(arrived) => {
                    self.store.settle(owner_group(&arrived.request), None, now_ms)?;
                    arrived_request(arrived, audience)
                }
                None => Vec::new(),
            },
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

    /// A message for the server owner, who alone answers requests.
    fn for_owner(
        &self,
        request: &RequestedTitle,
        title: String,
        body: String,
        audience: &Audience,
    ) -> Result<Vec<Draft>> {
        let Some(owner) = self.identity.owner_user_id()? else {
            return Ok(Vec::new());
        };
        let text =
            DraftText::Fixed { title, body, link: "/admin/requests".to_string(), item: None };
        Ok(request_drafts(&[owner.to_string()], owner_group(request), text, None, audience))
    }

    fn new_request(&self, asked: TitleRequested, audience: &Audience) -> Result<Vec<Draft>> {
        let owner = self.identity.owner_user_id()?.map(|owner| owner.to_string());
        if owner.as_ref() == Some(&asked.user_id) {
            return Ok(Vec::new());
        }
        let name = self
            .identity
            .find_user(asked.user_id.parse()?)?
            .map_or_else(|| "Somebody".to_string(), |user| user.profile.display_name);
        let title = wording::named(&asked.request.title, asked.request.year);
        self.for_owner(
            &asked.request,
            format!("{name} asks for {title}"),
            "Approve or decline it on the Requests page.".to_string(),
            audience,
        )
    }

    fn unsent_request(
        &self,
        failed: TitleRequestSendFailed,
        audience: &Audience,
    ) -> Result<Vec<Draft>> {
        let title = format!("{} didn’t get {}", failed.service, failed.request.title);
        self.for_owner(&failed.request, title, failed.message, audience)
    }

    fn decided_request(
        &self,
        decided: TitleRequestDecided,
        audience: &Audience,
    ) -> Result<Vec<Draft>> {
        let title = &decided.request.title;
        let (title, body) = if decided.approved {
            (format!("Approved: {title}"), "You will hear when it is ready to watch.".to_string())
        } else {
            let reason = decided.reason.filter(|reason| !reason.is_empty());
            (
                format!("Declined: {title}"),
                reason.unwrap_or_else(|| "The server owner won’t add it.".to_string()),
            )
        };
        // The owner doesn't need to hear about their own answer.
        let owner = self.identity.owner_user_id()?.map(|owner| owner.to_string());
        let people: Vec<_> =
            decided.user_ids.into_iter().filter(|user| Some(user) != owner.as_ref()).collect();
        let text = DraftText::Fixed { title, body, link: "/player/requests".to_string(), item: None };
        Ok(request_drafts(&people, request_group(&decided.request), text, None, audience))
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

fn arrived_request(arrived: TitleRequestArrived, audience: &Audience) -> Vec<Draft> {
    let RequestedTitle { title, year, .. } = &arrived.request;
    let text = DraftText::Fixed {
        title: format!("Your request is here: {title}"),
        body: format!("{} is ready to watch.", wording::named(title, *year)),
        link: match &arrived.item_ref {
            Some(item) => format!("/player/open/{item}"),
            None => "/player/requests".to_string(),
        },
        item: arrived.item_ref.clone(),
    };
    let library = arrived.library_root_id.and_then(|library| library.parse().ok());
    request_drafts(&arrived.user_ids, request_group(&arrived.request), text, library, audience)
}

fn request_drafts(
    people: &[String],
    group: String,
    text: DraftText,
    library: Option<LibraryId>,
    audience: &Audience,
) -> Vec<Draft> {
    audience
        .members()
        .filter(|(_, user, preferences)| preferences.requests && people.contains(user))
        .filter_map(|(actor, ..)| {
            draft(actor, NotificationKind::Request, group.clone(), text.clone(), library)
        })
        .collect()
}

fn request_group(request: &RequestedTitle) -> String {
    format!("request:{}", request.request_id)
}

fn owner_group(request: &RequestedTitle) -> String {
    format!("request-owner:{}", request.request_id)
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
