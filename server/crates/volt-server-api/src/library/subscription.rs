use std::str::FromStr;

use async_graphql::{Context, Subscription};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::wrappers::errors::BroadcastStreamRecvError;
use tracing::warn;
use volt_model::events::envelope::EventEnvelope;
use volt_model::identity::ids::LibraryId;
use volt_model::library::{
    EpisodeMetadataUpdated, LIBRARY_EPISODE_METADATA_UPDATED_TOPIC,
    LIBRARY_METADATA_RESOLVED_TOPIC, LIBRARY_MOVIE_METADATA_UPDATED_TOPIC,
    LIBRARY_ROOT_ADDED_TOPIC, LIBRARY_ROOT_COLLECTION_TYPE_UPDATED_TOPIC,
    LIBRARY_ROOT_ENABLED_UPDATED_TOPIC, LIBRARY_ROOT_PATH_UPDATED_TOPIC,
    LIBRARY_ROOT_REMOVED_TOPIC, LIBRARY_ROOT_RENAMED_TOPIC, LIBRARY_ROOT_SCANNED_TOPIC,
    LIBRARY_SEASON_METADATA_UPDATED_TOPIC, LIBRARY_SEEK_ARTIFACTS_DERIVED_TOPIC,
    LIBRARY_SERIES_METADATA_UPDATED_TOPIC, LIBRARY_SOURCES_PROBED_TOPIC,
    LIBRARY_SUBTITLE_ARTIFACT_DELETED_TOPIC, LIBRARY_SUBTITLE_ARTIFACT_UPLOADED_TOPIC,
    LIBRARY_SUBTITLE_ARTIFACTS_DERIVED_TOPIC, LIBRARY_TRICKPLAY_ARTIFACTS_DERIVED_TOPIC,
    LibraryMetadataResolved, LibraryRootAdded, LibraryRootCollectionTypeUpdated,
    LibraryRootEnabledUpdated, LibraryRootPathUpdated, LibraryRootRemoved, LibraryRootRenamed,
    LibraryRootScanned, LibraryRootSummary, LibrarySeekArtifactsDerived, LibrarySourcesProbed,
    LibrarySubtitleArtifactDeleted, LibrarySubtitleArtifactUploaded,
    LibrarySubtitleArtifactsDerived, LibraryTrickplayArtifactsDerived, MovieMetadataUpdated,
    SeasonMetadataUpdated, SeriesMetadataUpdated,
};
use volt_server_core::App;
use volt_server_core::authz::model::ActorContext;

use crate::context::{app_context, request_actor};
use crate::library::types::{
    LibraryEventFilterInput, LibraryEventKindType, LibraryEventType, LibraryItemKindType,
    LibraryMediaSourceArtifactDeriveEventType, LibraryMetadataEventType,
    LibraryMetadataResolutionEventType, LibraryRootScanEventType, LibrarySourcesProbeEventType,
    LibrarySubtitleArtifactDeletedEventType, LibrarySubtitleArtifactDeriveEventType,
    LibrarySubtitleArtifactUploadedEventType, MetadataExternalRefType,
};
use crate::long::Long;

#[derive(Default)]
pub struct LibrarySubscription;

#[Subscription]
impl LibrarySubscription {
    async fn library_events(
        &self,
        ctx: &Context<'_>,
        filter: Option<LibraryEventFilterInput>,
    ) -> async_graphql::Result<impl tokio_stream::Stream<Item = LibraryEventType>> {
        let filter = LibraryEventFilter::from_input(filter)?;
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let initially_visible_root_ids = validate_library_event_filter(&api.app, actor, &filter)?;
        Ok(library_event_stream(
            api.app.clone(),
            actor.clone(),
            filter,
            initially_visible_root_ids,
        ))
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct LibraryEventFilter {
    root_id: Option<LibraryId>,
}

impl LibraryEventFilter {
    pub(crate) fn from_input(
        input: Option<LibraryEventFilterInput>,
    ) -> async_graphql::Result<Self> {
        let input = input.unwrap_or_default();
        Ok(Self {
            root_id: input.root_id.as_deref().map(parse_root_id).transpose()?,
        })
    }
}

pub(crate) fn validate_library_event_filter(
    app: &App,
    actor: &ActorContext,
    filter: &LibraryEventFilter,
) -> async_graphql::Result<Vec<LibraryId>> {
    if !actor.is_system && !actor.is_authenticated() {
        return Err(async_graphql::Error::new(
            "authenticated actor required for library events",
        ));
    }

    let visible_roots = visible_roots(app, actor)?;
    let visible_root_ids = visible_roots
        .into_iter()
        .map(|root| root.id)
        .collect::<Vec<_>>();
    if let Some(root_id) = filter.root_id
        && !visible_root_ids.contains(&root_id)
    {
        return Err(async_graphql::Error::new("library root not found"));
    }
    Ok(visible_root_ids)
}

fn library_event_stream(
    app: std::sync::Arc<App>,
    actor: ActorContext,
    filter: LibraryEventFilter,
    initially_visible_root_ids: Vec<LibraryId>,
) -> impl tokio_stream::Stream<Item = LibraryEventType> {
    BroadcastStream::new(app.event_bus().subscribe()).filter_map(move |result| {
        let event = match result {
            Ok(event) => event,
            Err(BroadcastStreamRecvError::Lagged(missed)) => {
                warn!(
                    missed_event_count = missed,
                    "library subscription lagged and dropped events"
                );
                return None;
            }
        };
        library_event_from_envelope(
            &app,
            &actor,
            filter,
            initially_visible_root_ids.as_slice(),
            event,
        )
    })
}

pub(crate) fn library_event_from_envelope(
    app: &App,
    actor: &ActorContext,
    filter: LibraryEventFilter,
    initially_visible_root_ids: &[LibraryId],
    event: EventEnvelope,
) -> Option<LibraryEventType> {
    let parsed = parse_library_event(event)?;
    if filter
        .root_id
        .is_some_and(|root_id| parsed.root_id != Some(root_id))
    {
        return None;
    }

    let current_visible_root = parsed
        .root_id
        .and_then(|root_id| visible_root(app, actor, root_id));
    if let Some(root_id) = parsed.root_id {
        let root_removed_visible_to_actor = parsed.event_kind == LibraryEventKindType::RootRemoved
            && (actor.is_system
                || actor.is_admin()
                || initially_visible_root_ids.contains(&root_id));
        if current_visible_root.is_none() && !root_removed_visible_to_actor {
            return None;
        }
    } else if !actor.is_system && !actor.is_admin() {
        return None;
    }

    // Metadata events carry titles and synopses, so apply the profile's viewing
    // rule just like catalog reads do.
    if let Some(metadata) = parsed.metadata.as_ref() {
        let item_ref = match metadata.item_kind {
            crate::library::types::LibraryItemKindType::Movie => {
                Some(format!("movie:{}", metadata.item_id))
            }
            crate::library::types::LibraryItemKindType::Series => {
                Some(format!("series:{}", metadata.item_id))
            }
            crate::library::types::LibraryItemKindType::Season => metadata
                .series_id
                .as_ref()
                .map(|series_id| format!("series:{series_id}")),
            crate::library::types::LibraryItemKindType::Episode => {
                Some(format!("episode:{}", metadata.item_id))
            }
        };
        match item_ref {
            Some(item_ref) if app.item_allowed_for_actor(actor, &item_ref) => {}
            _ if actor.is_system || actor.is_admin() => {}
            _ => return None,
        }
    }

    Some(LibraryEventType {
        sequence: Long(parsed.sequence),
        occurred_at_ms: Long(parsed.occurred_at_ms),
        event_kind: parsed.event_kind,
        root_id: parsed.root_id.map(|root_id| root_id.to_string()),
        root: current_visible_root
            .or(parsed.root)
            .map(crate::library::types::LibraryRootType::from),
        previous_name: parsed.previous_name,
        previous_path: parsed
            .previous_path
            .filter(|_| app.may_see_file_locations(actor)),
        previous_collection_type: parsed.previous_collection_type,
        previous_enabled: parsed.previous_enabled,
        scan: parsed.scan,
        sources_probe: parsed.sources_probe,
        metadata_resolution: parsed.metadata_resolution,
        subtitle_artifacts: parsed.subtitle_artifacts,
        subtitle_artifact_uploaded: parsed.subtitle_artifact_uploaded,
        subtitle_artifact_deleted: parsed.subtitle_artifact_deleted,
        seek_artifacts: parsed.seek_artifacts,
        trickplay_artifacts: parsed.trickplay_artifacts,
        metadata: parsed.metadata,
    })
}

#[derive(Debug)]
struct ParsedLibraryEvent {
    sequence: u64,
    occurred_at_ms: u64,
    event_kind: LibraryEventKindType,
    root_id: Option<LibraryId>,
    root: Option<LibraryRootSummary>,
    previous_name: Option<String>,
    previous_path: Option<String>,
    previous_collection_type: Option<String>,
    previous_enabled: Option<bool>,
    scan: Option<LibraryRootScanEventType>,
    sources_probe: Option<LibrarySourcesProbeEventType>,
    metadata_resolution: Option<LibraryMetadataResolutionEventType>,
    subtitle_artifacts: Option<LibrarySubtitleArtifactDeriveEventType>,
    subtitle_artifact_uploaded: Option<LibrarySubtitleArtifactUploadedEventType>,
    subtitle_artifact_deleted: Option<LibrarySubtitleArtifactDeletedEventType>,
    seek_artifacts: Option<LibraryMediaSourceArtifactDeriveEventType>,
    trickplay_artifacts: Option<LibraryMediaSourceArtifactDeriveEventType>,
    metadata: Option<LibraryMetadataEventType>,
}

fn parse_library_event(event: EventEnvelope) -> Option<ParsedLibraryEvent> {
    let sequence = event.sequence;
    let occurred_at_ms = event.occurred_at.0;
    match event.topic.0.as_str() {
        LIBRARY_ROOT_ADDED_TOPIC => {
            let payload = serde_json::from_value::<LibraryRootAdded>(event.payload).ok()?;
            root_event(
                sequence,
                occurred_at_ms,
                LibraryEventKindType::RootAdded,
                payload.root,
            )
        }
        LIBRARY_ROOT_REMOVED_TOPIC => {
            let payload = serde_json::from_value::<LibraryRootRemoved>(event.payload).ok()?;
            root_event(
                sequence,
                occurred_at_ms,
                LibraryEventKindType::RootRemoved,
                payload.root,
            )
        }
        LIBRARY_ROOT_RENAMED_TOPIC => {
            let payload = serde_json::from_value::<LibraryRootRenamed>(event.payload).ok()?;
            Some(ParsedLibraryEvent {
                previous_name: Some(payload.previous_name),
                ..root_event(
                    sequence,
                    occurred_at_ms,
                    LibraryEventKindType::RootRenamed,
                    payload.root,
                )?
            })
        }
        LIBRARY_ROOT_PATH_UPDATED_TOPIC => {
            let payload = serde_json::from_value::<LibraryRootPathUpdated>(event.payload).ok()?;
            Some(ParsedLibraryEvent {
                previous_path: Some(payload.previous_path),
                ..root_event(
                    sequence,
                    occurred_at_ms,
                    LibraryEventKindType::RootPathUpdated,
                    payload.root,
                )?
            })
        }
        LIBRARY_ROOT_COLLECTION_TYPE_UPDATED_TOPIC => {
            let payload =
                serde_json::from_value::<LibraryRootCollectionTypeUpdated>(event.payload).ok()?;
            Some(ParsedLibraryEvent {
                previous_collection_type: payload.previous_collection_type,
                ..root_event(
                    sequence,
                    occurred_at_ms,
                    LibraryEventKindType::RootCollectionTypeUpdated,
                    payload.root,
                )?
            })
        }
        LIBRARY_ROOT_ENABLED_UPDATED_TOPIC => {
            let payload =
                serde_json::from_value::<LibraryRootEnabledUpdated>(event.payload).ok()?;
            Some(ParsedLibraryEvent {
                previous_enabled: Some(payload.previous_enabled),
                ..root_event(
                    sequence,
                    occurred_at_ms,
                    LibraryEventKindType::RootEnabledUpdated,
                    payload.root,
                )?
            })
        }
        LIBRARY_ROOT_SCANNED_TOPIC => {
            let payload = serde_json::from_value::<LibraryRootScanned>(event.payload).ok()?;
            Some(ParsedLibraryEvent {
                sequence,
                occurred_at_ms,
                event_kind: LibraryEventKindType::RootScanned,
                root_id: Some(payload.root_id),
                root: None,
                previous_name: None,
                previous_path: None,
                previous_collection_type: None,
                previous_enabled: None,
                scan: Some(LibraryRootScanEventType {
                    root_id: payload.root_id.to_string(),
                    discovered_sources: payload.discovered_sources,
                    moved_sources: payload.moved_sources,
                    changed_sources: payload.changed_sources,
                    unavailable_sources: payload.unavailable_sources,
                    unchanged_sources: payload.unchanged_sources,
                    pending_probe_sources: payload.pending_probe_sources,
                }),
                sources_probe: None,
                metadata_resolution: None,
                subtitle_artifacts: None,
                subtitle_artifact_uploaded: None,
                subtitle_artifact_deleted: None,
                seek_artifacts: None,
                trickplay_artifacts: None,
                metadata: None,
            })
        }
        LIBRARY_SOURCES_PROBED_TOPIC => {
            let payload = serde_json::from_value::<LibrarySourcesProbed>(event.payload).ok()?;
            Some(ParsedLibraryEvent {
                sequence,
                occurred_at_ms,
                event_kind: LibraryEventKindType::SourcesProbed,
                root_id: None,
                root: None,
                previous_name: None,
                previous_path: None,
                previous_collection_type: None,
                previous_enabled: None,
                scan: None,
                sources_probe: Some(LibrarySourcesProbeEventType {
                    attempted_sources: payload.attempted_sources,
                    succeeded_sources: payload.succeeded_sources,
                    failed_sources: payload.failed_sources,
                    last_probed_source_id: payload.last_probed_source_id.map(|id| id.to_string()),
                }),
                metadata_resolution: None,
                subtitle_artifacts: None,
                subtitle_artifact_uploaded: None,
                subtitle_artifact_deleted: None,
                seek_artifacts: None,
                trickplay_artifacts: None,
                metadata: None,
            })
        }
        LIBRARY_METADATA_RESOLVED_TOPIC => {
            let payload = serde_json::from_value::<LibraryMetadataResolved>(event.payload).ok()?;
            Some(ParsedLibraryEvent {
                sequence,
                occurred_at_ms,
                event_kind: LibraryEventKindType::MetadataResolved,
                root_id: None,
                root: None,
                previous_name: None,
                previous_path: None,
                previous_collection_type: None,
                previous_enabled: None,
                scan: None,
                sources_probe: None,
                metadata_resolution: Some(LibraryMetadataResolutionEventType {
                    attempted_candidates: payload.attempted_candidates,
                    resolved_movies: payload.resolved_movies,
                    resolved_episodes: payload.resolved_episodes,
                    failed_candidates: payload.failed_candidates,
                    smg_enriched_movies: payload.smg_enriched_movies,
                    smg_enriched_episodes: payload.smg_enriched_episodes,
                    local_fallback_movies: payload.local_fallback_movies,
                    local_fallback_episodes: payload.local_fallback_episodes,
                    provider_misses: payload.provider_misses,
                    provider_ambiguities: payload.provider_ambiguities,
                    provider_errors: payload.provider_errors,
                    batch_search_requests_sent: payload.batch_search_requests_sent,
                    detail_hydrations_sent: payload.detail_hydrations_sent,
                    last_candidate_id: payload.last_candidate_id.map(|id| id.to_string()),
                }),
                subtitle_artifacts: None,
                subtitle_artifact_uploaded: None,
                subtitle_artifact_deleted: None,
                seek_artifacts: None,
                trickplay_artifacts: None,
                metadata: None,
            })
        }
        LIBRARY_SUBTITLE_ARTIFACTS_DERIVED_TOPIC => {
            let payload =
                serde_json::from_value::<LibrarySubtitleArtifactsDerived>(event.payload).ok()?;
            Some(ParsedLibraryEvent {
                sequence,
                occurred_at_ms,
                event_kind: LibraryEventKindType::SubtitleArtifactsDerived,
                root_id: None,
                root: None,
                previous_name: None,
                previous_path: None,
                previous_collection_type: None,
                previous_enabled: None,
                scan: None,
                sources_probe: None,
                metadata_resolution: None,
                subtitle_artifacts: Some(LibrarySubtitleArtifactDeriveEventType {
                    attempted_tracks: payload.attempted_tracks,
                    ready_tracks: payload.ready_tracks,
                    failed_tracks: payload.failed_tracks,
                    last_media_source_id: payload.last_media_source_id.map(|id| id.to_string()),
                }),
                subtitle_artifact_uploaded: None,
                subtitle_artifact_deleted: None,
                seek_artifacts: None,
                trickplay_artifacts: None,
                metadata: None,
            })
        }
        LIBRARY_SUBTITLE_ARTIFACT_UPLOADED_TOPIC => {
            let payload =
                serde_json::from_value::<LibrarySubtitleArtifactUploaded>(event.payload).ok()?;
            Some(ParsedLibraryEvent {
                sequence,
                occurred_at_ms,
                event_kind: LibraryEventKindType::SubtitleArtifactUploaded,
                root_id: Some(payload.library_root_id),
                root: None,
                previous_name: None,
                previous_path: None,
                previous_collection_type: None,
                previous_enabled: None,
                scan: None,
                sources_probe: None,
                metadata_resolution: None,
                subtitle_artifacts: None,
                subtitle_artifact_uploaded: Some(LibrarySubtitleArtifactUploadedEventType {
                    item_id: payload.item_id,
                    library_root_id: payload.library_root_id.to_string(),
                    media_source_id: payload.media_source_id.to_string(),
                    stream_index: payload.stream_index,
                }),
                subtitle_artifact_deleted: None,
                seek_artifacts: None,
                trickplay_artifacts: None,
                metadata: None,
            })
        }
        LIBRARY_SUBTITLE_ARTIFACT_DELETED_TOPIC => {
            let payload =
                serde_json::from_value::<LibrarySubtitleArtifactDeleted>(event.payload).ok()?;
            Some(ParsedLibraryEvent {
                sequence,
                occurred_at_ms,
                event_kind: LibraryEventKindType::SubtitleArtifactDeleted,
                root_id: Some(payload.library_root_id),
                root: None,
                previous_name: None,
                previous_path: None,
                previous_collection_type: None,
                previous_enabled: None,
                scan: None,
                sources_probe: None,
                metadata_resolution: None,
                subtitle_artifacts: None,
                subtitle_artifact_uploaded: None,
                subtitle_artifact_deleted: Some(LibrarySubtitleArtifactDeletedEventType {
                    item_id: payload.item_id,
                    library_root_id: payload.library_root_id.to_string(),
                    media_source_id: payload.media_source_id.to_string(),
                    stream_index: payload.stream_index,
                }),
                seek_artifacts: None,
                trickplay_artifacts: None,
                metadata: None,
            })
        }
        LIBRARY_SEEK_ARTIFACTS_DERIVED_TOPIC => {
            let payload =
                serde_json::from_value::<LibrarySeekArtifactsDerived>(event.payload).ok()?;
            Some(ParsedLibraryEvent {
                sequence,
                occurred_at_ms,
                event_kind: LibraryEventKindType::SeekArtifactsDerived,
                root_id: None,
                root: None,
                previous_name: None,
                previous_path: None,
                previous_collection_type: None,
                previous_enabled: None,
                scan: None,
                sources_probe: None,
                metadata_resolution: None,
                subtitle_artifacts: None,
                subtitle_artifact_uploaded: None,
                subtitle_artifact_deleted: None,
                seek_artifacts: Some(LibraryMediaSourceArtifactDeriveEventType {
                    attempted_sources: payload.attempted_sources,
                    ready_sources: payload.ready_sources,
                    failed_sources: payload.failed_sources,
                    last_media_source_id: payload.last_media_source_id.map(|id| id.to_string()),
                }),
                trickplay_artifacts: None,
                metadata: None,
            })
        }
        LIBRARY_TRICKPLAY_ARTIFACTS_DERIVED_TOPIC => {
            let payload =
                serde_json::from_value::<LibraryTrickplayArtifactsDerived>(event.payload).ok()?;
            Some(ParsedLibraryEvent {
                sequence,
                occurred_at_ms,
                event_kind: LibraryEventKindType::TrickplayArtifactsDerived,
                root_id: None,
                root: None,
                previous_name: None,
                previous_path: None,
                previous_collection_type: None,
                previous_enabled: None,
                scan: None,
                sources_probe: None,
                metadata_resolution: None,
                subtitle_artifacts: None,
                subtitle_artifact_uploaded: None,
                subtitle_artifact_deleted: None,
                seek_artifacts: None,
                trickplay_artifacts: Some(LibraryMediaSourceArtifactDeriveEventType {
                    attempted_sources: payload.attempted_sources,
                    ready_sources: payload.ready_sources,
                    failed_sources: payload.failed_sources,
                    last_media_source_id: payload.last_media_source_id.map(|id| id.to_string()),
                }),
                metadata: None,
            })
        }
        LIBRARY_MOVIE_METADATA_UPDATED_TOPIC => {
            let payload = serde_json::from_value::<MovieMetadataUpdated>(event.payload).ok()?;
            Some(ParsedLibraryEvent {
                sequence,
                occurred_at_ms,
                event_kind: LibraryEventKindType::MovieMetadataUpdated,
                root_id: Some(payload.library_root_id),
                root: None,
                previous_name: None,
                previous_path: None,
                previous_collection_type: None,
                previous_enabled: None,
                scan: None,
                sources_probe: None,
                metadata_resolution: None,
                subtitle_artifacts: None,
                subtitle_artifact_uploaded: None,
                subtitle_artifact_deleted: None,
                seek_artifacts: None,
                trickplay_artifacts: None,
                metadata: Some(LibraryMetadataEventType {
                    item_kind: LibraryItemKindType::Movie,
                    item_id: payload.movie_id.to_string(),
                    series_id: None,
                    season_id: None,
                    library_root_id: payload.library_root_id.to_string(),
                    title: payload.title,
                    sort_title: payload.sort_title,
                    summary: payload.summary,
                    release_year: payload.release_year,
                    year: None,
                    season_number: None,
                    episode_number: None,
                    aired_on: None,
                    first_aired_on: None,
                    backdrop_url: None,
                    poster_url: payload.poster_url,
                    metadata_complete: Some(payload.metadata_complete),
                    external_refs: payload
                        .external_refs
                        .into_iter()
                        .map(MetadataExternalRefType::from)
                        .collect(),
                    genres: payload.genres,
                }),
            })
        }
        LIBRARY_SERIES_METADATA_UPDATED_TOPIC => {
            let payload = serde_json::from_value::<SeriesMetadataUpdated>(event.payload).ok()?;
            Some(ParsedLibraryEvent {
                sequence,
                occurred_at_ms,
                event_kind: LibraryEventKindType::SeriesMetadataUpdated,
                root_id: Some(payload.library_root_id),
                root: None,
                previous_name: None,
                previous_path: None,
                previous_collection_type: None,
                previous_enabled: None,
                scan: None,
                sources_probe: None,
                metadata_resolution: None,
                subtitle_artifacts: None,
                subtitle_artifact_uploaded: None,
                subtitle_artifact_deleted: None,
                seek_artifacts: None,
                trickplay_artifacts: None,
                metadata: Some(LibraryMetadataEventType {
                    item_kind: LibraryItemKindType::Series,
                    item_id: payload.series_id.to_string(),
                    series_id: Some(payload.series_id.to_string()),
                    season_id: None,
                    library_root_id: payload.library_root_id.to_string(),
                    title: payload.title,
                    sort_title: payload.sort_title,
                    summary: payload.summary,
                    release_year: None,
                    year: payload.year,
                    season_number: None,
                    episode_number: None,
                    aired_on: None,
                    first_aired_on: payload.first_aired_on,
                    backdrop_url: None,
                    poster_url: payload.poster_url,
                    metadata_complete: Some(payload.metadata_complete),
                    external_refs: payload
                        .external_refs
                        .into_iter()
                        .map(MetadataExternalRefType::from)
                        .collect(),
                    genres: None,
                }),
            })
        }
        LIBRARY_SEASON_METADATA_UPDATED_TOPIC => {
            let payload = serde_json::from_value::<SeasonMetadataUpdated>(event.payload).ok()?;
            Some(ParsedLibraryEvent {
                sequence,
                occurred_at_ms,
                event_kind: LibraryEventKindType::SeasonMetadataUpdated,
                root_id: Some(payload.library_root_id),
                root: None,
                previous_name: None,
                previous_path: None,
                previous_collection_type: None,
                previous_enabled: None,
                scan: None,
                sources_probe: None,
                metadata_resolution: None,
                subtitle_artifacts: None,
                subtitle_artifact_uploaded: None,
                subtitle_artifact_deleted: None,
                seek_artifacts: None,
                trickplay_artifacts: None,
                metadata: Some(LibraryMetadataEventType {
                    item_kind: LibraryItemKindType::Season,
                    item_id: payload.season_id.to_string(),
                    series_id: Some(payload.series_id.to_string()),
                    season_id: Some(payload.season_id.to_string()),
                    library_root_id: payload.library_root_id.to_string(),
                    title: payload.title,
                    sort_title: None,
                    summary: None,
                    release_year: None,
                    year: None,
                    season_number: Some(payload.season_number),
                    episode_number: None,
                    aired_on: None,
                    first_aired_on: None,
                    backdrop_url: None,
                    poster_url: None,
                    metadata_complete: None,
                    external_refs: payload
                        .external_refs
                        .into_iter()
                        .map(MetadataExternalRefType::from)
                        .collect(),
                    genres: None,
                }),
            })
        }
        LIBRARY_EPISODE_METADATA_UPDATED_TOPIC => {
            let payload = serde_json::from_value::<EpisodeMetadataUpdated>(event.payload).ok()?;
            Some(ParsedLibraryEvent {
                sequence,
                occurred_at_ms,
                event_kind: LibraryEventKindType::EpisodeMetadataUpdated,
                root_id: Some(payload.library_root_id),
                root: None,
                previous_name: None,
                previous_path: None,
                previous_collection_type: None,
                previous_enabled: None,
                scan: None,
                sources_probe: None,
                metadata_resolution: None,
                subtitle_artifacts: None,
                subtitle_artifact_uploaded: None,
                subtitle_artifact_deleted: None,
                seek_artifacts: None,
                trickplay_artifacts: None,
                metadata: Some(LibraryMetadataEventType {
                    item_kind: LibraryItemKindType::Episode,
                    item_id: payload.episode_id.to_string(),
                    series_id: Some(payload.series_id.to_string()),
                    season_id: Some(payload.season_id.to_string()),
                    library_root_id: payload.library_root_id.to_string(),
                    title: payload.title,
                    sort_title: None,
                    summary: payload.summary,
                    release_year: None,
                    year: None,
                    season_number: None,
                    episode_number: Some(payload.episode_number),
                    aired_on: payload.aired_on,
                    first_aired_on: None,
                    backdrop_url: None,
                    poster_url: None,
                    metadata_complete: Some(payload.metadata_complete),
                    external_refs: payload
                        .external_refs
                        .into_iter()
                        .map(MetadataExternalRefType::from)
                        .collect(),
                    genres: None,
                }),
            })
        }
        _ => None,
    }
}

fn root_event(
    sequence: u64,
    occurred_at_ms: u64,
    event_kind: LibraryEventKindType,
    root: LibraryRootSummary,
) -> Option<ParsedLibraryEvent> {
    Some(ParsedLibraryEvent {
        sequence,
        occurred_at_ms,
        event_kind,
        root_id: Some(root.id),
        root: Some(root),
        previous_name: None,
        previous_path: None,
        previous_collection_type: None,
        previous_enabled: None,
        scan: None,
        sources_probe: None,
        metadata_resolution: None,
        subtitle_artifacts: None,
        subtitle_artifact_uploaded: None,
        subtitle_artifact_deleted: None,
        seek_artifacts: None,
        trickplay_artifacts: None,
        metadata: None,
    })
}

fn visible_roots(
    app: &App,
    actor: &ActorContext,
) -> async_graphql::Result<Vec<LibraryRootSummary>> {
    app.library_roots(actor)
        .map_err(|error| async_graphql::Error::new(error.to_string()))
}

fn visible_root(app: &App, actor: &ActorContext, root_id: LibraryId) -> Option<LibraryRootSummary> {
    app.library_roots(actor)
        .ok()?
        .into_iter()
        .find(|root| root.id == root_id)
}

fn parse_root_id(value: &str) -> async_graphql::Result<LibraryId> {
    LibraryId::from_str(value.trim()).map_err(|error| async_graphql::Error::new(error.to_string()))
}
