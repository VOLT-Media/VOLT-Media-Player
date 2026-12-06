use super::*;
use crate::recommendations::{learning, ranking, store::decode};
use std::collections::{BTreeMap, BTreeSet};

impl RecommendationService {
    /// Chronological replay: held-out outcomes never enter the training profile or history.
    /// Metadata/availability use the current local catalogue, explicitly reported below.
    pub fn evaluate_history(
        &self,
        user: &str,
        libraries: &[String],
        cutoff: u64,
        versions: Vec<String>,
    ) -> Result<Value> {
        let now = TimestampMs::now().0;
        ensure!(
            cutoff > now.saturating_sub(89 * DAY) && cutoff < now,
            "evaluation cutoff must fall within retained history"
        );
        ensure!(
            !versions.is_empty() && versions.len() <= 5,
            "compare one to five scoring versions"
        );
        let events=self.store.read("SELECT data_json FROM recommendation_events WHERE user_id={} ORDER BY occurred_at_ms,event_id LIMIT 20000",vec![text(user)])?.iter().map(decode::<BehaviorEvent>).collect::<Result<Vec<_>>>()?;
        let mut titles = BTreeMap::<String, TitleFeatures>::new();
        for event in &events {
            if let Some(item) = &event.item_ref {
                if !titles.contains_key(item) {
                    if let Some(title) = self
                        .store
                        .title(item)?
                        .filter(|t| libraries.contains(&t.library_id))
                    {
                        titles.insert(item.clone(), title);
                    }
                }
            }
        }
        let mut reports = Vec::new();
        for version in versions {
            let model = self.store.model(Some(&version))?;
            let mut profile = PreferenceProfile::default();
            let mut watches = BTreeMap::<String, WatchEvidence>::new();
            let mut history = BTreeMap::<String, TitleHistory>::new();
            let mut relevant = BTreeSet::new();
            let mut training_device = None;
            for event in &events {
                let Some(title) = event.item_ref.as_ref().and_then(|id| titles.get(id)) else {
                    continue;
                };
                let training = event.occurred_at_ms <= cutoff;
                let mut held_out_history = TitleHistory::default();
                let h = if training {
                    history.entry(title.item_ref.clone()).or_default()
                } else {
                    &mut held_out_history
                };
                let strength = if event.kind.is_playback() {
                    let watch = watches.entry(event.session_id.clone()).or_default();
                    let completed = watch.completed;
                    let strength = learning::update_watch(watch, event);
                    if !completed && watch.completed {
                        if training {
                            h.completions += 1;
                            h.best_completion = 0.9;
                        } else {
                            relevant.insert(title.item_ref.clone());
                        }
                    }
                    strength
                } else {
                    learning::interaction_strength(event.kind, h, event.rating)
                };
                if training {
                    if event.device.is_some() {
                        training_device = event.device.clone();
                    }
                    learning::learn(&mut profile, title, strength, event, &model);
                    match event.kind {
                        EventKind::Open | EventKind::Click => h.opens += 1,
                        EventKind::FavoriteAdded => h.favorite = true,
                        EventKind::FavoriteRemoved => h.favorite = false,
                        EventKind::Rating => h.personal_rating = event.rating,
                        EventKind::PlaybackStarted => h.plays += 1,
                        _ => {}
                    }
                    if event.kind.is_playback() {
                        h.last_watched_at_ms = event.occurred_at_ms;
                    }
                    h.last_at_ms = event.occurred_at_ms;
                }
            }
            learning::decay_profile(&mut profile, cutoff, &model);
            // Avoid reading present-day user history as a ranking or generation signal.
            let mut candidates = self.candidates(
                "__offline_evaluation__",
                libraries,
                &profile,
                None,
                Surface::ForYou,
            )?;
            candidates.retain(|c| c.title.added_at_ms <= cutoff);
            for candidate in &mut candidates {
                candidate.history = history
                    .get(&candidate.title.item_ref)
                    .cloned()
                    .unwrap_or_default();
            }
            // Live queries carry the authenticated session/device. Replay only context
            // observed before the cutoff instead of silently evaluating a context-free row.
            let query = RecommendationInput {
                session_id: (!profile.last_session_id.is_empty())
                    .then(|| profile.last_session_id.clone()),
                device: training_device,
                ..Default::default()
            };
            let ranking = ranking::rank(
                &candidates,
                &profile,
                &query,
                None,
                &model,
                &Metrics::default(),
                cutoff,
            );
            let ids: Vec<_> = ranking.iter().map(|r| r.item_ref.clone()).collect();
            reports.push(json!({"modelVersion":version,"relevantHeldOutTitles":relevant.len(),"rankedItems":ids,"metrics":ranking::evaluate(&ids,&relevant,candidates.len()),"trainingConfidence":profile.confidence(),"trainingContext":query}));
        }
        Ok(
            json!({"cutoffAtMs":cutoff,"eventCount":events.len(),"results":reports,"protocol":"chronological behavior holdout; current catalogue metadata and availability; no held-out outcomes in training","preferenceDataUnchanged":true}),
        )
    }
}
