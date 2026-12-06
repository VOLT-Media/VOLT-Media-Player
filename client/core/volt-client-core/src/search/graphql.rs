pub const SEARCH_QUERY: &str = r#"
query Search($input: SearchInputType!) {
  search(input: $input) {
    status
    degradedReason
    topHits {
      documentId
      ownerKind
      sectionKind
      resourceId
      title
      subtitle
      libraryIds
    }
    sections {
      kind
      totalHits
      items {
        documentId
        ownerKind
        sectionKind
        resourceId
        title
        subtitle
        libraryIds
      }
    }
  }
}
"#;

pub const LOAD_SEARCH_STATUS_QUERY: &str = r#"
query LoadSearchStatus {
  searchStatus {
    state
    backendKind
    binaryPath
    binaryVersion
    activeGenerationId
    schemaVersion
    lastSuccessfulSyncAtMs
    lastSuccessfulRebuildAtMs
    lastErrorCode
    lastErrorSummary
  }
}
"#;
