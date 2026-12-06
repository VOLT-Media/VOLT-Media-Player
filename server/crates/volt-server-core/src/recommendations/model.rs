use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MODEL_VERSION: &str = "adaptive-v1";
pub const DAY: u64 = 86_400_000;
pub const MAX_CANDIDATES: usize = 512;
pub const MAX_FEATURES: usize = 192;
pub const MAX_PROFILE_FEATURES: usize = 1024;
pub const INTERACTION_TOPIC: &str = "recommendations.interaction_recorded";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TitleFeatures {
    pub item_ref: String,
    pub library_id: String,
    pub title: String,
    pub kind: String,
    pub year: Option<i32>,
    pub shelf_version: u32,
    pub is_anime: bool,
    pub release_at_ms: Option<u64>,
    pub episode_count: Option<u64>,
    pub available_episode_count: u64,
    pub latest_episode_at_ms: Option<u64>,
    pub ended: bool,
    pub miniseries: bool,
    pub award_winner: bool,
    pub leaving_at_ms: Option<u64>,
    pub runtime_ms: Option<u64>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub summary: Option<String>,
    pub available: bool,
    pub previously_available: bool,
    pub added_at_ms: u64,
    pub updated_at_ms: u64,
    pub features: BTreeMap<String, f64>,
    pub embedding: Vec<f64>,
    pub related: Vec<String>,
    pub quality: f64,
    pub popularity: f64,
    pub confidence: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    PlaybackStarted,
    PlaybackPosition,
    PlaybackStopped,
    PlaybackPaused,
    PlaybackResumed,
    PlaybackSeeked,
    PlaybackCompleted,
    Open,
    Browse,
    Search,
    Navigate,
    Impression,
    Click,
    FavoriteAdded,
    FavoriteRemoved,
    Rating,
}
impl EventKind {
    pub fn is_playback(self) -> bool {
        matches!(
            self,
            Self::PlaybackStarted
                | Self::PlaybackPosition
                | Self::PlaybackStopped
                | Self::PlaybackPaused
                | Self::PlaybackResumed
                | Self::PlaybackSeeked
                | Self::PlaybackCompleted
        )
    }
    pub fn is_client(self) -> bool {
        matches!(
            self,
            Self::Open
                | Self::Browse
                | Self::Search
                | Self::Navigate
                | Self::Impression
                | Self::Click
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BehaviorEvent {
    pub event_id: String,
    pub user_id: String,
    pub kind: EventKind,
    pub item_ref: Option<String>,
    pub session_id: String,
    pub occurred_at_ms: u64,
    #[serde(default)]
    pub position_ms: u64,
    pub runtime_ms: Option<u64>,
    #[serde(default)]
    pub paused: bool,
    pub query: Option<String>,
    pub surface: Option<String>,
    pub position: Option<u32>,
    pub request_id: Option<String>,
    pub device: Option<String>,
    pub rating: Option<f64>,
    #[serde(default)]
    pub episode_ref: Option<String>,
    #[serde(default)]
    pub context_session_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WatchEvidence {
    pub item_ref: String,
    pub last_at_ms: u64,
    pub last_position_ms: u64,
    pub paused: bool,
    pub intervals: Vec<(u64, u64)>,
    pub watched_ms: u64,
    pub runtime_ms: Option<u64>,
    pub learned_strength: f64,
    pub completed: bool,
    pub stopped: bool,
    pub request_id: Option<String>,
    pub surface: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TitleHistory {
    pub plays: u32,
    pub completions: u32,
    pub abandoned: u32,
    pub best_completion: f64,
    pub last_at_ms: u64,
    pub impressions: u32,
    pub ignored: u32,
    pub opens: u32,
    pub favorite: bool,
    pub personal_rating: Option<f64>,
    pub last_watched_at_ms: u64,
    pub completed_episodes: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PreferenceProfile {
    pub sessions: BTreeMap<String, SessionIntent>,
    pub long_term: BTreeMap<String, f64>,
    pub recent: BTreeMap<String, f64>,
    pub context: BTreeMap<String, BTreeMap<String, f64>>,
    pub evidence: f64,
    pub recent_evidence: f64,
    pub updated_at_ms: u64,
    pub last_item_ref: Option<String>,
    pub last_series_ref: Option<String>,
    pub last_session_id: String,
    pub consecutive_episodes: u32,
    pub return_count: u32,
    pub last_episode_gap_ms: Option<u64>,
    pub version: String,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SessionIntent {
    pub features: BTreeMap<String, f64>,
    pub evidence: f64,
    pub updated_at_ms: u64,
}
impl PreferenceProfile {
    pub fn confidence(&self) -> f64 {
        self.evidence.max(0.0) / (self.evidence.max(0.0) + 8.0)
    }
}

/// Versioned, measurable priors. Online outcome calibration supplements these weights.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct RankingModel {
    pub version: String,
    pub long_term: f64,
    pub recent: f64,
    pub context: f64,
    pub similarity: f64,
    pub quality: f64,
    pub novelty: f64,
    pub popularity: f64,
    pub freshness: f64,
    pub seen_penalty: f64,
    pub abandonment_penalty: f64,
    pub repetition_penalty: f64,
    pub diversity: f64,
    pub exploration: f64,
    pub feedback: f64,
    pub long_half_life_days: f64,
    pub recent_half_life_days: f64,
}
impl Default for RankingModel {
    fn default() -> Self {
        Self {
            version: MODEL_VERSION.into(),
            long_term: 0.30,
            recent: 0.24,
            context: 0.08,
            similarity: 0.16,
            quality: 0.12,
            novelty: 0.10,
            popularity: 0.04,
            freshness: 0.06,
            seen_penalty: 0.18,
            abandonment_penalty: 0.12,
            repetition_penalty: 0.15,
            diversity: 0.18,
            exploration: 0.15,
            feedback: 0.08,
            long_half_life_days: 365.0,
            recent_half_life_days: 2.0,
        }
    }
}
impl RankingModel {
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            !self.version.is_empty()
                && self.version.len() <= 64
                && self
                    .version
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)),
            "invalid model version"
        );
        let numbers = [
            self.long_term,
            self.recent,
            self.context,
            self.similarity,
            self.quality,
            self.novelty,
            self.popularity,
            self.freshness,
            self.seen_penalty,
            self.abandonment_penalty,
            self.repetition_penalty,
            self.diversity,
            self.exploration,
            self.feedback,
        ];
        anyhow::ensure!(
            numbers
                .iter()
                .all(|n| n.is_finite() && (0.0..=1.0).contains(n)),
            "ranking weights must be finite and between zero and one"
        );
        anyhow::ensure!(
            (1.0..=3650.0).contains(&self.long_half_life_days)
                && (0.05..=30.0).contains(&self.recent_half_life_days),
            "invalid preference decay"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Surface {
    #[default]
    ForYou,
    BecauseYouWatched,
    Rediscover,
    HiddenGems,
    RecentInterests,
    FamiliarFavorites,
    SomethingDifferent,
    Movies,
    Shows,
}
impl Surface {
    pub fn label(self) -> &'static str {
        match self {
            Self::ForYou => "For You",
            Self::BecauseYouWatched => "Because You Watched",
            Self::Rediscover => "Rediscover",
            Self::HiddenGems => "Hidden Gems",
            Self::RecentInterests => "Based on Your Recent Watching",
            Self::FamiliarFavorites => "Familiar Favourites",
            Self::SomethingDifferent => "Something Different",
            Self::Movies => "Recommended Movies",
            Self::Shows => "Recommended Shows",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RecommendationInput {
    pub surface: Surface,
    pub anchor_ref: Option<String>,
    pub limit: Option<usize>,
    pub session_id: Option<String>,
    pub device: Option<String>,
    pub model_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Recommendation {
    pub item_ref: String,
    pub title: String,
    pub kind: String,
    pub library_id: String,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub year: Option<i32>,
    pub summary: Option<String>,
    pub score: f64,
    pub confidence: f64,
    pub generators: Vec<String>,
    pub signals: BTreeMap<String, f64>,
    pub reasons: Vec<String>,
    pub exploration: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecommendationPage {
    pub request_id: String,
    pub model_version: String,
    pub surface: Surface,
    pub label: String,
    pub anchor_title: Option<String>,
    pub confidence: f64,
    pub candidate_count: usize,
    pub generated_at_ms: u64,
    pub items: Vec<Recommendation>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Metrics {
    pub impressions: u64,
    pub clicks: u64,
    pub plays: u64,
    pub completions: u64,
    pub rewatches: u64,
    pub ignored: u64,
    pub watch_fraction_sum: f64,
    pub novel_plays: u64,
    pub generator_success: BTreeMap<String, (f64, f64)>,
}
