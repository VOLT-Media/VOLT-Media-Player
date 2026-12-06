use super::{
    features, learning,
    model::*,
    ranking::{self, Candidate},
    service::RecommendationService,
    store::{RecommendationStore, text},
};
use crate::{
    config::AppConfig, event_bus::EventBus, persistence::sqlite::services::SqliteServices,
};
use anyhow::Result;
use serde_json::json;
use std::{collections::BTreeSet, sync::Arc};

fn title(id: &str, genre: &str) -> TitleFeatures {
    features::enrich(
        TitleFeatures {
            item_ref: format!("movie:{id}"),
            title: id.into(),
            kind: "movie".into(),
            library_id: "root".into(),
            available: true,
            year: Some(2020),
            runtime_ms: Some(6_000_000),
            ..Default::default()
        },
        &json!({"genres":[genre],"directors":[format!("{genre} director")],"keywords":[genre],"rating":8.0}),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn category_discovery_is_scoped_available_personalized_and_records_feedback() -> Result<()> {
    use super::{home::DiscoveryKind, store::json as sql_json};
    let s = fixture().await?;
    for n in 0..44 {
        let id = format!("category-{n:02}");
        seed(&s, &id, "drama")?;
        let mut t = features::enrich(TitleFeatures {
            item_ref: format!("movie:{id}"), title: id, kind: "movie".into(), library_id: "root".into(), available: true,
            ..Default::default()
        }, &json!({"genres":[if n == 43 {"Horror"} else {"Drama"}],"director":if n%2==0 {"North"} else {"South"},"rating":8.0}));
        t.is_anime = n >= 40;
        s.index_title(t)?;
    }
    let libraries = vec!["root".into()];
    let categories = s.discovery_categories("alice", &libraries, DiscoveryKind::Movies)?;
    assert_eq!(categories.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), vec!["drama"]);
    assert_eq!(s.discovery_categories("alice", &libraries, DiscoveryKind::Anime)?.len(), 3);
    assert!(s.discovery_categories("alice", &["private".into()], DiscoveryKind::All)?.is_empty());
    assert!(s.discovery_categories("alice", &[], DiscoveryKind::All)?.is_empty());
    assert!(s.discovery_category("alice", &libraries, DiscoveryKind::All, "drama' OR 1=1", RecommendationInput::default()).is_err());
    assert!(s.discovery_category("alice", &libraries, DiscoveryKind::Shows, "drama", RecommendationInput::default())?.items.is_empty());
    // The two accounts have the same category/library; only their server-stored
    // viewing preferences differ. A client must not sort these lists itself.
    let now = volt_model::common::time::TimestampMs::now().0;
    for (user, director) in [("alice", "North"), ("bob", "South")] {
        let exemplar = features::enrich(TitleFeatures::default(), &json!({"directors":[director]}));
        let mut profile = PreferenceProfile::default();
        for n in 0..20 { learning::learn(&mut profile, &exemplar, 2.0, &event("learn", EventKind::PlaybackCompleted, now+n, 0), &RankingModel::default()); }
        let user = user.to_owned();
        s.store.transaction("seed_category_taste", move |tx| { let user=user.clone(); let profile=profile.clone(); Box::pin(async move {
            tx.execute("INSERT INTO recommendation_profiles(user_id,data_json,updated_at_ms) VALUES ({},{},{})", &[text(user),sql_json(&profile)?,super::store::number(now)]).await?; Ok(())
        }) })?;
    }
    let a = s.discovery_category("alice", &libraries, DiscoveryKind::Movies, "drama", RecommendationInput::default())?;
    let b = s.discovery_category("bob", &libraries, DiscoveryKind::Movies, "drama", RecommendationInput::default())?;
    assert_eq!(a.items.len(), 24);
    assert_ne!(a.items[0].item_ref, b.items[0].item_ref);
    for (page, director) in [(&a, "north"), (&b, "south")] {
        let title=s.store.title(&page.items[0].item_ref)?.unwrap();
        assert!(title.features.contains_key(&format!("director:{director}")));
        assert!(page.items.iter().all(|i| i.signals.contains_key("longTerm") && i.generators.iter().any(|g|g.starts_with("category_"))));
        assert!(page.items.iter().all(|i| !s.store.title(&i.item_ref).unwrap().unwrap().is_anime));
    }
    let mut impression=event("category-impression",EventKind::Impression,0,0);
    impression.request_id=Some(a.request_id.clone()); impression.item_ref=Some(a.items[0].item_ref.clone()); impression.position=Some(0);
    assert_eq!(s.record_interactions("alice","session",vec![impression.clone()])?,1);
    impression.event_id="category-stolen-impression".into();
    assert!(s.record_interactions("bob","session",vec![impression]).is_err());
    s.store.transaction("remove_category_source",|tx| Box::pin(async move {tx.execute("UPDATE media_sources SET availability_status='missing' WHERE owner_id='category-43'", &[]).await?;Ok(())}))?;
    assert!(!s.discovery_categories("alice", &libraries, DiscoveryKind::All)?.iter().any(|c| c.id=="horror"));
    assert!(s.discovery_category("alice", &libraries, DiscoveryKind::All, "horror", RecommendationInput::default())?.items.is_empty());
    // Rehydrating changes the projection, rather than accumulating old genres.
    let mut changed = s.store.title("movie:category-00")?.unwrap();
    changed.features.clear(); changed=features::enrich(changed,&json!({"genres":["Western"]}));s.index_title(changed)?;
    assert!(s.discovery_categories("alice", &libraries, DiscoveryKind::Movies)?.iter().any(|c| c.id=="western"));
    assert!(s.discovery_category("alice", &libraries, DiscoveryKind::Movies, "drama", RecommendationInput::default())?.items.iter().all(|i|i.item_ref!="movie:category-00"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn category_discovery_rechecks_current_certificates_and_hides_unrated() -> Result<()> {
    use crate::{identity::profile::AgeGroup, library::content_filter::ContentFilter};
    use super::home::DiscoveryKind;
    let dir=tempfile::tempdir()?;
    let mut s=fixture().await?;s.config.database_path=dir.path().join("test.sqlite3");
    for (index,genre,rating) in [(1,"Comedy",Some("PG")),(2,"Horror",Some("18")),(3,"Western",None),(4,"History",Some("12"))] {
        let id=format!("age-{index}");seed(&s,&id,genre)?;
        let key=format!("{index:064x}");let folder=dir.path().join("artwork").join(&key);std::fs::create_dir_all(&folder)?;
        std::fs::write(folder.join("presentation.json"),serde_json::to_vec(&json!({"officialRating":rating}))?)?;
        let mut t=features::enrich(title(&id,genre),&json!({"officialRating":rating}));t.poster_url=Some(format!("/artwork/cache/{key}/poster.webp"));t.backdrop_url=Some(format!("/artwork/cache/{key}/background.webp"));s.index_title(t)?;
    }
    let libraries=vec!["root".into()];
    let restricted=|age|s.clone().with_content_filter(ContentFilter::new(age,&s.config));
    assert_eq!(restricted(AgeGroup::Adult).discovery_categories("alice",&libraries,DiscoveryKind::All)?.len(),4);
    assert_eq!(restricted(AgeGroup::Kid).discovery_categories("alice",&libraries,DiscoveryKind::All)?.iter().map(|c|c.id.as_str()).collect::<Vec<_>>(),vec!["comedy"]);
    assert_eq!(restricted(AgeGroup::YoungerTeen).discovery_categories("alice",&libraries,DiscoveryKind::All)?.len(),2);
    assert!(restricted(AgeGroup::Kid).discovery_category("alice",&libraries,DiscoveryKind::All,"horror",RecommendationInput::default())?.items.is_empty());
    // A changed certificate invalidates category artwork and results even
    // before background indexing catches up with the new local presentation.
    std::fs::write(dir.path().join("artwork").join(format!("{:064x}",1)).join("presentation.json"),br#"{"officialRating":"18"}"#)?;
    assert!(restricted(AgeGroup::Kid).discovery_categories("alice",&libraries,DiscoveryKind::All)?.is_empty());
    assert!(restricted(AgeGroup::Kid).discovery_category("alice",&libraries,DiscoveryKind::All,"comedy",RecommendationInput::default())?.items.is_empty());
    Ok(())
}
fn event(id: &str, kind: EventKind, at: u64, position: u64) -> BehaviorEvent {
    BehaviorEvent {
        event_id: id.into(),
        user_id: "alice".into(),
        kind,
        item_ref: Some("movie:a".into()),
        session_id: "session-a".into(),
        occurred_at_ms: at,
        position_ms: position,
        runtime_ms: Some(6_000_000),
        paused: false,
        query: None,
        surface: None,
        position: None,
        request_id: None,
        device: Some("web".into()),
        rating: None,
        episode_ref: None,
        context_session_id: None,
    }
}
fn candidates() -> Vec<Candidate> {
    [
        title("science", "science fiction"),
        title("romance", "romance"),
        title("horror", "horror"),
    ]
    .into_iter()
    .map(|title| Candidate {
        title,
        generators: BTreeSet::from(["quality".into()]),
        history: TitleHistory::default(),
    })
    .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn discovery_queries_enforce_scope_availability_pagination_and_issued_feedback() -> Result<()> {
    use super::home::DiscoveryKind;
    let s=fixture().await?;
    for n in 0..110 {
        let id=format!("discovery-{n:03}"); seed(&s,&id,if n%2==0 {"drama"} else {"comedy"})?;
        let mut t=title(&id,if n%2==0 {"drama"} else {"comedy"});t.is_anime=n<10;
        s.index_title(t)?;
    }
    let libraries=vec!["root".into()];
    let nav=s.discovery_navigation(&libraries)?;assert_eq!((nav.movies,nav.shows,nav.anime),(100,0,10));
    let first=s.discovery_catalog("alice",&libraries,DiscoveryKind::Movies,0)?;
    let second=s.discovery_catalog("alice",&libraries,DiscoveryKind::Movies,48)?;
    assert_eq!(first["page"]["items"].as_array().unwrap().len(),48);
    assert_eq!(first["hasMore"],true);assert_eq!(second["hasMore"],true);
    assert!(first["page"]["items"].as_array().unwrap().iter().all(|a|!second["page"]["items"].as_array().unwrap().iter().any(|b|a["itemRef"]==b["itemRef"])));
    assert_eq!(s.discovery_catalog("alice",&libraries,DiscoveryKind::Movies,96)?["page"]["items"].as_array().unwrap().len(),4);
    let page=s.discovery_home("alice",&libraries,DiscoveryKind::Movies,RecommendationInput::default())?;
    assert!(!page.shelves.is_empty());
    let issued=&page.shelves[0].page;
    let mut interaction=event("discovery-impression",EventKind::Impression,0,0);
    interaction.request_id=Some(issued.request_id.clone());interaction.position=Some(0);interaction.item_ref=Some(issued.items[0].item_ref.clone());
    assert_eq!(s.record_interactions("alice","auth",vec![interaction.clone()])?,1);
    interaction.event_id="discovery-stolen".into();assert!(s.record_interactions("bob","auth",vec![interaction]).is_err());
    s.store.transaction("remove_discovery_source",|tx|Box::pin(async move {tx.execute("UPDATE media_sources SET availability_status='missing' WHERE owner_id='discovery-010'",&[]).await?;Ok(())}))?;
    assert_eq!(s.discovery_navigation(&libraries)?.movies,99);
    assert!(s.discovery_home("alice",&libraries,DiscoveryKind::Movies,RecommendationInput::default())?.shelves.iter().flat_map(|s|&s.page.items).all(|i|i.item_ref!="movie:discovery-010"));
    assert!(s.discovery_home("alice",&["private".into()],DiscoveryKind::All,RecommendationInput::default())?.shelves.is_empty());
    assert_eq!(s.discovery_navigation(&[])?.movies,0);
    Ok(())
}
#[test]
fn metadata_is_optional_and_dimensions_are_normalized() {
    let sparse = features::enrich(TitleFeatures::default(), &json!({}));
    assert!(sparse.confidence < 0.3);
    let rich = features::enrich(
        title("a", "drama"),
        &json!({"genres":[" Science-Fiction ","Science Fiction"],"cast":[{"name":"Sigourney Weaver"}],"directors":["Ridley Scott"],"themes":["Isolation"],"collection":{"name":"Alien"},"language":"ENG","runtime_minutes":117,"embedding":[0.1,0.2]}),
    );
    assert_eq!(
        rich.features
            .keys()
            .filter(|k| k.starts_with("genre:science"))
            .count(),
        1
    );
    for key in [
        "cast:sigourney weaver",
        "director:ridley scott",
        "theme:isolation",
        "franchise:alien",
        "language:eng",
    ] {
        assert!(rich.features.contains_key(key), "{key}");
    }
    assert!(rich.confidence > sparse.confidence);
}

#[test]
fn matching_format_or_year_alone_is_not_a_story_relationship() {
    let a = features::enrich(
        TitleFeatures {
            kind: "movie".into(),
            year: Some(2020),
            runtime_ms: Some(6_000_000),
            ..Default::default()
        },
        &json!({"language":"en","officialRating":"PG"}),
    );
    assert_eq!(features::similarity(&a, &a), 0.0);
    assert_eq!(
        features::similarity(&title("a", "romance"), &title("b", "horror")),
        0.0
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn authoritative_playback_and_personalization_events_reach_the_profile() -> Result<()> {
    let s = fixture().await?;
    seed(&s, "a", "drama")?;
    let start = volt_model::common::time::TimestampMs::now().0 - DAY;
    s.store.transaction("seed_canonical_recommendation_events",move|tx|Box::pin(async move {
        tx.execute("INSERT INTO devices(device_id,client_device_id,name,platform,created_at_ms,updated_at_ms,last_seen_at_ms) VALUES ('device','test-device','Test','web',0,0,0)",&[]).await?;
        tx.execute("INSERT INTO sessions(session_id,user_id,device_id,authentication_method,created_at_ms,last_seen_at_ms) VALUES ('auth-session','alice','device','password',0,0)",&[]).await?;
        tx.execute("INSERT INTO playback_sessions(playback_session_id,auth_session_id,user_id,device_id,library_root_id,item_kind,item_id,media_source_id,mode,state,position_ms,runtime_ms,started_at_ms,updated_at_ms,last_heartbeat_at_ms) VALUES ('playback','auth-session','alice','device','root','movie','a','a','direct_play','playing',0,6000000,0,0,0)",&[]).await?;
        for i in 0..=190 {
            let topic=if i==0 {"playback.started"} else {"playback.progress_reported"};
            let e=crate::persistence::event_store::insert_event_log_row_tx(tx,topic.into(),None,json!({"playback_session_id":"playback","position_ms":i*30000,"is_paused":false})).await?;
            tx.execute("UPDATE event_log SET occurred_at_ms={} WHERE event_id={}",&[super::store::number(start+i*30000),text(e.id)]).await?;
        }
        crate::persistence::event_store::insert_event_log_row_tx(tx,"personalization.user_item_data.updated".into(),None,json!({"user_id":"alice","item_ref":"movie:a","is_favorite":true,"personal_rating":8.0})).await?;
        Ok(())
    }))?;
    s.maintain()?;
    let profile = s.store.profile("alice")?;
    assert!(profile.evidence > 1.0);
    assert!(profile.sessions.contains_key("auth-session"));
    let h:TitleHistory=super::store::decode(&s.store.read("SELECT data_json FROM recommendation_history WHERE user_id='alice' AND item_ref='movie:a'",vec![])?.remove(0))?;
    assert_eq!(h.completions, 1);
    assert!(h.favorite);
    assert_eq!(h.personal_rating, Some(8.0));
    Ok(())
}
#[test]
fn maliciously_large_metadata_is_bounded() {
    let words: Vec<_> = (0..10000).map(|i| format!("Person {i}")).collect();
    let t = features::enrich(
        TitleFeatures::default(),
        &json!({"cast":words,"keywords":words,"themes":words,"embedding":vec![0.0;2000]}),
    );
    assert!(t.features.len() <= MAX_FEATURES);
    assert!(t.embedding.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn different_episode_outcomes_do_not_count_as_rewatches() -> Result<()> {
    let s = fixture().await?;
    s.store.transaction("seed_episode_outcomes",|tx|Box::pin(async move {
        tx.execute("INSERT INTO series(series_id,library_root_id,title,metadata_complete,created_at_ms,updated_at_ms) VALUES ('serial','root','Serial',1,0,0)",&[]).await?;
        tx.execute("INSERT INTO seasons(season_id,series_id,season_number,title,created_at_ms,updated_at_ms) VALUES ('season','serial',1,'Season 1',0,0)",&[]).await?;
        for episode in 1..=2 {
            tx.execute("INSERT INTO episodes(episode_id,series_id,season_id,title,episode_number,runtime_ms,metadata_complete,created_at_ms,updated_at_ms) VALUES ({},'serial','season','Episode',{},3000000,1,0,0)",&[text(format!("ep{episode}")),super::store::number(episode)]).await?;
            tx.execute("INSERT INTO media_sources(media_source_id,library_root_id,owner_kind,owner_id,absolute_path,relative_path,display_name,file_size_bytes,modified_at_ms,availability_status,probe_status,audio_tracks_json,subtitle_tracks_json,created_at_ms,updated_at_ms,last_seen_at_ms) VALUES ({},'root','episode',{},{},{},'Episode',1,0,'available','ready','[]','[]',0,0,0)",&[text(format!("ep{episode}")),text(format!("ep{episode}")),text(format!("/fixture/ep{episode}")),text(format!("ep{episode}"))]).await?;
        }Ok(())
    }))?;
    let mut t = title("serial", "drama");
    t.kind = "series".into();
    t.item_ref = "series:serial".into();
    s.index_title(t)?;
    let now = volt_model::common::time::TimestampMs::now().0;
    for (round, episode) in [1, 2, 1].into_iter().enumerate() {
        let at = now + round as u64 * 3_000_000;
        let page = s.recommend("alice", &["root".into()], RecommendationInput::default())?;
        let mut shown = event(&format!("shown-{round}"), EventKind::Impression, at, 0);
        shown.item_ref = Some("series:serial".into());
        shown.request_id = Some(page.request_id);
        shown.position = Some(0);
        s.apply_event(shown)?;
        for i in 0..=95 {
            let mut e = event(
                &format!("ep-{round}-{i}"),
                if i == 0 {
                    EventKind::PlaybackStarted
                } else {
                    EventKind::PlaybackPosition
                },
                at + 100 + i * 30_000,
                i * 30_000,
            );
            e.item_ref = Some("series:serial".into());
            e.episode_ref = Some(format!("episode:ep{episode}"));
            e.session_id = format!("watch-{round}");
            e.runtime_ms = Some(3_000_000);
            s.apply_event(e)?;
        }
        assert_eq!(
            s.metrics("alice", MODEL_VERSION)?.rewatches,
            if round == 2 { 1 } else { 0 }
        );
    }
    let metrics = s.metrics("alice", MODEL_VERSION)?;
    assert_eq!(
        (metrics.plays, metrics.completions, metrics.rewatches),
        (3, 3, 1)
    );
    let page = s.recommend(
        "alice",
        &["root".into()],
        RecommendationInput {
            surface: Surface::FamiliarFavorites,
            ..Default::default()
        },
    )?;
    assert!(
        page.items[0]
            .reasons
            .iter()
            .any(|r| r.contains("several episodes"))
    );
    assert!(
        !page.items[0]
            .reasons
            .iter()
            .any(|r| r.contains("title you have finished more than once"))
    );
    Ok(())
}
#[test]
fn completion_is_stronger_than_four_minutes() {
    let mut watch = WatchEvidence::default();
    let mut early = 0.0;
    let mut total = 0.0;
    for i in 0..=196 {
        let delta = learning::update_watch(
            &mut watch,
            &event(
                &format!("{i}"),
                EventKind::PlaybackPosition,
                1000 + i * 30_000,
                i * 30_000,
            ),
        );
        total += delta;
        if i <= 8 {
            early += delta;
        }
    }
    assert!(watch.completed);
    assert!(total > early * 100.0);
    assert!((watch.watched_ms as f64 / 6_000_000.0 - 0.98).abs() < 0.001);
}
#[test]
fn seeking_to_credits_does_not_count_as_watching() {
    let mut w = WatchEvidence::default();
    learning::update_watch(&mut w, &event("1", EventKind::PlaybackStarted, 1000, 0));
    learning::update_watch(
        &mut w,
        &event("2", EventKind::PlaybackSeeked, 2000, 5_990_000),
    );
    learning::update_watch(
        &mut w,
        &event("3", EventKind::PlaybackStopped, 12_000, 6_000_000),
    );
    assert!(!w.completed);
    assert_eq!(w.watched_ms, 10_000);
}
#[test]
fn progress_jump_without_explicit_seek_is_rejected() {
    let mut w = WatchEvidence::default();
    learning::update_watch(&mut w, &event("1", EventKind::PlaybackStarted, 1000, 0));
    learning::update_watch(
        &mut w,
        &event("2", EventKind::PlaybackPosition, 2000, 5_990_000),
    );
    assert_eq!(w.watched_ms, 0);
}
#[test]
fn replayed_ranges_do_not_inflate_completion() {
    let mut w = WatchEvidence::default();
    for lap in 0..3 {
        learning::update_watch(
            &mut w,
            &event("seek", EventKind::PlaybackSeeked, 1000 + lap * 120000, 0),
        );
        for i in 1..=3 {
            learning::update_watch(
                &mut w,
                &event(
                    "p",
                    EventKind::PlaybackPosition,
                    1000 + lap * 120000 + i * 30000,
                    i * 30000,
                ),
            );
        }
    }
    assert_eq!(w.watched_ms, 90_000);
}
#[test]
fn pause_and_out_of_order_events_do_not_add_watch_time() {
    let mut w = WatchEvidence::default();
    let mut e = event("p", EventKind::PlaybackPaused, 1000, 0);
    e.paused = true;
    learning::update_watch(&mut w, &e);
    learning::update_watch(
        &mut w,
        &event("r", EventKind::PlaybackResumed, 100000, 99000),
    );
    assert_eq!(w.watched_ms, 0);
    learning::update_watch(
        &mut w,
        &event("old", EventKind::PlaybackPosition, 500, 20000),
    );
    assert_eq!(w.last_at_ms, 100000);
}
#[test]
fn unknown_runtime_does_not_fabricate_completion() {
    let mut w = WatchEvidence::default();
    let mut e = event("p", EventKind::PlaybackPosition, 1000, 1000);
    e.runtime_ms = None;
    learning::update_watch(&mut w, &e);
    assert!(!w.completed);
}
#[test]
fn users_with_same_library_receive_different_rankings() {
    let model = RankingModel::default();
    let now = 100 * DAY;
    let mut a = PreferenceProfile::default();
    let mut b = a.clone();
    for i in 0..12 {
        let e = event("p", EventKind::PlaybackCompleted, now + i, 0);
        learning::learn(&mut a, &title("s", "science fiction"), 2.0, &e, &model);
        learning::learn(&mut b, &title("r", "romance"), 2.0, &e, &model);
    }
    let c = candidates();
    let rank = |p| {
        ranking::rank(
            &c,
            p,
            &RecommendationInput::default(),
            None,
            &model,
            &Metrics::default(),
            now,
        )
    };
    assert_eq!(rank(&a)[0].item_ref, "movie:science");
    assert_eq!(rank(&b)[0].item_ref, "movie:romance");
}
#[test]
fn current_session_can_change_without_erasing_long_term_taste() {
    let model = RankingModel::default();
    let mut p = PreferenceProfile::default();
    let now = 400 * DAY;
    for i in 0..40 {
        learning::learn(
            &mut p,
            &title("anime", "anime"),
            2.0,
            &event("old", EventKind::PlaybackCompleted, now - 60 * DAY + i, 0),
            &model,
        );
    }
    for i in 0..3 {
        learning::learn(
            &mut p,
            &title("alien", "horror"),
            2.0,
            &event("new", EventKind::PlaybackCompleted, now + i, 0),
            &model,
        );
    }
    assert!(p.long_term["genre:anime"] > p.long_term["genre:horror"]);
    assert!(p.recent["genre:horror"] > *p.recent.get("genre:anime").unwrap_or(&0.0));
}

#[test]
fn something_different_can_escape_a_strong_recent_binge() {
    let model = RankingModel::default();
    let now = 400 * DAY;
    let mut p = PreferenceProfile::default();
    for i in 0..30 {
        learning::learn(
            &mut p,
            &title("anime", "anime"),
            2.0,
            &event("old", EventKind::PlaybackCompleted, now - 60 * DAY + i, 0),
            &model,
        );
    }
    for i in 0..4 {
        learning::learn(
            &mut p,
            &title("horror", "horror"),
            2.0,
            &event("new", EventKind::PlaybackCompleted, now + i, 0),
            &model,
        );
    }
    let choices: Vec<_> = ["anime", "horror", "mystery", "documentary"]
        .into_iter()
        .map(|g| Candidate {
            title: title(g, g),
            generators: BTreeSet::from(["library_discovery".into()]),
            history: TitleHistory::default(),
        })
        .collect();
    let result = ranking::rank(
        &choices,
        &p,
        &RecommendationInput {
            surface: Surface::SomethingDifferent,
            session_id: Some("session-a".into()),
            limit: Some(2),
            ..Default::default()
        },
        None,
        &model,
        &Metrics::default(),
        now + 4,
    );
    assert!(
        result
            .iter()
            .all(|r| !["movie:anime", "movie:horror"].contains(&r.item_ref.as_str()))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn episode_progression_and_series_return_remain_distinct_from_resuming() -> Result<()> {
    let s = fixture().await?;
    let mut t = title("serial", "drama");
    t.item_ref = "series:serial".into();
    t.kind = "series".into();
    s.index_title(t)?;
    let now = volt_model::common::time::TimestampMs::now().0;
    for (sequence, start) in [
        (1, now - 10 * DAY),
        (2, now - 10 * DAY + 6_000_000),
        (3, now - 3_000_000),
    ] {
        for i in 0..=95 {
            let mut e = event(
                &format!("episode-{sequence}-{i}"),
                if i == 0 {
                    EventKind::PlaybackStarted
                } else {
                    EventKind::PlaybackPosition
                },
                start + i * 30_000,
                i * 30_000,
            );
            e.item_ref = Some("series:serial".into());
            e.episode_ref = Some(format!("episode:{sequence}"));
            e.session_id = format!("playback-{sequence}");
            e.runtime_ms = Some(3_000_000);
            s.apply_event(e)?;
        }
        let p = s.store.profile("alice")?;
        if sequence == 2 {
            assert_eq!(p.consecutive_episodes, 2);
        }
    }
    let p = s.store.profile("alice")?;
    assert_eq!(p.return_count, 1);
    assert_eq!(p.consecutive_episodes, 1);
    let h:TitleHistory=super::store::decode(&s.store.read("SELECT data_json FROM recommendation_history WHERE user_id='alice' AND item_ref='series:serial'",vec![])?.remove(0))?;
    assert_eq!(h.completed_episodes.len(), 3);
    assert_eq!(h.plays, 3);
    assert_eq!(h.completions, 3);
    Ok(())
}
#[test]
fn one_abandonment_has_no_negative_genre_evidence() {
    let h = TitleHistory {
        abandoned: 1,
        ..Default::default()
    };
    assert_eq!(
        learning::interaction_strength(EventKind::PlaybackStopped, &h, None),
        0.0
    );
}
#[test]
fn confidence_grows_smoothly_and_preferences_decay() {
    let mut p = PreferenceProfile::default();
    let m = RankingModel::default();
    let e = event("a", EventKind::Open, DAY, 0);
    learning::learn(&mut p, &title("a", "drama"), 0.06, &e, &m);
    assert!(p.confidence() > 0.0 && p.confidence() < 0.1);
    let recent = p.recent["genre:drama"];
    let long = p.long_term["genre:drama"];
    learning::decay_profile(&mut p, DAY * 11, &m);
    assert!(p.recent["genre:drama"] < recent / 20.0);
    assert!(p.long_term["genre:drama"] > long * 0.95);
}
#[test]
fn unavailable_and_wrong_media_types_never_rank() {
    let mut c = candidates();
    c[0].title.available = false;
    c[1].title.kind = "series".into();
    let r = ranking::rank(
        &c,
        &PreferenceProfile::default(),
        &RecommendationInput {
            surface: Surface::Movies,
            ..Default::default()
        },
        None,
        &RankingModel::default(),
        &Metrics::default(),
        DAY,
    );
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].item_ref, "movie:horror");
}
#[test]
fn diversity_penalty_and_score_explanations_are_real() {
    let c = candidates();
    let r = ranking::rank(
        &c,
        &PreferenceProfile::default(),
        &RecommendationInput::default(),
        None,
        &RankingModel::default(),
        &Metrics::default(),
        DAY,
    );
    assert_eq!(r.len(), 3);
    for item in r {
        assert!((item.score - item.signals.values().sum::<f64>()).abs() < 0.000001);
        assert!(!item.reasons.is_empty());
        assert!(item.score.is_finite());
    }
}
#[test]
fn scoring_models_are_validated_and_comparable() {
    let mut m = RankingModel::default();
    assert!(m.validate().is_ok());
    m.quality = f64::NAN;
    assert!(m.validate().is_err());
    m.quality = -1.0;
    assert!(m.validate().is_err());
    let evaluation =
        ranking::evaluate(&["a".into(), "b".into()], &BTreeSet::from(["a".into()]), 10);
    assert_eq!(evaluation["precisionAtK"], 0.5);
    assert_eq!(evaluation["ndcgAtK"], 1.0);
}

async fn fixture() -> Result<RecommendationService> {
    let db = SqliteServices::new("sqlite::memory:").await?;
    let store = RecommendationStore::new(db.datastore());
    store.transaction("seed_recommendation_test",|tx|Box::pin(async move {
        for user in ["alice","bob"] {tx.execute("INSERT INTO users(user_id,username,display_name,role,created_at_ms,updated_at_ms) VALUES ({},{},{},'user',0,0)",&[text(user),text(user),text(user)]).await?;}
        tx.execute("INSERT INTO library_roots(library_root_id,name,path,created_at_ms) VALUES ('root','Library','/fictional-recommendation-test',0)",&[]).await?;Ok(())
    }))?;
    Ok(RecommendationService::new(
        store,
        AppConfig::default(),
        Arc::new(EventBus::default()),
    ))
}
#[tokio::test(flavor = "multi_thread")]
async fn resumed_viewing_carries_coverage_and_does_not_count_as_rewatch() -> Result<()> {
    let s = fixture().await?;
    seed(&s, "a", "drama")?;
    for i in 0..=100 {
        s.apply_event(event(
            &format!("first-{i}"),
            if i == 0 {
                EventKind::PlaybackStarted
            } else {
                EventKind::PlaybackPosition
            },
            1000 + i * 30000,
            i * 30000,
        ))?;
    }
    let mut start = event("resumed", EventKind::PlaybackStarted, 5_000_000, 3_000_000);
    start.session_id = "session-b".into();
    s.apply_event(start)?;
    for i in 1..=96 {
        let mut e = event(
            &format!("second-{i}"),
            EventKind::PlaybackPosition,
            5_000_000 + i * 30000,
            3_000_000 + i * 30000,
        );
        e.session_id = "session-b".into();
        s.apply_event(e)?;
    }
    let h:TitleHistory=super::store::decode(&s.store.read("SELECT data_json FROM recommendation_history WHERE user_id='alice' AND item_ref='movie:a'",vec![])?.remove(0))?;
    assert_eq!(h.completions, 1);
    assert_eq!(h.plays, 1);
    assert!(h.best_completion >= 0.97);
    Ok(())
}
#[tokio::test(flavor = "multi_thread")]
async fn canonical_events_are_replayed_once_and_checkpointed() -> Result<()> {
    let s = fixture().await?;
    seed(&s, "a", "drama")?;
    let mut e = event("open", EventKind::Open, DAY, 0);
    e.user_id = "spoofed".into();
    s.record_interactions("alice", "actual-session", vec![e])?;
    s.maintain()?;
    let before = s.store.profile("alice")?;
    assert!(before.evidence > 0.0);
    s.maintain()?;
    assert_eq!(before.evidence, s.store.profile("alice")?.evidence);
    Ok(())
}
#[tokio::test(flavor = "multi_thread")]
async fn request_storage_stays_bounded_under_repeated_refresh() -> Result<()> {
    let s = fixture().await?;
    for _ in 0..130 {
        s.recommend("alice", &[], RecommendationInput::default())?;
    }
    assert_eq!(
        s.store
            .read(
                "SELECT COUNT(*) AS n FROM recommendation_requests WHERE user_id='alice'",
                vec![]
            )?
            .remove(0)
            .i64("n")?,
        100
    );
    Ok(())
}
#[tokio::test(flavor = "multi_thread")]
async fn raw_event_retention_preserves_compacted_preferences() -> Result<()> {
    let s = fixture().await?;
    seed(&s, "a", "drama")?;
    s.apply_event(event("ancient", EventKind::FavoriteAdded, DAY, 0))?;
    let evidence = s.store.profile("alice")?.evidence;
    s.maintain()?;
    assert!(
        s.store
            .read(
                "SELECT data_json FROM recommendation_events WHERE event_id='ancient'",
                vec![]
            )?
            .is_empty()
    );
    assert_eq!(s.store.profile("alice")?.evidence, evidence);
    Ok(())
}
#[tokio::test(flavor = "multi_thread")]
async fn changed_features_replace_the_old_candidate_index() -> Result<()> {
    let s = fixture().await?;
    seed(&s, "a", "drama")?;
    s.index_title(title("a", "horror"))?;
    assert!(
        s.store
            .read(
                "SELECT item_ref FROM recommendation_features WHERE feature='genre:drama'",
                vec![]
            )?
            .is_empty()
    );
    assert_eq!(
        s.store
            .read(
                "SELECT item_ref FROM recommendation_features WHERE feature='genre:horror'",
                vec![]
            )?
            .len(),
        1
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn explicit_metadata_relationship_retrieves_a_title_outside_quality_fallbacks() -> Result<()>
{
    let s = fixture().await?;
    for n in 0..120 {
        seed(&s, &format!("{n:03}"), "horror")?;
    }
    seed(&s, "anchor", "documentary")?;
    let mut anchor = title("anchor", "documentary");
    anchor.related = vec!["movie:070".into()];
    s.index_title(anchor)?;
    let page = s.recommend(
        "alice",
        &["root".into()],
        RecommendationInput {
            surface: Surface::BecauseYouWatched,
            anchor_ref: Some("movie:anchor".into()),
            ..Default::default()
        },
    )?;
    let related = page
        .items
        .iter()
        .find(|r| r.item_ref == "movie:070")
        .expect("explicit relationship must participate in candidate retrieval");
    assert!(related.generators.contains(&"metadata_relationship".into()));
    Ok(())
}
#[tokio::test(flavor = "multi_thread")]
async fn recommendation_to_completion_updates_outcomes_and_generator_learning() -> Result<()> {
    let s = fixture().await?;
    seed(&s, "a", "drama")?;
    let now = volt_model::common::time::TimestampMs::now().0;
    let page = s.recommend("alice", &["root".into()], RecommendationInput::default())?;
    let mut e = event("impression", EventKind::Impression, now, 0);
    e.request_id = Some(page.request_id);
    e.position = Some(0);
    s.apply_event(e.clone())?;
    e.kind = EventKind::Click;
    e.event_id = "click".into();
    s.apply_event(e)?;
    for i in 0..=190 {
        s.apply_event(event(
            &format!("watch-{i}"),
            if i == 0 {
                EventKind::PlaybackStarted
            } else {
                EventKind::PlaybackPosition
            },
            now + 1000 + i * 30000,
            i * 30000,
        ))?;
    }
    let m = s.metrics("alice", MODEL_VERSION)?;
    assert_eq!(
        (m.impressions, m.clicks, m.plays, m.completions),
        (1, 1, 1, 1)
    );
    assert!(m.watch_fraction_sum >= 0.95);
    assert!(m.generator_success.values().any(|v| v.0 == 1.0));
    Ok(())
}
#[tokio::test(flavor = "multi_thread")]
async fn concurrent_retries_have_one_learning_effect() -> Result<()> {
    let s = fixture().await?;
    seed(&s, "a", "drama")?;
    let mut tasks = Vec::new();
    for _ in 0..20 {
        let s = s.clone();
        tasks.push(tokio::task::spawn_blocking(move || {
            s.apply_event(event("retry", EventKind::FavoriteAdded, DAY, 0))
        }));
    }
    for task in tasks {
        task.await??;
    }
    assert_eq!(
        s.store
            .read("SELECT COUNT(*) AS n FROM recommendation_events", vec![])?
            .remove(0)
            .i64("n")?,
        1
    );
    assert!(s.store.profile("alice")?.evidence <= 0.8);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "explicit 50,000-title scale benchmark"]
async fn scale_50000_titles_bounded_candidates_and_latency() -> Result<()> {
    let s = fixture().await?;
    let template = serde_json::to_string(&title("SCALE_ID", "drama"))?;
    s.store.transaction("seed_large_recommendation_catalogue",move|tx| {let template=template.clone();Box::pin(async move {
        tx.execute("WITH RECURSIVE ids(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM ids WHERE n<50000) INSERT INTO movies(movie_id,library_root_id,title,metadata_complete,created_at_ms,updated_at_ms) SELECT CAST(n AS TEXT),'root','Scale '||CAST(n AS TEXT),1,n,0 FROM ids",&[]).await?;
        tx.execute("INSERT INTO media_sources(media_source_id,library_root_id,owner_kind,owner_id,absolute_path,relative_path,display_name,file_size_bytes,modified_at_ms,availability_status,probe_status,audio_tracks_json,subtitle_tracks_json,created_at_ms,updated_at_ms,last_seen_at_ms) SELECT movie_id,'root','movie',movie_id,'/scale/'||movie_id,movie_id,title,1,0,'available','ready','[]','[]',0,0,0 FROM movies",&[]).await?;
        tx.execute("INSERT INTO recommendation_titles(item_ref,library_id,kind,source_updated_at_ms,added_at_ms,quality,data_json) SELECT 'movie:'||movie_id,'root','movie',0,created_at_ms,0.8,replace({},'SCALE_ID',movie_id) FROM movies",&[text(template)]).await?;
        tx.execute("INSERT INTO recommendation_features(feature,item_ref,weight) SELECT 'genre:drama',item_ref,1.0 FROM recommendation_titles",&[]).await?;Ok(())
    })})?;
    let mut timings = Vec::new();
    for _ in 0..30 {
        let start = std::time::Instant::now();
        let page = s.recommend("alice", &["root".into()], RecommendationInput::default())?;
        timings.push(start.elapsed().as_millis());
        assert!(page.candidate_count <= MAX_CANDIDATES);
        assert_eq!(page.items.len(), 18);
    }
    timings.sort();
    eprintln!(
        "50000 titles: p50={}ms p95={}ms max={}ms",
        timings[15], timings[28], timings[29]
    );
    assert!(
        timings[28] < 1000,
        "recommendation p95 exceeded one second: {timings:?}"
    );
    let mut interest = event(
        "scale-interest",
        EventKind::FavoriteAdded,
        volt_model::common::time::TimestampMs::now().0,
        0,
    );
    interest.item_ref = Some("movie:1".into());
    s.apply_event(interest)?;
    let mut personal = Vec::new();
    for _ in 0..10 {
        let start = std::time::Instant::now();
        let page = s.recommend("alice", &["root".into()], RecommendationInput::default())?;
        personal.push(start.elapsed().as_millis());
        assert!(page.candidate_count <= MAX_CANDIDATES);
    }
    personal.sort();
    eprintln!(
        "50000 titles personalised: p50={}ms max={}ms",
        personal[5], personal[9]
    );
    assert!(
        personal[9] < 1500,
        "personalised ranking exceeded budget: {personal:?}"
    );
    Ok(())
}
fn seed(service: &RecommendationService, id: &str, genre: &str) -> Result<()> {
    let value = title(id, genre);
    let id = id.to_string();
    service.store.transaction("seed_recommendation_title",move|tx| {let id=id.clone();Box::pin(async move {
        tx.execute("INSERT INTO movies(movie_id,library_root_id,title,metadata_complete,created_at_ms,updated_at_ms) VALUES ({},'root',{},1,0,0)",&[text(&id),text(&id)]).await?;
        tx.execute("INSERT INTO media_sources(media_source_id,library_root_id,owner_kind,owner_id,absolute_path,relative_path,display_name,file_size_bytes,modified_at_ms,availability_status,probe_status,audio_tracks_json,subtitle_tracks_json,created_at_ms,updated_at_ms,last_seen_at_ms) VALUES ({},'root','movie',{},{},{},{},1,0,'available','ready','[]','[]',0,0,0)",&[text(&id),text(&id),text(format!("/test/{id}")),text(&id),text(&id)]).await?;Ok(())
    })})?;
    service.index_title(value)
}

#[test]
fn session_intent_is_separate_bounded_and_changes_ranking() {
    let now = 100 * DAY;
    let model = RankingModel::default();
    let mut p = PreferenceProfile::default();
    for i in 0..20 {
        let mut e = event("session", EventKind::Open, now + i, 0);
        e.context_session_id = Some(format!("session-{i}"));
        learning::learn(&mut p, &title("horror", "horror"), 1.0, &e, &model);
    }
    assert_eq!(p.sessions.len(), 8);
    assert!(!p.sessions.contains_key("session-0"));
    let a = ranking::rank(
        &candidates(),
        &p,
        &RecommendationInput {
            session_id: Some("session-19".into()),
            ..Default::default()
        },
        None,
        &model,
        &Metrics::default(),
        now + 20,
    );
    let b = ranking::rank(
        &candidates(),
        &p,
        &RecommendationInput {
            session_id: Some("unseen".into()),
            ..Default::default()
        },
        None,
        &model,
        &Metrics::default(),
        now + 20,
    );
    assert!(
        a.iter()
            .find(|r| r.item_ref == "movie:horror")
            .unwrap()
            .signals["sessionIntent"]
            > 0.0
    );
    assert_eq!(b[0].signals["sessionIntent"], 0.0);
}

#[test]
fn failed_generator_outcomes_reduce_rank_instead_of_being_clamped_away() {
    let mut metrics = Metrics::default();
    metrics
        .generator_success
        .insert("quality".into(), (0.0, 100.0));
    let result = ranking::rank(
        &candidates(),
        &PreferenceProfile::default(),
        &RecommendationInput::default(),
        None,
        &RankingModel::default(),
        &metrics,
        DAY,
    );
    assert!(result.iter().all(|r| r.signals["outcomeCalibration"] < 0.0));
}

#[tokio::test(flavor = "multi_thread")]
async fn click_before_impression_is_attributed_once() -> Result<()> {
    let s = fixture().await?;
    seed(&s, "a", "drama")?;
    let page = s.recommend("alice", &["root".into()], RecommendationInput::default())?;
    let mut e = event(
        "early-click",
        EventKind::Click,
        volt_model::common::time::TimestampMs::now().0,
        0,
    );
    e.request_id = Some(page.request_id);
    e.position = Some(0);
    s.apply_event(e.clone())?;
    e.kind = EventKind::Impression;
    e.event_id = "late-impression".into();
    s.apply_event(e)?;
    let metrics = s.metrics("alice", MODEL_VERSION)?;
    assert_eq!((metrics.clicks, metrics.impressions), (1, 1));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn offline_holdout_is_measurable_and_does_not_change_live_profiles() -> Result<()> {
    let s = fixture().await?;
    seed(&s, "a", "drama")?;
    let now = volt_model::common::time::TimestampMs::now().0;
    let start = now - DAY;
    let cutoff = start - 1000;
    for i in 0..=190 {
        s.apply_event(event(
            &format!("watch-{i}"),
            if i == 0 {
                EventKind::PlaybackStarted
            } else {
                EventKind::PlaybackPosition
            },
            start + i * 30000,
            i * 30000,
        ))?;
    }
    let before = serde_json::to_value(s.store.profile("alice")?)?;
    let result = s.evaluate_history(
        "alice",
        &["root".into()],
        cutoff,
        vec![MODEL_VERSION.into()],
    )?;
    assert_eq!(result["results"][0]["relevantHeldOutTitles"], 1);
    assert_eq!(result["results"][0]["trainingConfidence"], 0.0);
    assert_eq!(result["results"][0]["metrics"]["precisionAtK"], 1.0);
    assert_eq!(serde_json::to_value(s.store.profile("alice")?)?, before);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn offline_context_comes_from_training_not_future_activity() -> Result<()> {
    let s = fixture().await?;
    seed(&s, "a", "drama")?;
    let now = volt_model::common::time::TimestampMs::now().0;
    let mut past = event("past-context", EventKind::Open, now - DAY, 0);
    past.context_session_id = Some("training-session".into());
    past.device = Some("training-tv".into());
    s.apply_event(past)?;
    let mut future = event("future-context", EventKind::Open, now - 1000, 0);
    future.context_session_id = Some("future-session".into());
    future.device = Some("future-phone".into());
    s.apply_event(future)?;
    let report = s.evaluate_history(
        "alice",
        &["root".into()],
        now - 60_000,
        vec![MODEL_VERSION.into()],
    )?;
    assert_eq!(
        report["results"][0]["trainingContext"]["sessionId"],
        "training-session"
    );
    assert_eq!(
        report["results"][0]["trainingContext"]["device"],
        "training-tv"
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn active_scoring_version_persists_and_baseline_can_be_restored() -> Result<()> {
    let s = fixture().await?;
    let model = RankingModel {
        version: "measured-v2".into(),
        quality: 0.4,
        ..Default::default()
    };
    s.register_model(model)?;
    s.activate_model("measured-v2")?;
    assert_eq!(s.store.model(None)?.version, "measured-v2");
    let restarted = RecommendationService::new(
        s.store.clone(),
        AppConfig::default(),
        Arc::new(EventBus::default()),
    );
    assert_eq!(
        restarted
            .recommend("alice", &[], RecommendationInput::default())?
            .model_version,
        "measured-v2"
    );
    s.activate_model(MODEL_VERSION)?;
    assert_eq!(s.store.model(None)?.version, MODEL_VERSION);
    assert!(s.activate_model("unknown").is_err());
    Ok(())
}
#[tokio::test(flavor = "multi_thread")]
async fn persistence_deduplication_and_user_isolation() -> Result<()> {
    let s = fixture().await?;
    seed(&s, "a", "drama")?;
    let e = event("same", EventKind::FavoriteAdded, DAY, 0);
    s.apply_event(e.clone())?;
    let first = s.store.profile("alice")?;
    s.apply_event(e)?;
    assert_eq!(first.evidence, s.store.profile("alice")?.evidence);
    assert_eq!(s.store.profile("bob")?.evidence, 0.0);
    let restarted = RecommendationService::new(
        s.store.clone(),
        AppConfig::default(),
        Arc::new(EventBus::default()),
    );
    assert_eq!(restarted.store.profile("alice")?.evidence, first.evidence);
    Ok(())
}
#[tokio::test(flavor = "multi_thread")]
async fn query_scopes_and_live_availability_filter_candidates() -> Result<()> {
    let s = fixture().await?;
    seed(&s, "a", "drama")?;
    seed(&s, "b", "horror")?;
    let input = RecommendationInput::default();
    assert!(s.recommend("alice", &[], input.clone())?.items.is_empty());
    assert_eq!(
        s.recommend("alice", &["root".into()], input.clone())?
            .items
            .len(),
        2
    );
    s.store.transaction("remove_media_for_test", |tx| {
        Box::pin(async move {
            tx.execute(
                "UPDATE media_sources SET availability_status='unavailable' WHERE owner_id='a'",
                &[],
            )
            .await?;
            Ok(())
        })
    })?;
    let page = s.recommend("alice", &["root".into()], input)?;
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].item_ref, "movie:b");
    Ok(())
}
#[tokio::test(flavor = "multi_thread")]
async fn fake_or_cross_user_impressions_are_rejected() -> Result<()> {
    let s = fixture().await?;
    seed(&s, "a", "drama")?;
    let page = s.recommend("alice", &["root".into()], RecommendationInput::default())?;
    let mut e = event("impression", EventKind::Impression, DAY, 0);
    e.request_id = Some(page.request_id);
    e.position = Some(0);
    assert!(
        s.record_interactions("bob", "session", vec![e.clone()])
            .is_err()
    );
    e.position = Some(49);
    assert!(
        s.record_interactions("alice", "session", vec![e.clone()])
            .is_err()
    );
    e.position = Some(0);
    assert_eq!(
        s.record_interactions("alice", "session", vec![e.clone()])?,
        1
    );
    assert_eq!(s.record_interactions("alice", "session", vec![e])?, 0);
    Ok(())
}
#[tokio::test(flavor = "multi_thread")]
async fn clients_cannot_forge_watch_completion() -> Result<()> {
    let s = fixture().await?;
    assert!(
        s.record_interactions(
            "alice",
            "s",
            vec![event("fake", EventKind::PlaybackCompleted, DAY, 6_000_000)]
        )
        .is_err()
    );
    Ok(())
}
#[tokio::test(flavor = "multi_thread")]
async fn feedback_counts_only_actual_impressions_once() -> Result<()> {
    let s = fixture().await?;
    seed(&s, "a", "drama")?;
    let page = s.recommend("alice", &["root".into()], RecommendationInput::default())?;
    assert_eq!(s.metrics("alice", MODEL_VERSION)?.impressions, 0);
    let mut e = event(
        "shown",
        EventKind::Impression,
        volt_model::common::time::TimestampMs::now().0,
        0,
    );
    e.request_id = Some(page.request_id);
    e.position = Some(0);
    s.apply_event(e.clone())?;
    e.event_id = "duplicate-view".into();
    s.apply_event(e.clone())?;
    e.kind = EventKind::Click;
    e.event_id = "clicked".into();
    s.apply_event(e)?;
    let m = s.metrics("alice", MODEL_VERSION)?;
    assert_eq!(m.impressions, 1);
    assert_eq!(m.clicks, 1);
    Ok(())
}
#[tokio::test(flavor = "multi_thread")]
async fn version_comparison_does_not_change_preference_data() -> Result<()> {
    let s = fixture().await?;
    seed(&s, "a", "drama")?;
    let mut model = RankingModel::default();
    model.version = "experimental-v2".into();
    model.quality = 0.4;
    s.register_model(model)?;
    let before = serde_json::to_value(s.store.profile("alice")?)?;
    let result = s.compare("alice", &["root".into()], MODEL_VERSION, "experimental-v2")?;
    assert_eq!(result["right"]["modelVersion"], "experimental-v2");
    assert_eq!(serde_json::to_value(s.store.profile("alice")?)?, before);
    Ok(())
}
