//! The certificate the HTTPS port presents, swappable while the port is open.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::net::IpAddr;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use parking_lot::RwLock;
use rustls::crypto::CryptoProvider;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use x509_parser::extensions::GeneralName;

use super::address::PublicHost;

/// The protocol name certificate authorities use to validate a host (RFC 8737).
pub const ACME_TLS_ALPN: &[u8] = b"acme-tls/1";

/// Both cryptography backends are compiled in through other dependencies, so the
/// choice has to be explicit.
pub fn crypto_provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

#[derive(Debug, Clone)]
pub struct Certificate {
    key: Arc<CertifiedKey>,
    dns_names: Vec<String>,
    ip_addresses: Vec<IpAddr>,
    pub not_before_ms: i64,
    pub not_after_ms: i64,
}

impl Certificate {
    /// Reads a PEM certificate chain and its private key and checks that they match.
    pub fn from_pem(chain: &[u8], key: &[u8]) -> Result<Self> {
        let chain = CertificateDer::pem_slice_iter(chain)
            .collect::<std::result::Result<Vec<_>, _>>()
            .ok()
            .filter(|chain| !chain.is_empty())
            .context("The certificate file isn't a PEM certificate.")?;
        let key = PrivateKeyDer::from_pem_slice(key)
            .ok()
            .context("The key file isn't an unencrypted PEM private key.")?;
        let (_, leaf) = x509_parser::parse_x509_certificate(&chain[0])
            .ok()
            .context("The certificate file couldn't be read.")?;
        let mut dns_names = Vec::new();
        let mut ip_addresses = Vec::new();
        if let Ok(Some(names)) = leaf.subject_alternative_name() {
            for name in &names.value.general_names {
                match name {
                    GeneralName::DNSName(name) => dns_names.push(name.to_ascii_lowercase()),
                    GeneralName::IPAddress(bytes) => {
                        if let Ok(bytes) = <[u8; 4]>::try_from(*bytes) {
                            ip_addresses.push(IpAddr::from(bytes));
                        } else if let Ok(bytes) = <[u8; 16]>::try_from(*bytes) {
                            ip_addresses.push(IpAddr::from(bytes));
                        }
                    }
                    _ => {}
                }
            }
        }
        let not_before_ms = leaf.validity().not_before.timestamp() * 1_000;
        let not_after_ms = leaf.validity().not_after.timestamp() * 1_000;
        let key = CertifiedKey::from_der(chain, key, &crypto_provider())
            .ok()
            .context("The certificate and the key don't belong together.")?;
        Ok(Self {
            key: Arc::new(key),
            dns_names,
            ip_addresses,
            not_before_ms,
            not_after_ms,
        })
    }

    pub fn covers(&self, host: &PublicHost) -> bool {
        match host {
            PublicHost::Ip(ip) => self.ip_addresses.contains(ip),
            PublicHost::Dns(name) => self.dns_names.iter().any(|candidate| {
                candidate == name
                    || candidate.strip_prefix("*.").is_some_and(|parent| {
                        name.split_once('.').is_some_and(|(_, rest)| rest == parent)
                    })
            }),
        }
    }

    pub fn is_valid_at(&self, now_ms: i64) -> bool {
        self.not_before_ms <= now_ms && now_ms < self.not_after_ms
    }

    /// Certificates that last days are renewed at half their life, longer ones when a
    /// third is left, as Let's Encrypt recommends.
    pub fn needs_renewal_at(&self, now_ms: i64) -> bool {
        const TEN_DAYS_MS: i64 = 10 * 24 * 60 * 60 * 1_000;
        let lifetime = self.not_after_ms - self.not_before_ms;
        let reserve = if lifetime < TEN_DAYS_MS {
            lifetime / 2
        } else {
            lifetime / 3
        };
        now_ms >= self.not_after_ms - reserve
    }
}

/// Picks the certificate for each connection: the short-lived proof while a
/// certificate authority is validating, otherwise the current certificate.
#[derive(Debug, Default)]
pub struct CertificateStore {
    current: RwLock<Option<Certificate>>,
    challenges: RwLock<HashMap<String, Arc<CertifiedKey>>>,
}

impl CertificateStore {
    pub fn current(&self) -> Option<Certificate> {
        self.current.read().clone()
    }

    pub fn set_current(&self, certificate: Option<Certificate>) {
        *self.current.write() = certificate;
    }

    /// Answers validation of `host` with `digest` until the guard is dropped.
    pub fn answer_challenge(
        self: &Arc<Self>,
        host: &PublicHost,
        digest: &[u8],
    ) -> Result<ChallengeGuard> {
        if digest.len() != 32 {
            bail!("unexpected challenge digest length");
        }
        let mut params = rcgen::CertificateParams::new(vec![host.to_string()])?;
        params.custom_extensions = vec![rcgen::CustomExtension::new_acme_identifier(digest)];
        let key = rcgen::KeyPair::generate()?;
        let certificate = params.self_signed(&key)?;
        // Not `from_der`: it refuses certificates with a critical extension it doesn't
        // know, and this proof consists of exactly such an extension.
        let certified = CertifiedKey::new(
            vec![certificate.der().clone()],
            crypto_provider().key_provider.load_private_key(
                PrivateKeyDer::try_from(key.serialize_der()).map_err(anyhow::Error::msg)?,
            )?,
        );
        let name = host.validation_server_name();
        self.challenges
            .write()
            .insert(name.clone(), Arc::new(certified));
        Ok(ChallengeGuard {
            store: self.clone(),
            name,
        })
    }
}

impl ResolvesServerCert for CertificateStore {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let validating = hello
            .alpn()
            .is_some_and(|mut protocols| protocols.any(|protocol| protocol == ACME_TLS_ALPN));
        if validating {
            let name = hello.server_name()?.to_ascii_lowercase();
            return self.challenges.read().get(&name).cloned();
        }
        self.current
            .read()
            .as_ref()
            .map(|certificate| certificate.key.clone())
    }
}

pub struct ChallengeGuard {
    store: Arc<CertificateStore>,
    name: String,
}

impl Drop for ChallengeGuard {
    fn drop(&mut self) {
        self.store.challenges.write().remove(&self.name);
    }
}

/// Replaces `path` in one step with a file only this account can read.
pub fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let directory = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(directory)?;
    let temporary = directory.join(format!(".{}.tmp", uuid::Uuid::now_v7().simple()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let result = options
        .open(&temporary)
        .and_then(|mut file| file.write_all(bytes).and_then(|()| file.sync_all()))
        .and_then(|()| fs::rename(&temporary, path));
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const DAY_MS: i64 = 24 * 60 * 60 * 1_000;

    pub(crate) fn self_signed(names: &[&str]) -> (String, String) {
        let key = rcgen::KeyPair::generate().unwrap();
        let params = rcgen::CertificateParams::new(
            names
                .iter()
                .map(|name| name.to_string())
                .collect::<Vec<_>>(),
        )
        .unwrap();
        (params.self_signed(&key).unwrap().pem(), key.serialize_pem())
    }

    #[test]
    fn matches_names_wildcards_and_addresses() {
        let (chain, key) = self_signed(&["media.example.com", "*.example.net", "8.8.4.4"]);
        let certificate = Certificate::from_pem(chain.as_bytes(), key.as_bytes()).unwrap();
        for covered in ["media.example.com", "tv.example.net", "8.8.4.4"] {
            assert!(
                certificate.covers(&PublicHost::parse(covered).unwrap()),
                "{covered}"
            );
        }
        for other in ["example.com", "a.tv.example.net", "example.net", "8.8.8.8"] {
            assert!(
                !certificate.covers(&PublicHost::parse(other).unwrap()),
                "{other}"
            );
        }
    }

    #[test]
    fn rejects_a_key_from_another_certificate() {
        let (chain, _) = self_signed(&["media.example.com"]);
        let (_, key) = self_signed(&["media.example.com"]);
        let error = Certificate::from_pem(chain.as_bytes(), key.as_bytes()).unwrap_err();
        assert!(error.to_string().contains("don't belong together"));
        assert!(Certificate::from_pem(b"not a certificate", key.as_bytes()).is_err());
    }

    #[test]
    fn renews_short_and_long_certificates_in_time() {
        let (chain, key) = self_signed(&["media.example.com"]);
        let mut certificate = Certificate::from_pem(chain.as_bytes(), key.as_bytes()).unwrap();
        certificate.not_before_ms = 0;
        certificate.not_after_ms = 6 * DAY_MS;
        assert!(!certificate.needs_renewal_at(2 * DAY_MS));
        assert!(certificate.needs_renewal_at(3 * DAY_MS));
        certificate.not_after_ms = 90 * DAY_MS;
        assert!(!certificate.needs_renewal_at(59 * DAY_MS));
        assert!(certificate.needs_renewal_at(60 * DAY_MS));
        assert!(!certificate.is_valid_at(90 * DAY_MS));
    }

    #[cfg(unix)]
    #[test]
    fn private_files_are_only_readable_by_the_server() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("nested/key.pem");
        write_private(&path, b"one").unwrap();
        write_private(&path, b"two").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"two");
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    }
}
