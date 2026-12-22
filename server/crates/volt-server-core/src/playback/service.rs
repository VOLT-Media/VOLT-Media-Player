use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use parking_lot::Mutex;
use volt_model::common::time::TimestampMs;
use volt_model::identity::ids::{
    DeviceId, EpisodeId, LibraryId, MediaSourceId, MovieId, PlaybackDecisionId, PlaybackSessionId,
    SessionId, StreamLeaseId, UserId,
};
use volt_model::library::{
    MediaSourceAvailability, MediaSourceProbeStatus, MediaSourceTechnicalDetails,
    SubtitleDeliveryKind,
};
use volt_model::playback::capability::PlaybackCapability;
use volt_model::playback::model::{
    EndPlaybackSessionInput, PingPlaybackSessionInput, PlaybackAudioTrackOption, PlaybackBookmark,
    PlaybackDecision, PlaybackDecisionInput, PlaybackDecisionSource, PlaybackItemKind,
    PlaybackMethod, PlaybackProfile, PlaybackProgressInput, PlaybackReasonCode,
    PlaybackSubtitleTrackOption, PlaybackSubtitleTrackStatus, PlaybackTrackSwitchPolicy,
    SeekPlaybackInput, StartPlaybackInput, TranscodePlanSummary,
};
use volt_model::playback::session::{
    ActivePlaybackSession, PlaybackSeekPayload, PlaybackSession, PlaybackStartPayload,
    SeekAlignment, StreamDeliveryUrls, StreamLease, StreamRouteScope,
};
use volt_model::playback::state::PlaybackState;

use crate::artifacts::model::SeekArtifactCounts;
use crate::artifacts::service::ArtifactService;
use crate::authz::model::ActorContext;
use crate::config::AppConfig;
use crate::library::record::{EpisodeRecord, MediaSourceRecord, MovieRecord};
use crate::library::repository::LibraryRepository;
use crate::media_runtime::stream::{HlsOutputAudioMode, HlsOutputVideoCodec, HlsSubtitleTrack};
use crate::operations::model::StreamingSnapshot;
use crate::operations::service::OperationsService;
use crate::playback::store::{
    BookmarkWrite, DirectSeekWrite, EndPlaybackWrite, HlsSeekWrite, PlaybackPingWrite,
    PlaybackProgressWrite, PlaybackSessionRow, PlaybackSessionWrite, PlaybackStore,
    StartPlaybackWrite, StreamLeaseRow, WorkerStopReason,
};
use crate::transcode::service::TranscodeService;

mod access;
mod decision;
mod hls;
mod hls_worker;
mod native_vod;
mod offline;
mod receiver;
mod versions;

pub use access::{
    DirectLeaseAccess, HlsLeaseAccess, HlsSubtitleRendition, LeaseAccessError, SubtitleLeaseAccess,
};

use decision::{
    PlannedHlsPositions, SessionTrackOptions, TranscodeOutputPreferences, bookmark_position_hint,
    choose_audio_track, choose_playback_subtitle_track, decision_for_source,
    nearest_seek_point_at_or_before, normalize_text,
};
use hls::{
    hls_output_audio_mode_from_decision_json as hls_output_audio_mode,
    hls_output_video_codec_from_decision_json, hls_source_video_from_details,
    hls_target_audio_bitrate_bps_from_decision_json as hls_target_audio_bitrate_bps,
    hls_target_audio_channels_from_decision_json as hls_target_audio_channels,
    hls_target_audio_sample_rate_hz_from_decision_json as hls_target_audio_sample_rate_hz,
    hls_target_video_bitrate_bps_from_decision_json as hls_target_video_bitrate_bps,
    hls_target_video_height_from_decision_json as hls_target_video_height,
    hls_target_video_level_from_decision_json as hls_target_video_level,
    hls_target_video_ref_frames_from_decision_json as hls_target_video_ref_frames,
    hls_target_video_width_from_decision_json as hls_target_video_width,
    hls_tone_map_hdr_to_sdr_from_decision_json as hls_tone_map_hdr_to_sdr,
};
use hls_worker::{ActiveWorkerHandle, WorkerCommand};
pub use offline::{
    OfflineAudioChoice, OfflineDownloadPlan, OfflineMethod, OfflineQuality, OfflineSubtitleChoice,
};
pub(crate) use offline::source_details as offline_source_details;
pub use receiver::{CHROMECAST_FAMILY, JELLYFIN_FAMILY};
use receiver::ReceiverAccess;

const DECISION_TTL_SECS: u64 = 300;
/// A title counts as begun after this much of it.
const STARTED_AFTER_MS: u64 = 5_000;
const VARIANT_PLAYLIST_NAME: &str = "variant.m3u8";
const INIT_SEGMENT_NAME: &str = "init.mp4";

#[derive(Debug, Clone)]
pub struct PlaybackService<R> {
    repository: R,
    store: PlaybackStore,
    hls_root_dir: PathBuf,
    session_resume_ttl: Duration,
    worker_idle_ttl: Duration,
    startup_timeout: Duration,
    lease_grace_window: Duration,
    remote_bitrate_cap_bps: u64,
    max_concurrent_workers: usize,
    hls_workspace_budget_bytes: u64,
    transcode: TranscodeService,
    transcode_output_preferences: TranscodeOutputPreferences,
    artifacts: ArtifactService,
    operations: Option<OperationsService>,
    state: Arc<PlaybackRuntimeState>,
}

#[derive(Debug, Default)]
struct PlaybackRuntimeState {
    decision_cache: Mutex<HashMap<PlaybackDecisionId, CachedDecision>>,
    workers: Mutex<HashMap<PlaybackSessionId, ActiveWorkerHandle>>,
    live_worker_leases: Mutex<HashSet<StreamLeaseId>>,
    vod_locks: Mutex<HashMap<StreamLeaseId, std::sync::Weak<tokio::sync::Mutex<()>>>>,
    worker_slots: Mutex<HashMap<PlaybackSessionId, std::sync::Weak<()>>>,
    stopped_streams: Mutex<HashMap<PlaybackSessionId, StoppedStream>>,
}

/// Players reconnect by themselves when a stream disappears. After an administrator
/// stops one, that same title stays blocked on that device for this long, so the
/// player shows the reason instead of quietly starting again.
const STOPPED_STREAM_HOLD_MS: u64 = 60_000;

/// A player that was paused or asleep still gets the reason when it comes back this
/// much later, so it does not take the stop for a lost connection.
const STOPPED_STREAM_MEMORY_MS: u64 = 24 * 60 * 60 * 1_000;

#[derive(Debug)]
struct StoppedStream {
    user_id: UserId,
    device_id: DeviceId,
    item_id: String,
    stopped_at_ms: u64,
    reason: String,
}

#[derive(Debug, Clone)]
struct CachedDecision {
    id: PlaybackDecisionId,
    user_id: UserId,
    auth_session_id: SessionId,
    device_id: DeviceId,
    item_kind: PlaybackItemKind,
    item_id: String,
    library_root_id: LibraryId,
    source: MediaSourceRecord,
    technical_details: MediaSourceTechnicalDetails,
    selected_audio_track_index: Option<u32>,
    selected_subtitle_track_index: Option<u32>,
    recommended_method: PlaybackMethod,
    candidate_methods: Vec<PlaybackMethod>,
    reason_codes: Vec<PlaybackReasonCode>,
    audio_tracks: Vec<PlaybackAudioTrackOption>,
    subtitle_tracks: Vec<PlaybackSubtitleTrackOption>,
    transcode_plan_summary: Option<TranscodePlanSummary>,
    output_video_codec: HlsOutputVideoCodec,
    tone_map_hdr_to_sdr: bool,
    native_vod: bool,
    transport_stream: bool,
    /// Where the stream is played besides this client (see `receiver`).
    receiver: ReceiverAccess,
    expires_at_ms: u64,
}

#[derive(Debug, Clone)]
struct SelectedPlaybackSource {
    source: MediaSourceRecord,
    technical_details: MediaSourceTechnicalDetails,
    selected_audio_track_index: Option<u32>,
    selected_subtitle_track_index: Option<u32>,
    recommended_method: PlaybackMethod,
    candidate_methods: Vec<PlaybackMethod>,
    reason_codes: Vec<PlaybackReasonCode>,
    audio_tracks: Vec<PlaybackAudioTrackOption>,
    subtitle_tracks: Vec<PlaybackSubtitleTrackOption>,
    transcode_plan_summary: Option<TranscodePlanSummary>,
    output_video_codec: HlsOutputVideoCodec,
    tone_map_hdr_to_sdr: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct ResolvedPlaybackItem {
    pub(crate) item_kind: PlaybackItemKind,
    pub(crate) item_id: String,
    pub(crate) library_root_id: LibraryId,
    pub(crate) media_sources: Vec<MediaSourceRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaybackCleanupReport {
    pub removed_work_directories: u64,
    pub workspace_usage_bytes: u64,
}

impl<R> PlaybackService<R>
where
    R: LibraryRepository + Clone + 'static,
{
    pub(crate) fn new(
        repository: R,
        store: PlaybackStore,
        transcode: TranscodeService,
        artifacts: ArtifactService,
        config: &AppConfig,
    ) -> Result<Self> {
        fs::create_dir_all(&config.playback_hls_root_dir)?;
        let transcode_output_preferences = TranscodeOutputPreferences::new(
            config.media_allow_hevc_encoding,
            config.media_allow_av1_encoding,
            transcode.supported_hls_transcode_video_codecs(),
        );
        Ok(Self {
            repository,
            store,
            hls_root_dir: config.playback_hls_root_dir.clone(),
            session_resume_ttl: Duration::from_secs(config.playback_session_resume_ttl_secs),
            worker_idle_ttl: Duration::from_secs(config.playback_worker_idle_ttl_secs),
            startup_timeout: Duration::from_secs(config.playback_worker_startup_timeout_secs),
            lease_grace_window: Duration::from_secs(config.playback_lease_grace_window_secs),
            remote_bitrate_cap_bps: config.playback_remote_bitrate_cap_bps,
            max_concurrent_workers: config.playback_max_concurrent_workers as usize,
            hls_workspace_budget_bytes: config.playback_hls_workspace_budget_bytes,
            transcode,
            transcode_output_preferences,
            artifacts,
            operations: None,
            state: Arc::new(PlaybackRuntimeState::default()),
        })
    }

    pub fn with_operations(mut self, operations: OperationsService) -> Self {
        self.operations = Some(operations);
        self
    }

    pub fn capabilities(&self) -> Vec<PlaybackCapability> {
        vec![
            PlaybackCapability::DirectPlay,
            PlaybackCapability::DirectStream,
            PlaybackCapability::ServerTranscode,
        ]
    }

    pub(crate) fn resolve_item(&self, media_id: &str) -> Result<ResolvedPlaybackItem> {
        let media_id = media_id.trim();
        if media_id.is_empty() {
            bail!("media_id cannot be empty");
        }

        if let Ok(movie_id) = media_id.parse::<MovieId>()
            && let Some(movie) = self.repository.get_movie(movie_id)?
        {
            return self.resolve_movie(movie);
        }

        if let Ok(episode_id) = media_id.parse::<EpisodeId>()
            && let Some(episode) = self.repository.get_episode(episode_id)?
        {
            return self.resolve_episode(episode);
        }

        Err(anyhow!("media item not found"))
    }

    pub fn playback_decision(
        &self,
        actor: &ActorContext,
        input: &PlaybackDecisionInput,
        source_allowed: &dyn Fn(&MediaSourceRecord) -> bool,
    ) -> Result<PlaybackDecision> {
        let item = self.resolve_item(&input.media_id)?;
        self.playback_decision_for_item(actor, input, item, source_allowed)
    }

    pub(crate) fn playback_decision_for_item(
        &self,
        actor: &ActorContext,
        input: &PlaybackDecisionInput,
        item: ResolvedPlaybackItem,
        source_allowed: &dyn Fn(&MediaSourceRecord) -> bool,
    ) -> Result<PlaybackDecision> {
        self.cleanup_stale_state()?;
        self.cleanup_decisions();
        let Some(user_id) = actor.user_id() else {
            bail!("authenticated user required for playback");
        };
        let Some(auth_session_id) = actor.session_id() else {
            bail!("authenticated session required for playback");
        };
        let Some(device_id) = actor.device_id() else {
            bail!("device-bound session required for playback");
        };

        let selected = self.select_source(
            actor,
            user_id,
            &item,
            source_allowed,
            input,
        )?;

        let now_ms = TimestampMs::now().0;
        let decision = CachedDecision {
            id: PlaybackDecisionId::new(),
            user_id,
            auth_session_id,
            device_id,
            item_kind: item.item_kind,
            item_id: item.item_id.clone(),
            library_root_id: item.library_root_id,
            source: selected.source.clone(),
            technical_details: selected.technical_details.clone(),
            selected_audio_track_index: selected.selected_audio_track_index,
            selected_subtitle_track_index: selected.selected_subtitle_track_index,
            recommended_method: selected.recommended_method,
            candidate_methods: selected.candidate_methods.clone(),
            reason_codes: selected.reason_codes.clone(),
            audio_tracks: selected.audio_tracks.clone(),
            subtitle_tracks: selected.subtitle_tracks.clone(),
            transcode_plan_summary: selected.transcode_plan_summary.clone(),
            output_video_codec: selected.output_video_codec,
            tone_map_hdr_to_sdr: selected.tone_map_hdr_to_sdr,
            native_vod: native_vod::uses_native_hls(&input.playback_profile)
                && matches!(
                    selected.recommended_method,
                    PlaybackMethod::HlsRemux | PlaybackMethod::HlsTranscode
                ),
            transport_stream: native_vod::needs_transport_stream(&input.playback_profile),
            receiver: ReceiverAccess::for_profile(&input.playback_profile),
            expires_at_ms: now_ms + Duration::from_secs(DECISION_TTL_SECS).as_millis() as u64,
        };
        self.state
            .decision_cache
            .lock()
            .insert(decision.id.clone(), decision.clone());

        Ok(PlaybackDecision {
            id: decision.id,
            media_id: input.media_id.trim().to_string(),
            recommended_method: decision.recommended_method,
            candidate_methods: decision.candidate_methods,
            reason_codes: decision.reason_codes,
            media_source: Some(PlaybackDecisionSource {
                media_source_id: decision.source.id,
                display_name: decision.source.display_name,
            }),
            audio_tracks: decision.audio_tracks,
            audio_track_switch_policy: audio_track_switch_policy_for_method(
                decision.recommended_method,
            ),
            subtitle_tracks: decision.subtitle_tracks,
            transcode_plan_summary: decision.transcode_plan_summary,
        })
    }

    pub(crate) fn bookmark_for_item(
        &self,
        user_id: UserId,
        item: &ResolvedPlaybackItem,
    ) -> Result<Option<PlaybackBookmark>> {
        self.store
            .bookmark_for_item(user_id, item.item_kind, &item.item_id)
    }

    pub(crate) fn set_bookmark_position(
        &self,
        user_id: UserId,
        item: &ResolvedPlaybackItem,
        position_ms: u64,
        updated_at_ms: u64,
    ) -> Result<Option<PlaybackBookmark>> {
        let source = bookmark_media_source(item)?;
        let runtime_ms = media_source_runtime_ms(source)?;
        self.store.set_bookmark(BookmarkWrite {
            user_id,
            library_root_id: item.library_root_id,
            item_kind: item.item_kind,
            item_id: item.item_id.clone(),
            media_source_id: source.id,
            position_ms,
            runtime_ms,
            updated_at_ms,
        })?;
        self.bookmark_for_item(user_id, item)
    }

    pub fn bookmark_for_media_id(
        &self,
        user_id: UserId,
        media_id: &str,
    ) -> Result<Option<PlaybackBookmark>> {
        let item = self.resolve_item(media_id)?;
        self.bookmark_for_item(user_id, &item)
    }

    pub fn recent_bookmarks(&self, user_id: UserId, limit: u32) -> Result<Vec<PlaybackBookmark>> {
        self.store.recent_bookmarks(user_id, 0, limit)
    }

    /// Titles that `user_id` really began, not ones that were opened and closed again.
    pub(crate) fn started_bookmarks(
        &self,
        user_id: UserId,
        limit: u32,
    ) -> Result<Vec<PlaybackBookmark>> {
        self.store.recent_bookmarks(user_id, STARTED_AFTER_MS, limit)
    }

    pub(crate) fn decision_item_for_actor(
        &self,
        actor: &ActorContext,
        id: &PlaybackDecisionId,
    ) -> Result<String> {
        let decision = self
            .state
            .decision_cache
            .lock()
            .get(id)
            .cloned()
            .ok_or_else(|| anyhow!("Playback decision has expired."))?;
        self.ensure_decision_actor(actor, &decision)?;
        Ok(format!(
            "{}:{}",
            decision.item_kind.as_str(),
            decision.item_id
        ))
    }

    pub fn start_playback(
        &self,
        actor: &ActorContext,
        input: &StartPlaybackInput,
    ) -> Result<PlaybackStartPayload> {
        self.cleanup_stale_state()?;
        self.cleanup_decisions();
        let decision = self
            .state
            .decision_cache
            .lock()
            .get(&input.decision_id)
            .cloned()
            .ok_or_else(|| anyhow!("playback decision not found or has expired"))?;
        self.ensure_decision_actor(actor, &decision)?;
        if decision.recommended_method == PlaybackMethod::Unsupported {
            bail!("selected playback decision is unsupported");
        }
        self.ensure_stream_not_stopped(&decision)?;
        // A cast plays on another screen, so it neither replaces nor is replaced by
        // what this device is playing itself.
        if !decision.receiver.is_cast() {
            self.preempt_device_sessions(decision.user_id, decision.device_id)?;
        }

        let bookmark = self.bookmark_for_identity(decision.user_id, &decision)?;
        let start_position_ms = input.start_position_ms.unwrap_or_else(|| {
            bookmark
                .as_ref()
                .filter(|bookmark| bookmark.resumable)
                .map(|bookmark| bookmark.position_ms)
                .unwrap_or(0)
        });

        let now_ms = TimestampMs::now().0;
        let playback_session_id = PlaybackSessionId::new();
        let route_scope = match decision.recommended_method {
            PlaybackMethod::DirectFile => StreamRouteScope::File,
            PlaybackMethod::HlsRemux | PlaybackMethod::HlsTranscode => StreamRouteScope::Hls,
            PlaybackMethod::Unsupported => bail!("unsupported playback method"),
        };
        let hls_positions = if decision.native_vod {
            PlannedHlsPositions {
                worker_start_position_ms: 0,
                requested_position_ms: start_position_ms,
                client_start_offset_ms: start_position_ms,
                seek_alignment: None,
            }
        } else if route_scope == StreamRouteScope::Hls {
            self.planned_hls_positions(decision.source.id, start_position_ms)?
        } else {
            PlannedHlsPositions {
                worker_start_position_ms: start_position_ms,
                requested_position_ms: start_position_ms,
                client_start_offset_ms: 0,
                seek_alignment: None,
            }
        };
        let stream_lease_id = StreamLeaseId::new();
        let work_directory = if route_scope == StreamRouteScope::Hls {
            Some(
                work_directory_for(
                    &self.hls_root_dir,
                    playback_session_id,
                    decision.recommended_method,
                    Some(&stream_lease_id),
                )
                .display()
                .to_string(),
            )
        } else {
            None
        };
        let lease = StreamLeaseRow {
            stream_lease_id,
            playback_session_id,
            media_source_id: decision.source.id,
            route_scope,
            media_time_origin_ms: hls_positions.worker_start_position_ms,
            requested_position_ms: hls_positions.requested_position_ms,
            stream_generation: if route_scope == StreamRouteScope::Hls {
                1
            } else {
                0
            },
            created_at_ms: now_ms,
            last_accessed_at_ms: now_ms,
            expires_at_ms: now_ms + self.session_resume_ttl.as_millis() as u64,
            work_directory,
        };

        let startup_deadline_at_ms = if !decision.native_vod
            && matches!(
                decision.recommended_method,
                PlaybackMethod::HlsRemux | PlaybackMethod::HlsTranscode
            ) {
            Some(now_ms + self.startup_timeout.as_millis() as u64)
        } else {
            None
        };

        let session_state =
            if decision.recommended_method == PlaybackMethod::DirectFile || decision.native_vod {
                PlaybackState::Ready
            } else {
                PlaybackState::Starting
            };
        let selected_subtitle_track = decision
            .subtitle_tracks
            .iter()
            .find(|track| Some(track.stream_index) == decision.selected_subtitle_track_index);
        let selected_subtitle_track = self.hls_subtitle_track_for_option(
            &decision.source,
            &decision.technical_details,
            selected_subtitle_track,
        )?;
        let prepared_worker = if matches!(
            decision.recommended_method,
            PlaybackMethod::HlsRemux | PlaybackMethod::HlsTranscode
        ) {
            Some(
                self.prepare_hls_worker(
                    playback_session_id,
                    &lease,
                    decision.recommended_method,
                    &decision.source.path,
                    hls_positions.worker_start_position_ms,
                    hls_source_video_from_details(&decision.technical_details),
                    decision.output_video_codec,
                    decision
                        .transcode_plan_summary
                        .as_ref()
                        .and_then(|summary| summary.target_video_ref_frames),
                    decision
                        .transcode_plan_summary
                        .as_ref()
                        .and_then(|summary| summary.target_video_level.clone()),
                    decision
                        .transcode_plan_summary
                        .as_ref()
                        .and_then(|summary| summary.target_video_width),
                    decision
                        .transcode_plan_summary
                        .as_ref()
                        .and_then(|summary| summary.target_video_height),
                    decision
                        .transcode_plan_summary
                        .as_ref()
                        .and_then(|summary| summary.target_video_bitrate_bps),
                    decision
                        .transcode_plan_summary
                        .as_ref()
                        .and_then(|summary| HlsOutputAudioMode::parse(&summary.audio_mode))
                        .unwrap_or(HlsOutputAudioMode::Aac),
                    decision
                        .transcode_plan_summary
                        .as_ref()
                        .and_then(|summary| summary.target_audio_bitrate_bps),
                    decision
                        .transcode_plan_summary
                        .as_ref()
                        .and_then(|summary| summary.target_audio_sample_rate_hz),
                    decision
                        .transcode_plan_summary
                        .as_ref()
                        .and_then(|summary| summary.target_audio_channels),
                    decision.tone_map_hdr_to_sdr,
                    decision.selected_audio_track_index,
                    selected_subtitle_track.clone(),
                )?,
            )
        } else {
            None
        };
        let transcode_execution_path = prepared_worker
            .as_ref()
            .and_then(|worker| worker.transcode_execution_path());

        let mut decision_value = serde_json::to_value(&PlaybackDecision {
            id: decision.id.clone(),
            media_id: decision.item_id.clone(),
            recommended_method: decision.recommended_method,
            candidate_methods: decision.candidate_methods.clone(),
            reason_codes: decision.reason_codes.clone(),
            media_source: Some(PlaybackDecisionSource {
                media_source_id: decision.source.id,
                display_name: decision.source.display_name.clone(),
            }),
            audio_tracks: decision.audio_tracks.clone(),
            audio_track_switch_policy: audio_track_switch_policy_for_method(
                decision.recommended_method,
            ),
            subtitle_tracks: decision.subtitle_tracks.clone(),
            transcode_plan_summary: decision.transcode_plan_summary.clone(),
        })?;
        if decision.native_vod {
            self.prepare_native_vod(&decision, &lease)?;
            native_vod::record(&mut decision_value, decision.transport_stream);
        }
        decision.receiver.record(&mut decision_value);
        let decision_json = serde_json::to_string(&decision_value)?;
        self.store.start_playback(StartPlaybackWrite {
            session: PlaybackSessionWrite {
                playback_session_id,
                auth_session_id: decision.auth_session_id,
                user_id: decision.user_id,
                device_id: decision.device_id,
                library_root_id: decision.library_root_id,
                item_kind: decision.item_kind,
                item_id: decision.item_id.clone(),
                media_source_id: decision.source.id,
                selected_method: decision.recommended_method,
                state: session_state,
                position_ms: start_position_ms,
                runtime_ms: decision.technical_details.duration_ms,
                selected_audio_track_index: decision.selected_audio_track_index,
                selected_subtitle_track_index: decision.selected_subtitle_track_index,
                started_at_ms: now_ms,
                worker_attached: prepared_worker.is_some() && !decision.native_vod,
                transcode_execution_path,
                active_lease_id: lease.stream_lease_id.clone(),
                active_lease_expires_at_ms: lease.expires_at_ms,
                work_directory: lease.work_directory.clone(),
                startup_deadline_at_ms,
                decision_json,
                current_stream_generation: lease.stream_generation,
            },
            lease: lease.clone(),
        })?;

        let workspace_usage_bytes = prepared_worker
            .as_ref()
            .map(|worker| worker.workspace_usage_bytes);
        if !decision.native_vod
            && let Some(prepared_worker) = prepared_worker
        {
            self.launch_hls_worker(prepared_worker);
        }
        if let (Some(operations), Some(usage)) = (&self.operations, workspace_usage_bytes) {
            if let Ok(snapshot) = self.runtime_snapshot_with_workspace_usage(usage) {
                operations.record_streaming_snapshot(snapshot);
            }
        } else {
            let _ = self.record_runtime_snapshot();
        }

        Ok(PlaybackStartPayload {
            session: self
                .load_session(playback_session_id)?
                .map(to_public_session)
                .ok_or_else(|| anyhow!("playback session disappeared"))?,
            lease: to_public_lease(lease.clone()),
            delivery: decision.receiver.delivery(native_vod::delivery(
                decision.recommended_method,
                &lease.stream_lease_id,
                decision.native_vod,
            )),
            audio_tracks: decision.audio_tracks.clone(),
            audio_track_switch_policy: audio_track_switch_policy_for_method(
                decision.recommended_method,
            ),
            subtitle_tracks: decision.receiver.subtitle_tracks(subtitle_tracks_with_delivery(
                &lease.stream_lease_id,
                &decision.subtitle_tracks,
            )),
            client_start_offset_ms: hls_positions.client_start_offset_ms,
            seek_alignment: hls_positions.seek_alignment,
            bookmark_position_ms: bookmark.and_then(|bookmark| {
                if bookmark.resumable {
                    Some(bookmark.position_ms)
                } else {
                    None
                }
            }),
        })
    }

    pub fn active_playback_sessions(
        &self,
        actor: &ActorContext,
        current_device_only: bool,
        active_within_ms: Option<u64>,
    ) -> Result<Vec<ActivePlaybackSession>> {
        self.cleanup_stale_state()?;
        let user_id = actor
            .user_id()
            .ok_or_else(|| anyhow!("authenticated user required for playback"))?;
        let device_id = if current_device_only {
            Some(
                actor
                    .device_id()
                    .ok_or_else(|| anyhow!("device-bound session required for playback"))?,
            )
        } else {
            None
        };
        let min_last_activity_at_ms = active_within_ms
            .filter(|value| *value > 0)
            .map(|value| TimestampMs::now().0.saturating_sub(value));
        self.store
            .active_sessions_for_user(user_id, device_id, min_last_activity_at_ms)?
            .into_iter()
            .filter_map(|session| self.active_playback_session_for_row(session).transpose())
            .collect()
    }

    pub fn can_actor_view_session(
        &self,
        actor: &ActorContext,
        playback_session_id: PlaybackSessionId,
        current_device_only: bool,
    ) -> Result<bool> {
        Ok(self
            .session_visible_to_actor(actor, playback_session_id, current_device_only)?
            .is_some())
    }

    pub fn playback_session(
        &self,
        actor: &ActorContext,
        playback_session_id: PlaybackSessionId,
        current_device_only: bool,
    ) -> Result<Option<PlaybackSession>> {
        self.session_visible_to_actor(actor, playback_session_id, current_device_only)
            .map(|session| session.map(to_public_session))
    }

    fn session_visible_to_actor(
        &self,
        actor: &ActorContext,
        playback_session_id: PlaybackSessionId,
        current_device_only: bool,
    ) -> Result<Option<PlaybackSessionRow>> {
        self.cleanup_stale_state()?;
        let Some(actor_user_id) = actor.user_id() else {
            return Ok(None);
        };
        let Some(session) = self.load_session(playback_session_id)? else {
            return Ok(None);
        };
        if session.user_id != actor_user_id {
            return Ok(None);
        }
        if current_device_only {
            let Some(actor_device_id) = actor.device_id() else {
                return Ok(None);
            };
            if session.device_id != actor_device_id {
                return Ok(None);
            }
        }
        Ok(Some(session))
    }

    pub fn seek_playback_session(
        &self,
        actor: &ActorContext,
        input: &SeekPlaybackInput,
    ) -> Result<PlaybackSeekPayload> {
        self.cleanup_stale_state()?;
        let session = self
            .load_session(input.playback_session_id)?
            .ok_or_else(|| anyhow!("playback session not found"))?;
        self.ensure_session_actor(actor, &session)?;
        if matches!(session.state, PlaybackState::Ended | PlaybackState::Failed) {
            bail!("playback session is no longer active");
        }

        let native_vod = native_vod::is_native_vod(&session.decision_json);
        let receiver = ReceiverAccess::from_decision_json(&session.decision_json);
        if session.selected_method == PlaybackMethod::DirectFile || native_vod {
            let now_ms = TimestampMs::now().0;
            self.store.record_direct_seek(DirectSeekWrite {
                playback_session_id: session.playback_session_id,
                position_ms: input.position_ms,
                updated_at_ms: now_ms,
            })?;
            let refreshed = self
                .load_session(input.playback_session_id)?
                .ok_or_else(|| anyhow!("playback session disappeared during seek"))?;
            let lease = self
                .load_active_lease(input.playback_session_id)?
                .ok_or_else(|| anyhow!("direct file session is missing an active lease"))?;
            let track_options =
                self.track_options_for_session(&refreshed, &lease.stream_lease_id)?;
            let bookmark_position_ms =
                bookmark_position_hint(refreshed.position_ms, refreshed.runtime_ms);
            return Ok(PlaybackSeekPayload {
                session: to_public_session(refreshed),
                lease: to_public_lease(StreamLeaseRow {
                    requested_position_ms: input.position_ms,
                    ..lease.clone()
                }),
                delivery: receiver.delivery(native_vod::delivery(
                    session.selected_method,
                    &lease.stream_lease_id,
                    native_vod,
                )),
                audio_tracks: track_options.audio_tracks,
                audio_track_switch_policy: audio_track_switch_policy_for_method(
                    PlaybackMethod::DirectFile,
                ),
                subtitle_tracks: track_options.subtitle_tracks,
                client_start_offset_ms: if native_vod { input.position_ms } else { 0 },
                bookmark_position_ms,
                seek_alignment: None,
            });
        }

        let now_ms = TimestampMs::now().0;
        let hls_positions =
            self.planned_hls_positions(session.media_source_id, input.position_ms)?;
        let next_stream_generation = session.current_stream_generation.saturating_add(1).max(1);
        let new_lease = StreamLeaseRow {
            stream_lease_id: StreamLeaseId::new(),
            playback_session_id: session.playback_session_id,
            media_source_id: session.media_source_id,
            route_scope: StreamRouteScope::Hls,
            media_time_origin_ms: hls_positions.worker_start_position_ms,
            requested_position_ms: hls_positions.requested_position_ms,
            stream_generation: next_stream_generation,
            created_at_ms: now_ms,
            last_accessed_at_ms: now_ms,
            expires_at_ms: now_ms + self.session_resume_ttl.as_millis() as u64,
            work_directory: None,
        };
        let work_dir = work_directory_for(
            &self.hls_root_dir,
            session.playback_session_id,
            session.selected_method,
            Some(&new_lease.stream_lease_id),
        );

        let (source, details) = self.source_and_details_for_session(&session)?;
        let output_video_codec = hls_output_video_codec_from_decision_json(&session.decision_json);
        let output_audio_mode = hls_output_audio_mode(&session.decision_json);
        let tone_map_hdr_to_sdr = hls_tone_map_hdr_to_sdr(&session.decision_json);
        let target_video_ref_frames = hls_target_video_ref_frames(&session.decision_json);
        let target_video_level = hls_target_video_level(&session.decision_json);
        let target_video_width = hls_target_video_width(&session.decision_json);
        let target_video_height = hls_target_video_height(&session.decision_json);
        let target_video_bitrate_bps = hls_target_video_bitrate_bps(&session.decision_json);
        let target_audio_bitrate_bps = hls_target_audio_bitrate_bps(&session.decision_json);
        let target_audio_sample_rate_hz = hls_target_audio_sample_rate_hz(&session.decision_json);
        let target_audio_channels = hls_target_audio_channels(&session.decision_json);
        let prepared_worker = self.prepare_hls_worker(
            session.playback_session_id,
            &StreamLeaseRow {
                work_directory: Some(work_dir.display().to_string()),
                ..new_lease.clone()
            },
            session.selected_method,
            &source.path,
            hls_positions.worker_start_position_ms,
            hls_source_video_from_details(&details),
            output_video_codec,
            target_video_ref_frames,
            target_video_level,
            target_video_width,
            target_video_height,
            target_video_bitrate_bps,
            output_audio_mode,
            target_audio_bitrate_bps,
            target_audio_sample_rate_hz,
            target_audio_channels,
            tone_map_hdr_to_sdr,
            session.selected_audio_track_index,
            self.selected_subtitle_for_session(&session)?,
        )?;

        let transcode_execution_path = prepared_worker.transcode_execution_path();
        let new_lease = StreamLeaseRow {
            work_directory: Some(work_dir.display().to_string()),
            ..new_lease
        };
        self.store.record_hls_seek(HlsSeekWrite {
            playback_session_id: session.playback_session_id,
            previous_active_lease_id: session.active_lease_id.clone(),
            previous_lease_expires_at_ms: now_ms + self.lease_grace_window.as_millis() as u64,
            new_lease: new_lease.clone(),
            position_ms: hls_positions.requested_position_ms,
            startup_deadline_at_ms: now_ms + self.startup_timeout.as_millis() as u64,
            transcode_execution_path,
            updated_at_ms: now_ms,
        })?;

        self.launch_hls_worker(prepared_worker);
        self.record_seek_restart();
        let _ = self.record_runtime_snapshot();
        let refreshed = self
            .load_session(session.playback_session_id)?
            .ok_or_else(|| anyhow!("playback session disappeared during seek"))?;
        let active_lease_id = refreshed
            .active_lease_id
            .clone()
            .ok_or_else(|| anyhow!("active lease not set after seek"))?;
        let track_options = self.track_options_for_session(&refreshed, &active_lease_id)?;
        let bookmark_position_ms =
            bookmark_position_hint(refreshed.position_ms, refreshed.runtime_ms);
        Ok(PlaybackSeekPayload {
            session: to_public_session(refreshed),
            lease: to_public_lease(new_lease),
            delivery: receiver.delivery(delivery_urls(session.selected_method, &active_lease_id)),
            audio_tracks: track_options.audio_tracks,
            audio_track_switch_policy: audio_track_switch_policy_for_method(
                session.selected_method,
            ),
            subtitle_tracks: track_options.subtitle_tracks,
            client_start_offset_ms: hls_positions.client_start_offset_ms,
            bookmark_position_ms,
            seek_alignment: hls_positions.seek_alignment,
        })
    }

    pub fn report_playback_progress(
        &self,
        actor: &ActorContext,
        input: &PlaybackProgressInput,
    ) -> Result<PlaybackSession> {
        self.cleanup_stale_state()?;
        let session = self
            .load_session(input.playback_session_id)?
            .ok_or_else(|| anyhow!("playback session not found"))?;
        self.ensure_session_actor(actor, &session)?;
        self.ensure_session_running(&session)?;
        if input
            .volume_level
            .is_some_and(|volume_level| volume_level > 100)
        {
            bail!("volume level must be between 0 and 100");
        }

        let now_ms = TimestampMs::now().0;
        let is_paused = input.is_paused.unwrap_or(session.is_paused);
        let is_muted = input.is_muted.unwrap_or(session.is_muted);
        let volume_level = input.volume_level.or(session.volume_level);
        let active_lease_id = session.active_lease_id;
        let lease_expires_at_ms = active_lease_id
            .as_ref()
            .map(|_| now_ms + self.session_resume_ttl.as_millis() as u64);
        self.store.record_progress(PlaybackProgressWrite {
            playback_session_id: input.playback_session_id,
            active_lease_id,
            position_ms: input.position_ms,
            is_paused,
            is_muted,
            volume_level,
            state: if is_paused {
                PlaybackState::Idle
            } else {
                PlaybackState::Active
            },
            lease_expires_at_ms,
            updated_at_ms: now_ms,
            bookmark: BookmarkWrite {
                user_id: session.user_id,
                library_root_id: session.library_root_id,
                item_kind: session.item_kind,
                item_id: session.item_id.clone(),
                media_source_id: session.media_source_id,
                position_ms: input.position_ms,
                runtime_ms: session.runtime_ms,
                updated_at_ms: now_ms,
            },
        })?;
        self.load_session(input.playback_session_id)?
            .map(to_public_session)
            .ok_or_else(|| anyhow!("playback session disappeared during progress update"))
    }

    pub fn ping_playback_session(
        &self,
        actor: &ActorContext,
        input: &PingPlaybackSessionInput,
    ) -> Result<PlaybackSession> {
        self.cleanup_stale_state()?;
        let session = self
            .load_session(input.playback_session_id)?
            .ok_or_else(|| anyhow!("playback session not found"))?;
        self.ensure_session_actor(actor, &session)?;
        self.ensure_session_running(&session)?;

        let now_ms = TimestampMs::now().0;
        let active_lease_id = session.active_lease_id;
        let lease_expires_at_ms = active_lease_id
            .as_ref()
            .map(|_| now_ms + self.session_resume_ttl.as_millis() as u64);
        self.store.record_ping(PlaybackPingWrite {
            playback_session_id: input.playback_session_id,
            active_lease_id,
            lease_expires_at_ms,
            updated_at_ms: now_ms,
        })?;
        self.load_session(input.playback_session_id)?
            .map(to_public_session)
            .ok_or_else(|| anyhow!("playback session disappeared during ping"))
    }

    /// Ends someone's stream for an administrator, who the caller has already
    /// authorised. The viewer keeps their place and is shown `reason`.
    pub fn stop_playback_session(
        &self,
        playback_session_id: PlaybackSessionId,
        reason: String,
    ) -> Result<PlaybackSession> {
        self.cleanup_stale_state()?;
        let session = self
            .load_session(playback_session_id)?
            .filter(|session| {
                !matches!(session.state, PlaybackState::Ended | PlaybackState::Failed)
            })
            .ok_or_else(|| anyhow!("That stream has already ended."))?;
        let now_ms = TimestampMs::now().0;
        {
            let mut stopped = self.state.stopped_streams.lock();
            stopped.retain(|_, stream| {
                now_ms.saturating_sub(stream.stopped_at_ms) < STOPPED_STREAM_MEMORY_MS
            });
            stopped.insert(
                playback_session_id,
                StoppedStream {
                    user_id: session.user_id,
                    device_id: session.device_id,
                    item_id: session.item_id.clone(),
                    stopped_at_ms: now_ms,
                    reason,
                },
            );
        }
        let position_ms = session.position_ms;
        self.end_loaded_session(session, position_ms)
    }

    fn ensure_stream_not_stopped(&self, decision: &CachedDecision) -> Result<()> {
        let now_ms = TimestampMs::now().0;
        let stopped = self.state.stopped_streams.lock();
        let held = stopped.values().find(|stream| {
            stream.user_id == decision.user_id
                && stream.device_id == decision.device_id
                && stream.item_id == decision.item_id
                && now_ms.saturating_sub(stream.stopped_at_ms) < STOPPED_STREAM_HOLD_MS
        });
        match held {
            Some(stream) => bail!("{}", stream.reason),
            None => Ok(()),
        }
    }

    /// Refuses updates for a finished session, with the administrator's reason when
    /// that is why it finished.
    fn ensure_session_running(&self, session: &PlaybackSessionRow) -> Result<()> {
        if !matches!(session.state, PlaybackState::Ended | PlaybackState::Failed) {
            return Ok(());
        }
        match self
            .state
            .stopped_streams
            .lock()
            .get(&session.playback_session_id)
        {
            Some(stream) => bail!("{}", stream.reason),
            None => bail!("playback session has already ended"),
        }
    }

    pub fn end_playback_session(
        &self,
        actor: &ActorContext,
        input: &EndPlaybackSessionInput,
    ) -> Result<PlaybackSession> {
        self.cleanup_stale_state()?;
        let session = self
            .load_session(input.playback_session_id)?
            .ok_or_else(|| anyhow!("playback session not found"))?;
        self.ensure_session_actor(actor, &session)?;
        self.end_loaded_session(session, input.position_ms)
    }

    fn end_loaded_session(
        &self,
        session: PlaybackSessionRow,
        position_ms: u64,
    ) -> Result<PlaybackSession> {
        let playback_session_id = session.playback_session_id;
        let now_ms = TimestampMs::now().0;
        self.store.end_session(EndPlaybackWrite {
            playback_session_id,
            position_ms,
            updated_at_ms: now_ms,
            bookmark: BookmarkWrite {
                user_id: session.user_id,
                library_root_id: session.library_root_id,
                item_kind: session.item_kind,
                item_id: session.item_id.clone(),
                media_source_id: session.media_source_id,
                position_ms,
                runtime_ms: session.runtime_ms,
                updated_at_ms: now_ms,
            },
        })?;
        if let Some(worker) = self.state.workers.lock().remove(&playback_session_id) {
            let _ = worker
                .command_tx
                .send(WorkerCommand::Stop(WorkerStopReason::End));
        }
        let _ = self.record_runtime_snapshot();
        self.load_session(playback_session_id)?
            .map(to_public_session)
            .ok_or_else(|| anyhow!("playback session disappeared during end"))
    }

    pub fn runtime_tick(&self) -> Result<()> {
        self.cleanup_stale_state()?;
        self.cleanup_decisions();
        let now_ms = TimestampMs::now().0;
        self.stop_idle_workers(self.worker_idle_ttl)?;

        let expired_work_dirs = self.store.expired_work_dirs(now_ms)?;
        let active_leases = self
            .state
            .live_worker_leases
            .lock()
            .iter()
            .cloned()
            .collect::<HashSet<_>>();
        for (lease_id, work_dir) in expired_work_dirs {
            if active_leases.contains(&lease_id) {
                continue;
            }
            let _ = fs::remove_dir_all(&work_dir);
            self.store.clear_lease_work_directory(lease_id)?;
        }
        let removed_orphans = self.cleanup_orphaned_hls_workdirs()?;
        self.record_hls_workspace_cleanup(removed_orphans);
        self.record_runtime_snapshot()?;
        Ok(())
    }

    pub fn recover_streaming_state(&self) -> Result<()> {
        fs::create_dir_all(&self.hls_root_dir)?;
        if self.hls_root_dir.exists() {
            for entry in fs::read_dir(&self.hls_root_dir)? {
                let entry = entry?;
                let _ = fs::remove_dir_all(entry.path());
            }
        }
        let now_ms = TimestampMs::now().0;
        self.store.recover_streaming_state(now_ms)?;
        let removed_orphans = self.cleanup_orphaned_hls_workdirs()?;
        self.record_hls_workspace_cleanup(removed_orphans);
        self.record_runtime_snapshot()?;
        Ok(())
    }

    pub fn cleanup_runtime_state_now(&self) -> Result<PlaybackCleanupReport> {
        self.cleanup_stale_state()?;
        let removed_work_directories = self.cleanup_orphaned_hls_workdirs()?;
        self.record_hls_workspace_cleanup(removed_work_directories);
        self.record_runtime_snapshot()?;
        Ok(PlaybackCleanupReport {
            removed_work_directories,
            workspace_usage_bytes: self.hls_workspace_usage_bytes()?,
        })
    }

    pub fn reset_hls_workdir(&self) -> Result<PlaybackCleanupReport> {
        if self.has_active_hls_sessions()?
            || crate::live_tv::stream::has_active_streams_in(&self.hls_root_dir)
        {
            bail!("cannot reset the HLS workspace while active HLS playback sessions exist");
        }
        if self.hls_root_dir.exists() {
            for entry in fs::read_dir(&self.hls_root_dir)? {
                let entry = entry?;
                let path = entry.path();
                if path.is_dir() {
                    let _ = fs::remove_dir_all(&path);
                } else {
                    let _ = fs::remove_file(&path);
                }
            }
        }
        self.store.clear_all_work_directories()?;
        self.record_hls_workspace_cleanup(1);
        self.record_runtime_snapshot()?;
        Ok(PlaybackCleanupReport {
            removed_work_directories: 1,
            workspace_usage_bytes: 0,
        })
    }

    pub fn shutdown_workers(&self) {
        let workers = self
            .state
            .workers
            .lock()
            .drain()
            .map(|(_, worker)| worker)
            .collect::<Vec<_>>();
        for worker in workers {
            let _ = worker
                .command_tx
                .send(WorkerCommand::Stop(WorkerStopReason::Shutdown));
        }
    }

    fn resolve_movie(&self, movie: MovieRecord) -> Result<ResolvedPlaybackItem> {
        if !movie.metadata_complete {
            bail!("movie metadata is not complete");
        }
        Ok(ResolvedPlaybackItem {
            item_kind: PlaybackItemKind::Movie,
            item_id: movie.id.to_string(),
            library_root_id: movie.library_root_id,
            media_sources: self.repository.list_media_sources_for_movie(movie.id)?,
        })
    }

    fn resolve_episode(&self, episode: EpisodeRecord) -> Result<ResolvedPlaybackItem> {
        if !episode.metadata_complete {
            bail!("episode metadata is not complete");
        }
        let series = self
            .repository
            .get_series(episode.series_id)?
            .ok_or_else(|| anyhow!("series not found for episode"))?;
        Ok(ResolvedPlaybackItem {
            item_kind: PlaybackItemKind::Episode,
            item_id: episode.id.to_string(),
            library_root_id: series.library_root_id,
            media_sources: self.repository.list_media_sources_for_episode(episode.id)?,
        })
    }

    /// Every file of the item this actor may play, with how it would play on the device.
    /// `only` limits this to one file. Track numbers belong to one file, so a file
    /// without the selected tracks is left out unless no file has them.
    fn playable_sources(
        &self,
        actor: &ActorContext,
        item: &ResolvedPlaybackItem,
        source_allowed: &dyn Fn(&MediaSourceRecord) -> bool,
        only: Option<MediaSourceId>,
        playback_profile: &PlaybackProfile,
        selected_audio_track_index: Option<u32>,
        selected_subtitle_track_index: Option<u32>,
    ) -> Result<Vec<SelectedPlaybackSource>> {
        let mut playable = Vec::new();
        let mut missing_track = None;
        for source in &item.media_sources {
            if source.availability != MediaSourceAvailability::Available
                || source.probe_status != MediaSourceProbeStatus::Ready
                || only.is_some_and(|id| id != source.id)
                || !source_allowed(source)
            {
                continue;
            }
            let Some(details_json) = source.technical_details_json.as_deref() else {
                continue;
            };
            let details = serde_json::from_str::<MediaSourceTechnicalDetails>(details_json)
                .map_err(|error| {
                    anyhow!(
                        "invalid stored technical details for {}: {error}",
                        source.id
                    )
                })?;
            let audio_tracks = details
                .audio_tracks
                .iter()
                .map(|track| PlaybackAudioTrackOption {
                    stream_index: track.stream_index,
                    codec: track.codec.clone(),
                    profile: track.profile.clone(),
                    language: track.language.clone(),
                    channels: track.channels,
                    bitrate_bps: track.bitrate_bps,
                    sample_rate_hz: track.sample_rate_hz,
                    bit_depth: track.bit_depth,
                    channel_layout: track.channel_layout.clone(),
                    is_default: track.is_default,
                    title: track.title.clone(),
                })
                .collect::<Vec<_>>();
            let subtitle_tracks = self
                .artifacts
                .subtitle_tracks_for_source(source, &details)?;
            let tracks = choose_audio_track(&details.audio_tracks, selected_audio_track_index)
                .and_then(|audio| {
                    choose_playback_subtitle_track(&subtitle_tracks, selected_subtitle_track_index)
                        .map(|subtitle| (audio, subtitle))
                });
            let (chosen_audio_track, selected_subtitle_track) = match tracks {
                Ok(tracks) => tracks,
                Err(error) => {
                    missing_track = Some(error);
                    continue;
                }
            };
            let selected_audio_track = decision::prefer_playable_audio_track(
                &details.audio_tracks,
                chosen_audio_track,
                selected_audio_track_index.is_some(),
                playback_profile,
            );
            let selected_audio_track_index = selected_audio_track.map(|track| track.stream_index);
            let selected_subtitle_track_index =
                selected_subtitle_track.map(|track| track.stream_index);

            let (
                recommended_method,
                candidate_methods,
                reason_codes,
                transcode_plan_summary,
                output_video_codec,
                tone_map_hdr_to_sdr,
            ) = decision_for_source(
                actor,
                source,
                &details,
                playback_profile,
                selected_audio_track,
                selected_subtitle_track,
                self.remote_bitrate_cap_bps,
                self.transcode.supports_hls_remux()
                    && (!native_vod::uses_native_hls(playback_profile)
                        || self
                            .artifacts
                            .ready_seek_artifact(source.id)?
                            .is_some_and(|artifact| !artifact.seek_points_ms.is_empty())),
                self.transcode.supports_hls_transcode(),
                &self.transcode_output_preferences,
            );

            playable.push(SelectedPlaybackSource {
                source: source.clone(),
                technical_details: details,
                selected_audio_track_index,
                selected_subtitle_track_index,
                recommended_method,
                candidate_methods,
                reason_codes,
                audio_tracks,
                subtitle_tracks,
                transcode_plan_summary,
                output_video_codec,
                tone_map_hdr_to_sdr,
            });
        }
        match missing_track {
            Some(error) if playable.is_empty() => Err(error),
            _ => Ok(playable),
        }
    }

    fn ensure_decision_actor(&self, actor: &ActorContext, decision: &CachedDecision) -> Result<()> {
        let Some(actor_user_id) = actor.user_id() else {
            bail!("authenticated user required for playback");
        };
        let Some(actor_session_id) = actor.session_id() else {
            bail!("authenticated session required for playback");
        };
        let Some(actor_device_id) = actor.device_id() else {
            bail!("device-bound session required for playback");
        };
        if actor_user_id != decision.user_id
            || actor_session_id != decision.auth_session_id
            || actor_device_id != decision.device_id
        {
            bail!("playback decision does not belong to the current actor");
        }
        Ok(())
    }

    fn ensure_session_actor(
        &self,
        actor: &ActorContext,
        session: &PlaybackSessionRow,
    ) -> Result<()> {
        let Some(actor_user_id) = actor.user_id() else {
            bail!("authenticated user required for playback session control");
        };
        if actor_user_id != session.user_id {
            bail!("playback session does not belong to the current user");
        }
        Ok(())
    }

    fn bookmark_for_identity(
        &self,
        user_id: UserId,
        decision: &CachedDecision,
    ) -> Result<Option<PlaybackBookmark>> {
        let item = ResolvedPlaybackItem {
            item_kind: decision.item_kind,
            item_id: decision.item_id.clone(),
            library_root_id: decision.library_root_id,
            media_sources: Vec::new(),
        };
        self.bookmark_for_item(user_id, &item)
    }

    fn planned_hls_positions(
        &self,
        media_source_id: MediaSourceId,
        requested_position_ms: u64,
    ) -> Result<PlannedHlsPositions> {
        let (worker_start_position_ms, seek_alignment) = self
            .artifacts
            .ready_seek_artifact(media_source_id)?
            .and_then(|artifact| {
                nearest_seek_point_at_or_before(&artifact.seek_points_ms, requested_position_ms)
                    .map(|position| (position, SeekAlignment::Keyframe))
            })
            .unwrap_or((requested_position_ms, SeekAlignment::Approximate));
        Ok(PlannedHlsPositions {
            worker_start_position_ms,
            requested_position_ms,
            client_start_offset_ms: requested_position_ms.saturating_sub(worker_start_position_ms),
            seek_alignment: Some(seek_alignment),
        })
    }

    fn preempt_device_sessions(&self, user_id: UserId, device_id: DeviceId) -> Result<()> {
        let now_ms = TimestampMs::now().0;
        let sessions = self
            .store
            .preempt_device_sessions(user_id, device_id, now_ms, |row| {
                !ReceiverAccess::from_decision_json(&row.decision_json).is_cast()
            })?;
        if sessions.is_empty() {
            return Ok(());
        }

        for session in sessions {
            if let Some(worker) = self
                .state
                .workers
                .lock()
                .remove(&session.playback_session_id)
            {
                let _ = worker
                    .command_tx
                    .send(WorkerCommand::Stop(WorkerStopReason::End));
                self.state
                    .live_worker_leases
                    .lock()
                    .remove(&worker.lease_id);
            }
        }
        let _ = self.record_runtime_snapshot();
        Ok(())
    }

    fn cleanup_stale_state(&self) -> Result<()> {
        let now_ms = TimestampMs::now().0;
        let session_expiry_ms = now_ms.saturating_sub(self.session_resume_ttl.as_millis() as u64);
        self.store.cleanup_stale_state(now_ms, session_expiry_ms)
    }

    fn cleanup_decisions(&self) {
        let now_ms = TimestampMs::now().0;
        self.state
            .decision_cache
            .lock()
            .retain(|_, decision| decision.expires_at_ms > now_ms);
    }

    pub fn runtime_snapshot(&self) -> Result<StreamingSnapshot> {
        self.runtime_snapshot_with_workspace_usage(self.hls_workspace_usage_bytes()?)
    }

    fn runtime_snapshot_with_workspace_usage(
        &self,
        workspace_usage_bytes: u64,
    ) -> Result<StreamingSnapshot> {
        let seek_artifact_counts =
            self.artifacts
                .seek_artifact_counts(None)
                .unwrap_or(SeekArtifactCounts {
                    ready: 0,
                    pending: 0,
                    failed: 0,
                });
        Ok(StreamingSnapshot {
            active_direct_file_sessions: self
                .store
                .active_session_count_for_method(PlaybackMethod::DirectFile)?,
            active_hls_remux_sessions: self
                .store
                .active_session_count_for_method(PlaybackMethod::HlsRemux)?,
            active_hls_transcode_sessions: self
                .store
                .active_session_count_for_method(PlaybackMethod::HlsTranscode)?,
            active_hls_workers: self.state.workers.lock().len() as u64,
            worker_limit: self.max_concurrent_workers as u64,
            workspace_usage_bytes,
            workspace_budget_bytes: self.hls_workspace_budget_bytes,
            seek_artifacts_ready: seek_artifact_counts.ready as u64,
            seek_artifacts_pending: seek_artifact_counts.pending as u64,
            seek_artifacts_failed: seek_artifact_counts.failed as u64,
            ..StreamingSnapshot::default()
        })
    }

    fn record_runtime_snapshot(&self) -> Result<()> {
        if let Some(operations) = self.operations.as_ref() {
            operations.record_streaming_snapshot(self.runtime_snapshot()?);
        }
        Ok(())
    }

    fn record_worker_capacity_rejection(&self) {
        if let Some(operations) = self.operations.as_ref() {
            operations.record_stream_capacity_rejection();
        }
    }

    fn record_seek_restart(&self) {
        if let Some(operations) = self.operations.as_ref() {
            operations.record_seek_restart();
        }
    }

    fn record_hls_workspace_cleanup(&self, removed_count: u64) {
        if let Some(operations) = self.operations.as_ref() {
            operations.record_hls_workspace_cleanup(removed_count);
        }
    }

    /// None when the session ended after `session` was read, for example because its
    /// worker stopped: ending one takes its lease away.
    fn active_playback_session_for_row(
        &self,
        session: PlaybackSessionRow,
    ) -> Result<Option<ActivePlaybackSession>> {
        let Some(lease) = self.load_active_lease(session.playback_session_id)? else {
            return Ok(None);
        };
        let track_options = self.track_options_for_session(&session, &lease.stream_lease_id)?;
        let selected_method = session.selected_method;
        let native_vod = native_vod::is_native_vod(&session.decision_json);
        let receiver = ReceiverAccess::from_decision_json(&session.decision_json);
        Ok(Some(ActivePlaybackSession {
            session: to_public_session(session),
            lease: to_public_lease(lease.clone()),
            delivery: receiver.delivery(native_vod::delivery(
                selected_method,
                &lease.stream_lease_id,
                native_vod,
            )),
            audio_tracks: track_options.audio_tracks,
            audio_track_switch_policy: audio_track_switch_policy_for_method(selected_method),
            subtitle_tracks: track_options.subtitle_tracks,
        }))
    }

    fn has_active_hls_sessions(&self) -> Result<bool> {
        self.store.has_active_hls_sessions()
    }

    fn hls_workspace_usage_bytes(&self) -> Result<u64> {
        hls_worker::hls_workspace_usage_bytes(&self.hls_root_dir)
    }

    fn cleanup_orphaned_hls_workdirs(&self) -> Result<u64> {
        fs::create_dir_all(&self.hls_root_dir)?;
        let referenced = self.store.live_work_directories()?;
        let live_worker_leases = self
            .state
            .live_worker_leases
            .lock()
            .iter()
            .cloned()
            .collect::<Vec<_>>();
        let active_worker_dirs = self.store.work_directories_for_leases(live_worker_leases)?;

        let mut removed = 0_u64;
        for entry in fs::read_dir(&self.hls_root_dir)? {
            let entry = entry?;
            let path = entry.path();
            // Live TV owns its worker lifetime outside the VOD lease table.
            // Keep the namespace even during the short interval between buffer
            // creation and worker registration to avoid a startup/sweep race.
            if entry.file_name() == crate::live_tv::stream::WORK_DIRECTORY {
                continue;
            }
            if !path.is_dir() {
                let _ = fs::remove_file(&path);
                removed = removed.saturating_add(1);
                continue;
            }
            if hls_worker::work_directory_tree_is_live(&path, &referenced)
                || hls_worker::work_directory_tree_is_live(&path, &active_worker_dirs)
            {
                continue;
            }
            let _ = fs::remove_dir_all(&path);
            removed = removed.saturating_add(1);
        }
        Ok(removed)
    }

    fn load_session(
        &self,
        playback_session_id: PlaybackSessionId,
    ) -> Result<Option<PlaybackSessionRow>> {
        self.store.load_session(playback_session_id)
    }

    fn load_active_lease(
        &self,
        playback_session_id: PlaybackSessionId,
    ) -> Result<Option<StreamLeaseRow>> {
        self.store.load_active_lease(playback_session_id)
    }

    fn source_and_details_for_session(
        &self,
        session: &PlaybackSessionRow,
    ) -> Result<(MediaSourceRecord, MediaSourceTechnicalDetails)> {
        let item = self.resolve_item(&session.item_id)?;
        let source = item
            .media_sources
            .into_iter()
            .find(|source| source.id == session.media_source_id)
            .ok_or_else(|| anyhow!("media source not found for playback session"))?;
        let details_json = source
            .technical_details_json
            .as_deref()
            .ok_or_else(|| anyhow!("media source is missing technical details"))?;
        let details =
            serde_json::from_str::<MediaSourceTechnicalDetails>(details_json).map_err(|error| {
                anyhow!(
                    "invalid stored technical details for {}: {error}",
                    source.id
                )
            })?;
        Ok((source, details))
    }

    fn selected_subtitle_for_session(
        &self,
        session: &PlaybackSessionRow,
    ) -> Result<Option<HlsSubtitleTrack>> {
        let (source, details) = self.source_and_details_for_session(session)?;
        let subtitle_tracks = self
            .artifacts
            .subtitle_tracks_for_source(&source, &details)?;
        let selected_subtitle_track = subtitle_tracks
            .into_iter()
            .find(|track| Some(track.stream_index) == session.selected_subtitle_track_index);
        self.hls_subtitle_track_for_option(&source, &details, selected_subtitle_track.as_ref())
    }

    fn hls_subtitle_track_for_option(
        &self,
        source: &MediaSourceRecord,
        details: &MediaSourceTechnicalDetails,
        selected_subtitle_track: Option<&PlaybackSubtitleTrackOption>,
    ) -> Result<Option<HlsSubtitleTrack>> {
        let Some(selected_subtitle_track) = selected_subtitle_track else {
            return Ok(None);
        };
        let record = self
            .artifacts
            .subtitle_artifact_record(source.id, selected_subtitle_track.stream_index)?;
        let source_path = record
            .as_ref()
            .map(|record| PathBuf::from(&record.subtitle_source_path));
        let artifact_path = record
            .and_then(|record| record.artifact_path)
            .map(PathBuf::from);
        let fonts_dir = if hls_text_subtitle_requires_fonts(selected_subtitle_track) {
            self.artifacts
                .ensure_subtitle_font_attachments(source, details)?
        } else {
            None
        };
        Ok(Some(HlsSubtitleTrack {
            option: selected_subtitle_track.clone(),
            source_path,
            artifact_path,
            fonts_dir,
        }))
    }

    fn track_options_for_session(
        &self,
        session: &PlaybackSessionRow,
        lease_id: &StreamLeaseId,
    ) -> Result<SessionTrackOptions> {
        let (source, details) = self.source_and_details_for_session(session)?;
        let subtitle_tracks = ReceiverAccess::from_decision_json(&session.decision_json)
            .subtitle_tracks(subtitle_tracks_with_delivery(
                lease_id,
                &self
                    .artifacts
                    .subtitle_tracks_for_source(&source, &details)?,
            ));
        let audio_tracks = details
            .audio_tracks
            .into_iter()
            .map(|track| PlaybackAudioTrackOption {
                stream_index: track.stream_index,
                codec: track.codec,
                profile: track.profile,
                language: track.language,
                channels: track.channels,
                bitrate_bps: track.bitrate_bps,
                sample_rate_hz: track.sample_rate_hz,
                bit_depth: track.bit_depth,
                channel_layout: track.channel_layout,
                is_default: track.is_default,
                title: track.title,
            })
            .collect();
        Ok(SessionTrackOptions {
            audio_tracks,
            subtitle_tracks,
        })
    }
}

fn work_directory_for(
    root: &Path,
    playback_session_id: PlaybackSessionId,
    method: PlaybackMethod,
    lease_id: Option<&StreamLeaseId>,
) -> PathBuf {
    let mut path = root
        .join(playback_session_id.to_string())
        .join(method.as_str());
    if let Some(lease_id) = lease_id {
        path = path.join(lease_id.to_string());
    }
    path
}

fn hls_video_range_for_manifest(
    method: PlaybackMethod,
    source_color_range: Option<&str>,
    source_color_range_type: Option<&str>,
    source_color_transfer: Option<&str>,
) -> Option<String> {
    let source_range = hls_source_video_range(
        source_color_range,
        source_color_range_type,
        source_color_transfer,
    )?;
    if method == PlaybackMethod::HlsTranscode {
        return Some("SDR".to_string());
    }
    Some(source_range)
}

fn hls_supplemental_codecs_for_manifest(
    method: PlaybackMethod,
    source_video_codec: Option<&str>,
    manifest_video_codec: Option<&str>,
    source_color_range_type: Option<&str>,
    dovi_profile: Option<u32>,
    dovi_level: Option<u32>,
    dovi_bl_signal_compatibility_id: Option<u32>,
) -> Option<String> {
    if method != PlaybackMethod::HlsRemux {
        return None;
    }
    if let Some(dovi_codec) = hls_dovi_supplemental_codec(
        source_video_codec,
        dovi_profile,
        dovi_level,
        dovi_bl_signal_compatibility_id,
    ) {
        return Some(dovi_codec);
    }
    if !matches_normalized(source_color_range_type, &["hdr10plus", "hdr10_plus"]) {
        return None;
    }
    manifest_video_codec
        .map(str::trim)
        .filter(|codec| !codec.is_empty())
        .map(|codec| format!("{codec}/cdm4"))
}

fn hls_dovi_supplemental_codec(
    source_video_codec: Option<&str>,
    dovi_profile: Option<u32>,
    dovi_level: Option<u32>,
    dovi_bl_signal_compatibility_id: Option<u32>,
) -> Option<String> {
    let profile = dovi_profile?;
    let level = dovi_level?;
    let range = match dovi_bl_signal_compatibility_id? {
        1 => "db1p",
        4 => "db4h",
        _ => return None,
    };
    let fourcc = source_video_codec
        .map(str::trim)
        .filter(|codec| codec.eq_ignore_ascii_case("av1"))
        .map(|_| "dav1")
        .unwrap_or("dvh1");
    Some(format!("{fourcc}.{profile:02}.{level:02}/{range}"))
}

fn hls_source_video_range(
    color_range: Option<&str>,
    color_range_type: Option<&str>,
    color_transfer: Option<&str>,
) -> Option<String> {
    if matches_normalized(color_range, &["sdr"]) || matches_normalized(color_range_type, &["sdr"]) {
        return Some("SDR".to_string());
    }
    if matches_normalized(color_transfer, &["arib-std-b67"])
        || matches_normalized(color_range_type, &["hlg", "doviwithhlg", "dovi_with_hlg"])
    {
        return Some("HLG".to_string());
    }
    if matches_normalized(color_range, &["hdr"])
        || matches_normalized(
            color_range_type,
            &[
                "hdr10",
                "hdr10plus",
                "hdr10_plus",
                "dovi",
                "doviwithhdr10",
                "dovi_with_hdr10",
                "doviwithhdr10plus",
                "dovi_with_hdr10_plus",
            ],
        )
        || matches_normalized(color_transfer, &["smpte2084"])
    {
        return Some("PQ".to_string());
    }
    None
}

fn matches_normalized(value: Option<&str>, candidates: &[&str]) -> bool {
    let Some(value) = value else {
        return false;
    };
    let normalized = value
        .trim()
        .to_ascii_lowercase()
        .replace([' ', '-', '_'], "");
    candidates
        .iter()
        .map(|candidate| candidate.replace([' ', '-', '_'], ""))
        .any(|candidate| candidate == normalized)
}

fn delivery_urls(method: PlaybackMethod, lease_id: &StreamLeaseId) -> StreamDeliveryUrls {
    match method {
        PlaybackMethod::DirectFile => StreamDeliveryUrls {
            file_url: Some(format!("/media/leases/{}/file", lease_id)),
            master_manifest_url: None,
            variant_manifest_url: None,
        },
        PlaybackMethod::HlsRemux | PlaybackMethod::HlsTranscode => StreamDeliveryUrls {
            file_url: None,
            master_manifest_url: Some(format!("/media/leases/{}/master.m3u8", lease_id)),
            variant_manifest_url: Some(format!("/media/leases/{}/variant.m3u8", lease_id)),
        },
        PlaybackMethod::Unsupported => StreamDeliveryUrls {
            file_url: None,
            master_manifest_url: None,
            variant_manifest_url: None,
        },
    }
}

fn hls_text_subtitle_requires_fonts(track: &PlaybackSubtitleTrackOption) -> bool {
    track.requires_transcode
        && matches!(
            track.delivery_kind,
            SubtitleDeliveryKind::EmbeddedText | SubtitleDeliveryKind::ExternalText
        )
}

fn audio_track_switch_policy_for_method(_method: PlaybackMethod) -> PlaybackTrackSwitchPolicy {
    PlaybackTrackSwitchPolicy::RestartPlayback
}

fn subtitle_tracks_with_delivery(
    lease_id: &StreamLeaseId,
    tracks: &[PlaybackSubtitleTrackOption],
) -> Vec<PlaybackSubtitleTrackOption> {
    tracks
        .iter()
        .cloned()
        .map(|mut track| {
            // A pending track has an address too: the first request for it starts the
            // extraction, and answers 503 until the text is there.
            track.delivery_url = if track.status != PlaybackSubtitleTrackStatus::Unavailable
                && !track.requires_transcode
            {
                Some(format!(
                    "/media/leases/{}/subtitles/{}",
                    lease_id, track.stream_index
                ))
            } else {
                None
            };
            track
        })
        .collect()
}

fn mime_type_for_path_and_container(path: &str, container: Option<&str>) -> &'static str {
    if normalize_text(container) == Some("mp4".to_string()) {
        return "video/mp4";
    }
    match path
        .rsplit('.')
        .next()
        .map(|extension| extension.to_ascii_lowercase())
    {
        Some(extension) if extension == "mp4" => "video/mp4",
        Some(extension) if extension == "m4v" => "video/mp4",
        Some(extension) if extension == "mkv" => "video/x-matroska",
        Some(extension) if extension == "webm" => "video/webm",
        Some(extension) if extension == "mov" => "video/quicktime",
        Some(extension) if extension == "avi" => "video/x-msvideo",
        Some(extension) if extension == "mp3" => "audio/mpeg",
        _ => "application/octet-stream",
    }
}

fn bookmark_media_source(item: &ResolvedPlaybackItem) -> Result<&MediaSourceRecord> {
    item.media_sources
        .iter()
        .find(|source| {
            source.availability == MediaSourceAvailability::Available
                && source.probe_status == MediaSourceProbeStatus::Ready
        })
        .or_else(|| item.media_sources.first())
        .ok_or_else(|| anyhow!("media item has no sources"))
}

fn media_source_runtime_ms(source: &MediaSourceRecord) -> Result<Option<u64>> {
    source
        .technical_details_json
        .as_deref()
        .map(|details_json| serde_json::from_str::<MediaSourceTechnicalDetails>(details_json))
        .transpose()
        .map_err(|error| {
            anyhow!(
                "invalid stored technical details for {}: {error}",
                source.id
            )
        })
        .map(|details| details.and_then(|details| details.duration_ms))
}

fn to_public_session(row: PlaybackSessionRow) -> PlaybackSession {
    PlaybackSession {
        id: row.playback_session_id,
        auth_session_id: row.auth_session_id,
        user_id: row.user_id,
        device_id: row.device_id,
        item_kind: row.item_kind,
        item_id: row.item_id,
        media_source_id: row.media_source_id,
        selected_method: row.selected_method,
        state: row.state,
        position_ms: row.position_ms,
        is_paused: row.is_paused,
        is_muted: row.is_muted,
        volume_level: row.volume_level,
        runtime_ms: row.runtime_ms,
        selected_audio_track_index: row.selected_audio_track_index,
        selected_subtitle_track_index: row.selected_subtitle_track_index,
        started_at_ms: TimestampMs(row.started_at_ms),
        updated_at_ms: TimestampMs(row.updated_at_ms),
        last_activity_at_ms: TimestampMs(row.last_activity_at_ms),
        stopped_at_ms: row.stopped_at_ms.map(TimestampMs),
        worker_attached: row.worker_attached,
        transcode_execution_path: row.transcode_execution_path,
        terminal_failure_summary: row.terminal_failure_summary,
        active_lease_id: row.active_lease_id,
        active_lease_expires_at_ms: row.active_lease_expires_at_ms.map(TimestampMs),
    }
}

fn to_public_lease(row: StreamLeaseRow) -> StreamLease {
    StreamLease {
        id: row.stream_lease_id,
        playback_session_id: row.playback_session_id,
        route_scope: row.route_scope,
        media_time_origin_ms: TimestampMs(row.media_time_origin_ms),
        requested_position_ms: TimestampMs(row.requested_position_ms),
        created_at_ms: TimestampMs(row.created_at_ms),
        last_accessed_at_ms: TimestampMs(row.last_accessed_at_ms),
        expires_at_ms: TimestampMs(row.expires_at_ms),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hls_video_range_should_follow_jellyfin_copy_mapping() {
        assert_eq!(
            hls_video_range_for_manifest(
                PlaybackMethod::HlsRemux,
                Some("hdr"),
                Some("hdr10"),
                Some("smpte2084"),
            )
            .as_deref(),
            Some("PQ")
        );
        assert_eq!(
            hls_video_range_for_manifest(
                PlaybackMethod::HlsRemux,
                Some("hdr"),
                Some("hlg"),
                Some("arib-std-b67"),
            )
            .as_deref(),
            Some("HLG")
        );
        assert_eq!(
            hls_video_range_for_manifest(
                PlaybackMethod::HlsRemux,
                Some("sdr"),
                Some("sdr"),
                Some("bt709"),
            )
            .as_deref(),
            Some("SDR")
        );
    }

    #[test]
    fn hls_video_range_should_mark_transcoded_known_sources_as_sdr() {
        assert_eq!(
            hls_video_range_for_manifest(
                PlaybackMethod::HlsTranscode,
                Some("hdr"),
                Some("hdr10"),
                Some("smpte2084"),
            )
            .as_deref(),
            Some("SDR")
        );
    }

    #[test]
    fn hls_supplemental_codecs_should_follow_jellyfin_dovi_copy_mapping() {
        assert_eq!(
            hls_supplemental_codecs_for_manifest(
                PlaybackMethod::HlsRemux,
                Some("hevc"),
                Some("hvc1.2.4.L120.90"),
                Some("dovi_with_hdr10_plus"),
                Some(8),
                Some(6),
                Some(1),
            )
            .as_deref(),
            Some("dvh1.08.06/db1p")
        );
        assert_eq!(
            hls_supplemental_codecs_for_manifest(
                PlaybackMethod::HlsRemux,
                Some("av1"),
                Some("av01.0.13M.10"),
                Some("dovi_with_hlg"),
                Some(10),
                Some(9),
                Some(4),
            )
            .as_deref(),
            Some("dav1.10.09/db4h")
        );
    }

    #[test]
    fn hls_supplemental_codecs_should_skip_transcode_and_unsupported_dovi() {
        assert_eq!(
            hls_supplemental_codecs_for_manifest(
                PlaybackMethod::HlsTranscode,
                Some("hevc"),
                Some("hvc1.2.4.L120.90"),
                Some("hdr10_plus"),
                Some(8),
                Some(6),
                Some(1),
            ),
            None
        );
        assert_eq!(
            hls_supplemental_codecs_for_manifest(
                PlaybackMethod::HlsRemux,
                Some("hevc"),
                Some("hvc1.2.4.L120.90"),
                None,
                Some(8),
                Some(6),
                Some(2),
            ),
            None
        );
    }

    #[test]
    fn hls_supplemental_codecs_should_follow_jellyfin_hdr10_plus_copy_mapping() {
        assert_eq!(
            hls_supplemental_codecs_for_manifest(
                PlaybackMethod::HlsRemux,
                Some("hevc"),
                Some("hvc1.2.4.L153.B0"),
                Some("hdr10_plus"),
                None,
                None,
                None,
            )
            .as_deref(),
            Some("hvc1.2.4.L153.B0/cdm4")
        );
        assert_eq!(
            hls_supplemental_codecs_for_manifest(
                PlaybackMethod::HlsRemux,
                Some("h264"),
                Some("avc1.640029"),
                Some("hdr10plus"),
                None,
                None,
                None,
            )
            .as_deref(),
            Some("avc1.640029/cdm4")
        );
    }

    #[test]
    fn hls_supplemental_codecs_should_skip_hdr10_plus_without_manifest_video_codec() {
        assert_eq!(
            hls_supplemental_codecs_for_manifest(
                PlaybackMethod::HlsRemux,
                Some("hevc"),
                None,
                Some("hdr10_plus"),
                None,
                None,
                None,
            ),
            None
        );
    }
}
