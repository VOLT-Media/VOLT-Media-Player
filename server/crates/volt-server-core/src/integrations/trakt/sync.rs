//! Compares the whole watched history on both sides.
//!
//! Day to day, changes go to Trakt through the queue. This finds what was watched
//! elsewhere, and what was watched here before the account was linked. It only ever
//! adds watched marks: an unwatched title on one side never clears the other.

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use serde::Deserialize;
use volt_model::events::envelope::EventEnvelope;
use volt_model::identity::ids::UserId;

use super::messages::is_known;
use super::store::{ItemKey, LocalMark, TraktStore, agree_tx};
use crate::audit::model::ActionContext;
use crate::integrations::now_ms;
use crate::personalization::model::{PersonalizedItemKind, PersonalizedItemRef};
use crate::personalization::service::insert_user_item_data_event_tx;
use crate::personalization::store::PersonalizationStore;

const IMPORT_BATCH: usize = 200;
/// A title finished this recently may still be on its way through the queue.
const SETTLING_MS: i64 = 10 * 60 * 1_000;

#[derive(Debug, Deserialize)]
pub(super) struct LastActivities {
    movies: WatchedAt,
    episodes: WatchedAt,
}

#[derive(Debug, Deserialize)]
struct WatchedAt {
    watched_at: Option<String>,
}

impl LastActivities {
    /// Changes whenever something is watched on Trakt.
    pub fn marker(&self) -> String {
        let of = |part: &WatchedAt| part.watched_at.clone().unwrap_or_default();
        format!("{} {}", of(&self.movies), of(&self.episodes))
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct TraktIds {
    imdb: Option<String>,
    tmdb: Option<u64>,
    tvdb: Option<u64>,
}

impl TraktIds {
    fn references(&self) -> Vec<(&'static str, String)> {
        let mut references = Vec::new();
        references.extend(self.tmdb.map(|id| ("tmdb", id.to_string())));
        references.extend(self.imdb.clone().map(|id| ("imdb", id)));
        references.extend(self.tvdb.map(|id| ("tvdb", id.to_string())));
        references
    }
}

#[derive(Debug, Deserialize)]
struct Named {
    ids: TraktIds,
}

#[derive(Debug, Deserialize)]
pub(super) struct WatchedMovie {
    last_watched_at: String,
    movie: Named,
}

#[derive(Debug, Deserialize)]
pub(super) struct WatchedShow {
    show: Named,
    #[serde(default)]
    seasons: Vec<WatchedSeason>,
}

#[derive(Debug, Deserialize)]
struct WatchedSeason {
    number: i64,
    episodes: Vec<WatchedEpisode>,
}

#[derive(Debug, Deserialize)]
struct WatchedEpisode {
    number: i64,
    last_watched_at: String,
}

/// What a sync has to do.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Plan {
    /// Watched on Trakt and not here.
    pub import: Vec<(ItemKey, i64)>,
    /// Watched on both sides already.
    pub agree: Vec<(ItemKey, i64)>,
    /// Watched here and not on Trakt.
    pub send: Vec<(ItemKey, i64)>,
    /// Something was too recent to judge, so look again next time.
    pub unsettled: bool,
}

fn milliseconds(at: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(at).ok().map(|at| at.timestamp_millis())
}

/// Finds the local copies of everything watched on Trakt.
pub(super) fn match_watched(
    store: &TraktStore,
    movies: &[WatchedMovie],
    shows: &[WatchedShow],
) -> Result<HashMap<ItemKey, i64>> {
    let mut owners = HashMap::<(String, String, String), Vec<String>>::new();
    for row in store.rows(
        "SELECT owner_kind, owner_id, namespace, value FROM metadata_external_refs
          WHERE owner_kind IN ('movie', 'series') AND namespace IN ('tmdb', 'imdb', 'tvdb')"
            .to_string(),
        Vec::new(),
    )? {
        owners
            .entry((row.text("owner_kind")?, row.text("namespace")?, row.text("value")?))
            .or_default()
            .push(row.text("owner_id")?);
    }
    let find = |kind: &str, ids: &TraktIds| -> HashSet<String> {
        ids.references()
            .into_iter()
            .filter_map(|(namespace, value)| owners.get(&(kind.to_string(), namespace.to_string(), value)))
            .flatten()
            .cloned()
            .collect()
    };

    let mut watched = HashMap::<ItemKey, i64>::new();
    let mut note = |kind: &str, id: &str, at: i64| {
        let newest = watched.entry((kind.to_string(), id.to_string())).or_insert(at);
        *newest = at.max(*newest);
    };
    for movie in movies {
        let Some(at) = milliseconds(&movie.last_watched_at) else { continue };
        for id in find("movie", &movie.movie.ids) {
            note("movie", &id, at);
        }
    }
    let mut watched_episodes = HashMap::<(String, i64, i64), i64>::new();
    for show in shows {
        for series_id in find("series", &show.show.ids) {
            for season in &show.seasons {
                for episode in &season.episodes {
                    if let Some(at) = milliseconds(&episode.last_watched_at) {
                        watched_episodes.insert((series_id.clone(), season.number, episode.number), at);
                    }
                }
            }
        }
    }
    if !watched_episodes.is_empty() {
        for row in store.rows(
            "SELECT e.episode_id, e.series_id, CAST(n.season_number AS BIGINT) AS season,
                    CAST(e.episode_number AS BIGINT) AS episode
               FROM episodes e JOIN seasons n ON n.season_id = e.season_id"
                .to_string(),
            Vec::new(),
        )? {
            let key = (row.text("series_id")?, row.i64("season")?, row.i64("episode")?);
            if let Some(at) = watched_episodes.get(&key) {
                note("episode", &row.text("episode_id")?, *at);
            }
        }
    }
    Ok(watched)
}

pub(super) fn plan(
    on_trakt: &HashMap<ItemKey, i64>,
    here: &HashMap<ItemKey, LocalMark>,
    now_ms: i64,
) -> Plan {
    let mut plan = Plan::default();
    for (key, at) in on_trakt {
        let mark = here.get(key).copied().unwrap_or_default();
        if mark.played {
            if !mark.agreed {
                plan.agree.push((key.clone(), mark.last_played_at_ms.unwrap_or(0)));
            }
        } else if mark.ignore_until_ms.is_none_or(|until| *at > until) {
            plan.import.push((key.clone(), *at));
        }
    }
    for (key, mark) in here {
        if !mark.played || mark.agreed || on_trakt.contains_key(key) {
            continue;
        }
        let at = mark.last_played_at_ms.unwrap_or(0);
        if at > now_ms - SETTLING_MS {
            plan.unsettled = true;
        } else {
            plan.send.push((key.clone(), at));
        }
    }
    for list in [&mut plan.import, &mut plan.agree, &mut plan.send] {
        list.sort_by(|left, right| (left.1, &left.0).cmp(&(right.1, &right.0)));
    }
    plan
}

/// Marks titles watched here with the time Trakt has for them. The agreement is
/// written first, so the change isn't sent back.
pub(super) fn import(
    store: &TraktStore,
    personalization: &PersonalizationStore,
    user_id: UserId,
    items: &[(ItemKey, i64)],
) -> Result<Vec<EventEnvelope>> {
    let mut events = Vec::new();
    for batch in items.chunks(IMPORT_BATCH) {
        let (batch, personalization) = (batch.to_vec(), personalization.clone());
        events.extend(store.transaction("import_trakt_history", move |tx| {
            let (batch, personalization) = (batch.clone(), personalization.clone());
            Box::pin(async move {
                let context = ActionContext::system();
                let mut events = Vec::with_capacity(batch.len());
                for ((kind, id), at) in &batch {
                    let Some(kind) = PersonalizedItemKind::parse(kind) else { continue };
                    let item = PersonalizedItemRef { kind, item_id: id.clone() };
                    let before = personalization.fetch_user_item_data_in(tx, user_id, &item).await?;
                    if before.played || !agree_tx(tx, user_id, kind.as_str(), id, *at).await? {
                        continue;
                    }
                    let at = u64::try_from(*at).ok();
                    let now = u64::try_from(now_ms())?;
                    personalization.set_played_in(tx, user_id, &item, true, at, now).await?;
                    let data = personalization.fetch_user_item_data_in(tx, user_id, &item).await?;
                    events.push(insert_user_item_data_event_tx(tx, &context, user_id, &data).await?);
                }
                Ok(events)
            })
        })?);
    }
    Ok(events)
}

/// The titles of one batch that Trakt can recognise, with when they were watched.
pub(super) fn sendable(
    store: &TraktStore,
    items: &[(ItemKey, i64)],
) -> Result<Vec<(crate::integrations::media::Title, i64)>> {
    let times: HashMap<_, _> = items.iter().cloned().collect();
    Ok(store
        .titles(items.iter().map(|(key, _)| key.clone()).collect())?
        .into_iter()
        .filter(is_known)
        .filter_map(|title| {
            let at = *times.get(&(title.kind.clone(), title.id.clone()))?;
            Some((title, at))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(id: &str) -> ItemKey {
        ("movie".to_string(), id.to_string())
    }

    #[test]
    fn each_side_only_gains_what_it_is_missing() {
        const NOW: i64 = 1_000_000_000;
        let played = |at, agreed| LocalMark { played: true, last_played_at_ms: at, agreed, ..Default::default() };
        let on_trakt = HashMap::from([
            (key("only-trakt"), 50),
            (key("both"), 60),
            (key("agreed"), 60),
            (key("unwatched-here"), 70),
            (key("watched-again-elsewhere"), 90),
        ]);
        let ignoring = LocalMark { ignore_until_ms: Some(80), ..Default::default() };
        let here = HashMap::from([
            (key("both"), played(Some(5), false)),
            (key("agreed"), played(Some(5), true)),
            (key("unwatched-here"), ignoring),
            (key("watched-again-elsewhere"), ignoring),
            (key("only-here"), played(Some(7), false)),
            (key("only-here-undated"), played(None, false)),
            (key("removed-on-trakt"), played(Some(7), true)),
            (key("just-now"), played(Some(NOW - 1), false)),
        ]);
        assert_eq!(
            plan(&on_trakt, &here, NOW),
            Plan {
                import: vec![(key("only-trakt"), 50), (key("watched-again-elsewhere"), 90)],
                agree: vec![(key("both"), 5)],
                send: vec![(key("only-here-undated"), 0), (key("only-here"), 7)],
                unsettled: true,
            }
        );
    }
}
