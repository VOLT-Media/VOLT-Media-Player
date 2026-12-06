use volt_client_core::collections::graphql::{
    ADD_COLLECTION_ITEMS_MUTATION, COLLECTION_EVENT_HISTORY_QUERY, COLLECTION_EVENTS_SUBSCRIPTION,
    COLLECTION_QUERY, COLLECTIONS_CONTAINING_ITEM_QUERY, COLLECTIONS_QUERY,
    CREATE_COLLECTION_MUTATION, REMOVE_COLLECTION_ITEMS_MUTATION,
};

#[test]
fn collection_queries_request_projectable_collection_state() {
    assert!(COLLECTION_QUERY.contains("collection(id: $id)"));
    assert!(COLLECTIONS_QUERY.contains("collections(ownerUserId: $ownerUserId)"));
    assert!(COLLECTIONS_CONTAINING_ITEM_QUERY.contains("collectionsContainingItem"));
    assert!(COLLECTION_QUERY.contains("itemIds"));
    assert!(COLLECTION_QUERY.contains("items"));
    assert!(COLLECTION_QUERY.contains("playableRef"));
    assert!(COLLECTION_QUERY.contains("primaryArtwork"));
}

#[test]
fn collection_mutations_describe_semantic_collection_actions() {
    assert!(CREATE_COLLECTION_MUTATION.contains("createCollection"));
    assert!(ADD_COLLECTION_ITEMS_MUTATION.contains("addCollectionItems"));
    assert!(REMOVE_COLLECTION_ITEMS_MUTATION.contains("removeCollectionItems"));
}

#[test]
fn collection_events_subscription_requests_projectable_collection_state() {
    assert!(COLLECTION_EVENTS_SUBSCRIPTION.contains("collectionEvents"));
    assert!(COLLECTION_EVENTS_SUBSCRIPTION.contains("sequence"));
    assert!(COLLECTION_EVENTS_SUBSCRIPTION.contains("itemIds"));
    assert!(COLLECTION_EVENTS_SUBSCRIPTION.contains("playableRef"));
}

#[test]
fn collection_event_history_query_requests_reconnectable_event_shape() {
    assert!(COLLECTION_EVENT_HISTORY_QUERY.contains("collectionEventHistory"));
    assert!(COLLECTION_EVENT_HISTORY_QUERY.contains("CollectionEventHistoryInputType"));
    assert!(COLLECTION_EVENT_HISTORY_QUERY.contains("occurredAtMs"));
}
