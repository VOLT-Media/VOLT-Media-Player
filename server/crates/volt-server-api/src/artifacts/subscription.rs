use std::str::FromStr;
use std::sync::Arc;

use async_graphql::{Context, Subscription};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::wrappers::errors::BroadcastStreamRecvError;
use tracing::warn;
use volt_model::events::envelope::EventEnvelope;
use volt_model::identity::ids::{LibraryId, MediaSourceId};
use volt_model::library::{
    LIBRARY_SEEK_ARTIFACTS_DERIVED_TOPIC, LIBRARY_SUBTITLE_ARTIFACT_DELETED_TOPIC,
    LIBRARY_SUBTITLE_ARTIFACT_UPLOADED_TOPIC, LIBRARY_SUBTITLE_ARTIFACTS_DERIVED_TOPIC,
    LIBRARY_TRICKPLAY_ARTIFACTS_DERIVED_TOPIC, LibrarySeekArtifactsDerived,
    LibrarySubtitleArtifactDeleted, LibrarySubtitleArtifactUploaded,
    LibrarySubtitleArtifactsDerived, LibraryTrickplayArtifactsDerived,
};
use volt_server_core::App;
use volt_server_core::authz::model::ActorContext;

use crate::artifacts::types::{
    ArtifactEventFilterInput, ArtifactEventKindType, ArtifactEventType,
    ArtifactMediaSourceDeriveEventType, ArtifactSubtitleArtifactEventType,
    ArtifactSubtitleDeriveEventType,
};
use crate::context::{app_context, request_actor};
use crate::long::Long;

#[derive(Default)]
pub struct ArtifactsSubscription;

#[Subscription]
impl ArtifactsSubscription {
    async fn artifact_events(
        &self,
        ctx: &Context<'_>,
        filter: Option<ArtifactEventFilterInput>,
    ) -> async_graphql::Result<impl tokio_stream::Stream<Item = ArtifactEventType>> {
        let filter = ArtifactEventFilter::from_input(filter)?;
        let api = app_context(ctx);
        let actor = request_actor(ctx);

        validate_artifact_event_filter(&api.app, actor, &filter)?;
        Ok(artifact_event_stream(
            api.app.clone(),
            actor.clone(),
            filter,
        ))
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ArtifactEventFilter {
    root_id: Option<LibraryId>,
    item_id: Option<String>,
    media_source_id: Option<MediaSourceId>,
}

impl ArtifactEventFilter {
    pub(crate) fn from_input(
        input: Option<ArtifactEventFilterInput>,
    ) -> async_graphql::Result<Self> {
        let input = input.unwrap_or_default();
        Ok(Self {
            root_id: input.root_id.as_deref().map(parse_root_id).transpose()?,
            item_id: input
                .item_id
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty()),
            media_source_id: input
                .media_source_id
                .as_deref()
                .map(parse_media_source_id)
                .transpose()?,
        })
    }
}

pub(crate) fn validate_artifact_event_filter(
    app: &App,
    actor: &ActorContext,
    filter: &ArtifactEventFilter,
) -> async_graphql::Result<()> {
    if !actor.is_system && !actor.is_authenticated() {
        return Err(async_graphql::Error::new(
            "authenticated actor required for artifact events",
        ));
    }

    if let Some(root_id) = filter.root_id
        && !is_visible_root(app, actor, root_id)
    {
        return Err(async_graphql::Error::new("library root not found"));
    }
    Ok(())
}

fn artifact_event_stream(
    app: Arc<App>,
    actor: ActorContext,
    filter: ArtifactEventFilter,
) -> impl tokio_stream::Stream<Item = ArtifactEventType> {
    BroadcastStream::new(app.event_bus().subscribe()).filter_map(move |result| {
        let event = match result {
            Ok(event) => event,
            Err(BroadcastStreamRecvError::Lagged(missed)) => {
                warn!(
                    missed_event_count = missed,
                    "artifact subscription lagged and dropped events"
                );
                return None;
            }
        };
        artifact_event_from_envelope(&app, &actor, &filter, event)
    })
}

pub(crate) fn artifact_event_from_envelope(
    app: &App,
    actor: &ActorContext,
    filter: &ArtifactEventFilter,
    event: EventEnvelope,
) -> Option<ArtifactEventType> {
    let parsed = parse_artifact_event(event)?;
    if !matches_filter(&parsed, filter) {
        return None;
    }

    if let Some(root_id) = parsed.root_id {
        if !is_visible_root(app, actor, root_id) {
            return None;
        }
    } else if !actor.is_system && !actor.is_admin() {
        return None;
    }

    Some(ArtifactEventType {
        sequence: Long(parsed.sequence),
        occurred_at_ms: Long(parsed.occurred_at_ms),
        event_kind: parsed.event_kind,
        root_id: parsed.root_id.map(|id| id.to_string()),
        item_id: parsed.item_id,
        media_source_id: parsed.media_source_id.map(|id| id.to_string()),
        subtitle_artifacts: parsed.subtitle_artifacts,
        subtitle_artifact_uploaded: parsed.subtitle_artifact_uploaded,
        subtitle_artifact_deleted: parsed.subtitle_artifact_deleted,
        seek_artifacts: parsed.seek_artifacts,
        trickplay_artifacts: parsed.trickplay_artifacts,
    })
}

#[derive(Debug)]
struct ParsedArtifactEvent {
    sequence: u64,
    occurred_at_ms: u64,
    event_kind: ArtifactEventKindType,
    root_id: Option<LibraryId>,
    item_id: Option<String>,
    media_source_id: Option<MediaSourceId>,
    subtitle_artifacts: Option<ArtifactSubtitleDeriveEventType>,
    subtitle_artifact_uploaded: Option<ArtifactSubtitleArtifactEventType>,
    subtitle_artifact_deleted: Option<ArtifactSubtitleArtifactEventType>,
    seek_artifacts: Option<ArtifactMediaSourceDeriveEventType>,
    trickplay_artifacts: Option<ArtifactMediaSourceDeriveEventType>,
}

fn parse_artifact_event(event: EventEnvelope) -> Option<ParsedArtifactEvent> {
    let sequence = event.sequence;
    let occurred_at_ms = event.occurred_at.0;
    match event.topic.0.as_str() {
        LIBRARY_SUBTITLE_ARTIFACTS_DERIVED_TOPIC => {
            let payload =
                serde_json::from_value::<LibrarySubtitleArtifactsDerived>(event.payload).ok()?;
            Some(ParsedArtifactEvent {
                sequence,
                occurred_at_ms,
                event_kind: ArtifactEventKindType::SubtitleArtifactsDerived,
                root_id: None,
                item_id: None,
                media_source_id: None,
                subtitle_artifacts: Some(ArtifactSubtitleDeriveEventType {
                    attempted_tracks: payload.attempted_tracks,
                    ready_tracks: payload.ready_tracks,
                    failed_tracks: payload.failed_tracks,
                    last_media_source_id: payload.last_media_source_id.map(|id| id.to_string()),
                }),
                subtitle_artifact_uploaded: None,
                subtitle_artifact_deleted: None,
                seek_artifacts: None,
                trickplay_artifacts: None,
            })
        }
        LIBRARY_SUBTITLE_ARTIFACT_UPLOADED_TOPIC => {
            let payload =
                serde_json::from_value::<LibrarySubtitleArtifactUploaded>(event.payload).ok()?;
            let artifact = subtitle_artifact_event(
                &payload.item_id,
                payload.library_root_id,
                payload.media_source_id,
                payload.stream_index,
            );
            Some(ParsedArtifactEvent {
                sequence,
                occurred_at_ms,
                event_kind: ArtifactEventKindType::SubtitleArtifactUploaded,
                root_id: Some(payload.library_root_id),
                item_id: Some(payload.item_id),
                media_source_id: Some(payload.media_source_id),
                subtitle_artifacts: None,
                subtitle_artifact_uploaded: Some(artifact),
                subtitle_artifact_deleted: None,
                seek_artifacts: None,
                trickplay_artifacts: None,
            })
        }
        LIBRARY_SUBTITLE_ARTIFACT_DELETED_TOPIC => {
            let payload =
                serde_json::from_value::<LibrarySubtitleArtifactDeleted>(event.payload).ok()?;
            let artifact = subtitle_artifact_event(
                &payload.item_id,
                payload.library_root_id,
                payload.media_source_id,
                payload.stream_index,
            );
            Some(ParsedArtifactEvent {
                sequence,
                occurred_at_ms,
                event_kind: ArtifactEventKindType::SubtitleArtifactDeleted,
                root_id: Some(payload.library_root_id),
                item_id: Some(payload.item_id),
                media_source_id: Some(payload.media_source_id),
                subtitle_artifacts: None,
                subtitle_artifact_uploaded: None,
                subtitle_artifact_deleted: Some(artifact),
                seek_artifacts: None,
                trickplay_artifacts: None,
            })
        }
        LIBRARY_SEEK_ARTIFACTS_DERIVED_TOPIC => {
            let payload =
                serde_json::from_value::<LibrarySeekArtifactsDerived>(event.payload).ok()?;
            Some(ParsedArtifactEvent {
                sequence,
                occurred_at_ms,
                event_kind: ArtifactEventKindType::SeekArtifactsDerived,
                root_id: None,
                item_id: None,
                media_source_id: None,
                subtitle_artifacts: None,
                subtitle_artifact_uploaded: None,
                subtitle_artifact_deleted: None,
                seek_artifacts: Some(ArtifactMediaSourceDeriveEventType {
                    attempted_sources: payload.attempted_sources,
                    ready_sources: payload.ready_sources,
                    failed_sources: payload.failed_sources,
                    last_media_source_id: payload.last_media_source_id.map(|id| id.to_string()),
                }),
                trickplay_artifacts: None,
            })
        }
        LIBRARY_TRICKPLAY_ARTIFACTS_DERIVED_TOPIC => {
            let payload =
                serde_json::from_value::<LibraryTrickplayArtifactsDerived>(event.payload).ok()?;
            Some(ParsedArtifactEvent {
                sequence,
                occurred_at_ms,
                event_kind: ArtifactEventKindType::TrickplayArtifactsDerived,
                root_id: None,
                item_id: None,
                media_source_id: None,
                subtitle_artifacts: None,
                subtitle_artifact_uploaded: None,
                subtitle_artifact_deleted: None,
                seek_artifacts: None,
                trickplay_artifacts: Some(ArtifactMediaSourceDeriveEventType {
                    attempted_sources: payload.attempted_sources,
                    ready_sources: payload.ready_sources,
                    failed_sources: payload.failed_sources,
                    last_media_source_id: payload.last_media_source_id.map(|id| id.to_string()),
                }),
            })
        }
        _ => None,
    }
}

fn subtitle_artifact_event(
    item_id: &str,
    library_root_id: LibraryId,
    media_source_id: MediaSourceId,
    stream_index: u32,
) -> ArtifactSubtitleArtifactEventType {
    ArtifactSubtitleArtifactEventType {
        item_id: item_id.to_string(),
        library_root_id: library_root_id.to_string(),
        media_source_id: media_source_id.to_string(),
        stream_index,
    }
}

fn matches_filter(parsed: &ParsedArtifactEvent, filter: &ArtifactEventFilter) -> bool {
    if filter
        .root_id
        .is_some_and(|root_id| parsed.root_id != Some(root_id))
    {
        return false;
    }
    if filter
        .media_source_id
        .is_some_and(|media_source_id| parsed.media_source_id != Some(media_source_id))
    {
        return false;
    }
    if let Some(item_id) = filter.item_id.as_deref()
        && parsed.item_id.as_deref() != Some(item_id)
    {
        return false;
    }
    true
}

fn is_visible_root(app: &App, actor: &ActorContext, root_id: LibraryId) -> bool {
    let Ok(roots) = app.library_roots(actor) else {
        return false;
    };
    roots.into_iter().any(|root| root.id == root_id)
}

fn parse_root_id(value: &str) -> async_graphql::Result<LibraryId> {
    LibraryId::from_str(value.trim()).map_err(|error| async_graphql::Error::new(error.to_string()))
}

fn parse_media_source_id(value: &str) -> async_graphql::Result<MediaSourceId> {
    MediaSourceId::from_str(value.trim())
        .map_err(|error| async_graphql::Error::new(error.to_string()))
}
