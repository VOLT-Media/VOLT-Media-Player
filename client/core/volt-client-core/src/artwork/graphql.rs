pub const LOAD_PRIMARY_ARTWORK_QUERY: &str = r#"
query LoadPrimaryArtwork($itemId: String!) {
  primaryArtwork(itemId: $itemId) {
    itemKind
    itemId
    libraryRootId
    imageType
    status
    source
    url
    contentType
    contentLengthBytes
  }
}
"#;

pub const LOAD_PRIMARY_ARTWORK_FOR_ITEM_QUERY: &str = r#"
query LoadPrimaryArtworkForItem($itemRef: String!) {
  primaryArtworkForItem(itemRef: $itemRef) {
    itemKind
    itemId
    libraryRootId
    imageType
    status
    source
    url
    contentType
    contentLengthBytes
  }
}
"#;

pub const LOAD_PRIMARY_ARTWORK_FOR_PLAYABLE_QUERY: &str = r#"
query LoadPrimaryArtworkForPlayable($playableRef: String!) {
  primaryArtworkForPlayable(playableRef: $playableRef) {
    itemKind
    itemId
    libraryRootId
    imageType
    status
    source
    url
    contentType
    contentLengthBytes
  }
}
"#;

pub const CLEAR_PRIMARY_ARTWORK_MUTATION: &str = r#"
mutation ClearPrimaryArtwork($itemId: String!) {
  clearPrimaryArtwork(itemId: $itemId) {
    itemKind
    itemId
    libraryRootId
    imageType
    status
    source
    url
    contentType
    contentLengthBytes
  }
}
"#;

pub const PRIMARY_ARTWORK_EVENTS_SUBSCRIPTION: &str = r#"
subscription PrimaryArtworkEvents($itemId: String!) {
  primaryArtworkEvents(itemId: $itemId) {
    sequence
    occurredAtMs
    artwork {
      itemKind
      itemId
      libraryRootId
      imageType
      status
      source
      url
      contentType
      contentLengthBytes
    }
  }
}
"#;

pub const PRIMARY_ARTWORK_EVENT_HISTORY_QUERY: &str = r#"
query LoadPrimaryArtworkEventHistory($input: PrimaryArtworkEventHistoryInputType!) {
  primaryArtworkEventHistory(input: $input) {
    sequence
    occurredAtMs
    artwork {
      itemKind
      itemId
      libraryRootId
      imageType
      status
      source
      url
      contentType
      contentLengthBytes
    }
  }
}
"#;
