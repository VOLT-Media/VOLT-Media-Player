use volt_client_core::artwork::delivery::{
    absolutize_primary_artwork_url, primary_artwork_path, primary_artwork_url,
};
use volt_client_core::artwork::projection::{
    LibraryItemKindSnapshot, PrimaryArtworkSnapshot, PrimaryArtworkStatusSnapshot,
};
use volt_client_core::{ClientConfig, ClientCore};

#[test]
fn primary_artwork_path_targets_native_artwork_byte_route() {
    assert_eq!(
        primary_artwork_path(" 01234567-89ab-cdef-0123-456789abcdef "),
        "/artwork/items/01234567-89ab-cdef-0123-456789abcdef/primary"
    );
}

#[test]
fn primary_artwork_url_resolves_against_client_endpoint() {
    assert_eq!(
        primary_artwork_url("http://volt.local/", "01234567-89ab-cdef-0123-456789abcdef"),
        "http://volt.local/artwork/items/01234567-89ab-cdef-0123-456789abcdef/primary"
    );
}

#[test]
fn client_core_exposes_primary_artwork_url_from_config() {
    let core = ClientCore::new(ClientConfig {
        endpoint: "http://volt.local/base".to_string(),
    });

    assert_eq!(
        core.primary_artwork_url("01234567-89ab-cdef-0123-456789abcdef"),
        "http://volt.local/base/artwork/items/01234567-89ab-cdef-0123-456789abcdef/primary"
    );
}

#[test]
fn absolutize_primary_artwork_url_resolves_projected_relative_url() {
    let mut artwork = PrimaryArtworkSnapshot {
        item_kind: LibraryItemKindSnapshot::Movie,
        item_id: "01234567-89ab-cdef-0123-456789abcdef".to_string(),
        library_root_id: "root-1".to_string(),
        image_type: "Primary".to_string(),
        status: PrimaryArtworkStatusSnapshot::Available,
        source: None,
        url: Some("/artwork/items/01234567-89ab-cdef-0123-456789abcdef/primary".to_string()),
        content_type: Some("image/jpeg".to_string()),
        content_length_bytes: Some(1024),
    };

    absolutize_primary_artwork_url("http://volt.local", &mut artwork);

    assert_eq!(
        artwork.url.as_deref(),
        Some("http://volt.local/artwork/items/01234567-89ab-cdef-0123-456789abcdef/primary")
    );
}
