// The merged GraphQL roots nest one level per feature and pass the default of 128.
#![recursion_limit = "256"]

pub mod activity_log_compat;
pub mod administration;
pub mod artifacts;
pub mod artwork;
pub mod audio_compat;
pub mod audit;
pub mod auth_compat;
pub mod backup_compat;
pub mod backups;
mod books;
pub mod base_item_dto;
pub mod branding_compat;
pub mod channels_compat;
pub mod client_log_compat;
pub mod collections;
pub mod collections_compat;
pub mod configuration_compat;
pub mod context;
pub mod dashboard_compat;
pub mod devices;
pub mod devices_compat;
pub mod display_preferences_compat;
pub mod downloads;
pub mod environment_compat;
pub mod events;
pub mod filters_compat;
pub mod identity;
pub mod images_compat;
pub mod instant_mix_compat;
pub mod item_download_compat;
pub mod item_facets_compat;
pub mod item_lookup_compat;
pub mod item_refresh_compat;
pub mod items_compat;
pub mod jellyfin_compat_routes;
pub mod jobs;
pub mod library;
pub mod library_compat;
pub mod live_tv_compat;
pub mod long;
pub mod localization_compat;
pub mod lyrics_compat;
pub mod media_info;
pub mod media_segments_compat;
pub mod movies_compat;
mod notifications;
pub mod operations;
mod page_security;
pub mod personalization;
pub mod playback;
pub mod playlists;
pub mod playlists_compat;
pub mod playstate;
pub mod plugins_compat;
pub mod quick_connect_compat;
mod https;
mod remote_access;
mod remote;
pub mod remote_images_compat;
pub mod scheduled_tasks_compat;
pub mod schema;
pub mod search;
pub mod search_compat;
pub mod sessions;
pub mod shows_compat;
pub mod startup_compat;
pub mod subtitles_compat;
pub mod suggestions_compat;
pub mod sync_play_compat;
pub mod system;
mod graphql_limits;
mod television;
pub mod trailers_compat;
pub mod trickplay_compat;
pub mod user_data_compat;
pub mod users;
pub mod video_attachments_compat;
pub mod videos_compat;
pub mod years_compat;

pub use schema::{
    RouterOptions, ServeOutcome, VoltSchema, build_router, build_router_with, build_schema, serve,
};

mod titles;
pub mod trailers;
mod music;

pub mod live_tv;

mod updates;
mod integrations;
mod plugins;
