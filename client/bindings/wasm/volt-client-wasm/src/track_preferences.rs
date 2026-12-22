//! Picks the audio and subtitle tracks a viewer would choose for themselves.

use serde_json::Value;

/// Three-letter codes found in media files and the two-letter codes browsers use.
const LANGUAGE_CODES: &[(&str, &str)] = &[
    ("eng", "en"),
    ("fre", "fr"),
    ("fra", "fr"),
    ("ger", "de"),
    ("deu", "de"),
    ("spa", "es"),
    ("ita", "it"),
    ("jpn", "ja"),
    ("kor", "ko"),
    ("chi", "zh"),
    ("zho", "zh"),
    ("por", "pt"),
    ("rus", "ru"),
    ("dut", "nl"),
    ("nld", "nl"),
    ("swe", "sv"),
    ("nor", "no"),
    ("dan", "da"),
    ("fin", "fi"),
    ("pol", "pl"),
    ("tur", "tr"),
    ("ara", "ar"),
    ("hin", "hi"),
    ("heb", "he"),
    ("gre", "el"),
    ("ell", "el"),
    ("cze", "cs"),
    ("ces", "cs"),
    ("hun", "hu"),
    ("tha", "th"),
    ("vie", "vi"),
    ("ind", "id"),
    ("ukr", "uk"),
    ("rum", "ro"),
    ("ron", "ro"),
    ("bul", "bg"),
    ("hrv", "hr"),
    ("srp", "sr"),
    ("slo", "sk"),
    ("slk", "sk"),
    ("slv", "sl"),
    ("cat", "ca"),
];

fn language_key(code: &str) -> Option<String> {
    let code = code.trim().to_ascii_lowercase();
    let primary = code.split(['-', '_']).next().unwrap_or_default();
    if primary.is_empty() || primary == "und" {
        return None;
    }
    Some(
        LANGUAGE_CODES
            .iter()
            .find(|(long, _)| *long == primary)
            .map_or(primary, |(_, short)| short)
            .to_owned(),
    )
}

fn track_language(track: &Value) -> Option<String> {
    track["language"].as_str().and_then(language_key)
}

fn stream_index(track: &Value) -> Option<u32> {
    track["streamIndex"]
        .as_u64()
        .and_then(|index| u32::try_from(index).ok())
}

fn tracks<'a>(decision: &'a Value, field: &str) -> &'a [Value] {
    decision[field]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
}

fn is_commentary(track: &Value) -> bool {
    track["title"]
        .as_str()
        .is_some_and(|title| title.to_ascii_lowercase().contains("commentary"))
}

/// The tracks to request instead of the file's own defaults, as (audio, subtitles).
/// `None` keeps the default: whatever audio the server chose, and no subtitles.
/// Subtitles that would force a conversion are never turned on automatically.
pub fn preferred_tracks(decision: &Value, preferences: &Value) -> (Option<u32>, Option<u32>) {
    let audio_tracks = tracks(decision, "audioTracks");
    let default_audio = audio_tracks
        .iter()
        .find(|track| track["isDefault"].as_bool() == Some(true))
        .or_else(|| audio_tracks.first());
    let wanted_audio = preferences["audioLanguage"].as_str().and_then(language_key);
    let chosen_audio = wanted_audio.as_ref().and_then(|wanted| {
        if default_audio.and_then(track_language).as_ref() == Some(wanted) {
            return None;
        }
        let matching = || {
            audio_tracks
                .iter()
                .filter(|track| track_language(track).as_ref() == Some(wanted))
        };
        matching()
            .find(|track| !is_commentary(track))
            .or_else(|| matching().next())
    });
    let playing_language = chosen_audio.or(default_audio).and_then(track_language);

    let showable = || {
        tracks(decision, "subtitleTracks").iter().filter(|track| {
            // A pending track is extracted when it is first asked for.
            matches!(track["status"].as_str(), Some("READY" | "PENDING"))
                && track["requiresTranscode"].as_bool() != Some(true)
        })
    };
    let forced = |track: &&Value| track["isForced"].as_bool() == Some(true);
    let wanted_subtitles = preferences["subtitleLanguage"]
        .as_str()
        .and_then(language_key);
    let full_track = || {
        let matching = || {
            showable().filter(|track| !forced(track)).filter(|track| {
                wanted_subtitles.is_none() || track_language(track) == wanted_subtitles
            })
        };
        matching()
            .find(|track| track["isSdh"].as_bool() != Some(true) && !is_commentary(track))
            .or_else(|| matching().next())
    };
    let subtitle = match preferences["subtitleMode"].as_str() {
        Some("always") => full_track(),
        // Dialogue the viewer already understands only needs its foreign lines translated.
        Some("foreign") => {
            let understood = wanted_audio.as_ref().or(wanted_subtitles.as_ref());
            if understood.is_none() || playing_language.is_none() {
                None
            } else if playing_language.as_ref() == understood {
                showable()
                    .filter(forced)
                    .find(|track| track_language(track) == playing_language)
            } else {
                full_track()
            }
        }
        _ => None,
    };
    (
        chosen_audio.and_then(stream_index),
        subtitle.and_then(stream_index),
    )
}

#[cfg(test)]
mod tests {
    use super::preferred_tracks;
    use serde_json::{Value, json};

    fn decision() -> Value {
        json!({
            "audioTracks": [
                {"streamIndex": 1, "language": "jpn", "isDefault": true},
                {"streamIndex": 2, "language": "eng", "title": "Director's commentary"},
                {"streamIndex": 3, "language": "eng"},
            ],
            "subtitleTracks": [
                {"streamIndex": 4, "language": "eng", "status": "READY", "isForced": true},
                {"streamIndex": 5, "language": "eng", "status": "READY", "isSdh": true},
                {"streamIndex": 6, "language": "eng", "status": "READY"},
                {"streamIndex": 7, "language": "fre", "status": "READY", "requiresTranscode": true},
                {"streamIndex": 8, "language": "ger", "status": "UNAVAILABLE"},
            ],
        })
    }

    #[test]
    fn keeps_the_files_defaults_without_preferences() {
        assert_eq!(preferred_tracks(&decision(), &json!({})), (None, None));
        assert_eq!(
            preferred_tracks(
                &json!({}),
                &json!({"audioLanguage": "en", "subtitleMode": "always"})
            ),
            (None, None)
        );
    }

    #[test]
    fn follows_the_viewers_languages() {
        let english =
            json!({"audioLanguage": "en", "subtitleLanguage": "en", "subtitleMode": "always"});
        assert_eq!(preferred_tracks(&decision(), &english), (Some(3), Some(6)));
        // Already the default: asking again would only slow the start.
        assert_eq!(
            preferred_tracks(&decision(), &json!({"audioLanguage": "ja"})),
            (None, None)
        );
        assert_eq!(
            preferred_tracks(&decision(), &json!({"audioLanguage": "sv"})),
            (None, None)
        );
    }

    #[test]
    fn foreign_mode_translates_only_what_the_viewer_cannot_follow() {
        let mode = |audio: Option<&str>| json!({"audioLanguage": audio, "subtitleLanguage": "en", "subtitleMode": "foreign"});
        assert_eq!(preferred_tracks(&decision(), &mode(None)), (None, Some(6)));
        assert_eq!(
            preferred_tracks(&decision(), &mode(Some("en"))),
            (Some(3), Some(4))
        );
    }

    #[test]
    fn never_converts_a_video_to_show_automatic_subtitles() {
        for language in ["fr", "de"] {
            let wanted = json!({"subtitleLanguage": language, "subtitleMode": "always"});
            assert_eq!(preferred_tracks(&decision(), &wanted), (None, None));
        }
    }
}
