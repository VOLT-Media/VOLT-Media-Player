//! What a browser may do with the pages this server sends.

use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderMap, HeaderName, HeaderValue};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use sha2::{Digest, Sha256};

const POLICY: HeaderName = HeaderName::from_static("content-security-policy");
const REFERRER: HeaderName = HeaderName::from_static("referrer-policy");

/// Which JavaScript features a page needs on top of the server's own script files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scripts {
    /// WebAssembly, as every current browser names it.
    Modern,
    /// TV browsers older than that name allow WebAssembly only under the wider rule.
    OlderTelevision,
}

/// The policy for the player and admin pages. Scripts run only from this server, and
/// only this server may show the pages in a frame. Pictures, video and connections
/// stay open: posters come from other sites, and one player can use several servers.
pub(crate) fn page_policy(page: &str, scripts: Scripts) -> String {
    let mut allowed = match scripts {
        Scripts::Modern => "'self' 'wasm-unsafe-eval'",
        Scripts::OlderTelevision => "'self' 'wasm-unsafe-eval' 'unsafe-eval'",
    }
    .to_string();
    for script in inline_scripts(page) {
        // Browsers hash the text after turning Windows line endings into plain ones.
        let hash = Sha256::digest(script.replace("\r\n", "\n").as_bytes());
        allowed.push_str(&format!(" 'sha256-{}'", STANDARD.encode(hash)));
    }
    format!(
        "default-src 'self'; script-src {allowed}; style-src 'self' 'unsafe-inline'; \
         img-src 'self' http: https: data: blob:; media-src 'self' http: https: data: blob:; \
         connect-src 'self' http: https: ws: wss: data: blob:; font-src 'self' data:; \
         worker-src 'self'; frame-src 'self'; object-src 'none'; base-uri 'self'; \
         form-action 'self'; frame-ancestors 'self'"
    )
}

/// The text of each script written into the page itself that a browser would run.
fn inline_scripts(page: &str) -> impl Iterator<Item = &str> {
    page.split("<script").skip(1).filter_map(|rest| {
        let (attributes, rest) = rest.split_once('>')?;
        let (body, _) = rest.split_once("</script>")?;
        let runs = !attributes.contains("src=") && !attributes.contains("application/json");
        runs.then_some(body)
    })
}

/// Applies to every response. Browsers must never sniff one into an active type, tell
/// other sites which page a link was on, or let an image opened as a page run script.
/// A handler that set a policy of its own keeps it.
pub(crate) fn harden(headers: &mut HeaderMap) {
    let content_type = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.trim_start().to_ascii_lowercase())
        .unwrap_or_default();
    headers.insert(
        HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    headers
        .entry(REFERRER)
        .or_insert(HeaderValue::from_static("same-origin"));
    if content_type.starts_with("image/") {
        headers.entry(POLICY).or_insert(HeaderValue::from_static(
            "default-src 'none'; style-src 'unsafe-inline'; sandbox",
        ));
    } else if content_type.starts_with("text/html") {
        // For browsers that predate frame-ancestors.
        headers.insert(
            HeaderName::from_static("x-frame-options"),
            HeaderValue::from_static("SAMEORIGIN"),
        );
        headers
            .entry(POLICY)
            .or_insert(HeaderValue::from_static("frame-ancestors 'self'"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_scripts_written_into_the_page_get_a_hash() {
        let page = "<script type=\"module\" src=\"/player/a.js\"></script>\
            <script type=\"application/json\" id=\"volt-builds\">{}</script>\
            <script>\r\nstart()\r\n</script>";
        assert_eq!(
            inline_scripts(page).collect::<Vec<_>>(),
            ["\r\nstart()\r\n"]
        );
        let policy = page_policy(page, Scripts::OlderTelevision);
        let hash = STANDARD.encode(Sha256::digest(b"\nstart()\n"));
        assert!(policy.contains(&format!("'unsafe-eval' 'sha256-{hash}';")));
        assert!(!page_policy("", Scripts::Modern).contains("'unsafe-eval'"));
    }

    #[test]
    fn a_handler_keeps_the_policies_it_set_itself() {
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("text/html"));
        headers.insert(POLICY, HeaderValue::from_static("sandbox"));
        headers.insert(REFERRER, HeaderValue::from_static("no-referrer"));
        harden(&mut headers);
        assert_eq!(headers[POLICY], "sandbox");
        assert_eq!(headers[REFERRER], "no-referrer");
        assert_eq!(headers["x-frame-options"], "SAMEORIGIN");
    }
}
