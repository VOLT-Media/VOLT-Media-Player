use volt_client_core::search::graphql::{LOAD_SEARCH_STATUS_QUERY, SEARCH_QUERY};

#[test]
fn search_query_requests_result_sections_and_hits() {
    assert!(SEARCH_QUERY.contains("search(input: $input)"));
    assert!(SEARCH_QUERY.contains("topHits"));
    assert!(SEARCH_QUERY.contains("sections"));
    assert!(SEARCH_QUERY.contains("libraryIds"));
}

#[test]
fn search_status_query_requests_operational_status() {
    assert!(LOAD_SEARCH_STATUS_QUERY.contains("searchStatus"));
    assert!(LOAD_SEARCH_STATUS_QUERY.contains("backendKind"));
    assert!(LOAD_SEARCH_STATUS_QUERY.contains("lastErrorSummary"));
}
