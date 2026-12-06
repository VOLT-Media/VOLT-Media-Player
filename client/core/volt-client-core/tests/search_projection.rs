use serde_json::json;
use volt_client_core::search::projection::{
    SearchQuerySnapshot, SearchSectionKindSnapshot, SearchStateSnapshot, SearchStatusQuerySnapshot,
};

#[test]
fn search_query_snapshot_decodes_graphql_results() {
    let data = json!({
        "search": {
            "status": "READY",
            "degradedReason": null,
            "topHits": [search_hit_json("movie:1", "MOVIES")],
            "sections": [{
                "kind": "MOVIES",
                "totalHits": 1,
                "items": [search_hit_json("movie:1", "MOVIES")]
            }]
        }
    });

    let snapshot = SearchQuerySnapshot::from_graphql_data(&data).unwrap();

    assert_eq!(snapshot.search.status, SearchStateSnapshot::Ready);
    assert_eq!(snapshot.search.top_hits[0].title, "Station Eleven");
    assert_eq!(
        snapshot.search.sections[0].kind,
        SearchSectionKindSnapshot::Movies
    );
}

#[test]
fn search_status_query_snapshot_decodes_graphql_status() {
    let data = json!({
        "searchStatus": {
            "state": "DISABLED",
            "backendKind": "MEILISEARCH",
            "binaryPath": null,
            "binaryVersion": null,
            "activeGenerationId": 0,
            "schemaVersion": 1,
            "lastSuccessfulSyncAtMs": null,
            "lastSuccessfulRebuildAtMs": null,
            "lastErrorCode": null,
            "lastErrorSummary": null
        }
    });

    let snapshot = SearchStatusQuerySnapshot::from_graphql_data(&data).unwrap();

    assert_eq!(snapshot.search_status.state, SearchStateSnapshot::Disabled);
}

#[test]
fn search_query_snapshot_rejects_missing_root() {
    let error = SearchQuerySnapshot::from_graphql_data(&json!({})).unwrap_err();

    assert_eq!(
        error.to_string(),
        "GraphQL response did not include `search`"
    );
}

fn search_hit_json(id: &str, section_kind: &str) -> serde_json::Value {
    json!({
        "documentId": id,
        "ownerKind": "FIRST_PARTY",
        "sectionKind": section_kind,
        "resourceId": id,
        "title": "Station Eleven",
        "subtitle": "Movie",
        "libraryIds": ["018f7b9a-3a6a-7000-8000-000000000001"]
    })
}
