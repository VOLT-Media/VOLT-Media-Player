use super::*;
use crate::persistence::sql::runtime::{SqlExec, SqlTx};
use crate::recommendations::{
    learning,
    store::{decode, fetch_json},
};

impl RecommendationService {
    pub(super) fn process_event_batch(&self, limit: u64) -> Result<usize> {
        let cursor=self.store.read("SELECT value_json AS data_json FROM recommendation_state WHERE state_key = 'event_cursor'",vec![])?.first().map(decode::<u64>).transpose()?.unwrap_or_default();
        let rows=self.store.read("SELECT sequence,event_id,topic,occurred_at_ms,payload_json FROM event_log WHERE sequence > {} AND topic IN ('playback.started','playback.progress_reported','playback.seeked','playback.ended','personalization.user_item_data.updated','recommendations.interaction_recorded') ORDER BY sequence LIMIT {}",vec![number(cursor),number(limit)])?;
        let mut count = 0;
        for row in rows {
            let sequence = row.i64("sequence")?.max(0) as u64;
            let topic = row.text("topic")?;
            let payload: Value = serde_json::from_str(&row.text("payload_json")?)?;
            let event = if topic == INTERACTION_TOPIC {
                Some(serde_json::from_value(payload)?)
            } else {
                self.behavior_from_canonical(
                    &topic,
                    row.text("event_id")?,
                    row.i64("occurred_at_ms")?.max(0) as u64,
                    &payload,
                )?
            };
            if let Some(event) = event {
                self.apply_event(event.clone())?;
                if topic == "personalization.user_item_data.updated" {
                    let mut rating=event;
                    rating.event_id.push_str(":rating");rating.kind=EventKind::Rating;
                    self.apply_event(rating)?;
                }
            }
            self.store.transaction("advance_recommendation_cursor",move|tx| Box::pin(async move {
                tx.execute("INSERT INTO recommendation_state(state_key,value_json) VALUES ('event_cursor',{}) ON CONFLICT(state_key) DO UPDATE SET value_json=excluded.value_json",&[text(sequence)]).await?; Ok(())
            }))?;
            count += 1;
        }
        Ok(count)
    }
    fn behavior_from_canonical(
        &self,
        topic: &str,
        event_id: String,
        at: u64,
        payload: &Value,
    ) -> Result<Option<BehaviorEvent>> {
        let mut event = BehaviorEvent {
            event_id,
            user_id: String::new(),
            kind: EventKind::Open,
            item_ref: None,
            session_id: String::new(),
            occurred_at_ms: at,
            position_ms: 0,
            runtime_ms: None,
            paused: false,
            query: None,
            surface: None,
            position: None,
            request_id: None,
            device: None,
            rating: None,
            episode_ref: None,
            context_session_id: None,
        };
        if topic.starts_with("playback.") {
            let Some(session) = payload["playback_session_id"].as_str() else {
                return Ok(None);
            };
            let rows=self.store.read("SELECT user_id,item_kind,item_id,runtime_ms,device_id,auth_session_id FROM playback_sessions WHERE playback_session_id = {}",vec![text(session)])?;
            let Some(row) = rows.first() else {
                return Ok(None);
            };
            event.user_id = row.text("user_id")?;
            event.session_id = session.into();
            event.runtime_ms = row.opt_i64("runtime_ms")?.map(|v| v.max(0) as u64);
            event.device = Some(row.text("device_id")?);
            event.context_session_id = Some(row.text("auth_session_id")?);
            event.position_ms = payload["position_ms"]
                .as_u64()
                .or_else(|| payload["target_position_ms"].as_u64())
                .unwrap_or_default();
            event.paused = payload["is_paused"].as_bool().unwrap_or(false);
            event.kind = match topic {
                "playback.started" => EventKind::PlaybackStarted,
                "playback.seeked" => EventKind::PlaybackSeeked,
                "playback.ended" => EventKind::PlaybackStopped,
                _ => EventKind::PlaybackPosition,
            };
            let id = row.text("item_id")?;
            if row.text("item_kind")? == "episode" {
                let series = self.store.read(
                    "SELECT series_id FROM episodes WHERE episode_id = {}",
                    vec![text(&id)],
                )?;
                let Some(series) = series.first() else {
                    return Ok(None);
                };
                event.item_ref = Some(format!("series:{}", series.text("series_id")?));
                event.episode_ref = Some(format!("episode:{id}"));
            } else {
                event.item_ref = Some(format!("movie:{id}"));
            }
        } else {
            let Some(user) = payload["user_id"].as_str() else {
                return Ok(None);
            };
            event.user_id = user.into();
            event.session_id = "preference".into();
            event.item_ref = payload["item_ref"].as_str().map(str::to_owned);
            event.kind = if payload["is_favorite"].as_bool().unwrap_or(false) {
                EventKind::FavoriteAdded
            } else {
                EventKind::FavoriteRemoved
            };
            event.rating = payload["personal_rating"].as_f64();
        }
        Ok(Some(event))
    }
    pub(crate) fn apply_event(&self, event: BehaviorEvent) -> Result<()> {
        // Durable audit events can outlive an account. Deletion must not stall the global cursor.
        if self.store.read("SELECT user_id FROM users WHERE user_id={}",vec![text(&event.user_id)])?.is_empty() {return Ok(());}
        if let Some(item) = event.item_ref.as_deref() {
            if self.store.title(item)?.is_none() {
                self.index_catalog_batch(1, Some(item))?;
            }
        }
        let title = event
            .item_ref
            .as_deref()
            .map(|id| self.store.title(id))
            .transpose()?
            .flatten();
        let model = self.store.model(None)?;
        let request=event.request_id.as_deref().map(|id|self.store.read("SELECT data_json FROM recommendation_requests WHERE user_id = {} AND request_id = {}",vec![text(&event.user_id),text(id)])).transpose()?.map(|rows|rows.first().map(decode::<RecommendationPage>).transpose()).transpose()?.flatten();
        self.store.transaction("learn_recommendation_event",move|tx| {
            let event=event.clone();let title=title.clone();let model=model.clone();let request=request.clone();
            Box::pin(async move {
                tx.execute("INSERT INTO recommendation_events(user_id,event_id,occurred_at_ms,data_json,processed) VALUES ({},{},{},{},0) ON CONFLICT(user_id,event_id) DO NOTHING",&[text(&event.user_id),text(&event.event_id),number(event.occurred_at_ms),sql_json(&event)?]).await?;
                if tx.execute("UPDATE recommendation_events SET processed=1 WHERE user_id={} AND event_id={} AND processed=0",&[text(&event.user_id),text(&event.event_id)]).await?==0 { return Ok(()); }
                let mut profile:PreferenceProfile=fetch_json(tx,"SELECT data_json FROM recommendation_profiles WHERE user_id={}",&[text(&event.user_id)]).await?;
                let effective_at=event.occurred_at_ms.max(profile.updated_at_ms);
                learning::decay_profile(&mut profile,effective_at,&model);
                if let Some(title)=&title {
                    let mut history:TitleHistory=fetch_json(tx,"SELECT data_json FROM recommendation_history WHERE user_id={} AND item_ref={}",&[text(&event.user_id),text(&title.item_ref)]).await?;
                    if event.kind.is_playback() {
                        let mut watch:WatchEvidence=fetch_json(tx,"SELECT data_json FROM recommendation_watch WHERE user_id={} AND session_id={}",&[text(&event.user_id),text(&event.session_id)]).await?;
                        let was_completed=watch.completed; let was_stopped=watch.stopped;
                        if watch.last_at_ms==0 {
                            let watch_ref=event.episode_ref.as_deref().unwrap_or(&title.item_ref);
                            let mut resumed=false;
                            if event.kind==EventKind::PlaybackStarted && event.position_ms>5_000 {
                                let previous:WatchEvidence=fetch_json(tx,"SELECT data_json FROM recommendation_watch WHERE user_id={} AND item_ref={} AND updated_at_ms >= {} ORDER BY updated_at_ms DESC LIMIT 1",&[text(&event.user_id),text(watch_ref),number(event.occurred_at_ms.saturating_sub(30*DAY))]).await?;
                                if previous.last_at_ms>0 && !previous.completed && previous.last_position_ms.abs_diff(event.position_ms)<=90_000 {
                                    watch=previous;watch.last_at_ms=event.occurred_at_ms;watch.last_position_ms=event.position_ms;watch.stopped=false;watch.paused=false;resumed=true;
                                }
                            }
                            if !resumed {history.plays+=1;} watch.item_ref=watch_ref.into();
                            let attribution=SqlRuntime::fetch_optional(SqlExec::Tx(tx),"SELECT request_id FROM recommendation_outcomes WHERE user_id={} AND item_ref={} AND shown_at_ms >= {} AND shown_at_ms <= {} ORDER BY clicked DESC,shown_at_ms DESC LIMIT 1",&[text(&event.user_id),text(&title.item_ref),number(event.occurred_at_ms.saturating_sub(DAY)),number(event.occurred_at_ms)]).await?;
                            watch.request_id=attribution.map(|r|r.text("request_id")).transpose()?;
                            if event.episode_ref.is_some() {
                                let same=profile.last_series_ref.as_deref()==Some(&title.item_ref);
                                let gap=event.occurred_at_ms.saturating_sub(history.last_watched_at_ms);
                                profile.last_episode_gap_ms=Some(gap);
                                profile.consecutive_episodes=if same && gap<2*60*60*1000 {profile.consecutive_episodes+1} else {1};
                                if same && gap>7*DAY {profile.return_count+=1;}
                                profile.last_series_ref=Some(title.item_ref.clone());
                            }
                        }
                        let mut event=event.clone();
                        if event.kind==EventKind::PlaybackPosition && event.paused!=watch.paused {
                            event.kind=if event.paused {EventKind::PlaybackPaused} else {EventKind::PlaybackResumed};
                            tx.execute("UPDATE recommendation_events SET data_json={} WHERE user_id={} AND event_id={}",&[sql_json(&event)?,text(&event.user_id),text(&event.event_id)]).await?;
                        }
                        // Completing another episode is progression, not a rewatch of
                        // this episode. Capture its prior state before adding completion.
                        let rewatch=event.episode_ref.as_ref().map(|episode|history.completed_episodes.contains(episode)).unwrap_or(history.completions>0);
                        let strength=learning::update_watch(&mut watch,&event);
                        learning::learn(&mut profile,title,strength,&event,&model);
                        let fraction=watch.runtime_ms.filter(|r|*r>0).map(|r|watch.watched_ms as f64/r as f64).unwrap_or_default().clamp(0.0,1.0);
                        history.best_completion=history.best_completion.max(fraction);
                        if watch.completed && !was_completed {
                            history.completions+=1;profile.last_item_ref=Some(title.item_ref.clone());
                            if let Some(episode)=&event.episode_ref {if !history.completed_episodes.contains(episode) && history.completed_episodes.len()<1000 {history.completed_episodes.push(episode.clone());}}
                        }
                        if watch.stopped && !was_stopped && watch.watched_ms>=120_000 && fraction<0.2 {
                            history.abandoned+=1;
                            if history.abandoned>=3 {learning::learn(&mut profile,title,-0.08,&event,&model);}
                        }
                        if let Some(request_id)=&watch.request_id { update_outcome(tx,&event,&title.item_ref,request_id,Some(fraction),rewatch,history.plays==1).await?; }
                        history.last_watched_at_ms=history.last_watched_at_ms.max(event.occurred_at_ms);
                        tx.execute("INSERT INTO recommendation_watch(user_id,session_id,item_ref,data_json,updated_at_ms) VALUES ({},{},{},{},{}) ON CONFLICT(user_id,session_id) DO UPDATE SET data_json=excluded.data_json,updated_at_ms=excluded.updated_at_ms",&[text(&event.user_id),text(&event.session_id),text(&watch.item_ref),sql_json(&watch)?,number(event.occurred_at_ms)]).await?;
                    } else {
                        let strength=learning::interaction_strength(event.kind,&history,event.rating);
                        learning::learn(&mut profile,title,strength,&event,&model);
                        match event.kind {
                            EventKind::Open|EventKind::Click=>history.opens+=1,
                            EventKind::FavoriteAdded=>history.favorite=true,
                            EventKind::FavoriteRemoved=>history.favorite=false,
                            EventKind::Rating=>history.personal_rating=event.rating,
                            _=>{}
                        }
                        // A click proves exposure even if its impression arrives later over the network.
                        if matches!(event.kind,EventKind::Impression|EventKind::Click) {
                                if let Some(page)=&request { if let Some(item)=page.items.iter().find(|i|i.item_ref==title.item_ref) {
                                    let inserted=tx.execute("INSERT INTO recommendation_outcomes(user_id,request_id,item_ref,model_version,shown_at_ms,data_json) VALUES ({},{},{},{},{},{}) ON CONFLICT(user_id,request_id,item_ref) DO NOTHING",&[text(&event.user_id),text(&page.request_id),text(&title.item_ref),text(&page.model_version),number(event.occurred_at_ms),sql_json(&item.generators)?]).await?;
                                    if inserted>0 {
                                        history.impressions+=1;
                                        let mut metrics=load_metrics(tx,&event.user_id,&page.model_version,event.occurred_at_ms/DAY).await?;
                                        metrics.impressions+=1;
                                        for generator in &item.generators {metrics.generator_success.entry(generator.clone()).or_default().1+=1.0;}
                                        save_metrics(tx,&event.user_id,&page.model_version,event.occurred_at_ms/DAY,&metrics).await?;
                                    }
                                }}
                        }
                        if event.kind==EventKind::Click {if let Some(id)=&event.request_id {update_outcome(tx,&event,&title.item_ref,id,None,false,false).await?;}}
                    }
                    history.last_at_ms=history.last_at_ms.max(event.occurred_at_ms);
                    tx.execute("INSERT INTO recommendation_history(user_id,item_ref,data_json,last_at_ms) VALUES ({},{},{},{}) ON CONFLICT(user_id,item_ref) DO UPDATE SET data_json=excluded.data_json,last_at_ms=excluded.last_at_ms",&[text(&event.user_id),text(&title.item_ref),sql_json(&history)?,number(history.last_at_ms)]).await?;
                } else if matches!(event.kind,EventKind::Search|EventKind::Navigate) {
                    // Query terms affect current intent only; no invented cast/genre inference.
                    let mut intent=std::collections::BTreeMap::new();
                    for word in event.query.as_deref().unwrap_or_default().split_whitespace().take(8) {
                        let word=crate::recommendations::features::normalize(word);
                        if word.len()>=3 {*profile.recent.entry(format!("semantic:{word}")).or_default()+=0.08;profile.recent_evidence+=0.02;intent.insert(format!("semantic:{word}"),1.0);}
                    }
                    learning::trim(&mut profile.recent);
                    learning::learn_session(&mut profile,&event,&intent,0.08);
                }
                tx.execute("INSERT INTO recommendation_profiles(user_id,data_json,updated_at_ms) VALUES ({},{},{}) ON CONFLICT(user_id) DO UPDATE SET data_json=excluded.data_json,updated_at_ms=excluded.updated_at_ms",&[text(&event.user_id),sql_json(&profile)?,number(profile.updated_at_ms)]).await?;
                Ok(())
            })
        })
    }
    pub(super) fn expire_impressions(&self) -> Result<usize> {
        let now = TimestampMs::now().0;
        self.store.transaction("expire_recommendation_impressions",move|tx|Box::pin(async move {
            let rows=SqlRuntime::fetch_all(SqlExec::Tx(tx),"SELECT user_id,request_id,item_ref,model_version,shown_at_ms FROM recommendation_outcomes WHERE clicked=0 AND played=0 AND ignored=0 AND shown_at_ms < {} ORDER BY shown_at_ms LIMIT 512",&[number(now.saturating_sub(DAY))]).await?;
            let count=rows.len();
            for row in rows {
                let user=row.text("user_id")?;let item=row.text("item_ref")?;let model=row.text("model_version")?;let day=row.i64("shown_at_ms")?.max(0) as u64/DAY;
                tx.execute("UPDATE recommendation_outcomes SET ignored=1 WHERE user_id={} AND request_id={} AND item_ref={}",&[text(&user),text(row.text("request_id")?),text(&item)]).await?;
                let mut history:TitleHistory=fetch_json(tx,"SELECT data_json FROM recommendation_history WHERE user_id={} AND item_ref={}",&[text(&user),text(&item)]).await?;
                history.ignored+=1;
                tx.execute("UPDATE recommendation_history SET data_json={} WHERE user_id={} AND item_ref={}",&[sql_json(&history)?,text(&user),text(&item)]).await?;
                let mut metrics=load_metrics(tx,&user,&model,day).await?;metrics.ignored+=1;save_metrics(tx,&user,&model,day,&metrics).await?;
            }
            Ok(count)
        }))
    }
}
async fn load_metrics(tx: &mut SqlTx<'_>, user: &str, model: &str, day: u64) -> Result<Metrics> {
    fetch_json(tx,"SELECT data_json FROM recommendation_metrics WHERE user_id={} AND model_version={} AND day_number={}",&[text(user),text(model),number(day)]).await
}
async fn save_metrics(
    tx: &mut SqlTx<'_>,
    user: &str,
    model: &str,
    day: u64,
    metrics: &Metrics,
) -> Result<()> {
    tx.execute("INSERT INTO recommendation_metrics(user_id,model_version,day_number,data_json) VALUES ({},{},{},{}) ON CONFLICT(user_id,model_version,day_number) DO UPDATE SET data_json=excluded.data_json",&[text(user),text(model),number(day),sql_json(metrics)?]).await?;
    Ok(())
}
async fn update_outcome(
    tx: &mut SqlTx<'_>,
    event: &BehaviorEvent,
    item: &str,
    request: &str,
    fraction: Option<f64>,
    rewatch: bool,
    novel: bool,
) -> Result<()> {
    let row=SqlRuntime::fetch_optional(SqlExec::Tx(tx),"SELECT model_version,shown_at_ms,clicked,played,completed,watch_fraction,data_json FROM recommendation_outcomes WHERE user_id={} AND request_id={} AND item_ref={}",&[text(&event.user_id),text(request),text(item)]).await?;
    let Some(row) = row else {
        return Ok(());
    };
    let model = row.text("model_version")?;
    let day = row.i64("shown_at_ms")?.max(0) as u64 / DAY;
    let mut metrics = load_metrics(tx, &event.user_id, &model, day).await?;
    let mut clicked = row.i64("clicked")?;
    let mut played = row.i64("played")?;
    let mut completed = row.i64("completed")?;
    let old_fraction = row.opt_f64("watch_fraction")?.unwrap_or_default();
    let new_fraction = fraction
        .unwrap_or(old_fraction)
        .max(old_fraction)
        .clamp(0.0, 1.0);
    if event.kind == EventKind::Click && clicked == 0 {
        clicked = 1;
        metrics.clicks += 1;
    }
    if fraction.is_some() && played == 0 {
        played = 1;
        metrics.plays += 1;
        if novel {
            metrics.novel_plays += 1;
        }
    }
    if new_fraction >= 0.9 && completed == 0 {
        completed = 1;
        metrics.completions += 1;
        if rewatch {
            metrics.rewatches += 1;
        }
        let generators: Vec<String> = decode(&row)?;
        for generator in generators {
            metrics.generator_success.entry(generator).or_default().0 += 1.0;
        }
    }
    metrics.watch_fraction_sum += new_fraction - old_fraction;
    tx.execute("UPDATE recommendation_outcomes SET clicked={},played={},completed={},watch_fraction={} WHERE user_id={} AND request_id={} AND item_ref={}",&[SqlArg::I64(clicked),SqlArg::I64(played),SqlArg::I64(completed),SqlArg::F64(new_fraction),text(&event.user_id),text(request),text(item)]).await?;
    save_metrics(tx, &event.user_id, &model, day, &metrics).await
}
