use anyhow::{Result, anyhow};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use serde_json::json;
use volt_model::common::time::TimestampMs;
use volt_model::events::envelope::EventEnvelope;
use volt_model::identity::ids::{
    LibraryId, MediaSourceId, PlaybackSessionId, SessionId, StreamLeaseId, UserId,
};
use volt_model::identity::ids::{EpisodeId, MovieId};
use volt_model::library::{
    LibraryItemKind,
    LIBRARY_SUBTITLE_ARTIFACT_DELETED_TOPIC, LIBRARY_SUBTITLE_ARTIFACT_UPLOADED_TOPIC,
    LibrarySubtitleArtifactDeleted, LibrarySubtitleArtifactUploaded, MediaSourceAvailability,
    MediaSourceSummary,
};
use volt_model::playback::{
    PLAYBACK_BOOKMARK_UPDATED_TOPIC, PLAYBACK_ENDED_TOPIC, PLAYBACK_PROGRESS_REPORTED_TOPIC,
    PLAYBACK_SEEKED_TOPIC, PLAYBACK_STARTED_TOPIC,
    capability::PlaybackCapability,
    model::{
        EndPlaybackSessionInput, PingPlaybackSessionInput, PlayableVersion, PlaybackBookmark,
        PlaybackDecision, PlaybackDecisionInput, PlaybackItemKind, PlaybackProfile,
        PlaybackProgressInput, SeekPlaybackInput,
        StartPlaybackForPlayableInput, StartPlaybackInput,
    },
    session::{
        ActivePlaybackSession, PlaybackBookmarkUpdated, PlaybackEnded, PlaybackProgressReported,
        PlaybackSeekPayload, PlaybackSeeked, PlaybackSession, PlaybackStartPayload,
        PlaybackStarted,
    },
};

use crate::artifacts::model::SubtitleArtifactSummary;
use crate::artifacts::service::ExternalSubtitleUpload;
use crate::audit::model::{
    ActionContext, AuditActorRef, AuditCategory, AuditInsertRow, AuditOutcome, AuditResourceRef,
    AuditTargetRef,
};
use crate::authz::model::ActorContext;
use crate::personalization::model::{PersonalizedItemKind, PersonalizedItemRef};
use crate::playback::service::{
    DirectLeaseAccess, HlsLeaseAccess, LeaseAccessError, ResolvedPlaybackItem,
    SubtitleLeaseAccess,
};
use crate::library::record::MediaSourceRecord;

use super::{App, MAX_EVENT_HISTORY_LIMIT};

fn playback_user(actor: &ActorContext) -> Result<UserId> {
    actor
        .user_id()
        .ok_or_else(|| anyhow!("authenticated user required for playback"))
}

const PLAYBACK_EVENT_TOPICS: [&str; 4] = [
    PLAYBACK_STARTED_TOPIC,
    PLAYBACK_PROGRESS_REPORTED_TOPIC,
    PLAYBACK_SEEKED_TOPIC,
    PLAYBACK_ENDED_TOPIC,
];
const PLAYBACK_BOOKMARK_EVENT_TOPICS: [&str; 1] = [PLAYBACK_BOOKMARK_UPDATED_TOPIC];

#[derive(Debug, Clone)]
pub struct UploadSubtitleInput {
    pub language: String,
    pub format: String,
    pub is_forced: bool,
    pub is_hearing_impaired: bool,
    pub data: String,
}

impl App {
    pub fn subtitle_artifacts(
        &self,
        actor: &ActorContext,
        item_id: &str,
    ) -> Result<Vec<SubtitleArtifactSummary>> {
        self.ensure_media_age(actor,item_id)?;
        let sources = self.library.media_sources_for_item_id(item_id)?;
        let mut artifacts = Vec::new();
        for source in sources {
            self.authz
                .can_browse_library(actor, source.library_root_id)
                .map_err(|error| anyhow!(error.to_string()))?;
            artifacts.extend(self.artifacts.subtitle_artifacts_for_source(source.id)?);
        }
        Ok(artifacts)
    }

    pub fn delete_subtitle_artifact(
        &self,
        actor: &ActorContext,
        item_id: &str,
        stream_index: u32,
    ) -> Result<bool> {
        self.ensure_media_age(actor,item_id)?;
        let sources = self.library.media_sources_for_item_id(item_id)?;
        let mut deleted = false;
        for source in sources {
            self.authz
                .can_manage_library_metadata(actor, source.library_root_id)
                .map_err(|error| anyhow!(error.to_string()))?;
            deleted |= self
                .artifacts
                .delete_external_subtitle_artifact(source.id, stream_index)?;
        }
        Ok(deleted)
    }

    pub fn delete_subtitle_artifact_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        item_id: &str,
        stream_index: u32,
    ) -> Result<bool> {
        self.ensure_media_age(actor,item_id)?;
        let sources = self.library.media_sources_for_item_id(item_id)?;
        let mut deleted = false;
        for source in sources {
            self.ensure_authorized(
                action_context,
                actor,
                "delete_subtitle_artifact",
                self.authz
                    .can_manage_library_metadata(actor, source.library_root_id),
            )?;
            if !self
                .artifacts
                .delete_external_subtitle_artifact(source.id, stream_index)?
            {
                continue;
            }

            let payload = LibrarySubtitleArtifactDeleted {
                item_id: item_id.to_string(),
                library_root_id: source.library_root_id,
                media_source_id: source.id,
                stream_index,
            };
            let event = self.audit.record_event(
                action_context,
                LIBRARY_SUBTITLE_ARTIFACT_DELETED_TOPIC,
                &payload,
                AuditInsertRow {
                    category: AuditCategory::Library,
                    action: "delete_subtitle_artifact".to_string(),
                    outcome: AuditOutcome::Succeeded,
                    origin: action_context.origin,
                    actor: AuditActorRef::from_actor(actor),
                    resource: Some(AuditResourceRef {
                        kind: "subtitle_artifact".to_string(),
                        id: format!("{}:{stream_index}", source.id),
                    }),
                    target: actor.session_id().map(|session_id| AuditTargetRef {
                        kind: "session".to_string(),
                        id: session_id.to_string(),
                    }),
                    summary_json: json!({
                        "item_id": item_id,
                        "library_root_id": source.library_root_id.to_string(),
                        "media_source_id": source.id.to_string(),
                        "stream_index": stream_index,
                    }),
                },
            )?;
            self.event_bus.publish_committed(event)?;
            deleted = true;
        }
        Ok(deleted)
    }

    pub fn upload_subtitle(
        &self,
        actor: &ActorContext,
        item_id: &str,
        input: UploadSubtitleInput,
    ) -> Result<bool> {
        let action_context = ActionContext::system();
        self.upload_subtitle_with_action(&action_context, actor, item_id, input)
    }

    pub fn upload_subtitle_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        item_id: &str,
        input: UploadSubtitleInput,
    ) -> Result<bool> {
        let data = BASE64_STANDARD.decode(input.data.as_bytes())?;
        let Some(source) = self
            .library
            .media_sources_for_item_id(item_id)?
            .into_iter()
            .find(|source| source.availability == MediaSourceAvailability::Available)
        else {
            return Ok(false);
        };
        self.ensure_authorized(
            action_context,
            actor,
            "upload_subtitle",
            self.authz
                .can_manage_library_metadata(actor, source.library_root_id),
        )?;
        let stream_index = self
            .artifacts
            .upload_external_subtitle(ExternalSubtitleUpload {
                media_source_id: source.id,
                source_path: source.path,
                language: input.language,
                format: input.format,
                is_forced: input.is_forced,
                is_sdh: input.is_hearing_impaired,
                bytes: data,
            })?;
        let payload = LibrarySubtitleArtifactUploaded {
            item_id: item_id.to_string(),
            library_root_id: source.library_root_id,
            media_source_id: source.id,
            stream_index,
        };
        let event = self.audit.record_event(
            action_context,
            LIBRARY_SUBTITLE_ARTIFACT_UPLOADED_TOPIC,
            &payload,
            AuditInsertRow {
                category: AuditCategory::Library,
                action: "upload_subtitle".to_string(),
                outcome: AuditOutcome::Succeeded,
                origin: action_context.origin,
                actor: AuditActorRef::from_actor(actor),
                resource: Some(AuditResourceRef {
                    kind: "subtitle_artifact".to_string(),
                    id: format!("{}:{stream_index}", source.id),
                }),
                target: actor.session_id().map(|session_id| AuditTargetRef {
                    kind: "session".to_string(),
                    id: session_id.to_string(),
                }),
                summary_json: json!({
                    "item_id": item_id,
                    "library_root_id": source.library_root_id.to_string(),
                    "media_source_id": source.id.to_string(),
                    "stream_index": stream_index,
                }),
            },
        )?;
        self.event_bus.publish_committed(event)?;
        Ok(true)
    }

    /// Sources whose lyric sidecars `actor` may change: writing files beside shared
    /// media needs metadata management, not just Browse.
    pub fn lyric_media_sources_for_write(
        &self,
        actor: &ActorContext,
        item_id: &str,
    ) -> Result<Vec<MediaSourceSummary>> {
        let sources = self.lyric_media_sources(actor, item_id)?;
        for source in &sources {
            self.authz
                .can_manage_library_metadata(actor, source.library_root_id)
                .map_err(|error| anyhow!(error.to_string()))?;
            self.ensure_path_in_library_root(source.library_root_id, std::path::Path::new(&source.path))?;
        }
        Ok(sources)
    }

    pub fn lyric_media_sources(
        &self,
        actor: &ActorContext,
        item_id: &str,
    ) -> Result<Vec<MediaSourceSummary>> {
        self.ensure_media_age(actor,item_id)?;
        let sources = self.library.media_sources_for_item_id(item_id)?;
        for source in &sources {
            self.authz
                .can_browse_library(actor, source.library_root_id)
                .map_err(|error| anyhow!(error.to_string()))?;
        }
        Ok(sources
            .into_iter()
            .filter(|source| source.availability == MediaSourceAvailability::Available)
            .collect())
    }

    pub fn subtitle_artifact_vtt(
        &self,
        actor: &ActorContext,
        media_source_id: MediaSourceId,
        stream_index: u32,
    ) -> Result<Option<String>> {
        self.ensure_source_age(actor,media_source_id)?;
        let Some(source) = self.library.media_source(media_source_id)? else {
            return Ok(None);
        };
        if source.availability != MediaSourceAvailability::Available {
            return Ok(None);
        }
        self.authz
            .can_browse_library(actor, source.library_root_id)
            .map_err(|error| anyhow!(error.to_string()))?;
        self.artifacts
            .subtitle_vtt(media_source_id, stream_index, 0, false, None, false)
    }

    pub fn playback_media_source(
        &self,
        actor: &ActorContext,
        media_source_id: MediaSourceId,
    ) -> Result<Option<MediaSourceSummary>> {
        self.ensure_source_age(actor,media_source_id)?;
        let Some(source) = self.library.media_source(media_source_id)? else {
            return Ok(None);
        };
        if source.availability != MediaSourceAvailability::Available {
            return Ok(None);
        }
        self.authz
            .can_browse_library(actor, source.library_root_id)
            .map_err(|error| anyhow!(error.to_string()))?;
        Ok(Some(source))
    }

    pub fn file_media_source(
        &self,
        actor: &ActorContext,
        media_id: &str,
    ) -> Result<Option<MediaSourceSummary>> {
        // The File route returns the original bytes, so it needs Play or Download,
        // not just Browse.
        self.media_source_for_resolved_item(actor, media_id, |app, actor, library_id| {
            let can_play = app.authz.can_start_playback(actor).is_ok()
                && app.authz.can_play_library(actor, library_id).is_ok();
            if can_play {
                return Ok(());
            }
            app.authz
                .can_download_library(actor, library_id)
                .map_err(|error| anyhow!(error.to_string()))
        })
    }

    pub fn playback_stream_media_source(
        &self,
        actor: &ActorContext,
        media_id: &str,
    ) -> Result<Option<MediaSourceSummary>> {
        self.media_source_for_resolved_item(actor, media_id, |app, actor, library_id| {
            app.authz
                .can_start_playback(actor)
                .map_err(|error| anyhow!(error.to_string()))?;
            app.authz
                .can_play_library(actor, library_id)
                .map_err(|error| anyhow!(error.to_string()))
        })
    }

    pub fn download_media_source(
        &self,
        actor: &ActorContext,
        media_id: &str,
    ) -> Result<Option<MediaSourceSummary>> {
        self.media_source_for_resolved_item(actor, media_id, |app, actor, library_id| {
            app.authz
                .can_download_library(actor, library_id)
                .map_err(|error| anyhow!(error.to_string()))
        })
    }

    fn media_source_for_resolved_item(
        &self,
        actor: &ActorContext,
        media_id: &str,
        authorize: impl Fn(&Self, &ActorContext, LibraryId) -> Result<()>,
    ) -> Result<Option<MediaSourceSummary>> {
        self.ensure_media_age(actor,media_id)?;
        let item = match self.playback.resolve_item(media_id) {
            Ok(item) => item,
            Err(error) if error.to_string() == "media item not found" => return Ok(None),
            Err(error) => return Err(error),
        };
        authorize(self, actor, item.library_root_id)?;
        let Some(source) = item.media_sources.into_iter().next() else {
            return Ok(None);
        };
        let Some(source) = self.library.media_source(source.id)? else {
            return Ok(None);
        };
        if source.availability != MediaSourceAvailability::Available {
            return Ok(None);
        }
        // A merged version may live in a different library than its title.
        if source.library_root_id != item.library_root_id {
            authorize(self, actor, source.library_root_id)?;
        }
        Ok(Some(source))
    }

    pub fn playback_capabilities(&self, actor: &ActorContext) -> Result<Vec<PlaybackCapability>> {
        self.authz
            .ensure_authenticated(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        Ok(self.playback.capabilities())
    }

    pub fn playback_bookmark(
        &self,
        actor: &ActorContext,
        media_id: &str,
    ) -> Result<Option<PlaybackBookmark>> {
        let action_context = self.system_action_context();
        self.ensure_authorized(
            &action_context,
            actor,
            "playback_bookmark",
            self.authz.can_start_playback(actor),
        )?;
        self.ensure_media_age(actor,media_id)?;
        let item = self.playback.resolve_item(media_id)?;
        self.authz
            .can_play_library(actor, item.library_root_id)
            .map_err(|error| anyhow!(error.to_string()))?;
        let user_id = actor
            .user_id()
            .ok_or_else(|| anyhow!("authenticated user required for playback"))?;
        self.playback.bookmark_for_item(user_id, &item)
    }

    pub fn playback_bookmark_for_playable(
        &self,
        actor: &ActorContext,
        playable_ref: &str,
    ) -> Result<Option<PlaybackBookmark>> {
        let Some(playable) = self.player_playable(actor, playable_ref.trim())? else {
            return Ok(None);
        };
        self.playback_bookmark(actor, &playable.media_id)
    }

    pub fn set_playback_bookmark_position(
        &self,
        actor: &ActorContext,
        media_id: &str,
        position_ms: u64,
    ) -> Result<Option<PlaybackBookmark>> {
        let action_context = self.system_action_context();
        self.set_playback_bookmark_position_with_action(
            &action_context,
            actor,
            media_id,
            position_ms,
        )
    }

    pub fn set_playback_bookmark_position_for_playable_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        playable_ref: &str,
        position_ms: u64,
    ) -> Result<Option<PlaybackBookmark>> {
        let Some(playable) = self.player_playable(actor, playable_ref.trim())? else {
            return Ok(None);
        };
        self.set_playback_bookmark_position_with_action(
            action_context,
            actor,
            &playable.media_id,
            position_ms,
        )
    }

    pub fn set_playback_bookmark_position_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        media_id: &str,
        position_ms: u64,
    ) -> Result<Option<PlaybackBookmark>> {
        self.set_playback_bookmark_position_at(
            action_context,
            actor,
            media_id,
            position_ms,
            TimestampMs::now().0,
        )
    }

    /// `updated_at_ms` is when it was watched, which is earlier than now for something
    /// watched away from the server.
    pub(super) fn set_playback_bookmark_position_at(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        media_id: &str,
        position_ms: u64,
        updated_at_ms: u64,
    ) -> Result<Option<PlaybackBookmark>> {
        self.ensure_authorized(
            action_context,
            actor,
            "set_playback_bookmark_position",
            self.authz.can_start_playback(actor),
        )?;
        self.ensure_media_age(actor,media_id)?;
        let item = self.playback.resolve_item(media_id)?;
        self.authz
            .can_play_library(actor, item.library_root_id)
            .map_err(|error| anyhow!(error.to_string()))?;
        let user_id = actor
            .user_id()
            .ok_or_else(|| anyhow!("authenticated user required for playback"))?;
        let bookmark = self
            .playback
            .set_bookmark_position(user_id, &item, position_ms, updated_at_ms)?;
        let event = self.audit.record_event(
            action_context,
            PLAYBACK_BOOKMARK_UPDATED_TOPIC,
            &PlaybackBookmarkUpdated {
                user_id,
                library_root_id: item.library_root_id,
                item_kind: item.item_kind,
                item_id: item.item_id.clone(),
                position_ms,
                runtime_ms: bookmark.as_ref().and_then(|bookmark| bookmark.runtime_ms),
                resumable: bookmark.as_ref().is_some_and(|bookmark| bookmark.resumable),
            },
            AuditInsertRow {
                category: AuditCategory::Library,
                action: "set_playback_bookmark_position".to_string(),
                outcome: AuditOutcome::Succeeded,
                origin: action_context.origin,
                actor: AuditActorRef::from_actor(actor),
                resource: Some(AuditResourceRef {
                    kind: "media".to_string(),
                    id: item.item_id.clone(),
                }),
                target: actor.session_id().map(|session_id| AuditTargetRef {
                    kind: "session".to_string(),
                    id: session_id.to_string(),
                }),
                summary_json: json!({
                    "item_kind": item.item_kind.as_str(),
                    "item_id": item.item_id,
                    "position_ms": position_ms,
                    "resumable": bookmark.as_ref().is_some_and(|bookmark| bookmark.resumable),
                }),
            },
        )?;
        self.event_bus.publish_committed(event)?;
        Ok(bookmark)
    }

    pub fn start_playback(
        &self,
        actor: &ActorContext,
        input: &StartPlaybackInput,
    ) -> Result<PlaybackStartPayload> {
        let action_context = self.system_action_context();
        self.start_playback_with_action(&action_context, actor, input)
    }

    pub fn start_playback_for_playable_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        input: StartPlaybackForPlayableInput,
    ) -> Result<Option<PlaybackStartPayload>> {
        let Some(playable) = self.player_playable(actor, input.playable_ref.trim())? else {
            return Ok(None);
        };
        let decision = self.playback_decision_with_action(
            action_context,
            actor,
            &PlaybackDecisionInput {
                media_id: playable.media_id,
                media_source_id: input.media_source_id,
                playback_profile: input.playback_profile,
                selected_audio_track_index: input.selected_audio_track_index,
                selected_subtitle_track_index: input.selected_subtitle_track_index,
            },
        )?;
        let start_input = StartPlaybackInput {
            decision_id: decision.id,
            start_position_ms: input.start_position_ms,
        };
        self.start_playback_with_action(action_context, actor, &start_input)
            .map(Some)
    }

    pub fn playback_decision(
        &self,
        actor: &ActorContext,
        input: &PlaybackDecisionInput,
    ) -> Result<PlaybackDecision> {
        let action_context = self.system_action_context();
        self.playback_decision_with_action(&action_context, actor, input)
    }

    pub fn active_playback_sessions(
        &self,
        actor: &ActorContext,
        current_device_only: bool,
        active_within_ms: Option<u64>,
    ) -> Result<Vec<ActivePlaybackSession>> {
        let action_context = self.system_action_context();
        self.ensure_authorized(
            &action_context,
            actor,
            "active_playback_sessions",
            self.authz.can_start_playback(actor),
        )?;
        self.playback
            .active_playback_sessions(actor, current_device_only, active_within_ms)
    }

    pub fn active_playback_sessions_for_playable(
        &self,
        actor: &ActorContext,
        playable_ref: &str,
        current_device_only: bool,
        active_within_ms: Option<u64>,
    ) -> Result<Vec<ActivePlaybackSession>> {
        let Some(playable) = self.player_playable(actor, playable_ref.trim())? else {
            return Ok(Vec::new());
        };
        let item_kind = playable.item_kind;
        let media_id = playable.media_id;
        Ok(self
            .active_playback_sessions(actor, current_device_only, active_within_ms)?
            .into_iter()
            .filter(|session| {
                session.session.item_kind == item_kind && session.session.item_id == media_id
            })
            .collect())
    }

    pub fn ensure_playback_event_access(
        &self,
        actor: &ActorContext,
        current_device_only: bool,
    ) -> Result<()> {
        let action_context = self.system_action_context();
        self.ensure_authorized(
            &action_context,
            actor,
            "playback_events",
            self.authz.can_start_playback(actor),
        )?;
        if current_device_only && actor.device_id().is_none() {
            anyhow::bail!("device-bound session required for current-device playback events");
        }
        Ok(())
    }

    pub fn can_view_playback_session(
        &self,
        actor: &ActorContext,
        playback_session_id: PlaybackSessionId,
        current_device_only: bool,
    ) -> Result<bool> {
        self.ensure_playback_event_access(actor, current_device_only)?;
        self.playback
            .can_actor_view_session(actor, playback_session_id, current_device_only)
    }

    pub fn playback_event_history(
        &self,
        actor: &ActorContext,
        current_device_only: bool,
        after_sequence: u64,
        limit: u32,
    ) -> Result<Vec<EventEnvelope>> {
        self.ensure_playback_event_access(actor, current_device_only)?;
        if limit == 0 {
            anyhow::bail!("event history limit must be positive");
        }
        if limit > MAX_EVENT_HISTORY_LIMIT {
            anyhow::bail!("event history limit must be at most {MAX_EVENT_HISTORY_LIMIT}");
        }
        self.datastore.event_log_store().list_events_after_topics(
            after_sequence,
            &PLAYBACK_EVENT_TOPICS,
            limit,
        )
    }

    pub fn playback_bookmark_event_history(
        &self,
        actor: &ActorContext,
        after_sequence: u64,
        limit: u32,
    ) -> Result<Vec<EventEnvelope>> {
        self.ensure_playback_event_access(actor, false)?;
        if limit == 0 {
            anyhow::bail!("event history limit must be positive");
        }
        if limit > MAX_EVENT_HISTORY_LIMIT {
            anyhow::bail!("event history limit must be at most {MAX_EVENT_HISTORY_LIMIT}");
        }
        self.datastore.event_log_store().list_events_after_topics(
            after_sequence,
            &PLAYBACK_BOOKMARK_EVENT_TOPICS,
            limit,
        )
    }

    pub fn playback_session(
        &self,
        actor: &ActorContext,
        playback_session_id: PlaybackSessionId,
        current_device_only: bool,
    ) -> Result<Option<PlaybackSession>> {
        self.ensure_playback_event_access(actor, current_device_only)?;
        self.playback
            .playback_session(actor, playback_session_id, current_device_only)
    }

    pub fn playback_decision_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        input: &PlaybackDecisionInput,
    ) -> Result<PlaybackDecision> {
        self.ensure_authorized(
            action_context,
            actor,
            "playback_decision",
            self.authz.can_start_playback(actor),
        )?;
        let item = self.item_to_play(actor, &input.media_id)?;
        let item_root = item.library_root_id;
        self.playback
            .playback_decision_for_item(actor, input, item, &|source| {
                self.version_allowed(actor, item_root, source)
            })
    }

    /// The files of a movie or episode that this person may play, with the one that
    /// plays on this device marked.
    pub fn playable_versions(
        &self,
        actor: &ActorContext,
        playable_ref: &str,
        playback_profile: &PlaybackProfile,
    ) -> Result<Vec<PlayableVersion>> {
        self.ensure_authorized(
            &self.system_action_context(),
            actor,
            "playable_versions",
            self.authz.can_start_playback(actor),
        )?;
        let Some(playable) = self.player_playable(actor, playable_ref.trim())? else {
            return Ok(Vec::new());
        };
        let item = self.item_to_play(actor, &playable.media_id)?;
        let user_id = playback_user(actor)?;
        let item_root = item.library_root_id;
        self.playback.playable_versions(
            actor,
            user_id,
            &item,
            &|source| self.version_allowed(actor, item_root, source),
            playback_profile,
        )
    }

    /// Remembers which version this person wants, or goes back to the best one.
    /// Returns false when the movie or episode is gone.
    pub fn set_playable_version(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        playable_ref: &str,
        media_source_id: Option<MediaSourceId>,
    ) -> Result<bool> {
        self.ensure_authorized(
            action_context,
            actor,
            "set_playable_version",
            self.authz.can_start_playback(actor),
        )?;
        let Some(playable) = self.player_playable(actor, playable_ref.trim())? else {
            return Ok(false);
        };
        let item = self.item_to_play(actor, &playable.media_id)?;
        let item_root = item.library_root_id;
        self.playback.set_version_choice(
            playback_user(actor)?,
            &item,
            &|source| self.version_allowed(actor, item_root, source),
            media_source_id,
        )?;
        Ok(true)
    }

    /// Reads the source id a Jellyfin app sends. Those apps often repeat the item's own
    /// id there, which leaves the choice to the server.
    pub fn version_of_item(&self, media_id: &str, source_id: Option<&str>) -> Option<MediaSourceId> {
        let id = source_id?.trim().parse::<MediaSourceId>().ok()?;
        let item = self.playback.resolve_item(media_id).ok()?;
        item.media_sources
            .iter()
            .any(|source| source.id == id)
            .then_some(id)
    }

    fn item_to_play(&self, actor: &ActorContext, media_id: &str) -> Result<ResolvedPlaybackItem> {
        let item = self.playback.resolve_item(media_id)?;
        self.ensure_item_age(
            actor,
            &format!("{}:{}", item.item_kind.as_str(), item.item_id),
        )?;
        self.authz
            .can_play_library(actor, item.library_root_id)
            .map_err(|error| anyhow!(error.to_string()))?;
        Ok(item)
    }

    /// Merged versions can carry sources from other libraries; only offer the ones
    /// this actor may play.
    fn version_allowed(
        &self,
        actor: &ActorContext,
        item_root: LibraryId,
        source: &MediaSourceRecord,
    ) -> bool {
        source.library_root_id == item_root
            || self
                .authz
                .can_play_library(actor, source.library_root_id)
                .is_ok()
    }

    pub fn start_playback_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        input: &StartPlaybackInput,
    ) -> Result<PlaybackStartPayload> {
        self.ensure_authorized(
            action_context,
            actor,
            "start_playback",
            self.authz.can_start_playback(actor),
        )?;
        self.ensure_item_age(actor,&self.playback.decision_item_for_actor(actor,&input.decision_id)?)?;
        let payload = self.playback.start_playback(actor, input)?;
        let event = self.audit.record_event(
            action_context,
            PLAYBACK_STARTED_TOPIC,
            &PlaybackStarted {
                playback_session_id: payload.session.id,
                position_ms: payload.session.position_ms,
                item_kind: payload.session.item_kind,
                item_id: payload.session.item_id.clone(),
                media_source_id: payload.session.media_source_id,
                method: payload.session.selected_method,
            },
            AuditInsertRow {
                category: AuditCategory::Library,
                action: "start_playback".to_string(),
                outcome: AuditOutcome::Succeeded,
                origin: action_context.origin,
                actor: AuditActorRef::from_actor(actor),
                resource: Some(AuditResourceRef {
                    kind: "media".to_string(),
                    id: payload.session.item_id.clone(),
                }),
                target: actor.session_id().map(|session_id| AuditTargetRef {
                    kind: "session".to_string(),
                    id: session_id.to_string(),
                }),
                summary_json: json!({
                    "playback_session_id": payload.session.id.to_string(),
                    "item_kind": payload.session.item_kind.as_str(),
                    "item_id": payload.session.item_id,
                    "media_source_id": payload.session.media_source_id.to_string(),
                    "method": payload.session.selected_method.as_str(),
                    "lease_id": payload.lease.id.to_string(),
                }),
            },
        )?;
        self.event_bus.publish_committed(event)?;
        Ok(payload)
    }

    pub fn report_playback_progress(
        &self,
        actor: &ActorContext,
        input: &PlaybackProgressInput,
    ) -> Result<PlaybackSession> {
        let action_context = self.system_action_context();
        self.report_playback_progress_with_action(&action_context, actor, input)
    }

    pub fn report_playback_progress_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        input: &PlaybackProgressInput,
    ) -> Result<PlaybackSession> {
        self.ensure_authorized(
            action_context,
            actor,
            "report_playback_progress",
            self.authz.can_start_playback(actor),
        )?;
        // Heartbeats can arrive every few seconds while a browser tab is open. We keep
        // them out of the audit log to avoid turning routine playback liveness into
        // audit noise; start/stop remain the durable operator-visible milestones.
        let session = self.playback.report_playback_progress(actor, input)?;
        // Position-only heartbeats are written at most every few seconds per
        // session; pause, mute, volume and state changes are always written.
        let signature = format!(
            "{}|{}|{}|{:?}",
            session.state.as_str(),
            session.is_paused,
            session.is_muted,
            session.volume_level
        );
        if !self
            .abuse_limits
            .progress_events
            .should_record(&session.id.to_string(), &signature)
        {
            return Ok(session);
        }
        let event = self.audit.record_event(
            action_context,
            PLAYBACK_PROGRESS_REPORTED_TOPIC,
            &PlaybackProgressReported {
                playback_session_id: session.id,
                position_ms: session.position_ms,
                state: Some(session.state),
                is_paused: Some(session.is_paused),
                is_muted: Some(session.is_muted),
                volume_level: session.volume_level,
            },
            AuditInsertRow {
                category: AuditCategory::Library,
                action: "report_playback_progress".to_string(),
                outcome: AuditOutcome::Succeeded,
                origin: action_context.origin,
                actor: AuditActorRef::from_actor(actor),
                resource: Some(AuditResourceRef {
                    kind: "media".to_string(),
                    id: session.item_id.clone(),
                }),
                target: Some(AuditTargetRef {
                    kind: "playback_session".to_string(),
                    id: session.id.to_string(),
                }),
                summary_json: json!({
                    "playback_session_id": session.id.to_string(),
                    "position_ms": session.position_ms,
                    "state": session.state.as_str(),
                    "is_paused": session.is_paused,
                    "is_muted": session.is_muted,
                    "volume_level": session.volume_level,
                }),
            },
        )?;
        self.event_bus.publish_committed(event)?;
        Ok(session)
    }

    pub fn ping_playback_session(
        &self,
        actor: &ActorContext,
        input: &PingPlaybackSessionInput,
    ) -> Result<PlaybackSession> {
        let action_context = self.system_action_context();
        self.ping_playback_session_with_action(&action_context, actor, input)
    }

    pub fn ping_playback_session_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        input: &PingPlaybackSessionInput,
    ) -> Result<PlaybackSession> {
        self.ensure_authorized(
            action_context,
            actor,
            "ping_playback_session",
            self.authz.can_start_playback(actor),
        )?;
        self.playback.ping_playback_session(actor, input)
    }

    pub fn seek_playback_session(
        &self,
        actor: &ActorContext,
        input: &SeekPlaybackInput,
    ) -> Result<PlaybackSeekPayload> {
        let action_context = self.system_action_context();
        self.seek_playback_session_with_action(&action_context, actor, input)
    }

    pub fn seek_playback_session_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        input: &SeekPlaybackInput,
    ) -> Result<PlaybackSeekPayload> {
        self.ensure_authorized(
            action_context,
            actor,
            "seek_playback_session",
            self.authz.can_start_playback(actor),
        )?;
        let payload = self.playback.seek_playback_session(actor, input)?;
        let event = self.audit.record_event(
            action_context,
            PLAYBACK_SEEKED_TOPIC,
            &PlaybackSeeked {
                playback_session_id: payload.session.id,
                position_ms: payload.session.position_ms,
            },
            AuditInsertRow {
                category: AuditCategory::Library,
                action: "seek_playback_session".to_string(),
                outcome: AuditOutcome::Succeeded,
                origin: action_context.origin,
                actor: AuditActorRef::from_actor(actor),
                resource: Some(AuditResourceRef {
                    kind: "media".to_string(),
                    id: payload.session.item_id.clone(),
                }),
                target: Some(AuditTargetRef {
                    kind: "playback_session".to_string(),
                    id: payload.session.id.to_string(),
                }),
                summary_json: json!({
                    "playback_session_id": payload.session.id.to_string(),
                    "item_kind": payload.session.item_kind.as_str(),
                    "item_id": payload.session.item_id,
                    "position_ms": payload.session.position_ms,
                    "lease_id": payload.lease.id.to_string(),
                }),
            },
        )?;
        self.event_bus.publish_committed(event)?;
        Ok(payload)
    }

    pub fn end_playback_session(
        &self,
        actor: &ActorContext,
        input: &EndPlaybackSessionInput,
    ) -> Result<PlaybackSession> {
        let action_context = self.system_action_context();
        self.end_playback_session_with_action(&action_context, actor, input)
    }

    pub fn end_playback_session_with_action(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        input: &EndPlaybackSessionInput,
    ) -> Result<PlaybackSession> {
        self.ensure_authorized(
            action_context,
            actor,
            "end_playback_session",
            self.authz.can_start_playback(actor),
        )?;
        let session = self.playback.end_playback_session(actor, input)?;
        if playback_session_is_complete(&session) {
            let item = personalized_item_ref_for_playback_session(&session);
            let commit = self.personalization.set_played_with_action(
                action_context,
                AuditActorRef::from_actor(actor),
                session.user_id,
                &item,
                true,
                None,
            )?;
            self.publish_action_commit(&commit)?;
        }
        let event = self.audit.record_event(
            action_context,
            PLAYBACK_ENDED_TOPIC,
            &PlaybackEnded {
                playback_session_id: session.id,
                position_ms: session.position_ms,
            },
            AuditInsertRow {
                category: AuditCategory::Library,
                action: "end_playback_session".to_string(),
                outcome: AuditOutcome::Succeeded,
                origin: action_context.origin,
                actor: AuditActorRef::from_actor(actor),
                resource: Some(AuditResourceRef {
                    kind: "media".to_string(),
                    id: session.item_id.clone(),
                }),
                target: Some(AuditTargetRef {
                    kind: "playback_session".to_string(),
                    id: session.id.to_string(),
                }),
                summary_json: json!({
                    "playback_session_id": session.id.to_string(),
                    "position_ms": session.position_ms,
                }),
            },
        )?;
        self.event_bus.publish_committed(event)?;
        Ok(session)
    }

    /// The person behind a session that is still signed in, with today's
    /// permissions. For work that outlives a request, such as a cast.
    pub fn actor_for_active_session(
        &self,
        session_id: SessionId,
        request_is_remote: bool,
    ) -> Result<ActorContext> {
        self.identity
            .actor_for_active_session(session_id, request_is_remote)
    }

    /// Whether a TV that isn't a Volt client (an AirPlay or Chromecast receiver)
    /// may fetch this lease's stream. Unknown leases answer `false`.
    pub fn lease_allows_receiver(&self, lease_id: &StreamLeaseId) -> bool {
        self.playback
            .lease_allows_receiver(lease_id)
            .inspect_err(|error| tracing::warn!(%error, "failed to check receiver access"))
            .unwrap_or(false)
    }

    pub fn lease_file_access(
        &self,
        lease_id: &StreamLeaseId,
        request_is_remote: bool,
    ) -> Result<DirectLeaseAccess, LeaseAccessError> {
        self.ensure_lease_profile(lease_id, request_is_remote).map_err(|_| LeaseAccessError::Unknown)?;
        self.playback.lease_file_access(lease_id)
    }

    pub fn lease_hls_access(
        &self,
        lease_id: &StreamLeaseId,
        request_is_remote: bool,
    ) -> Result<HlsLeaseAccess, LeaseAccessError> {
        self.ensure_lease_profile(lease_id, request_is_remote).map_err(|_| LeaseAccessError::Unknown)?;
        self.playback.lease_hls_access(lease_id)
    }

    pub async fn lease_hls_manifest_access(
        &self,
        lease_id: &StreamLeaseId,
        request_is_remote: bool,
    ) -> Result<HlsLeaseAccess, LeaseAccessError> {
        match self.lease_hls_access(lease_id, request_is_remote) {
            Err(LeaseAccessError::WorkerStarting) => {
                self.playback.wait_for_hls_startup(lease_id).await;
                self.lease_hls_access(lease_id, request_is_remote)
            }
            result => result,
        }
    }

    pub async fn lease_native_vod_segment(
        &self,
        lease_id: &StreamLeaseId,
        request_is_remote: bool,
        segment_id: &str,
    ) -> Result<std::path::PathBuf, LeaseAccessError> {
        self.ensure_lease_profile(lease_id, request_is_remote).map_err(|_| LeaseAccessError::Unknown)?;
        self.playback.lease_native_vod_segment(lease_id, segment_id).await
    }

    pub fn lease_subtitle_access(
        &self,
        lease_id: &StreamLeaseId,
        request_is_remote: bool,
        stream_index: u32,
        range_ms: Option<std::ops::Range<u64>>,
        copy_timestamps: bool,
        add_vtt_time_map: bool,
    ) -> Result<SubtitleLeaseAccess, LeaseAccessError> {
        self.ensure_lease_profile(lease_id, request_is_remote).map_err(|_| LeaseAccessError::Unknown)?;
        self.playback.lease_subtitle_access(
            lease_id,
            stream_index,
            range_ms,
            copy_timestamps,
            add_vtt_time_map,
        )
    }
}

fn playback_session_is_complete(session: &PlaybackSession) -> bool {
    crate::integrations::reached_the_end(session.position_ms, session.runtime_ms)
}

fn personalized_item_ref_for_playback_session(session: &PlaybackSession) -> PersonalizedItemRef {
    PersonalizedItemRef {
        kind: match session.item_kind {
            PlaybackItemKind::Movie => PersonalizedItemKind::Movie,
            PlaybackItemKind::Episode => PersonalizedItemKind::Episode,
        },
        item_id: session.item_id.clone(),
    }
}

impl App {
    /// Remote subtitle search for `item_id` (Jellyfin `RemoteSearch/Subtitles`).
    /// `Ok(None)` when the item has no playable file. Like Jellyfin this needs
    /// permission to manage the library's metadata.
    pub fn search_remote_subtitles(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        item_id: &str,
        language_iso3: &str,
    ) -> Result<Option<Vec<crate::remote_subtitles::RemoteSubtitle>>> {
        let Some(query) = self.remote_subtitle_query(action_context, actor, item_id, language_iso3)?
        else {
            return Ok(None);
        };
        let config = crate::remote_subtitles::OpenSubtitlesConfig::from_env()
            .ok_or_else(|| anyhow::anyhow!("remote subtitles are not configured: set VOLT_OPENSUBTITLES_API_KEY"))?;
        crate::remote_subtitles::OpenSubtitlesClient::new(config)?
            .search(&query)
            .map(Some)
    }

    /// Downloads a search result and stores it next to the item like an upload.
    pub fn download_remote_subtitle(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        item_id: &str,
        subtitle_id: &str,
    ) -> Result<bool> {
        let id = crate::remote_subtitles::RemoteSubtitleId::parse(subtitle_id)
            .ok_or_else(|| anyhow::anyhow!("unknown remote subtitle id"))?;
        if self
            .remote_subtitle_query(action_context, actor, item_id, &id.language_iso3)?
            .is_none()
        {
            return Ok(false);
        }
        let config = crate::remote_subtitles::OpenSubtitlesConfig::from_env()
            .ok_or_else(|| anyhow::anyhow!("remote subtitles are not configured: set VOLT_OPENSUBTITLES_API_KEY"))?;
        let subtitle = crate::remote_subtitles::OpenSubtitlesClient::new(config)?.download(&id)?;
        self.upload_subtitle_with_action(
            action_context,
            actor,
            item_id,
            UploadSubtitleInput {
                language: subtitle.language_iso3,
                format: subtitle.format,
                is_forced: subtitle.forced,
                is_hearing_impaired: subtitle.hearing_impaired,
                data: BASE64_STANDARD.encode(subtitle.bytes),
            },
        )
    }

    fn remote_subtitle_query(
        &self,
        action_context: &ActionContext,
        actor: &ActorContext,
        item_id: &str,
        language_iso3: &str,
    ) -> Result<Option<crate::remote_subtitles::SubtitleQuery>> {
        use crate::library::repository::LibraryRepository as _;
        let Some(source) = self
            .library
            .media_sources_for_item_id(item_id)?
            .into_iter()
            .find(|source| source.availability == MediaSourceAvailability::Available)
        else {
            return Ok(None);
        };
        self.ensure_authorized(
            action_context,
            actor,
            "search_remote_subtitles",
            self.authz
                .can_manage_library_metadata(actor, source.library_root_id),
        )?;
        let repo = self.library.repository();
        let refs = |kind: LibraryItemKind, owner: String| {
            repo.list_external_refs_for_owner(kind, &owner).unwrap_or_default()
        };
        let pick = |refs: &[crate::library::record::MetadataExternalRefRecord], ns: &str| {
            refs.iter()
                .find(|r| r.namespace.eq_ignore_ascii_case(ns))
                .map(|r| r.value.clone())
        };
        let mut query = crate::remote_subtitles::SubtitleQuery {
            language: language_iso3.trim().to_ascii_lowercase(),
            file_path: Some(source.path.clone()),
            ..Default::default()
        };
        let trimmed = item_id.trim();
        if let Ok(movie_id) = trimmed.parse::<MovieId>()
            && let Some(movie) = repo.get_movie(movie_id)?
        {
            let external = refs(LibraryItemKind::Movie, movie.id.to_string());
            query.title = movie.title;
            query.year = movie.release_year;
            query.imdb_id = pick(&external, "imdb");
            query.tmdb_id = pick(&external, "tmdb");
        } else if let Ok(episode_id) = trimmed.parse::<EpisodeId>()
            && let Some(episode) = repo.get_episode(episode_id)?
        {
            let external = refs(LibraryItemKind::Series, episode.series_id.to_string());
            query.is_episode = true;
            query.episode_number = Some(episode.episode_number);
            query.season_number = repo.get_season(episode.season_id)?.map(|s| s.season_number);
            if let Some(series) = repo.get_series(episode.series_id)? {
                query.title = series.title;
                query.year = series.year;
            }
            query.imdb_id = pick(&external, "imdb");
            query.tmdb_id = pick(&external, "tmdb");
        }
        if query.title.trim().is_empty() {
            query.title = source.display_name.clone();
        }
        Ok(Some(query))
    }
}

impl App {
    /// Intro / credits / recap segments for a movie or episode the caller has
    /// already checked is visible. Starts detection when needed, so a season's
    /// first request may return nothing while it is analysed.
    pub fn media_segments(&self, item_id: &str) -> Result<Vec<crate::media_segments::MediaSegment>> {
        self.media_segment_service().segments(item_id)
    }

    pub fn media_segment_service(&self) -> crate::media_segments::MediaSegmentService {
        let ffmpeg = crate::media_runtime::process::resolve_tool_path(
            &self.config,
            "ffmpeg",
            self.config.media_ffmpeg_path.as_deref(),
        )
        .path;
        crate::media_segments::MediaSegmentService::new(
            self.datastore().datastore(),
            self.library.repository().clone(),
            ffmpeg,
        )
    }
}

impl App {
    /// `movie:<id>` / `episode:<id>` for a Jellyfin item id, for clients that
    /// navigate by playable reference (SyncPlay queues).
    pub fn playable_ref_for_item_id(&self, item_id: &str) -> Option<String> {
        use crate::library::repository::LibraryRepository as _;
        let repo = self.library.repository();
        let id = item_id.trim();
        if let Ok(movie_id) = id.parse::<MovieId>()
            && repo.get_movie(movie_id).ok().flatten().is_some()
        {
            return Some(format!("movie:{movie_id}"));
        }
        if let Ok(episode_id) = id.parse::<EpisodeId>()
            && repo.get_episode(episode_id).ok().flatten().is_some()
        {
            return Some(format!("episode:{episode_id}"));
        }
        None
    }
}
