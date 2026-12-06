use volt_client_core::playback::graphql::{
    ACTIVE_PLAYBACK_SESSIONS_FOR_PLAYABLE_QUERY, ACTIVE_PLAYBACK_SESSIONS_QUERY,
    END_PLAYBACK_SESSION_MUTATION, LOAD_PLAYABLE_FOR_WATCH_QUERY,
    LOAD_PLAYBACK_BOOKMARK_FOR_PLAYABLE_QUERY, LOAD_PLAYBACK_BOOKMARK_QUERY,
    PING_PLAYBACK_SESSION_MUTATION, PLAYBACK_BOOKMARK_EVENT_HISTORY_QUERY,
    PLAYBACK_BOOKMARK_EVENTS_SUBSCRIPTION, PLAYBACK_DECISION_FOR_PLAYABLE_QUERY,
    PLAYBACK_DECISION_QUERY, PLAYBACK_EVENT_HISTORY_QUERY, PLAYBACK_EVENTS_SUBSCRIPTION,
    PLAYBACK_SESSION_EVENTS_SUBSCRIPTION, PLAYBACK_SESSION_QUERY,
    REPORT_PLAYBACK_PROGRESS_MUTATION, SEEK_PLAYBACK_MUTATION,
    SET_PLAYBACK_BOOKMARK_POSITION_FOR_PLAYABLE_MUTATION, START_PLAYBACK_FOR_PLAYABLE_MUTATION,
    START_PLAYBACK_MUTATION,
};

#[test]
fn load_playback_bookmark_query_requests_client_navigation_identity() {
    assert!(LOAD_PLAYBACK_BOOKMARK_QUERY.contains("playbackBookmark"));
    assert!(LOAD_PLAYBACK_BOOKMARK_QUERY.contains("itemId"));
    assert!(LOAD_PLAYBACK_BOOKMARK_QUERY.contains("playableRef"));
}

#[test]
fn load_playback_bookmark_for_playable_query_uses_playable_ref_identity() {
    assert!(LOAD_PLAYBACK_BOOKMARK_FOR_PLAYABLE_QUERY.contains("playbackBookmarkForPlayable"));
    assert!(LOAD_PLAYBACK_BOOKMARK_FOR_PLAYABLE_QUERY.contains("playableRef"));
    assert!(LOAD_PLAYBACK_BOOKMARK_FOR_PLAYABLE_QUERY.contains("positionMs"));
}

#[test]
fn load_playable_for_watch_query_requests_watch_surface_identity() {
    assert!(LOAD_PLAYABLE_FOR_WATCH_QUERY.contains("playableForWatch"));
    assert!(LOAD_PLAYABLE_FOR_WATCH_QUERY.contains("playableRef"));
    assert!(LOAD_PLAYABLE_FOR_WATCH_QUERY.contains("userData"));
    assert!(LOAD_PLAYABLE_FOR_WATCH_QUERY.contains("itemKind"));
    assert!(LOAD_PLAYABLE_FOR_WATCH_QUERY.contains("itemId"));
    assert!(LOAD_PLAYABLE_FOR_WATCH_QUERY.contains("personalRating"));
    assert!(LOAD_PLAYABLE_FOR_WATCH_QUERY.contains("primaryArtwork"));
    assert!(LOAD_PLAYABLE_FOR_WATCH_QUERY.contains("contentLengthBytes"));
    assert!(LOAD_PLAYABLE_FOR_WATCH_QUERY.contains("nextPlayable"));
}

#[test]
fn playback_decision_query_requests_playback_control_plane_shape() {
    assert!(PLAYBACK_DECISION_QUERY.contains("playbackDecision"));
    assert!(PLAYBACK_DECISION_QUERY.contains("playableRef"));
    assert!(PLAYBACK_DECISION_QUERY.contains("primaryArtwork"));
    assert!(PLAYBACK_DECISION_QUERY.contains("libraryRootId"));
    assert!(PLAYBACK_DECISION_QUERY.contains("contentLengthBytes"));
    assert!(PLAYBACK_DECISION_QUERY.contains("recommendedMethod"));
    assert!(PLAYBACK_DECISION_QUERY.contains("targetVideoBitrateBps"));
    assert!(PLAYBACK_DECISION_QUERY.contains("audioTrackSwitchPolicy"));
    assert!(PLAYBACK_DECISION_QUERY.contains("subtitleTracks"));
}

#[test]
fn playback_decision_for_playable_query_requests_watch_surface_decision_shape() {
    assert!(PLAYBACK_DECISION_FOR_PLAYABLE_QUERY.contains("playbackDecisionForPlayable"));
    assert!(PLAYBACK_DECISION_FOR_PLAYABLE_QUERY.contains("playableRef"));
    assert!(PLAYBACK_DECISION_FOR_PLAYABLE_QUERY.contains("primaryArtwork"));
    assert!(PLAYBACK_DECISION_FOR_PLAYABLE_QUERY.contains("contentType"));
    assert!(PLAYBACK_DECISION_FOR_PLAYABLE_QUERY.contains("audioTrackSwitchPolicy"));
}

#[test]
fn active_playback_sessions_query_requests_reconnect_bootstrap_shape() {
    assert!(ACTIVE_PLAYBACK_SESSIONS_QUERY.contains("activePlaybackSessions"));
    assert!(ACTIVE_PLAYBACK_SESSIONS_QUERY.contains("currentDeviceOnly"));
    assert!(ACTIVE_PLAYBACK_SESSIONS_QUERY.contains("activeWithinMs"));
    assert!(ACTIVE_PLAYBACK_SESSIONS_QUERY.contains("$activeWithinMs: Int"));
    assert!(ACTIVE_PLAYBACK_SESSIONS_QUERY.contains("session"));
    assert!(ACTIVE_PLAYBACK_SESSIONS_QUERY.contains("lease"));
    assert!(ACTIVE_PLAYBACK_SESSIONS_QUERY.contains("delivery"));
    assert!(ACTIVE_PLAYBACK_SESSIONS_QUERY.contains("audioTrackSwitchPolicy"));
    assert!(ACTIVE_PLAYBACK_SESSIONS_QUERY.contains("primaryArtwork"));
}

#[test]
fn active_playback_sessions_for_playable_query_is_playable_scoped() {
    assert!(
        ACTIVE_PLAYBACK_SESSIONS_FOR_PLAYABLE_QUERY.contains("activePlaybackSessionsForPlayable")
    );
    assert!(ACTIVE_PLAYBACK_SESSIONS_FOR_PLAYABLE_QUERY.contains("playableRef"));
    assert!(ACTIVE_PLAYBACK_SESSIONS_FOR_PLAYABLE_QUERY.contains("$activeWithinMs: Int"));
    assert!(ACTIVE_PLAYBACK_SESSIONS_FOR_PLAYABLE_QUERY.contains("session"));
    assert!(ACTIVE_PLAYBACK_SESSIONS_FOR_PLAYABLE_QUERY.contains("variantManifestUrl"));
    assert!(ACTIVE_PLAYBACK_SESSIONS_FOR_PLAYABLE_QUERY.contains("subtitleTracks"));
}

#[test]
fn playback_session_query_requests_current_session_state() {
    assert!(PLAYBACK_SESSION_QUERY.contains("playbackSession"));
    assert!(PLAYBACK_SESSION_QUERY.contains("playbackSessionId"));
    assert!(PLAYBACK_SESSION_QUERY.contains("currentDeviceOnly"));
    assert!(PLAYBACK_SESSION_QUERY.contains("lastActivityAtMs"));
    assert!(PLAYBACK_SESSION_QUERY.contains("activeLeaseExpiresAtMs"));
    assert!(PLAYBACK_SESSION_QUERY.contains("primaryArtwork"));
}

#[test]
fn start_playback_mutation_requests_session_and_delivery_shape() {
    assert!(START_PLAYBACK_MUTATION.contains("startPlayback"));
    assert!(START_PLAYBACK_MUTATION.contains("session"));
    assert!(START_PLAYBACK_MUTATION.contains("delivery"));
    assert!(START_PLAYBACK_MUTATION.contains("playableRef"));
    assert!(START_PLAYBACK_MUTATION.contains("isPaused"));
    assert!(START_PLAYBACK_MUTATION.contains("transcodeExecutionPath"));
    assert!(START_PLAYBACK_MUTATION.contains("primaryArtwork"));
    assert!(START_PLAYBACK_MUTATION.contains("audioTrackSwitchPolicy"));
}

#[test]
fn start_playback_for_playable_mutation_requests_watch_surface_session_shape() {
    assert!(START_PLAYBACK_FOR_PLAYABLE_MUTATION.contains("startPlaybackForPlayable"));
    assert!(START_PLAYBACK_FOR_PLAYABLE_MUTATION.contains("delivery"));
    assert!(START_PLAYBACK_FOR_PLAYABLE_MUTATION.contains("playableRef"));
    assert!(START_PLAYBACK_FOR_PLAYABLE_MUTATION.contains("primaryArtwork"));
    assert!(START_PLAYBACK_FOR_PLAYABLE_MUTATION.contains("contentLengthBytes"));
    assert!(START_PLAYBACK_FOR_PLAYABLE_MUTATION.contains("transcodeExecutionPath"));
}

#[test]
fn seek_playback_mutation_requests_playback_result_shape() {
    assert!(SEEK_PLAYBACK_MUTATION.contains("seekPlaybackSession"));
    assert!(SEEK_PLAYBACK_MUTATION.contains("bookmarkPositionMs"));
    assert!(SEEK_PLAYBACK_MUTATION.contains("session"));
    assert!(SEEK_PLAYBACK_MUTATION.contains("delivery"));
    assert!(SEEK_PLAYBACK_MUTATION.contains("isMuted"));
    assert!(SEEK_PLAYBACK_MUTATION.contains("primaryArtwork"));
}

#[test]
fn report_playback_progress_mutation_returns_session_state() {
    assert!(REPORT_PLAYBACK_PROGRESS_MUTATION.contains("reportPlaybackProgress"));
    assert!(REPORT_PLAYBACK_PROGRESS_MUTATION.contains("positionMs"));
    assert!(REPORT_PLAYBACK_PROGRESS_MUTATION.contains("playableRef"));
    assert!(REPORT_PLAYBACK_PROGRESS_MUTATION.contains("volumeLevel"));
    assert!(REPORT_PLAYBACK_PROGRESS_MUTATION.contains("lastActivityAtMs"));
    assert!(REPORT_PLAYBACK_PROGRESS_MUTATION.contains("activeLeaseId"));
    assert!(REPORT_PLAYBACK_PROGRESS_MUTATION.contains("primaryArtwork"));
}

#[test]
fn ping_playback_session_mutation_returns_session_state() {
    assert!(PING_PLAYBACK_SESSION_MUTATION.contains("pingPlaybackSession"));
    assert!(PING_PLAYBACK_SESSION_MUTATION.contains("PingPlaybackSessionInputType"));
    assert!(PING_PLAYBACK_SESSION_MUTATION.contains("lastActivityAtMs"));
    assert!(PING_PLAYBACK_SESSION_MUTATION.contains("activeLeaseExpiresAtMs"));
    assert!(PING_PLAYBACK_SESSION_MUTATION.contains("primaryArtwork"));
}

#[test]
fn end_playback_session_mutation_returns_session_state() {
    assert!(END_PLAYBACK_SESSION_MUTATION.contains("endPlaybackSession"));
    assert!(END_PLAYBACK_SESSION_MUTATION.contains("stoppedAtMs"));
    assert!(END_PLAYBACK_SESSION_MUTATION.contains("isPaused"));
    assert!(END_PLAYBACK_SESSION_MUTATION.contains("terminalFailureSummary"));
    assert!(END_PLAYBACK_SESSION_MUTATION.contains("activeLeaseExpiresAtMs"));
}

#[test]
fn set_playback_bookmark_position_for_playable_mutation_returns_resume_identity() {
    assert!(
        SET_PLAYBACK_BOOKMARK_POSITION_FOR_PLAYABLE_MUTATION
            .contains("setPlaybackBookmarkPositionForPlayable")
    );
    assert!(SET_PLAYBACK_BOOKMARK_POSITION_FOR_PLAYABLE_MUTATION.contains("playableRef"));
    assert!(SET_PLAYBACK_BOOKMARK_POSITION_FOR_PLAYABLE_MUTATION.contains("positionMs"));
}

#[test]
fn playback_events_subscription_requests_projectable_session_state() {
    assert!(PLAYBACK_EVENTS_SUBSCRIPTION.contains("playbackEvents"));
    assert!(PLAYBACK_EVENTS_SUBSCRIPTION.contains("playbackSessionId"));
    assert!(PLAYBACK_EVENTS_SUBSCRIPTION.contains("session"));
    assert!(PLAYBACK_EVENTS_SUBSCRIPTION.contains("primaryArtwork"));
    assert!(PLAYBACK_EVENTS_SUBSCRIPTION.contains("transcodeExecutionPath"));
    assert!(PLAYBACK_EVENTS_SUBSCRIPTION.contains("contentType"));
}

#[test]
fn playback_event_history_query_requests_replayable_session_state() {
    assert!(PLAYBACK_EVENT_HISTORY_QUERY.contains("playbackEventHistory"));
    assert!(PLAYBACK_EVENT_HISTORY_QUERY.contains("sequence"));
    assert!(PLAYBACK_EVENT_HISTORY_QUERY.contains("session"));
    assert!(PLAYBACK_EVENT_HISTORY_QUERY.contains("primaryArtwork"));
    assert!(PLAYBACK_EVENT_HISTORY_QUERY.contains("contentLengthBytes"));
}

#[test]
fn playback_session_events_subscription_is_session_scoped() {
    assert!(PLAYBACK_SESSION_EVENTS_SUBSCRIPTION.contains("playbackSessionEvents"));
    assert!(PLAYBACK_SESSION_EVENTS_SUBSCRIPTION.contains("playbackSessionId"));
    assert!(PLAYBACK_SESSION_EVENTS_SUBSCRIPTION.contains("positionMs"));
}

#[test]
fn playback_bookmark_events_subscription_requests_resume_projection() {
    assert!(PLAYBACK_BOOKMARK_EVENTS_SUBSCRIPTION.contains("playbackBookmarkEvents"));
    assert!(PLAYBACK_BOOKMARK_EVENTS_SUBSCRIPTION.contains("playableRef"));
    assert!(PLAYBACK_BOOKMARK_EVENTS_SUBSCRIPTION.contains("resumable"));
    assert!(PLAYBACK_BOOKMARK_EVENTS_SUBSCRIPTION.contains("primaryArtwork"));
    assert!(PLAYBACK_BOOKMARK_EVENTS_SUBSCRIPTION.contains("libraryRootId"));
}

#[test]
fn playback_bookmark_event_history_query_requests_resume_projection() {
    assert!(PLAYBACK_BOOKMARK_EVENT_HISTORY_QUERY.contains("playbackBookmarkEventHistory"));
    assert!(PLAYBACK_BOOKMARK_EVENT_HISTORY_QUERY.contains("occurredAtMs"));
    assert!(PLAYBACK_BOOKMARK_EVENT_HISTORY_QUERY.contains("playableRef"));
    assert!(PLAYBACK_BOOKMARK_EVENT_HISTORY_QUERY.contains("resumable"));
    assert!(PLAYBACK_BOOKMARK_EVENT_HISTORY_QUERY.contains("contentType"));
}
