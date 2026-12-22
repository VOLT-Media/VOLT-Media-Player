//! Opening the HTTPS port on the home router through UPnP, and asking the router
//! which internet address it has.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use igd_next::aio::Gateway;
use igd_next::aio::tokio::{Tokio, search_gateway};
use igd_next::{AddPortError, PortMappingProtocol, SearchOptions};

/// Longer than the maintenance interval, so the port stays open while VOLT runs and
/// closes by itself if the computer is switched off.
const LEASE_SECS: u32 = 3_600;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouterError {
    NotFound,
    Refused,
    PortTaken,
    Other(String),
}

pub struct Router {
    gateway: Gateway<Tokio>,
}

impl Router {
    pub async fn find() -> Result<Self, RouterError> {
        let mut options = SearchOptions::default();
        options.timeout = Some(Duration::from_secs(4));
        options.single_search_timeout = Some(Duration::from_secs(3));
        search_gateway(options)
            .await
            .map(|gateway| Self { gateway })
            .map_err(|_| RouterError::NotFound)
    }

    pub async fn internet_address(&self) -> Option<IpAddr> {
        self.gateway.get_external_ip().await.ok()
    }

    /// Sends the router's `public_port` to `local_port` on this computer.
    pub async fn open(&self, public_port: u16, local_port: u16) -> Result<(), RouterError> {
        let local = SocketAddr::new(
            local_address_towards(self.gateway.addr)
                .await
                .ok_or_else(|| RouterError::Other("no local address".into()))?,
            local_port,
        );
        let add = |lease| {
            self.gateway.add_port(
                PortMappingProtocol::TCP,
                public_port,
                local,
                lease,
                "VOLT secure access",
            )
        };
        let result = match add(LEASE_SECS).await {
            Err(AddPortError::OnlyPermanentLeasesSupported) => add(0).await,
            result => result,
        };
        result.map_err(|error| match error {
            AddPortError::ActionNotAuthorized => RouterError::Refused,
            AddPortError::PortInUse => RouterError::PortTaken,
            error => RouterError::Other(error.to_string()),
        })
    }

    pub async fn close(&self, public_port: u16) {
        let _ = self
            .gateway
            .remove_port(PortMappingProtocol::TCP, public_port)
            .await;
    }
}

/// The address this computer uses on the network that leads to `target`. Connecting a
/// UDP socket picks the route without sending anything.
pub async fn local_address_towards(target: SocketAddr) -> Option<IpAddr> {
    let socket = tokio::net::UdpSocket::bind("0.0.0.0:0").await.ok()?;
    socket.connect(target).await.ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_unspecified()).then_some(ip)
}
