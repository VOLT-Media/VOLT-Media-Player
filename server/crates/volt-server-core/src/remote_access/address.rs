//! Addresses people type or VOLT discovers for reaching the server from outside.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use serde::{Deserialize, Serialize};

/// A name or address that certificates can be issued for and people can type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PublicHost {
    Dns(String),
    Ip(IpAddr),
}

impl PublicHost {
    /// Reads what an owner typed: `media.example.com`, `https://media.example.com/`,
    /// or a public IP address. The error is shown to the owner as is.
    pub fn parse(input: &str) -> Result<Self, String> {
        let value = input.trim();
        let value = value
            .strip_prefix("https://")
            .or_else(|| value.strip_prefix("http://"))
            .unwrap_or(value)
            .split(['/', '?', '#'])
            .next()
            .unwrap_or_default();
        if value.is_empty() {
            return Err("Enter a web address, such as media.example.com.".into());
        }
        let bare = value.trim_start_matches('[').trim_end_matches(']');
        if let Ok(ip) = bare.parse::<IpAddr>() {
            let ip = ip.to_canonical();
            return if is_public_ip(ip) {
                Ok(Self::Ip(ip))
            } else {
                Err(format!(
                    "{ip} only works inside your home. Leave the address empty and VOLT finds your internet address for you."
                ))
            };
        }
        if value.contains([':', '@', ' ']) {
            return Err("Enter only the address, without a port or user name.".into());
        }
        match url::Host::parse(value.trim_end_matches('.')) {
            Ok(url::Host::Domain(name)) if is_public_name(&name) => Ok(Self::Dns(name)),
            Ok(url::Host::Domain(name)) => Err(format!(
                "{name} is a home network name. Use a domain that works on the internet, such as media.example.com."
            )),
            _ => Err("That address isn't valid. Use something like media.example.com.".into()),
        }
    }

    /// The host as it appears in a web address.
    pub fn url_host(&self) -> String {
        match self {
            Self::Dns(name) => name.clone(),
            Self::Ip(IpAddr::V4(ip)) => ip.to_string(),
            Self::Ip(IpAddr::V6(ip)) => format!("[{ip}]"),
        }
    }

    pub fn https_url(&self, port: u16) -> String {
        if port == 443 {
            format!("https://{}", self.url_host())
        } else {
            format!("https://{}:{port}", self.url_host())
        }
    }

    /// The TLS server name a certificate authority asks for while validating this
    /// host. IP addresses use their reverse DNS name (RFC 8738).
    pub fn validation_server_name(&self) -> String {
        match self {
            Self::Dns(name) => name.to_ascii_lowercase(),
            Self::Ip(IpAddr::V4(ip)) => {
                let [a, b, c, d] = ip.octets();
                format!("{d}.{c}.{b}.{a}.in-addr.arpa")
            }
            Self::Ip(IpAddr::V6(ip)) => {
                let nibbles = ip
                    .octets()
                    .iter()
                    .rev()
                    .flat_map(|byte| [byte & 0x0f, byte >> 4])
                    .map(|nibble| format!("{nibble:x}"))
                    .collect::<Vec<_>>();
                format!("{}.ip6.arpa", nibbles.join("."))
            }
        }
    }
}

impl std::fmt::Display for PublicHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Dns(name) => f.write_str(name),
            Self::Ip(ip) => write!(f, "{ip}"),
        }
    }
}

fn is_public_name(name: &str) -> bool {
    name.contains('.')
        && ![
            ".local",
            ".lan",
            ".home.arpa",
            ".internal",
            ".localhost",
            ".arpa",
        ]
        .iter()
        .any(|suffix| name.ends_with(suffix))
}

/// The range internet providers use when many homes share one address.
pub fn is_provider_shared_ip(ip: IpAddr) -> bool {
    matches!(ip.to_canonical(), IpAddr::V4(ip) if ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]))
}

/// Reads the address of this computer on a private network. The apps allow plain HTTP
/// only to addresses that can't be on the internet, so anything else is refused.
pub fn parse_private_address(input: &str) -> Result<String, String> {
    const HELP: &str =
        "Enter this computer's address on your private network, such as 100.101.102.103.";
    let value = input.trim();
    let value = value
        .strip_prefix("http://")
        .unwrap_or(value)
        .trim_end_matches('/');
    let bare = value.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<IpAddr>() {
        let ip = ip.to_canonical();
        let private = match ip {
            IpAddr::V4(v4) => v4.is_private() || is_provider_shared_ip(ip),
            IpAddr::V6(v6) => (v6.segments()[0] & 0xfe00) == 0xfc00,
        };
        return match (private, ip) {
            (false, _) => Err(format!("{ip} isn't a private network address. {HELP}")),
            (true, IpAddr::V6(ip)) => Ok(format!("[{ip}]")),
            (true, ip) => Ok(ip.to_string()),
        };
    }
    let label = |c: char| c.is_ascii_alphanumeric() || c == '-';
    if !value.is_empty() && value.chars().all(label) {
        return Ok(value.to_ascii_lowercase());
    }
    Err(HELP.into())
}

/// Whether `ip` can be reached from the internet at large.
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_multicast()
                || ip.is_documentation()
                || ip == Ipv4Addr::BROADCAST
                || a == 0
                || a >= 240
                || (a == 192 && b == 0 && c == 0)
                || (a == 198 && (b == 18 || b == 19))
                || is_provider_shared_ip(IpAddr::V4(ip)))
        }
        IpAddr::V6(ip) => is_public_ipv6(ip),
    }
}

fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    let segments = ip.segments();
    // Global unicast is 2000::/3; 2001:db8::/32 is reserved for documentation.
    (segments[0] & 0xe000) == 0x2000 && !(segments[0] == 0x2001 && segments[1] == 0x0db8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_owners_type() {
        for input in [
            "media.example.com",
            " https://Media.Example.com/player/ ",
            "media.example.com.",
        ] {
            assert_eq!(
                PublicHost::parse(input),
                Ok(PublicHost::Dns("media.example.com".into())),
                "{input}"
            );
        }
        assert_eq!(
            PublicHost::parse("https://8.8.4.4"),
            Ok(PublicHost::Ip("8.8.4.4".parse().unwrap()))
        );
        assert_eq!(
            PublicHost::parse("[2606:4700::1111]")
                .unwrap()
                .https_url(443),
            "https://[2606:4700::1111]"
        );
    }

    #[test]
    fn refuses_addresses_that_only_work_at_home() {
        for input in [
            "",
            "192.168.1.50",
            "10.0.0.2",
            "127.0.0.1",
            "100.100.1.1",
            "::1",
            "fd00::1",
            "::ffff:192.168.1.5",
            "volt",
            "volt.local",
            "nas.lan",
            "media.example.com:8443",
            "user@media.example.com",
        ] {
            assert!(PublicHost::parse(input).is_err(), "{input}");
        }
    }

    #[test]
    fn private_addresses_match_what_the_apps_accept() {
        for (input, expected) in [
            ("100.101.102.103", "100.101.102.103"),
            ("http://10.8.0.1/", "10.8.0.1"),
            ("fd7a:115c:a1e0::1", "[fd7a:115c:a1e0::1]"),
            ("Media-PC", "media-pc"),
        ] {
            assert_eq!(parse_private_address(input).as_deref(), Ok(expected));
        }
        for input in [
            "",
            "8.8.8.8",
            "127.0.0.1",
            "volt.tail1234.ts.net",
            "10.0.0.1:7070",
        ] {
            assert!(parse_private_address(input).is_err(), "{input}");
        }
    }

    #[test]
    fn validation_names_follow_rfc_8738() {
        assert_eq!(
            PublicHost::Ip("192.0.2.1".parse().unwrap()).validation_server_name(),
            "1.2.0.192.in-addr.arpa"
        );
        assert_eq!(
            PublicHost::Ip("2001:db8::1".parse().unwrap()).validation_server_name(),
            "1.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.8.b.d.0.1.0.0.2.ip6.arpa"
        );
    }

    #[test]
    fn tells_shared_provider_addresses_apart() {
        assert!(is_provider_shared_ip("100.64.0.1".parse().unwrap()));
        assert!(!is_provider_shared_ip("100.128.0.1".parse().unwrap()));
        assert!(is_public_ip("100.128.0.1".parse().unwrap()));
    }
}
