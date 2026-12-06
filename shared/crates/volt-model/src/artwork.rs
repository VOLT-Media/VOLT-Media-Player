use serde::{Deserialize, Serialize};

use crate::identity::ids::LibraryId;
use crate::library::LibraryItemKind;

pub const PRIMARY_ARTWORK_UPDATED_TOPIC: &str = "artwork.primary_updated";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrimaryArtworkUpdated {
    pub item_kind: LibraryItemKind,
    pub item_id: String,
    pub library_root_id: LibraryId,
    pub image_type: String,
    pub url: Option<String>,
}
