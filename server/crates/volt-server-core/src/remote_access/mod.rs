//! Secure access from outside the home: which address people use, the certificate
//! that protects it, and tests that say what to fix when it doesn't work.

pub mod acme;
pub mod address;
pub mod certificate;
mod checks;
pub use checks::ProbeReply;
pub mod model;
mod router;

use std::collections::HashSet;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, anyhow, bail};
use parking_lot::Mutex;
use tokio::sync::watch;
use tokio::task::{AbortHandle, JoinHandle};
use tracing::{info, warn};

use self::acme::AcmeClient;
use self::address::{PublicHost, is_provider_shared_ip, is_public_ip, parse_private_address};
use self::certificate::{Certificate, CertificateStore, write_private};
use self::model::{
    Advice, CheckStatus, DEFAULT_HTTPS_PORT, PUBLIC_HTTPS_PORT, RemoteAccessCheck,
    RemoteAccessMode, RemoteAccessRequest, RemoteAccessSettings, RemoteAccessState,
    RemoteAccessStatus,
};
use self::router::{Router, RouterError, local_address_towards};
use crate::config::AppConfig;

/// Shorter than the router lease, so an open port never lapses while VOLT runs.
const MAINTENANCE_INTERVAL: Duration = Duration::from_secs(20 * 60);
const FIRST_MAINTENANCE_DELAY: Duration = Duration::from_secs(10);
const LISTENER_START_WAIT: Duration = Duration::from_secs(5);
const FIRST_RETRY_MS: i64 = 60 * 60 * 1_000;
const LONGEST_RETRY_MS: i64 = 12 * FIRST_RETRY_MS;
/// Returns the caller's own address and nothing else.
const ADDRESS_LOOKUP_URL: &str = "https://1.1.1.1/cdn-cgi/trace";

/// Whether the HTTPS port is open, reported by the web server that owns it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ListenerState {
    #[default]
    Closed,
    Open(u16),
    Failed(u16, String),
}

#[derive(Debug, Clone)]
pub struct RemoteAccessService {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    directory: PathBuf,
    acme: AcmeClient,
    extra_roots: Vec<reqwest::Certificate>,
    certificates: Arc<CertificateStore>,
    settings: Mutex<RemoteAccessSettings>,
    runtime: Mutex<RuntimeState>,
    wanted_port: watch::Sender<Option<u16>>,
    listener: watch::Sender<ListenerState>,
    /// One-time codes a running test expects to receive back through the public address.
    probes: Mutex<HashSet<String>>,
    /// Where the ordinary HTTP port listens.
    http_address: Mutex<SocketAddr>,
}

#[derive(Debug, Default)]
struct RuntimeState {
    task: Option<(u64, AbortHandle)>,
    next_task: u64,
    activity: Option<String>,
    checks: Vec<RemoteAccessCheck>,
    tested_at_ms: Option<i64>,
    router: Option<std::result::Result<(), RouterError>>,
    router_address: Option<IpAddr>,
    internet_address: Option<IpAddr>,
    local_address: Option<IpAddr>,
    last_outside_visit_at_ms: Option<i64>,
    retry_at_ms: i64,
    retry_delay_ms: i64,
    own_certificate_version: Option<(SystemTime, SystemTime)>,
}

impl RemoteAccessService {
    pub fn new(config: &AppConfig) -> Self {
        let directory = config
            .database_path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .join("remote-access");
        let settings = load_settings(&directory);
        let certificates = Arc::new(CertificateStore::default());
        let (live, test) = AcmeClient::default_directories();
        let extra_roots = config
            .remote_access_root_certificate_path
            .as_deref()
            .map(read_roots)
            .unwrap_or_default();
        let acme = AcmeClient {
            extra_roots: extra_roots.clone(),
            live_directory: config.acme_directory_url.clone().unwrap_or(live),
            test_directory: config.acme_test_directory_url.clone().unwrap_or(test),
            account_dir: directory.clone(),
            certificates: certificates.clone(),
        };
        let service = Self {
            inner: Arc::new(Inner {
                directory,
                acme,
                extra_roots,
                certificates,
                wanted_port: watch::Sender::new(None),
                listener: watch::Sender::new(ListenerState::Closed),
                settings: Mutex::new(settings.clone()),
                runtime: Mutex::default(),
                probes: Mutex::default(),
                http_address: Mutex::new(config.listen_addr),
            }),
        };
        service.load_certificate(&settings);
        service.want_port(&settings);
        service
    }

    pub fn certificates(&self) -> Arc<CertificateStore> {
        self.inner.certificates.clone()
    }

    /// The port the web server should serve HTTPS on, or `None` for no HTTPS.
    pub fn wanted_port(&self) -> watch::Receiver<Option<u16>> {
        self.inner.wanted_port.subscribe()
    }

    /// Tells the service where HTTP really listens, which the command line can change.
    pub fn set_http_address(&self, address: SocketAddr) {
        *self.inner.http_address.lock() = address;
    }

    fn http_address(&self) -> SocketAddr {
        *self.inner.http_address.lock()
    }

    fn private_url(&self, settings: &RemoteAccessSettings) -> Option<String> {
        let port = self.http_address().port();
        settings
            .private_address
            .clone()
            .or_else(|| tailscale_address().map(|ip| ip.to_string()))
            .map(|host| format!("http://{host}:{port}"))
    }

    pub fn report_listener(&self, state: ListenerState) {
        self.inner.listener.send_replace(state);
    }

    pub fn status(&self) -> RemoteAccessStatus {
        let settings = self.settings();
        let certificate = self.inner.certificates.current();
        let listener = self.inner.listener.borrow().clone();
        let runtime = self.inner.runtime.lock();
        let failed = runtime
            .checks
            .iter()
            .any(|check| check.status == CheckStatus::Failed);
        let private = settings.mode == RemoteAccessMode::PrivateNetwork;
        let confirmed = runtime.last_outside_visit_at_ms.is_some()
            || runtime
                .checks
                .iter()
                .any(|check| check.id == checks::OUTSIDE && check.status == CheckStatus::Passed);
        let protected = !settings.serves_https()
            || (matches!(listener, ListenerState::Open(_))
                && settings.host.as_ref().is_some_and(|host| {
                    certificate.as_ref().is_some_and(|certificate| {
                        certificate.covers(host) && certificate.is_valid_at(now_ms())
                    })
                }));
        let state = match settings.mode {
            _ if runtime.activity.is_some() => RemoteAccessState::Working,
            RemoteAccessMode::Off => RemoteAccessState::Off,
            _ if failed || !protected => RemoteAccessState::NeedsAttention,
            // Holding a current certificate from the automatic check is itself proof.
            RemoteAccessMode::Automatic => RemoteAccessState::Ready,
            _ if confirmed => RemoteAccessState::Ready,
            _ => RemoteAccessState::Untested,
        };
        RemoteAccessStatus {
            state,
            mode: settings.mode,
            url: if private {
                self.private_url(&settings)
            } else {
                settings.url()
            },
            activity: runtime.activity.clone(),
            address: if private {
                settings.private_address.clone()
            } else {
                settings
                    .host
                    .as_ref()
                    .filter(|_| !settings.follow_internet_address)
                    .map(PublicHost::to_string)
            },
            follows_internet_address: settings.follow_internet_address,
            internet_address: runtime.internet_address.map(|ip| ip.to_string()),
            local_address: runtime.local_address.map(|ip| ip.to_string()),
            local_port: settings.local_port,
            public_port: settings.public_port,
            open_router_port: settings.open_router_port,
            router_port_open: matches!(runtime.router, Some(Ok(()))),
            certificate_path: settings.certificate_path,
            key_path: settings.key_path,
            certificate_expires_at_ms: certificate
                .filter(|_| {
                    matches!(
                        settings.mode,
                        RemoteAccessMode::Automatic | RemoteAccessMode::OwnCertificate
                    )
                })
                .map(|certificate| certificate.not_after_ms),
            checks: runtime.checks.clone(),
            tested_at_ms: runtime.tested_at_ms,
            last_outside_visit_at_ms: runtime.last_outside_visit_at_ms,
        }
    }

    /// Saves the owner's choice and starts setting it up in the background.
    pub fn configure(&self, request: RemoteAccessRequest) -> Result<()> {
        let previous = self.settings();
        let http_port = self.http_address().port();
        let settings = settings_from_request(&request, &previous, http_port)?;
        if settings.mode == RemoteAccessMode::OwnCertificate {
            let certificate = read_own_certificate(&settings)?;
            let host = settings.host.as_ref().context("Enter a web address.")?;
            if !certificate.covers(host) {
                bail!("This certificate is for a different address than {host}.");
            }
            if !certificate.is_valid_at(now_ms()) {
                bail!("This certificate has expired or isn't valid yet.");
            }
        }
        self.save(&settings)?;
        self.stop_task();
        {
            let mut runtime = self.inner.runtime.lock();
            *runtime = RuntimeState {
                next_task: runtime.next_task,
                internet_address: runtime.internet_address,
                local_address: runtime.local_address,
                ..RuntimeState::default()
            };
        }
        self.load_certificate(&settings);
        self.want_port(&settings);

        let closes_previous_port = previous.serves_https()
            && previous.open_router_port
            && (!settings.serves_https()
                || !settings.open_router_port
                || settings.public_port != previous.public_port);
        if settings.mode == RemoteAccessMode::Off {
            if closes_previous_port {
                tokio::spawn(async move {
                    if let Ok(router) = Router::find().await {
                        router.close(previous.public_port).await;
                    }
                });
            }
            return Ok(());
        }
        let service = self.clone();
        self.start_task("Starting", async move {
            if closes_previous_port && let Ok(router) = Router::find().await {
                router.close(previous.public_port).await;
            }
            service.set_up().await;
        });
        Ok(())
    }

    /// Tests the current setup in the background.
    pub fn test(&self) -> Result<()> {
        let settings = self.settings();
        if settings.mode == RemoteAccessMode::Off {
            bail!("Turn on remote access first.");
        }
        if self.inner.runtime.lock().activity.is_some() {
            bail!("VOLT is still working on the last request.");
        }
        let service = self.clone();
        self.start_task("Testing", async move {
            // Without a usable certificate there is nothing to test yet, so try the
            // whole setup again instead.
            let lacks_certificate =
                settings.mode == RemoteAccessMode::Automatic && !service.has_current_certificate();
            if lacks_certificate || settings.mode == RemoteAccessMode::PrivateNetwork {
                service.set_up().await;
            } else {
                service.prepare_network().await;
                service.run_checks(None).await;
            }
        });
        Ok(())
    }

    /// Notes that someone reached VOLT from `address`, if that proves the current setup
    /// works. Addresses inside the home, or the home's own internet address, prove
    /// nothing about the outside.
    pub fn note_visit(&self, address: IpAddr, https: bool) {
        const NOTED_EVERY_MS: i64 = 30 * 1_000;
        let noted_at = self.inner.runtime.lock().last_outside_visit_at_ms;
        if noted_at.is_some_and(|at| now_ms() - at < NOTED_EVERY_MS) {
            return;
        }
        let address = address.to_canonical();
        let counts = match self.inner.settings.lock().mode {
            RemoteAccessMode::Off => false,
            RemoteAccessMode::PrivateNetwork => {
                is_provider_shared_ip(address) && tailscale_address() != Some(address)
            }
            _ => https && is_public_ip(address),
        };
        if !counts {
            return;
        }
        let mut runtime = self.inner.runtime.lock();
        if runtime.internet_address != Some(address) {
            runtime.last_outside_visit_at_ms = Some(now_ms());
        }
    }

    /// Whether `code` belongs to a test that is running now.
    pub fn expects_probe(&self, code: &str) -> bool {
        self.inner.probes.lock().contains(code)
    }

    /// Keeps the certificate, the router port and a followed address current.
    pub fn spawn_maintenance(&self, mut shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        let service = self.clone();
        tokio::spawn(async move {
            let mut delay = FIRST_MAINTENANCE_DELAY;
            loop {
                tokio::select! {
                    _ = shutdown.changed() => break,
                    _ = tokio::time::sleep(delay) => {}
                }
                delay = MAINTENANCE_INTERVAL;
                tokio::select! {
                    _ = shutdown.changed() => break,
                    _ = service.maintain() => {}
                }
            }
            service.stop_task();
        })
    }

    async fn maintain(&self) {
        let settings = self.settings();
        if !settings.serves_https() || self.inner.runtime.lock().activity.is_some() {
            return;
        }
        if settings.mode == RemoteAccessMode::OwnCertificate {
            self.reload_own_certificate(&settings);
            self.prepare_network().await;
            return;
        }
        self.prepare_network().await;
        // The owner may have changed something while the network calls were running.
        if self.settings() != settings || self.inner.runtime.lock().activity.is_some() {
            return;
        }
        let moved = settings.follow_internet_address && {
            let runtime = self.inner.runtime.lock();
            runtime
                .internet_address
                .is_some_and(|ip| settings.host != Some(PublicHost::Ip(ip)))
        };
        let due = moved || !self.has_current_certificate() || self.certificate_needs_renewal();
        if !due || (!moved && now_ms() < self.inner.runtime.lock().retry_at_ms) {
            return;
        }
        info!("renewing the remote access certificate");
        let service = self.clone();
        self.start_task("Renewing the certificate", async move {
            service.set_up().await;
        });
    }

    async fn set_up(&self) {
        let settings = self.settings();
        if settings.serves_https() && !self.wait_for_listener(settings.local_port).await {
            self.run_checks(None).await;
            return;
        }
        if settings.mode != RemoteAccessMode::PrivateNetwork {
            self.prepare_network().await;
        }
        if settings.mode != RemoteAccessMode::Automatic {
            self.run_checks(None).await;
            return;
        }

        let host = if settings.follow_internet_address {
            let found = self.inner.runtime.lock().internet_address;
            let Some(ip) = found else {
                self.postpone_retry();
                self.run_checks(None).await;
                return;
            };
            let host = PublicHost::Ip(ip);
            if settings.host.as_ref() != Some(&host) {
                let updated = RemoteAccessSettings {
                    host: Some(host.clone()),
                    ..settings.clone()
                };
                if let Err(error) = self.save(&updated) {
                    warn!(%error, "failed to save the new internet address");
                }
            }
            host
        } else if let Some(host) = settings.host.clone() {
            host
        } else {
            return;
        };

        if self.has_current_certificate() && !self.certificate_needs_renewal() {
            self.run_checks(None).await;
            return;
        }
        let result = self.obtain_certificate(&host).await;
        let outside = match result {
            Ok(()) => {
                let mut runtime = self.inner.runtime.lock();
                runtime.retry_at_ms = 0;
                runtime.retry_delay_ms = 0;
                drop(runtime);
                checks::outside_passed(&host)
            }
            Err(advice) => {
                warn!(problem = %advice.problem, technical = ?advice.technical, "could not obtain a certificate");
                self.postpone_retry();
                checks::outside_failed(advice)
            }
        };
        self.run_checks(Some(outside)).await;
    }

    async fn obtain_certificate(&self, host: &PublicHost) -> std::result::Result<(), Advice> {
        // Real certificates have strict limits on failed attempts, so prove that the
        // address works against the test service first.
        self.set_activity(&format!("Checking that {host} reaches this computer"));
        self.inner.acme.prove(host).await?;
        self.set_activity("Getting a certificate");
        let pem = self.inner.acme.issue(host).await?;
        let certificate = Certificate::from_pem(pem.as_bytes(), pem.as_bytes())
            .and_then(|certificate| {
                write_private(&self.automatic_certificate_path(), pem.as_bytes())?;
                Ok(certificate)
            })
            .map_err(|error| {
                Advice::new(
                    "VOLT couldn't save the new certificate.",
                    "Check that the disk isn't full and that VOLT can write to its data folder, then try again.",
                )
                .with_technical(error.to_string())
            })?;
        self.inner.certificates.set_current(Some(certificate));
        info!(%host, "remote access certificate is ready");
        Ok(())
    }

    /// Finds the home's internet address and opens the router port if asked to.
    async fn prepare_network(&self) {
        let settings = self.settings();
        self.set_activity_if_running("Looking at your network");
        let router = Router::find().await.ok();
        let router_address = match &router {
            Some(router) => router.internet_address().await,
            None => None,
        };
        let opened = if settings.serves_https() && settings.open_router_port {
            Some(match &router {
                Some(router) => router.open(settings.public_port, settings.local_port).await,
                None => Err(RouterError::NotFound),
            })
        } else {
            None
        };
        // Asked only while remote access is on. A router behind a shared address
        // reports one that isn't reachable, so the lookup is still needed then.
        let internet_address = match router_address.filter(|ip| is_public_ip(*ip)) {
            Some(ip) => Some(ip),
            None => look_up_internet_address().await,
        };
        let local_address =
            local_address_towards(SocketAddr::from(([1, 1, 1, 1], PUBLIC_HTTPS_PORT))).await;
        let mut runtime = self.inner.runtime.lock();
        runtime.router = opened;
        runtime.router_address = router_address;
        if internet_address.is_some() {
            runtime.internet_address = internet_address;
        }
        runtime.local_address = local_address;
    }

    async fn wait_for_listener(&self, port: u16) -> bool {
        self.set_activity("Opening the secure port");
        let mut listener = self.inner.listener.subscribe();
        let settled = listener.wait_for(|state| {
            matches!(state, ListenerState::Open(open) | ListenerState::Failed(open, _) if *open == port)
        });
        matches!(
            tokio::time::timeout(LISTENER_START_WAIT, settled).await,
            Ok(Ok(state)) if matches!(*state, ListenerState::Open(_))
        )
    }

    fn settings(&self) -> RemoteAccessSettings {
        self.inner.settings.lock().clone()
    }

    fn save(&self, settings: &RemoteAccessSettings) -> Result<()> {
        let path = self.inner.directory.join("settings.json");
        write_private(&path, &serde_json::to_vec_pretty(settings)?)
            .context("VOLT couldn't save the settings in its data folder.")?;
        *self.inner.settings.lock() = settings.clone();
        Ok(())
    }

    fn want_port(&self, settings: &RemoteAccessSettings) {
        let port = settings.serves_https().then_some(settings.local_port);
        self.inner.wanted_port.send_if_modified(|wanted| {
            let changed = *wanted != port;
            *wanted = port;
            changed
        });
    }

    fn automatic_certificate_path(&self) -> PathBuf {
        self.inner.directory.join("certificate.pem")
    }

    fn load_certificate(&self, settings: &RemoteAccessSettings) {
        self.inner.certificates.set_current(None);
        match settings.mode {
            RemoteAccessMode::Automatic => {
                let certificate = std::fs::read(self.automatic_certificate_path())
                    .ok()
                    .and_then(|pem| Certificate::from_pem(&pem, &pem).ok());
                self.inner.certificates.set_current(certificate);
            }
            RemoteAccessMode::OwnCertificate => self.reload_own_certificate(settings),
            RemoteAccessMode::Off | RemoteAccessMode::PrivateNetwork | RemoteAccessMode::Proxy => {}
        }
    }

    /// Picks up renewed files. A half-written or broken replacement keeps the old
    /// certificate in use.
    fn reload_own_certificate(&self, settings: &RemoteAccessSettings) {
        let version = own_certificate_version(settings);
        if version.is_some() && self.inner.runtime.lock().own_certificate_version == version {
            return;
        }
        match read_own_certificate(settings) {
            Ok(certificate) => {
                self.inner.certificates.set_current(Some(certificate));
                self.inner.runtime.lock().own_certificate_version = version;
            }
            Err(error) => warn!(%error, "could not load the remote access certificate files"),
        }
    }

    fn has_current_certificate(&self) -> bool {
        let settings = self.settings();
        self.inner
            .certificates
            .current()
            .is_some_and(|certificate| {
                certificate.is_valid_at(now_ms())
                    && settings
                        .host
                        .as_ref()
                        .is_some_and(|host| certificate.covers(host))
            })
    }

    fn certificate_needs_renewal(&self) -> bool {
        self.inner
            .certificates
            .current()
            .is_some_and(|certificate| certificate.needs_renewal_at(now_ms()))
    }

    fn postpone_retry(&self) {
        let mut runtime = self.inner.runtime.lock();
        runtime.retry_delay_ms =
            (runtime.retry_delay_ms * 2).clamp(FIRST_RETRY_MS, LONGEST_RETRY_MS);
        runtime.retry_at_ms = now_ms() + runtime.retry_delay_ms;
    }

    fn start_task(&self, activity: &str, work: impl Future<Output = ()> + Send + 'static) {
        self.stop_task();
        let mut runtime = self.inner.runtime.lock();
        runtime.next_task += 1;
        let id = runtime.next_task;
        runtime.activity = Some(activity.to_string());
        let inner = self.inner.clone();
        let task = tokio::spawn(async move {
            work.await;
            let mut runtime = inner.runtime.lock();
            if runtime
                .task
                .as_ref()
                .is_some_and(|(current, _)| *current == id)
            {
                runtime.task = None;
                runtime.activity = None;
            }
        });
        // The lock is still held, so the task can't finish before it is recorded.
        runtime.task = Some((id, task.abort_handle()));
    }

    fn stop_task(&self) {
        let mut runtime = self.inner.runtime.lock();
        if let Some((_, task)) = runtime.task.take() {
            task.abort();
        }
        runtime.activity = None;
    }

    fn set_activity(&self, activity: &str) {
        self.inner.runtime.lock().activity = Some(activity.to_string());
    }

    fn set_activity_if_running(&self, activity: &str) {
        let mut runtime = self.inner.runtime.lock();
        if runtime.activity.is_some() {
            runtime.activity = Some(activity.to_string());
        }
    }
}

fn load_settings(directory: &Path) -> RemoteAccessSettings {
    match std::fs::read(directory.join("settings.json")) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
            warn!(%error, "remote access settings are unreadable; remote access stays off");
            RemoteAccessSettings::default()
        }),
        Err(_) => RemoteAccessSettings::default(),
    }
}

fn settings_from_request(
    request: &RemoteAccessRequest,
    previous: &RemoteAccessSettings,
    http_port: u16,
) -> Result<RemoteAccessSettings> {
    if request.mode == RemoteAccessMode::Off {
        // Keep the details so turning it on again doesn't start from nothing.
        return Ok(RemoteAccessSettings {
            mode: RemoteAccessMode::Off,
            ..previous.clone()
        });
    }
    let address = request
        .address
        .as_deref()
        .map(str::trim)
        .filter(|address| !address.is_empty());
    if request.mode == RemoteAccessMode::PrivateNetwork {
        return Ok(RemoteAccessSettings {
            mode: request.mode,
            private_address: address
                .map(parse_private_address)
                .transpose()
                .map_err(|message| anyhow!(message))?,
            ..previous.clone()
        });
    }
    let host = address
        .map(PublicHost::parse)
        .transpose()
        .map_err(|message| anyhow!(message))?;
    let follow = request.mode == RemoteAccessMode::Automatic && host.is_none();
    if host.is_none() && !follow {
        bail!("Enter the web address people use, such as media.example.com.");
    }
    let local_port = request.local_port.unwrap_or(DEFAULT_HTTPS_PORT);
    if local_port == 0 || local_port == http_port {
        bail!("Choose a port other than {local_port} for secure access on this computer.");
    }
    let public_port = match request.mode {
        // Certificate authorities only validate on this port.
        RemoteAccessMode::Automatic => PUBLIC_HTTPS_PORT,
        _ => request.public_port.unwrap_or(PUBLIC_HTTPS_PORT),
    };
    if public_port == 0 {
        bail!("Enter a port between 1 and 65535.");
    }
    let path = |value: &Option<String>| {
        value
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    Ok(RemoteAccessSettings {
        mode: request.mode,
        // Keep a followed address that is already known so its certificate is reused.
        host: host.or_else(|| {
            previous
                .host
                .clone()
                .filter(|_| previous.follow_internet_address)
        }),
        private_address: previous.private_address.clone(),
        follow_internet_address: follow,
        local_port,
        public_port,
        open_router_port: request.open_router_port,
        certificate_path: path(&request.certificate_path),
        key_path: path(&request.key_path),
    })
}

fn read_roots(path: &Path) -> Vec<reqwest::Certificate> {
    std::fs::read(path)
        .map_err(anyhow::Error::from)
        .and_then(|pem| Ok(reqwest::Certificate::from_pem_bundle(&pem)?))
        .unwrap_or_else(|error| {
            warn!(%error, path = %path.display(), "could not read the extra root certificates");
            Vec::new()
        })
}

fn read_own_certificate(settings: &RemoteAccessSettings) -> Result<Certificate> {
    let read = |path: &Option<String>, what: &str| {
        let path = path
            .as_deref()
            .with_context(|| format!("Enter where the {what} file is on the server."))?;
        // PEM files are small; a mistyped path shouldn't load a film into memory.
        let too_large = std::fs::metadata(path)
            .with_context(|| {
                format!(
                    "VOLT can't open the {what} file. Check the path and that VOLT may read it."
                )
            })?
            .len()
            > 1024 * 1024;
        if too_large {
            bail!("The {what} file is too large to be one.");
        }
        std::fs::read(path).with_context(|| {
            format!("VOLT can't open the {what} file. Check the path and that VOLT may read it.")
        })
    };
    let chain = read(&settings.certificate_path, "certificate")?;
    let key = read(&settings.key_path, "private key")?;
    Certificate::from_pem(&chain, &key)
}

fn own_certificate_version(settings: &RemoteAccessSettings) -> Option<(SystemTime, SystemTime)> {
    let modified = |path: &Option<String>| {
        std::fs::metadata(path.as_deref()?)
            .and_then(|metadata| metadata.modified())
            .ok()
    };
    Some((
        modified(&settings.certificate_path)?,
        modified(&settings.key_path)?,
    ))
}

/// This computer's Tailscale address. Tailscale numbers its devices from the range that
/// no home network uses.
fn tailscale_address() -> Option<IpAddr> {
    let networks = sysinfo::Networks::new_with_refreshed_list();
    networks
        .values()
        .flat_map(|network| network.ip_networks())
        .map(|network| network.addr)
        .find(|ip| is_provider_shared_ip(*ip))
}

async fn look_up_internet_address() -> Option<IpAddr> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .build()
        .ok()?;
    let body = client
        .get(ADDRESS_LOOKUP_URL)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .text()
        .await
        .ok()?;
    body.lines()
        .find_map(|line| line.strip_prefix("ip="))
        .and_then(|ip| ip.trim().parse::<IpAddr>().ok())
        .filter(|ip| is_public_ip(*ip))
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(root: &Path) -> RemoteAccessService {
        RemoteAccessService::new(&AppConfig {
            database_path: root.join("volt.sqlite3"),
            ..AppConfig::default()
        })
    }

    fn request(mode: RemoteAccessMode, address: &str) -> RemoteAccessRequest {
        RemoteAccessRequest {
            mode,
            address: Some(address.into()),
            ..RemoteAccessRequest::default()
        }
    }

    #[test]
    fn automatic_setup_always_uses_the_validated_port() {
        let previous = RemoteAccessSettings::default();
        let mut wanted = request(RemoteAccessMode::Automatic, "");
        wanted.public_port = Some(8443);
        let settings = settings_from_request(&wanted, &previous, 7070).unwrap();
        assert_eq!(settings.public_port, 443);
        assert!(settings.follow_internet_address);

        wanted.local_port = Some(7070);
        assert!(settings_from_request(&wanted, &previous, 7070).is_err());
        for mode in [RemoteAccessMode::Proxy, RemoteAccessMode::OwnCertificate] {
            assert!(settings_from_request(&request(mode, ""), &previous, 7070).is_err());
        }
    }

    #[tokio::test]
    async fn own_certificate_must_match_the_address_and_survives_a_restart() {
        let root = tempfile::tempdir().unwrap();
        let (chain, key) = certificate::tests::self_signed(&["media.example.com"]);
        let chain_path = root.path().join("chain.pem");
        let key_path = root.path().join("key.pem");
        std::fs::write(&chain_path, chain).unwrap();
        std::fs::write(&key_path, key).unwrap();
        let mut wanted = request(RemoteAccessMode::OwnCertificate, "other.example.com");
        wanted.certificate_path = Some(chain_path.display().to_string());
        wanted.key_path = Some(key_path.display().to_string());

        let first = service(root.path());
        let error = first.configure(wanted.clone()).unwrap_err();
        assert!(error.to_string().contains("different address"));
        assert_eq!(first.status().mode, RemoteAccessMode::Off);

        wanted.address = Some("media.example.com".into());
        first.configure(wanted).unwrap();
        first.stop_task();
        let second = service(root.path());
        assert_eq!(*second.wanted_port().borrow(), Some(DEFAULT_HTTPS_PORT));
        assert!(second.certificates().current().is_some());
        assert_eq!(
            second.status().url.as_deref(),
            Some("https://media.example.com")
        );

        second
            .configure(request(RemoteAccessMode::Off, ""))
            .unwrap();
        assert_eq!(*second.wanted_port().borrow(), None);
        assert_eq!(second.status().state, RemoteAccessState::Off);
        assert_eq!(second.status().url, None);
    }

    #[test]
    fn only_strangers_count_as_visits_from_outside() {
        let root = tempfile::tempdir().unwrap();
        let service = service(root.path());
        service.inner.settings.lock().mode = RemoteAccessMode::Proxy;
        service.inner.runtime.lock().internet_address = Some("8.8.4.4".parse().unwrap());
        for home in ["192.168.1.9", "127.0.0.1", "8.8.4.4", "::ffff:8.8.4.4"] {
            service.note_visit(home.parse().unwrap(), true);
            assert_eq!(service.status().last_outside_visit_at_ms, None, "{home}");
        }
        service.note_visit("9.9.9.9".parse().unwrap(), false);
        assert_eq!(service.status().last_outside_visit_at_ms, None);
        service.note_visit("9.9.9.9".parse().unwrap(), true);
        assert!(service.status().last_outside_visit_at_ms.is_some());
    }

    #[test]
    fn a_private_network_opens_nothing_to_the_internet() {
        let root = tempfile::tempdir().unwrap();
        let previous = RemoteAccessSettings::default();
        let wanted = request(RemoteAccessMode::PrivateNetwork, "100.101.102.103");
        let service = service(root.path());
        let settings = settings_from_request(&wanted, &previous, 7070).unwrap();
        assert!(!settings.serves_https());
        assert_eq!(
            service.private_url(&settings).as_deref(),
            Some("http://100.101.102.103:7070")
        );
        let public = request(RemoteAccessMode::PrivateNetwork, "8.8.8.8");
        assert!(settings_from_request(&public, &previous, 7070).is_err());

        service.inner.settings.lock().mode = RemoteAccessMode::PrivateNetwork;
        service.note_visit("9.9.9.9".parse().unwrap(), true);
        assert_eq!(service.status().last_outside_visit_at_ms, None);
        service.note_visit("100.99.98.97".parse().unwrap(), false);
        assert!(service.status().last_outside_visit_at_ms.is_some());
    }

    #[test]
    fn retries_wait_longer_each_time() {
        let root = tempfile::tempdir().unwrap();
        let service = service(root.path());
        let mut delays = Vec::new();
        for _ in 0..6 {
            service.postpone_retry();
            delays.push(service.inner.runtime.lock().retry_delay_ms / FIRST_RETRY_MS);
        }
        assert_eq!(delays, [1, 2, 4, 8, 12, 12]);
    }

    #[test]
    fn unreadable_settings_leave_remote_access_off() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("remote-access")).unwrap();
        std::fs::write(root.path().join("remote-access/settings.json"), "{").unwrap();
        assert_eq!(service(root.path()).status().state, RemoteAccessState::Off);
    }
}
