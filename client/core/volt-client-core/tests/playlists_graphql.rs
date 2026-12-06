use volt_client_core::playlists::graphql::{
    ADD_PLAYLIST_ITEMS_MUTATION, CREATE_PLAYLIST_MUTATION, MOVE_PLAYLIST_ITEM_MUTATION,
    PLAYLIST_EVENT_HISTORY_QUERY, PLAYLIST_EVENTS_SUBSCRIPTION, PLAYLIST_QUERY, PLAYLISTS_QUERY,
    REMOVE_PLAYLIST_ITEMS_MUTATION, REMOVE_PLAYLIST_SHARE_MUTATION, UPDATE_PLAYLIST_SHARE_MUTATION,
};

#[test]
fn playlist_queries_request_projectable_playlist_state() {
    assert!(PLAYLIST_QUERY.contains("playlist(id: $id)"));
    assert!(PLAYLISTS_QUERY.contains("playlists(ownerUserId: $ownerUserId)"));
    assert!(PLAYLIST_QUERY.contains("itemIds"));
    assert!(PLAYLIST_QUERY.contains("playable"));
    assert!(PLAYLIST_QUERY.contains("primaryArtwork"));
    assert!(PLAYLISTS_QUERY.contains("shares"));
}

#[test]
fn playlist_mutations_describe_semantic_playlist_actions() {
    assert!(CREATE_PLAYLIST_MUTATION.contains("createPlaylist"));
    assert!(ADD_PLAYLIST_ITEMS_MUTATION.contains("addPlaylistItems"));
    assert!(MOVE_PLAYLIST_ITEM_MUTATION.contains("movePlaylistItem"));
    assert!(UPDATE_PLAYLIST_SHARE_MUTATION.contains("updatePlaylistShare"));
    assert!(REMOVE_PLAYLIST_ITEMS_MUTATION.contains("removePlaylistItems"));
    assert!(REMOVE_PLAYLIST_SHARE_MUTATION.contains("removePlaylistShare"));
}

#[test]
fn playlist_events_subscription_requests_projectable_playlist_state() {
    assert!(PLAYLIST_EVENTS_SUBSCRIPTION.contains("playlistEvents"));
    assert!(PLAYLIST_EVENTS_SUBSCRIPTION.contains("sequence"));
    assert!(PLAYLIST_EVENTS_SUBSCRIPTION.contains("itemIds"));
    assert!(PLAYLIST_EVENTS_SUBSCRIPTION.contains("playableRef"));
    assert!(PLAYLIST_EVENTS_SUBSCRIPTION.contains("shares"));
}

#[test]
fn playlist_event_history_query_requests_reconnectable_event_shape() {
    assert!(PLAYLIST_EVENT_HISTORY_QUERY.contains("playlistEventHistory"));
    assert!(PLAYLIST_EVENT_HISTORY_QUERY.contains("PlaylistEventHistoryInputType"));
    assert!(PLAYLIST_EVENT_HISTORY_QUERY.contains("occurredAtMs"));
}
