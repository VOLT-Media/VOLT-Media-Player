pub fn absolute_url(endpoint: &str, url: &str) -> String {
    if url.starts_with("http://") || url.starts_with("https://") {
        return url.to_string();
    }
    if url.starts_with('/') {
        format!("{}{}", endpoint.trim_end_matches('/'), url)
    } else {
        format!("{}/{}", endpoint.trim_end_matches('/'), url)
    }
}
