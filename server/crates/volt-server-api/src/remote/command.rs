//! Commands for a target, and the Jellyfin messages that carry them to an app.

use serde::Deserialize;
use serde_json::{Map, Value, json};

const TICKS_PER_MS: u64 = 10_000;

/// Body of `POST /api/volt/remote/targets/{id}/command`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(
    tag = "command",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum RemoteCommand {
    Play,
    Pause,
    Seek { position_ms: u64 },
    Stop,
    Next,
    Previous,
    /// 0.0 to 1.0
    Volume { level: f64 },
    Mute { muted: bool },
    Audio { index: i64 },
    /// `null` turns subtitles off.
    Subtitle { index: Option<i64> },
    /// A press on the TV's own remote.
    Press { key: RemoteKey },
    /// Replaces the text in the field that is focused there.
    Text { text: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum RemoteKey {
    Up,
    Down,
    Left,
    Right,
    Select,
    Back,
    Home,
}

impl RemoteCommand {
    pub(crate) fn message(&self) -> Value {
        match self {
            Self::Play => playstate_message("Unpause", None),
            Self::Pause => playstate_message("Pause", None),
            Self::Seek { position_ms } => {
                playstate_message("Seek", Some(position_ms.saturating_mul(TICKS_PER_MS)))
            }
            Self::Stop => playstate_message("Stop", None),
            Self::Next => playstate_message("NextTrack", None),
            Self::Previous => playstate_message("PreviousTrack", None),
            Self::Volume { level } => {
                let percent = (level.clamp(0.0, 1.0) * 100.0).round() as u64;
                general_command("SetVolume", json!({ "Volume": percent.to_string() }))
            }
            Self::Mute { muted } => {
                general_command(if *muted { "Mute" } else { "Unmute" }, json!({}))
            }
            Self::Audio { index } => {
                general_command("SetAudioStreamIndex", json!({ "Index": index.to_string() }))
            }
            Self::Subtitle { index } => general_command(
                "SetSubtitleStreamIndex",
                json!({ "Index": index.unwrap_or(-1).to_string() }),
            ),
            Self::Press { key } => general_command(
                match key {
                    RemoteKey::Up => "MoveUp",
                    RemoteKey::Down => "MoveDown",
                    RemoteKey::Left => "MoveLeft",
                    RemoteKey::Right => "MoveRight",
                    RemoteKey::Select => "Select",
                    RemoteKey::Back => "Back",
                    RemoteKey::Home => "GoHome",
                },
                json!({}),
            ),
            Self::Text { text } => general_command("SendString", json!({ "String": text })),
        }
    }
}

fn message(kind: &str, data: Value) -> Value {
    json!({
        "MessageType": kind,
        "MessageId": uuid::Uuid::new_v4().simple().to_string(),
        "Data": data,
    })
}

pub(crate) fn playstate_message(command: &str, seek_ticks: Option<u64>) -> Value {
    message(
        "Playstate",
        json!({ "Command": command, "SeekPositionTicks": seek_ticks }),
    )
}

/// Jellyfin's spelling of a play-state command, whatever case a client sent.
pub(crate) fn playstate_from_name(name: &str) -> Option<&'static str> {
    [
        "Stop",
        "Pause",
        "Unpause",
        "NextTrack",
        "PreviousTrack",
        "Seek",
        "Rewind",
        "FastForward",
        "PlayPause",
    ]
    .into_iter()
    .find(|known| known.eq_ignore_ascii_case(name.trim()))
}

pub(crate) fn general_command(name: &str, arguments: Value) -> Value {
    // Jellyfin sends every argument as text.
    let arguments = arguments
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(key, value)| match value {
            Value::Null => None,
            Value::String(text) => Some((key.clone(), Value::String(text.clone()))),
            other => Some((key.clone(), Value::String(other.to_string()))),
        })
        .collect::<Map<_, _>>();
    message(
        "GeneralCommand",
        json!({ "Name": name, "Arguments": arguments }),
    )
}

/// `playable_ref` is Volt's own address for the first item; Jellyfin clients ignore it.
pub(crate) fn play_message(
    command: &str,
    item_ids: &[String],
    start_position_ms: Option<u64>,
    playable_ref: Option<&str>,
    audio_index: Option<i64>,
    subtitle_index: Option<i64>,
) -> Value {
    message(
        "Play",
        json!({
            "ItemIds": item_ids,
            "PlayCommand": command,
            "StartPositionTicks": start_position_ms.map(|ms| ms.saturating_mul(TICKS_PER_MS)),
            "AudioStreamIndex": audio_index,
            "SubtitleStreamIndex": subtitle_index,
            "VoltPlayableRef": playable_ref,
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(body: Value) -> RemoteCommand {
        serde_json::from_value(body).unwrap()
    }

    #[test]
    fn commands_become_jellyfin_messages() {
        let seek = parse(json!({ "command": "seek", "positionMs": 90_000 })).message();
        assert_eq!(seek["MessageType"], "Playstate");
        assert_eq!(seek["Data"]["Command"], "Seek");
        assert_eq!(seek["Data"]["SeekPositionTicks"], 900_000_000);

        let volume = parse(json!({ "command": "volume", "level": 3.0 })).message();
        assert_eq!(volume["Data"]["Name"], "SetVolume");
        assert_eq!(volume["Data"]["Arguments"]["Volume"], "100");

        let off = parse(json!({ "command": "subtitle", "index": null })).message();
        assert_eq!(off["Data"]["Arguments"]["Index"], "-1");

        let press = parse(json!({ "command": "press", "key": "up" })).message();
        assert_eq!(press["Data"]["Name"], "MoveUp");
    }

    #[test]
    fn unknown_commands_are_refused() {
        assert!(serde_json::from_value::<RemoteCommand>(json!({ "command": "reboot" })).is_err());
        assert_eq!(playstate_from_name("playpause"), Some("PlayPause"));
        assert_eq!(playstate_from_name("format"), None);
    }
}
