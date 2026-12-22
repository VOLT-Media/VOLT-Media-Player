//! The test behind the setup page. Each check answers one question and, when the
//! answer is bad, says what to change.

use std::net::IpAddr;
use std::time::Duration;

use tokio::net::TcpStream;

use super::address::{PublicHost, is_provider_shared_ip, is_public_ip};
use super::model::{
    Advice, PUBLIC_HTTPS_PORT, RemoteAccessCheck, RemoteAccessMode, RemoteAccessSettings,
    root_cause,
};
use super::router::RouterError;
use super::{ListenerState, RemoteAccessService, now_ms};

pub(super) const OUTSIDE: &str = "outside";
const OUTSIDE_TITLE: &str = "Reaching VOLT from the internet";
const PORT_TITLE: &str = "Secure port on this computer";
const CERTIFICATE_TITLE: &str = "Certificate";
const ADDRESS_TITLE: &str = "Web address";
const CONNECTION_TITLE: &str = "Your internet connection";
const ROUTER_TITLE: &str = "Router";
const PROXY_TITLE: &str = "Reverse proxy";
const LIVE_TITLE: &str = "Live updates";
const PRIVATE_TITLE: &str = "Private network";

pub(super) fn outside_passed(host: &PublicHost) -> RemoteAccessCheck {
    RemoteAccessCheck::passed(
        OUTSIDE,
        OUTSIDE_TITLE,
        format!("Let's Encrypt reached this server at {host} from several places on the internet."),
    )
}

pub(super) fn outside_failed(advice: Advice) -> RemoteAccessCheck {
    RemoteAccessCheck::failed(OUTSIDE, OUTSIDE_TITLE, advice)
}

/// What the server saw when its own test request came back through the proxy.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeReply {
    /// The proxy didn't say who it was visiting for, so the proxy itself looks like the
    /// visitor.
    pub visitor_hidden: bool,
    pub https: bool,
}

/// Forgets a one-time code however the test ends.
struct Probe<'a> {
    service: &'a RemoteAccessService,
    code: String,
}

impl Drop for Probe<'_> {
    fn drop(&mut self) {
        self.service.inner.probes.lock().remove(&self.code);
    }
}

impl RemoteAccessService {
    /// `outside` is passed in when obtaining a certificate already settled it.
    pub(super) async fn run_checks(&self, outside: Option<RemoteAccessCheck>) {
        let settings = self.settings();
        let mut checks = Vec::new();
        if settings.serves_https() {
            checks.push(self.check_port(&settings).await);
            checks.extend(self.check_connection(&settings));
            checks.extend(self.check_address(&settings).await);
            checks.extend(self.check_router(&settings));
            let port_open = checks[0].fix.is_none();
            let outside = match outside {
                Some(check) => Some(check),
                None if port_open => self.check_outside(&settings).await,
                None => None,
            };
            // The same reason twice would read as two problems.
            if outside
                .as_ref()
                .is_some_and(|check| check.status == super::CheckStatus::Passed)
            {
                checks.retain(|check| {
                    check.status == super::CheckStatus::Passed || check.id == "port"
                });
            }
            checks.extend(outside);
            checks.extend(self.check_certificate(&settings));
        } else if settings.mode == RemoteAccessMode::Proxy {
            checks.extend(self.check_address(&settings).await);
            checks.extend(self.check_proxy(&settings).await);
        } else if settings.mode == RemoteAccessMode::PrivateNetwork {
            checks.push(self.check_private_network(&settings).await);
        }
        let mut runtime = self.inner.runtime.lock();
        runtime.checks = checks;
        runtime.tested_at_ms = Some(now_ms());
    }

    async fn check_private_network(&self, settings: &RemoteAccessSettings) -> RemoteAccessCheck {
        let failed = |advice| RemoteAccessCheck::failed("private", PRIVATE_TITLE, advice);
        let Some(url) = self.private_url(settings) else {
            return failed(Advice::new(
                "Tailscale isn't connected on this computer.",
                "Install Tailscale here and sign in, then test again. If you use a different private network, enter this computer's address on it instead.",
            ));
        };
        let port = self.http_address().port();
        if self.http_address().ip().is_loopback() {
            return failed(Advice::new(
                "VOLT only accepts connections from this computer.",
                format!(
                    "Start the server with --listen 0.0.0.0:{port} so other devices can connect."
                ),
            ));
        }
        let host = url
            .trim_start_matches("http://")
            .trim_end_matches(&format!(":{port}"))
            .trim_matches(['[', ']'])
            .to_string();
        let answers = tokio::time::timeout(
            Duration::from_secs(5),
            TcpStream::connect((host.as_str(), port)),
        )
        .await
        .is_ok_and(|result| result.is_ok());
        if answers {
            RemoteAccessCheck::passed(
                "private",
                PRIVATE_TITLE,
                format!("VOLT answers at {url} for every device on your private network."),
            )
        } else {
            failed(Advice::new(
                format!("VOLT doesn't answer at {url}."),
                "Check that your private network is connected and the address is right, and allow VOLT through this computer's firewall.",
            ))
        }
    }

    async fn check_port(&self, settings: &RemoteAccessSettings) -> RemoteAccessCheck {
        let port = settings.local_port;
        let state = self.inner.listener.borrow().clone();
        let answers = tokio::time::timeout(
            Duration::from_secs(3),
            TcpStream::connect(("127.0.0.1", port)),
        )
        .await
        .is_ok_and(|result| result.is_ok());
        match state {
            ListenerState::Open(open) if open == port && answers => RemoteAccessCheck::passed(
                "port",
                PORT_TITLE,
                format!("VOLT is listening for secure connections on port {port}."),
            ),
            ListenerState::Failed(_, reason) => RemoteAccessCheck::failed(
                "port",
                PORT_TITLE,
                Advice::new(
                    format!("VOLT couldn't open port {port}."),
                    "Another program is probably using it. Choose a different port under Advanced, or close the other program and test again.",
                )
                .with_technical(reason),
            ),
            _ => RemoteAccessCheck::failed(
                "port",
                PORT_TITLE,
                Advice::new(
                    format!("Port {port} isn't open yet."),
                    "Restart VOLT Server, then test again.",
                ),
            ),
        }
    }

    fn check_connection(&self, settings: &RemoteAccessSettings) -> Option<RemoteAccessCheck> {
        let runtime = self.inner.runtime.lock();
        connection_check(
            runtime.router_address,
            runtime.internet_address,
            settings.follow_internet_address,
        )
    }

    async fn check_address(&self, settings: &RemoteAccessSettings) -> Option<RemoteAccessCheck> {
        let Some(PublicHost::Dns(name)) = &settings.host else {
            return None;
        };
        let addresses = tokio::time::timeout(
            Duration::from_secs(8),
            tokio::net::lookup_host((name.as_str(), PUBLIC_HTTPS_PORT)),
        )
        .await
        .ok()
        .and_then(Result::ok)
        .map(|addresses| addresses.map(|address| address.ip()).collect::<Vec<_>>())
        .unwrap_or_default();
        let internet = self.inner.runtime.lock().internet_address;
        Some(address_check(
            name,
            &addresses,
            internet,
            settings.mode == RemoteAccessMode::Proxy,
        ))
    }

    fn check_router(&self, settings: &RemoteAccessSettings) -> Option<RemoteAccessCheck> {
        let public = settings.public_port;
        let result = self.inner.runtime.lock().router.clone()?;
        Some(match result {
            Ok(()) => RemoteAccessCheck::passed(
                "router",
                ROUTER_TITLE,
                format!(
                    "Your router sends port {public} to this computer. VOLT set this up and keeps it open."
                ),
            ),
            Err(error) => RemoteAccessCheck::unsure(
                "router",
                ROUTER_TITLE,
                match error {
                    RouterError::NotFound => Advice::new(
                        "Your router didn't offer to open the port automatically.",
                        "Turn on UPnP in your router's settings, or add the port forward shown below yourself.",
                    ),
                    RouterError::Refused => Advice::new(
                        "Your router didn't allow VOLT to open the port.",
                        "Allow UPnP for this computer in your router's settings, or add the port forward shown below yourself.",
                    ),
                    RouterError::PortTaken => Advice::new(
                        format!("Your router already sends port {public} to another device."),
                        "Remove that port forward if you no longer need it. If the other device is a web server, choose \"I use a reverse proxy\" instead.",
                    ),
                    RouterError::Other(reason) => Advice::new(
                        "Your router couldn't open the port.",
                        "Add the port forward shown below yourself.",
                    )
                    .with_technical(reason),
                },
            ),
        })
    }

    fn check_certificate(&self, settings: &RemoteAccessSettings) -> Option<RemoteAccessCheck> {
        let automatic = settings.mode == RemoteAccessMode::Automatic;
        let host = settings.host.as_ref()?;
        let Some(certificate) = self.inner.certificates.current().filter(|c| c.covers(host)) else {
            // In automatic mode the outside check already explains why there is none.
            return (!automatic).then(|| {
                RemoteAccessCheck::failed(
                    "certificate",
                    CERTIFICATE_TITLE,
                    Advice::new(
                        format!("There is no usable certificate for {host}."),
                        "Check that both files still exist and belong to this address, then save again.",
                    ),
                )
            });
        };
        let expires = chrono::DateTime::from_timestamp_millis(certificate.not_after_ms)
            .map(|at| at.format("%-d %B %Y").to_string())
            .unwrap_or_default();
        Some(if !certificate.is_valid_at(now_ms()) {
            RemoteAccessCheck::failed(
                "certificate",
                CERTIFICATE_TITLE,
                Advice::new(
                    format!("The certificate ran out on {expires}."),
                    if automatic {
                        "VOLT renews it once the server can be reached from the internet again."
                    } else {
                        "Replace the files with a renewed certificate. VOLT picks up the change by itself."
                    },
                ),
            )
        } else if !automatic && certificate.needs_renewal_at(now_ms()) {
            RemoteAccessCheck::unsure(
                "certificate",
                CERTIFICATE_TITLE,
                Advice::new(
                    format!("The certificate runs out on {expires}."),
                    "Make sure whatever created it renews it before then. VOLT picks up the new files by itself.",
                ),
            )
        } else {
            RemoteAccessCheck::passed(
                "certificate",
                CERTIFICATE_TITLE,
                if automatic {
                    format!("Valid until {expires}. VOLT renews it before then.")
                } else {
                    format!("Valid until {expires}.")
                },
            )
        })
    }

    async fn check_outside(&self, settings: &RemoteAccessSettings) -> Option<RemoteAccessCheck> {
        let host = settings.host.as_ref()?;
        if settings.public_port == PUBLIC_HTTPS_PORT {
            self.set_activity(&format!("Checking that {host} reaches this computer"));
            return Some(match self.inner.acme.prove(host).await {
                Ok(()) => outside_passed(host),
                Err(advice) => outside_failed(advice),
            });
        }
        // Nobody outside will test another port for free, so try the way round
        // through the router. Many routers don't allow that, hence "unsure".
        self.set_activity(&format!(
            "Visiting {}",
            host.https_url(settings.public_port)
        ));
        Some(match self.visit(settings).await {
            Ok(_) => RemoteAccessCheck::passed(
                OUTSIDE,
                OUTSIDE_TITLE,
                format!("{} leads to this server.", host.https_url(settings.public_port)),
            ),
            Err(error) => RemoteAccessCheck::unsure(
                OUTSIDE,
                OUTSIDE_TITLE,
                Advice::new(
                    "VOLT can't tell from inside your home whether this port works.",
                    "Open the address on a phone with Wi-Fi turned off. This page shows when the visit arrives.",
                )
                .with_technical(error.to_string()),
            ),
        })
    }

    async fn check_proxy(&self, settings: &RemoteAccessSettings) -> Vec<RemoteAccessCheck> {
        let Some(url) = settings.url() else {
            return Vec::new();
        };
        self.set_activity(&format!("Visiting {url}"));
        let reply = match self.visit(settings).await {
            Ok(reply) => reply,
            Err(error) => {
                return vec![outside_failed(
                    match &error {
                        VisitError::Unreachable(_) => Advice::new(
                            format!("VOLT couldn't open {url}."),
                            "Check that the proxy is running, that its certificate is valid, and that the address points to it. Some routers don't let you visit your own address from home, so also try it on a phone with Wi-Fi turned off.",
                        ),
                        VisitError::SomethingElse(_) => Advice::new(
                            format!("{url} opens something other than this server."),
                            "In the proxy's settings, send this address to VOLT's usual port on this computer.",
                        ),
                    }
                    .with_technical(error.to_string()),
                )];
            }
        };
        let mut checks = vec![RemoteAccessCheck::passed(
            OUTSIDE,
            OUTSIDE_TITLE,
            format!("{url} opens this server with a trusted certificate."),
        )];
        checks.push(if reply.visitor_hidden {
            // VOLT trusts this computer and the home network more than the internet, and
            // the proxy is on one of them, so this one is a real risk.
            RemoteAccessCheck::failed(
                "proxy",
                PROXY_TITLE,
                Advice::new(
                    "Your proxy hides who is visiting, so VOLT treats strangers as if they were in your home.",
                    "Make the proxy send the X-Forwarded-For header with the visitor's address. Don't share the address until this is fixed.",
                ),
            )
        } else if !reply.https {
            RemoteAccessCheck::unsure(
                "proxy",
                PROXY_TITLE,
                Advice::new(
                    "Your proxy doesn't tell VOLT that visitors use HTTPS.",
                    "Make the proxy send the X-Forwarded-Proto header with the value https, so sign-ins are only ever sent securely.",
                ),
            )
        } else {
            RemoteAccessCheck::passed(
                "proxy",
                PROXY_TITLE,
                "Your proxy passes on who is visiting and that they use HTTPS.",
            )
        });
        checks.push(if self.live_updates_work(&url).await {
            RemoteAccessCheck::passed("live", LIVE_TITLE, "Live updates pass through your proxy.")
        } else {
            RemoteAccessCheck::failed(
                "live",
                LIVE_TITLE,
                Advice::new(
                    "Your proxy blocks the connection VOLT uses for live updates.",
                    "Turn on WebSocket support for this address in the proxy's settings.",
                ),
            )
        });
        checks
    }

    /// Opens the public address and confirms that this very server answered.
    async fn visit(&self, settings: &RemoteAccessSettings) -> Result<ProbeReply, VisitError> {
        let url = settings
            .url()
            .ok_or_else(|| VisitError::Unreachable("no address".into()))?;
        let probe = Probe {
            service: self,
            code: uuid::Uuid::new_v4().simple().to_string(),
        };
        self.inner.probes.lock().insert(probe.code.clone());
        let response = self
            .visitor()
            .map_err(|error| VisitError::Unreachable(error.to_string()))?
            .get(format!("{url}/api/volt/remote-check/{}", probe.code))
            .send()
            .await
            .map_err(|error| VisitError::Unreachable(root_cause(&error)))?;
        let status = response.status();
        if !status.is_success() {
            return Err(VisitError::SomethingElse(format!("HTTP {status}")));
        }
        response
            .json::<ProbeReply>()
            .await
            .map_err(|error| VisitError::SomethingElse(root_cause(&error)))
    }

    fn visitor(&self) -> reqwest::Result<reqwest::Client> {
        let mut builder = reqwest::Client::builder()
            .timeout(Duration::from_secs(12))
            .http1_only()
            .redirect(reqwest::redirect::Policy::none());
        for root in &self.inner.extra_roots {
            builder = builder.add_root_certificate(root.clone());
        }
        builder.build()
    }

    async fn live_updates_work(&self, url: &str) -> bool {
        let Ok(client) = self.visitor() else {
            return false;
        };
        client
            .get(format!("{url}/graphql"))
            .header("Connection", "Upgrade")
            .header("Upgrade", "websocket")
            .header("Sec-WebSocket-Version", "13")
            .header("Sec-WebSocket-Key", "dm9sdC1yZW1vdGUtdGVzdA==")
            .header("Sec-WebSocket-Protocol", "graphql-transport-ws")
            .send()
            .await
            .is_ok_and(|response| response.status() == reqwest::StatusCode::SWITCHING_PROTOCOLS)
    }
}

fn connection_check(
    router_address: Option<IpAddr>,
    internet_address: Option<IpAddr>,
    needs_internet_address: bool,
) -> Option<RemoteAccessCheck> {
    const TAILSCALE: &str = "Ask your internet provider for your own public IP address. If they can't give you one, use Tailscale, described at the bottom of this page.";
    if let Some(router) = router_address.filter(|ip| !is_public_ip(*ip)) {
        return Some(if is_provider_shared_ip(router) {
            RemoteAccessCheck::failed(
                "connection",
                CONNECTION_TITLE,
                Advice::new(
                    "Your internet provider shares one address between many homes, so nobody can connect in to yours.",
                    TAILSCALE,
                )
                .with_technical(format!("router address {router}")),
            )
        } else {
            RemoteAccessCheck::unsure(
                "connection",
                CONNECTION_TITLE,
                Advice::new(
                    "Your router is connected through a second router.",
                    "Add the port forward on both routers, or switch the first one to bridge mode.",
                )
                .with_technical(format!("router address {router}")),
            )
        });
    }
    match internet_address {
        Some(ip) => Some(RemoteAccessCheck::passed(
            "connection",
            CONNECTION_TITLE,
            format!("Your internet address is {ip}."),
        )),
        None if needs_internet_address => Some(RemoteAccessCheck::failed(
            "connection",
            CONNECTION_TITLE,
            Advice::new(
                "VOLT couldn't find your internet address.",
                "Check that this computer is online and test again, or enter a domain name instead.",
            ),
        )),
        None => None,
    }
}

fn address_check(
    name: &str,
    addresses: &[IpAddr],
    internet: Option<IpAddr>,
    through_proxy: bool,
) -> RemoteAccessCheck {
    let Some(first) = addresses.first() else {
        return RemoteAccessCheck::failed(
            "address",
            ADDRESS_TITLE,
            Advice::new(
                format!("{name} doesn't lead anywhere yet."),
                match internet {
                    Some(ip) => format!(
                        "Where you manage the domain, add an A record that points to {ip}. New records can take up to an hour to work."
                    ),
                    None => "Where you manage the domain, add an A record that points to your internet address.".to_string(),
                },
            ),
        );
    };
    match internet {
        // A proxy may live elsewhere, and home DNS may answer with a home address.
        Some(ip) if !through_proxy && !addresses.contains(&ip) && is_public_ip(*first) => {
            RemoteAccessCheck::unsure(
                "address",
                ADDRESS_TITLE,
                Advice::new(
                    format!("{name} points to {first}, but your internet address is {ip}."),
                    format!(
                        "Where you manage the domain, change its A record to {ip}. If your address changes often, use a dynamic DNS service that updates it for you."
                    ),
                ),
            )
        }
        _ => RemoteAccessCheck::passed(
            "address",
            ADDRESS_TITLE,
            format!("{name} points to {first}."),
        ),
    }
}

#[derive(Debug, thiserror::Error)]
enum VisitError {
    #[error("{0}")]
    Unreachable(String),
    #[error("{0}")]
    SomethingElse(String),
}

#[cfg(test)]
mod tests {
    use super::super::model::CheckStatus;
    use super::*;

    fn ip(value: &str) -> IpAddr {
        value.parse().unwrap()
    }

    #[test]
    fn shared_provider_addresses_fail_and_double_routers_warn() {
        let shared = connection_check(Some(ip("100.70.1.2")), Some(ip("9.9.9.9")), true).unwrap();
        assert_eq!(shared.status, CheckStatus::Failed);
        assert!(shared.fix.unwrap().contains("Tailscale"));
        let double = connection_check(Some(ip("192.168.0.2")), Some(ip("9.9.9.9")), true).unwrap();
        assert_eq!(double.status, CheckStatus::Unsure);
        let direct = connection_check(Some(ip("9.9.9.9")), Some(ip("9.9.9.9")), true).unwrap();
        assert_eq!(direct.status, CheckStatus::Passed);
        assert_eq!(connection_check(None, None, false), None);
        assert_eq!(
            connection_check(None, None, true).unwrap().status,
            CheckStatus::Failed
        );
    }

    #[test]
    fn address_advice_names_the_record_to_change() {
        let missing = address_check("tv.example.com", &[], Some(ip("9.9.9.9")), false);
        assert_eq!(missing.status, CheckStatus::Failed);
        assert!(missing.fix.unwrap().contains("9.9.9.9"));
        let stale = address_check(
            "tv.example.com",
            &[ip("8.8.8.8")],
            Some(ip("9.9.9.9")),
            false,
        );
        assert_eq!(stale.status, CheckStatus::Unsure);
        // A proxy elsewhere, and home DNS that answers with a home address, are fine.
        for (address, proxy) in [
            ("8.8.8.8", true),
            ("192.168.1.5", false),
            ("9.9.9.9", false),
        ] {
            let check = address_check("tv.example.com", &[ip(address)], Some(ip("9.9.9.9")), proxy);
            assert_eq!(check.status, CheckStatus::Passed, "{address}");
        }
    }
}
