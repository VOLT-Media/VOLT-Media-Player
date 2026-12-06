//! SMG's ML-DSA-65 bootstrap and pqsig-v2 wire protocol.
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use aws_lc_rs::hmac;
use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use aws_lc_rs::signature::KeyPair;
use aws_lc_rs::unstable::signature::{ML_DSA_65_SIGNING, PqdsaKeyPair};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use reqwest::blocking::Request;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Position;

pub(super) const CLIENT_FAMILY: &str = "volt-stable";

// No Debug implementation: serialized state contains the installation's private key.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct PqKey {
    pub public_key: String,
    pub key_id: String,
    private_key_pkcs8: String,
}

impl PqKey {
    pub fn generate() -> Result<Self> {
        crypto_thread(|| {
            let key = PqdsaKeyPair::generate(&ML_DSA_65_SIGNING)
                .map_err(|_| anyhow!("SMG ML-DSA key generation failed"))?;
            Ok(Self {
                public_key: STANDARD.encode(key.public_key().as_ref()),
                key_id: hex_digest(key.public_key().as_ref()),
                private_key_pkcs8: STANDARD.encode(
                    key.to_pkcs8()
                        .map_err(|_| anyhow!("SMG private key encoding failed"))?
                        .as_ref(),
                ),
            })
        })
    }

    pub fn validate(&self) -> Result<()> {
        let stored = self.clone();
        crypto_thread(move || {
            let key = stored.decode()?;
            if STANDARD.encode(key.public_key().as_ref()) != stored.public_key
                || hex_digest(key.public_key().as_ref()) != stored.key_id
            {
                bail!("SMG persisted key identity does not match its private key");
            }
            Ok(())
        })
    }

    fn decode(&self) -> Result<PqdsaKeyPair> {
        let bytes = STANDARD
            .decode(&self.private_key_pkcs8)
            .context("invalid SMG private key encoding")?;
        PqdsaKeyPair::from_pkcs8(&ML_DSA_65_SIGNING, &bytes)
            .map_err(|_| anyhow!("invalid SMG ML-DSA private key"))
    }

    pub fn sign(&self, message: &[u8]) -> Result<String> {
        let stored = self.clone();
        let message = message.to_vec();
        crypto_thread(move || {
            let key = stored.decode()?;
            let mut signature = vec![0; ML_DSA_65_SIGNING.signature_len()];
            let written = key
                .sign(&message, &mut signature)
                .map_err(|_| anyhow!("SMG ML-DSA signing failed"))?;
            signature.truncate(written);
            Ok(STANDARD.encode(signature))
        })
    }
}

fn crypto_thread<T: Send + 'static>(
    operation: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    std::thread::Builder::new()
        .name("volt-smg-crypto".into())
        .stack_size(16 * 1024 * 1024)
        .spawn(operation)?
        .join()
        .map_err(|_| anyhow!("SMG crypto worker panicked"))?
}

pub(super) fn bootstrap_proof(
    challenge_id: &str,
    nonce_b64: &str,
    instance_id: &str,
    key: &PqKey,
) -> Result<String> {
    let nonce = STANDARD
        .decode(nonce_b64)
        .context("invalid SMG challenge nonce")?;
    if nonce.is_empty()
        || [challenge_id, instance_id, &key.key_id, &key.public_key]
            .iter()
            .any(|value| value.is_empty() || value.contains(['\n', '\r']))
    {
        bail!("invalid SMG challenge identity");
    }
    Ok(format!(
        "smg-pq-bootstrap-v1\n{challenge_id}\n{}\n{CLIENT_FAMILY}\n{instance_id}\n{}\n{}",
        hex_bytes(&nonce),
        key.key_id,
        key.public_key
    ))
}

pub(super) fn bootstrap_mac(secret: &str, message: &[u8]) -> String {
    let secret_digest = Sha256::digest(secret.trim().as_bytes());
    let key = hmac::Key::new(hmac::HMAC_SHA256, &secret_digest);
    STANDARD.encode(hmac::sign(&key, message).as_ref())
}

pub(super) fn sign_request(mut request: Request, key: &PqKey) -> Result<Request> {
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let mut entropy = [0u8; 24];
    SystemRandom::new()
        .fill(&mut entropy)
        .map_err(|_| anyhow!("SMG nonce generation failed"))?;
    let nonce = URL_SAFE_NO_PAD.encode(entropy);
    let canonical = canonical_request(&request, timestamp, &nonce)?;
    let signature = key.sign(canonical.as_bytes())?;
    let headers = request.headers_mut();
    headers.insert("X-Volt-Auth-Version", "pqsig-v2".parse()?);
    headers.insert("X-Volt-Key-Id", key.key_id.parse()?);
    headers.insert("X-Volt-Timestamp", timestamp.to_string().parse()?);
    headers.insert("X-Volt-Nonce", nonce.parse()?);
    headers.insert("X-Volt-Signature", signature.parse()?);
    Ok(request)
}

fn canonical_request(request: &Request, timestamp: u64, nonce: &str) -> Result<String> {
    let url = request.url();
    let host = request
        .headers()
        .get(reqwest::header::HOST)
        .map(|value| value.to_str())
        .transpose()?
        .unwrap_or(&url[Position::BeforeHost..Position::AfterPort]);
    let body = match request.body() {
        Some(body) => body
            .as_bytes()
            .context("SMG requests must have a replayable body")?,
        None => &[],
    };
    Ok(format!(
        "{}\n{host}\n{}\n{timestamp}\n{nonce}\n{}",
        request.method().as_str().to_ascii_uppercase(),
        &url[Position::BeforePath..Position::AfterQuery],
        hex_digest(body)
    ))
}

pub(super) fn hex_digest(bytes: &[u8]) -> String {
    hex_bytes(&Sha256::digest(bytes))
}

fn hex_bytes(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(
        String::with_capacity(bytes.len() * 2),
        |mut result, byte| {
            let _ = write!(result, "{byte:02x}");
            result
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use aws_lc_rs::signature::UnparsedPublicKey;
    use aws_lc_rs::unstable::signature::ML_DSA_65;

    #[test]
    fn bootstrap_mac_uses_raw_sha256_secret_digest() {
        assert_eq!(bootstrap_mac("  test-secret\n", b"proof-bytes"),
            "f2Z5xb3wBkqpwJeJpI9ORMP+dfvZpcRIql75YmAEZPs=");
    }

    #[test]
    fn proof_uses_decoded_nonce_hex_and_no_trailing_newline() -> Result<()> {
        let key = PqKey {
            public_key: "public".into(),
            key_id: "key".into(),
            private_key_pkcs8: String::new(),
        };
        assert_eq!(
            bootstrap_proof("challenge", "AP8Q", "instance", &key)?,
            "smg-pq-bootstrap-v1\nchallenge\n00ff10\nvolt-stable\ninstance\nkey\npublic"
        );
        assert!(bootstrap_proof("bad\nchallenge", "AP8Q", "instance", &key).is_err());
        Ok(())
    }

    #[test]
    fn canonical_request_preserves_host_port_query_and_body() -> Result<()> {
        let request = reqwest::blocking::Client::new()
            .post("https://example.test:8443/graphql?b=%2F&a=1")
            .body("{}")
            .build()?;
        assert_eq!(
            canonical_request(&request, 123, "nonce")?,
            "POST\nexample.test:8443\n/graphql?b=%2F&a=1\n123\nnonce\n44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a"
        );
        Ok(())
    }

    #[test]
    fn persisted_key_signs_verifiable_requests_with_fresh_nonces() -> Result<()> {
        let key = PqKey::generate()?;
        let restored: PqKey = serde_json::from_str(&serde_json::to_string(&key)?)?;
        restored.validate()?;
        let client = reqwest::blocking::Client::new();
        let first = sign_request(
            client
                .post("https://example.test/graphql")
                .body("{}")
                .build()?,
            &restored,
        )?;
        let second = sign_request(
            client
                .post("https://example.test/graphql")
                .body("{}")
                .build()?,
            &restored,
        )?;
        assert_ne!(
            first.headers()["X-Volt-Nonce"],
            second.headers()["X-Volt-Nonce"]
        );
        assert!(!first.headers().contains_key("X-Volt-Cert"));
        assert_eq!(first.body().unwrap().as_bytes(), Some(b"{}".as_slice()));
        let timestamp = first.headers()["X-Volt-Timestamp"].to_str()?.parse()?;
        let message =
            canonical_request(&first, timestamp, first.headers()["X-Volt-Nonce"].to_str()?)?;
        let public = STANDARD.decode(&key.public_key)?;
        let signature = STANDARD.decode(first.headers()["X-Volt-Signature"].to_str()?)?;
        crypto_thread(move || {
            UnparsedPublicKey::new(&ML_DSA_65, public)
                .verify(message.as_bytes(), &signature)
                .map_err(|_| anyhow!("signature verification failed"))
        })?;
        Ok(())
    }
}
