use super::{
    features::{cosine, similarity},
    learning::context_keys,
    model::*,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone)]
pub struct Candidate {
    pub title: TitleFeatures,
    pub generators: BTreeSet<String>,
    pub history: TitleHistory,
}

pub fn rank(
    candidates: &[Candidate],
    profile: &PreferenceProfile,
    input: &RecommendationInput,
    anchor: Option<&TitleFeatures>,
    model: &RankingModel,
    metrics: &Metrics,
    now: u64,
) -> Vec<Recommendation> {
    let confidence = profile.confidence();
    let recent_confidence = profile.recent_evidence / (profile.recent_evidence + 2.0);
    let mut scores = Vec::new();
    for (index, candidate) in candidates.iter().take(MAX_CANDIDATES).enumerate() {
        let t = &candidate.title;
        let h = &candidate.history;
        if !t.available || input.anchor_ref.as_deref() == Some(&t.item_ref) {
            continue;
        }
        if input.surface == Surface::Movies && t.kind != "movie"
            || input.surface == Surface::Shows && t.kind != "series"
        {
            continue;
        }
        if input.surface == Surface::Rediscover
            && !(h.best_completion >= 0.7 && now.saturating_sub(h.last_watched_at_ms) > 30 * DAY)
        {
            continue;
        }
        if input.surface == Surface::FamiliarFavorites && !(h.favorite || h.completions >= 2) {
            continue;
        }
        let long = cosine(&profile.long_term, &t.features).max(0.0);
        let recent = cosine(&profile.recent, &t.features).max(0.0);
        let session = input
            .session_id
            .as_ref()
            .and_then(|id| profile.sessions.get(id))
            .map(|s| {
                let evidence = s.evidence
                    * 2f64.powf(-(now.saturating_sub(s.updated_at_ms) as f64 / 3_600_000.0) / 2.0);
                cosine(&s.features, &t.features).max(0.0) * evidence / (evidence + 2.0)
            })
            .unwrap_or_default();
        let context = context_keys(now, input.device.as_deref())
            .iter()
            .filter_map(|key| profile.context.get(key))
            .map(|v| cosine(v, &t.features).max(0.0))
            .fold(0.0f64, f64::max);
        let related = anchor.map(|a| similarity(a, t)).unwrap_or_default();
        if input.surface == Surface::BecauseYouWatched && related < 0.15 {
            continue;
        }
        let fresh = 2f64.powf(-(now.saturating_sub(t.added_at_ms) as f64 / DAY as f64) / 30.0);
        let ignored = (h.ignored.saturating_sub(2) as f64 / 8.0).min(1.0);
        let feedback_values: Vec<_> = candidate
            .generators
            .iter()
            .filter_map(|g| metrics.generator_success.get(g))
            .map(|(success, trials)| (success + 1.0) / (trials + 4.0) - 0.25)
            .collect();
        let feedback = feedback_values.iter().sum::<f64>() / feedback_values.len().max(1) as f64;
        let mut signals = BTreeMap::from([
            ("longTerm".into(), long * model.long_term * confidence),
            (
                "recentInterest".into(),
                recent * model.recent * recent_confidence,
            ),
            ("context".into(), context * model.context * confidence),
            ("sessionIntent".into(), session * model.recent),
            ("metadataSimilarity".into(), related * model.similarity),
            ("quality".into(), t.quality * model.quality * t.confidence),
            ("popularity".into(), t.popularity * model.popularity),
            (
                "novelty".into(),
                if h.plays == 0 { model.novelty } else { 0.0 },
            ),
            ("freshness".into(), fresh * model.freshness),
            ("availability".into(), 0.0),
            (
                "alreadySeen".into(),
                if h.completions > 0 {
                    -model.seen_penalty
                } else {
                    0.0
                },
            ),
            (
                "repeatedAbandonment".into(),
                -(h.abandoned.saturating_sub(2) as f64 / 5.0).min(1.0) * model.abandonment_penalty,
            ),
            (
                "repeatedExposure".into(),
                -ignored * model.repetition_penalty,
            ),
            ("outcomeCalibration".into(), feedback * model.feedback),
        ]);
        match input.surface {
            Surface::RecentInterests => {
                signals.insert(
                    "recentSurface".into(),
                    recent * model.recent * recent_confidence,
                );
            }
            Surface::Rediscover | Surface::FamiliarFavorites => {
                signals.insert("alreadySeen".into(), 0.0);
                signals.insert(
                    "historicalEnjoyment".into(),
                    h.best_completion * model.long_term,
                );
            }
            Surface::HiddenGems => {
                if h.plays > 0 || h.impressions >= 3 {
                    continue;
                }
                signals.insert("lowExposure".into(), (1.0 - t.popularity) * model.novelty);
            }
            Surface::SomethingDifferent => {
                // This surface explores beyond both established taste and the current
                // binge. Otherwise session/recent scores swamp the novelty contribution.
                signals.insert("longTerm".into(), 0.0);
                signals.insert("recentInterest".into(), 0.0);
                signals.insert("sessionIntent".into(), 0.0);
                signals.insert(
                    "exploration".into(),
                    (1.0 - long) * model.long_term * confidence
                        + (1.0 - recent) * model.recent * recent_confidence,
                );
            }
            _ => {}
        }
        let mut reasons = Vec::new();
        if related >= 0.2 {
            if let Some(anchor) = anchor {
                reasons.push(format!("Related to {}", anchor.title));
            }
        }
        let strongest = t
            .features
            .keys()
            .filter(|key| {
                !key.starts_with("semantic:")
                    && !key.starts_with("type:")
                    && !key.starts_with("runtime:")
            })
            .filter_map(|key| profile.long_term.get(key).map(|value| (key, *value)))
            .max_by(|a, b| a.1.total_cmp(&b.1));
        if confidence > 0.1 {
            if let Some((feature, value)) = strongest.filter(|(_, v)| *v > 0.15) {
                let _ = value;
                reasons.push(format!(
                    "Matches your interest in {}",
                    feature.split_once(':').map(|v| v.1).unwrap_or(feature)
                ));
            }
        }
        if recent_confidence > 0.2 && recent > 0.2 {
            reasons.push("Matches your recent viewing".into());
        }
        if h.favorite {
            reasons.push("In your list".into());
        }
        if h.completions >= 2 {
            reasons.push(
                if t.kind == "series" {
                    if h.completed_episodes.len() >= 2 {
                        "You have finished several episodes"
                    } else {
                        "A series you have watched repeatedly"
                    }
                } else {
                    "A title you have finished more than once"
                }
                .into(),
            );
        }
        if t.quality >= 0.75 {
            reasons.push("Highly rated".into());
        }
        if reasons.is_empty() {
            reasons.push(
                if confidence < 0.1 {
                    "Available in your library"
                } else {
                    "A discovery from your library"
                }
                .into(),
            );
        }
        let score = signals.values().sum::<f64>();
        scores.push((
            index,
            Recommendation {
                item_ref: t.item_ref.clone(),
                title: t.title.clone(),
                kind: t.kind.clone(),
                library_id: t.library_id.clone(),
                poster_url: t.poster_url.clone(),
                backdrop_url: t.backdrop_url.clone(),
                year: t.year,
                summary: t.summary.clone(),
                score,
                confidence: t.confidence * confidence,
                generators: candidate.generators.iter().cloned().collect(),
                signals,
                reasons,
                exploration: false,
            },
        ));
    }
    let mut selected = Vec::<(usize, Recommendation)>::new();
    // Maintain the exact maximum similarity incrementally: each pair is evaluated once.
    let mut redundancy = vec![0.0f64; candidates.len()];
    let adjacent: Vec<_> = candidates.iter().map(|c| 1.0-cosine(&profile.long_term,&c.title.features).max(0.0)).collect();
    let limit = input.limit.unwrap_or(18).clamp(1, 50);
    while !scores.is_empty() && selected.len() < limit {
        let explore = confidence > 0.1
            && model.exploration > 0.0
            && ((selected.len() + 1) as f64 * model.exploration).floor()
                > (selected.len() as f64 * model.exploration).floor();
        let best = scores
            .iter()
            .enumerate()
            .map(|(position, (index, rec))| {
                (
                    position,
                    rec.score - model.diversity * redundancy[*index]
                        + if explore {
                            model.exploration * adjacent[*index]
                        } else {
                            0.0
                        },
                )
            })
            .max_by(|a, b| a.1.total_cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
            .unwrap();
        let (index, mut result) = scores.remove(best.0);
        result
            .signals
            .insert("diversityAndExploration".into(), best.1 - result.score);
        result.score = best.1;
        result.exploration = explore || input.surface == Surface::SomethingDifferent;
        for (other, _) in &scores {
            redundancy[*other] = redundancy[*other].max(similarity(&candidates[*other].title,&candidates[index].title));
        }
        selected.push((index, result));
    }
    selected.into_iter().map(|(_, r)| r).collect()
}

pub fn evaluate(
    ranked: &[String],
    relevant: &BTreeSet<String>,
    catalogue_size: usize,
) -> serde_json::Value {
    let hits = ranked.iter().filter(|id| relevant.contains(*id)).count();
    let dcg = ranked
        .iter()
        .enumerate()
        .filter(|(_, id)| relevant.contains(*id))
        .map(|(i, _)| 1.0 / ((i + 2) as f64).log2())
        .sum::<f64>();
    let ideal = (0..relevant.len().min(ranked.len()))
        .map(|i| 1.0 / ((i + 2) as f64).log2())
        .sum::<f64>();
    serde_json::json!({"precisionAtK":hits as f64/ranked.len().max(1) as f64,"recallAtK":hits as f64/relevant.len().max(1) as f64,"ndcgAtK":if ideal>0.0 {dcg/ideal} else {0.0},"catalogueCoverage":ranked.iter().collect::<BTreeSet<_>>().len() as f64/catalogue_size.max(1) as f64})
}
