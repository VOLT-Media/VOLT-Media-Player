//! Server-owned shelf eligibility and selection. Unknown metadata never qualifies a title.
use super::{
    features,
    model::*,
    ranking::{self, Candidate},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryKind {
    #[default]
    All,
    Movies,
    Shows,
    Anime,
}
impl DiscoveryKind {
    pub fn accepts(self, title: &TitleFeatures) -> bool {
        match self {
            Self::All => true,
            Self::Movies => title.kind == "movie" && !title.is_anime,
            Self::Shows => title.kind == "series" && !title.is_anime,
            Self::Anime => title.is_anime,
        }
    }
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveryNavigation {
    pub movies: u64,
    pub shows: u64,
    pub anime: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveryShelf {
    pub id: String,
    pub page: RecommendationPage,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveryHome {
    pub shelves: Vec<DiscoveryShelf>,
    pub eligible_shelves: usize,
    pub generated_at_ms: u64,
}
#[derive(Clone, Copy, Default)]
pub struct Popularity {
    pub completed: u64,
    pub week: u64,
    pub previous_week: u64,
}

fn preserves_order(id: &str) -> bool {
    matches!(
        id,
        "recent"
            | "top"
            | "weekly"
            | "new_episodes"
            | "leaving"
            | "trending"
            | "popular_movies"
            | "popular_shows"
            | "popular_anime"
    )
}

pub fn plan(
    candidates: &[Candidate],
    profile: &PreferenceProfile,
    input: &RecommendationInput,
    model: &RankingModel,
    metrics: &Metrics,
    popularity: &BTreeMap<String, Popularity>,
    now: u64,
) -> DiscoveryHome {
    let stats = |c: &Candidate| {
        popularity
            .get(&c.title.item_ref)
            .copied()
            .unwrap_or_default()
    };
    let genre =
        |c: &Candidate, value: &str| c.title.features.contains_key(&format!("genre:{value}"));
    let new_release = |c: &Candidate| {
        c.title
            .release_at_ms
            .is_some_and(|date| date <= now && now - date <= 365 * DAY)
            || (c.title.release_at_ms.is_none()
                && c.title.year.is_some_and(|year| {
                    use chrono::Datelike;
                    let current = chrono::DateTime::from_timestamp_millis(now as i64)
                        .map(|d| d.year())
                        .unwrap_or(0);
                    year >= current - 1 && year <= current
                }))
    };
    let popular =
        |c: &Candidate| stats(c).week > 0 || stats(c).completed > 0 || c.title.popularity > 0.0;
    let movie = |c: &Candidate| DiscoveryKind::Movies.accepts(&c.title);
    let show = |c: &Candidate| DiscoveryKind::Shows.accepts(&c.title);
    let anime = |c: &Candidate| c.title.is_anime;
    let runtime = |c: &Candidate, low: u64, high: u64| {
        c.title
            .runtime_ms
            .is_some_and(|n| n >= low * 60_000 && n <= high * 60_000)
    };
    let anchor = candidates
        .iter()
        .filter(|c| c.history.best_completion >= 0.5 || c.history.completions > 0)
        .max_by_key(|c| c.history.last_watched_at_ms);
    let mut pool: Vec<(f64, DiscoveryShelf)> = Vec::new();
    // Semantic predicates are separate from rank. A highly relevant title still has to qualify.
    let mut add = |id: &str,
                   label: String,
                   priority: f64,
                   predicate: &dyn Fn(&Candidate) -> bool,
                   order: &dyn Fn(&Candidate) -> f64,
                   related: Option<&TitleFeatures>| {
        let mut eligible: Vec<_> = candidates
            .iter()
            .filter(|c| c.title.available && predicate(c))
            .collect();
        if eligible.is_empty()
            || (eligible.len() < 3 && !matches!(id, "recent" | "watchlist" | "again" | "leaving"))
        {
            return;
        }
        eligible.sort_by(|a, b| {
            order(b)
                .total_cmp(&order(a))
                .then(a.title.item_ref.cmp(&b.title.item_ref))
        });
        let total = eligible.len();
        let selected: Vec<_> = eligible
            .into_iter()
            .take(if preserves_order(id) {
                12
            } else {
                MAX_CANDIDATES
            })
            .cloned()
            .collect();
        let mut request = input.clone();
        request.limit = Some(24);
        request.surface = if related.is_some() {
            Surface::BecauseYouWatched
        } else {
            Surface::ForYou
        };
        request.anchor_ref = related.map(|t| t.item_ref.clone());
        let mut items = ranking::rank(&selected, profile, &request, related, model, metrics, now);
        let by_id: BTreeMap<_, _> = selected
            .iter()
            .map(|c| (c.title.item_ref.as_str(), c))
            .collect();
        // Explicit time/count shelves keep their promised ordering; personal rows retain adaptive ranking.
        if preserves_order(id) {
            items.sort_by(|a, b| {
                order(by_id[b.item_ref.as_str()])
                    .total_cmp(&order(by_id[a.item_ref.as_str()]))
                    .then(a.item_ref.cmp(&b.item_ref))
            });
        }
        if items.is_empty() {
            return;
        }
        let relevance =
            items.iter().take(12).map(|i| i.score).sum::<f64>() / items.len().min(12) as f64;
        pool.push((
            priority + relevance * 12.0 + (total.min(24) as f64 / 24.0),
            DiscoveryShelf {
                id: id.into(),
                page: RecommendationPage {
                    request_id: uuid::Uuid::now_v7().to_string(),
                    model_version: model.version.clone(),
                    surface: request.surface,
                    label,
                    anchor_title: related.map(|t| t.title.clone()),
                    confidence: profile.confidence(),
                    candidate_count: total,
                    generated_at_ms: now,
                    items,
                },
            },
        ));
    };
    let quality = |c: &Candidate| c.title.quality;
    let pop_score =
        |c: &Candidate| stats(c).week as f64 * 2.0 + stats(c).completed as f64 + c.title.popularity;
    add(
        "recent",
        "Recently Added".into(),
        100.0,
        &|_| true,
        &|c| c.title.added_at_ms as f64,
        None,
    );
    if let Some(anchor) = anchor {
        add(
            "because_watched",
            format!("Because You Watched {}", anchor.title.title),
            89.0,
            &|c| {
                c.title.item_ref != anchor.title.item_ref
                    && features::similarity(&anchor.title, &c.title) >= 0.15
            },
            &quality,
            Some(&anchor.title),
        );
    }
    add(
        "trending",
        "Trending Now".into(),
        87.0,
        &|c| stats(c).week > 0 || c.title.popularity > 0.0,
        &|c| (stats(c).week as f64 - stats(c).previous_week as f64) + c.title.popularity,
        None,
    );
    let top_count = candidates.iter().filter(|c| stats(c).completed > 0).count();
    add(
        "top",
        if top_count >= 10 {
            "Top 10"
        } else {
            "Most Watched"
        }
        .into(),
        82.0,
        &|c| stats(c).completed > 0,
        &|c| stats(c).completed as f64,
        None,
    );
    add(
        "weekly",
        "Popular This Week".into(),
        78.0,
        &|c| stats(c).week > 0,
        &|c| stats(c).week as f64,
        None,
    );
    add(
        "new_releases",
        "New Releases".into(),
        76.0,
        &new_release,
        &quality,
        None,
    );
    add(
        "acclaimed",
        "Critically Acclaimed".into(),
        72.0,
        &|c| c.title.quality >= 0.8,
        &quality,
        None,
    );
    add(
        "gems",
        "Hidden Gems".into(),
        66.0,
        &|c| {
            c.title.quality >= 0.75
                && stats(c).completed <= 2
                && c.title.popularity < 0.25
                && c.history.plays == 0
        },
        &quality,
        None,
    );
    add(
        "leaving",
        "Leaving Soon".into(),
        74.0,
        &|c| {
            c.title
                .leaving_at_ms
                .is_some_and(|d| d > now && d - now <= 30 * DAY)
        },
        &|c| -(c.title.leaving_at_ms.unwrap_or(u64::MAX) as f64),
        None,
    );
    add(
        "again",
        "Watch It Again".into(),
        70.0,
        &|c| c.history.completions > 0,
        &|c| c.history.last_watched_at_ms as f64,
        None,
    );
    add(
        "watchlist",
        "Your Watchlist".into(),
        69.0,
        &|c| c.history.favorite,
        &quality,
        None,
    );
    add(
        "popular_movies",
        "Popular Movies".into(),
        81.0,
        &|c| movie(c) && popular(c),
        &pop_score,
        None,
    );
    add(
        "new_movies",
        "New Movies".into(),
        61.0,
        &|c| movie(c) && new_release(c),
        &quality,
        None,
    );
    add(
        "awards",
        "Award Winners".into(),
        58.0,
        &|c| movie(c) && c.title.award_winner,
        &quality,
        None,
    );
    add(
        "short_movies",
        "90-Minute Movies".into(),
        63.0,
        &|c| movie(c) && runtime(c, 1, 90),
        &quality,
        None,
    );
    add(
        "epic_movies",
        "Epic Movies".into(),
        57.0,
        &|c| movie(c) && runtime(c, 150, 1000),
        &quality,
        None,
    );
    add(
        "movie_night",
        "Movie Night".into(),
        60.0,
        &|c| movie(c) && runtime(c, 75, 150) && c.title.quality >= 0.65,
        &quality,
        None,
    );
    add(
        "franchises",
        "Sequels & Franchises".into(),
        54.0,
        &|c| movie(c) && c.title.features.keys().any(|k| k.starts_with("franchise:")),
        &quality,
        None,
    );
    add(
        "popular_shows",
        "Popular Shows".into(),
        80.0,
        &|c| show(c) && popular(c),
        &pop_score,
        None,
    );
    add(
        "new_episodes",
        "New Episodes".into(),
        73.0,
        &|c| {
            show(c)
                && c.title
                    .latest_episode_at_ms
                    .is_some_and(|d| d <= now && now - d <= 30 * DAY)
        },
        &|c| c.title.latest_episode_at_ms.unwrap_or(0) as f64,
        None,
    );
    add(
        "binge",
        "Binge-Worthy Series".into(),
        62.0,
        &|c| show(c) && c.title.available_episode_count >= 6 && c.title.quality >= 0.7,
        &quality,
        None,
    );
    add(
        "miniseries",
        "Miniseries".into(),
        57.0,
        &|c| show(c) && c.title.miniseries,
        &quality,
        None,
    );
    add(
        "completed_series",
        "Completed Series".into(),
        56.0,
        &|c| show(c) && c.title.ended,
        &quality,
        None,
    );
    add(
        "hour_dramas",
        "One-Hour Dramas".into(),
        55.0,
        &|c| show(c) && genre(c, "drama") && runtime(c, 40, 65),
        &quality,
        None,
    );
    add(
        "sitcoms",
        "Sitcoms".into(),
        54.0,
        &|c| show(c) && genre(c, "comedy") && runtime(c, 15, 35),
        &quality,
        None,
    );
    add(
        "popular_anime",
        "Popular Anime".into(),
        79.0,
        &|c| anime(c) && popular(c),
        &pop_score,
        None,
    );
    add(
        "watching_anime",
        "Currently Watching Anime".into(),
        53.0,
        &|c| anime(c) && c.history.plays > 0 && c.history.completions == 0,
        &quality,
        None,
    );
    add(
        "new_anime",
        "New Anime".into(),
        60.0,
        &|c| anime(c) && new_release(c),
        &quality,
        None,
    );
    add(
        "anime_movies",
        "Anime Movies".into(),
        56.0,
        &|c| anime(c) && c.title.kind == "movie",
        &quality,
        None,
    );
    add(
        "short_anime",
        "Short Anime".into(),
        53.0,
        &|c| {
            anime(c)
                && c.title.ended
                && c.title.episode_count.is_some_and(|n| (1..=13).contains(&n))
        },
        &quality,
        None,
    );
    add(
        "long_anime",
        "Long-Running Series".into(),
        52.0,
        &|c| anime(c) && c.title.episode_count.is_some_and(|n| n >= 50),
        &quality,
        None,
    );
    add(
        "action_anime",
        "Action Anime".into(),
        51.0,
        &|c| anime(c) && genre(c, "action"),
        &quality,
        None,
    );
    add(
        "fantasy_anime",
        "Fantasy Anime".into(),
        50.0,
        &|c| anime(c) && genre(c, "fantasy"),
        &quality,
        None,
    );
    let mut genres: BTreeMap<String, usize> = BTreeMap::new();
    for c in candidates {
        for key in c
            .title
            .features
            .keys()
            .filter_map(|k| k.strip_prefix("genre:"))
        {
            *genres.entry(key.into()).or_default() += 1;
        }
    }
    let mut genres: Vec<_> = genres.into_iter().filter(|(_, n)| *n >= 3).collect();
    genres.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    for (value, _) in genres.into_iter().take(10) {
        let label = value
            .split_whitespace()
            .map(|word| {
                let mut chars = word.chars();
                chars
                    .next()
                    .map(|c| c.to_uppercase().to_string() + chars.as_str())
                    .unwrap_or_default()
            })
            .collect::<Vec<_>>()
            .join(" ");
        let preference = profile
            .long_term
            .get(&format!("genre:{value}"))
            .copied()
            .unwrap_or(0.0)
            + profile
                .recent
                .get(&format!("genre:{value}"))
                .copied()
                .unwrap_or(0.0);
        add(
            &format!("genre_{value}"),
            if preference > 0.15 {
                format!("Because You Like {label}")
            } else {
                label
            },
            59.0 + preference.min(1.0) * 17.0,
            &|c| genre(c, &value),
            &quality,
            None,
        );
    }
    add(
        "for_you",
        "Picked for You".into(),
        64.0,
        &|_| true,
        &quality,
        None,
    );
    let eligible_shelves = pool.len();
    let mut shelves: Vec<DiscoveryShelf> = Vec::new();
    let mut exposure: BTreeMap<String, usize> = BTreeMap::new();
    // Rank eligible rows, with overlap penalties. Missing types naturally release slots.
    while !pool.is_empty() && shelves.len() < 13 {
        pool.sort_by(|a, b| {
            let score = |entry: &(f64, DiscoveryShelf)| {
                entry.0
                    - entry
                        .1
                        .page
                        .items
                        .iter()
                        .take(12)
                        .map(|i| exposure.get(&i.item_ref).copied().unwrap_or(0) as f64)
                        .sum::<f64>()
                        / entry.1.page.items.len().min(12) as f64
                        * 6.0
            };
            score(b).total_cmp(&score(a)).then(a.1.id.cmp(&b.1.id))
        });
        let (_, mut shelf) = pool.remove(0);
        if !preserves_order(shelf.id.as_str()) {
            shelf.page.items.sort_by(|a, b| {
                let score = |i: &Recommendation| {
                    i.score - exposure.get(&i.item_ref).copied().unwrap_or(0) as f64 * 0.12
                };
                score(b)
                    .total_cmp(&score(a))
                    .then(a.item_ref.cmp(&b.item_ref))
            });
        }
        shelf
            .page
            .items
            .truncate(if shelf.id == "top" { 10 } else { 12 });
        let ids: BTreeSet<_> = shelf
            .page
            .items
            .iter()
            .map(|i| i.item_ref.clone())
            .collect();
        if shelves.iter().any(|s| {
            s.page
                .items
                .iter()
                .map(|i| i.item_ref.clone())
                .collect::<BTreeSet<_>>()
                == ids
        }) {
            continue;
        }
        for item in &shelf.page.items {
            *exposure.entry(item.item_ref.clone()).or_default() += 1;
        }
        shelves.push(shelf);
    }
    DiscoveryHome {
        shelves,
        eligible_shelves,
        generated_at_ms: now,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Vec<Candidate> {
        (0..450).map(|n| {
            let mut title=features::enrich(TitleFeatures {
                item_ref:format!("movie:{n:04}"),title:format!("Title {n}"),kind:if n%3==0 {"series"} else {"movie"}.into(),
                library_id:"root".into(),available:true,year:Some(2025),runtime_ms:Some((80+n%110)*60_000),
                added_at_ms:1_800_000_000_000-n*DAY,..Default::default()
            }, &serde_json::json!({"genres":[(["drama","action","comedy","horror","crime","fantasy","science fiction","romance","history","documentary"][(n%10) as usize])],"rating":6.5+(n%35) as f64/10.0}));
            title.is_anime=n%7==0;title.available_episode_count=12;title.episode_count=Some(12);
            Candidate {title,history:TitleHistory {completions:if n%17==0 {1}else{0},favorite:n%19==0,best_completion:if n%17==0 {1.0}else{0.0},..Default::default()},generators:BTreeSet::from(["quality".into()])}
        }).collect()
    }
    fn run(candidates: &[Candidate]) -> DiscoveryHome {
        let profile = PreferenceProfile {
            long_term: BTreeMap::from([("genre:crime".into(), 0.8)]),
            evidence: 10.0,
            ..Default::default()
        };
        plan(
            candidates,
            &profile,
            &RecommendationInput::default(),
            &RankingModel::default(),
            &Metrics::default(),
            &BTreeMap::new(),
            1_800_000_000_000,
        )
    }
    #[test]
    fn removal_of_types_promotes_other_eligible_shelves() {
        let all = fixture();
        for kind in [
            DiscoveryKind::All,
            DiscoveryKind::Movies,
            DiscoveryKind::Shows,
            DiscoveryKind::Anime,
        ] {
            let candidates: Vec<_> = all
                .iter()
                .filter(|c| kind.accepts(&c.title))
                .cloned()
                .collect();
            let result = run(&candidates);
            assert!(
                (8..=13).contains(&result.shelves.len()),
                "{kind:?}: {:?}",
                result.shelves.iter().map(|s| &s.id).collect::<Vec<_>>()
            );
            assert_eq!(result.shelves[0].id, "recent");
            for shelf in &result.shelves {
                assert!(
                    shelf
                        .page
                        .items
                        .iter()
                        .all(|i| candidates.iter().any(|c| c.title.item_ref == i.item_ref))
                );
                assert!(!shelf.id.contains("next_up"));
                assert_eq!(
                    shelf.page.items.len(),
                    shelf
                        .page
                        .items
                        .iter()
                        .map(|i| &i.item_ref)
                        .collect::<BTreeSet<_>>()
                        .len()
                );
            }
            let sets: Vec<_> = result
                .shelves
                .iter()
                .map(|s| {
                    s.page
                        .items
                        .iter()
                        .map(|i| &i.item_ref)
                        .collect::<BTreeSet<_>>()
                })
                .collect();
            for (i, set) in sets.iter().enumerate() {
                assert!(!sets[i + 1..].contains(set));
            }
        }
    }
    #[test]
    fn labels_require_real_evidence_and_recent_is_chronological() {
        let candidates = fixture();
        let result = run(&candidates);
        for id in [
            "top",
            "weekly",
            "trending",
            "leaving",
            "awards",
            "miniseries",
            "completed_series",
            "popular_movies",
            "popular_shows",
            "popular_anime",
        ] {
            assert!(!result.shelves.iter().any(|s| s.id == id), "invented {id}");
        }
        let recent = &result.shelves[0];
        let expected: Vec<_> = candidates
            .iter()
            .take(12)
            .map(|c| c.title.item_ref.clone())
            .collect();
        assert_eq!(
            recent
                .page
                .items
                .iter()
                .map(|i| i.item_ref.clone())
                .collect::<Vec<_>>(),
            expected
        );
        let mut sparse = fixture();
        for c in &mut sparse {
            c.title.quality = 0.5;
            c.title.year = Some(1990);
            c.title.release_at_ms = None;
            c.history = TitleHistory::default();
        }
        for shelf in run(&sparse).shelves {
            assert!(
                ![
                    "new_releases",
                    "acclaimed",
                    "gems",
                    "again",
                    "watchlist",
                    "because_watched"
                ]
                .contains(&shelf.id.as_str())
            );
        }
    }
    #[test]
    fn empty_and_tiny_libraries_do_not_repeat_identical_rows() {
        assert!(run(&[]).shelves.is_empty());
        let candidates = fixture();
        let result = run(&candidates[..1]);
        assert_eq!(result.shelves.len(), 1);
        assert_eq!(result.shelves[0].id, "recent");
    }
}
