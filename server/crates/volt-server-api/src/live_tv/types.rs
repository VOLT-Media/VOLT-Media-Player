//! Typed answers of the Live TV fields. The core builds each answer once, as the JSON
//! the first Live TV clients read, and `typed` turns that same answer into these types.
//! `tests/schema_types.rs` fails when the two stop holding the same data.
use crate::long::Long;
use async_graphql::{Enum, SimpleObject};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;

pub(super) fn typed<T: DeserializeOwned>(value: Value) -> async_graphql::Result<T> {
    serde_json::from_value(value).map_err(|error| {
        tracing::error!(%error, "a Live TV answer does not match its GraphQL type");
        async_graphql::Error::new("Live TV request failed")
    })
}

/// Whether this profile can watch Live TV, and the guide when it was asked for.
#[derive(SimpleObject, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveTvStatus {
    enabled: bool,
    /// Whether programmes from the guide can be recorded.
    #[serde(default)]
    dvr_supported: bool,
    /// Empty unless `guide` was set.
    channels: Vec<LiveTvChannel>,
    /// The free TV service the server owner chose, which opens on its own site.
    provider: Option<LiveTvProvider>,
    /// The server's clock, in milliseconds since 1970-01-01 UTC. Left out while Live TV is off.
    server_time: Option<Long<i64>>,
    /// Hosted video add-ons, also available while Live TV itself is off.
    #[serde(default)]
    kodi_sources: Vec<LiveTvKodiSource>,
}

#[derive(SimpleObject, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveTvChannel {
    id: String,
    name: String,
    /// As the tuner numbers it, such as `7` or `7.1`. May be empty.
    number: String,
    group: String,
    source_name: String,
    /// What is on now and in the next three days.
    programs: Vec<LiveTvProgramme>,
}

#[derive(SimpleObject, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveTvProgramme {
    channel_id: String,
    title: String,
    description: String,
    category: String,
    is_new: bool,
    /// Milliseconds since 1970-01-01 UTC.
    starts_at: Long<i64>,
    /// Milliseconds since 1970-01-01 UTC.
    ends_at: Long<i64>,
}

#[derive(SimpleObject, Deserialize)]
pub struct LiveTvProvider {
    name: String,
    url: String,
}

#[derive(SimpleObject, Deserialize)]
pub struct LiveTvKodiSource {
    id: String,
    name: String,
}

/// An entry in the menu of a hosted video add-on.
#[derive(SimpleObject, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KodiMenuEntry {
    id: String,
    name: String,
    /// Opens another menu instead of playing.
    folder: bool,
    /// On home rows, the add-on this entry came from.
    group: Option<String>,
    /// On home rows, the top menu of that add-on.
    group_id: Option<String>,
}

/// How the server owner set up Live TV.
#[derive(SimpleObject, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveTvConfiguration {
    enabled: bool,
    /// `pluto`, `plex` or empty.
    free_provider: String,
    sources: Vec<LiveTvSource>,
    dvr: LiveTvDvrSettings,
}

/// A tuner, channel list or add-on host.
#[derive(SimpleObject, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveTvSource {
    id: String,
    name: String,
    /// `hdhomerun`, `m3u` or `kodi`.
    kind: String,
    url: String,
    /// The address of an XMLTV guide.
    guide_url: Option<String>,
    /// Whether the tuner maker's own guide is used when there is no `guideUrl`.
    device_guide: bool,
    /// Streams and recordings it can carry at the same time.
    tuner_count: u32,
    channel_count: u32,
    /// When the channels were last read, in milliseconds since 1970-01-01 UTC.
    refreshed_at: Long<i64>,
    /// When the guide was last read, in milliseconds since 1970-01-01 UTC.
    guide_checked_at: Long<i64>,
    /// Why the guide could not be read, if it could not.
    guide_message: Option<String>,
}

#[derive(SimpleObject, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveTvDvrSettings {
    /// The recordings folder on the server. Empty when recording is not set up.
    directory: String,
    pre_padding_minutes: i32,
    post_padding_minutes: i32,
    /// Zero keeps recordings until they are deleted.
    retention_days: i32,
}

#[derive(SimpleObject, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveTvRecording {
    id: String,
    channel_id: String,
    channel_name: String,
    title: String,
    /// When the programme starts, in milliseconds since 1970-01-01 UTC.
    starts_at: Long<i64>,
    /// When the programme ends, in milliseconds since 1970-01-01 UTC.
    ends_at: Long<i64>,
    status: LiveTvRecordingStatus,
    /// Why it failed, or what is missing from it.
    message: Option<String>,
    /// The name of the finished file in the recordings folder.
    file_name: Option<String>,
}

/// Spelled as the older JSON field spells them.
#[derive(Clone, Copy, PartialEq, Eq, Enum, Deserialize)]
#[graphql(rename_items = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum LiveTvRecordingStatus {
    Scheduled,
    Recording,
    Completed,
    Cancelled,
    Failed,
    Interrupted,
}

/// A channel or recording that is being played. End it with `stopLiveTv`.
#[derive(SimpleObject, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveTvSession {
    id: String,
    /// The HLS playlist, relative to the server's address.
    stream_url: String,
    channel_name: String,
}
