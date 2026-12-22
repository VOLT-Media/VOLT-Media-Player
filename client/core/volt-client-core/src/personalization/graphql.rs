pub const LOAD_DISPLAY_PREFERENCES_QUERY: &str = r#"
query LoadDisplayPreferences($displayPreferencesId: String!, $client: String!) {
  displayPreferences(displayPreferencesId: $displayPreferencesId, client: $client) {
    displayPreferencesId
    client
    viewType
    sortBy
    indexBy
    rememberIndexing
    primaryImageHeight
    primaryImageWidth
    customPrefs {
      key
      value
    }
    scrollDirection
    showBackdrop
    rememberSorting
    sortOrder
    showSidebar
    updatedAtMs
  }
}
"#;

pub const SAVE_DISPLAY_PREFERENCES_MUTATION: &str = r#"
mutation SaveDisplayPreferences($input: SaveDisplayPreferencesInputType!) {
  saveDisplayPreferences(input: $input) {
    displayPreferencesId
    client
    viewType
    sortBy
    indexBy
    rememberIndexing
    primaryImageHeight
    primaryImageWidth
    customPrefs {
      key
      value
    }
    scrollDirection
    showBackdrop
    rememberSorting
    sortOrder
    showSidebar
    updatedAtMs
  }
}
"#;

pub const DISPLAY_PREFERENCES_EVENTS_SUBSCRIPTION: &str = r#"
subscription WatchDisplayPreferencesEvents($filter: DisplayPreferencesEventFilterInput) {
  displayPreferencesEvents(filter: $filter) {
    sequence
    occurredAtMs
    preferences {
      displayPreferencesId
      client
      viewType
      sortBy
      indexBy
      rememberIndexing
      primaryImageHeight
      primaryImageWidth
      customPrefs {
        key
        value
      }
      scrollDirection
      showBackdrop
      rememberSorting
      sortOrder
      showSidebar
      updatedAtMs
    }
  }
}
"#;

pub const DISPLAY_PREFERENCES_EVENT_HISTORY_QUERY: &str = r#"
query LoadDisplayPreferencesEventHistory($input: DisplayPreferencesEventHistoryInputType) {
  displayPreferencesEventHistory(input: $input) {
    sequence
    occurredAtMs
    preferences {
      displayPreferencesId
      client
      viewType
      sortBy
      indexBy
      rememberIndexing
      primaryImageHeight
      primaryImageWidth
      customPrefs {
        key
        value
      }
      scrollDirection
      showBackdrop
      rememberSorting
      sortOrder
      showSidebar
      updatedAtMs
    }
  }
}
"#;

pub const LOAD_USER_ITEM_DATA_QUERY: &str = r#"
query LoadUserItemData($itemRef: String!) {
  userItemData(itemRef: $itemRef) {
    itemRef
    itemKind
    itemId
    isFavorite
    personalRating
    played
    playCount
    lastPlayedAtMs
    updatedAtMs
  }
}
"#;

pub const LOAD_USER_ITEM_DATA_FOR_PLAYABLE_QUERY: &str = r#"
query LoadUserItemDataForPlayable($playableRef: String!) {
  userItemDataForPlayable(playableRef: $playableRef) {
    itemRef
    itemKind
    itemId
    isFavorite
    personalRating
    played
    playCount
    lastPlayedAtMs
    updatedAtMs
  }
}
"#;

pub const USER_ITEM_DATA_EVENTS_SUBSCRIPTION: &str = r#"
subscription WatchUserItemDataEvents($filter: UserItemDataEventFilterInput) {
  userItemDataEvents(filter: $filter) {
    sequence
    occurredAtMs
    itemData {
      itemRef
      itemKind
      itemId
      isFavorite
      personalRating
      played
      playCount
      lastPlayedAtMs
      updatedAtMs
    }
  }
}
"#;

pub const USER_ITEM_DATA_EVENT_HISTORY_QUERY: &str = r#"
query LoadUserItemDataEventHistory($input: UserItemDataEventHistoryInputType) {
  userItemDataEventHistory(input: $input) {
    sequence
    occurredAtMs
    itemData {
      itemRef
      itemKind
      itemId
      isFavorite
      personalRating
      played
      playCount
      lastPlayedAtMs
      updatedAtMs
    }
  }
}
"#;

pub const SET_USER_ITEM_FAVORITE_MUTATION: &str = r#"
mutation SetUserItemFavorite($input: SetUserItemFavoriteInputType!) {
  setUserItemFavorite(input: $input) {
    itemRef
    itemKind
    itemId
    isFavorite
    personalRating
    played
    playCount
    lastPlayedAtMs
    updatedAtMs
  }
}
"#;

pub const SET_USER_ITEM_FAVORITE_FOR_PLAYABLE_MUTATION: &str = r#"
mutation SetUserItemFavoriteForPlayable($input: SetUserItemFavoriteForPlayableInputType!) {
  setUserItemFavoriteForPlayable(input: $input) {
    itemRef
    itemKind
    itemId
    isFavorite
    personalRating
    played
    playCount
    lastPlayedAtMs
    updatedAtMs
  }
}
"#;

pub const SET_USER_ITEM_PLAYED_MUTATION: &str = r#"
mutation SetUserItemPlayed($input: SetUserItemPlayedInputType!) {
  setUserItemPlayed(input: $input) {
    itemRef
    itemKind
    itemId
    isFavorite
    personalRating
    played
    playCount
    lastPlayedAtMs
    updatedAtMs
  }
}
"#;

pub const SET_USER_ITEMS_PLAYED_MUTATION: &str = r#"
mutation SetUserItemsPlayed($input: SetUserItemsPlayedInputType!) {
  setUserItemsPlayed(input: $input) {
    itemRef
    played
    updatedAtMs
  }
}
"#;

pub const SET_USER_ITEM_PLAYED_FOR_PLAYABLE_MUTATION: &str = r#"
mutation SetUserItemPlayedForPlayable($input: SetUserItemPlayedForPlayableInputType!) {
  setUserItemPlayedForPlayable(input: $input) {
    itemRef
    itemKind
    itemId
    isFavorite
    personalRating
    played
    playCount
    lastPlayedAtMs
    updatedAtMs
  }
}
"#;

pub const SET_USER_ITEM_RATING_MUTATION: &str = r#"
mutation SetUserItemRating($input: SetUserItemRatingInputType!) {
  setUserItemRating(input: $input) {
    itemRef
    itemKind
    itemId
    isFavorite
    personalRating
    played
    playCount
    lastPlayedAtMs
    updatedAtMs
  }
}
"#;

pub const SET_USER_ITEM_RATING_FOR_PLAYABLE_MUTATION: &str = r#"
mutation SetUserItemRatingForPlayable($input: SetUserItemRatingForPlayableInputType!) {
  setUserItemRatingForPlayable(input: $input) {
    itemRef
    itemKind
    itemId
    isFavorite
    personalRating
    played
    playCount
    lastPlayedAtMs
    updatedAtMs
  }
}
"#;
