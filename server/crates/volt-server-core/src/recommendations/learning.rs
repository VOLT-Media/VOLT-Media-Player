use super::model::*;
use std::collections::BTreeMap;

fn decay(values: &mut BTreeMap<String, f64>, factor: f64) {
    values.retain(|_, value| {
        *value *= factor;
        value.abs() > 0.0001
    });
}
pub(super) fn trim(values: &mut BTreeMap<String, f64>) {
    if values.len() > MAX_PROFILE_FEATURES {
        let mut ranked: Vec<_> = values.iter().map(|(k, v)| (k.clone(), v.abs())).collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        let keep: std::collections::BTreeSet<_> = ranked
            .into_iter()
            .take(MAX_PROFILE_FEATURES)
            .map(|v| v.0)
            .collect();
        values.retain(|key, _| keep.contains(key));
    }
}
pub fn decay_profile(profile: &mut PreferenceProfile, now: u64, model: &RankingModel) {
    let now = now.max(profile.updated_at_ms);
    let days = now.saturating_sub(profile.updated_at_ms) as f64 / DAY as f64;
    let long = 2f64.powf(-days / model.long_half_life_days);
    let recent = 2f64.powf(-days / model.recent_half_life_days);
    decay(&mut profile.long_term, long);
    decay(&mut profile.recent, recent);
    for values in profile.context.values_mut() {
        decay(values, long);
    }
    profile.evidence *= long;
    profile.recent_evidence *= recent;
    profile.updated_at_ms = now;
    profile.version = model.version.clone();
}
pub fn learn_session(
    profile: &mut PreferenceProfile,
    event: &BehaviorEvent,
    features: &BTreeMap<String, f64>,
    strength: f64,
) {
    let key = event
        .context_session_id
        .as_deref()
        .unwrap_or(&event.session_id);
    if key.is_empty() || key == "preference" {
        return;
    }
    if !profile.sessions.contains_key(key) && profile.sessions.len() >= 8 {
        if let Some(old) = profile
            .sessions
            .iter()
            .min_by_key(|(_, v)| v.updated_at_ms)
            .map(|(k, _)| k.clone())
        {
            profile.sessions.remove(&old);
        }
    }
    let session = profile.sessions.entry(key.into()).or_default();
    let elapsed = event.occurred_at_ms.saturating_sub(session.updated_at_ms) as f64 / 3_600_000.0;
    let factor = 2f64.powf(-elapsed / 2.0);
    decay(&mut session.features, factor);
    session.evidence *= factor;
    for (key, value) in features {
        *session.features.entry(key.clone()).or_default() += value * strength;
    }
    session.evidence += strength.max(0.0);
    session.updated_at_ms = session.updated_at_ms.max(event.occurred_at_ms);
    trim(&mut session.features);
    profile.last_session_id = key.into();
}
pub fn context_keys(at: u64, device: Option<&str>) -> Vec<String> {
    let mut keys = vec![
        format!("utc_hour:{}", (at / 3_600_000) % 24 / 4),
        format!("weekday:{}", (at / DAY + 3) % 7),
    ];
    if let Some(device) = device.filter(|d| !d.is_empty()) {
        keys.push(format!(
            "device:{}",
            device.chars().take(40).collect::<String>()
        ));
    }
    keys
}
pub fn learn(
    profile: &mut PreferenceProfile,
    title: &TitleFeatures,
    strength: f64,
    event: &BehaviorEvent,
    model: &RankingModel,
) {
    decay_profile(profile, event.occurred_at_ms, model);
    if !strength.is_finite() || strength.abs() < 0.00001 {
        return;
    }
    let strength = strength.clamp(-0.15, 3.0) * title.confidence.max(0.2);
    for (feature, value) in &title.features {
        *profile.long_term.entry(feature.clone()).or_default() += value * strength;
        *profile.recent.entry(feature.clone()).or_default() += value * strength;
        for key in context_keys(event.occurred_at_ms, event.device.as_deref()) {
            if profile.context.len() < 24 || profile.context.contains_key(&key) {
                *profile
                    .context
                    .entry(key)
                    .or_default()
                    .entry(feature.clone())
                    .or_default() += value * strength;
            }
        }
    }
    profile.evidence += strength.max(0.0);
    profile.recent_evidence += strength.max(0.0);
    trim(&mut profile.long_term);
    trim(&mut profile.recent);
    for values in profile.context.values_mut() {
        trim(values);
    }
    learn_session(profile, event, &title.features, strength);
}

/// Credit only contiguous forward playback consistent with elapsed time, never seek distance.
pub fn update_watch(watch: &mut WatchEvidence, event: &BehaviorEvent) -> f64 {
    if event.occurred_at_ms < watch.last_at_ms {
        return 0.0;
    }
    if let Some(runtime) = event
        .runtime_ms
        .filter(|n| *n > 0 && *n < 24 * 60 * 60 * 1000)
    {
        watch.runtime_ms = Some(runtime);
    }
    let elapsed = event.occurred_at_ms.saturating_sub(watch.last_at_ms);
    let delta = event.position_ms.saturating_sub(watch.last_position_ms);
    let is_seek = event.kind == EventKind::PlaybackSeeked;
    if watch.last_at_ms > 0
        && !watch.paused
        && !is_seek
        && event.position_ms >= watch.last_position_ms
        && delta <= elapsed.saturating_mul(2).saturating_add(3_000)
        && elapsed <= 120_000
    {
        if let Some(runtime) = watch.runtime_ms {
            let end = event.position_ms.min(runtime);
            if end > watch.last_position_ms {
                watch.intervals.push((watch.last_position_ms, end));
            }
        }
    }
    watch.intervals.sort_unstable();
    let mut merged: Vec<(u64, u64)> = Vec::new();
    for (start, end) in watch.intervals.drain(..) {
        if let Some(last) = merged.last_mut().filter(|last| last.1 >= start) {
            last.1 = last.1.max(end);
        } else {
            merged.push((start, end));
        }
    }
    // Pathological seek storms cannot grow the record. Dropping shortest intervals is conservative.
    if merged.len() > 128 {
        merged.sort_by_key(|(s, e)| std::cmp::Reverse(e - s));
        merged.truncate(128);
        merged.sort_unstable();
    }
    watch.watched_ms = merged.iter().map(|(s, e)| e - s).sum();
    watch.intervals = merged;
    watch.last_at_ms = event.occurred_at_ms;
    watch.last_position_ms = event.position_ms;
    watch.paused = event.paused;
    watch.stopped |= event.kind == EventKind::PlaybackStopped;
    let completion = watch
        .runtime_ms
        .map(|r| (watch.watched_ms as f64 / r as f64).clamp(0.0, 1.0))
        .unwrap_or(0.0);
    watch.completed |= completion >= 0.9;
    let strength = completion * completion * 2.0;
    let increment = (strength - watch.learned_strength).max(0.0);
    watch.learned_strength = strength.max(watch.learned_strength);
    increment
}

pub fn interaction_strength(kind: EventKind, history: &TitleHistory, rating: Option<f64>) -> f64 {
    match kind {
        EventKind::Open | EventKind::Click => {
            if history.opens < 5 {
                0.06
            } else {
                0.0
            }
        }
        EventKind::FavoriteAdded => {
            if history.favorite {
                0.0
            } else {
                0.8
            }
        }
        EventKind::FavoriteRemoved => 0.0,
        EventKind::Rating => rating
            .filter(|r| r.is_finite() && Some(*r) != history.personal_rating)
            .map(|r| ((r - 5.0) / 5.0).clamp(-0.15, 1.0))
            .unwrap_or(0.0),
        _ => 0.0,
    }
}
