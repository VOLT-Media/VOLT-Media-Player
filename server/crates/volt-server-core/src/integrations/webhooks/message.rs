//! What a webhook says about each event. Never includes network addresses, file
//! paths, or anything else a receiver has no use for.

use aws_lc_rs::hmac;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use volt_model::audit::{SIGN_IN_FAILED_TOPIC, SignInFailed};
use volt_model::events::envelope::EventEnvelope;
use volt_model::identity::events::{USER_CREATED_TOPIC, UserCreated};
use volt_model::server_events::{
    LIBRARY_TITLES_ADDED_TOPIC, LibraryTitlesAdded, RECORDING_COMPLETED_TOPIC,
    RECORDING_FAILED_TOPIC, RecordingFinished, SERVER_PROBLEM_CLEARED_TOPIC,
    SERVER_PROBLEM_RAISED_TOPIC, ServerProblem,
};

use super::super::media::{Playback, Title};
use super::super::rfc3339;
use super::super::runtime::PlaybackChange;
use super::{TEST_EVENT, WebhookFormat};

const MAX_CHAT_LENGTH: usize = 1_900;
const SECRET_PREFIX: &str = "whsec_";

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Message {
    pub event_type: &'static str,
    pub summary: String,
    pub data: Value,
}

impl Message {
    pub fn test() -> Self {
        Self {
            event_type: TEST_EVENT,
            summary: "This is a test from VOLT. The webhook works.".to_string(),
            data: json!({}),
        }
    }

    pub fn playback(change: PlaybackChange, playback: &Playback) -> Self {
        let finished = change == PlaybackChange::Stopped && playback.finished();
        let (event_type, verb) = match change {
            PlaybackChange::Started => ("playback.started", "started"),
            PlaybackChange::Paused => ("playback.paused", "paused"),
            PlaybackChange::Resumed => ("playback.resumed", "resumed"),
            PlaybackChange::Stopped if finished => ("playback.stopped", "finished"),
            PlaybackChange::Stopped => ("playback.stopped", "stopped"),
        };
        Self {
            event_type,
            summary: format!(
                "{} {verb} {} on {}",
                playback.user_name,
                playback.title.label(),
                playback.device_name
            ),
            data: json!({
                "playback_session_id": playback.session_id,
                "user": { "id": playback.user_id, "name": playback.user_name },
                "device": { "name": playback.device_name, "platform": playback.device_platform },
                "title": title(&playback.title),
                "position_ms": playback.position_ms,
                "runtime_ms": playback.runtime_ms,
                "progress_percent": playback.percent(),
                "finished": finished,
            }),
        }
    }

    /// `None` for events that webhooks don't report.
    pub fn from_event(event: &EventEnvelope) -> Option<Self> {
        let (event_type, summary, data) = match event.topic.0.as_str() {
            LIBRARY_TITLES_ADDED_TOPIC => {
                let added = read::<LibraryTitlesAdded>(event)?;
                ("library.titles_added", titles_added(&added)?, titles_data(&added))
            }
            RECORDING_COMPLETED_TOPIC => {
                let recording = read::<RecordingFinished>(event)?;
                ("recording.completed", format!("Recorded {}", recording.title), recording_data(&recording))
            }
            RECORDING_FAILED_TOPIC => {
                let recording = read::<RecordingFinished>(event)?;
                ("recording.failed", format!("Couldn’t record {}", recording.title), recording_data(&recording))
            }
            SERVER_PROBLEM_RAISED_TOPIC => {
                let problem = read::<ServerProblem>(event)?;
                ("server.problem", format!("Problem: {}", problem.title), problem_data(&problem))
            }
            SERVER_PROBLEM_CLEARED_TOPIC => {
                let problem = read::<ServerProblem>(event)?;
                ("server.problem_cleared", format!("Solved: {}", problem.title), problem_data(&problem))
            }
            USER_CREATED_TOPIC => {
                let user = read::<UserCreated>(event)?.user;
                (
                    "user.created",
                    format!("New account: {}", user.display_name),
                    json!({ "user": { "id": user.id, "name": user.display_name } }),
                )
            }
            SIGN_IN_FAILED_TOPIC => {
                // People sometimes type their password in the name field, so what was
                // typed stays on the server.
                let failure = read::<SignInFailed>(event)?;
                (
                    "user.sign_in_failed",
                    "Somebody couldn’t sign in".to_string(),
                    json!({ "reason": failure.reason_code }),
                )
            }
            _ => return None,
        };
        Some(Self { event_type, summary, data })
    }

    pub fn body(&self, id: &str, server_name: &str, occurred_at_ms: i64) -> String {
        json!({
            "id": id,
            "type": self.event_type,
            "timestamp": rfc3339(occurred_at_ms),
            "server": { "name": server_name, "version": crate::updates::CURRENT_VERSION },
            "summary": self.summary,
            "data": self.data,
        })
        .to_string()
    }
}

fn title(title: &Title) -> Value {
    json!({
        "type": title.kind,
        "id": title.id,
        "title": title.title,
        "year": title.year,
        "ids": title.ids,
        "season": title.season,
        "episode": title.episode,
        "series": title.series,
    })
}

fn read<T: serde::de::DeserializeOwned>(event: &EventEnvelope) -> Option<T> {
    serde_json::from_value(event.payload.clone()).ok()
}

fn recording_data(recording: &RecordingFinished) -> Value {
    json!({
        "recording_id": recording.recording_id,
        "title": recording.title,
        "channel_name": recording.channel_name,
    })
}

/// Leaves out the longer message, which can hold a file path or an internal error.
fn problem_data(problem: &ServerProblem) -> Value {
    json!({ "code": problem.code, "title": problem.title })
}

fn titles_data(added: &LibraryTitlesAdded) -> Value {
    json!({
        "library_id": added.library_root_id,
        "first_import": added.first_import,
        "total_count": added.total_count,
        "titles": added.items.iter().map(|item| json!({
            "type": item.item_kind,
            "id": item.item_id,
            "title": item.title,
            "year": item.year,
            "season": item.season_number,
            "episode": item.episode_number,
            "series": item.series_id.as_ref().map(|id| json!({ "id": id, "title": item.series_title })),
        })).collect::<Vec<_>>(),
    })
}

fn titles_added(added: &LibraryTitlesAdded) -> Option<String> {
    let first = added.items.first()?;
    let total = added.total_count;
    if added.first_import {
        return Some(format!("A new library is ready with {total} {}", plural(total, "title")));
    }
    if total == 1 {
        return Some(match (&first.series_title, first.season_number, first.episode_number) {
            (Some(series), Some(season), Some(episode)) => {
                format!("New episode: {series}, season {season} episode {episode}")
            }
            _ => match first.year {
                Some(year) => format!("New: {} ({year})", first.title),
                None => format!("New: {}", first.title),
            },
        });
    }
    let same_series = total == added.items.len() as u64
        && first.series_id.is_some()
        && added.items.iter().all(|item| item.series_id == first.series_id);
    Some(match first.series_title.as_ref().filter(|_| same_series) {
        Some(series) => format!("{total} new episodes of {series}"),
        None => format!("{total} new titles"),
    })
}

fn plural(count: u64, word: &str) -> String {
    if count == 1 { word.to_string() } else { format!("{word}s") }
}

/// Turns a stored body into what the receiver expects.
pub(super) fn render(format: WebhookFormat, body: &str, summary: &str) -> String {
    let summary: String = summary.chars().take(MAX_CHAT_LENGTH).collect();
    match format {
        WebhookFormat::Json => body.to_string(),
        // A title such as "@everyone" must not alert a whole server.
        WebhookFormat::Discord => {
            json!({ "username": "VOLT", "content": summary, "allowed_mentions": { "parse": [] } }).to_string()
        }
        WebhookFormat::Slack => {
            let escaped = summary.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
            json!({ "text": escaped }).to_string()
        }
    }
}

pub(super) fn new_secret() -> anyhow::Result<String> {
    let mut bytes = [0_u8; 32];
    aws_lc_rs::rand::fill(&mut bytes).map_err(|_| anyhow::anyhow!("no secure random numbers"))?;
    Ok(format!("{SECRET_PREFIX}{}", STANDARD.encode(bytes)))
}

/// The Standard Webhooks headers: id, time in seconds, and HMAC-SHA256 over
/// `id.time.body`.
pub(super) fn signature_headers(
    secret: &str,
    id: &str,
    timestamp: i64,
    body: &str,
) -> anyhow::Result<Vec<(&'static str, String)>> {
    let key = STANDARD.decode(secret.strip_prefix(SECRET_PREFIX).unwrap_or(secret))?;
    let tag = hmac::sign(
        &hmac::Key::new(hmac::HMAC_SHA256, &key),
        format!("{id}.{timestamp}.{body}").as_bytes(),
    );
    Ok(vec![
        ("webhook-id", id.to_string()),
        ("webhook-timestamp", timestamp.to_string()),
        ("webhook-signature", format!("v1,{}", STANDARD.encode(tag))),
    ])
}

#[cfg(test)]
mod tests {
    use volt_model::events::topic::EventTopic;

    use super::*;

    fn summary(topic: &str, payload: Value) -> Option<String> {
        Message::from_event(&EventEnvelope::new(EventTopic::new(topic), 1, payload))
            .map(|message| message.summary)
    }

    #[test]
    fn the_signature_matches_the_published_example() {
        let headers = signature_headers(
            "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw",
            "msg_p5jXN8AQM9LWM0D4loKWxJek",
            1_614_265_330,
            r#"{"test": 2432232314}"#,
        )
        .unwrap();
        assert_eq!(headers[2].1, "v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE=");
    }

    #[test]
    fn new_titles_are_summed_up_in_one_line() {
        let episode = |number: u64| json!({
            "item_kind": "episode", "item_id": "e", "title": "x", "year": null, "series_id": "s", "series_title": "Severance",
            "season_number": 2, "episode_number": number,
        });
        let movie = json!({
            "item_kind": "movie", "item_id": "m", "title": "Heat", "year": 1995, "series_id": null,
            "series_title": null, "season_number": null, "episode_number": null,
        });
        let of = |items: Value, total: u64, first: bool| {
            summary("library.titles_added", json!({
                "library_root_id": "l", "batch_id": "b", "items": items, "total_count": total, "first_import": first,
            }))
        };
        assert_eq!(of(json!([movie]), 1, false).unwrap(), "New: Heat (1995)");
        assert_eq!(of(json!([episode(3)]), 1, false).unwrap(), "New episode: Severance, season 2 episode 3");
        assert_eq!(of(json!([episode(3), episode(4)]), 2, false).unwrap(), "2 new episodes of Severance");
        assert_eq!(of(json!([episode(3), movie]), 2, false).unwrap(), "2 new titles");
        assert_eq!(of(json!([movie, movie]), 2, false).unwrap(), "2 new titles");
        // Only the first hundred are listed, so the rest may be from anywhere.
        assert_eq!(of(json!([episode(3)]), 150, false).unwrap(), "150 new titles");
        assert_eq!(of(json!([movie]), 1, true).unwrap(), "A new library is ready with 1 title");
        assert_eq!(of(json!([]), 0, false), None);
    }

    #[test]
    fn a_failed_sign_in_never_repeats_what_was_typed() {
        let event = EventEnvelope::new(
            EventTopic::new("identity.sign_in_failed"),
            1,
            json!({ "attempted_username": "hunter2", "reason_code": "invalid_credentials" }),
        );
        let message = Message::from_event(&event).unwrap();
        assert!(!message.body("id", "VOLT", 0).contains("hunter2"));
    }

    #[test]
    fn chat_apps_cannot_be_made_to_alert_people_or_link() {
        let discord: Value = serde_json::from_str(&render(WebhookFormat::Discord, "{}", "@everyone")).unwrap();
        assert_eq!(discord["allowed_mentions"], json!({ "parse": [] }));
        let slack: Value = serde_json::from_str(&render(WebhookFormat::Slack, "{}", "<!channel> & co")).unwrap();
        assert_eq!(slack["text"], "&lt;!channel&gt; &amp; co");
    }
}
