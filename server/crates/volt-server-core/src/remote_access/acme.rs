//! Free certificates from Let's Encrypt, or another authority that speaks ACME.
//!
//! VOLT proves it owns the address on the HTTPS port itself (TLS-ALPN-01), so the
//! owner only ever has to open one port. The authority's test environment performs
//! the same proof from several places on the internet without using up the limits on
//! real certificates, which makes it a true test from outside the home.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use http_body_util::BodyExt;
use instant_acme::{
    Account, AccountCredentials, AuthorizationStatus, BodyWrapper, BytesResponse, ChallengeType,
    Error, HttpClient, Identifier, LetsEncrypt, NewAccount, NewOrder, Order, OrderStatus, Problem,
    RetryPolicy,
};
use sha2::{Digest, Sha256};

use super::address::PublicHost;
use super::certificate::{CertificateStore, write_private};
use super::model::{Advice, root_cause};

const VALIDATION: RetryPolicy = RetryPolicy::new()
    .initial_delay(Duration::from_secs(1))
    .backoff(1.5)
    .timeout(Duration::from_secs(90));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Authority {
    /// Issues certificates that browsers trust.
    Live,
    /// Only proves that the address reaches this server.
    Test,
}

#[derive(Debug, Clone)]
pub struct AcmeClient {
    pub live_directory: String,
    pub test_directory: String,
    pub extra_roots: Vec<reqwest::Certificate>,
    pub account_dir: PathBuf,
    pub certificates: Arc<CertificateStore>,
}

/// Uses the HTTP client the rest of the server uses instead of a second one.
struct AcmeHttp(reqwest::Client);

impl HttpClient for AcmeHttp {
    fn request(
        &self,
        request: http::Request<BodyWrapper<bytes::Bytes>>,
    ) -> Pin<Box<dyn Future<Output = Result<BytesResponse, Error>> + Send>> {
        let client = self.0.clone();
        Box::pin(async move {
            let (parts, body) = request.into_parts();
            let body = match body.collect().await {
                Ok(body) => body.to_bytes(),
                Err(never) => match never {},
            };
            let response = client
                .request(parts.method, parts.uri.to_string())
                .headers(parts.headers)
                .body(body)
                .send()
                .await
                .map_err(|error| Error::Other(Box::new(error)))?;
            Ok(BytesResponse::from(http::Response::<reqwest::Body>::from(
                response,
            )))
        })
    }
}

impl AcmeClient {
    pub fn default_directories() -> (String, String) {
        (
            LetsEncrypt::Production.url().to_string(),
            LetsEncrypt::Staging.url().to_string(),
        )
    }

    /// Proves to the test authority that `host` reaches this server from the internet.
    pub async fn prove(&self, host: &PublicHost) -> Result<(), Advice> {
        self.run(Authority::Test, host).await.map(|_| ())
    }

    /// Obtains a certificate for `host` as one PEM document: private key, then chain.
    pub async fn issue(&self, host: &PublicHost) -> Result<String, Advice> {
        self.run(Authority::Live, host).await
    }

    async fn run(&self, authority: Authority, host: &PublicHost) -> Result<String, Advice> {
        let account = self
            .account(authority)
            .await
            .map_err(|error| explain(host, &error))?;
        let identifiers = [match host {
            PublicHost::Dns(name) => Identifier::Dns(name.clone()),
            PublicHost::Ip(ip) => Identifier::Ip(*ip),
        }];
        let mut new_order = NewOrder::new(&identifiers);
        if matches!(host, PublicHost::Ip(_)) {
            // IP addresses change hands, so they only get certificates that last days.
            new_order = new_order.profile("shortlived");
        }
        // The authority remembers earlier proofs. A test has to prove it again, so a
        // remembered proof is discarded and the order is placed a second time.
        for _ in 0..2 {
            let mut order = account
                .new_order(&new_order)
                .await
                .map_err(|error| explain(host, &error))?;
            if let Some(result) = self.complete(authority, host, &mut order).await.map_err(
                |failure| match failure {
                    Failure::Refused(problem) => explain_problem(host, &problem),
                    Failure::Error(error) => explain(host, &error),
                    Failure::Internal(error) => Advice::new(
                        "VOLT couldn't prepare the certificate request.",
                        "Try again. If it keeps failing, the server log has the details.",
                    )
                    .with_technical(format!("{error:#}")),
                },
            )? {
                return Ok(result);
            }
        }
        Err(Advice::new(
            "The certificate service didn't start a new check.",
            "Try again in a few minutes.",
        ))
    }

    /// Works through one order. `None` means a remembered proof was discarded and the
    /// caller should order again.
    async fn complete(
        &self,
        authority: Authority,
        host: &PublicHost,
        order: &mut Order,
    ) -> Result<Option<String>, Failure> {
        let mut answers = Vec::new();
        let mut discarded = false;
        {
            let mut authorizations = order.authorizations();
            while let Some(authorization) = authorizations.next().await {
                let mut authorization = authorization?;
                match authorization.status {
                    AuthorizationStatus::Valid if authority == Authority::Test => {
                        authorization.deactivate().await?;
                        discarded = true;
                    }
                    AuthorizationStatus::Valid => {}
                    AuthorizationStatus::Pending => {
                        let mut challenge = authorization
                            .challenge(ChallengeType::TlsAlpn01)
                            .ok_or(Error::Str("no tls-alpn-01 challenge offered"))?;
                        answers.push(
                            self.certificates
                                .answer_challenge(
                                    host,
                                    challenge.key_authorization().digest().as_ref(),
                                )
                                .map_err(Failure::Internal)?,
                        );
                        challenge.set_ready().await?;
                    }
                    _ => return Err(Error::Str("authorization can't be used").into()),
                }
            }
        }
        if discarded {
            return Ok(None);
        }

        let status = order.poll_ready(&VALIDATION).await?;
        drop(answers);
        if status == OrderStatus::Invalid {
            return Err(Failure::Refused(validation_problem(order).await));
        }
        if authority == Authority::Test {
            let mut authorizations = order.authorizations();
            while let Some(authorization) = authorizations.next().await {
                let mut authorization = authorization?;
                authorization.refresh().await?;
                if authorization.status == AuthorizationStatus::Valid {
                    authorization.deactivate().await?;
                }
            }
            return Ok(Some(String::new()));
        }

        let key = rcgen::KeyPair::generate().map_err(|error| Failure::Internal(error.into()))?;
        let request = rcgen::CertificateParams::new(vec![host.to_string()])
            .and_then(|mut params| {
                params.distinguished_name = rcgen::DistinguishedName::new();
                params.serialize_request(&key)
            })
            .map_err(|error| Failure::Internal(error.into()))?;
        order.finalize_csr(request.der()).await?;
        let chain = order.poll_certificate(&VALIDATION).await?;
        Ok(Some(format!("{}\n{chain}", key.serialize_pem().trim_end())))
    }

    async fn account(&self, authority: Authority) -> Result<Account, Error> {
        let directory = match authority {
            Authority::Live => &self.live_directory,
            Authority::Test => &self.test_directory,
        };
        let id = Sha256::digest(directory.as_bytes())
            .iter()
            .take(8)
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let path = self.account_dir.join(format!("account-{id}.json"));
        if let Some(credentials) = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<AccountCredentials>(&bytes).ok())
        {
            return Account::builder_with_http(self.http()?)
                .from_credentials(credentials)
                .await;
        }
        let (account, credentials) = Account::builder_with_http(self.http()?)
            .create(
                &NewAccount {
                    contact: &[],
                    terms_of_service_agreed: true,
                    only_return_existing: false,
                },
                directory.clone(),
                None,
            )
            .await?;
        write_private(&path, &serde_json::to_vec(&credentials)?)
            .map_err(|error| Error::Other(Box::new(error)))?;
        Ok(account)
    }

    fn http(&self) -> Result<Box<dyn HttpClient>, Error> {
        let mut builder = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .https_only(true);
        for root in &self.extra_roots {
            builder = builder.add_root_certificate(root.clone());
        }
        builder
            .build()
            .map(|client| Box::new(AcmeHttp(client)) as Box<dyn HttpClient>)
            .map_err(|error| Error::Other(Box::new(error)))
    }
}

enum Failure {
    Refused(Problem),
    Error(Error),
    Internal(anyhow::Error),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Error(error)
    }
}

/// The reason the authority gave for refusing, which lives on the challenge.
async fn validation_problem(order: &mut Order) -> Problem {
    let mut authorizations = order.authorizations();
    while let Some(Ok(mut authorization)) = authorizations.next().await {
        let _ = authorization.refresh().await;
        if let Some(problem) = authorization
            .challenges
            .iter()
            .find_map(|challenge| challenge.error.clone())
        {
            return problem;
        }
    }
    Problem {
        r#type: None,
        detail: None,
        status: None,
        subproblems: Vec::new(),
    }
}

fn explain(host: &PublicHost, error: &Error) -> Advice {
    match error {
        Error::Api(problem) => explain_problem(host, problem),
        Error::Timeout(_) => Advice::new(
            "The certificate service took too long to answer.",
            "Try again in a few minutes.",
        ),
        error => Advice::new(
            "VOLT couldn't reach the certificate service.",
            "Check that this computer is online and that a firewall isn't blocking VOLT, then try again.",
        )
        .with_technical(root_cause(error)),
    }
}

/// Turns the authority's reason into what the owner should do about it.
pub(super) fn explain_problem(host: &PublicHost, problem: &Problem) -> Advice {
    let kind = problem
        .r#type
        .as_deref()
        .and_then(|kind| kind.rsplit(':').next())
        .unwrap_or_default();
    let detail = problem.detail.clone().unwrap_or_default();
    let lower = detail.to_ascii_lowercase();
    let advice = match kind {
        "connection" if lower.contains("refused") => Advice::new(
            format!("{host} answered, but nothing is listening on port 443."),
            "Your router isn't passing port 443 to this computer. Add the port forward shown below, or correct the computer it points to.",
        ),
        "connection" => Advice::new(
            format!("Nothing answered at {host} on port 443."),
            "Add the port forward shown below on your router, and allow VOLT through this computer's firewall. If both are done, your internet provider may be blocking incoming connections.",
        ),
        "dns" => Advice::new(
            format!("{host} doesn't lead anywhere yet."),
            "Where you manage the domain, point it at your internet address with an A record. New records can take up to an hour to work.",
        ),
        "tls" | "unauthorized" => Advice::new(
            format!("Something other than VOLT answered at {host}."),
            "Port 443 reaches a different device or program, often the router's own settings page or another web server. Point the port forward at this computer. If you already run a web server there, choose \"I use a reverse proxy\" instead.",
        ),
        "rateLimited" => Advice::new(
            "Too many certificates were requested for this address recently.",
            "VOLT will try again by itself. Changing settings again won't speed it up.",
        ),
        "caa" => Advice::new(
            format!("The domain's settings don't allow Let's Encrypt to protect {host}."),
            "Where you manage the domain, remove its CAA record or add one that allows letsencrypt.org.",
        ),
        "rejectedIdentifier" => Advice::new(
            format!("Let's Encrypt doesn't issue certificates for {host}."),
            "Use a different domain, or leave the address empty to use your internet address.",
        ),
        _ => Advice::new(
            format!("The certificate service couldn't confirm {host}."),
            "Try again in a few minutes. The technical detail below says what it reported.",
        ),
    };
    if detail.is_empty() {
        advice
    } else {
        advice.with_technical(detail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn problem(kind: &str, detail: &str) -> Problem {
        serde_json::from_value(serde_json::json!({
            "type": format!("urn:ietf:params:acme:error:{kind}"),
            "detail": detail,
        }))
        .unwrap()
    }

    #[test]
    fn each_refusal_names_a_different_fix() {
        let host = PublicHost::Dns("media.example.com".into());
        let refused = explain_problem(&host, &problem("connection", "Connection refused"));
        let silent = explain_problem(
            &host,
            &problem(
                "connection",
                "Timeout during connect (likely firewall problem)",
            ),
        );
        let dns = explain_problem(&host, &problem("dns", "NXDOMAIN looking up A"));
        let other = explain_problem(&host, &problem("tls", "wrong certificate"));
        let fixes = [&refused.fix, &silent.fix, &dns.fix, &other.fix];
        for (index, fix) in fixes.iter().enumerate() {
            assert!(!fixes[..index].contains(fix), "{fix}");
        }
        assert_eq!(dns.technical.as_deref(), Some("NXDOMAIN looking up A"));
    }
}
