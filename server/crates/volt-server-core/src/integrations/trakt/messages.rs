//! The requests VOLT sends to Trakt about a title.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::integrations::media::{Ids, Title};
use crate::integrations::rfc3339;

/// Trakt records a play that is stopped after this much of it.
pub(super) const TRAKT_WATCHED_PERCENT: f64 = 80.0;
/// Trakt refuses a stop below one percent and would go on showing the title as playing.
const LEAST_PERCENT: f64 = 1.0;
/// "Now playing" is only worth sending while it is true.
const LIVE_FOR_MS: i64 = 5 * 60 * 1_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Job {
    Start { title: Title, percent: f64 },
    Pause { title: Title, percent: f64 },
    Stop { title: Title, percent: f64, at_ms: i64 },
    AddHistory { title: Title, at_ms: i64 },
    RemoveHistory { title: Title },
    Rate { title: Title, rating: Option<i64>, at_ms: i64 },
}

#[derive(Debug, PartialEq)]
pub(super) struct Request {
    pub path: &'static str,
    pub body: Value,
}

impl Job {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Start { .. } | Self::Pause { .. } => "live",
            Self::Stop { .. } => "stop",
            Self::AddHistory { .. } | Self::RemoveHistory { .. } => "history",
            Self::Rate { .. } => "rating",
        }
    }

    /// `None` when there is nothing left to say, or no way to say it.
    pub fn request(&self, queued_at_ms: i64, now_ms: i64) -> Option<Request> {
        let late = now_ms.saturating_sub(queued_at_ms) > LIVE_FOR_MS;
        match self {
            Self::Start { .. } | Self::Pause { .. } if late => None,
            Self::Start { title, percent } => scrobble("/scrobble/start", title, *percent),
            Self::Pause { title, percent } => scrobble("/scrobble/pause", title, *percent),
            Self::Stop { title, percent, at_ms } => {
                if now_ms.saturating_sub(*at_ms) <= LIVE_FOR_MS {
                    scrobble("/scrobble/stop", title, percent.max(LEAST_PERCENT))
                } else if *percent >= TRAKT_WATCHED_PERCENT {
                    // Trakt dates a stop at the moment it arrives, so a late one is
                    // added to the history with its real time instead.
                    history("/sync/history", &[(title, Some(*at_ms))])
                } else {
                    None
                }
            }
            Self::AddHistory { title, at_ms } => history("/sync/history", &[(title, Some(*at_ms))]),
            Self::RemoveHistory { title } => history("/sync/history/remove", &[(title, None)]),
            Self::Rate { title, rating, at_ms } => rate(title, *rating, *at_ms),
        }
    }
}

/// Ids in the form Trakt accepts for this kind of title. Empty when none is usable.
fn ids(kind: &str, ids: &Ids) -> Map<String, Value> {
    ids.iter()
        .filter(|(namespace, _)| kind != "movie" || namespace.as_str() != "tvdb")
        .filter_map(|(namespace, value)| {
            let value = match namespace.as_str() {
                "imdb" => value.starts_with("tt").then(|| json!(value))?,
                _ => json!(value.parse::<u64>().ok().filter(|id| *id > 0)?),
            };
            Some((namespace.clone(), value))
        })
        .collect()
}

/// Whether Trakt can tell which title this is.
pub(super) fn is_known(title: &Title) -> bool {
    !ids(&title.kind, &title.ids).is_empty()
        || (title.kind == "episode"
            && title.season.is_some()
            && title.episode.is_some()
            && title.series.as_ref().is_some_and(|series| !ids("series", &series.ids).is_empty()))
}

fn scrobble(path: &'static str, title: &Title, percent: f64) -> Option<Request> {
    if !is_known(title) {
        return None;
    }
    let own = ids(&title.kind, &title.ids);
    let body = match title.kind.as_str() {
        "movie" => json!({
            "movie": { "title": title.title, "year": title.year, "ids": own },
            "progress": percent,
        }),
        _ if !own.is_empty() => json!({ "episode": { "ids": own }, "progress": percent }),
        _ => json!({
            "show": { "ids": ids("series", &title.series.as_ref()?.ids) },
            "episode": { "season": title.season?, "number": title.episode? },
            "progress": percent,
        }),
    };
    Some(Request { path, body })
}

/// Adds `fields` to a title and files it where Trakt's sync requests expect it.
fn file(body: &mut Map<String, Value>, title: &Title, fields: Map<String, Value>) -> Option<()> {
    let own = ids(&title.kind, &title.ids);
    let (list, mut entry) = match title.kind.as_str() {
        "movie" => ("movies", json!({ "ids": own })),
        "series" => ("shows", json!({ "ids": own })),
        _ if !own.is_empty() => ("episodes", json!({ "ids": own })),
        _ => {
            let mut episode = Map::from_iter([("number".to_string(), json!(title.episode?))]);
            episode.extend(fields);
            let show = json!({
                "ids": ids("series", &title.series.as_ref()?.ids),
                "seasons": [{ "number": title.season?, "episodes": [episode] }],
            });
            push(body, "shows", show);
            return Some(());
        }
    };
    if own_is_empty(&entry) {
        return None;
    }
    entry.as_object_mut()?.extend(fields);
    push(body, list, entry);
    Some(())
}

fn own_is_empty(entry: &Value) -> bool {
    entry["ids"].as_object().is_none_or(Map::is_empty)
}

fn push(body: &mut Map<String, Value>, list: &str, entry: Value) {
    if let Some(entries) = body.entry(list).or_insert_with(|| json!([])).as_array_mut() {
        entries.push(entry);
    }
}

/// `at_ms` is when each title was watched; zero means that nobody knows.
pub(super) fn history(path: &'static str, titles: &[(&Title, Option<i64>)]) -> Option<Request> {
    let mut body = Map::new();
    for (title, at_ms) in titles {
        let mut fields = Map::new();
        if let Some(at_ms) = at_ms {
            let watched = if *at_ms > 0 { rfc3339(*at_ms) } else { "unknown".to_string() };
            fields.insert("watched_at".to_string(), json!(watched));
        }
        if is_known(title) && title.kind != "series" {
            file(&mut body, title, fields);
        }
    }
    (!body.is_empty()).then(|| Request { path, body: Value::Object(body) })
}

fn rate(title: &Title, rating: Option<i64>, at_ms: i64) -> Option<Request> {
    if !is_known(title) {
        return None;
    }
    let mut body = Map::new();
    let path = match rating {
        Some(rating) => {
            let fields = Map::from_iter([
                ("rating".to_string(), json!(rating)),
                ("rated_at".to_string(), json!(rfc3339(at_ms))),
            ]);
            file(&mut body, title, fields)?;
            "/sync/ratings"
        }
        // Trakt takes ratings back only by the title's own id.
        None if ids(&title.kind, &title.ids).is_empty() => return None,
        None => {
            file(&mut body, title, Map::new())?;
            "/sync/ratings/remove"
        }
    };
    Some(Request { path, body: Value::Object(body) })
}

/// VOLT rates from 0 to 10 in steps of any size, Trakt in whole numbers from 1 to 10.
pub(super) fn trakt_rating(rating: Option<f64>) -> Option<i64> {
    rating.map(|rating| (rating.round() as i64).clamp(1, 10))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::integrations::media::Series;

    fn id_map(items: &[(&str, &str)]) -> Ids {
        items.iter().map(|(key, value)| (key.to_string(), value.to_string())).collect()
    }

    fn movie(items: &[(&str, &str)]) -> Title {
        Title {
            kind: "movie".into(), id: "m".into(), title: "Heat".into(), year: Some(1995),
            ids: id_map(items), series: None, season: None, episode: None,
        }
    }

    fn episode(own: &[(&str, &str)], series: &[(&str, &str)]) -> Title {
        Title {
            kind: "episode".into(), id: "e".into(), title: "Pilot".into(), year: None,
            ids: id_map(own),
            series: Some(Series { id: "s".into(), title: "Show".into(), year: None, ids: id_map(series) }),
            season: Some(1), episode: Some(2),
        }
    }

    const T: i64 = 1_766_000_000_000;

    #[test]
    fn films_are_named_by_the_ids_trakt_accepts() {
        let title = movie(&[("tmdb", "949"), ("imdb", "tt0113277"), ("tvdb", "123")]);
        let request = Job::Start { title, percent: 12.5 }.request(T, T).unwrap();
        assert_eq!(request.path, "/scrobble/start");
        assert_eq!(request.body, json!({
            "movie": { "title": "Heat", "year": 1995, "ids": { "tmdb": 949, "imdb": "tt0113277" } },
            "progress": 12.5,
        }));
    }

    #[test]
    fn titles_without_a_database_id_are_never_sent() {
        for title in [movie(&[]), movie(&[("tvdb", "5")]), movie(&[("tmdb", "x")]), episode(&[], &[])] {
            assert!(!is_known(&title));
            for job in [
                Job::Start { title: title.clone(), percent: 1.0 },
                Job::Stop { title: title.clone(), percent: 99.0, at_ms: T },
                Job::AddHistory { title: title.clone(), at_ms: T },
                Job::RemoveHistory { title: title.clone() },
                Job::Rate { title: title.clone(), rating: Some(5), at_ms: T },
                Job::Rate { title: title.clone(), rating: None, at_ms: T },
            ] {
                assert_eq!(job.request(T, T), None, "{job:?}");
            }
        }
    }

    #[test]
    fn episodes_fall_back_to_their_number_in_the_show() {
        let by_number = episode(&[], &[("tvdb", "81189")]);
        let request = Job::AddHistory { title: by_number.clone(), at_ms: T }.request(T, T).unwrap();
        assert_eq!(request.body, json!({ "shows": [{
            "ids": { "tvdb": 81189 },
            "seasons": [{ "number": 1, "episodes": [{ "number": 2, "watched_at": "2025-12-17T19:33:20.000Z" }] }],
        }] }));
        let request = Job::Pause { title: by_number, percent: 5.0 }.request(T, T).unwrap();
        assert_eq!(request.body["episode"], json!({ "season": 1, "number": 2 }));

        let by_id = episode(&[("tvdb", "349232")], &[("tvdb", "81189")]);
        let request = Job::RemoveHistory { title: by_id }.request(T, T).unwrap();
        assert_eq!(request.path, "/sync/history/remove");
        assert_eq!(request.body, json!({ "episodes": [{ "ids": { "tvdb": 349232 } }] }));
    }

    #[test]
    fn late_news_keeps_its_real_time_or_is_dropped() {
        let title = movie(&[("tmdb", "949")]);
        let later = T + LIVE_FOR_MS + 1;
        assert_eq!(Job::Start { title: title.clone(), percent: 0.0 }.request(T, later), None);
        assert_eq!(Job::Stop { title: title.clone(), percent: 40.0, at_ms: T }.request(T, later), None);
        let request = Job::Stop { title: title.clone(), percent: 90.0, at_ms: T }.request(T, later).unwrap();
        assert_eq!(request.path, "/sync/history");
        assert_eq!(request.body["movies"][0]["watched_at"], "2025-12-17T19:33:20.000Z");
        let request = Job::Stop { title, percent: 0.2, at_ms: T }.request(T, T).unwrap();
        assert_eq!(request.body["progress"], 1.0);
    }

    #[test]
    fn ratings_are_whole_numbers_from_one_to_ten() {
        assert_eq!(trakt_rating(None), None);
        assert_eq!([0.0, 0.4, 7.5, 10.0].map(|value| trakt_rating(Some(value)).unwrap()), [1, 1, 8, 10]);
        let title = movie(&[("tmdb", "949")]);
        let request = Job::Rate { title, rating: None, at_ms: T }.request(T, T).unwrap();
        assert_eq!(request.path, "/sync/ratings/remove");
        assert_eq!(request.body, json!({ "movies": [{ "ids": { "tmdb": 949 } }] }));
    }
}
