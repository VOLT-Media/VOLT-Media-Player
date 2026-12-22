//! Trakt's web API, as documented at <https://developer.trakt.tv>.

use std::time::Duration;

use reqwest::{Method, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::integrations::{now_ms, outbound};

const API_BASE_URL: &str = "https://api.trakt.tv";
const AUTH_BASE_URL: &str = "https://auth.trakt.tv";
/// A long watch history is a few megabytes.
const MAX_RESPONSE_BYTES: usize = 64 * 1024 * 1024;
const DEFAULT_SLOW_DOWN: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum TraktError {
    /// The person's sign-in is no longer accepted.
    SignInExpired,
    /// Trakt doesn't accept this server's Client ID.
    AppRefused,
    /// Trakt understood the request and won't ever accept it.
    Rejected(StatusCode),
    /// The person's Trakt plan doesn't allow this, for example too many connected apps.
    PlanLimit,
    SlowDown(Duration),
    Unavailable(String),
}

pub(super) type TraktResult<T> = Result<T, TraktError>;

#[derive(Debug, Deserialize)]
pub(super) struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_url: String,
    pub expires_in: u64,
    pub interval: u64,
}

/// `Debug` is left out on purpose: these are secrets.
#[derive(Clone)]
pub(super) struct Tokens {
    pub access: String,
    pub refresh: String,
    pub expires_at_ms: i64,
}

pub(super) enum Poll {
    Waiting,
    SlowDown,
    Approved(Tokens),
    Denied,
    Expired,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: String,
    expires_in: i64,
}

impl From<TokenResponse> for Tokens {
    fn from(value: TokenResponse) -> Self {
        Self {
            access: value.access_token,
            refresh: value.refresh_token,
            expires_at_ms: now_ms().saturating_add(value.expires_in.saturating_mul(1_000)),
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct TraktClient {
    http: reqwest::Client,
    api: String,
    auth: String,
}

fn unavailable(error: reqwest::Error) -> TraktError {
    TraktError::Unavailable(error.without_url().to_string())
}

impl TraktClient {
    pub fn new(api: Option<&str>, auth: Option<&str>) -> anyhow::Result<Self> {
        let base = |given: Option<&str>, standard: &str| {
            given.unwrap_or(standard).trim_end_matches('/').to_string()
        };
        Ok(Self {
            http: reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(10))
                .timeout(Duration::from_secs(60))
                .redirect(reqwest::redirect::Policy::none())
                .user_agent(concat!("VOLT-Server/", env!("CARGO_PKG_VERSION")))
                .build()?,
            api: base(api, API_BASE_URL),
            auth: base(auth, AUTH_BASE_URL),
        })
    }

    async fn send(
        &self,
        method: Method,
        url: String,
        client_id: &str,
        access_token: Option<&str>,
        body: Option<&Value>,
    ) -> TraktResult<reqwest::Response> {
        let mut request = self
            .http
            .request(method, url)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .header("trakt-api-version", "2")
            .header("trakt-api-key", client_id);
        if let Some(token) = access_token {
            request = request.bearer_auth(token);
        }
        if let Some(body) = body {
            request = request.body(body.to_string());
        }
        request.send().await.map_err(unavailable)
    }

    pub async fn device_code(&self, client_id: &str) -> TraktResult<DeviceCode> {
        let url = format!("{}/oauth/device/code", self.auth);
        let body = json!({ "client_id": client_id });
        let response = self.send(Method::POST, url, client_id, None, Some(&body)).await?;
        match response.status() {
            // An unknown Client ID, whichever way Trakt words it.
            status if status.is_client_error() && status != StatusCode::TOO_MANY_REQUESTS => {
                Err(TraktError::AppRefused)
            }
            _ => read(response).await,
        }
    }

    pub async fn poll(&self, client_id: &str, device_code: &str) -> TraktResult<Poll> {
        let url = format!("{}/oauth/device/token", self.auth);
        let body = json!({ "client_id": client_id, "code": device_code });
        let response = self.send(Method::POST, url, client_id, None, Some(&body)).await?;
        Ok(match response.status().as_u16() {
            400 => Poll::Waiting,
            429 => Poll::SlowDown,
            418 => Poll::Denied,
            404 | 409 | 410 => Poll::Expired,
            _ => Poll::Approved(read::<TokenResponse>(response).await?.into()),
        })
    }

    /// Each refresh token works once. The caller has to store the new pair at once.
    pub async fn refresh(&self, client_id: &str, refresh_token: &str) -> TraktResult<Tokens> {
        let url = format!("{}/oauth/token", self.auth);
        let body = json!({
            "client_id": client_id,
            "refresh_token": refresh_token,
            "grant_type": "refresh_token",
        });
        let response = self.send(Method::POST, url, client_id, None, Some(&body)).await?;
        if response.status() == StatusCode::BAD_REQUEST {
            return Err(TraktError::SignInExpired);
        }
        Ok(read::<TokenResponse>(response).await?.into())
    }

    pub async fn revoke(&self, client_id: &str, access_token: &str) -> TraktResult<()> {
        let url = format!("{}/oauth/revoke", self.auth);
        let body = json!({ "client_id": client_id, "token": access_token });
        self.send(Method::POST, url, client_id, None, Some(&body)).await.map(|_| ())
    }

    pub async fn get<T: serde::de::DeserializeOwned>(
        &self,
        client_id: &str,
        access_token: &str,
        path: &str,
    ) -> TraktResult<T> {
        let url = format!("{}{path}", self.api);
        read(self.send(Method::GET, url, client_id, Some(access_token), None).await?).await
    }

    pub async fn post(
        &self,
        client_id: &str,
        access_token: &str,
        path: &str,
        body: &Value,
    ) -> TraktResult<()> {
        let url = format!("{}{path}", self.api);
        let response = self.send(Method::POST, url, client_id, Some(access_token), Some(body)).await?;
        // 409 means that Trakt just recorded this very play.
        if response.status() == StatusCode::CONFLICT {
            return Ok(());
        }
        check(&response)
    }
}

fn check(response: &reqwest::Response) -> TraktResult<()> {
    match response.status() {
        status if status.is_success() => Ok(()),
        StatusCode::UNAUTHORIZED => Err(TraktError::SignInExpired),
        StatusCode::FORBIDDEN => Err(TraktError::AppRefused),
        StatusCode::TOO_MANY_REQUESTS => Err(TraktError::SlowDown(
            outbound::retry_after(response.headers()).unwrap_or(DEFAULT_SLOW_DOWN),
        )),
        status if matches!(status.as_u16(), 420 | 426) => Err(TraktError::PlanLimit),
        StatusCode::LOCKED => Err(TraktError::Unavailable("this Trakt account is locked".to_string())),
        status if status.is_client_error() => Err(TraktError::Rejected(status)),
        status => Err(TraktError::Unavailable(format!("HTTP {status}"))),
    }
}

async fn read<T: serde::de::DeserializeOwned>(mut response: reqwest::Response) -> TraktResult<T> {
    check(&response)?;
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(unavailable)? {
        if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(TraktError::Unavailable("the answer is too large".to_string()));
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body)
        .map_err(|_| TraktError::Unavailable("the answer was not understood".to_string()))
}
