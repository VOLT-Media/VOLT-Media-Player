//! Finding Chromecasts: mDNS, plus addresses the owner lists by hand.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, OnceLock};

use mdns_sd::{ServiceDaemon, ServiceEvent};
use parking_lot::RwLock;
use tracing::{info, warn};
use url::Url;

use super::CastDevice;

const SERVICE_TYPE: &str = "_googlecast._tcp.local.";
const DEFAULT_PORT: u16 = 8009;
/// `ca` bit for "has a screen". Speakers and speaker groups don't set it.
const CAPABILITY_VIDEO: u32 = 1;

#[derive(Debug, Clone, Default)]
pub struct CastSettings {
    pub disabled: bool,
    /// Devices mDNS can't reach: Docker bridge networks, other VLANs.
    pub devices: Vec<CastDevice>,
    /// Address the TV should load from when the server can't tell by itself.
    pub base_url: Option<Url>,
}

impl CastSettings {
    /// `VOLT_CAST_ENABLED=false` turns casting off. `VOLT_CAST_DEVICES` lists
    /// extra devices as `Living Room=192.168.1.20, 192.168.1.21:8009`.
    /// `VOLT_CAST_BASE_URL` is this server's address as the TV sees it.
    pub fn from_env() -> Self {
        let text = |name: &str| std::env::var(name).unwrap_or_default();
        let base_url = text("VOLT_CAST_BASE_URL");
        Self {
            disabled: matches!(
                text("VOLT_CAST_ENABLED").trim().to_ascii_lowercase().as_str(),
                "0" | "false" | "no" | "off"
            ),
            devices: parse_devices(&text("VOLT_CAST_DEVICES")),
            base_url: match base_url.trim() {
                "" => None,
                value => match Url::parse(value) {
                    Ok(url) if matches!(url.scheme(), "http" | "https") => Some(url),
                    _ => {
                        warn!(value, "VOLT_CAST_BASE_URL is not an http(s) address; ignoring it");
                        None
                    }
                },
            },
        }
    }
}

fn parse_devices(list: &str) -> Vec<CastDevice> {
    list.split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .filter_map(|entry| {
            let (name, address) = match entry.rsplit_once('=') {
                Some((name, address)) => (name.trim(), address.trim()),
                None => ("", entry),
            };
            let address = address.parse::<SocketAddr>().or_else(|_| {
                address
                    .parse::<IpAddr>()
                    .map(|ip| SocketAddr::new(ip, DEFAULT_PORT))
            });
            match address {
                Ok(address) => Some(CastDevice {
                    id: format!("manual-{address}"),
                    name: if name.is_empty() {
                        format!("Chromecast ({})", address.ip())
                    } else {
                        name.to_string()
                    },
                    model: "Chromecast".into(),
                    address,
                }),
                Err(_) => {
                    warn!(entry, "VOLT_CAST_DEVICES entry needs an IP address; ignoring it");
                    None
                }
            }
        })
        .collect()
}

/// Every Chromecast currently known. Listening starts on the first request, so a
/// server nobody casts from sends nothing on the network.
#[derive(Default)]
pub struct CastDirectory {
    settings: CastSettings,
    found: Arc<RwLock<BTreeMap<String, CastDevice>>>,
    daemon: OnceLock<Option<ServiceDaemon>>,
}

impl CastDirectory {
    pub fn new(settings: CastSettings) -> Self {
        Self {
            settings,
            ..Self::default()
        }
    }

    pub fn settings(&self) -> &CastSettings {
        &self.settings
    }

    /// Must run inside a Tokio runtime. The first call returns only the manual
    /// devices; answers from the network arrive within a second or two and call
    /// `on_change`.
    pub fn listen(&self, on_change: impl Fn() + Send + 'static) {
        if self.settings.disabled {
            return;
        }
        self.daemon.get_or_init(|| {
            let browsing = ServiceDaemon::new()
                .and_then(|daemon| daemon.browse(SERVICE_TYPE).map(|events| (daemon, events)));
            let (daemon, events) = match browsing {
                Ok(started) => started,
                Err(error) => {
                    warn!(%error, "can't look for Chromecasts on this network");
                    return None;
                }
            };
            let found = self.found.clone();
            tokio::spawn(async move {
                while let Ok(event) = events.recv_async().await {
                    match event {
                        ServiceEvent::ServiceResolved(service) => {
                            let Some(device) = resolved_device(
                                &|key| service.get_property_val_str(key).map(str::to_string),
                                service.get_addresses_v4().into_iter(),
                                service.get_port(),
                            ) else {
                                continue;
                            };
                            let previous = found
                                .write()
                                .insert(service.get_fullname().to_string(), device.clone());
                            if previous.as_ref() != Some(&device) {
                                info!(name = device.name, model = device.model, "found Chromecast");
                                on_change();
                            }
                        }
                        ServiceEvent::ServiceRemoved(_, fullname) => {
                            if found.write().remove(&fullname).is_some() {
                                on_change();
                            }
                        }
                        _ => {}
                    }
                }
            });
            Some(daemon)
        });
    }

    pub fn devices(&self) -> Vec<CastDevice> {
        if self.settings.disabled {
            return Vec::new();
        }
        let found = self.found.read();
        let mut devices = found.values().cloned().collect::<Vec<_>>();
        for manual in &self.settings.devices {
            if !devices.iter().any(|device| device.address == manual.address) {
                devices.push(manual.clone());
            }
        }
        devices.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        devices.dedup_by(|a, b| a.id == b.id);
        devices
    }

    pub fn device(&self, id: &str) -> Option<CastDevice> {
        self.devices().into_iter().find(|device| device.id == id)
    }
}

fn resolved_device(
    property: &dyn Fn(&str) -> Option<String>,
    addresses: impl Iterator<Item = Ipv4Addr>,
    port: u16,
) -> Option<CastDevice> {
    let has_screen = property("ca")
        .and_then(|value| value.trim().parse::<u32>().ok())
        .is_none_or(|capabilities| capabilities & CAPABILITY_VIDEO != 0);
    // Anything on the network can answer mDNS. Only ever connect inside it.
    let address = addresses
        .filter(|ip| ip.is_private() || ip.is_link_local())
        .min()?;
    let id = property("id").filter(|id| !id.trim().is_empty())?;
    has_screen.then(|| CastDevice {
        name: property("fn")
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| "Chromecast".into()),
        model: property("md").unwrap_or_default(),
        address: SocketAddr::new(address.into(), port),
        id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_devices_accept_names_and_ports() {
        let devices = parse_devices("Living Room = 192.168.1.20, 10.0.0.4:9000, nonsense,");
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].name, "Living Room");
        assert_eq!(devices[0].address, "192.168.1.20:8009".parse().unwrap());
        assert_eq!(devices[1].name, "Chromecast (10.0.0.4)");
        assert_eq!(devices[1].address.port(), 9000);
    }

    fn resolve(capabilities: &str, address: Ipv4Addr) -> Option<CastDevice> {
        let capabilities = capabilities.to_string();
        resolved_device(
            &move |key| match key {
                "id" => Some("abc".into()),
                "fn" => Some("Bedroom TV".into()),
                "md" => Some("Chromecast Ultra".into()),
                "ca" => Some(capabilities.clone()),
                _ => None,
            },
            [address].into_iter(),
            8009,
        )
    }

    #[test]
    fn speakers_and_outside_addresses_are_ignored() {
        let home = Ipv4Addr::new(192, 168, 1, 9);
        assert_eq!(resolve("4101", home).unwrap().name, "Bedroom TV");
        assert_eq!(resolve("4100", home), None);
        assert_eq!(resolve("4101", Ipv4Addr::new(8, 8, 8, 8)), None);
    }

    #[test]
    fn turning_casting_off_hides_every_device() {
        let directory = CastDirectory::new(CastSettings {
            disabled: true,
            devices: parse_devices("10.0.0.4"),
            base_url: None,
        });
        assert!(directory.devices().is_empty());
    }
}
