//! Metadata-backed browse categories. Classification happens during indexing,
//! never from title names, artwork, or a live metadata-provider request.
use super::model::TitleFeatures;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveryCategory {
    pub id: String,
    pub label: String,
    pub backdrop_url: Option<String>,
}

pub fn label(id: &str) -> Option<&'static str> {
    Some(match id {
        "action" => "Action",
        "adventure" => "Adventure",
        "animation" => "Animation",
        "anime" => "Anime",
        "biography" => "Biography",
        "comedy" => "Comedy",
        "crime" => "Crime",
        "documentary" => "Documentaries",
        "drama" => "Drama",
        "family" => "Family",
        "fantasy" => "Fantasy",
        "history" => "History",
        "horror" => "Horror",
        "kids" => "Kids",
        "music" => "Music",
        "musical" => "Musicals",
        "mystery" => "Mystery",
        "news" => "News",
        "reality" => "Reality",
        "romance" => "Romance",
        "science-fiction" => "Sci-Fi",
        "short" => "Short Films",
        "soap" => "Soaps",
        "sport" => "Sport",
        "talk" => "Talk Shows",
        "thriller" => "Thrillers",
        "tv-movie" => "TV Movies",
        "war" => "War",
        "western" => "Westerns",
        "game-show" => "Game Shows",
        "feel-good" => "Feel-Good",
        "suspenseful" => "Suspenseful",
        "mind-bending" => "Mind-Bending",
        "dark" => "Dark Stories",
        _ => return None,
    })
}

/// Only explicit, recognised provider genres/themes qualify. Compound provider
/// genres retain both meanings, and spelling aliases produce one category.
pub fn assigned(title: &TitleFeatures) -> BTreeSet<&'static str> {
    let mut ids = BTreeSet::new();
    for feature in title.features.keys() {
        let categories: &[&str] = if let Some(genre) = feature.strip_prefix("genre:") {
            match genre {
                "action" => &["action"],
                "adventure" => &["adventure"],
                "action adventure" => &["action", "adventure"],
                "animation" | "animated" => &["animation"],
                "anime" => &["anime"],
                "biography" | "biographical" => &["biography"],
                "comedy" => &["comedy"],
                "crime" => &["crime"],
                "documentary" | "documentaries" => &["documentary"],
                "drama" => &["drama"],
                "family" => &["family"],
                "fantasy" => &["fantasy"],
                "history" | "historical" => &["history"],
                "horror" => &["horror"],
                "kids" | "children" | "children s" => &["kids"],
                "music" => &["music"],
                "musical" | "musicals" => &["musical"],
                "mystery" => &["mystery"],
                "news" => &["news"],
                "reality" | "reality tv" => &["reality"],
                "romance" | "romantic" => &["romance"],
                "science fiction" | "sci fi" | "scifi" | "sciencefiction" => &["science-fiction"],
                "sci fi fantasy" | "science fiction fantasy" => &["science-fiction", "fantasy"],
                "short" | "short film" => &["short"],
                "soap" | "soap opera" => &["soap"],
                "sport" | "sports" => &["sport"],
                "talk" | "talk show" => &["talk"],
                "thriller" | "thrillers" => &["thriller"],
                "tv movie" => &["tv-movie"],
                "war" => &["war"],
                "war politics" => &["war"],
                "western" => &["western"],
                "game show" => &["game-show"],
                _ => &[],
            }
        } else if let Some(theme) = feature.strip_prefix("theme:") {
            match theme {
                "feel good" | "heartwarming" | "uplifting" => &["feel-good"],
                "suspenseful" | "suspense" => &["suspenseful"],
                "mind bending" => &["mind-bending"],
                "dark" => &["dark"],
                _ => &[],
            }
        } else {
            &[]
        };
        ids.extend(categories.iter().copied());
    }
    if title.is_anime {
        ids.insert("anime");
    }
    ids
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn categories_require_explicit_metadata_and_normalize_provider_aliases() {
        let title = super::super::features::enrich(
            TitleFeatures {
                title: "A scary family romance".into(),
                ..Default::default()
            },
            &serde_json::json!({"genres":["Sci-Fi", "Science Fiction", "Action & Adventure", "unknown"], "moods":["Uplifting"], "overview":"A terrifying romantic space story"}),
        );
        assert_eq!(
            assigned(&title),
            BTreeSet::from(["science-fiction", "action", "adventure", "feel-good"])
        );
        assert!(
            assigned(&TitleFeatures {
                title: "Comedy Horror".into(),
                ..Default::default()
            })
            .is_empty()
        );
        for id in assigned(&title) {
            assert!(label(id).is_some());
        }
    }
}
