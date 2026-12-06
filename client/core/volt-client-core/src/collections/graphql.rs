pub const COLLECTION_QUERY: &str = r#"
query LoadCollection($id: String!) {
  collection(id: $id) {
    id
    name
    ownerUserId
    parentId
    isLocked
    createdAtMs
    updatedAtMs
    itemIds
    items {
      itemId
      position
      playable {
        playableRef
        itemKind
        itemId
        mediaId
        titleRef
        titleId
        title
        titleSlug
        seasonSlug
        displayTitle
        subtitle
        summary
        posterUrl
        userData {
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
        runtimeMs
        primaryArtwork {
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
  }
}
"#;

pub const COLLECTIONS_QUERY: &str = r#"
query ListCollections($ownerUserId: String) {
  collections(ownerUserId: $ownerUserId) {
    id
    name
    ownerUserId
    parentId
    isLocked
    createdAtMs
    updatedAtMs
    itemIds
    items {
      itemId
      position
      playable {
        playableRef
        itemKind
        itemId
        mediaId
        titleRef
        titleId
        title
        titleSlug
        seasonSlug
        displayTitle
        subtitle
        summary
        posterUrl
        userData {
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
        runtimeMs
        primaryArtwork {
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
  }
}
"#;

pub const COLLECTIONS_CONTAINING_ITEM_QUERY: &str = r#"
query ListCollectionsContainingItem($itemId: String!) {
  collectionsContainingItem(itemId: $itemId) {
    id
    name
    ownerUserId
    parentId
    isLocked
    createdAtMs
    updatedAtMs
    itemIds
    items {
      itemId
      position
      playable {
        playableRef
        itemKind
        itemId
        mediaId
        titleRef
        titleId
        title
        titleSlug
        seasonSlug
        displayTitle
        subtitle
        summary
        posterUrl
        userData {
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
        runtimeMs
        primaryArtwork {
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
  }
}
"#;

pub const CREATE_COLLECTION_MUTATION: &str = r#"
mutation CreateCollection($input: CreateCollectionInputType!) {
  createCollection(input: $input) {
    id
    name
    ownerUserId
    parentId
    isLocked
    createdAtMs
    updatedAtMs
    itemIds
  }
}
"#;

pub const ADD_COLLECTION_ITEMS_MUTATION: &str = r#"
mutation AddCollectionItems($input: UpdateCollectionItemsInputType!) {
  addCollectionItems(input: $input) {
    id
    name
    ownerUserId
    parentId
    isLocked
    createdAtMs
    updatedAtMs
    itemIds
  }
}
"#;

pub const REMOVE_COLLECTION_ITEMS_MUTATION: &str = r#"
mutation RemoveCollectionItems($input: UpdateCollectionItemsInputType!) {
  removeCollectionItems(input: $input) {
    id
    name
    ownerUserId
    parentId
    isLocked
    createdAtMs
    updatedAtMs
    itemIds
  }
}
"#;

pub const COLLECTION_EVENTS_SUBSCRIPTION: &str = r#"
subscription WatchCollectionEvents($filter: CollectionEventFilterInput) {
  collectionEvents(filter: $filter) {
    sequence
    occurredAtMs
    eventKind
    collection {
      id
      name
      ownerUserId
      parentId
      isLocked
      createdAtMs
      updatedAtMs
      itemIds
      items {
        itemId
        position
        playable {
          playableRef
          itemKind
          itemId
          mediaId
          titleRef
          titleId
          title
          titleSlug
          seasonSlug
          displayTitle
          subtitle
          summary
          posterUrl
          userData {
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
          runtimeMs
          primaryArtwork {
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
    }
  }
}
"#;

pub const COLLECTION_EVENT_HISTORY_QUERY: &str = r#"
query LoadCollectionEventHistory($input: CollectionEventHistoryInputType) {
  collectionEventHistory(input: $input) {
    sequence
    occurredAtMs
    eventKind
    collection {
      id
      name
      ownerUserId
      parentId
      isLocked
      createdAtMs
      updatedAtMs
      itemIds
      items {
        itemId
        position
        playable {
          playableRef
          itemKind
          itemId
          mediaId
          titleRef
          titleId
          title
          titleSlug
          seasonSlug
          displayTitle
          subtitle
          summary
          posterUrl
          userData {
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
          runtimeMs
          primaryArtwork {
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
    }
  }
}
"#;
