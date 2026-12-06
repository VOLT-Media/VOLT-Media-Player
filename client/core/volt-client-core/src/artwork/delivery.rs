use crate::artwork::projection::PrimaryArtworkSnapshot;
use crate::transport::delivery::absolute_url;

pub const PRIMARY_ARTWORK_ROUTE_PREFIX: &str = "/artwork/items";

pub fn primary_artwork_path(item_id: &str) -> String {
    format!(
        "{}/{}/primary",
        PRIMARY_ARTWORK_ROUTE_PREFIX,
        item_id.trim()
    )
}

pub fn primary_artwork_url(endpoint: &str, item_id: &str) -> String {
    absolute_url(endpoint, &primary_artwork_path(item_id))
}

pub fn absolutize_primary_artwork_url(endpoint: &str, artwork: &mut PrimaryArtworkSnapshot) {
    if let Some(url) = artwork
        .url
        .as_deref()
        .filter(|value| !value.is_empty())
        .map(|value| absolute_url(endpoint, value))
    {
        artwork.url = Some(url);
    }
}
