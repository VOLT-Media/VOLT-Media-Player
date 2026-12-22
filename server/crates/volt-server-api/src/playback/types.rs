use async_graphql::{ComplexObject, Context, Enum, InputObject, Result, SimpleObject};
use volt_model::identity::ids::{DeviceId, MediaSourceId, PlaybackSessionId, SessionId};
use volt_model::playback::capability::PlaybackCapability;
use volt_model::playback::model::{
    EndPlaybackSessionInput, PingPlaybackSessionInput, PlaybackAudioCodecSupport,
    PlaybackAudioTrackOption, PlaybackBookmark, PlaybackDecision, PlaybackDecisionInput,
    PlayableVersion, PlaybackItemKind, PlaybackMethod, PlaybackProfile, PlaybackProgressInput,
    PlaybackReasonCode,
    PlaybackSubtitleRenderMode, PlaybackSubtitleTrackOption, PlaybackSubtitleTrackStatus,
    PlaybackTrackSwitchPolicy, PlaybackVideoCodecSupport, SeekPlaybackInput,
    StartPlaybackForPlayableInput, StartPlaybackInput, TranscodePlanSummary,
};
use volt_model::playback::session::{
    ActivePlaybackSession, PlaybackSeekPayload, PlaybackSession, PlaybackStartPayload,
    SeekAlignment, StreamDeliveryUrls, StreamLease, StreamRouteScope,
};
use volt_model::playback::state::PlaybackState;
use volt_model::player::PlayerMediaInfo;

use crate::artwork::types::PrimaryArtworkType;
use crate::context::{app_context, request_actor};
use crate::devices::types::DeviceType;
use crate::identity::types::SessionType;
use crate::long::Long;
use crate::operations::types::TranscodeExecutionPathType;

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum PlaybackCapabilityType {
    DirectPlay,
    DirectStream,
    ServerTranscode,
}

impl From<PlaybackCapability> for PlaybackCapabilityType {
    fn from(value: PlaybackCapability) -> Self {
        match value {
            PlaybackCapability::DirectPlay => Self::DirectPlay,
            PlaybackCapability::DirectStream => Self::DirectStream,
            PlaybackCapability::ServerTranscode => Self::ServerTranscode,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum PlaybackMethodType {
    DirectFile,
    HlsRemux,
    HlsTranscode,
    Unsupported,
}

impl From<PlaybackMethod> for PlaybackMethodType {
    fn from(value: PlaybackMethod) -> Self {
        match value {
            PlaybackMethod::DirectFile => Self::DirectFile,
            PlaybackMethod::HlsRemux => Self::HlsRemux,
            PlaybackMethod::HlsTranscode => Self::HlsTranscode,
            PlaybackMethod::Unsupported => Self::Unsupported,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum PlaybackStateType {
    Created,
    Starting,
    Ready,
    Active,
    Seeking,
    Idle,
    Ended,
    Failed,
}

impl From<PlaybackState> for PlaybackStateType {
    fn from(value: PlaybackState) -> Self {
        match value {
            PlaybackState::Created => Self::Created,
            PlaybackState::Starting => Self::Starting,
            PlaybackState::Ready => Self::Ready,
            PlaybackState::Active => Self::Active,
            PlaybackState::Seeking => Self::Seeking,
            PlaybackState::Idle => Self::Idle,
            PlaybackState::Ended => Self::Ended,
            PlaybackState::Failed => Self::Failed,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum PlaybackItemKindType {
    Movie,
    Episode,
}

impl From<PlaybackItemKind> for PlaybackItemKindType {
    fn from(value: PlaybackItemKind) -> Self {
        match value {
            PlaybackItemKind::Movie => Self::Movie,
            PlaybackItemKind::Episode => Self::Episode,
        }
    }
}

pub(crate) fn playback_item_playable_ref(item_kind: PlaybackItemKind, item_id: &str) -> String {
    let prefix = match item_kind {
        PlaybackItemKind::Movie => "movie",
        PlaybackItemKind::Episode => "episode",
    };
    format!("{prefix}:{item_id}")
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum PlaybackSessionEventKindType {
    Started,
    ProgressReported,
    Seeked,
    Ended,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum PlaybackBookmarkEventKindType {
    Updated,
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase", complex)]
pub struct PlaybackSessionEventType {
    pub sequence: Long,
    pub occurred_at_ms: Long,
    pub event_kind: PlaybackSessionEventKindType,
    pub playback_session_id: String,
    pub item_kind: Option<PlaybackItemKindType>,
    pub item_id: Option<String>,
    pub playable_ref: Option<String>,
    pub media_source_id: Option<String>,
    pub method: Option<PlaybackMethodType>,
    pub position_ms: Option<u64>,
    pub state: Option<PlaybackStateType>,
    pub is_paused: Option<bool>,
    pub is_muted: Option<bool>,
    pub volume_level: Option<u32>,
}

#[derive(Debug, Clone, Default, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct PlaybackEventFilterInput {
    pub playback_session_id: Option<String>,
    pub playable_ref: Option<String>,
    pub current_device_only: Option<bool>,
}

#[derive(Debug, Clone, Default, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct PlaybackEventHistoryInputType {
    pub after_sequence: Option<Long>,
    pub limit: Option<i32>,
    pub filter: Option<PlaybackEventFilterInput>,
}

#[derive(Debug, Clone, Default, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct PlaybackBookmarkEventFilterInput {
    pub media_id: Option<String>,
    pub playable_ref: Option<String>,
}

#[derive(Debug, Clone, Default, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct PlaybackBookmarkEventHistoryInputType {
    pub after_sequence: Option<Long>,
    pub limit: Option<i32>,
    pub filter: Option<PlaybackBookmarkEventFilterInput>,
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase", complex)]
pub struct PlaybackBookmarkEventType {
    pub sequence: Long,
    pub occurred_at_ms: Long,
    pub event_kind: PlaybackBookmarkEventKindType,
    pub item_kind: PlaybackItemKindType,
    pub item_id: String,
    pub playable_ref: String,
    pub position_ms: u64,
    pub runtime_ms: Option<u64>,
    pub resumable: bool,
}

#[ComplexObject]
impl PlaybackSessionEventType {
    async fn session(&self, ctx: &Context<'_>) -> Result<Option<PlaybackSessionType>> {
        let playback_session_id = parse_playback_session_id(&self.playback_session_id)?;
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let session = api
            .app
            .playback_session(actor, playback_session_id, false)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(session.map(Into::into))
    }

    async fn primary_artwork(&self, ctx: &Context<'_>) -> Result<Option<PrimaryArtworkType>> {
        let Some(playable_ref) = self.playable_ref.as_deref() else {
            return Ok(None);
        };
        primary_artwork_for_playable_ref(ctx, playable_ref).await
    }
}

#[ComplexObject]
impl PlaybackBookmarkEventType {
    async fn primary_artwork(&self, ctx: &Context<'_>) -> Result<Option<PrimaryArtworkType>> {
        primary_artwork_for_playable_ref(ctx, &self.playable_ref).await
    }
}

async fn primary_artwork_for_playable_ref(
    ctx: &Context<'_>,
    playable_ref: &str,
) -> Result<Option<PrimaryArtworkType>> {
    let api = app_context(ctx);
    let actor = request_actor(ctx);
    let artwork = api
        .app
        .library_item_primary_artwork_for_playable(actor, playable_ref)
        .map_err(|error| async_graphql::Error::new(error.to_string()))?;
    Ok(artwork.map(Into::into))
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum PlaybackReasonCodeType {
    NoAvailableSource,
    SourceProbePending,
    SourceUnavailable,
    MetadataIncomplete,
    DirectFileNotSupported,
    HlsFmp4NotSupported,
    UnsupportedContainer,
    UnsupportedVideoCodec,
    UnsupportedAudioCodec,
    UnsupportedSubtitleSelection,
    SubtitleBurnInRequired,
    SubtitleArtifactPending,
    RemoteBitrateExceeded,
    WorkerCapacityExhausted,
    TranscodingRequired,
}

impl From<PlaybackReasonCode> for PlaybackReasonCodeType {
    fn from(value: PlaybackReasonCode) -> Self {
        match value {
            PlaybackReasonCode::NoAvailableSource => Self::NoAvailableSource,
            PlaybackReasonCode::SourceProbePending => Self::SourceProbePending,
            PlaybackReasonCode::SourceUnavailable => Self::SourceUnavailable,
            PlaybackReasonCode::MetadataIncomplete => Self::MetadataIncomplete,
            PlaybackReasonCode::DirectFileNotSupported => Self::DirectFileNotSupported,
            PlaybackReasonCode::HlsFmp4NotSupported => Self::HlsFmp4NotSupported,
            PlaybackReasonCode::UnsupportedContainer => Self::UnsupportedContainer,
            PlaybackReasonCode::UnsupportedVideoCodec => Self::UnsupportedVideoCodec,
            PlaybackReasonCode::UnsupportedAudioCodec => Self::UnsupportedAudioCodec,
            PlaybackReasonCode::UnsupportedSubtitleSelection => Self::UnsupportedSubtitleSelection,
            PlaybackReasonCode::SubtitleBurnInRequired => Self::SubtitleBurnInRequired,
            PlaybackReasonCode::SubtitleArtifactPending => Self::SubtitleArtifactPending,
            PlaybackReasonCode::RemoteBitrateExceeded => Self::RemoteBitrateExceeded,
            PlaybackReasonCode::WorkerCapacityExhausted => Self::WorkerCapacityExhausted,
            PlaybackReasonCode::TranscodingRequired => Self::TranscodingRequired,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum PlaybackSubtitleTrackStatusType {
    Ready,
    Pending,
    Unavailable,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum PlaybackTrackSwitchPolicyType {
    Seamless,
    RestartPlayback,
}

impl From<PlaybackTrackSwitchPolicy> for PlaybackTrackSwitchPolicyType {
    fn from(value: PlaybackTrackSwitchPolicy) -> Self {
        match value {
            PlaybackTrackSwitchPolicy::Seamless => Self::Seamless,
            PlaybackTrackSwitchPolicy::RestartPlayback => Self::RestartPlayback,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum PlaybackSubtitleRenderModeType {
    NativeText,
    BurnIn,
    Unsupported,
}

impl From<PlaybackSubtitleRenderMode> for PlaybackSubtitleRenderModeType {
    fn from(value: PlaybackSubtitleRenderMode) -> Self {
        match value {
            PlaybackSubtitleRenderMode::NativeText => Self::NativeText,
            PlaybackSubtitleRenderMode::BurnIn => Self::BurnIn,
            PlaybackSubtitleRenderMode::Unsupported => Self::Unsupported,
        }
    }
}

impl From<PlaybackSubtitleTrackStatus> for PlaybackSubtitleTrackStatusType {
    fn from(value: PlaybackSubtitleTrackStatus) -> Self {
        match value {
            PlaybackSubtitleTrackStatus::Ready => Self::Ready,
            PlaybackSubtitleTrackStatus::Pending => Self::Pending,
            PlaybackSubtitleTrackStatus::Unavailable => Self::Unavailable,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum StreamRouteScopeType {
    File,
    Hls,
}

impl From<StreamRouteScope> for StreamRouteScopeType {
    fn from(value: StreamRouteScope) -> Self {
        match value {
            StreamRouteScope::File => Self::File,
            StreamRouteScope::Hls => Self::Hls,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Enum)]
pub enum SeekAlignmentType {
    Keyframe,
    Approximate,
}

impl From<SeekAlignment> for SeekAlignmentType {
    fn from(value: SeekAlignment) -> Self {
        match value {
            SeekAlignment::Keyframe => Self::Keyframe,
            SeekAlignment::Approximate => Self::Approximate,
        }
    }
}

#[derive(Debug, Clone, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct PlaybackVideoCodecSupportInputType {
    pub codec: String,
    pub profiles: Vec<String>,
    pub max_level: Option<String>,
}

impl From<PlaybackVideoCodecSupportInputType> for PlaybackVideoCodecSupport {
    fn from(value: PlaybackVideoCodecSupportInputType) -> Self {
        Self {
            codec: value.codec,
            profiles: value.profiles,
            max_level: value.max_level,
        }
    }
}

#[derive(Debug, Clone, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct PlaybackAudioCodecSupportInputType {
    pub codec: String,
    pub max_channels: Option<u32>,
    pub max_bitrate_bps: Option<Long>,
    pub max_sample_rate_hz: Option<u32>,
    pub max_bit_depth: Option<u32>,
}

impl From<PlaybackAudioCodecSupportInputType> for PlaybackAudioCodecSupport {
    fn from(value: PlaybackAudioCodecSupportInputType) -> Self {
        Self {
            codec: value.codec,
            max_channels: value.max_channels,
            max_bitrate_bps: value.max_bitrate_bps.map(|value| value.0),
            max_sample_rate_hz: value.max_sample_rate_hz,
            max_bit_depth: value.max_bit_depth,
        }
    }
}

#[derive(Debug, Clone, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct PlaybackDolbyVisionSupportInputType {
    pub profile: u32,
    pub max_level: u32,
}

#[derive(Debug, Clone, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct PlaybackProfileInputType {
    pub browser_family: String,
    pub browser_version: Option<String>,
    pub supported_direct_play_containers: Vec<String>,
    pub supported_video_codecs: Vec<PlaybackVideoCodecSupportInputType>,
    pub supported_audio_codecs: Vec<PlaybackAudioCodecSupportInputType>,
    pub supports_native_hls: Option<bool>,
    pub supports_managed_hls: Option<bool>,
    pub supports_playback_rate: Option<bool>,
    pub supports_picture_in_picture: Option<bool>,
    pub supports_air_play: Option<bool>,
    pub supports_native_audio_tracks: Option<bool>,
    pub supports_text_subtitles: bool,
    pub supports_image_subtitles: bool,
    pub supports_hdr: bool,
    pub supports_dolby_vision: bool,
    pub supported_dolby_vision_profiles: Option<Vec<PlaybackDolbyVisionSupportInputType>>,
    pub max_width: Option<u32>,
    pub max_height: Option<u32>,
    pub max_video_bit_depth: Option<u32>,
    pub max_video_frame_rate_millifps: Option<u32>,
    pub max_video_ref_frames: Option<u32>,
    pub supports_interlaced_video: Option<bool>,
    pub supports_video_rotation: Option<bool>,
    pub supports_anamorphic_video: Option<bool>,
    pub max_bitrate_bps: Option<Long>,
    pub bandwidth_hint_bps: Option<Long>,
    pub supports_hls_fmp4: bool,
}

impl From<PlaybackProfileInputType> for PlaybackProfile {
    fn from(value: PlaybackProfileInputType) -> Self {
        Self {
            browser_family: value.browser_family,
            browser_version: value.browser_version,
            supported_direct_play_containers: value.supported_direct_play_containers,
            supported_video_codecs: value
                .supported_video_codecs
                .into_iter()
                .map(Into::into)
                .collect(),
            supported_audio_codecs: value
                .supported_audio_codecs
                .into_iter()
                .map(Into::into)
                .collect(),
            supports_native_hls: value.supports_native_hls,
            supports_managed_hls: value.supports_managed_hls,
            supports_playback_rate: value.supports_playback_rate,
            supports_picture_in_picture: value.supports_picture_in_picture,
            supports_air_play: value.supports_air_play,
            supports_native_audio_tracks: value.supports_native_audio_tracks,
            supports_text_subtitles: value.supports_text_subtitles,
            supports_image_subtitles: value.supports_image_subtitles,
            supports_hdr: value.supports_hdr,
            supports_dolby_vision: value.supports_dolby_vision,
            supported_dolby_vision_profiles: value
                .supported_dolby_vision_profiles
                .unwrap_or_default()
                .into_iter()
                .map(
                    |support| volt_model::playback::model::PlaybackDolbyVisionSupport {
                        profile: support.profile,
                        max_level: support.max_level,
                    },
                )
                .collect(),
            max_width: value.max_width,
            max_height: value.max_height,
            max_video_bit_depth: value.max_video_bit_depth,
            max_video_frame_rate_millifps: value.max_video_frame_rate_millifps,
            max_video_ref_frames: value.max_video_ref_frames,
            supports_interlaced_video: value.supports_interlaced_video,
            supports_video_rotation: value.supports_video_rotation,
            supports_anamorphic_video: value.supports_anamorphic_video,
            max_bitrate_bps: value.max_bitrate_bps.map(|value| value.0),
            bandwidth_hint_bps: value.bandwidth_hint_bps.map(|value| value.0),
            supports_hls_fmp4: value.supports_hls_fmp4,
        }
    }
}

#[derive(Debug, Clone, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct PlaybackDecisionInputType {
    pub media_id: String,
    pub media_source_id: Option<String>,
    pub playback_profile: PlaybackProfileInputType,
    pub selected_audio_track_index: Option<u32>,
    pub selected_subtitle_track_index: Option<u32>,
}

#[derive(Debug, Clone, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct PlaybackDecisionForPlayableInputType {
    pub playable_ref: String,
    pub media_source_id: Option<String>,
    pub playback_profile: PlaybackProfileInputType,
    pub selected_audio_track_index: Option<u32>,
    pub selected_subtitle_track_index: Option<u32>,
}

pub(crate) fn version_id(value: Option<String>) -> async_graphql::Result<Option<MediaSourceId>> {
    value
        .map(|id| {
            id.parse()
                .map_err(|_| async_graphql::Error::new("mediaSourceId is not a valid id"))
        })
        .transpose()
}

impl TryFrom<PlaybackDecisionInputType> for PlaybackDecisionInput {
    type Error = async_graphql::Error;

    fn try_from(value: PlaybackDecisionInputType) -> Result<Self, Self::Error> {
        Ok(Self {
            media_id: value.media_id,
            media_source_id: version_id(value.media_source_id)?,
            playback_profile: value.playback_profile.into(),
            selected_audio_track_index: value.selected_audio_track_index,
            selected_subtitle_track_index: value.selected_subtitle_track_index,
        })
    }
}

impl PlaybackDecisionForPlayableInputType {
    pub(crate) fn into_decision_input(
        self,
        media_id: String,
    ) -> async_graphql::Result<PlaybackDecisionInput> {
        Ok(PlaybackDecisionInput {
            media_id,
            media_source_id: version_id(self.media_source_id)?,
            playback_profile: self.playback_profile.into(),
            selected_audio_track_index: self.selected_audio_track_index,
            selected_subtitle_track_index: self.selected_subtitle_track_index,
        })
    }
}

#[derive(Debug, Clone, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct StartPlaybackInputType {
    pub decision_id: String,
    pub start_position_ms: Option<u64>,
}

#[derive(Debug, Clone, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct StartPlaybackForPlayableInputType {
    pub playable_ref: String,
    pub media_source_id: Option<String>,
    pub playback_profile: PlaybackProfileInputType,
    pub selected_audio_track_index: Option<u32>,
    pub selected_subtitle_track_index: Option<u32>,
    pub start_position_ms: Option<u64>,
}

impl TryFrom<StartPlaybackForPlayableInputType> for StartPlaybackForPlayableInput {
    type Error = async_graphql::Error;

    fn try_from(value: StartPlaybackForPlayableInputType) -> Result<Self, Self::Error> {
        Ok(Self {
            playable_ref: value.playable_ref,
            media_source_id: version_id(value.media_source_id)?,
            playback_profile: value.playback_profile.into(),
            selected_audio_track_index: value.selected_audio_track_index,
            selected_subtitle_track_index: value.selected_subtitle_track_index,
            start_position_ms: value.start_position_ms,
        })
    }
}

#[derive(Debug, Clone, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct SetPlaybackBookmarkPositionInputType {
    pub media_id: String,
    pub position_ms: u64,
}

#[derive(Debug, Clone, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct SetPlaybackBookmarkPositionForPlayableInputType {
    pub playable_ref: String,
    pub position_ms: u64,
}

impl TryFrom<StartPlaybackInputType> for StartPlaybackInput {
    type Error = async_graphql::Error;

    fn try_from(value: StartPlaybackInputType) -> Result<Self, Self::Error> {
        Ok(Self {
            decision_id: value
                .decision_id
                .parse()
                .map_err(|error: std::io::Error| async_graphql::Error::new(error.to_string()))?,
            start_position_ms: value.start_position_ms,
        })
    }
}

#[derive(Debug, Clone, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct SeekPlaybackInputType {
    pub playback_session_id: String,
    pub position_ms: u64,
}

impl TryFrom<SeekPlaybackInputType> for SeekPlaybackInput {
    type Error = async_graphql::Error;

    fn try_from(value: SeekPlaybackInputType) -> Result<Self, Self::Error> {
        Ok(Self {
            playback_session_id: value
                .playback_session_id
                .parse()
                .map_err(|error: uuid::Error| async_graphql::Error::new(error.to_string()))?,
            position_ms: value.position_ms,
        })
    }
}

#[derive(Debug, Clone, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct PlaybackProgressInputType {
    pub playback_session_id: String,
    pub position_ms: u64,
    pub is_paused: Option<bool>,
    pub is_muted: Option<bool>,
    pub volume_level: Option<u32>,
}

impl TryFrom<PlaybackProgressInputType> for PlaybackProgressInput {
    type Error = async_graphql::Error;

    fn try_from(value: PlaybackProgressInputType) -> Result<Self, Self::Error> {
        if value
            .volume_level
            .is_some_and(|volume_level| volume_level > 100)
        {
            return Err(async_graphql::Error::new(
                "volumeLevel must be between 0 and 100",
            ));
        }
        Ok(Self {
            playback_session_id: value
                .playback_session_id
                .parse()
                .map_err(|error: uuid::Error| async_graphql::Error::new(error.to_string()))?,
            position_ms: value.position_ms,
            is_paused: value.is_paused,
            is_muted: value.is_muted,
            volume_level: value.volume_level,
        })
    }
}

#[derive(Debug, Clone, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct PingPlaybackSessionInputType {
    pub playback_session_id: String,
}

impl TryFrom<PingPlaybackSessionInputType> for PingPlaybackSessionInput {
    type Error = async_graphql::Error;

    fn try_from(value: PingPlaybackSessionInputType) -> Result<Self, Self::Error> {
        Ok(Self {
            playback_session_id: value
                .playback_session_id
                .parse()
                .map_err(|error: uuid::Error| async_graphql::Error::new(error.to_string()))?,
        })
    }
}

#[derive(Debug, Clone, InputObject)]
#[graphql(rename_fields = "camelCase")]
pub struct EndPlaybackSessionInputType {
    pub playback_session_id: String,
    pub position_ms: u64,
}

impl TryFrom<EndPlaybackSessionInputType> for EndPlaybackSessionInput {
    type Error = async_graphql::Error;

    fn try_from(value: EndPlaybackSessionInputType) -> Result<Self, Self::Error> {
        Ok(Self {
            playback_session_id: value
                .playback_session_id
                .parse()
                .map_err(|error: uuid::Error| async_graphql::Error::new(error.to_string()))?,
            position_ms: value.position_ms,
        })
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct PlaybackDecisionSourceType {
    pub media_source_id: String,
    pub display_name: String,
}

impl From<volt_model::playback::model::PlaybackDecisionSource> for PlaybackDecisionSourceType {
    fn from(value: volt_model::playback::model::PlaybackDecisionSource) -> Self {
        Self {
            media_source_id: value.media_source_id.to_string(),
            display_name: value.display_name,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct PlaybackAudioTrackOptionType {
    pub stream_index: u32,
    pub codec: Option<String>,
    pub profile: Option<String>,
    pub language: Option<String>,
    pub channels: Option<u32>,
    pub bitrate_bps: Option<Long>,
    pub sample_rate_hz: Option<u32>,
    pub bit_depth: Option<u32>,
    pub channel_layout: Option<String>,
    pub is_default: bool,
    pub title: Option<String>,
}

impl From<PlaybackAudioTrackOption> for PlaybackAudioTrackOptionType {
    fn from(value: PlaybackAudioTrackOption) -> Self {
        Self {
            stream_index: value.stream_index,
            codec: value.codec,
            profile: value.profile,
            language: value.language,
            channels: value.channels,
            bitrate_bps: value.bitrate_bps.map(Long),
            sample_rate_hz: value.sample_rate_hz,
            bit_depth: value.bit_depth,
            channel_layout: value.channel_layout,
            is_default: value.is_default,
            title: value.title,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct PlaybackSubtitleTrackOptionType {
    pub stream_index: u32,
    pub codec: Option<String>,
    pub language: Option<String>,
    pub is_default: bool,
    pub is_forced: bool,
    pub is_sdh: bool,
    pub title: Option<String>,
    pub delivery_kind: String,
    pub status: PlaybackSubtitleTrackStatusType,
    pub render_mode: PlaybackSubtitleRenderModeType,
    pub switch_policy: PlaybackTrackSwitchPolicyType,
    pub requires_transcode: bool,
    pub delivery_url: Option<String>,
}

impl From<PlaybackSubtitleTrackOption> for PlaybackSubtitleTrackOptionType {
    fn from(value: PlaybackSubtitleTrackOption) -> Self {
        Self {
            stream_index: value.stream_index,
            codec: value.codec,
            language: value.language,
            is_default: value.is_default,
            is_forced: value.is_forced,
            is_sdh: value.is_sdh,
            title: value.title,
            delivery_kind: playback_subtitle_delivery_kind_label(value.delivery_kind).to_string(),
            status: value.status.into(),
            render_mode: value.render_mode.into(),
            switch_policy: value.switch_policy.into(),
            requires_transcode: value.requires_transcode,
            delivery_url: value.delivery_url,
        }
    }
}

fn playback_subtitle_delivery_kind_label(
    value: volt_model::library::SubtitleDeliveryKind,
) -> &'static str {
    match value {
        volt_model::library::SubtitleDeliveryKind::EmbeddedText => "EMBEDDED_TEXT",
        volt_model::library::SubtitleDeliveryKind::EmbeddedImage => "EMBEDDED_IMAGE",
        volt_model::library::SubtitleDeliveryKind::ExternalText => "EXTERNAL_TEXT",
        volt_model::library::SubtitleDeliveryKind::ExternalImage => "EXTERNAL_IMAGE",
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct TranscodePlanSummaryType {
    pub required: bool,
    pub video_mode: String,
    pub video_tone_mapping: Option<String>,
    pub target_video_ref_frames: Option<u32>,
    pub target_video_level: Option<String>,
    pub target_video_width: Option<u32>,
    pub target_video_height: Option<u32>,
    pub target_video_bitrate_bps: Option<Long>,
    pub target_audio_bitrate_bps: Option<Long>,
    pub target_audio_sample_rate_hz: Option<u32>,
    pub target_audio_channels: Option<u32>,
    pub audio_mode: String,
}

impl From<TranscodePlanSummary> for TranscodePlanSummaryType {
    fn from(value: TranscodePlanSummary) -> Self {
        Self {
            required: value.required,
            video_mode: value.video_mode,
            video_tone_mapping: value.video_tone_mapping,
            target_video_ref_frames: value.target_video_ref_frames,
            target_video_level: value.target_video_level,
            target_video_width: value.target_video_width,
            target_video_height: value.target_video_height,
            target_video_bitrate_bps: value.target_video_bitrate_bps.map(Long),
            target_audio_bitrate_bps: value.target_audio_bitrate_bps.map(Long),
            target_audio_sample_rate_hz: value.target_audio_sample_rate_hz,
            target_audio_channels: value.target_audio_channels,
            audio_mode: value.audio_mode,
        }
    }
}

/// One file of a movie or episode, and how it would play on the asking device.
#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct PlayableVersionType {
    pub media_source_id: String,
    pub file_name: String,
    pub edition: Option<String>,
    pub file_size_bytes: Long,
    pub duration_ms: Option<u64>,
    pub media_features: Vec<String>,
    /// The same facts as a title's `metadata.mediaInfo`.
    pub media_info: async_graphql::Json<PlayerMediaInfo>,
    pub method: PlaybackMethodType,
    /// The viewer picked this version before.
    pub is_chosen: bool,
    /// Pressing Play now plays this version.
    pub is_selected: bool,
}

impl From<PlayableVersion> for PlayableVersionType {
    fn from(value: PlayableVersion) -> Self {
        Self {
            media_source_id: value.media_source_id.to_string(),
            file_name: value.file_name,
            edition: value.edition,
            file_size_bytes: Long(value.file_size_bytes),
            duration_ms: value.duration_ms,
            media_features: value.media_features,
            media_info: async_graphql::Json(value.media_info),
            method: value.method.into(),
            is_chosen: value.is_chosen,
            is_selected: value.is_selected,
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase", complex)]
pub struct PlaybackDecisionType {
    pub id: String,
    pub media_id: String,
    pub playable_ref: Option<String>,
    pub recommended_method: PlaybackMethodType,
    pub candidate_methods: Vec<PlaybackMethodType>,
    pub reason_codes: Vec<PlaybackReasonCodeType>,
    pub media_source: Option<PlaybackDecisionSourceType>,
    pub audio_tracks: Vec<PlaybackAudioTrackOptionType>,
    pub audio_track_switch_policy: PlaybackTrackSwitchPolicyType,
    pub subtitle_tracks: Vec<PlaybackSubtitleTrackOptionType>,
    pub transcode_plan_summary: Option<TranscodePlanSummaryType>,
}

impl From<PlaybackDecision> for PlaybackDecisionType {
    fn from(value: PlaybackDecision) -> Self {
        Self {
            id: value.id.to_string(),
            media_id: value.media_id,
            playable_ref: None,
            recommended_method: value.recommended_method.into(),
            candidate_methods: value
                .candidate_methods
                .into_iter()
                .map(Into::into)
                .collect(),
            reason_codes: value.reason_codes.into_iter().map(Into::into).collect(),
            media_source: value.media_source.map(Into::into),
            audio_tracks: value.audio_tracks.into_iter().map(Into::into).collect(),
            audio_track_switch_policy: value.audio_track_switch_policy.into(),
            subtitle_tracks: value.subtitle_tracks.into_iter().map(Into::into).collect(),
            transcode_plan_summary: value.transcode_plan_summary.map(Into::into),
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct StreamLeaseType {
    pub id: String,
    pub playback_session_id: String,
    pub route_scope: StreamRouteScopeType,
    pub media_time_origin_ms: u64,
    pub requested_position_ms: u64,
    pub created_at_ms: Long,
    pub last_accessed_at_ms: Long,
    pub expires_at_ms: Long,
}

impl From<StreamLease> for StreamLeaseType {
    fn from(value: StreamLease) -> Self {
        Self {
            id: value.id.to_string(),
            playback_session_id: value.playback_session_id.to_string(),
            route_scope: value.route_scope.into(),
            media_time_origin_ms: value.media_time_origin_ms.0,
            requested_position_ms: value.requested_position_ms.0,
            created_at_ms: Long(value.created_at_ms.0),
            last_accessed_at_ms: Long(value.last_accessed_at_ms.0),
            expires_at_ms: Long(value.expires_at_ms.0),
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct StreamDeliveryUrlsType {
    pub file_url: Option<String>,
    pub master_manifest_url: Option<String>,
    pub variant_manifest_url: Option<String>,
}

impl From<StreamDeliveryUrls> for StreamDeliveryUrlsType {
    fn from(value: StreamDeliveryUrls) -> Self {
        Self {
            file_url: value.file_url,
            master_manifest_url: value.master_manifest_url,
            variant_manifest_url: value.variant_manifest_url,
        }
    }
}

#[ComplexObject]
impl PlaybackDecisionType {
    async fn primary_artwork(&self, ctx: &Context<'_>) -> Result<Option<PrimaryArtworkType>> {
        let Some(playable_ref) = self.playable_ref.as_deref() else {
            return Ok(None);
        };
        primary_artwork_for_playable_ref(ctx, playable_ref).await
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase", complex)]
pub struct PlaybackSessionType {
    pub id: String,
    pub auth_session_id: String,
    pub user_id: String,
    pub device_id: String,
    pub item_kind: PlaybackItemKindType,
    pub item_id: String,
    pub playable_ref: String,
    pub media_source_id: String,
    pub selected_method: PlaybackMethodType,
    pub state: PlaybackStateType,
    pub position_ms: u64,
    pub is_paused: bool,
    pub is_muted: bool,
    pub volume_level: Option<u32>,
    pub runtime_ms: Option<u64>,
    pub selected_audio_track_index: Option<u32>,
    pub selected_subtitle_track_index: Option<u32>,
    pub started_at_ms: Long,
    pub updated_at_ms: Long,
    pub last_activity_at_ms: Long,
    pub stopped_at_ms: Option<Long>,
    pub worker_attached: bool,
    pub transcode_execution_path: Option<TranscodeExecutionPathType>,
    pub terminal_failure_summary: Option<String>,
    pub active_lease_id: Option<String>,
    pub active_lease_expires_at_ms: Option<Long>,
}

#[ComplexObject]
impl PlaybackSessionType {
    async fn auth_session(&self, ctx: &Context<'_>) -> Result<Option<SessionType>> {
        let auth_session_id = parse_identity_session_id(&self.auth_session_id)?;
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let session = api
            .app
            .sessions(actor)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?
            .into_iter()
            .find(|session| session.id == auth_session_id);
        Ok(session.map(Into::into))
    }

    async fn device(&self, ctx: &Context<'_>) -> Result<Option<DeviceType>> {
        let device_id = parse_device_id(&self.device_id)?;
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let device = api
            .app
            .device(actor, device_id)
            .map_err(|error| async_graphql::Error::new(error.to_string()))?;
        Ok(device.map(Into::into))
    }

    async fn primary_artwork(&self, ctx: &Context<'_>) -> Result<Option<PrimaryArtworkType>> {
        primary_artwork_for_playable_ref(ctx, &self.playable_ref).await
    }
}

fn parse_playback_session_id(value: &str) -> Result<PlaybackSessionId> {
    value
        .trim()
        .parse::<PlaybackSessionId>()
        .map_err(|error| async_graphql::Error::new(error.to_string()))
}

fn parse_identity_session_id(value: &str) -> Result<SessionId> {
    value
        .trim()
        .parse::<SessionId>()
        .map_err(|error| async_graphql::Error::new(error.to_string()))
}

fn parse_device_id(value: &str) -> Result<DeviceId> {
    value
        .trim()
        .parse::<DeviceId>()
        .map_err(|error| async_graphql::Error::new(error.to_string()))
}

impl From<PlaybackSession> for PlaybackSessionType {
    fn from(value: PlaybackSession) -> Self {
        let playable_ref = playback_item_playable_ref(value.item_kind, &value.item_id);

        Self {
            id: value.id.to_string(),
            auth_session_id: value.auth_session_id.to_string(),
            user_id: value.user_id.to_string(),
            device_id: value.device_id.to_string(),
            item_kind: value.item_kind.into(),
            item_id: value.item_id,
            playable_ref,
            media_source_id: value.media_source_id.to_string(),
            selected_method: value.selected_method.into(),
            state: value.state.into(),
            position_ms: value.position_ms,
            is_paused: value.is_paused,
            is_muted: value.is_muted,
            volume_level: value.volume_level,
            runtime_ms: value.runtime_ms,
            selected_audio_track_index: value.selected_audio_track_index,
            selected_subtitle_track_index: value.selected_subtitle_track_index,
            started_at_ms: Long(value.started_at_ms.0),
            updated_at_ms: Long(value.updated_at_ms.0),
            last_activity_at_ms: Long(value.last_activity_at_ms.0),
            stopped_at_ms: value.stopped_at_ms.map(|timestamp| Long(timestamp.0)),
            worker_attached: value.worker_attached,
            transcode_execution_path: value.transcode_execution_path.map(Into::into),
            terminal_failure_summary: value.terminal_failure_summary,
            active_lease_id: value.active_lease_id.map(|lease_id| lease_id.to_string()),
            active_lease_expires_at_ms: value.active_lease_expires_at_ms.map(|ts| Long(ts.0)),
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct PlaybackStartPayloadType {
    pub session: PlaybackSessionType,
    pub lease: StreamLeaseType,
    pub delivery: StreamDeliveryUrlsType,
    pub audio_tracks: Vec<PlaybackAudioTrackOptionType>,
    pub audio_track_switch_policy: PlaybackTrackSwitchPolicyType,
    pub subtitle_tracks: Vec<PlaybackSubtitleTrackOptionType>,
    pub client_start_offset_ms: u64,
    pub bookmark_position_ms: Option<u64>,
    pub seek_alignment: Option<SeekAlignmentType>,
}

impl From<PlaybackStartPayload> for PlaybackStartPayloadType {
    fn from(value: PlaybackStartPayload) -> Self {
        Self {
            session: value.session.into(),
            lease: value.lease.into(),
            delivery: value.delivery.into(),
            audio_tracks: value.audio_tracks.into_iter().map(Into::into).collect(),
            audio_track_switch_policy: value.audio_track_switch_policy.into(),
            subtitle_tracks: value.subtitle_tracks.into_iter().map(Into::into).collect(),
            client_start_offset_ms: value.client_start_offset_ms,
            bookmark_position_ms: value.bookmark_position_ms,
            seek_alignment: value.seek_alignment.map(Into::into),
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct PlaybackSeekPayloadType {
    pub session: PlaybackSessionType,
    pub lease: StreamLeaseType,
    pub delivery: StreamDeliveryUrlsType,
    pub audio_tracks: Vec<PlaybackAudioTrackOptionType>,
    pub audio_track_switch_policy: PlaybackTrackSwitchPolicyType,
    pub subtitle_tracks: Vec<PlaybackSubtitleTrackOptionType>,
    pub client_start_offset_ms: u64,
    pub bookmark_position_ms: Option<u64>,
    pub seek_alignment: Option<SeekAlignmentType>,
}

impl From<PlaybackSeekPayload> for PlaybackSeekPayloadType {
    fn from(value: PlaybackSeekPayload) -> Self {
        Self {
            session: value.session.into(),
            lease: value.lease.into(),
            delivery: value.delivery.into(),
            audio_tracks: value.audio_tracks.into_iter().map(Into::into).collect(),
            audio_track_switch_policy: value.audio_track_switch_policy.into(),
            subtitle_tracks: value.subtitle_tracks.into_iter().map(Into::into).collect(),
            client_start_offset_ms: value.client_start_offset_ms,
            bookmark_position_ms: value.bookmark_position_ms,
            seek_alignment: value.seek_alignment.map(Into::into),
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase")]
pub struct ActivePlaybackSessionType {
    pub session: PlaybackSessionType,
    pub lease: StreamLeaseType,
    pub delivery: StreamDeliveryUrlsType,
    pub audio_tracks: Vec<PlaybackAudioTrackOptionType>,
    pub audio_track_switch_policy: PlaybackTrackSwitchPolicyType,
    pub subtitle_tracks: Vec<PlaybackSubtitleTrackOptionType>,
}

impl From<ActivePlaybackSession> for ActivePlaybackSessionType {
    fn from(value: ActivePlaybackSession) -> Self {
        Self {
            session: value.session.into(),
            lease: value.lease.into(),
            delivery: value.delivery.into(),
            audio_tracks: value.audio_tracks.into_iter().map(Into::into).collect(),
            audio_track_switch_policy: value.audio_track_switch_policy.into(),
            subtitle_tracks: value.subtitle_tracks.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, SimpleObject)]
#[graphql(rename_fields = "camelCase", complex)]
pub struct PlaybackBookmarkType {
    pub item_kind: PlaybackItemKindType,
    pub item_id: String,
    pub playable_ref: String,
    pub position_ms: u64,
    pub runtime_ms: Option<u64>,
    pub updated_at_ms: Long,
    pub resumable: bool,
}

impl From<PlaybackBookmark> for PlaybackBookmarkType {
    fn from(value: PlaybackBookmark) -> Self {
        let playable_ref = playback_item_playable_ref(value.item_kind, &value.item_id);

        Self {
            item_kind: value.item_kind.into(),
            item_id: value.item_id,
            playable_ref,
            position_ms: value.position_ms,
            runtime_ms: value.runtime_ms,
            updated_at_ms: Long(value.updated_at_ms.0),
            resumable: value.resumable,
        }
    }
}

#[ComplexObject]
impl PlaybackBookmarkType {
    async fn primary_artwork(&self, ctx: &Context<'_>) -> Result<Option<PrimaryArtworkType>> {
        primary_artwork_for_playable_ref(ctx, &self.playable_ref).await
    }
}
