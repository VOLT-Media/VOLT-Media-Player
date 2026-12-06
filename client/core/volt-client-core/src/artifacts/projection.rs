use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ArtifactEventKindSnapshot {
    SubtitleArtifactsDerived,
    SubtitleArtifactUploaded,
    SubtitleArtifactDeleted,
    SeekArtifactsDerived,
    TrickplayArtifactsDerived,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactSubtitleDeriveEventSnapshot {
    pub attempted_tracks: u32,
    pub ready_tracks: u32,
    pub failed_tracks: u32,
    pub last_media_source_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactMediaSourceDeriveEventSnapshot {
    pub attempted_sources: u32,
    pub ready_sources: u32,
    pub failed_sources: u32,
    pub last_media_source_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactSubtitleArtifactEventSnapshot {
    pub item_id: String,
    pub library_root_id: String,
    pub media_source_id: String,
    pub stream_index: u32,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactEventSnapshot {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub event_kind: ArtifactEventKindSnapshot,
    pub root_id: Option<String>,
    pub item_id: Option<String>,
    pub media_source_id: Option<String>,
    pub subtitle_artifacts: Option<ArtifactSubtitleDeriveEventSnapshot>,
    pub subtitle_artifact_uploaded: Option<ArtifactSubtitleArtifactEventSnapshot>,
    pub subtitle_artifact_deleted: Option<ArtifactSubtitleArtifactEventSnapshot>,
    pub seek_artifacts: Option<ArtifactMediaSourceDeriveEventSnapshot>,
    pub trickplay_artifacts: Option<ArtifactMediaSourceDeriveEventSnapshot>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedSubtitleDeriveSummary {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub summary: ArtifactSubtitleDeriveEventSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedMediaSourceDeriveSummary {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub summary: ArtifactMediaSourceDeriveEventSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedSubtitleArtifactLifecycle {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub deleted: bool,
    pub artifact: ArtifactSubtitleArtifactEventSnapshot,
}

#[derive(Debug, thiserror::Error)]
pub enum ArtifactEventHistoryBatchError {
    #[error("GraphQL artifactEventHistory response did not include artifactEventHistory")]
    MissingArtifactEventHistory,
    #[error("invalid artifact event history payload: {0}")]
    InvalidPayload(#[source] serde_json::Error),
}

#[derive(Debug, Clone)]
pub struct ArtifactEventHistoryBatch {
    artifact_event_history: Value,
    events: Vec<ArtifactEventSnapshot>,
}

#[derive(Debug, Default)]
pub struct ArtifactProjectionState {
    subtitle_artifacts: BTreeMap<String, ProjectedSubtitleArtifactLifecycle>,
    subtitle_artifacts_summary: Option<ProjectedSubtitleDeriveSummary>,
    seek_artifacts_summary: Option<ProjectedMediaSourceDeriveSummary>,
    trickplay_artifacts_summary: Option<ProjectedMediaSourceDeriveSummary>,
    latest_sequence: Option<u64>,
}

impl ArtifactEventHistoryBatch {
    pub fn from_graphql_data(data: &Value) -> Result<Self, ArtifactEventHistoryBatchError> {
        let artifact_event_history = data
            .get("artifactEventHistory")
            .cloned()
            .ok_or(ArtifactEventHistoryBatchError::MissingArtifactEventHistory)?;
        let events =
            serde_json::from_value::<Vec<ArtifactEventSnapshot>>(artifact_event_history.clone())
                .map_err(ArtifactEventHistoryBatchError::InvalidPayload)?;

        Ok(Self {
            artifact_event_history,
            events,
        })
    }

    pub fn into_parts(self) -> (Value, Vec<ArtifactEventSnapshot>) {
        (self.artifact_event_history, self.events)
    }
}

impl ArtifactProjectionState {
    pub fn apply_event(&mut self, event: ArtifactEventSnapshot) -> bool {
        self.latest_sequence = Some(
            self.latest_sequence
                .map_or(event.sequence, |latest| latest.max(event.sequence)),
        );

        match event.event_kind {
            ArtifactEventKindSnapshot::SubtitleArtifactsDerived => {
                let Some(summary) = event.subtitle_artifacts else {
                    return false;
                };
                if self
                    .subtitle_artifacts_summary
                    .as_ref()
                    .is_some_and(|existing| existing.sequence > event.sequence)
                {
                    return false;
                }
                self.subtitle_artifacts_summary = Some(ProjectedSubtitleDeriveSummary {
                    sequence: event.sequence,
                    occurred_at_ms: event.occurred_at_ms,
                    summary,
                });
                true
            }
            ArtifactEventKindSnapshot::SeekArtifactsDerived => {
                let Some(summary) = event.seek_artifacts else {
                    return false;
                };
                Self::apply_media_source_summary(
                    &mut self.seek_artifacts_summary,
                    event.sequence,
                    event.occurred_at_ms,
                    summary,
                )
            }
            ArtifactEventKindSnapshot::TrickplayArtifactsDerived => {
                let Some(summary) = event.trickplay_artifacts else {
                    return false;
                };
                Self::apply_media_source_summary(
                    &mut self.trickplay_artifacts_summary,
                    event.sequence,
                    event.occurred_at_ms,
                    summary,
                )
            }
            ArtifactEventKindSnapshot::SubtitleArtifactUploaded => {
                let Some(artifact) = event.subtitle_artifact_uploaded else {
                    return false;
                };
                self.apply_subtitle_artifact(event.sequence, event.occurred_at_ms, artifact, false)
            }
            ArtifactEventKindSnapshot::SubtitleArtifactDeleted => {
                let Some(artifact) = event.subtitle_artifact_deleted else {
                    return false;
                };
                self.apply_subtitle_artifact(event.sequence, event.occurred_at_ms, artifact, true)
            }
        }
    }

    pub fn apply_events<I>(&mut self, events: I) -> usize
    where
        I: IntoIterator<Item = ArtifactEventSnapshot>,
    {
        let mut applied_count = 0;
        for event in events {
            if self.apply_event(event) {
                applied_count += 1;
            }
        }
        applied_count
    }

    pub fn subtitle_artifact(
        &self,
        item_id: &str,
        media_source_id: &str,
        stream_index: u32,
    ) -> Option<&ProjectedSubtitleArtifactLifecycle> {
        self.subtitle_artifacts.get(&subtitle_artifact_key(
            item_id,
            media_source_id,
            stream_index,
        ))
    }

    pub fn subtitle_artifacts(&self) -> impl Iterator<Item = &ProjectedSubtitleArtifactLifecycle> {
        self.subtitle_artifacts.values()
    }

    pub fn subtitle_artifacts_summary(&self) -> Option<&ProjectedSubtitleDeriveSummary> {
        self.subtitle_artifacts_summary.as_ref()
    }

    pub fn seek_artifacts_summary(&self) -> Option<&ProjectedMediaSourceDeriveSummary> {
        self.seek_artifacts_summary.as_ref()
    }

    pub fn trickplay_artifacts_summary(&self) -> Option<&ProjectedMediaSourceDeriveSummary> {
        self.trickplay_artifacts_summary.as_ref()
    }

    pub fn latest_sequence(&self) -> Option<u64> {
        self.latest_sequence
    }

    fn apply_media_source_summary(
        target: &mut Option<ProjectedMediaSourceDeriveSummary>,
        sequence: u64,
        occurred_at_ms: u64,
        summary: ArtifactMediaSourceDeriveEventSnapshot,
    ) -> bool {
        if target
            .as_ref()
            .is_some_and(|existing| existing.sequence > sequence)
        {
            return false;
        }
        *target = Some(ProjectedMediaSourceDeriveSummary {
            sequence,
            occurred_at_ms,
            summary,
        });
        true
    }

    fn apply_subtitle_artifact(
        &mut self,
        sequence: u64,
        occurred_at_ms: u64,
        artifact: ArtifactSubtitleArtifactEventSnapshot,
        deleted: bool,
    ) -> bool {
        let key = subtitle_artifact_key(
            &artifact.item_id,
            &artifact.media_source_id,
            artifact.stream_index,
        );
        if self
            .subtitle_artifacts
            .get(&key)
            .is_some_and(|existing| existing.sequence > sequence)
        {
            return false;
        }
        self.subtitle_artifacts.insert(
            key,
            ProjectedSubtitleArtifactLifecycle {
                sequence,
                occurred_at_ms,
                deleted,
                artifact,
            },
        );
        true
    }
}

fn subtitle_artifact_key(item_id: &str, media_source_id: &str, stream_index: u32) -> String {
    format!("{item_id}|{media_source_id}|{stream_index}")
}
