//! Serves the same site as the HTTP port over HTTPS while remote access asks for it.

use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::connect_info::Connected;
use axum::extract::{ConnectInfo, Request};
use axum::http::{HeaderName, HeaderValue};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::serve::{IncomingStream, Listener};
use rustls::ServerConfig;
use socket2::{Domain, Protocol, Socket, Type};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, mpsc, watch};
use tokio::task::JoinSet;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;
use tracing::{debug, info, warn};
use volt_server_core::App;
use volt_server_core::remote_access::ListenerState;
use volt_server_core::remote_access::certificate::{ACME_TLS_ALPN, crypto_provider};

/// Strangers can open connections and say nothing, so waiting for them is bounded in
/// both time and number.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_PENDING_HANDSHAKES: usize = 256;
/// A film still streaming shouldn't stop the server from closing.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(5);

/// Opens, moves and closes the HTTPS port as the owner changes remote access.
pub(crate) async fn serve(app: Arc<App>, router: Router, mut shutdown: watch::Receiver<bool>) {
    let remote_access = app.remote_access_service().clone();
    let tls = match tls_config(&app) {
        Ok(tls) => tls,
        Err(error) => {
            warn!(%error, "HTTPS is unavailable");
            return;
        }
    };
    let router = router.layer(middleware::from_fn(mark_secure));
    let mut wanted = remote_access.wanted_port();
    while !*shutdown.borrow() {
        let port = *wanted.borrow_and_update();
        let Some(port) = port else {
            remote_access.report_listener(ListenerState::Closed);
            tokio::select! {
                changed = wanted.changed() => if changed.is_err() { return },
                _ = shutdown.changed() => {}
            }
            continue;
        };
        let listener = match TlsListener::bind(port, tls.clone()) {
            Ok(listener) => listener,
            Err(error) => {
                warn!(port, %error, "could not open the HTTPS port");
                remote_access.report_listener(ListenerState::Failed(port, error.to_string()));
                // The other program may go away, so keep trying quietly.
                tokio::select! {
                    changed = wanted.changed() => if changed.is_err() { return },
                    _ = shutdown.changed() => {}
                    _ = tokio::time::sleep(Duration::from_secs(60)) => {}
                }
                continue;
            }
        };
        info!("volt API listening on https port {port}");
        remote_access.report_listener(ListenerState::Open(port));
        let (stop, stopped) = watch::channel(false);
        let mut server = tokio::spawn(
            axum::serve(
                listener,
                router
                    .clone()
                    .into_make_service_with_connect_info::<TlsPeer>(),
            )
            .with_graceful_shutdown(async move {
                let mut stopped = stopped;
                let _ = stopped.wait_for(|stopped| *stopped).await;
            })
            .into_future(),
        );
        tokio::select! {
            _ = wanted.wait_for(|wanted| *wanted != Some(port)) => {}
            _ = shutdown.changed() => {}
        }
        let _ = stop.send(true);
        if tokio::time::timeout(CLOSE_TIMEOUT, &mut server)
            .await
            .is_err()
        {
            server.abort();
        }
    }
    remote_access.report_listener(ListenerState::Closed);
}

fn tls_config(app: &App) -> anyhow::Result<Arc<ServerConfig>> {
    let mut config = ServerConfig::builder_with_provider(crypto_provider())
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_cert_resolver(app.remote_access_service().certificates());
    config.alpn_protocols = vec![b"http/1.1".to_vec(), ACME_TLS_ALPN.to_vec()];
    Ok(Arc::new(config))
}

/// Gives requests the shape every handler expects: the visitor's socket address, and
/// the forwarded protocol that marks sign-in cookies as HTTPS only.
async fn mark_secure(mut request: Request, next: Next) -> Response {
    if let Some(ConnectInfo(TlsPeer(peer))) =
        request.extensions().get::<ConnectInfo<TlsPeer>>().cloned()
    {
        request.extensions_mut().insert(ConnectInfo(peer));
    }
    request.headers_mut().insert(
        HeaderName::from_static("x-forwarded-proto"),
        HeaderValue::from_static("https"),
    );
    next.run(request).await
}

#[derive(Debug, Clone, Copy)]
struct TlsPeer(SocketAddr);

impl Connected<IncomingStream<'_, TlsListener>> for TlsPeer {
    fn connect_info(stream: IncomingStream<'_, TlsListener>) -> Self {
        Self(*stream.remote_addr())
    }
}

/// Hands over connections once their handshake is done, so one slow visitor never
/// holds up the next.
struct TlsListener {
    ready: mpsc::Receiver<(TlsStream<TcpStream>, SocketAddr)>,
    address: SocketAddr,
    _tasks: JoinSet<()>,
}

impl TlsListener {
    fn bind(port: u16, tls: Arc<ServerConfig>) -> io::Result<Self> {
        let v4 = bind_socket(SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)))?;
        let address = v4.local_addr()?;
        let mut sockets = vec![v4];
        // Some computers have no IPv6, which is fine.
        sockets.extend(bind_socket(SocketAddr::from((Ipv6Addr::UNSPECIFIED, address.port()))).ok());

        let (sender, ready) = mpsc::channel(64);
        let acceptor = TlsAcceptor::from(tls);
        let pending = Arc::new(Semaphore::new(MAX_PENDING_HANDSHAKES));
        let mut tasks = JoinSet::new();
        for socket in sockets {
            tasks.spawn(accept_loop(
                socket,
                acceptor.clone(),
                pending.clone(),
                sender.clone(),
            ));
        }
        Ok(Self {
            ready,
            address,
            _tasks: tasks,
        })
    }
}

async fn accept_loop(
    socket: TcpListener,
    acceptor: TlsAcceptor,
    pending: Arc<Semaphore>,
    ready: mpsc::Sender<(TlsStream<TcpStream>, SocketAddr)>,
) {
    loop {
        let Ok(permit) = pending.clone().acquire_owned().await else {
            return;
        };
        let (stream, peer) = match socket.accept().await {
            Ok(accepted) => accepted,
            Err(error) => {
                // Usually out of file handles; give the server time to free some.
                warn!(%error, "could not accept an HTTPS connection");
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
        };
        let acceptor = acceptor.clone();
        let ready = ready.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let _ = stream.set_nodelay(true);
            match tokio::time::timeout(HANDSHAKE_TIMEOUT, acceptor.accept(stream)).await {
                Ok(Ok(mut stream)) => {
                    // The handshake was the whole point of a validation visit.
                    if stream.get_ref().1.alpn_protocol() == Some(ACME_TLS_ALPN) {
                        let _ = tokio::time::timeout(HANDSHAKE_TIMEOUT, stream.shutdown()).await;
                        return;
                    }
                    let peer = SocketAddr::new(peer.ip().to_canonical(), peer.port());
                    let _ = ready.send((stream, peer)).await;
                }
                Ok(Err(error)) => debug!(%peer, %error, "HTTPS handshake failed"),
                Err(_) => debug!(%peer, "HTTPS handshake timed out"),
            }
        });
    }
}

fn bind_socket(address: SocketAddr) -> io::Result<TcpListener> {
    let socket = Socket::new(
        Domain::for_address(address),
        Type::STREAM,
        Some(Protocol::TCP),
    )?;
    if address.is_ipv6() {
        socket.set_only_v6(true)?;
    }
    // On Windows this option would let two programs share the port.
    #[cfg(not(windows))]
    socket.set_reuse_address(true)?;
    socket.set_nonblocking(true)?;
    socket.bind(&address.into())?;
    socket.listen(1024)?;
    TcpListener::from_std(socket.into())
}

impl Listener for TlsListener {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        match self.ready.recv().await {
            Some(connection) => connection,
            // The accept loops only end with the listener itself.
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        Ok(self.address)
    }
}
