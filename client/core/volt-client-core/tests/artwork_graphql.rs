use volt_client_core::artwork::graphql::{
    CLEAR_PRIMARY_ARTWORK_MUTATION, LOAD_PRIMARY_ARTWORK_FOR_ITEM_QUERY,
    LOAD_PRIMARY_ARTWORK_FOR_PLAYABLE_QUERY, LOAD_PRIMARY_ARTWORK_QUERY,
    PRIMARY_ARTWORK_EVENT_HISTORY_QUERY, PRIMARY_ARTWORK_EVENTS_SUBSCRIPTION,
};

#[test]
fn load_primary_artwork_query_requests_delivery_descriptor() {
    assert!(LOAD_PRIMARY_ARTWORK_QUERY.contains("primaryArtwork"));
    assert!(LOAD_PRIMARY_ARTWORK_QUERY.contains("libraryRootId"));
    assert!(LOAD_PRIMARY_ARTWORK_QUERY.contains("contentLengthBytes"));
}

#[test]
fn load_primary_artwork_for_item_query_uses_product_item_ref() {
    assert!(LOAD_PRIMARY_ARTWORK_FOR_ITEM_QUERY.contains("primaryArtworkForItem"));
    assert!(LOAD_PRIMARY_ARTWORK_FOR_ITEM_QUERY.contains("itemRef"));
    assert!(LOAD_PRIMARY_ARTWORK_FOR_ITEM_QUERY.contains("imageType"));
}

#[test]
fn load_primary_artwork_for_playable_query_uses_playable_ref() {
    assert!(LOAD_PRIMARY_ARTWORK_FOR_PLAYABLE_QUERY.contains("primaryArtworkForPlayable"));
    assert!(LOAD_PRIMARY_ARTWORK_FOR_PLAYABLE_QUERY.contains("playableRef"));
    assert!(LOAD_PRIMARY_ARTWORK_FOR_PLAYABLE_QUERY.contains("url"));
}

#[test]
fn clear_primary_artwork_mutation_returns_updated_artwork_state() {
    assert!(CLEAR_PRIMARY_ARTWORK_MUTATION.contains("clearPrimaryArtwork"));
    assert!(CLEAR_PRIMARY_ARTWORK_MUTATION.contains("status"));
    assert!(CLEAR_PRIMARY_ARTWORK_MUTATION.contains("source"));
}

#[test]
fn primary_artwork_events_subscription_requests_projectable_event_state() {
    assert!(PRIMARY_ARTWORK_EVENTS_SUBSCRIPTION.contains("primaryArtworkEvents"));
    assert!(PRIMARY_ARTWORK_EVENTS_SUBSCRIPTION.contains("occurredAtMs"));
    assert!(PRIMARY_ARTWORK_EVENTS_SUBSCRIPTION.contains("artwork"));
}

#[test]
fn primary_artwork_event_history_query_requests_reconnectable_event_state() {
    assert!(PRIMARY_ARTWORK_EVENT_HISTORY_QUERY.contains("primaryArtworkEventHistory"));
    assert!(PRIMARY_ARTWORK_EVENT_HISTORY_QUERY.contains("PrimaryArtworkEventHistoryInputType"));
    assert!(PRIMARY_ARTWORK_EVENT_HISTORY_QUERY.contains("libraryRootId"));
}
