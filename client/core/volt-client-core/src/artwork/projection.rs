use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LibraryItemKindSnapshot {
    Movie,
    Series,
    Season,
    Episode,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PrimaryArtworkStatusSnapshot {
    Missing,
    Available,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PrimaryArtworkSourceSnapshot {
    Uploaded,
    Remote,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PrimaryArtworkSnapshot {
    pub item_kind: LibraryItemKindSnapshot,
    pub item_id: String,
    pub library_root_id: String,
    pub image_type: String,
    pub status: PrimaryArtworkStatusSnapshot,
    pub source: Option<PrimaryArtworkSourceSnapshot>,
    pub url: Option<String>,
    pub content_type: Option<String>,
    pub content_length_bytes: Option<u64>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PrimaryArtworkEventSnapshot {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub artwork: PrimaryArtworkSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedPrimaryArtwork {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub artwork: PrimaryArtworkSnapshot,
}

#[derive(Debug, thiserror::Error)]
pub enum PrimaryArtworkEventHistoryBatchError {
    #[error(
        "GraphQL primaryArtworkEventHistory response did not include primaryArtworkEventHistory"
    )]
    MissingPrimaryArtworkEventHistory,
    #[error("invalid primary artwork event history payload: {0}")]
    InvalidPayload(#[source] serde_json::Error),
}

#[derive(Debug, Clone)]
pub struct PrimaryArtworkEventHistoryBatch {
    primary_artwork_event_history: Value,
    events: Vec<PrimaryArtworkEventSnapshot>,
}

#[derive(Debug, Default)]
pub struct PrimaryArtworkProjectionState {
    artwork: BTreeMap<String, ProjectedPrimaryArtwork>,
    latest_sequence: Option<u64>,
}

impl PrimaryArtworkEventHistoryBatch {
    pub fn from_graphql_data(data: &Value) -> Result<Self, PrimaryArtworkEventHistoryBatchError> {
        let primary_artwork_event_history = data
            .get("primaryArtworkEventHistory")
            .cloned()
            .ok_or(PrimaryArtworkEventHistoryBatchError::MissingPrimaryArtworkEventHistory)?;
        let events = serde_json::from_value::<Vec<PrimaryArtworkEventSnapshot>>(
            primary_artwork_event_history.clone(),
        )
        .map_err(PrimaryArtworkEventHistoryBatchError::InvalidPayload)?;

        Ok(Self {
            primary_artwork_event_history,
            events,
        })
    }

    pub fn into_parts(self) -> (Value, Vec<PrimaryArtworkEventSnapshot>) {
        (self.primary_artwork_event_history, self.events)
    }
}

impl PrimaryArtworkProjectionState {
    pub fn replace_artwork<I>(&mut self, artwork: I)
    where
        I: IntoIterator<Item = PrimaryArtworkSnapshot>,
    {
        self.artwork = artwork
            .into_iter()
            .map(|artwork| {
                (
                    artwork.item_id.clone(),
                    ProjectedPrimaryArtwork {
                        sequence: 0,
                        occurred_at_ms: 0,
                        artwork,
                    },
                )
            })
            .collect();
    }

    pub fn replace_item_artwork(&mut self, artwork: PrimaryArtworkSnapshot) {
        self.artwork.insert(
            artwork.item_id.clone(),
            ProjectedPrimaryArtwork {
                sequence: 0,
                occurred_at_ms: 0,
                artwork,
            },
        );
    }

    pub fn apply_event(&mut self, event: PrimaryArtworkEventSnapshot) -> bool {
        self.latest_sequence = Some(
            self.latest_sequence
                .map_or(event.sequence, |latest| latest.max(event.sequence)),
        );

        if self
            .artwork
            .get(&event.artwork.item_id)
            .is_some_and(|existing| existing.sequence > event.sequence)
        {
            return false;
        }

        self.artwork.insert(
            event.artwork.item_id.clone(),
            ProjectedPrimaryArtwork {
                sequence: event.sequence,
                occurred_at_ms: event.occurred_at_ms,
                artwork: event.artwork,
            },
        );
        true
    }

    pub fn apply_events<I>(&mut self, events: I) -> usize
    where
        I: IntoIterator<Item = PrimaryArtworkEventSnapshot>,
    {
        let mut applied_count = 0;
        for event in events {
            if self.apply_event(event) {
                applied_count += 1;
            }
        }
        applied_count
    }

    pub fn get(&self, item_id: &str) -> Option<&ProjectedPrimaryArtwork> {
        self.artwork.get(item_id)
    }

    pub fn artwork(&self) -> impl Iterator<Item = &ProjectedPrimaryArtwork> {
        self.artwork.values()
    }

    pub fn len(&self) -> usize {
        self.artwork.len()
    }

    pub fn is_empty(&self) -> bool {
        self.artwork.is_empty()
    }

    pub fn latest_sequence(&self) -> Option<u64> {
        self.latest_sequence
    }
}
