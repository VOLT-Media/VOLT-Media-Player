use super::model::{MAX_FEATURES, TitleFeatures};
use serde_json::Value;
use std::collections::BTreeMap;

pub fn normalize(value: &str) -> String {
    value
        .chars()
        .take(120)
        .flat_map(char::to_lowercase)
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn names(value: &Value, output: &mut Vec<String>) {
    if output.len() >= 32 {
        return;
    }
    match value {
        Value::String(s) => {
            let s = normalize(s);
            if !s.is_empty() {
                output.push(s);
            }
        }
        Value::Array(values) => {
            for value in values.iter().take(32) {
                names(value, output);
            }
        }
        Value::Object(map) => {
            if let Some(value) = map
                .get("name")
                .or_else(|| map.get("title"))
                .or_else(|| map.get("value"))
            {
                names(value, output);
            } else if let Some(value) = map.get("results").or_else(|| map.get("items")) {
                names(value, output);
            }
        }
        _ => {}
    }
}

/// Normalize once when a title changes. Missing dimensions contribute no evidence.
/// Unknown gateway fields are accepted here without inventing unsupported GraphQL fields.
pub fn enrich(mut title: TitleFeatures, metadata: &Value) -> TitleFeatures {
    let dimensions = [
        ("genre", &["genres", "subgenres"][..]),
        ("theme", &["themes", "moods", "tone"][..]),
        ("keyword", &["keywords"][..]),
        ("cast", &["cast", "actors"][..]),
        ("director", &["directors", "director"][..]),
        ("writer", &["writers"][..]),
        ("studio", &["studios", "studio", "network"][..]),
        (
            "franchise",
            &[
                "franchises",
                "collections",
                "collection",
                "belongs_to_collection",
            ][..],
        ),
        ("language", &["original_language", "language"][..]),
        ("country", &["country", "countries"][..]),
        ("age", &["officialRating", "age_rating"][..]),
    ];
    let mut present = 0;
    for (dimension, keys) in dimensions {
        let mut values = Vec::new();
        for key in keys {
            names(&metadata[*key], &mut values);
        }
        values.sort();
        values.dedup();
        values.truncate(16);
        if !values.is_empty() {
            present += 1;
        }
        let weight = 1.0 / (values.len().max(1) as f64).sqrt();
        for value in values {
            title
                .features
                .insert(format!("{dimension}:{value}"), weight);
        }
    }
    title.features.insert(format!("type:{}", title.kind), 1.0);
    if let Some(year) = title.year.filter(|year| (1850..=2200).contains(year)) {
        title
            .features
            .insert(format!("era:{}", year / 10 * 10), 1.0);
    }
    if let Some(runtime) = title.runtime_ms.filter(|r| *r > 0) {
        title
            .features
            .insert(format!("runtime:{}", runtime / 1_800_000), 1.0);
    }
    let overview = metadata["overview"]
        .as_str()
        .or(title.summary.as_deref())
        .unwrap_or_default();
    let mut words = BTreeMap::<String, usize>::new();
    for word in overview
        .chars()
        .take(4000)
        .collect::<String>()
        .split(|c: char| !c.is_alphanumeric())
    {
        let word = normalize(word);
        if word.len() >= 4
            && ![
                "that", "this", "with", "from", "have", "their", "they", "them", "when", "where",
                "into", "after", "about", "will", "been", "must", "which", "while", "there",
                "only", "over",
            ]
            .contains(&word.as_str())
        {
            *words.entry(word).or_default() += 1;
        }
    }
    let mut words: Vec<_> = words.into_iter().collect();
    words.sort_by_key(|(word, n)| (std::cmp::Reverse(*n), word.clone()));
    for (word, _) in words.into_iter().take(32) {
        title.features.insert(format!("semantic:{word}"), 0.25);
    }
    title.features = title.features.into_iter().take(MAX_FEATURES).collect();
    title.quality = metadata["combinedRating"]
        .as_f64()
        .or_else(|| metadata["rating"].as_f64())
        .filter(|n| n.is_finite())
        .map(|n| (n / 10.0).clamp(0.0, 1.0))
        .unwrap_or(0.5);
    if let Some(ratings) = metadata["external_ratings"].as_array() {
        let values: Vec<f64> = ratings
            .iter()
            .filter_map(|r| r["normalized"].as_f64())
            .filter(|n| n.is_finite() && (0.0..=10.0).contains(n))
            .collect();
        if !values.is_empty() {
            title.quality = values.iter().sum::<f64>() / values.len() as f64 / 10.0;
        }
    }
    title.popularity = metadata["popularity"]
        .as_f64()
        .filter(|n| n.is_finite() && *n >= 0.0)
        .map(|n| n / (n + 100.0))
        .unwrap_or(0.0);
    title.embedding = metadata["embedding"]
        .as_array()
        .filter(|v| !v.is_empty() && v.len() <= 512 && v.iter().all(|n|n.as_f64().is_some_and(|n|n.is_finite() && n.abs()<=1_000_000.0)))
        .map(|v| v.iter().filter_map(Value::as_f64).collect())
        .unwrap_or_default();
    if title.embedding.iter().any(|n| !n.is_finite()) {
        title.embedding.clear();
    }
    title.related = metadata["related_titles"]
        .as_array()
        .or_else(|| metadata["similar"].as_array())
        .map(|v| {
            v.iter()
                .take(32)
                .filter_map(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .or_else(|| v["item_ref"].as_str().map(str::to_owned))
                })
                .collect()
        })
        .unwrap_or_default();
    title.shelf_version = 2;
    let has = |key: &str| title.features.contains_key(key);
    title.is_anime = metadata["is_anime"].as_bool() == Some(true) || has("genre:anime")
        || (has("genre:animation") && ["country:japan", "country:jp", "country:jpn", "language:ja", "language:jpn", "language:japanese"].iter().any(|k| has(k)));
    let date = |keys: &[&str]| keys.iter().find_map(|key| metadata[*key].as_str().and_then(|s|
        chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()).and_then(|d| d.and_hms_opt(0,0,0))
        .and_then(|d| u64::try_from(d.and_utc().timestamp_millis()).ok()));
    title.release_at_ms = date(&["release_date", "first_aired"]);
    title.leaving_at_ms = date(&["availability_end", "available_until"]);
    title.episode_count = metadata["number_of_episodes"].as_u64().or_else(|| metadata["episodes"].as_array().map(|v|v.len() as u64));
    title.ended = matches!(metadata["status"].as_str().map(normalize).as_deref(), Some("ended" | "completed"));
    title.miniseries = ["type", "series_type", "format"].iter().any(|key|
        matches!(metadata[*key].as_str().map(normalize).as_deref(), Some("miniseries" | "mini series" | "limited series")));
    title.award_winner = metadata["award_winner"].as_bool() == Some(true) || metadata["award_wins"].as_u64().is_some_and(|n|n>0);
    title.confidence = (0.15 + present as f64 / 12.0).min(1.0);
    title
}

pub fn cosine(a: &BTreeMap<String, f64>, b: &BTreeMap<String, f64>) -> f64 {
    let dot = a
        .iter()
        .map(|(k, v)| v * b.get(k).copied().unwrap_or_default())
        .sum::<f64>();
    let norm =
        (a.values().map(|v| v * v).sum::<f64>() * b.values().map(|v| v * v).sum::<f64>()).sqrt();
    if norm > 0.0 {
        (dot / norm).clamp(-1.0, 1.0)
    } else {
        0.0
    }
}
pub fn similarity(a: &TitleFeatures, b: &TitleFeatures) -> f64 {
    // Shared format, duration or certification alone does not make two stories related.
    let meaningful=|key:&str| !["type:","runtime:","era:","language:","country:","age:"].iter().any(|prefix|key.starts_with(prefix));
    let dot=a.features.iter().filter(|(k,_)|meaningful(k)).map(|(k,v)|v*b.features.get(k).copied().unwrap_or_default()).sum::<f64>();
    let norm=(a.features.iter().filter(|(k,_)|meaningful(k)).map(|(_,v)|v*v).sum::<f64>()*b.features.iter().filter(|(k,_)|meaningful(k)).map(|(_,v)|v*v).sum::<f64>()).sqrt();
    let structural=if norm>0.0 {(dot/norm).clamp(0.0,1.0)} else {0.0};
    if !a.embedding.is_empty() && a.embedding.len() == b.embedding.len() {
        let norm = (a.embedding.iter().map(|v| v * v).sum::<f64>()
            * b.embedding.iter().map(|v| v * v).sum::<f64>())
        .sqrt();
        if norm > 0.0 {
            return (structural
                + (a.embedding
                    .iter()
                    .zip(&b.embedding)
                    .map(|(a, b)| a * b)
                    .sum::<f64>()
                    / norm)
                    .max(0.0))
            .clamp(0.0, 2.0)
                / 2.0;
        }
    }
    if a.related.contains(&b.item_ref) || b.related.contains(&a.item_ref) {
        structural.max(0.8)
    } else {
        structural
    }
}
