use std::net::{SocketAddr, TcpListener};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use rustls::pki_types::ServerName;
use tokio::net::TcpStream;
use volt_server_api::serve;
use volt_server_core::remote_access::address::PublicHost;
use volt_server_core::remote_access::certificate::{ACME_TLS_ALPN, crypto_provider};
use volt_server_core::{App, AppConfig};

const HOST: &str = "media.example.com";

/// Below the ports that systems hand out by themselves: other tests run at the same time,
/// and one of them could be given this port before the server opens it.
fn free_port() -> u16 {
    use std::hash::{BuildHasher, RandomState};
    let start = RandomState::new().hash_one(std::process::id());
    (0..20_000)
        .map(|step| 12_000 + (start.wrapping_add(step) % 20_000) as u16)
        .find(|port| TcpListener::bind(("0.0.0.0", *port)).is_ok())
        .expect("a free port")
}

fn test_config(root: &Path) -> AppConfig {
    let mut config = AppConfig::default();
    config.database_path = root.join("volt.sqlite3");
    config.search_enabled = false;
    config.search_data_dir = root.join("search");
    config
}

/// Settings left by an earlier run, so that starting the server opens the port without
/// the setup task looking at the network.
fn save_own_certificate_setup(root: &Path, https_port: u16) -> Result<String> {
    let key = rcgen::KeyPair::generate()?;
    let certificate = rcgen::CertificateParams::new(vec![HOST.to_string()])?.self_signed(&key)?;
    let (chain_path, key_path) = (root.join("chain.pem"), root.join("key.pem"));
    std::fs::write(&chain_path, certificate.pem())?;
    std::fs::write(&key_path, key.serialize_pem())?;
    std::fs::create_dir_all(root.join("remote-access"))?;
    std::fs::write(
        root.join("remote-access/settings.json"),
        serde_json::to_vec(&serde_json::json!({
            "mode": "own_certificate",
            "host": { "dns": HOST },
            "local_port": https_port,
            "public_port": 8443,
            "open_router_port": false,
            "certificate_path": chain_path,
            "key_path": key_path,
        }))?,
    )?;
    Ok(certificate.pem())
}

async fn wait_for_port(port: u16) -> Result<()> {
    for _ in 0..100 {
        if TcpStream::connect(("127.0.0.1", port)).await.is_ok() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    anyhow::bail!("port {port} never opened")
}

#[tokio::test(flavor = "multi_thread")]
async fn https_port_serves_the_site_and_answers_certificate_validation() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (http_port, https_port) = (free_port(), free_port());
    let certificate = save_own_certificate_setup(root.path(), https_port)?;
    let app = Arc::new(App::new(test_config(root.path()))?);
    let server = tokio::spawn(serve(
        app.clone(),
        SocketAddr::from(([127, 0, 0, 1], http_port)),
    ));
    wait_for_port(https_port).await?;

    let client = reqwest::Client::builder()
        .add_root_certificate(reqwest::Certificate::from_pem(certificate.as_bytes())?)
        .resolve(HOST, SocketAddr::from(([127, 0, 0, 1], https_port)))
        .no_proxy()
        .timeout(Duration::from_secs(60))
        .build()?;
    let site = format!("https://{HOST}:{https_port}");
    let health = client.get(format!("{site}/health")).send().await?;
    assert!(health.status().is_success());
    // The test address says nothing unless a test is waiting for that exact code.
    let probe = client
        .get(format!("{site}/api/volt/remote-check/guess"))
        .send()
        .await?;
    assert_eq!(probe.status(), 404);

    let mut tls = rustls::ClientConfig::builder_with_provider(crypto_provider())
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AcceptAnything))
        .with_no_client_auth();
    tls.alpn_protocols = vec![ACME_TLS_ALPN.to_vec()];
    let connector = tokio_rustls::TlsConnector::from(Arc::new(tls));
    let host = PublicHost::parse("8.8.4.4").map_err(anyhow::Error::msg)?;
    let name = ServerName::try_from(host.validation_server_name())?;
    let validate = || async {
        let stream = TcpStream::connect(("127.0.0.1", https_port)).await?;
        tokio::time::timeout(
            Duration::from_secs(60),
            connector.connect(name.clone(), stream),
        )
        .await
        .expect("an answer within a minute")
    };
    assert!(validate().await.is_err(), "nothing is being validated yet");

    let digest = [7_u8; 32];
    let store = app.remote_access_service().certificates();
    let answer = store.answer_challenge(&host, &digest)?;
    let stream = validate().await?;
    let session = stream.get_ref().1;
    assert_eq!(session.alpn_protocol(), Some(ACME_TLS_ALPN));
    let presented = session.peer_certificates().context("a certificate")?[0].to_vec();
    assert!(presented.windows(32).any(|window| window == digest));
    // Everyone else keeps seeing the real certificate meanwhile.
    assert!(client.get(format!("{site}/health")).send().await.is_ok());
    drop(answer);
    assert!(validate().await.is_err());

    server.abort();
    Ok(())
}

#[derive(Debug)]
struct AcceptAnything;

impl rustls::client::danger::ServerCertVerifier for AcceptAnything {
    fn verify_server_cert(
        &self,
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &[rustls::pki_types::CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        crypto_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}
