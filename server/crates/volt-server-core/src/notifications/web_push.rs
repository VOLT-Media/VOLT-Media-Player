//! Sends messages to browsers through their own push services: encrypted as RFC 8291
//! describes, so that those services can't read them, and signed as in RFC 8292.

use std::net::SocketAddr;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use aws_lc_rs::aead::{AES_128_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use aws_lc_rs::agreement::{self, ECDH_P256, PrivateKey, UnparsedPublicKey};
use aws_lc_rs::hkdf::{HKDF_SHA256, KeyType, Salt};
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use reqwest::Url;
use reqwest::header::{AUTHORIZATION, CONTENT_ENCODING, CONTENT_TYPE, RETRY_AFTER};
use sha2::{Digest, Sha256};

use super::model::WebPushSubscription;
use super::store::PushAddress;

/// Who a push service can contact about a server that misbehaves. They require one.
const CONTACT: &str = "https://github.com/volt-media/volt-media-player";
const RECORD_SIZE: u32 = 4096;
/// Leaves room in the one record for the key, the padding mark and the tag.
const MAX_MESSAGE_BYTES: usize = 3500;
const TOKEN_LIFETIME_SECS: u64 = 12 * 60 * 60;
const MAX_ADDRESS_CHARS: usize = 2048;
const TIMEOUT: Duration = Duration::from_secs(10);
const PUBLIC_KEY_BYTES: usize = 65;
const AUTH_BYTES: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Outcome {
    Delivered,
    /// The browser no longer takes messages here.
    Gone,
    /// This message will never be accepted.
    Refused(String),
    Later {
        reason: String,
        wait: Option<Duration>,
    },
}

pub(super) struct Message<'a> {
    pub payload: &'a [u8],
    /// A newer message with the same topic replaces one that is still waiting.
    pub topic: &'a str,
    pub lifetime: Duration,
}

pub(super) struct WebPushSender {
    key: EcdsaKeyPair,
    resolve: fn(&Url) -> Result<Vec<SocketAddr>>,
}

impl std::fmt::Debug for WebPushSender {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WebPushSender")
            .finish_non_exhaustive()
    }
}

impl WebPushSender {
    /// A new server key, in the form [`Self::new`] takes.
    pub fn generate_key() -> Result<String> {
        let key =
            EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new())
                .map_err(|_| anyhow!("create the browser alert key"))?;
        Ok(URL_SAFE_NO_PAD.encode(key))
    }

    pub fn new(key: &str) -> Result<Self> {
        Self::with_resolver(key, public_addresses)
    }

    pub fn with_resolver(key: &str, resolve: fn(&Url) -> Result<Vec<SocketAddr>>) -> Result<Self> {
        let key = URL_SAFE_NO_PAD
            .decode(key)
            .context("read the browser alert key")?;
        Ok(Self {
            key: EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &key)
                .map_err(|_| anyhow!("the browser alert key is damaged"))?,
            resolve,
        })
    }

    /// What browsers need to subscribe to this server.
    pub fn public_key(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.key.public_key())
    }

    pub fn send(&self, to: &PushAddress, message: &Message<'_>) -> Outcome {
        let body = match keys(to).and_then(|(key, auth)| encrypt(message.payload, &key, &auth)) {
            Ok(body) => body,
            Err(error) => return Outcome::Refused(format!("{error:#}")),
        };
        self.post(to, message, body)
            .unwrap_or_else(|error| Outcome::Later {
                // Without the address, which is a secret of that browser.
                reason: format!("{error:#}"),
                wait: None,
            })
    }

    fn post(&self, to: &PushAddress, message: &Message<'_>, body: Vec<u8>) -> Result<Outcome> {
        let url = Url::parse(&to.url)?;
        let host = url.host_str().context("the push address has no host")?;
        let addresses = (self.resolve)(&url)?;
        let client = reqwest::blocking::Client::builder()
            .timeout(TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .resolve_to_addrs(host, &addresses)
            .build()?;
        let response = client
            .post(url.clone())
            .header(AUTHORIZATION, self.authorization(&url)?)
            .header(CONTENT_ENCODING, "aes128gcm")
            .header(CONTENT_TYPE, "application/octet-stream")
            .header("TTL", message.lifetime.as_secs())
            .header("Urgency", "normal")
            .header("Topic", topic(message.topic))
            .body(body)
            .send()
            .map_err(reqwest::Error::without_url)?;
        let status = response.status();
        Ok(match status.as_u16() {
            200..=299 => Outcome::Delivered,
            404 | 410 => Outcome::Gone,
            408 | 429 | 500..=599 => Outcome::Later {
                reason: format!("the push service answered {status}"),
                wait: response
                    .headers()
                    .get(RETRY_AFTER)
                    .and_then(|value| value.to_str().ok()?.parse().ok())
                    .map(Duration::from_secs),
            },
            _ => Outcome::Refused(format!("the push service answered {status}")),
        })
    }

    fn authorization(&self, url: &Url) -> Result<String> {
        let expires = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs()
            + TOKEN_LIFETIME_SECS;
        let part = |value: serde_json::Value| URL_SAFE_NO_PAD.encode(value.to_string());
        let token = format!(
            "{}.{}",
            part(serde_json::json!({ "typ": "JWT", "alg": "ES256" })),
            part(serde_json::json!({
                "aud": url.origin().ascii_serialization(),
                "exp": expires,
                "sub": CONTACT,
            }))
        );
        let signature = self
            .key
            .sign(&SystemRandom::new(), token.as_bytes())
            .map_err(|_| anyhow!("sign the browser alert"))?;
        Ok(format!(
            "vapid t={token}.{}, k={}",
            URL_SAFE_NO_PAD.encode(signature),
            self.public_key()
        ))
    }
}

/// Checks what a browser sent before it is kept.
pub(super) fn checked_address(subscription: WebPushSubscription) -> Result<PushAddress> {
    let url = Url::parse(&subscription.endpoint).context("the push address is not valid")?;
    let secure = url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && matches!(url.host(), Some(url::Host::Domain(_)))
        && url.username().is_empty()
        && url.password().is_none();
    if !secure || subscription.endpoint.len() > MAX_ADDRESS_CHARS {
        bail!("the push address is not valid");
    }
    let address = PushAddress {
        url: url.into(),
        p256dh: subscription.keys.p256dh,
        auth: subscription.keys.auth,
    };
    let (key, auth) = keys(&address)?;
    encrypt(b"", &key, &auth)?;
    Ok(address)
}

fn keys(address: &PushAddress) -> Result<(Vec<u8>, Vec<u8>)> {
    let decode = |value: &str| {
        URL_SAFE_NO_PAD
            .decode(value.trim_end_matches('='))
            .context("the browser's push key is not valid")
    };
    let (key, auth) = (decode(&address.p256dh)?, decode(&address.auth)?);
    if key.len() != PUBLIC_KEY_BYTES || auth.len() != AUTH_BYTES {
        bail!("the browser's push key is not valid");
    }
    Ok((key, auth))
}

/// Push addresses come from browsers, so they must not reach into the home network.
fn public_addresses(url: &Url) -> Result<Vec<SocketAddr>> {
    use std::net::ToSocketAddrs;
    let host = url.host_str().context("the push address has no host")?;
    let addresses: Vec<_> = (host, url.port_or_known_default().unwrap_or(443))
        .to_socket_addrs()
        .context("the push service can't be found")?
        .collect();
    if addresses.is_empty()
        || addresses
            .iter()
            .any(|address| !crate::remote_access::address::is_public_ip(address.ip()))
    {
        bail!("the push address does not lead to the internet");
    }
    Ok(addresses)
}

/// Topics are at most 32 characters from the URL-safe alphabet.
fn topic(name: &str) -> String {
    URL_SAFE_NO_PAD.encode(&Sha256::digest(name.as_bytes())[..24])
}

fn encrypt(message: &[u8], browser_key: &[u8], auth: &[u8]) -> Result<Vec<u8>> {
    let sender = PrivateKey::generate(&ECDH_P256).map_err(|_| anyhow!("create a message key"))?;
    let mut salt = [0; 16];
    aws_lc_rs::rand::fill(&mut salt).map_err(|_| anyhow!("create a message key"))?;
    encrypt_with(message, browser_key, auth, &sender, salt)
}

struct Length(usize);

impl KeyType for Length {
    fn len(&self) -> usize {
        self.0
    }
}

fn derive<const N: usize>(salt: &[u8], secret: &[u8], info: &[&[u8]]) -> Result<[u8; N]> {
    let mut output = [0; N];
    Salt::new(HKDF_SHA256, salt)
        .extract(secret)
        .expand(info, Length(N))
        .and_then(|key| key.fill(&mut output))
        .map_err(|_| anyhow!("derive a message key"))?;
    Ok(output)
}

fn encrypt_with(
    message: &[u8],
    browser_key: &[u8],
    auth: &[u8],
    sender: &PrivateKey,
    salt: [u8; 16],
) -> Result<Vec<u8>> {
    if message.len() > MAX_MESSAGE_BYTES {
        bail!("the message is too long");
    }
    let sender_key = sender
        .compute_public_key()
        .map_err(|_| anyhow!("read the message key"))?;
    let secret: [u8; 32] = agreement::agree(
        sender,
        UnparsedPublicKey::new(&ECDH_P256, browser_key),
        anyhow!("the browser's push key is not valid"),
        |shared| {
            derive(
                auth,
                shared,
                &[b"WebPush: info\0", browser_key, sender_key.as_ref()],
            )
        },
    )?;
    let key: [u8; 16] = derive(&salt, &secret, &[b"Content-Encoding: aes128gcm\0"])?;
    let nonce: [u8; 12] = derive(&salt, &secret, &[b"Content-Encoding: nonce\0"])?;

    let mut sealed = message.to_vec();
    sealed.push(2); // the last record
    LessSafeKey::new(
        UnboundKey::new(&AES_128_GCM, &key).map_err(|_| anyhow!("use a message key"))?,
    )
    .seal_in_place_append_tag(
        Nonce::assume_unique_for_key(nonce),
        Aad::empty(),
        &mut sealed,
    )
    .map_err(|_| anyhow!("encrypt the message"))?;

    let mut body = Vec::with_capacity(21 + PUBLIC_KEY_BYTES + sealed.len());
    body.extend(salt);
    body.extend(RECORD_SIZE.to_be_bytes());
    body.push(u8::try_from(sender_key.as_ref().len())?);
    body.extend(sender_key.as_ref());
    body.extend(sealed);
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notifications::model::WebPushKeys;

    const BROWSER_KEY: &str =
        "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
    const AUTH: &str = "BTBZMqHH6r4Tts7J_aSIgg";

    fn bytes(value: &str) -> Vec<u8> {
        URL_SAFE_NO_PAD.decode(value).unwrap()
    }

    #[test]
    fn encryption_matches_the_example_in_rfc_8291() {
        let sender = PrivateKey::from_private_key(
            &ECDH_P256,
            &bytes("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw"),
        )
        .unwrap();
        let body = encrypt_with(
            b"When I grow up, I want to be a watermelon",
            &bytes(BROWSER_KEY),
            &bytes(AUTH),
            &sender,
            bytes("DGv6ra1nlYgDCS1FRnbzlw").try_into().unwrap(),
        )
        .unwrap();
        assert_eq!(
            URL_SAFE_NO_PAD.encode(body),
            "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN"
        );
    }

    fn subscription(endpoint: &str, p256dh: &str) -> WebPushSubscription {
        WebPushSubscription {
            endpoint: endpoint.into(),
            keys: WebPushKeys {
                p256dh: p256dh.into(),
                auth: format!("{AUTH}=="),
            },
        }
    }

    #[test]
    fn only_secure_named_push_services_are_kept() {
        assert!(checked_address(subscription("https://push.example.com/a", BROWSER_KEY)).is_ok());
        for endpoint in [
            "http://push.example.com/a",
            "https://push.example.com:8443/a",
            "https://192.168.1.1/a",
            "https://[::1]/a",
            "https://user:pw@push.example.com/a",
            "ftp://push.example.com",
            "nonsense",
        ] {
            assert!(
                checked_address(subscription(endpoint, BROWSER_KEY)).is_err(),
                "{endpoint}"
            );
        }
        let not_on_the_curve = URL_SAFE_NO_PAD.encode([4; PUBLIC_KEY_BYTES]);
        assert!(
            checked_address(subscription(
                "https://push.example.com/a",
                &not_on_the_curve
            ))
            .is_err()
        );
    }

    #[test]
    fn home_network_addresses_are_refused() {
        assert!(public_addresses(&Url::parse("https://localhost/a").unwrap()).is_err());
    }

    #[test]
    fn a_stored_key_keeps_its_public_half() {
        let key = WebPushSender::generate_key().unwrap();
        let public = WebPushSender::new(&key).unwrap().public_key();
        assert_eq!(WebPushSender::new(&key).unwrap().public_key(), public);
        assert_eq!(bytes(&public).len(), PUBLIC_KEY_BYTES);
        assert!(WebPushSender::new("nonsense").is_err());
    }
}
