use volt_client_core::library::graphql::{
    ADD_LIBRARY_ROOT_MUTATION, LIBRARY_EVENT_HISTORY_QUERY, LIBRARY_EVENTS_SUBSCRIPTION,
    LOAD_LIBRARY_INGEST_CANDIDATES_QUERY, LOAD_LIBRARY_ROOTS_QUERY, LOAD_MOVIE_QUERY,
    LOAD_MOVIES_QUERY, LOAD_PLAYER_HOME_QUERY, LOAD_PLAYER_LIBRARIES_QUERY,
    LOAD_PLAYER_LIBRARY_QUERY, LOAD_PLAYER_SEARCH_QUERY, LOAD_PLAYER_SEASON_QUERY,
    LOAD_PLAYER_TITLE_QUERY, LOAD_SERIES_DETAIL_QUERY, LOAD_SERIES_LIST_QUERY,
    SCAN_LIBRARY_ROOT_MUTATION, UPDATE_EPISODE_METADATA_MUTATION, UPDATE_MOVIE_METADATA_MUTATION,
    UPDATE_SEASON_METADATA_MUTATION, UPDATE_SERIES_METADATA_MUTATION,
};

#[test]
fn load_library_roots_query_requests_scan_status() {
    assert!(LOAD_LIBRARY_ROOTS_QUERY.contains("scanJobId"));
}

#[test]
fn add_library_root_mutation_returns_root_identity_and_scan_status() {
    assert!(ADD_LIBRARY_ROOT_MUTATION.contains("addLibraryRoot"));
    assert!(ADD_LIBRARY_ROOT_MUTATION.contains("scanJobId"));
}

#[test]
fn scan_library_root_mutation_returns_scan_summary() {
    assert!(SCAN_LIBRARY_ROOT_MUTATION.contains("scanLibraryRoot"));
    assert!(SCAN_LIBRARY_ROOT_MUTATION.contains("pendingProbeSources"));
}

#[test]
fn library_events_subscription_requests_replayable_library_payloads() {
    assert!(LIBRARY_EVENTS_SUBSCRIPTION.contains("libraryEvents"));
    assert!(LIBRARY_EVENTS_SUBSCRIPTION.contains("scan {"));
    assert!(LIBRARY_EVENTS_SUBSCRIPTION.contains("sourcesProbe"));
    assert!(LIBRARY_EVENTS_SUBSCRIPTION.contains("metadataResolution"));
    assert!(LIBRARY_EVENTS_SUBSCRIPTION.contains("subtitleArtifactUploaded"));
    assert!(LIBRARY_EVENTS_SUBSCRIPTION.contains("seekArtifacts"));
    assert!(LIBRARY_EVENTS_SUBSCRIPTION.contains("metadata {"));
}

#[test]
fn library_event_history_query_requests_replayable_library_payloads() {
    assert!(LIBRARY_EVENT_HISTORY_QUERY.contains("libraryEventHistory"));
    assert!(LIBRARY_EVENT_HISTORY_QUERY.contains("LibraryEventHistoryInputType"));
    assert!(LIBRARY_EVENT_HISTORY_QUERY.contains("previousName"));
    assert!(LIBRARY_EVENT_HISTORY_QUERY.contains("sourcesProbe"));
    assert!(LIBRARY_EVENT_HISTORY_QUERY.contains("metadataResolution"));
    assert!(LIBRARY_EVENT_HISTORY_QUERY.contains("subtitleArtifactDeleted"));
    assert!(LIBRARY_EVENT_HISTORY_QUERY.contains("trickplayArtifacts"));
    assert!(LIBRARY_EVENT_HISTORY_QUERY.contains("externalRefs"));
}

#[test]
fn update_movie_metadata_mutation_requests_client_refresh_fields() {
    assert!(UPDATE_MOVIE_METADATA_MUTATION.contains("updateMovieMetadata"));
    assert!(UPDATE_MOVIE_METADATA_MUTATION.contains("metadataComplete"));
}

#[test]
fn update_series_metadata_mutation_requests_season_navigation() {
    assert!(UPDATE_SERIES_METADATA_MUTATION.contains("updateSeriesMetadata"));
    assert!(UPDATE_SERIES_METADATA_MUTATION.contains("seasons"));
}

#[test]
fn update_season_metadata_mutation_requests_episode_navigation() {
    assert!(UPDATE_SEASON_METADATA_MUTATION.contains("updateSeasonMetadata"));
    assert!(UPDATE_SEASON_METADATA_MUTATION.contains("UpdateSeasonMetadataInput"));
    assert!(UPDATE_SEASON_METADATA_MUTATION.contains("episodeNumber"));
}

#[test]
fn update_episode_metadata_mutation_requests_playback_relevant_fields() {
    assert!(UPDATE_EPISODE_METADATA_MUTATION.contains("updateEpisodeMetadata"));
    assert!(UPDATE_EPISODE_METADATA_MUTATION.contains("UpdateEpisodeMetadataInput"));
    assert!(UPDATE_EPISODE_METADATA_MUTATION.contains("airedOn"));
    assert!(UPDATE_EPISODE_METADATA_MUTATION.contains("mediaSources"));
}

#[test]
fn load_library_ingest_candidates_query_requests_probe_details() {
    assert!(LOAD_LIBRARY_INGEST_CANDIDATES_QUERY.contains("technicalDetails"));
}

#[test]
fn load_movie_query_requests_media_tracks() {
    assert!(LOAD_MOVIE_QUERY.contains("audioTracks"));
    assert!(LOAD_MOVIE_QUERY.contains("subtitleTracks"));
}

#[test]
fn load_movies_query_requests_catalog_card_fields() {
    assert!(LOAD_MOVIES_QUERY.contains("releaseYear"));
    assert!(LOAD_MOVIES_QUERY.contains("metadataComplete"));
}

#[test]
fn load_series_list_query_requests_catalog_card_fields() {
    assert!(LOAD_SERIES_LIST_QUERY.contains("libraryRootId"));
    assert!(LOAD_SERIES_LIST_QUERY.contains("metadataComplete"));
}

#[test]
fn load_series_detail_query_requests_episode_media_tracks() {
    assert!(LOAD_SERIES_DETAIL_QUERY.contains("audioTracks"));
    assert!(LOAD_SERIES_DETAIL_QUERY.contains("subtitleTracks"));
}

#[test]
fn load_player_libraries_query_requests_library_identity() {
    assert!(LOAD_PLAYER_LIBRARIES_QUERY.contains("playerLibraries"));
    assert!(LOAD_PLAYER_LIBRARIES_QUERY.contains("slug"));
}

#[test]
fn load_player_home_query_requests_home_rails() {
    assert!(LOAD_PLAYER_HOME_QUERY.contains("continueWatching"));
    assert!(LOAD_PLAYER_HOME_QUERY.contains("nextUp"));
    assert!(LOAD_PLAYER_HOME_QUERY.contains("recentRails"));
    assert!(LOAD_PLAYER_HOME_QUERY.contains("personalRating"));
    assert!(LOAD_PLAYER_HOME_QUERY.contains("itemKind"));
    assert!(LOAD_PLAYER_HOME_QUERY.contains("posterUrl"));
    // Resolved with a separate lookup per item, so lists must not ask for it.
    assert!(!LOAD_PLAYER_HOME_QUERY.contains("primaryArtwork"));
}

#[test]
fn load_player_library_query_requests_progress_context() {
    assert!(LOAD_PLAYER_LIBRARY_QUERY.contains("bookmark"));
    assert!(LOAD_PLAYER_LIBRARY_QUERY.contains("resumeEntry"));
    assert!(LOAD_PLAYER_LIBRARY_QUERY.contains("nextUpEntry"));
    assert!(LOAD_PLAYER_LIBRARY_QUERY.contains("personalRating"));
    assert!(LOAD_PLAYER_LIBRARY_QUERY.contains("itemKind"));
    assert!(LOAD_PLAYER_LIBRARY_QUERY.contains("posterUrl"));
    // Resolved with a separate lookup per item, so lists must not ask for it.
    assert!(!LOAD_PLAYER_LIBRARY_QUERY.contains("primaryArtwork"));
}

#[test]
fn load_player_search_query_groups_results_by_library() {
    assert!(LOAD_PLAYER_SEARCH_QUERY.contains("playerSearch"));
    assert!(LOAD_PLAYER_SEARCH_QUERY.contains("libraries"));
    assert!(LOAD_PLAYER_SEARCH_QUERY.contains("personalRating"));
    assert!(LOAD_PLAYER_SEARCH_QUERY.contains("itemKind"));
    assert!(LOAD_PLAYER_SEARCH_QUERY.contains("posterUrl"));
    // Resolved with a separate lookup per item, so lists must not ask for it.
    assert!(!LOAD_PLAYER_SEARCH_QUERY.contains("primaryArtwork"));
}

#[test]
fn load_player_title_query_requests_series_navigation() {
    assert!(LOAD_PLAYER_TITLE_QUERY.contains("runtimeMs"));
    assert!(LOAD_PLAYER_TITLE_QUERY.contains("seasons"));
    assert!(LOAD_PLAYER_TITLE_QUERY.contains("personalRating"));
    assert!(LOAD_PLAYER_TITLE_QUERY.contains("itemKind"));
    assert!(LOAD_PLAYER_TITLE_QUERY.contains("posterUrl"));
    // Resolved with a separate lookup per item, so lists must not ask for it.
    assert!(!LOAD_PLAYER_TITLE_QUERY.contains("primaryArtwork"));
}

#[test]
fn load_player_season_query_requests_episode_progress() {
    assert!(LOAD_PLAYER_SEASON_QUERY.contains("episodes"));
    assert!(LOAD_PLAYER_SEASON_QUERY.contains("bookmark"));
    assert!(LOAD_PLAYER_SEASON_QUERY.contains("personalRating"));
    assert!(LOAD_PLAYER_SEASON_QUERY.contains("itemKind"));
    assert!(LOAD_PLAYER_SEASON_QUERY.contains("posterUrl"));
    // Resolved with a separate lookup per item, so lists must not ask for it.
    assert!(!LOAD_PLAYER_SEASON_QUERY.contains("primaryArtwork"));
}
