use std::ops::Range;
use std::path::PathBuf;

use anyhow::Result;
use volt_model::identity::ids::StreamLeaseId;
use volt_model::playback::session::StreamRouteScope;
use volt_model::playback::state::PlaybackState;

use crate::library::repository::LibraryRepository;
use crate::playback::store::{LeaseAccessRow, LeaseTouchResult};

use super::hls::{
    HlsManifestCodecSource, hls_manifest_bandwidth_bps_from_session,
    hls_manifest_codecs_from_session, hls_manifest_dimensions_from_session,
    hls_subtitle_renditions_from_session,
};
use super::{
    PlaybackService, hls_supplemental_codecs_for_manifest, hls_video_range_for_manifest,
    mime_type_for_path_and_container,
};

#[derive(Debug, Clone)]
pub struct DirectLeaseAccess {
    pub path: String,
    pub mime_type: String,
}

#[derive(Debug, Clone)]
pub struct HlsLeaseAccess {
    pub native_vod: bool,
    pub work_directory: PathBuf,
    pub runtime_ms: Option<u64>,
    pub bitrate_bps: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub frame_rate: Option<f64>,
    pub video_range: Option<String>,
    pub supplemental_codecs: Option<String>,
    pub codecs: Vec<String>,
    pub subtitle_renditions: Vec<HlsSubtitleRendition>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HlsSubtitleRendition {
    pub stream_index: u32,
    pub name: String,
    pub language: String,
    pub is_default: bool,
    pub is_forced: bool,
    pub is_sdh: bool,
}

#[derive(Debug, Clone)]
pub struct SubtitleLeaseAccess {
    pub content_type: String,
    pub contents: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LeaseAccessError {
    Unknown,
    Expired,
    WrongScope,
    WorkerStarting,
    SessionFailed(Option<String>),
}

impl<R> PlaybackService<R>
where
    R: LibraryRepository + Clone + 'static,
{
    pub(crate) fn profile_session_for_lease(&self,lease_id:&StreamLeaseId)->Result<Option<volt_model::playback::session::PlaybackSession>> {
        Ok(self.store.load_lease_access(lease_id)?.map(|a|super::to_public_session(a.session)))
    }
    /// Whether a TV that isn't a Volt client may fetch this lease's stream.
    pub(crate) fn lease_allows_receiver(&self, lease_id: &StreamLeaseId) -> Result<bool> {
        Ok(self.store.load_lease_access(lease_id)?.is_some_and(|access| {
            super::ReceiverAccess::from_decision_json(&access.session.decision_json).allowed()
        }))
    }

    pub fn lease_file_access(
        &self,
        lease_id: &StreamLeaseId,
    ) -> Result<DirectLeaseAccess, LeaseAccessError> {
        self.cleanup_stale_state()
            .map_err(|_| LeaseAccessError::Unknown)?;
        let access = self
            .store
            .load_lease_access(lease_id)
            .map_err(|_| LeaseAccessError::Unknown)?
            .ok_or(LeaseAccessError::Unknown)?;
        if access.lease.route_scope != StreamRouteScope::File {
            return Err(LeaseAccessError::WrongScope);
        }
        if access.session.state == PlaybackState::Failed {
            return Err(LeaseAccessError::SessionFailed(
                access.session.terminal_failure_summary.clone(),
            ));
        }
        self.touch_lease(&access, true)?;
        Ok(DirectLeaseAccess {
            path: access.absolute_path.clone(),
            mime_type: mime_type_for_path_and_container(
                &access.absolute_path,
                access.container.as_deref(),
            )
            .to_string(),
        })
    }

    pub fn lease_hls_access(
        &self,
        lease_id: &StreamLeaseId,
    ) -> Result<HlsLeaseAccess, LeaseAccessError> {
        self.cleanup_stale_state()
            .map_err(|_| LeaseAccessError::Unknown)?;
        let access = self
            .store
            .load_lease_access(lease_id)
            .map_err(|_| LeaseAccessError::Unknown)?
            .ok_or(LeaseAccessError::Unknown)?;
        if access.lease.route_scope != StreamRouteScope::Hls {
            return Err(LeaseAccessError::WrongScope);
        }
        if access.session.state == PlaybackState::Failed {
            return Err(LeaseAccessError::SessionFailed(
                access.session.terminal_failure_summary.clone(),
            ));
        }
        if matches!(
            access.session.state,
            PlaybackState::Starting | PlaybackState::Seeking
        ) {
            return Err(LeaseAccessError::WorkerStarting);
        }
        self.touch_lease(&access, false)?;
        let manifest_source = HlsManifestCodecSource {
            dovi_profile: access.video_dovi_profile,
            dovi_level: access.video_dovi_level,
            video_codec: access.video_codec.as_deref(),
            video_profile: access.video_profile.as_deref(),
            video_level: access.video_level.as_deref(),
            video_bit_depth: access.video_bit_depth,
            audio_tracks_json: &access.audio_tracks_json,
            selected_audio_track_index: access.session.selected_audio_track_index,
        };
        let codecs =
            hls_manifest_codecs_from_session(&access.session.decision_json, manifest_source);
        let bitrate_bps = hls_manifest_bandwidth_bps_from_session(
            &access.session.decision_json,
            access.bitrate_bps,
            manifest_source,
        );
        let subtitle_renditions = hls_subtitle_renditions_from_session(
            &access.session.decision_json,
            access.session.selected_subtitle_track_index,
        );
        let (width, height) = hls_manifest_dimensions_from_session(
            &access.session.decision_json,
            access.width,
            access.height,
        );
        Ok(HlsLeaseAccess {
            native_vod: super::native_vod::is_native_vod(&access.session.decision_json),
            work_directory: PathBuf::from(
                access
                    .lease
                    .work_directory
                    .clone()
                    .or(access.session.work_directory.clone())
                    .ok_or(LeaseAccessError::Unknown)?,
            ),
            runtime_ms: access.session.runtime_ms,
            bitrate_bps,
            width,
            height,
            frame_rate: access.frame_rate,
            video_range: hls_video_range_for_manifest(
                access.session.selected_method,
                access.video_color_range.as_deref(),
                access.video_color_range_type.as_deref(),
                access.video_color_transfer.as_deref(),
            ),
            supplemental_codecs: hls_supplemental_codecs_for_manifest(
                access.session.selected_method,
                access.video_codec.as_deref(),
                codecs.first().map(String::as_str),
                access.video_color_range_type.as_deref(),
                access.video_dovi_profile,
                access.video_dovi_level,
                access.video_dovi_bl_signal_compatibility_id,
            ),
            codecs,
            subtitle_renditions,
        })
    }

    pub fn lease_subtitle_access(
        &self,
        lease_id: &StreamLeaseId,
        stream_index: u32,
        range_ms: Option<Range<u64>>,
        copy_timestamps: bool,
        add_vtt_time_map: bool,
    ) -> Result<SubtitleLeaseAccess, LeaseAccessError> {
        self.cleanup_stale_state()
            .map_err(|_| LeaseAccessError::Unknown)?;
        let access = self
            .store
            .load_lease_access(lease_id)
            .map_err(|_| LeaseAccessError::Unknown)?
            .ok_or(LeaseAccessError::Unknown)?;
        if access.session.state == PlaybackState::Failed {
            return Err(LeaseAccessError::SessionFailed(
                access.session.terminal_failure_summary.clone(),
            ));
        }
        // Subtitles don't need the stream to have started: a player asks for them once,
        // often before the first segment is ready, and doesn't ask again after an error.
        self.touch_lease(&access, access.lease.route_scope == StreamRouteScope::File)?;
        if self
            .artifacts
            .subtitle_is_being_prepared(access.lease.media_source_id, stream_index)
            .map_err(|_| LeaseAccessError::Unknown)?
        {
            return Err(LeaseAccessError::WorkerStarting);
        }
        let shift_to_origin = access.lease.route_scope == StreamRouteScope::Hls && !copy_timestamps;
        let contents = self
            .artifacts
            .subtitle_vtt(
                access.lease.media_source_id,
                stream_index,
                access.lease.media_time_origin_ms,
                shift_to_origin,
                range_ms,
                add_vtt_time_map,
            )
            .map_err(|_| LeaseAccessError::Unknown)?
            .ok_or(LeaseAccessError::Unknown)?;
        Ok(SubtitleLeaseAccess {
            content_type: "text/vtt; charset=utf-8".to_string(),
            contents,
        })
    }

    pub(super) fn touch_lease(
        &self,
        access: &LeaseAccessRow,
        require_ready: bool,
    ) -> Result<(), LeaseAccessError> {
        let now_ms = volt_model::common::time::TimestampMs::now().0;
        match self
            .store
            .touch_lease(
                access,
                require_ready,
                self.session_resume_ttl.as_millis() as u64,
                now_ms,
            )
            .map_err(|_| LeaseAccessError::Unknown)?
        {
            LeaseTouchResult::Touched => Ok(()),
            LeaseTouchResult::Expired => Err(LeaseAccessError::Expired),
            LeaseTouchResult::WorkerStarting => Err(LeaseAccessError::WorkerStarting),
        }
    }
}
