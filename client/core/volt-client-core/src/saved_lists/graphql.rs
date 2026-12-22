//! What the player sends to show and edit a person's collections and playlists.
//! These ask only for what a list draws, where the queries in `collections` and
//! `playlists` resolve full playback details for every item.

const SAVED_TITLE_FIELDS: &str = "itemId kind title episodeTitle subtitle posterUrl librarySlug titleSlug seasonSlug playableRef";

/// Every list this account owns, with enough posters for a cover.
pub fn saved_lists_query() -> String {
    format!(
        "query SavedLists {{
           collections {{ id name updatedAtMs itemIds titles(limit: 4) {{ {SAVED_TITLE_FIELDS} }} }}
           playlists {{ id name updatedAtMs itemIds titles(limit: 4) {{ {SAVED_TITLE_FIELDS} }} }}
         }}"
    )
}

pub fn saved_collection_query() -> String {
    format!(
        "query SavedCollection($id: String!) {{
           collection(id: $id) {{ id name updatedAtMs itemIds titles {{ {SAVED_TITLE_FIELDS} }} }}
         }}"
    )
}

pub fn saved_playlist_query() -> String {
    format!(
        "query SavedPlaylist($id: String!) {{
           playlist(id: $id) {{
             id name updatedAtMs itemIds items {{ id itemId position }} titles {{ {SAVED_TITLE_FIELDS} }}
           }}
         }}"
    )
}

/// The document for one change to a list, named after the mutation it runs.
pub fn saved_list_mutation(operation: &str) -> Option<&'static str> {
    Some(match operation {
        "createCollection" => {
            "mutation SaveList($input: CreateCollectionInputType!) { createCollection(input: $input) { id name itemIds } }"
        }
        "renameCollection" => {
            "mutation SaveList($input: RenameCollectionInputType!) { renameCollection(input: $input) { id name itemIds } }"
        }
        "addCollectionItems" => {
            "mutation SaveList($input: UpdateCollectionItemsInputType!) { addCollectionItems(input: $input) { id name itemIds } }"
        }
        "removeCollectionItems" => {
            "mutation SaveList($input: UpdateCollectionItemsInputType!) { removeCollectionItems(input: $input) { id name itemIds } }"
        }
        "deleteCollection" => {
            "mutation SaveList($input: String!) { deleteCollection(collectionId: $input) }"
        }
        "createPlaylist" => {
            "mutation SaveList($input: CreatePlaylistInputType!) { createPlaylist(input: $input) { id name itemIds } }"
        }
        "updatePlaylist" => {
            "mutation SaveList($input: UpdatePlaylistInputType!) { updatePlaylist(input: $input) { id name itemIds } }"
        }
        "addPlaylistItems" => {
            "mutation SaveList($input: UpdatePlaylistItemsInputType!) { addPlaylistItems(input: $input) { id name itemIds } }"
        }
        "movePlaylistItem" => {
            "mutation SaveList($input: MovePlaylistItemInputType!) { movePlaylistItem(input: $input) { id name itemIds } }"
        }
        "removePlaylistItems" => {
            "mutation SaveList($input: RemovePlaylistItemsInputType!) { removePlaylistItems(input: $input) { id name itemIds } }"
        }
        "deletePlaylist" => {
            "mutation SaveList($input: String!) { deletePlaylist(playlistId: $input) }"
        }
        _ => return None,
    })
}

/// Every change [`saved_list_mutation`] knows, for checking them against a server.
pub const SAVED_LIST_OPERATIONS: [&str; 11] = [
    "createCollection",
    "renameCollection",
    "addCollectionItems",
    "removeCollectionItems",
    "deleteCollection",
    "createPlaylist",
    "updatePlaylist",
    "addPlaylistItems",
    "movePlaylistItem",
    "removePlaylistItems",
    "deletePlaylist",
];
