use volt_client_core::transport::delivery::absolute_url;

#[test]
fn absolute_url_keeps_full_urls() {
    assert_eq!(
        absolute_url("http://volt.local", "https://cdn.example/media.m3u8"),
        "https://cdn.example/media.m3u8"
    );
}

#[test]
fn absolute_url_resolves_server_relative_urls() {
    assert_eq!(
        absolute_url("http://volt.local/", "/media/leases/123/file"),
        "http://volt.local/media/leases/123/file"
    );
}

#[test]
fn absolute_url_resolves_endpoint_relative_urls() {
    assert_eq!(
        absolute_url("http://volt.local/base", "artwork/items/123/primary"),
        "http://volt.local/base/artwork/items/123/primary"
    );
}
