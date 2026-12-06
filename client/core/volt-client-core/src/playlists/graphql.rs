pub const PLAYLIST_QUERY: &str = r#"
query LoadPlaylist($id: String!) {
  playlist(id: $id) {
    id
    name
    ownerUserId
    mediaType
    openAccess
    createdAtMs
    updatedAtMs
    itemIds
    items {
      id
      itemId
      position
      addedByUserId
      addedAtMs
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
    shares {
      userId
      canEdit
    }
  }
}
"#;

pub const PLAYLISTS_QUERY: &str = r#"
query ListPlaylists($ownerUserId: String) {
  playlists(ownerUserId: $ownerUserId) {
    id
    name
    ownerUserId
    mediaType
    openAccess
    createdAtMs
    updatedAtMs
    itemIds
    items {
      id
      itemId
      position
      addedByUserId
      addedAtMs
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
    shares {
      userId
      canEdit
    }
  }
}
"#;

pub const CREATE_PLAYLIST_MUTATION: &str = r#"
mutation CreatePlaylist($input: CreatePlaylistInputType!) {
  createPlaylist(input: $input) {
    id
    name
    ownerUserId
    mediaType
    openAccess
    createdAtMs
    updatedAtMs
    itemIds
    items {
      id
      itemId
      position
      addedByUserId
      addedAtMs
    }
    shares {
      userId
      canEdit
    }
  }
}
"#;

pub const UPDATE_PLAYLIST_MUTATION: &str = r#"
mutation UpdatePlaylist($input: UpdatePlaylistInputType!) {
  updatePlaylist(input: $input) {
    id
    name
    ownerUserId
    mediaType
    openAccess
    createdAtMs
    updatedAtMs
    itemIds
    items {
      id
      itemId
      position
      addedByUserId
      addedAtMs
    }
    shares {
      userId
      canEdit
    }
  }
}
"#;

pub const ADD_PLAYLIST_ITEMS_MUTATION: &str = r#"
mutation AddPlaylistItems($input: UpdatePlaylistItemsInputType!) {
  addPlaylistItems(input: $input) {
    id
    name
    ownerUserId
    mediaType
    openAccess
    createdAtMs
    updatedAtMs
    itemIds
    items {
      id
      itemId
      position
      addedByUserId
      addedAtMs
    }
    shares {
      userId
      canEdit
    }
  }
}
"#;

pub const MOVE_PLAYLIST_ITEM_MUTATION: &str = r#"
mutation MovePlaylistItem($input: MovePlaylistItemInputType!) {
  movePlaylistItem(input: $input) {
    id
    name
    ownerUserId
    mediaType
    openAccess
    createdAtMs
    updatedAtMs
    itemIds
    items {
      id
      itemId
      position
      addedByUserId
      addedAtMs
    }
    shares {
      userId
      canEdit
    }
  }
}
"#;

pub const REMOVE_PLAYLIST_ITEMS_MUTATION: &str = r#"
mutation RemovePlaylistItems($input: RemovePlaylistItemsInputType!) {
  removePlaylistItems(input: $input) {
    id
    name
    ownerUserId
    mediaType
    openAccess
    createdAtMs
    updatedAtMs
    itemIds
    items {
      id
      itemId
      position
      addedByUserId
      addedAtMs
    }
    shares {
      userId
      canEdit
    }
  }
}
"#;

pub const UPDATE_PLAYLIST_SHARE_MUTATION: &str = r#"
mutation UpdatePlaylistShare($input: UpdatePlaylistShareInputType!) {
  updatePlaylistShare(input: $input) {
    id
    name
    ownerUserId
    mediaType
    openAccess
    createdAtMs
    updatedAtMs
    itemIds
    items {
      id
      itemId
      position
      addedByUserId
      addedAtMs
    }
    shares {
      userId
      canEdit
    }
  }
}
"#;

pub const REMOVE_PLAYLIST_SHARE_MUTATION: &str = r#"
mutation RemovePlaylistShare($input: RemovePlaylistShareInputType!) {
  removePlaylistShare(input: $input) {
    id
    name
    ownerUserId
    mediaType
    openAccess
    createdAtMs
    updatedAtMs
    itemIds
    items {
      id
      itemId
      position
      addedByUserId
      addedAtMs
    }
    shares {
      userId
      canEdit
    }
  }
}
"#;

pub const PLAYLIST_EVENTS_SUBSCRIPTION: &str = r#"
subscription WatchPlaylistEvents($filter: PlaylistEventFilterInput) {
  playlistEvents(filter: $filter) {
    sequence
    occurredAtMs
    eventKind
    playlist {
      id
      name
      ownerUserId
      mediaType
      openAccess
      createdAtMs
      updatedAtMs
      itemIds
      items {
        id
        itemId
        position
        addedByUserId
        addedAtMs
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
      shares {
        userId
        canEdit
      }
    }
  }
}
"#;

pub const PLAYLIST_EVENT_HISTORY_QUERY: &str = r#"
query LoadPlaylistEventHistory($input: PlaylistEventHistoryInputType) {
  playlistEventHistory(input: $input) {
    sequence
    occurredAtMs
    eventKind
    playlist {
      id
      name
      ownerUserId
      mediaType
      openAccess
      createdAtMs
      updatedAtMs
      itemIds
      items {
        id
        itemId
        position
        addedByUserId
        addedAtMs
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
      shares {
        userId
        canEdit
      }
    }
  }
}
"#;
