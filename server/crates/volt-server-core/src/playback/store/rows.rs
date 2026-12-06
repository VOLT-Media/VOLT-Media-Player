use anyhow::{Context, Result, anyhow};
use volt_model::common::time::TimestampMs;
use volt_model::identity::ids::{
    DeviceId, LibraryId, MediaSourceId, PlaybackSessionId, SessionId, StreamLeaseId, UserId,
};
use volt_model::library::MediaSourceTechnicalDetails;
use volt_model::media_runtime::TranscodeExecutionPath;
use volt_model::playback::model::{PlaybackBookmark, PlaybackItemKind, PlaybackMethod};
use volt_model::playback::session::StreamRouteScope;
use volt_model::playback::state::PlaybackState;

use crate::persistence::sql::runtime::SqlRow;

const BOOKMARK_RESUME_THRESHOLD_MS: u64 = 60_000;
const BOOKMARK_COMPLETION_NUMERATOR: u64 = 95;
const BOOKMARK_COMPLETION_DENOMINATOR: u64 = 100;

#[derive(Debug, Clone)]
pub(crate) struct PlaybackSessionRow {
    pub(crate) playback_session_id: PlaybackSessionId,
    pub(crate) auth_session_id: SessionId,
    pub(crate) user_id: UserId,
    pub(crate) device_id: DeviceId,
    pub(crate) library_root_id: LibraryId,
    pub(crate) item_kind: PlaybackItemKind,
    pub(crate) item_id: String,
    pub(crate) media_source_id: MediaSourceId,
    pub(crate) selected_method: PlaybackMethod,
    pub(crate) state: PlaybackState,
    pub(crate) position_ms: u64,
    pub(crate) is_paused: bool,
    pub(crate) is_muted: bool,
    pub(crate) volume_level: Option<u32>,
    pub(crate) runtime_ms: Option<u64>,
    pub(crate) selected_audio_track_index: Option<u32>,
    pub(crate) selected_subtitle_track_index: Option<u32>,
    pub(crate) started_at_ms: u64,
    pub(crate) updated_at_ms: u64,
    pub(crate) last_activity_at_ms: u64,
    pub(crate) stopped_at_ms: Option<u64>,
    pub(crate) worker_attached: bool,
    pub(crate) transcode_execution_path: Option<TranscodeExecutionPath>,
    pub(crate) active_lease_id: Option<StreamLeaseId>,
    pub(crate) active_lease_expires_at_ms: Option<u64>,
    pub(crate) work_directory: Option<String>,
    pub(crate) terminal_failure_summary: Option<String>,
    pub(crate) decision_json: String,
    pub(crate) current_stream_generation: u64,
}

#[derive(Debug, Clone)]
pub(crate) struct StreamLeaseRow {
    pub(crate) stream_lease_id: StreamLeaseId,
    pub(crate) playback_session_id: PlaybackSessionId,
    pub(crate) media_source_id: MediaSourceId,
    pub(crate) route_scope: StreamRouteScope,
    pub(crate) media_time_origin_ms: u64,
    pub(crate) requested_position_ms: u64,
    pub(crate) stream_generation: u64,
    pub(crate) created_at_ms: u64,
    pub(crate) last_accessed_at_ms: u64,
    pub(crate) expires_at_ms: u64,
    pub(crate) work_directory: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct LeaseAccessRow {
    pub(crate) session: PlaybackSessionRow,
    pub(crate) lease: StreamLeaseRow,
    pub(crate) absolute_path: String,
    pub(crate) container: Option<String>,
    pub(crate) bitrate_bps: Option<u64>,
    pub(crate) width: Option<u32>,
    pub(crate) height: Option<u32>,
    pub(crate) video_codec: Option<String>,
    pub(crate) video_profile: Option<String>,
    pub(crate) video_level: Option<String>,
    pub(crate) video_bit_depth: Option<u32>,
    pub(crate) frame_rate: Option<f64>,
    pub(crate) video_color_range: Option<String>,
    pub(crate) video_color_range_type: Option<String>,
    pub(crate) video_color_transfer: Option<String>,
    pub(crate) video_dovi_profile: Option<u32>,
    pub(crate) video_dovi_level: Option<u32>,
    pub(crate) video_dovi_bl_signal_compatibility_id: Option<u32>,
    pub(crate) audio_tracks_json: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LeaseTouchResult {
    Touched,
    Expired,
    WorkerStarting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WorkerStopReason {
    Replace,
    Idle,
    End,
    Shutdown,
}

pub(super) fn row_to_lease_access(row: &SqlRow) -> Result<LeaseAccessRow> {
    let technical_details = row
        .opt_text("technical_details_json")?
        .map(|json| {
            serde_json::from_str::<MediaSourceTechnicalDetails>(&json)
                .context("failed to decode media source technical details for lease access")
        })
        .transpose()?;
    Ok(LeaseAccessRow {
        session: row_to_playback_session(row, "session_")?,
        lease: row_to_stream_lease(row, "lease_")?,
        absolute_path: row.text("absolute_path")?,
        container: row.opt_text("container")?,
        bitrate_bps: row
            .opt_i64("bitrate_bps")?
            .map(|value| u64_from_i64(value, "bitrate_bps"))
            .transpose()?,
        width: row
            .opt_i64("width")?
            .map(|value| u32_from_i64(value, "width"))
            .transpose()?,
        height: row
            .opt_i64("height")?
            .map(|value| u32_from_i64(value, "height"))
            .transpose()?,
        video_codec: row.opt_text("video_codec")?,
        video_profile: row.opt_text("video_profile")?,
        video_level: row.opt_text("video_level")?,
        video_bit_depth: row
            .opt_i64("video_bit_depth")?
            .map(|value| u32_from_i64(value, "video_bit_depth"))
            .transpose()?,
        frame_rate: row.opt_f64("frame_rate")?,
        video_color_range: technical_details
            .as_ref()
            .and_then(|details| details.video_color_range.clone()),
        video_color_range_type: technical_details
            .as_ref()
            .and_then(|details| details.video_color_range_type.clone()),
        video_color_transfer: technical_details
            .as_ref()
            .and_then(|details| details.video_color_transfer.clone()),
        video_dovi_profile: technical_details
            .as_ref()
            .and_then(|details| details.video_dovi_profile),
        video_dovi_level: technical_details
            .as_ref()
            .and_then(|details| details.video_dovi_level),
        video_dovi_bl_signal_compatibility_id: technical_details
            .as_ref()
            .and_then(|details| details.video_dovi_bl_signal_compatibility_id),
        audio_tracks_json: row.text("audio_tracks_json")?,
    })
}

pub(super) fn row_to_playback_session(row: &SqlRow, prefix: &str) -> Result<PlaybackSessionRow> {
    let item_kind = text_col(row, prefix, "item_kind")?;
    let item_kind = PlaybackItemKind::parse(&item_kind)
        .ok_or_else(|| anyhow!("invalid stored playback item kind {item_kind}"))?;
    let selected_method = text_col(row, prefix, "mode")?;
    let selected_method = PlaybackMethod::parse(&selected_method)
        .ok_or_else(|| anyhow!("invalid stored playback method {selected_method}"))?;
    let state = text_col(row, prefix, "state")?;
    let state = PlaybackState::parse(&state)
        .ok_or_else(|| anyhow!("invalid stored playback state {state}"))?;
    let active_lease_id = opt_text_col(row, prefix, "active_stream_lease_id")?
        .map(|value| parse_id(value, "active_stream_lease_id"))
        .transpose()?;

    Ok(PlaybackSessionRow {
        playback_session_id: parse_id(
            text_col(row, prefix, "playback_session_id")?,
            "playback_session_id",
        )?,
        auth_session_id: parse_id(text_col(row, prefix, "auth_session_id")?, "auth_session_id")?,
        user_id: parse_id(text_col(row, prefix, "user_id")?, "user_id")?,
        device_id: parse_id(text_col(row, prefix, "device_id")?, "device_id")?,
        library_root_id: parse_id(text_col(row, prefix, "library_root_id")?, "library_root_id")?,
        item_kind,
        item_id: text_col(row, prefix, "item_id")?,
        media_source_id: parse_id(text_col(row, prefix, "media_source_id")?, "media_source_id")?,
        selected_method,
        state,
        position_ms: u64_from_i64(i64_col(row, prefix, "position_ms")?, "position_ms")?,
        is_paused: bool_col(row, prefix, "is_paused")?,
        is_muted: bool_col(row, prefix, "is_muted")?,
        volume_level: opt_u32_col(row, prefix, "volume_level")?,
        runtime_ms: opt_u64_col(row, prefix, "runtime_ms")?,
        selected_audio_track_index: opt_u32_col(row, prefix, "selected_audio_track_index")?,
        selected_subtitle_track_index: opt_u32_col(row, prefix, "selected_subtitle_track_index")?,
        started_at_ms: u64_from_i64(i64_col(row, prefix, "started_at_ms")?, "started_at_ms")?,
        updated_at_ms: u64_from_i64(i64_col(row, prefix, "updated_at_ms")?, "updated_at_ms")?,
        last_activity_at_ms: u64_from_i64(
            i64_col(row, prefix, "last_heartbeat_at_ms")?,
            "last_heartbeat_at_ms",
        )?,
        stopped_at_ms: opt_u64_col(row, prefix, "stopped_at_ms")?,
        worker_attached: bool_col(row, prefix, "worker_attached")?,
        transcode_execution_path: opt_json_col(row, prefix, "transcode_execution_path_json")?
            .map(serde_json::from_value)
            .transpose()
            .context("parse transcode_execution_path_json")?,
        active_lease_id,
        active_lease_expires_at_ms: opt_u64_col(row, prefix, "active_stream_lease_expires_at_ms")?,
        work_directory: opt_text_col(row, prefix, "work_directory")?,
        terminal_failure_summary: opt_text_col(row, prefix, "terminal_failure_summary")?,
        decision_json: text_col(row, prefix, "decision_json")?,
        current_stream_generation: u64_from_i64(
            i64_col(row, prefix, "current_stream_generation")?,
            "current_stream_generation",
        )?,
    })
}

pub(super) fn row_to_stream_lease(row: &SqlRow, prefix: &str) -> Result<StreamLeaseRow> {
    let route_scope = text_col(row, prefix, "route_scope")?;
    let route_scope = StreamRouteScope::parse(&route_scope)
        .ok_or_else(|| anyhow!("invalid stored stream lease scope {route_scope}"))?;
    Ok(StreamLeaseRow {
        stream_lease_id: parse_id(text_col(row, prefix, "stream_lease_id")?, "stream_lease_id")?,
        playback_session_id: parse_id(
            text_col(row, prefix, "playback_session_id")?,
            "playback_session_id",
        )?,
        media_source_id: parse_id(text_col(row, prefix, "media_source_id")?, "media_source_id")?,
        route_scope,
        media_time_origin_ms: u64_from_i64(
            i64_col(row, prefix, "media_time_origin_ms")?,
            "media_time_origin_ms",
        )?,
        requested_position_ms: u64_from_i64(
            i64_col(row, prefix, "requested_position_ms")?,
            "requested_position_ms",
        )?,
        stream_generation: u64_from_i64(
            i64_col(row, prefix, "stream_generation")?,
            "stream_generation",
        )?,
        created_at_ms: u64_from_i64(i64_col(row, prefix, "created_at_ms")?, "created_at_ms")?,
        last_accessed_at_ms: u64_from_i64(
            i64_col(row, prefix, "last_accessed_at_ms")?,
            "last_accessed_at_ms",
        )?,
        expires_at_ms: u64_from_i64(i64_col(row, prefix, "expires_at_ms")?, "expires_at_ms")?,
        work_directory: opt_text_col(row, prefix, "work_directory")?,
    })
}

pub(super) fn row_to_bookmark(row: &SqlRow) -> Result<PlaybackBookmark> {
    let item_kind = row.text("item_kind")?;
    let item_kind = PlaybackItemKind::parse(&item_kind)
        .ok_or_else(|| anyhow!("invalid stored playback bookmark item_kind {item_kind}"))?;
    let position_ms = u64_from_i64(row.i64("position_ms")?, "position_ms")?;
    let runtime_ms = row
        .opt_i64("runtime_ms")?
        .map(|value| u64_from_i64(value, "runtime_ms"))
        .transpose()?;
    Ok(PlaybackBookmark {
        item_kind,
        item_id: row.text("item_id")?,
        position_ms,
        runtime_ms,
        updated_at_ms: TimestampMs(u64_from_i64(row.i64("updated_at_ms")?, "updated_at_ms")?),
        resumable: bookmark_is_resumable(position_ms, runtime_ms),
    })
}

pub(super) fn existing_bookmark_is_resumable(row: &SqlRow) -> Result<bool> {
    let position_ms = u64_from_i64(row.i64("position_ms")?, "position_ms")?;
    let runtime_ms = row
        .opt_i64("runtime_ms")?
        .map(|value| u64_from_i64(value, "runtime_ms"))
        .transpose()?;
    Ok(bookmark_is_resumable(position_ms, runtime_ms))
}

pub(super) fn bookmark_is_resumable(position_ms: u64, runtime_ms: Option<u64>) -> bool {
    if position_ms < BOOKMARK_RESUME_THRESHOLD_MS {
        return false;
    }
    match runtime_ms {
        Some(runtime_ms) if runtime_ms > 0 => {
            position_ms.saturating_mul(BOOKMARK_COMPLETION_DENOMINATOR)
                < runtime_ms.saturating_mul(BOOKMARK_COMPLETION_NUMERATOR)
        }
        _ => true,
    }
}

fn text_col(row: &SqlRow, prefix: &str, column: &str) -> Result<String> {
    if prefix.is_empty() {
        row.text(column)
    } else {
        row.text(&format!("{prefix}{column}"))
    }
}

fn opt_text_col(row: &SqlRow, prefix: &str, column: &str) -> Result<Option<String>> {
    if prefix.is_empty() {
        row.opt_text(column)
    } else {
        row.opt_text(&format!("{prefix}{column}"))
    }
}

fn opt_json_col(row: &SqlRow, prefix: &str, column: &str) -> Result<Option<serde_json::Value>> {
    if prefix.is_empty() {
        row.opt_json(column)
    } else {
        row.opt_json(&format!("{prefix}{column}"))
    }
}

fn bool_col(row: &SqlRow, prefix: &str, column: &str) -> Result<bool> {
    if prefix.is_empty() {
        row.bool(column)
    } else {
        row.bool(&format!("{prefix}{column}"))
    }
}

fn i64_col(row: &SqlRow, prefix: &str, column: &str) -> Result<i64> {
    if prefix.is_empty() {
        row.i64(column)
    } else {
        row.i64(&format!("{prefix}{column}"))
    }
}

fn opt_u64_col(row: &SqlRow, prefix: &str, column: &str) -> Result<Option<u64>> {
    let value = if prefix.is_empty() {
        row.opt_i64(column)?
    } else {
        row.opt_i64(&format!("{prefix}{column}"))?
    };
    value.map(|value| u64_from_i64(value, column)).transpose()
}

fn opt_u32_col(row: &SqlRow, prefix: &str, column: &str) -> Result<Option<u32>> {
    let value = if prefix.is_empty() {
        row.opt_i64(column)?
    } else {
        row.opt_i64(&format!("{prefix}{column}"))?
    };
    value.map(|value| u32_from_i64(value, column)).transpose()
}

pub(super) fn parse_id<T>(value: String, field: &str) -> Result<T>
where
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    value.parse().map_err(|error| anyhow!("{field}: {error}"))
}

pub(super) fn i64_from_u64(value: u64, field: &str) -> Result<i64> {
    i64::try_from(value).with_context(|| format!("{field} does not fit in SQL integer"))
}

pub(super) fn u64_from_i64(value: i64, field: &str) -> Result<u64> {
    u64::try_from(value).with_context(|| format!("{field} is negative"))
}

fn u32_from_i64(value: i64, field: &str) -> Result<u32> {
    u32::try_from(value).with_context(|| format!("{field} is negative or too large"))
}
