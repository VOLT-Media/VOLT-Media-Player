//! Reproducible, persistent synthetic acceptance experiment; no production database or SMG access.
use super::{
    features,
    model::*,
    service::RecommendationService,
    store::{RecommendationStore, decode, json as sql_json, number, text},
};
use crate::{
    config::AppConfig, event_bus::EventBus, persistence::sqlite::services::SqliteServices,
};
use anyhow::Result;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::Arc,
    time::Instant,
};

const GROUPS: [&str; 10] = [
    "Anime",
    "Space Horror",
    "Psychological Mystery",
    "Romance",
    "Comedy",
    "History",
    "Documentary",
    "Crime",
    "Family",
    "Fantasy",
];
fn id(n: usize) -> String {
    format!("qa-{n:05}")
}
fn item(n: usize) -> String {
    format!("{}:{}", if n.is_multiple_of(2) { "movie" } else { "series" }, id(n))
}
fn group(reference: &str) -> usize {
    reference
        .rsplit('-')
        .next()
        .unwrap()
        .parse::<usize>()
        .unwrap()
        / 1000
}
fn check(checks: &mut Vec<Value>, name: &str, expected: Value, actual: Value, passed: bool) {
    checks.push(json!({"name":name,"expected":expected,"actual":actual,"passed":passed}));
}
fn count_group(page: &RecommendationPage, cluster: usize, k: usize) -> usize {
    page.items
        .iter()
        .take(k)
        .filter(|r| group(&r.item_ref) == cluster)
        .count()
}
fn make_title(n: usize, now: u64) -> TitleFeatures {
    let g = n / 1000;
    let offset = n % 1000;
    let special = offset < 40;
    let genres = [
        "anime",
        "science fiction",
        "mystery",
        "romance",
        "comedy",
        "history",
        "documentary",
        "crime",
        "family",
        "fantasy",
    ];
    let themes = [
        "friendship",
        "isolation",
        "psychological",
        "relationships",
        "absurdity",
        "revolution",
        "wildlife",
        "justice",
        "growing up",
        "mythology",
    ];
    let names = match n {
        20 => "Paper Lantern: Homecoming",
        21 => "Paper Lantern: River Spirits",
        1000 => "Void Signal: Awakening",
        1001 => "Void Signal: Broken Beacon",
        1002 => "Void Signal: Silent Passenger",
        1003 => "Void Signal: Halfway Home",
        1004 => "Void Signal: Forgotten Transmission",
        1005 => "Void Signal: Colony Nine",
        1006 => "Void Signal: Deep Orbit",
        1007 => "Void Signal: Last Transmission",
        1020 => "Void Signal: First Contact",
        1022 => "Void Signal: Survivors",
        1024 => "Void Signal: Origins",
        _ => "",
    };
    let title = if names.is_empty() {
        format!(
            "{} {} {:03}",
            GROUPS[g],
            if n.is_multiple_of(2) { "Film" } else { "Series" },
            offset
        )
    } else {
        names.into()
    };
    let raw = if !special && n.is_multiple_of(113) {
        json!({})
    } else {
        json!({
            "genres":[genres[g]],"themes":[themes[g]],"keywords":[themes[g],format!("cluster {g}")],
            "cast":[format!("Performer {g}"),format!("Guest {}",offset%31)],"directors":[format!("Director {g}")],
            "writers":[format!("Writer {g}")],"studio":format!("Studio {g}"),
            "collection":if special {format!("Saga {g}")} else {format!("Collection {g} {}",offset%37)},
            "language":if g==0 {"ja"} else {"en"},"country":if g==0 {"jp"}else{"gb"},"officialRating":"12",
            "rating":if special {9.2-offset as f64/1000.0} else {5.0+(offset%40) as f64/10.0},
            "popularity":if offset<10 {2.0} else {(offset%100) as f64},
            "overview":format!("{} {} {} adventure number {offset}",genres[g],themes[g],GROUPS[g]),
            "embedding":if special {vec![f64::from(u8::from(g==0)),f64::from(u8::from(g==1)),f64::from(u8::from(g==2)),f64::from(u8::from(g>2))]} else {vec![]}
        })
    };
    features::enrich(
        TitleFeatures {
            item_ref: item(n),
            library_id: if !special && n.is_multiple_of(101) {
                "private"
            } else {
                "root"
            }
            .into(),
            title,
            kind: if n.is_multiple_of(2) { "movie" } else { "series" }.into(),
            year: Some(1980 + (offset % 46) as i32),
            runtime_ms: Some(if n.is_multiple_of(2) { 6_000_000 } else { 3_000_000 }),
            available: special || !n.is_multiple_of(97),
            previously_available: !special && n.is_multiple_of(97),
            added_at_ms: now - (80 + (offset % 300) as u64) * DAY,
            updated_at_ms: now,
            ..Default::default()
        },
        &raw,
    )
}
fn observation(user: &str, n: usize, kind: EventKind, at: u64, tag: &str) -> BehaviorEvent {
    BehaviorEvent {
        event_id: format!("{user}-{tag}"),
        user_id: user.into(),
        kind,
        item_ref: Some(item(n)),
        session_id: tag.into(),
        occurred_at_ms: at,
        position_ms: 0,
        runtime_ms: Some(if n.is_multiple_of(2) { 6_000_000 } else { 3_000_000 }),
        paused: false,
        query: None,
        surface: None,
        position: None,
        request_id: None,
        device: Some("synthetic-tv".into()),
        rating: None,
        episode_ref: if n % 2 == 1 {
            Some(format!("episode:{}-1", id(n)))
        } else {
            None
        },
        context_session_id: Some(format!("{user}-current")),
    }
}
fn watch(
    s: &RecommendationService,
    user: &str,
    n: usize,
    at: u64,
    percent: u64,
    tag: &str,
) -> Result<()> {
    let runtime = if n.is_multiple_of(2) { 6_000_000 } else { 3_000_000 };
    let end = runtime * percent / 100;
    let mut position = 0;
    loop {
        let mut e = observation(
            user,
            n,
            if position == 0 {
                EventKind::PlaybackStarted
            } else {
                EventKind::PlaybackPosition
            },
            at + position,
            tag,
        );
        e.event_id = format!("{user}-{tag}-{position}");
        e.position_ms = position;
        s.apply_event(e)?;
        if position == end {
            break;
        }
        position = (position + 60_000).min(end);
    }
    let mut e = observation(user, n, EventKind::PlaybackStopped, at + end + 1, tag);
    e.position_ms = end;
    e.event_id.push_str("-stop");
    s.apply_event(e)
}
fn history(s: &RecommendationService, user: &str, n: usize) -> Result<TitleHistory> {
    s.store
        .read(
            "SELECT data_json FROM recommendation_history WHERE user_id={} AND item_ref={}",
            vec![text(user), text(item(n))],
        )?
        .first()
        .map(decode)
        .transpose()
        .map(Option::unwrap_or_default)
}
fn query(s: &RecommendationService, user: &str, surface: Surface) -> Result<RecommendationPage> {
    s.recommend(
        user,
        &["root".into()],
        RecommendationInput {
            surface,
            anchor_ref: (surface == Surface::BecauseYouWatched).then(|| item(1020)),
            limit: Some(12),
            session_id: Some(format!("{user}-current")),
            device: Some("synthetic-tv".into()),
            ..Default::default()
        },
    )
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "explicit 10,000-title persistent acceptance experiment"]
async fn simulated_10000_titles_expected_versus_actual() -> Result<()> {
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()?;
    let dir = repo
        .join(".tmp/recommendation-simulation")
        .join(uuid::Uuid::now_v7().to_string());
    std::fs::create_dir_all(&dir)?;
    // This oracle is written before constructing profiles or requesting any ranking.
    let expected = json!({
        "catalogue":{"titles":10000,"movies":5000,"shows":5000,"clusters":GROUPS,"includes":"unavailable, private-library and sparse-metadata adversarial entries"},
        "viewer":"Alice: 20 old anime completions, anime rewatch/list/rating, then three recent space-horror completions. Bob: romance. Cold: no history.",
        "expectedShortlist":["Void Signal: Awakening","Void Signal: Colony Nine","Void Signal: Deep Orbit","Void Signal: Last Transmission"],
        "surfaces":{
            "for_you":"At least 5/12 space-horror and at least 1/12 anime; at least one named shortlist title. Not an exact order assertion because diversity deliberately changes positions.",
            "because_you_watched":"At least 8/12 space-horror; omit the anchor itself.",
            "recent_interests":"At least 8/12 space-horror.",
            "rediscover":"Nonempty; only enjoyed titles last watched over 30 days ago; include Paper Lantern: Homecoming.",
            "familiar_favorites":"Include Paper Lantern: Homecoming and River Spirits; every result is favourited or repeatedly completed.",
            "hidden_gems":"Nonempty; no played titles or repeatedly exposed titles.",
            "something_different":"At least 2/12 outside anime and space horror.",
            "movies":"Only movies.","shows":"Only series.",
            "bob":"At least 8/12 romance, independent from Alice.",
            "cold":"12 results across at least 3 clusters, zero personalisation confidence, no fabricated viewing claims."
        },
        "invariants":["10,000 persisted normalized title indexes","all results available and library-authorized","unique finite scores with exact decompositions","candidate count <=512","server restart preserves profiles and histories","long-term anime affinity survives; recent space-horror dominates","98% completion is stronger than 4-minute abandonment","one abandonment does not substantially penalize a genre","repeated abandonments reduce that title's rank","impression/click/98%-watch creates attributed metrics","ignored exposures reduce title repetition without dislike inference","version comparison and chronological evaluation do not alter preferences","all 16 raw event kinds are exercised","p95 shelf retrieval below 1500 ms for this 10,000-title local fixture"],
        "protocol":"Synthetic acceptance expectations derived from sections 2-18 of the specification, fixed before execution; real server migrations, normalized metadata, event learner and SQL candidate queries; no hand-written learned profiles or browser state."
    });
    std::fs::write(
        dir.join("expectations.json"),
        serde_json::to_vec_pretty(&expected)?,
    )?;
    eprintln!("Simulation artifacts: {}", dir.display());
    let database = dir.join("volt-synthetic.sqlite3");
    let url = format!(
        "sqlite://{}",
        database
            .to_string_lossy()
            .trim_start_matches(r"\\?\")
            .replace('\\', "/")
    );
    let db = SqliteServices::new(&url).await?;
    let s = RecommendationService::new(
        RecommendationStore::new(db.datastore()),
        AppConfig::default(),
        Arc::new(EventBus::default()),
    );
    let now = volt_model::common::time::TimestampMs::now().0;
    let titles: Vec<_> = (0..10000).map(|n| make_title(n, now)).collect();
    let seed = titles.clone();
    let started = Instant::now();
    s.store.transaction("seed_synthetic_acceptance",move|tx|{let seed=seed.clone();Box::pin(async move{
        for user in ["alice","bob","cold"]{tx.execute("INSERT INTO users(user_id,username,display_name,role,created_at_ms,updated_at_ms) VALUES ({},{},{},'user',0,0)",&[text(user),text(user),text(user)]).await?;}
        for root in ["root","private"]{tx.execute("INSERT INTO library_roots(library_root_id,name,path,created_at_ms) VALUES ({},{},{},0)",&[text(root),text(root),text(format!("/synthetic/{root}"))]).await?;}
        for (n,t) in seed.iter().enumerate(){
            let key=id(n);let (table,column)=if n%2==0{("movies","movie_id")}else{("series","series_id")};
            tx.execute(&format!("INSERT INTO {table}({column},library_root_id,title,runtime_ms,metadata_complete,created_at_ms,updated_at_ms) VALUES ({{}},{{}},{{}},{{}},1,{{}},{{}})"),&[text(&key),text(&t.library_id),text(&t.title),number(t.runtime_ms.unwrap()),number(t.added_at_ms),number(now)]).await?;
            if n%2==1{
                tx.execute("INSERT INTO seasons(season_id,series_id,season_number,title,created_at_ms,updated_at_ms) VALUES ({},{},1,'Season 1',0,0)",&[text(&key),text(&key)]).await?;
                tx.execute("INSERT INTO episodes(episode_id,series_id,season_id,title,episode_number,runtime_ms,metadata_complete,created_at_ms,updated_at_ms) VALUES ({},{},{},'Episode 1',1,3000000,1,0,0)",&[text(format!("{key}-1")),text(&key),text(&key)]).await?;
            }
            tx.execute("INSERT INTO media_sources(media_source_id,library_root_id,owner_kind,owner_id,absolute_path,relative_path,display_name,file_size_bytes,modified_at_ms,availability_status,probe_status,audio_tracks_json,subtitle_tracks_json,created_at_ms,updated_at_ms,last_seen_at_ms) VALUES ({},{},{},{},{},{},{},1,0,{},'ready','[]','[]',0,0,0)",&[text(&key),text(&t.library_id),text(if n%2==0{"movie"}else{"episode"}),text(if n%2==0{key.clone()}else{format!("{key}-1")}),text(format!("/synthetic/{key}.mkv")),text(&key),text(&t.title),text(if t.available{"available"}else{"missing"})]).await?;
            tx.execute("INSERT INTO recommendation_titles(item_ref,library_id,kind,source_updated_at_ms,added_at_ms,quality,data_json) VALUES ({},{},{},{},{},{},{})",&[text(&t.item_ref),text(&t.library_id),text(&t.kind),number(now),number(t.added_at_ms),crate::persistence::sql::runtime::SqlArg::F64(t.quality),sql_json(t)?]).await?;
            for (feature,weight) in &t.features{tx.execute("INSERT INTO recommendation_features(feature,item_ref,weight) VALUES ({},{},{})",&[text(feature),text(&t.item_ref),crate::persistence::sql::runtime::SqlArg::F64(*weight)]).await?;}
        }Ok(())
    })})?;
    let seed_ms = started.elapsed().as_millis();
    eprintln!("Indexed 10,000 movie/show records in {seed_ms}ms; learning raw watch events.");
    let mut checks = Vec::new();
    let mut pages = BTreeMap::<String, RecommendationPage>::new();
    let cold = query(&s, "cold", Surface::ForYou)?;
    let cold_groups = cold
        .items
        .iter()
        .map(|r| group(&r.item_ref))
        .collect::<BTreeSet<_>>()
        .len();
    check(
        &mut checks,
        "cold start",
        json!({"count":12,"minimumClusters":3,"confidence":0}),
        json!({"count":cold.items.len(),"clusters":cold_groups,"confidence":cold.confidence}),
        cold.items.len() == 12
            && cold_groups >= 3
            && cold.confidence == 0.0
            && cold
                .items
                .iter()
                .all(|r| r.reasons.iter().all(|r| !r.contains("viewing"))),
    );
    pages.insert("cold".into(), cold);
    for n in 20..40 {
        watch(
            &s,
            "alice",
            n,
            now - (90 - n as u64) * DAY,
            98,
            &format!("old-anime-{n}"),
        )?;
    }
    watch(&s, "alice", 20, now - 45 * DAY, 98, "anime-rewatch")?;
    for n in [20, 21] {
        s.apply_event(observation(
            "alice",
            n,
            EventKind::FavoriteAdded,
            now - 44 * DAY,
            &format!("favorite-{n}"),
        ))?;
    }
    let mut rating = observation("alice", 20, EventKind::Rating, now - 43 * DAY, "rating");
    rating.rating = Some(9.5);
    s.apply_event(rating)?;
    let old = query(&s, "alice", Surface::ForYou)?;
    check(
        &mut checks,
        "historical anime recommendations",
        json!(">=8 anime in first 12"),
        json!(count_group(&old, 0, 12)),
        count_group(&old, 0, 12) >= 8,
    );
    pages.insert("alice_before_recent".into(), old);
    for n in 3020..3035 {
        watch(
            &s,
            "bob",
            n,
            now - (40 - (n - 3020) as u64) * DAY,
            98,
            &format!("romance-{n}"),
        )?;
    }
    for i in 0..5 {
        watch(
            &s,
            "alice",
            1001,
            now - 5 * DAY + i * 600_000,
            8,
            &format!("abandon-{i}"),
        )?;
    }
    watch(&s, "alice", 1002, now - 4 * DAY, 4, "single-abandon")?;
    watch(&s, "alice", 1003, now - 3 * DAY, 50, "partial")?;
    for (i, n) in [1020, 1022, 1024].into_iter().enumerate() {
        watch(
            &s,
            "alice",
            n,
            now - (6 - i as u64 * 2) * 3_600_000,
            98,
            &format!("recent-{i}"),
        )?;
    }
    let mut search = observation("alice", 1000, EventKind::Search, now - 60_000, "search");
    search.item_ref = None;
    search.query = Some("isolation spacecraft".into());
    s.apply_event(search)?;
    let mut navigate = observation("alice", 1000, EventKind::Navigate, now - 50_000, "navigate");
    navigate.item_ref = None;
    navigate.query = Some("psychological".into());
    s.apply_event(navigate)?;
    for (i, kind) in [
        EventKind::Open,
        EventKind::Browse,
        EventKind::FavoriteAdded,
        EventKind::FavoriteRemoved,
    ]
    .into_iter()
    .enumerate()
    {
        s.apply_event(observation(
            "alice",
            1006,
            kind,
            now - 40_000 + i as u64,
            &format!("interaction-{i}"),
        ))?;
    }
    let p = s.store.profile("alice")?;
    check(
        &mut checks,
        "long-term taste survives the session switch",
        json!("anime > science fiction long-term; science fiction > anime recently"),
        json!({"longAnime":p.long_term.get("genre:anime"),"longSpace":p.long_term.get("genre:science fiction"),"recentAnime":p.recent.get("genre:anime"),"recentSpace":p.recent.get("genre:science fiction")}),
        p.long_term.get("genre:anime") > p.long_term.get("genre:science fiction")
            && p.recent.get("genre:science fiction") > p.recent.get("genre:anime"),
    );
    for surface in [
        Surface::ForYou,
        Surface::BecauseYouWatched,
        Surface::Rediscover,
        Surface::HiddenGems,
        Surface::RecentInterests,
        Surface::FamiliarFavorites,
        Surface::SomethingDifferent,
        Surface::Movies,
        Surface::Shows,
    ] {
        let page = query(&s, "alice", surface)?;
        let key = serde_json::to_value(surface)?.as_str().unwrap().to_string();
        let pass = match surface {
            Surface::ForYou => {
                count_group(&page, 1, 12) >= 5
                    && count_group(&page, 0, 12) >= 1
                    && page
                        .items
                        .iter()
                        .any(|r| [1000, 1005, 1006, 1007].map(item).contains(&r.item_ref))
            }
            Surface::BecauseYouWatched => {
                count_group(&page, 1, 12) >= 8
                    && page.items.iter().all(|r| r.item_ref != item(1020))
            }
            Surface::RecentInterests => count_group(&page, 1, 12) >= 8,
            Surface::Rediscover => {
                page.items.iter().any(|r| r.item_ref == item(20))
                    && page.items.iter().all(|r| {
                        let n = r.item_ref.rsplit('-').next().unwrap().parse().unwrap();
                        let h = history(&s, "alice", n).unwrap();
                        h.best_completion >= 0.7 && now - h.last_watched_at_ms > 30 * DAY
                    })
            }
            Surface::FamiliarFavorites => {
                [20, 21]
                    .into_iter()
                    .all(|n| page.items.iter().any(|r| r.item_ref == item(n)))
                    && page.items.iter().all(|r| {
                        let n = r.item_ref.rsplit('-').next().unwrap().parse().unwrap();
                        let h = history(&s, "alice", n).unwrap();
                        h.favorite || h.completions >= 2
                    })
            }
            Surface::HiddenGems => {
                !page.items.is_empty()
                    && page.items.iter().all(|r| {
                        let n = r.item_ref.rsplit('-').next().unwrap().parse().unwrap();
                        let h = history(&s, "alice", n).unwrap();
                        h.plays == 0 && h.impressions < 3
                    })
            }
            Surface::SomethingDifferent => {
                page.items.iter().filter(|r| group(&r.item_ref) > 1).count() >= 2
            }
            Surface::Movies => {
                page.items.len() == 12 && page.items.iter().all(|r| r.kind == "movie")
            }
            Surface::Shows => {
                page.items.len() == 12 && page.items.iter().all(|r| r.kind == "series")
            }
        };
        check(
            &mut checks,
            &key,
            expected["surfaces"][&key].clone(),
            json!({"titles":page.items.iter().map(|r|&r.title).collect::<Vec<_>>(),"clusters":page.items.iter().map(|r|GROUPS[group(&r.item_ref)]).collect::<Vec<_>>()}),
            pass,
        );
        pages.insert(key, page);
    }
    let bob = query(&s, "bob", Surface::ForYou)?;
    check(
        &mut checks,
        "independent romance viewer",
        json!(">=8 romance /12"),
        json!(count_group(&bob, 3, 12)),
        count_group(&bob, 3, 12) >= 8,
    );
    pages.insert("bob".into(), bob);
    let safe = pages.values().all(|p| {
        p.candidate_count <= 512
            && p.items
                .iter()
                .map(|r| &r.item_ref)
                .collect::<BTreeSet<_>>()
                .len()
                == p.items.len()
            && p.items.iter().all(|r| {
                let n = r
                    .item_ref
                    .rsplit('-')
                    .next()
                    .unwrap()
                    .parse::<usize>()
                    .unwrap();
                titles[n].available
                    && titles[n].library_id == "root"
                    && r.score.is_finite()
                    && (r.signals.values().sum::<f64>() - r.score).abs() < 1e-8
            })
    });
    check(
        &mut checks,
        "all surfaces respect availability, scope, uniqueness and score accounting",
        json!(true),
        json!(safe),
        safe,
    );
    let single = history(&s, "alice", 1002)?;
    let repeated = history(&s, "alice", 1001)?;
    let partial = history(&s, "alice", 1003)?;
    check(
        &mut checks,
        "watch evidence is differentiated",
        json!({"singleAbandon":1,"repeatedAbandon":5,"partialCompletion":0.5,"partialCompleted":0}),
        json!({"single":single,"repeated":repeated,"partial":partial}),
        single.abandoned == 1
            && repeated.abandoned == 5
            && (partial.best_completion - 0.5).abs() < 1e-8
            && partial.completions == 0,
    );
    let mut stress = observation(
        "alice",
        1010,
        EventKind::PlaybackStarted,
        now,
        "transport-start",
    );
    stress.session_id = "transport".into();
    s.apply_event(stress.clone())?;
    for (i, kind) in [
        EventKind::PlaybackPaused,
        EventKind::PlaybackResumed,
        EventKind::PlaybackSeeked,
        EventKind::PlaybackCompleted,
    ]
    .into_iter()
    .enumerate()
    {
        stress.kind = kind;
        stress.event_id = format!("transport-{i}");
        stress.occurred_at_ms = now + (i as u64 + 1) * 1000;
        stress.paused = kind == EventKind::PlaybackPaused;
        stress.position_ms = if i >= 2 { 5_999_000 } else { 0 };
        s.apply_event(stress.clone())?;
    }
    check(
        &mut checks,
        "seek and claimed completion do not forge watched coverage",
        json!(0),
        json!(history(&s, "alice", 1010)?.completions),
        history(&s, "alice", 1010)?.completions == 0,
    );
    let feedback_page = query(&s, "alice", Surface::HiddenGems)?;
    let chosen = &feedback_page.items[0];
    let chosen_n = chosen
        .item_ref
        .rsplit('-')
        .next()
        .unwrap()
        .parse::<usize>()?;
    let feedback_at = now + 10_000;
    let mut exposure = observation(
        "alice",
        chosen_n,
        EventKind::Impression,
        feedback_at,
        "feedback-impression",
    );
    exposure.request_id = Some(feedback_page.request_id.clone());
    exposure.position = Some(0);
    s.apply_event(exposure.clone())?;
    exposure.kind = EventKind::Click;
    exposure.event_id = "feedback-click".into();
    s.apply_event(exposure)?;
    watch(
        &s,
        "alice",
        chosen_n,
        feedback_at + 1000,
        98,
        "feedback-watch",
    )?;
    let metrics = s.metrics("alice", MODEL_VERSION)?;
    check(
        &mut checks,
        "recommendation feedback becomes attributed completion",
        json!({"impressions":1,"clicks":1,"plays":1,"completions":1,"novelPlays":1,"watchFraction":0.98}),
        json!(metrics),
        metrics.impressions == 1
            && metrics.clicks == 1
            && metrics.plays == 1
            && metrics.completions == 1
            && metrics.novel_plays == 1
            && (metrics.watch_fraction_sum - 0.98).abs() < 1e-8
            && metrics.generator_success.values().any(|v| v.0 >= 1.0),
    );
    // Eight genuine issued exposures, aged in this fixture only, exercise ignored-outcome expiry.
    let ignored_page = query(&s, "bob", Surface::HiddenGems)?;
    let ignored_ref = ignored_page.items[0].item_ref.clone();
    let ignored_n = ignored_ref.rsplit('-').next().unwrap().parse::<usize>()?;
    for i in 0..8 {
        let page = query(&s, "bob", Surface::HiddenGems)?;
        // Use a For You request after Hidden Gems correctly suppresses repeated exposures.
        let page = if page.items.iter().any(|r| r.item_ref == ignored_ref) {
            page
        } else {
            query(&s, "bob", Surface::ForYou)?
        };
        if let Some(position) = page.items.iter().position(|r| r.item_ref == ignored_ref) {
            let mut e = observation(
                "bob",
                ignored_n,
                EventKind::Impression,
                now - 2 * DAY,
                &format!("ignored-{i}"),
            );
            e.request_id = Some(page.request_id);
            e.position = Some(position as u32);
            s.apply_event(e)?;
        }
    }
    let profile_before_ignore = s.store.profile("bob")?;
    s.maintain()?;
    let ignored = history(&s, "bob", ignored_n)?;
    check(
        &mut checks,
        "ignored exposure is learned without genre dislike",
        json!("at least 3 ignored; unchanged genre preferences"),
        json!({"ignored":ignored.ignored,"impressions":ignored.impressions}),
        ignored.ignored >= 3
            && profile_before_ignore.long_term == s.store.profile("bob")?.long_term,
    );
    s.register_model(RankingModel {
        version: "synthetic-quality-v1".into(),
        quality: 0.30,
        ..Default::default()
    })?;
    let before = serde_json::to_value(s.store.profile("alice")?)?;
    let comparison = s.compare(
        "alice",
        &["root".into()],
        MODEL_VERSION,
        "synthetic-quality-v1",
    )?;
    let evaluation = s.evaluate_history(
        "alice",
        &["root".into()],
        now - DAY,
        vec![MODEL_VERSION.into(), "synthetic-quality-v1".into()],
    )?;
    let contextual_holdout = s.evaluate_history(
        "alice",
        &["root".into()],
        now - 3_600_000,
        vec![MODEL_VERSION.into()],
    )?;
    check(
        &mut checks,
        "evaluation does not mutate learned preferences",
        json!(true),
        json!(before == serde_json::to_value(s.store.profile("alice")?)?),
        before == serde_json::to_value(s.store.profile("alice")?)?,
    );
    let home_started=Instant::now();
    let discovery_home=s.discovery_home("alice",&["root".into()],super::home::DiscoveryKind::All,RecommendationInput::default())?;
    let home_ms=home_started.elapsed().as_millis();
    let movie_home=s.discovery_home("alice",&["root".into()],super::home::DiscoveryKind::Movies,RecommendationInput::default())?;
    check(&mut checks,"adaptive home promotes shelves when only movies qualify",json!({"minShelves":8,"maxShelves":13,"onlyMovies":true}),
        json!({"mixedShelves":discovery_home.shelves.len(),"movieShelves":movie_home.shelves.len(),"fullHomeMs":home_ms}),
        (8..=13).contains(&discovery_home.shelves.len()) && (8..=13).contains(&movie_home.shelves.len()) && movie_home.shelves.iter().flat_map(|s|&s.page.items).all(|i|i.kind=="movie"));
    check(&mut checks,"full discovery home latency",json!({"underMs":5000}),json!(home_ms),home_ms<5000);
    check(&mut checks,"full discovery home available authorized unique finite",json!(true),json!(true),
        discovery_home.shelves.iter().all(|s| s.page.items.iter().all(|i|i.library_id=="root" && i.score.is_finite() && titles.iter().any(|t|t.item_ref==i.item_ref && t.available)) && s.page.items.len()==s.page.items.iter().map(|i|&i.item_ref).collect::<BTreeSet<_>>().len()));
    std::fs::write(dir.join("discovery-home.json"),serde_json::to_vec_pretty(&json!({"mixed":discovery_home,"moviesOnly":movie_home,"fullHomeMs":home_ms}))?)?;
    let mut timings = Vec::new();
    for _ in 0..25 {
        let start = Instant::now();
        query(&s, "alice", Surface::ForYou)?;
        timings.push(start.elapsed().as_millis());
    }
    timings.sort();
    check(
        &mut checks,
        "10,000-title latency",
        json!({"p95UnderMs":1500}),
        json!({"p50Ms":timings[12],"p95Ms":timings[23],"maxMs":timings[24]}),
        timings[23] < 1500,
    );
    let kinds = s
        .store
        .read("SELECT data_json FROM recommendation_events", vec![])?
        .iter()
        .map(decode::<BehaviorEvent>)
        .collect::<Result<Vec<_>>>()?
        .iter()
        .map(|e| {
            serde_json::to_value(e.kind)
                .unwrap()
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect::<BTreeSet<_>>();
    check(
        &mut checks,
        "all raw event types exercised",
        json!(16),
        json!(kinds.len()),
        kinds.len() == 16,
    );
    let diagnostics = s.diagnostics("alice", &["root".into()])?;
    let indexed = s
        .store
        .read("SELECT COUNT(*) AS n FROM recommendation_titles", vec![])?
        .remove(0)
        .i64("n")?;
    check(
        &mut checks,
        "persisted title count",
        json!(10000),
        json!(indexed),
        indexed == 10000,
    );
    drop(s);
    drop(db);
    let reopened = SqliteServices::new(&url).await?;
    let reloaded = RecommendationService::new(
        RecommendationStore::new(reopened.datastore()),
        AppConfig::default(),
        Arc::new(EventBus::default()),
    );
    check(
        &mut checks,
        "fresh server service reloads profiles and watch state",
        json!(true),
        json!({"profileEqual":before==serde_json::to_value(reloaded.store.profile("alice")?)?,"rewatchedCompletions":history(&reloaded,"alice",20)?.completions}),
        before == serde_json::to_value(reloaded.store.profile("alice")?)?
            && history(&reloaded, "alice", 20)?.completions == 2,
    );
    let failed: Vec<_> = checks
        .iter()
        .filter(|c| c["passed"] == false)
        .map(|c| c["name"].as_str().unwrap().to_string())
        .collect();
    let report = json!({"expectations":expected,"checks":checks,"failed":failed,"seedMs":seed_ms,"database":database,"catalogueCounts":{"movies":5000,"shows":5000,"episodes":5000},"profiles":{"alice":reloaded.store.profile("alice")?,"bob":reloaded.store.profile("bob")?,"cold":reloaded.store.profile("cold")?},"pages":pages,"diagnostics":diagnostics,"feedbackTitle":chosen.title,"modelComparison":comparison,"historicalHoldout":evaluation,"holdoutAfterObservingSession":contextual_holdout,"rawEventKinds":kinds});
    std::fs::write(
        dir.join("results.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    std::fs::write(
        repo.join(".tmp/recommendation-simulation/latest.txt"),
        dir.to_string_lossy().as_bytes(),
    )?;
    eprintln!(
        "Synthetic acceptance: {} checks, {} failed. Artifacts: {}",
        checks.len(),
        failed.len(),
        dir.display()
    );
    assert!(
        failed.is_empty(),
        "Expectation mismatches: {failed:?}. See results.json; do not weaken the oracle to hide failures."
    );
    Ok(())
}
