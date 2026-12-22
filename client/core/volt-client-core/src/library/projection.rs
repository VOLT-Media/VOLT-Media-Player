use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Value;
use tracing::warn;
use volt_model::events::envelope::EventEnvelope;
use volt_model::identity::ids::LibraryId;
use volt_model::library::{LIBRARY_ROOT_ADDED_TOPIC, LibraryRootAdded, LibraryRootSummary};

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LibraryEventKindSnapshot {
    RootAdded,
    RootRemoved,
    RootRenamed,
    RootPathUpdated,
    RootCollectionTypeUpdated,
    RootEnabledUpdated,
    RootScanned,
    SourcesProbed,
    MetadataResolved,
    SubtitleArtifactsDerived,
    SubtitleArtifactUploaded,
    SubtitleArtifactDeleted,
    SeekArtifactsDerived,
    TrickplayArtifactsDerived,
    MovieMetadataUpdated,
    SeriesMetadataUpdated,
    SeasonMetadataUpdated,
    EpisodeMetadataUpdated,
}

#[derive(Debug, Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LibraryItemKindSnapshot {
    Movie,
    Series,
    Season,
    Episode,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LibraryRootSnapshot {
    pub id: String,
    pub name: String,
    pub path: String,
    pub collection_type: Option<String>,
    pub enabled: bool,
    pub scan_job_id: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LibraryRootScanEventSnapshot {
    pub root_id: String,
    pub discovered_sources: u32,
    pub moved_sources: u32,
    pub changed_sources: u32,
    pub unavailable_sources: u32,
    pub unchanged_sources: u32,
    pub pending_probe_sources: u32,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LibrarySourcesProbeEventSnapshot {
    pub attempted_sources: u32,
    pub succeeded_sources: u32,
    pub failed_sources: u32,
    pub last_probed_source_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LibraryMetadataResolutionEventSnapshot {
    pub attempted_candidates: u32,
    pub resolved_movies: u32,
    pub resolved_episodes: u32,
    pub failed_candidates: u32,
    pub smg_enriched_movies: u32,
    pub smg_enriched_episodes: u32,
    pub local_fallback_movies: u32,
    pub local_fallback_episodes: u32,
    pub provider_misses: u32,
    pub provider_ambiguities: u32,
    pub provider_errors: u32,
    pub batch_search_requests_sent: u32,
    pub detail_hydrations_sent: u32,
    pub last_candidate_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LibrarySubtitleArtifactDeriveEventSnapshot {
    pub attempted_tracks: u32,
    pub ready_tracks: u32,
    pub failed_tracks: u32,
    pub last_media_source_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LibrarySubtitleArtifactEventSnapshot {
    pub item_id: String,
    pub library_root_id: String,
    pub media_source_id: String,
    pub stream_index: u32,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LibraryMediaSourceArtifactDeriveEventSnapshot {
    pub attempted_sources: u32,
    pub ready_sources: u32,
    pub failed_sources: u32,
    pub last_media_source_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MetadataExternalRefSnapshot {
    pub namespace: String,
    pub value: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LibraryMetadataEventSnapshot {
    pub item_kind: LibraryItemKindSnapshot,
    pub item_id: String,
    pub series_id: Option<String>,
    pub season_id: Option<String>,
    pub library_root_id: String,
    pub title: String,
    pub sort_title: Option<String>,
    pub summary: Option<String>,
    pub release_year: Option<u16>,
    pub year: Option<u16>,
    pub season_number: Option<u32>,
    pub episode_number: Option<u32>,
    pub aired_on: Option<String>,
    pub first_aired_on: Option<String>,
    pub poster_url: Option<String>,
    pub metadata_complete: Option<bool>,
    pub external_refs: Vec<MetadataExternalRefSnapshot>,
    pub genres: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LibraryEventSnapshot {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub event_kind: LibraryEventKindSnapshot,
    pub root_id: Option<String>,
    pub root: Option<LibraryRootSnapshot>,
    pub previous_name: Option<String>,
    pub previous_path: Option<String>,
    pub previous_collection_type: Option<String>,
    pub previous_enabled: Option<bool>,
    pub scan: Option<LibraryRootScanEventSnapshot>,
    pub sources_probe: Option<LibrarySourcesProbeEventSnapshot>,
    pub metadata_resolution: Option<LibraryMetadataResolutionEventSnapshot>,
    pub subtitle_artifacts: Option<LibrarySubtitleArtifactDeriveEventSnapshot>,
    pub subtitle_artifact_uploaded: Option<LibrarySubtitleArtifactEventSnapshot>,
    pub subtitle_artifact_deleted: Option<LibrarySubtitleArtifactEventSnapshot>,
    pub seek_artifacts: Option<LibraryMediaSourceArtifactDeriveEventSnapshot>,
    pub trickplay_artifacts: Option<LibraryMediaSourceArtifactDeriveEventSnapshot>,
    pub metadata: Option<LibraryMetadataEventSnapshot>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedLibraryRoot {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub event_kind: LibraryEventKindSnapshot,
    pub root: LibraryRootSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedRootScanSummary {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub scan: LibraryRootScanEventSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedSourcesProbeSummary {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub summary: LibrarySourcesProbeEventSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedMetadataResolutionSummary {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub summary: LibraryMetadataResolutionEventSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedSubtitleDeriveSummary {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub summary: LibrarySubtitleArtifactDeriveEventSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedMediaSourceDeriveSummary {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub summary: LibraryMediaSourceArtifactDeriveEventSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedSubtitleArtifactLifecycle {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub deleted: bool,
    pub artifact: LibrarySubtitleArtifactEventSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedLibraryMetadata {
    pub sequence: u64,
    pub occurred_at_ms: u64,
    pub metadata: LibraryMetadataEventSnapshot,
}

#[derive(Debug, thiserror::Error)]
pub enum LibraryEventHistoryBatchError {
    #[error("GraphQL libraryEventHistory response did not include libraryEventHistory")]
    MissingLibraryEventHistory,
    #[error("invalid library event history payload: {0}")]
    InvalidPayload(#[source] serde_json::Error),
}

#[derive(Debug, Clone)]
pub struct LibraryEventHistoryBatch {
    library_event_history: Value,
    events: Vec<LibraryEventSnapshot>,
}

#[derive(Debug, Default)]
pub struct LibraryProjectionState {
    roots: BTreeMap<String, LibraryRootSummary>,
    root_snapshots: BTreeMap<String, ProjectedLibraryRoot>,
    root_scans: BTreeMap<String, ProjectedRootScanSummary>,
    sources_probe_summary: Option<ProjectedSourcesProbeSummary>,
    metadata_resolution_summary: Option<ProjectedMetadataResolutionSummary>,
    subtitle_artifacts_summary: Option<ProjectedSubtitleDeriveSummary>,
    seek_artifacts_summary: Option<ProjectedMediaSourceDeriveSummary>,
    trickplay_artifacts_summary: Option<ProjectedMediaSourceDeriveSummary>,
    subtitle_artifacts: BTreeMap<String, ProjectedSubtitleArtifactLifecycle>,
    metadata: BTreeMap<String, ProjectedLibraryMetadata>,
    latest_sequence: Option<u64>,
}

impl LibraryEventHistoryBatch {
    pub fn from_graphql_data(data: &Value) -> Result<Self, LibraryEventHistoryBatchError> {
        let library_event_history = data
            .get("libraryEventHistory")
            .cloned()
            .ok_or(LibraryEventHistoryBatchError::MissingLibraryEventHistory)?;
        let events =
            serde_json::from_value::<Vec<LibraryEventSnapshot>>(library_event_history.clone())
                .map_err(LibraryEventHistoryBatchError::InvalidPayload)?;

        Ok(Self {
            library_event_history,
            events,
        })
    }

    pub fn into_parts(self) -> (Value, Vec<LibraryEventSnapshot>) {
        (self.library_event_history, self.events)
    }
}

impl LibraryProjectionState {
    pub fn replace_roots(&mut self, roots: Vec<LibraryRootSummary>) {
        self.roots = roots
            .into_iter()
            .map(|root| (root.id.0.to_string(), root))
            .collect();
    }

    pub fn apply_event(&mut self, event: &EventEnvelope) {
        if event.topic.0 != LIBRARY_ROOT_ADDED_TOPIC {
            return;
        }

        match serde_json::from_value::<LibraryRootAdded>(event.payload.clone()) {
            Ok(payload) => {
                self.roots
                    .insert(payload.root.id.0.to_string(), payload.root);
            }
            Err(error) => {
                warn!(
                    event_id = %event.id,
                    topic = %event.topic.0,
                    "failed to deserialize library projection event: {error}"
                );
            }
        }
    }

    pub fn apply_library_event(&mut self, event: LibraryEventSnapshot) -> bool {
        self.latest_sequence = Some(
            self.latest_sequence
                .map_or(event.sequence, |latest| latest.max(event.sequence)),
        );

        match event.event_kind {
            LibraryEventKindSnapshot::RootAdded
            | LibraryEventKindSnapshot::RootRenamed
            | LibraryEventKindSnapshot::RootPathUpdated
            | LibraryEventKindSnapshot::RootCollectionTypeUpdated
            | LibraryEventKindSnapshot::RootEnabledUpdated => {
                let Some(root) = event.root else {
                    return false;
                };
                self.apply_root_snapshot(
                    event.sequence,
                    event.occurred_at_ms,
                    event.event_kind,
                    root,
                )
            }
            LibraryEventKindSnapshot::RootRemoved => {
                let Some(root_id) = event.root_id else {
                    return false;
                };
                if self
                    .root_snapshots
                    .get(&root_id)
                    .is_some_and(|existing| existing.sequence > event.sequence)
                {
                    return false;
                }
                let removed_root = self.roots.remove(&root_id).is_some();
                let removed_snapshot = self.root_snapshots.remove(&root_id).is_some();
                removed_root || removed_snapshot
            }
            LibraryEventKindSnapshot::RootScanned => {
                let Some(scan) = event.scan else {
                    return false;
                };
                self.apply_scan(event.sequence, event.occurred_at_ms, scan)
            }
            LibraryEventKindSnapshot::SourcesProbed => {
                let Some(summary) = event.sources_probe else {
                    return false;
                };
                Self::apply_optional_summary(
                    &mut self.sources_probe_summary,
                    event.sequence,
                    |summary| summary.sequence,
                    ProjectedSourcesProbeSummary {
                        sequence: event.sequence,
                        occurred_at_ms: event.occurred_at_ms,
                        summary,
                    },
                )
            }
            LibraryEventKindSnapshot::MetadataResolved => {
                let Some(summary) = event.metadata_resolution else {
                    return false;
                };
                Self::apply_optional_summary(
                    &mut self.metadata_resolution_summary,
                    event.sequence,
                    |summary| summary.sequence,
                    ProjectedMetadataResolutionSummary {
                        sequence: event.sequence,
                        occurred_at_ms: event.occurred_at_ms,
                        summary,
                    },
                )
            }
            LibraryEventKindSnapshot::SubtitleArtifactsDerived => {
                let Some(summary) = event.subtitle_artifacts else {
                    return false;
                };
                Self::apply_optional_summary(
                    &mut self.subtitle_artifacts_summary,
                    event.sequence,
                    |summary| summary.sequence,
                    ProjectedSubtitleDeriveSummary {
                        sequence: event.sequence,
                        occurred_at_ms: event.occurred_at_ms,
                        summary,
                    },
                )
            }
            LibraryEventKindSnapshot::SeekArtifactsDerived => {
                let Some(summary) = event.seek_artifacts else {
                    return false;
                };
                Self::apply_optional_summary(
                    &mut self.seek_artifacts_summary,
                    event.sequence,
                    |summary| summary.sequence,
                    ProjectedMediaSourceDeriveSummary {
                        sequence: event.sequence,
                        occurred_at_ms: event.occurred_at_ms,
                        summary,
                    },
                )
            }
            LibraryEventKindSnapshot::TrickplayArtifactsDerived => {
                let Some(summary) = event.trickplay_artifacts else {
                    return false;
                };
                Self::apply_optional_summary(
                    &mut self.trickplay_artifacts_summary,
                    event.sequence,
                    |summary| summary.sequence,
                    ProjectedMediaSourceDeriveSummary {
                        sequence: event.sequence,
                        occurred_at_ms: event.occurred_at_ms,
                        summary,
                    },
                )
            }
            LibraryEventKindSnapshot::SubtitleArtifactUploaded => {
                let Some(artifact) = event.subtitle_artifact_uploaded else {
                    return false;
                };
                self.apply_subtitle_artifact(event.sequence, event.occurred_at_ms, artifact, false)
            }
            LibraryEventKindSnapshot::SubtitleArtifactDeleted => {
                let Some(artifact) = event.subtitle_artifact_deleted else {
                    return false;
                };
                self.apply_subtitle_artifact(event.sequence, event.occurred_at_ms, artifact, true)
            }
            LibraryEventKindSnapshot::MovieMetadataUpdated
            | LibraryEventKindSnapshot::SeriesMetadataUpdated
            | LibraryEventKindSnapshot::SeasonMetadataUpdated
            | LibraryEventKindSnapshot::EpisodeMetadataUpdated => {
                let Some(metadata) = event.metadata else {
                    return false;
                };
                self.apply_metadata(event.sequence, event.occurred_at_ms, metadata)
            }
        }
    }

    pub fn apply_library_events<I>(&mut self, events: I) -> usize
    where
        I: IntoIterator<Item = LibraryEventSnapshot>,
    {
        let mut applied_count = 0;
        for event in events {
            if self.apply_library_event(event) {
                applied_count += 1;
            }
        }
        applied_count
    }

    pub fn len(&self) -> usize {
        self.roots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.roots.is_empty()
    }

    pub fn get(&self, id: &str) -> Option<&LibraryRootSummary> {
        self.roots.get(id)
    }

    pub fn root_snapshot(&self, id: &str) -> Option<&ProjectedLibraryRoot> {
        self.root_snapshots.get(id)
    }

    pub fn root_snapshots(&self) -> impl Iterator<Item = &ProjectedLibraryRoot> {
        self.root_snapshots.values()
    }

    pub fn root_scan(&self, root_id: &str) -> Option<&ProjectedRootScanSummary> {
        self.root_scans.get(root_id)
    }

    pub fn sources_probe_summary(&self) -> Option<&ProjectedSourcesProbeSummary> {
        self.sources_probe_summary.as_ref()
    }

    pub fn metadata_resolution_summary(&self) -> Option<&ProjectedMetadataResolutionSummary> {
        self.metadata_resolution_summary.as_ref()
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

    pub fn metadata(
        &self,
        item_kind: LibraryItemKindSnapshot,
        item_id: &str,
    ) -> Option<&ProjectedLibraryMetadata> {
        self.metadata.get(&metadata_key(item_kind, item_id))
    }

    pub fn latest_sequence(&self) -> Option<u64> {
        self.latest_sequence
    }

    fn apply_root_snapshot(
        &mut self,
        sequence: u64,
        occurred_at_ms: u64,
        event_kind: LibraryEventKindSnapshot,
        root: LibraryRootSnapshot,
    ) -> bool {
        if self
            .root_snapshots
            .get(&root.id)
            .is_some_and(|existing| existing.sequence > sequence)
        {
            return false;
        }
        if let Ok(summary) = library_root_summary_from_snapshot(&root) {
            self.roots.insert(root.id.clone(), summary);
        }
        self.root_snapshots.insert(
            root.id.clone(),
            ProjectedLibraryRoot {
                sequence,
                occurred_at_ms,
                event_kind,
                root,
            },
        );
        true
    }

    fn apply_scan(
        &mut self,
        sequence: u64,
        occurred_at_ms: u64,
        scan: LibraryRootScanEventSnapshot,
    ) -> bool {
        if self
            .root_scans
            .get(&scan.root_id)
            .is_some_and(|existing| existing.sequence > sequence)
        {
            return false;
        }
        self.root_scans.insert(
            scan.root_id.clone(),
            ProjectedRootScanSummary {
                sequence,
                occurred_at_ms,
                scan,
            },
        );
        true
    }

    fn apply_optional_summary<T, F>(
        target: &mut Option<T>,
        sequence: u64,
        sequence_of: F,
        summary: T,
    ) -> bool
    where
        F: Fn(&T) -> u64,
    {
        if target
            .as_ref()
            .is_some_and(|existing| sequence_of(existing) > sequence)
        {
            return false;
        }
        *target = Some(summary);
        true
    }

    fn apply_subtitle_artifact(
        &mut self,
        sequence: u64,
        occurred_at_ms: u64,
        artifact: LibrarySubtitleArtifactEventSnapshot,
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

    fn apply_metadata(
        &mut self,
        sequence: u64,
        occurred_at_ms: u64,
        metadata: LibraryMetadataEventSnapshot,
    ) -> bool {
        let key = metadata_key(metadata.item_kind, &metadata.item_id);
        if self
            .metadata
            .get(&key)
            .is_some_and(|existing| existing.sequence > sequence)
        {
            return false;
        }
        self.metadata.insert(
            key,
            ProjectedLibraryMetadata {
                sequence,
                occurred_at_ms,
                metadata,
            },
        );
        true
    }
}

fn library_root_summary_from_snapshot(
    root: &LibraryRootSnapshot,
) -> Result<LibraryRootSummary, <LibraryId as std::str::FromStr>::Err> {
    Ok(LibraryRootSummary {
        id: root.id.parse()?,
        name: root.name.clone(),
        path: root.path.clone(),
        collection_type: root.collection_type.clone(),
        enabled: root.enabled,
    })
}

fn subtitle_artifact_key(item_id: &str, media_source_id: &str, stream_index: u32) -> String {
    format!("{item_id}|{media_source_id}|{stream_index}")
}

fn metadata_key(item_kind: LibraryItemKindSnapshot, item_id: &str) -> String {
    format!("{item_kind:?}|{item_id}")
}
