//! The OpenID Connect side: discovery, the code exchange and checking the ID token.

use anyhow::{Context, Result, bail};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use jsonwebtoken::errors::ErrorKind;
use jsonwebtoken::jwk::{Jwk, PublicKeyUse};
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use sha2::{Digest, Sha256};
use url::Url;

use super::{Identity, Provider};
use crate::integrations::outbound;

const DISCOVERY_PATH: &str = "/.well-known/openid-configuration";
const GOOGLE: &str = "https://accounts.google.com";
const CLOCK_LEEWAY_SECS: u64 = 60;
const MAX_CLAIM_CHARS: usize = 255;

/// Only signatures made with the provider's private key. The symmetric kinds would make
/// the client secret enough to sign in as anybody, and `none` is no signature at all.
const ALGORITHMS: [Algorithm; 9] = [
    Algorithm::RS256,
    Algorithm::RS384,
    Algorithm::RS512,
    Algorithm::PS256,
    Algorithm::PS384,
    Algorithm::PS512,
    Algorithm::ES256,
    Algorithm::ES384,
    Algorithm::EdDSA,
];

/// How this server may reach the provider.
#[derive(Debug, Clone, Copy)]
pub(super) struct Reach {
    pub allow_home_network: bool,
    pub own_port: u16,
}

impl Reach {
    async fn ask(
        self,
        url: &Url,
        authorization: Option<&str>,
        form: Option<&[(&str, &str)]>,
    ) -> Result<(u16, Vec<u8>)> {
        let destination = outbound::resolve(url, self.allow_home_network).await?;
        if destination.is_on_this_computer(self.own_port) {
            bail!("That is VOLT’s own address. Enter the provider’s.");
        }
        destination.ask(authorization, form).await
    }

    async fn get<T: DeserializeOwned>(self, url: &Url, authorization: Option<&str>) -> Result<T> {
        let (status, body) = self.ask(url, authorization, None).await?;
        if status != 200 {
            bail!("It answered with an error ({status}).");
        }
        serde_json::from_slice(&body).context("It didn’t answer the way a sign-in provider does.")
    }
}

#[derive(Debug, Clone)]
pub(super) struct Endpoints {
    pub issuer: String,
    authorization: Url,
    token: Url,
    keys: Url,
    user_info: Option<Url>,
    secret_in_form: bool,
}

#[derive(Deserialize)]
struct Discovery {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    jwks_uri: String,
    userinfo_endpoint: Option<String>,
    token_endpoint_auth_methods_supported: Option<Vec<String>>,
}

/// What one sign-in must bring back.
#[derive(Clone)]
pub(super) struct Exchange {
    pub endpoints: Endpoints,
    pub redirect_url: String,
    pub verifier: String,
    pub nonce: String,
}

#[derive(Deserialize)]
struct Tokens {
    id_token: Option<String>,
    access_token: Option<String>,
}

#[derive(Deserialize)]
struct Refusal {
    error: String,
}

#[derive(Debug, Default, Deserialize)]
struct Claims {
    #[serde(default)]
    sub: String,
    #[serde(default)]
    aud: Value,
    azp: Option<String>,
    nonce: Option<String>,
    preferred_username: Option<String>,
    name: Option<String>,
    email: Option<String>,
    #[serde(default)]
    email_verified: Value,
}

/// The issuer without the parts people often paste along with it.
pub(super) fn normalize_issuer(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    let trimmed = trimmed.strip_suffix(DISCOVERY_PATH).unwrap_or(trimmed);
    let url = outbound::parse_address(trimmed)?;
    if url.query().is_some() {
        bail!("Enter the provider’s address without anything after a question mark.");
    }
    Ok(trimmed.to_string())
}

fn same_issuer(a: &str, b: &str) -> bool {
    a.trim_end_matches('/') == b.trim_end_matches('/')
}

pub(super) fn is_google(issuer: &str) -> bool {
    same_issuer(issuer, GOOGLE)
}

pub(super) async fn discover(issuer: &str, reach: Reach) -> Result<Endpoints> {
    let address = format!("{}{DISCOVERY_PATH}", issuer.trim_end_matches('/'));
    let found: Discovery = reach.get(&outbound::parse_address(&address)?, None).await?;
    if !same_issuer(&found.issuer, issuer) {
        bail!("It calls itself by a different address. Copy the issuer address from its settings.");
    }
    let endpoint = |address: &str| {
        let url = outbound::parse_address(address)?;
        if url.scheme() != "https" && !reach.allow_home_network {
            bail!("It uses addresses that don’t start with https://");
        }
        anyhow::Ok(url)
    };
    let methods = found.token_endpoint_auth_methods_supported.unwrap_or_default();
    Ok(Endpoints {
        authorization: endpoint(&found.authorization_endpoint)?,
        token: endpoint(&found.token_endpoint)?,
        keys: endpoint(&found.jwks_uri)?,
        user_info: found.userinfo_endpoint.as_deref().map(endpoint).transpose()?,
        // Basic is the default when a provider doesn't say.
        secret_in_form: !methods.is_empty()
            && !methods.iter().any(|method| method == "client_secret_basic"),
        issuer: found.issuer,
    })
}

/// Keys VOLT can check signatures with. Kinds it doesn't know are skipped.
async fn signing_keys(endpoints: &Endpoints, reach: Reach) -> Result<Vec<Jwk>> {
    #[derive(Deserialize)]
    struct Keys {
        keys: Vec<Value>,
    }
    let found: Keys = reach.get(&endpoints.keys, None).await?;
    Ok(found
        .keys
        .into_iter()
        .filter_map(|key| serde_json::from_value::<Jwk>(key).ok())
        .filter(|key| key.common.public_key_use != Some(PublicKeyUse::Encryption))
        .filter(|key| DecodingKey::from_jwk(key).is_ok())
        .collect())
}

/// Checks everything that can be checked before somebody really signs in.
pub(super) async fn check(issuer: &str, reach: Reach) -> Result<Endpoints> {
    let endpoints = discover(issuer, reach).await?;
    if signing_keys(&endpoints, reach).await?.is_empty() {
        bail!("It has no signing key that VOLT can use. Choose an RSA or elliptic curve signing key in its settings.");
    }
    Ok(endpoints)
}

pub(super) fn authorization_url(provider: &Provider, exchange: &Exchange, state: &str) -> String {
    let mut url = exchange.endpoints.authorization.clone();
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(exchange.verifier.as_bytes()));
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &provider.client_id)
        .append_pair("redirect_uri", &exchange.redirect_url)
        .append_pair("scope", "openid profile email")
        .append_pair("state", state)
        .append_pair("nonce", &exchange.nonce)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256");
    if is_google(&provider.issuer) {
        // Browsers are often signed in to several Google accounts, and shared at home.
        url.query_pairs_mut().append_pair("prompt", "select_account");
    }
    url.into()
}

/// Turns the code the browser brought back into the person it stands for.
pub(super) async fn redeem(
    provider: &Provider,
    exchange: &Exchange,
    code: &str,
    reach: Reach,
) -> Result<Identity> {
    let endpoints = &exchange.endpoints;
    let mut form = vec![
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", exchange.redirect_url.as_str()),
        ("code_verifier", exchange.verifier.as_str()),
    ];
    let mut authorization = None;
    match provider.client_secret.as_deref() {
        Some(secret) if !endpoints.secret_in_form => {
            authorization = Some(basic_authorization(&provider.client_id, secret));
        }
        secret => {
            form.push(("client_id", &provider.client_id));
            form.extend(secret.map(|secret| ("client_secret", secret)));
        }
    }
    let (status, body) = reach
        .ask(&endpoints.token, authorization.as_deref(), Some(&form))
        .await?;
    if status != 200 {
        let refusal = serde_json::from_slice::<Refusal>(&body).map(|refusal| refusal.error);
        match refusal.as_deref() {
            Ok("invalid_client" | "unauthorized_client") => {
                bail!("It doesn’t accept this server’s client ID or client secret.")
            }
            Ok("invalid_grant") => bail!("It no longer accepts this sign-in. Start again."),
            _ => bail!("It answered with an error ({status})."),
        }
    }
    let tokens: Tokens = serde_json::from_slice(&body)
        .context("It didn’t answer the way a sign-in provider does.")?;
    let id_token = tokens
        .id_token
        .context("It didn’t say who signed in. Allow the “openid” scope in its settings.")?;
    let keys = signing_keys(endpoints, reach).await?;
    let mut claims = verify_id_token(
        &id_token,
        &keys,
        &endpoints.issuer,
        &provider.client_id,
        &exchange.nonce,
    )?;
    // Some providers keep names and addresses out of the ID token.
    if (claims.email.is_none() || claims.preferred_username.is_none())
        && let (Some(url), Some(token)) = (&endpoints.user_info, &tokens.access_token)
        && let Ok(more) = reach.get::<Claims>(url, Some(&format!("Bearer {token}"))).await
        && more.sub == claims.sub
    {
        if claims.email.is_none() {
            claims.email = more.email;
            claims.email_verified = more.email_verified;
        }
        claims.preferred_username = claims.preferred_username.or(more.preferred_username);
        claims.name = claims.name.or(more.name);
    }
    Ok(Identity {
        issuer: endpoints.issuer.clone(),
        subject: claims.sub,
        username: readable(claims.preferred_username),
        name: readable(claims.name),
        email: readable(claims.email).map(|email| email.to_lowercase()),
        email_verified: claims.email_verified == Value::Bool(true)
            || claims.email_verified.as_str() == Some("true"),
    })
}

/// RFC 6749 has both halves form-encoded before they are joined.
fn basic_authorization(client_id: &str, secret: &str) -> String {
    let encode = |value: &str| {
        url::form_urlencoded::byte_serialize(value.as_bytes()).collect::<String>()
    };
    let pair = format!("{}:{}", encode(client_id), encode(secret));
    format!("Basic {}", STANDARD.encode(pair))
}

fn readable(value: Option<String>) -> Option<String> {
    let value: String = value?
        .chars()
        .filter(|character| !character.is_control())
        .take(MAX_CLAIM_CHARS)
        .collect();
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

fn verify_id_token(
    token: &str,
    keys: &[Jwk],
    issuer: &str,
    client_id: &str,
    nonce: &str,
) -> Result<Claims> {
    let header = decode_header(token)
        .context("VOLT can’t check its signature. Choose an RSA or elliptic curve signing key in its settings.")?;
    if !ALGORITHMS.contains(&header.alg) {
        bail!("VOLT can’t check its signature. Choose an RSA or elliptic curve signing key in its settings.");
    }
    let mut validation = Validation::new(header.alg);
    validation.leeway = CLOCK_LEEWAY_SECS;
    validation.validate_nbf = true;
    validation.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
    validation.set_audience(&[client_id]);
    // Google documents both spellings.
    let mut issuers = vec![issuer];
    if is_google(issuer) {
        issuers.push(issuer.trim_start_matches("https://"));
    }
    validation.set_issuer(&issuers);

    let mut reason = "Its signature is wrong.";
    for key in keys {
        if header.kid.is_some() && key.common.key_id != header.kid {
            continue;
        }
        let claims = match decode::<Claims>(token, &DecodingKey::from_jwk(key)?, &validation) {
            Ok(decoded) => decoded.claims,
            Err(error) => {
                reason = match error.kind() {
                    ErrorKind::ExpiredSignature | ErrorKind::ImmatureSignature => {
                        "Its answer is out of date. Check that the clocks on both computers are right."
                    }
                    ErrorKind::InvalidAudience => "Its answer was meant for another app.",
                    ErrorKind::InvalidIssuer => "Its answer came from another provider.",
                    _ => reason,
                };
                continue;
            }
        };
        let several = claims.aud.as_array().is_some_and(|audiences| audiences.len() > 1);
        let meant_for_us = match &claims.azp {
            Some(party) => party == client_id,
            None => !several,
        };
        if !meant_for_us {
            bail!("Its answer was meant for another app.");
        }
        if claims.nonce.as_deref() != Some(nonce) {
            bail!("Its answer belongs to another sign-in. Start again.");
        }
        let subject = &claims.sub;
        if subject.is_empty()
            || subject.chars().count() > MAX_CLAIM_CHARS
            || subject.chars().any(char::is_control)
        {
            bail!("It didn’t say who signed in.");
        }
        return Ok(claims);
    }
    bail!(reason)
}

#[cfg(test)]
mod tests {
    use super::*;
    use jsonwebtoken::{EncodingKey, Header, encode};
    use p256::elliptic_curve::sec1::ToEncodedPoint;
    use p256::pkcs8::EncodePrivateKey;
    use serde_json::json;

    const ISSUER: &str = "https://id.example.com/";
    const CLIENT: &str = "volt";
    const NONCE: &str = "expected";

    struct Signer {
        private: EncodingKey,
        public: Jwk,
    }

    fn signer(kid: &str) -> Signer {
        let secret = p256::SecretKey::random(&mut p256::elliptic_curve::rand_core::OsRng);
        let point = secret.public_key().to_encoded_point(false);
        let der = secret.to_pkcs8_der().unwrap();
        Signer {
            private: EncodingKey::from_ec_der(der.as_bytes()),
            public: serde_json::from_value(json!({
                "kty": "EC", "crv": "P-256", "alg": "ES256", "use": "sig", "kid": kid,
                "x": URL_SAFE_NO_PAD.encode(point.x().unwrap()),
                "y": URL_SAFE_NO_PAD.encode(point.y().unwrap()),
            }))
            .unwrap(),
        }
    }

    fn claims(change: Value) -> Value {
        let now = chrono::Utc::now().timestamp();
        let mut claims = json!({
            "iss": ISSUER, "aud": CLIENT, "sub": "anna-1", "nonce": NONCE,
            "iat": now, "exp": now + 300,
        });
        for (name, value) in change.as_object().unwrap() {
            claims[name] = value.clone();
        }
        claims
    }

    fn signed(signer: &Signer, kid: Option<&str>, claims: &Value) -> String {
        let mut header = Header::new(Algorithm::ES256);
        header.kid = kid.map(str::to_string);
        encode(&header, claims, &signer.private).unwrap()
    }

    fn verify(token: &str, keys: &[Jwk]) -> Result<Claims> {
        verify_id_token(token, keys, ISSUER, CLIENT, NONCE)
    }

    #[test]
    fn a_good_token_is_accepted_with_or_without_a_key_name() {
        let (old, new) = (signer("old"), signer("new"));
        let keys = [old.public.clone(), new.public.clone()];
        for kid in [Some("new"), None] {
            let token = signed(&new, kid, &claims(json!({})));
            assert_eq!(verify(&token, &keys).unwrap().sub, "anna-1");
        }
    }

    #[test]
    fn tokens_that_are_not_for_this_sign_in_are_refused() {
        let ours = signer("a");
        let keys = [ours.public.clone()];
        let long_ago = chrono::Utc::now().timestamp() - 3600;
        for (change, reason) in [
            (json!({ "iss": "https://evil.example.com/" }), "another provider"),
            (json!({ "aud": "another-app" }), "another app"),
            (json!({ "aud": [CLIENT, "another-app"] }), "another app"),
            (json!({ "azp": "another-app" }), "another app"),
            (json!({ "nonce": "replayed" }), "another sign-in"),
            (json!({ "nonce": null }), "another sign-in"),
            (json!({ "exp": long_ago }), "out of date"),
            (json!({ "sub": "" }), "who signed in"),
        ] {
            let error = verify(&signed(&ours, Some("a"), &claims(change.clone())), &keys)
                .unwrap_err()
                .to_string();
            assert!(error.contains(reason), "{change}: {error}");
        }
    }

    #[test]
    fn signatures_that_prove_nothing_are_refused() {
        let (ours, theirs) = (signer("a"), signer("a"));
        let keys = [ours.public.clone()];
        assert!(verify(&signed(&theirs, Some("a"), &claims(json!({}))), &keys).is_err());
        assert!(verify(&signed(&ours, Some("b"), &claims(json!({}))), &keys).is_err());

        let symmetric = encode(
            &Header::new(Algorithm::HS256),
            &claims(json!({})),
            &EncodingKey::from_secret(b"client-secret"),
        )
        .unwrap();
        assert!(verify(&symmetric, &keys).unwrap_err().to_string().contains("signing key"));

        let part = |value: Value| URL_SAFE_NO_PAD.encode(value.to_string());
        let unsigned = format!("{}.{}.", part(json!({ "alg": "none" })), part(claims(json!({}))));
        assert!(verify(&unsigned, &keys).is_err());
    }

    #[test]
    fn issuers_are_tidied_but_not_changed() {
        assert_eq!(
            normalize_issuer(" https://id.example.com/o/volt/.well-known/openid-configuration ").unwrap(),
            "https://id.example.com/o/volt"
        );
        assert_eq!(normalize_issuer(ISSUER).unwrap(), ISSUER);
        for bad in ["id.example.com", "https://id.example.com/?tenant=1", "ftp://id.example.com"] {
            assert!(normalize_issuer(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_client_secret_is_encoded_before_it_is_joined() {
        assert_eq!(
            basic_authorization("a:b", "c d%"),
            format!("Basic {}", STANDARD.encode("a%3Ab:c+d%25"))
        );
    }
}
