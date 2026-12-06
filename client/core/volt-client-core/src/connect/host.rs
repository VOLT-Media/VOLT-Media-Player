//! Server address input normalisation for the Connect flow.
//!
//! A person types whatever they know about their server: `media.example.com`,
//! `192.168.1.20:7070`, `[fe80::1]:7070`, a bare IPv6 address or a full URL
//! copied from a browser. [`normalize_host_input`] turns that into the ordered
//! list of base URLs a client should probe with the handshake.
//!
//! Rules (docs/accounts-and-client-authorization.md, "Connect"):
//! - no scheme → try `https://` first, then `http://`;
//! - no port → 7070 for `http`, 443 for `https`; an explicit port always wins;
//! - paths, queries, fragments and trailing slashes are dropped.

use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr};

pub const DEFAULT_HTTP_PORT: u16 = 7070;
pub const DEFAULT_HTTPS_PORT: u16 = 443;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostScheme {
    Http,
    Https,
}

impl HostScheme {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
        }
    }

    pub fn default_port(self) -> u16 {
        match self {
            Self::Http => DEFAULT_HTTP_PORT,
            Self::Https => DEFAULT_HTTPS_PORT,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostInputError {
    Empty,
    UnsupportedScheme(String),
    Credentials,
    InvalidHost(String),
    InvalidPort(String),
}

impl fmt::Display for HostInputError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => formatter.write_str("Enter a server address."),
            Self::UnsupportedScheme(scheme) => {
                write!(formatter, "Unsupported address scheme `{scheme}`; use http or https.")
            }
            Self::Credentials => {
                formatter.write_str("Server addresses cannot include a username or password.")
            }
            Self::InvalidHost(host) => write!(formatter, "`{host}` is not a valid host name or IP address."),
            Self::InvalidPort(port) => write!(formatter, "`{port}` is not a valid port."),
        }
    }
}

impl std::error::Error for HostInputError {}

/// A parsed server address before a scheme has been chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostInput {
    /// Scheme the person typed, if any.
    pub scheme: Option<HostScheme>,
    /// Host name, IPv4 literal, or IPv6 literal *without* brackets.
    pub host: String,
    /// Port the person typed, if any.
    pub port: Option<u16>,
}

impl HostInput {
    /// Base URLs to probe, in order.
    pub fn candidates(&self) -> Vec<String> {
        let schemes: &[HostScheme] = match self.scheme {
            Some(HostScheme::Http) => &[HostScheme::Http],
            Some(HostScheme::Https) => &[HostScheme::Https],
            None => &[HostScheme::Https, HostScheme::Http],
        };
        schemes
            .iter()
            .map(|scheme| self.base_url(*scheme))
            .collect()
    }

    /// Base URL for one scheme. The default https port is left implicit so
    /// saved addresses read the way people type them.
    pub fn base_url(&self, scheme: HostScheme) -> String {
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        let port = self.port.unwrap_or_else(|| scheme.default_port());
        if scheme == HostScheme::Https && port == DEFAULT_HTTPS_PORT {
            format!("{}://{host}", scheme.as_str())
        } else {
            format!("{}://{host}:{port}", scheme.as_str())
        }
    }
}

/// Parse free-form server input and return the ordered probe candidates.
pub fn normalize_host_input(input: &str) -> Result<Vec<String>, HostInputError> {
    parse_host_input(input).map(|parsed| parsed.candidates())
}

pub fn parse_host_input(input: &str) -> Result<HostInput, HostInputError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(HostInputError::Empty);
    }

    let (scheme, rest) = match trimmed.find("://") {
        Some(index) => {
            let raw_scheme = &trimmed[..index];
            let scheme = match raw_scheme.to_ascii_lowercase().as_str() {
                "http" => HostScheme::Http,
                "https" => HostScheme::Https,
                _ => return Err(HostInputError::UnsupportedScheme(raw_scheme.to_string())),
            };
            (Some(scheme), &trimmed[index + 3..])
        }
        None => (None, trimmed),
    };

    // Drop path, query and fragment: only the authority identifies a server.
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.contains('@') {
        return Err(HostInputError::Credentials);
    }
    if authority.is_empty() {
        return Err(HostInputError::InvalidHost(trimmed.to_string()));
    }

    let (host, port) = split_authority(authority)?;
    Ok(HostInput {
        scheme,
        host,
        port,
    })
}

fn split_authority(authority: &str) -> Result<(String, Option<u16>), HostInputError> {
    if let Some(bracketed) = authority.strip_prefix('[') {
        let close = bracketed
            .find(']')
            .ok_or_else(|| HostInputError::InvalidHost(authority.to_string()))?;
        let host = &bracketed[..close];
        validate_ipv6(host, authority)?;
        let after = &bracketed[close + 1..];
        let port = match after {
            "" => None,
            _ => Some(parse_port(after.strip_prefix(':').ok_or_else(|| {
                HostInputError::InvalidHost(authority.to_string())
            })?)?),
        };
        return Ok((host.to_ascii_lowercase(), port));
    }

    // More than one colon without brackets can only be a bare IPv6 literal.
    if authority.matches(':').count() > 1 {
        validate_ipv6(authority, authority)?;
        return Ok((authority.to_ascii_lowercase(), None));
    }

    let (host, port) = match authority.split_once(':') {
        Some((host, port)) => (host, Some(parse_port(port)?)),
        None => (authority, None),
    };
    validate_host(host)?;
    Ok((host.trim_end_matches('.').to_ascii_lowercase(), port))
}

fn parse_port(raw: &str) -> Result<u16, HostInputError> {
    match raw.parse::<u16>() {
        Ok(port) if port > 0 && raw.chars().all(|character| character.is_ascii_digit()) => {
            Ok(port)
        }
        _ => Err(HostInputError::InvalidPort(raw.to_string())),
    }
}

fn validate_ipv6(host: &str, original: &str) -> Result<(), HostInputError> {
    // Zone identifiers (`fe80::1%eth0`) are valid for link-local literals.
    let address = host.split('%').next().unwrap_or(host);
    address
        .parse::<Ipv6Addr>()
        .map(|_| ())
        .map_err(|_| HostInputError::InvalidHost(original.to_string()))
}

fn validate_host(host: &str) -> Result<(), HostInputError> {
    let invalid = || HostInputError::InvalidHost(host.to_string());
    let host = host.trim_end_matches('.');
    if host.is_empty() || host.len() > 253 {
        return Err(invalid());
    }
    if host.chars().all(|character| character.is_ascii_digit() || character == '.') {
        return host.parse::<Ipv4Addr>().map(|_| ()).map_err(|_| invalid());
    }
    for label in host.split('.') {
        let valid = !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'));
        if !valid {
            return Err(invalid());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{HostInputError, normalize_host_input, parse_host_input};

    fn candidates(input: &str) -> Vec<String> {
        normalize_host_input(input).expect("input should normalise")
    }

    #[test]
    fn bare_hostname_tries_https_then_http_on_default_ports() {
        assert_eq!(
            candidates("media.example.com"),
            vec!["https://media.example.com", "http://media.example.com:7070"]
        );
    }

    #[test]
    fn explicit_port_wins_for_both_schemes() {
        assert_eq!(
            candidates("media.example.com:8096"),
            vec!["https://media.example.com:8096", "http://media.example.com:8096"]
        );
    }

    #[test]
    fn ipv4_with_and_without_port() {
        assert_eq!(
            candidates("192.168.1.20"),
            vec!["https://192.168.1.20", "http://192.168.1.20:7070"]
        );
        assert_eq!(
            candidates("192.168.1.20:7070"),
            vec!["https://192.168.1.20:7070", "http://192.168.1.20:7070"]
        );
    }

    #[test]
    fn bracketed_and_bare_ipv6() {
        assert_eq!(
            candidates("[fe80::1]:7070"),
            vec!["https://[fe80::1]:7070", "http://[fe80::1]:7070"]
        );
        assert_eq!(
            candidates("[::1]"),
            vec!["https://[::1]", "http://[::1]:7070"]
        );
        assert_eq!(
            candidates("fe80::1"),
            vec!["https://[fe80::1]", "http://[fe80::1]:7070"]
        );
    }

    #[test]
    fn full_urls_keep_their_scheme_and_drop_paths() {
        assert_eq!(
            candidates("https://media.example.com/player/#/home"),
            vec!["https://media.example.com"]
        );
        assert_eq!(
            candidates("http://media.example.com:8096/web/index.html?x=1"),
            vec!["http://media.example.com:8096"]
        );
        assert_eq!(
            candidates("HTTP://Media.Example.COM/"),
            vec!["http://media.example.com:7070"]
        );
        assert_eq!(candidates("https://host:443"), vec!["https://host"]);
    }

    #[test]
    fn whitespace_and_trailing_slashes_are_ignored() {
        assert_eq!(
            candidates("  volt.local///  "),
            vec!["https://volt.local", "http://volt.local:7070"]
        );
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(normalize_host_input("   "), Err(HostInputError::Empty));
        assert!(matches!(
            normalize_host_input("ftp://example.com"),
            Err(HostInputError::UnsupportedScheme(_))
        ));
        assert_eq!(
            normalize_host_input("https://user:pw@example.com"),
            Err(HostInputError::Credentials)
        );
        assert!(matches!(
            normalize_host_input("example.com:0"),
            Err(HostInputError::InvalidPort(_))
        ));
        assert!(matches!(
            normalize_host_input("example.com:99999"),
            Err(HostInputError::InvalidPort(_))
        ));
        assert!(matches!(
            normalize_host_input("exa mple.com"),
            Err(HostInputError::InvalidHost(_))
        ));
        assert!(matches!(
            normalize_host_input("[fe80::1"),
            Err(HostInputError::InvalidHost(_))
        ));
        assert!(matches!(
            normalize_host_input("300.1.1.1"),
            Err(HostInputError::InvalidHost(_))
        ));
        assert!(matches!(
            normalize_host_input("http:///path"),
            Err(HostInputError::InvalidHost(_))
        ));
    }

    #[test]
    fn parse_keeps_what_the_person_typed() {
        let parsed = parse_host_input("Volt.Local:8443").expect("valid");
        assert_eq!(parsed.scheme, None);
        assert_eq!(parsed.host, "volt.local");
        assert_eq!(parsed.port, Some(8443));
    }
}
