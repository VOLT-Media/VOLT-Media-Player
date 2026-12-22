//! The only way VOLT sends a request to an address that somebody typed in.
//!
//! The server sits inside the home, so an address must not become a way to reach
//! things its owner didn't mean. The host is looked up once per request, every answer
//! is checked, and the connection is pinned to the answers that passed. Redirects are
//! never followed. A webhook's answer is never read. [`Destination::ask`] and
//! [`Destination::json`] are for services whose answer VOLT needs: they read up to a
//! fixed size, and only their caller sees it.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use url::{Host, Url};

const MAX_ADDRESS_LENGTH: usize = 2048;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_ANSWER_BYTES: usize = 512 * 1024;
/// A service that asks others before it answers needs longer.
const JSON_TIMEOUT: Duration = Duration::from_secs(45);
const MAX_JSON_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    Internet,
    /// This computer, the home network, or a private network such as Tailscale.
    Home,
    /// Never a person's own device: link-local (which includes cloud metadata
    /// services), multicast, reserved and tunnelled addresses.
    Never,
}

#[derive(Debug, Clone)]
pub struct Destination {
    url: Url,
    addresses: Vec<SocketAddr>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub status: u16,
    pub retry_after: Option<Duration>,
}

/// Whether a name or address belongs to this computer or a home network, going by the
/// host alone. Nothing is looked up.
pub fn is_home_host(host: &Host<&str>) -> bool {
    match host {
        Host::Ipv4(ip) => reach_v4(*ip) == Reach::Home,
        Host::Ipv6(ip) => reach_v6(*ip) == Reach::Home,
        Host::Domain(name) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            !name.contains('.')
                || [".localhost", ".local", ".lan", ".home.arpa", ".internal"]
                    .iter()
                    .any(|suffix| name.ends_with(suffix))
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct JsonAnswer {
    pub status: u16,
    /// Empty when the answer isn't JSON, such as a sign-in page.
    pub body: Option<serde_json::Value>,
}

/// Checks what can be checked without looking the host up.
pub fn parse_address(raw: &str) -> Result<Url> {
    let raw = raw.trim();
    if raw.len() > MAX_ADDRESS_LENGTH {
        bail!("That address is too long.");
    }
    let mut url = Url::parse(raw).context("Enter a full address that starts with https://")?;
    if !matches!(url.scheme(), "http" | "https") || url.host().is_none() {
        bail!("Enter a full address that starts with https://");
    }
    if !url.username().is_empty() || url.password().is_some() {
        bail!("Leave the user name and password out of the address.");
    }
    url.set_fragment(None);
    Ok(url)
}

/// Looks the host up and keeps only the answers this webhook may connect to.
pub async fn resolve(url: &Url, allow_home_network: bool) -> Result<Destination> {
    let port = url.port_or_known_default().context("The address needs a port.")?;
    let found: Vec<SocketAddr> = match url.host().context("The address needs a host name.")? {
        Host::Ipv4(ip) => vec![SocketAddr::new(ip.into(), port)],
        Host::Ipv6(ip) => vec![SocketAddr::new(ip.into(), port)],
        Host::Domain(name) => {
            tokio::time::timeout(CONNECT_TIMEOUT, tokio::net::lookup_host((name, port)))
                .await
                .ok()
                .and_then(|found| found.ok())
                .context("VOLT couldn’t find that address. Check the spelling.")?
                .collect()
        }
    };
    Ok(Destination {
        addresses: permitted(url.scheme() == "https", &found, allow_home_network)?,
        url: url.clone(),
    })
}

fn permitted(https: bool, found: &[SocketAddr], allow_home: bool) -> Result<Vec<SocketAddr>> {
    let reaches: Vec<_> = found.iter().map(|address| reach(address.ip())).collect();
    let kept: Vec<_> = found
        .iter()
        .zip(&reaches)
        .filter(|(_, reach)| match reach {
            Reach::Internet => https,
            Reach::Home => allow_home,
            Reach::Never => false,
        })
        .map(|(address, _)| *address)
        .collect();
    if !kept.is_empty() {
        return Ok(kept);
    }
    if reaches.contains(&Reach::Internet) {
        bail!("Addresses on the internet have to start with https://");
    }
    if reaches.contains(&Reach::Home) {
        bail!("That address is on your home network. Turn on “This is a device at home” to use it.");
    }
    bail!("VOLT can’t send to that address.");
}

fn reach(ip: IpAddr) -> Reach {
    match ip {
        IpAddr::V4(ip) => reach_v4(ip),
        IpAddr::V6(ip) => reach_v6(ip),
    }
}

fn reach_v4(ip: Ipv4Addr) -> Reach {
    let [a, b, c, _] = ip.octets();
    // Metadata services of cloud providers that don't use link-local addresses.
    let cloud_metadata = [Ipv4Addr::new(100, 100, 100, 200), Ipv4Addr::new(168, 63, 129, 16)];
    if a == 0
        || a >= 224
        || ip.is_link_local()
        || ip.is_documentation()
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (b == 18 || b == 19))
        || cloud_metadata.contains(&ip)
    {
        Reach::Never
    } else if ip.is_private() || ip.is_loopback() || (a == 100 && (64..128).contains(&b)) {
        Reach::Home
    } else {
        Reach::Internet
    }
}

fn reach_v6(ip: Ipv6Addr) -> Reach {
    let segments = ip.segments();
    if let Some(ip) = ip.to_ipv4_mapped() {
        return reach_v4(ip);
    }
    // NAT64 carries an IPv4 address in its last 32 bits.
    if segments[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        let [.., a, b, c, d] = ip.octets();
        return reach_v4(Ipv4Addr::new(a, b, c, d));
    }
    if ip == Ipv6Addr::new(0xfd00, 0xec2, 0, 0, 0, 0, 0, 0x254) {
        return Reach::Never;
    }
    if ip.is_loopback() || ip.is_unique_local() {
        return Reach::Home;
    }
    let global = segments[0] & 0xe000 == 0x2000;
    // Teredo and other special blocks, documentation, and 6to4.
    let special = (segments[0] == 0x2001 && (segments[1] < 0x200 || segments[1] == 0xdb8))
        || segments[0] == 0x2002
        || segments[0] == 0x3fff;
    if global && !special { Reach::Internet } else { Reach::Never }
}

impl Destination {
    pub fn is_on_this_computer(&self, port: u16) -> bool {
        self.addresses
            .iter()
            .any(|address| address.port() == port && address.ip().to_canonical().is_loopback())
    }

    pub fn is_on_the_internet(&self) -> bool {
        self.addresses.iter().any(|address| reach(address.ip()) == Reach::Internet)
    }

    /// Sends one request. The error is a sentence for the person who set it up.
    pub async fn post(&self, headers: &[(&str, String)], body: String) -> Result<Answer> {
        let mut request = self
            .client(REQUEST_TIMEOUT)?
            .post(self.url.clone())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body);
        for (name, value) in headers {
            request = request.header(*name, value);
        }
        let response = self.send(request).await?;
        Ok(Answer {
            status: response.status().as_u16(),
            retry_after: retry_after(response.headers()),
        })
    }

    /// Sends a form, or a plain GET without one, and reads the answer.
    pub async fn ask(
        &self,
        authorization: Option<&str>,
        form: Option<&[(&str, &str)]>,
    ) -> Result<(u16, Vec<u8>)> {
        let client = self.client(REQUEST_TIMEOUT)?;
        let mut request = match form {
            Some(form) => {
                let body = url::form_urlencoded::Serializer::new(String::new())
                    .extend_pairs(form)
                    .finish();
                client
                    .post(self.url.clone())
                    .header(
                        reqwest::header::CONTENT_TYPE,
                        "application/x-www-form-urlencoded",
                    )
                    .body(body)
            }
            None => client.get(self.url.clone()),
        }
        .header(reqwest::header::ACCEPT, "application/json");
        if let Some(authorization) = authorization {
            request = request.header(reqwest::header::AUTHORIZATION, authorization);
        }
        let mut response = self.send(request).await?;
        let status = response.status().as_u16();
        let mut body = Vec::new();
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) if body.len() + chunk.len() > MAX_ANSWER_BYTES => {
                    bail!("Its answer was too long.")
                }
                Ok(Some(chunk)) => body.extend_from_slice(&chunk),
                Ok(None) => return Ok((status, body)),
                Err(_) => bail!("It stopped answering halfway."),
            }
        }
    }

    /// Sends one request and reads the answer, up to a limit.
    pub async fn json(
        &self,
        method: reqwest::Method,
        headers: &[(&str, String)],
        body: Option<String>,
    ) -> Result<JsonAnswer> {
        let mut request = self.client(JSON_TIMEOUT)?.request(method, self.url.clone());
        if let Some(body) = body {
            request = request
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(body);
        }
        for (name, value) in headers {
            request = request.header(*name, value);
        }
        let mut response = self.send(request).await?;
        let status = response.status().as_u16();
        let mut read = Vec::new();
        while let Some(part) = response
            .chunk()
            .await
            .map_err(|_| anyhow::anyhow!("The connection was lost before the answer was complete."))?
        {
            if read.len() + part.len() > MAX_JSON_BYTES {
                bail!("The answer was too large.");
            }
            read.extend_from_slice(&part);
        }
        Ok(JsonAnswer { status, body: serde_json::from_slice(&read).ok() })
    }

    fn client(&self, timeout: Duration) -> Result<reqwest::Client> {
        let host = self.url.host_str().context("The address needs a host name.")?;
        Ok(reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(timeout)
            .user_agent(concat!("VOLT-Server/", env!("CARGO_PKG_VERSION")))
            .resolve_to_addrs(host, &self.addresses)
            .build()?)
    }

    /// The address can hold a secret, so the library's own error text is dropped.
    async fn send(&self, request: reqwest::RequestBuilder) -> Result<reqwest::Response> {
        match request.send().await {
            Ok(response) => Ok(response),
            Err(error) if error.is_timeout() => bail!("It didn’t answer in time."),
            Err(_) if self.url.scheme() == "https" => {
                bail!("VOLT couldn’t make a secure connection to it.")
            }
            Err(_) => bail!("VOLT couldn’t connect to it."),
        }
    }
}

/// `Retry-After` in seconds. The date form is rare and is ignored.
pub fn retry_after(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    let seconds = headers
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse::<f64>()
        .ok()?;
    (seconds.is_finite() && seconds >= 0.0)
        .then(|| Duration::from_secs(seconds.ceil().min(86_400.0) as u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reach_of(ip: &str) -> Reach {
        reach(ip.parse().unwrap())
    }

    #[test]
    fn addresses_are_sorted_into_internet_home_and_never() {
        for ip in ["1.1.1.1", "172.32.0.1", "100.128.0.1", "2606:4700::1111", "64:ff9b::101:101"] {
            assert_eq!(reach_of(ip), Reach::Internet, "{ip}");
        }
        for ip in [
            "127.0.0.1", "10.0.0.5", "172.17.0.1", "192.168.1.20", "100.101.1.1", "::1",
            "fd12:3456::1", "::ffff:192.168.1.20", "64:ff9b::c0a8:114",
        ] {
            assert_eq!(reach_of(ip), Reach::Home, "{ip}");
        }
        for ip in [
            "0.0.0.0", "169.254.169.254", "224.0.0.1", "255.255.255.255", "240.0.0.1",
            "192.0.0.1", "198.18.0.1", "203.0.113.4", "100.100.100.200", "168.63.129.16", "::",
            "fe80::1", "fec0::1", "ff02::1", "fd00:ec2::254", "::ffff:169.254.169.254",
            "64:ff9b::a9fe:a9fe", "2002:7f00:1::", "2001:0:1::1", "2001:db8::1", "::127.0.0.1",
        ] {
            assert_eq!(reach_of(ip), Reach::Never, "{ip}");
        }
    }

    #[test]
    fn only_plain_web_addresses_are_accepted() {
        assert_eq!(parse_address(" https://example.com/a?b=c#d ").unwrap().as_str(), "https://example.com/a?b=c");
        for bad in ["", "example.com/hook", "ftp://example.com", "file:///etc/passwd", "https://a:b@example.com", "https://token@example.com"] {
            assert!(parse_address(bad).is_err(), "{bad}");
        }
        // Unusual spellings of an address are the same address.
        for loopback in ["http://2130706433/", "http://0x7f.1/", "http://127.1/", "http://017700000001/"] {
            assert_eq!(parse_address(loopback).unwrap().host_str(), Some("127.0.0.1"));
        }
    }

    fn sockets(ips: &[&str]) -> Vec<SocketAddr> {
        ips.iter().map(|ip| SocketAddr::new(ip.parse().unwrap(), 443)).collect()
    }

    #[test]
    fn home_needs_permission_and_the_internet_needs_https() {
        let home = sockets(&["192.168.1.20"]);
        assert!(permitted(true, &home, false).unwrap_err().to_string().contains("home network"));
        assert_eq!(permitted(false, &home, true).unwrap(), home);

        let internet = sockets(&["1.1.1.1"]);
        assert!(permitted(false, &internet, true).unwrap_err().to_string().contains("https://"));
        assert_eq!(permitted(true, &internet, false).unwrap(), internet);

        assert!(permitted(true, &sockets(&["169.254.169.254"]), true).is_err());
        assert!(permitted(true, &[], true).is_err());
    }

    #[test]
    fn a_name_that_also_points_somewhere_private_never_connects_there() {
        let mixed = sockets(&["1.1.1.1", "127.0.0.1", "169.254.169.254"]);
        assert_eq!(permitted(true, &mixed, false).unwrap(), sockets(&["1.1.1.1"]));
        assert_eq!(permitted(false, &mixed, true).unwrap(), sockets(&["127.0.0.1"]));
    }

    #[tokio::test]
    async fn redirects_are_reported_and_not_followed() {
        let app = axum::Router::new().route(
            "/",
            axum::routing::post(|| async { axum::response::Redirect::temporary("http://127.0.0.1:1/") }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        assert!(resolve(&url, false).await.is_err());
        let answer = resolve(&url, true).await.unwrap().post(&[], "{}".into()).await.unwrap();
        assert_eq!(answer.status, 307);
    }

    #[tokio::test]
    async fn errors_never_repeat_the_address() {
        let url = Url::parse("http://127.0.0.1:1/secret-token").unwrap();
        let error = resolve(&url, true).await.unwrap().post(&[], "{}".into()).await.unwrap_err();
        assert!(!format!("{error:#}").contains("secret-token"));
    }
}
