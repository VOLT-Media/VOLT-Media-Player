use std::path::PathBuf;

use anyhow::{Result, anyhow, bail};
use serde_json::json;
use volt_model::events::envelope::EventEnvelope;
use volt_model::identity::ids::MediaSourceId;
use volt_model::library::{
    LIBRARY_SEEK_ARTIFACTS_DERIVED_TOPIC, LIBRARY_SUBTITLE_ARTIFACT_DELETED_TOPIC,
    LIBRARY_SUBTITLE_ARTIFACT_UPLOADED_TOPIC, LIBRARY_SUBTITLE_ARTIFACTS_DERIVED_TOPIC,
    LIBRARY_TRICKPLAY_ARTIFACTS_DERIVED_TOPIC, LibraryTrickplayArtifactsDerived,
    MediaSourceAvailability, MediaSourceSummary,
};

use crate::artifacts::model::{
    SeekArtifactRecord, TrickplayArtifactDeriveReport, TrickplayArtifactRecord,
};
use crate::artifacts::service::trickplay_tile_path;
use crate::audit::model::{
    ActionContext, AuditActorRef, AuditCategory, AuditInsertRow, AuditOutcome, AuditResourceRef,
    AuditTargetRef,
};
use crate::authz::model::ActorContext;

use super::{App, MAX_EVENT_HISTORY_LIMIT};

const ARTIFACT_EVENT_TOPICS: [&str; 5] = [
    LIBRARY_SUBTITLE_ARTIFACTS_DERIVED_TOPIC,
    LIBRARY_SUBTITLE_ARTIFACT_UPLOADED_TOPIC,
    LIBRARY_SUBTITLE_ARTIFACT_DELETED_TOPIC,
    LIBRARY_SEEK_ARTIFACTS_DERIVED_TOPIC,
    LIBRARY_TRICKPLAY_ARTIFACTS_DERIVED_TOPIC,
];

impl App {
    pub fn artifact_event_history(
        &self,
        actor: &ActorContext,
        after_sequence: u64,
        limit: u32,
    ) -> Result<Vec<EventEnvelope>> {
        if !actor.is_system && !actor.is_authenticated() {
            bail!("authenticated actor required for artifact events");
        }
        if limit == 0 {
            bail!("event history limit must be positive");
        }
        if limit > MAX_EVENT_HISTORY_LIMIT {
            bail!("event history limit must be at most {MAX_EVENT_HISTORY_LIMIT}");
        }
        self.datastore.event_log_store().list_events_after_topics(
            after_sequence,
            &ARTIFACT_EVENT_TOPICS,
            limit,
        )
    }

    pub fn trickplay_artifact(
        &self,
        actor: &ActorContext,
        item_id: &str,
        media_source_id: Option<MediaSourceId>,
        width: u32,
    ) -> Result<Option<TrickplayArtifactRecord>> {
        let Some(source) = self.artifact_media_source(actor, item_id, media_source_id)? else {
            return Ok(None);
        };
        self.artifacts.ready_trickplay_artifact(source.id, width)
    }

    pub fn seek_artifact(
        &self,
        actor: &ActorContext,
        item_id: &str,
        media_source_id: Option<MediaSourceId>,
    ) -> Result<Option<SeekArtifactRecord>> {
        let Some(source) = self.artifact_media_source(actor, item_id, media_source_id)? else {
            return Ok(None);
        };
        self.artifacts.ready_seek_artifact(source.id)
    }

    pub fn trickplay_tile_path(
        &self,
        actor: &ActorContext,
        item_id: &str,
        media_source_id: Option<MediaSourceId>,
        width: u32,
        index: u32,
    ) -> Result<Option<PathBuf>> {
        let Some(record) = self.trickplay_artifact(actor, item_id, media_source_id, width)? else {
            return Ok(None);
        };
        if index >= record.tile_count {
            return Ok(None);
        }
        let path = trickplay_tile_path(&record, index);
        if !path.is_file() {
            return Ok(None);
        }
        Ok(Some(path))
    }

    pub fn derive_pending_trickplay_artifacts(
        &self,
        actor: &ActorContext,
        limit: u32,
    ) -> Result<TrickplayArtifactDeriveReport> {
        let action_context = self.system_action_context();
        self.derive_pending_trickplay_artifacts_with_action(&action_context, actor, limit)
    }

    pub fn derive_pending_trickplay_artifacts_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        limit: u32,
    ) -> Result<TrickplayArtifactDeriveReport> {
        self.ensure_authorized(
            action_context,
            actor,
            "derive_pending_trickplay_artifacts",
            self.authz.can_manage_library_roots(actor),
        )?;
        let report = self.artifacts.derive_pending_trickplay_artifacts(limit)?;
        let event = self.audit.record_event(
            action_context,
            volt_model::library::LIBRARY_TRICKPLAY_ARTIFACTS_DERIVED_TOPIC,
            &LibraryTrickplayArtifactsDerived {
                attempted_sources: report.attempted_sources,
                ready_sources: report.ready_sources,
                failed_sources: report.failed_sources,
                last_media_source_id: report.last_media_source_id,
            },
            AuditInsertRow {
                category: AuditCategory::Library,
                action: "derive_pending_trickplay_artifacts".to_string(),
                outcome: AuditOutcome::Succeeded,
                origin: action_context.origin,
                actor: AuditActorRef::from_actor(actor),
                resource: Some(AuditResourceRef {
                    kind: "trickplay_artifacts".to_string(),
                    id: "pending".to_string(),
                }),
                target: actor.session_id().map(|session_id| AuditTargetRef {
                    kind: "session".to_string(),
                    id: session_id.to_string(),
                }),
                summary_json: json!({
                    "limit": limit.max(1),
                    "attempted_sources": report.attempted_sources,
                    "ready_sources": report.ready_sources,
                    "failed_sources": report.failed_sources,
                    "last_media_source_id": report.last_media_source_id.map(|id| id.to_string()),
                }),
            },
        )?;
        self.event_bus.publish_committed(event)?;
        Ok(report)
    }

    fn artifact_media_source(
        &self,
        actor: &ActorContext,
        item_id: &str,
        media_source_id: Option<MediaSourceId>,
    ) -> Result<Option<MediaSourceSummary>> {
        if let Some(media_source_id) = media_source_id {
            return self.authorized_artifact_media_source(actor, media_source_id);
        }

        for source in self.library.media_sources_for_item_id(item_id)? {
            if source.availability != MediaSourceAvailability::Available {
                continue;
            }
            self.authz
                .can_browse_library(actor, source.library_root_id)
                .map_err(|error| anyhow!(error.to_string()))?;
            self.ensure_source_age(actor, source.id)?;
            return Ok(Some(source));
        }
        Ok(None)
    }

    fn authorized_artifact_media_source(
        &self,
        actor: &ActorContext,
        media_source_id: MediaSourceId,
    ) -> Result<Option<MediaSourceSummary>> {
        let Some(source) = self.library.media_source(media_source_id)? else {
            return Ok(None);
        };
        if source.availability != MediaSourceAvailability::Available {
            return Ok(None);
        }
        self.authz
            .can_browse_library(actor, source.library_root_id)
            .map_err(|error| anyhow!(error.to_string()))?;
        // Trickplay tiles and subtitles are frames and text from the title itself.
        self.ensure_source_age(actor, source.id)?;
        Ok(Some(source))
    }
}
