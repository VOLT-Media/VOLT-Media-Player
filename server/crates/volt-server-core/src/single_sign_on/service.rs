use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use argon2::password_hash::rand_core::{OsRng, RngCore};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use volt_model::identity::ids::UserId;

use super::provider::{self, Exchange, Reach};
use super::store::SingleSignOnStore;
use super::{
    ConnectedAccount, Identity, NewPeople, Provider, ProviderInput, Purpose, REDIRECT_PATH,
    SingleSignOnError, Started, Usage,
};
use crate::integrations::outbound;
use crate::persistence::sql::runtime::StoreDatastore;

/// Long enough to find a phone and approve a sign-in at the provider.
const ATTEMPT_LIFETIME: Duration = Duration::from_secs(10 * 60);
/// 32 random bytes in base64.
const SECRET_CHARS: usize = 43;
const MAX_ATTEMPTS: usize = 1_000;
const MAX_ADDRESSES: usize = 10;
const MAX_ALLOWED_EMAILS: usize = 200;
const MAX_NAME_CHARS: usize = 40;
const MAX_CREDENTIAL_CHARS: usize = 1_000;

/// Anybody can get an address here, so the whole domain says nothing about who they are.
const PUBLIC_MAIL_DOMAINS: [&str; 18] = [
    "aol.com", "gmail.com", "gmx.com", "gmx.de", "gmx.net", "googlemail.com", "hotmail.com",
    "icloud.com", "live.com", "mail.com", "me.com", "msn.com", "outlook.com", "proton.me",
    "protonmail.com", "web.de", "yahoo.com", "yandex.com",
];

/// Sign-ins that are on their way. They live in memory: a restart only means starting
/// again.
type Attempts = HashMap<String, Attempt>;

struct Attempt {
    browser: [u8; 32],
    purpose: Purpose,
    expires_at: Instant,
    stage: Stage,
}

enum Stage {
    /// The browser is at the provider.
    Away(Box<Exchange>),
    /// The provider vouched for them, and VOLT still needs a PIN or a code.
    Known(Identity),
}

#[derive(Clone)]
pub struct SingleSignOnService {
    store: SingleSignOnStore,
    own_port: Arc<AtomicU16>,
    attempts: Arc<Mutex<Attempts>>,
}

/// Somebody the provider vouched for.
pub(crate) struct Finished {
    pub provider: Provider,
    pub purpose: Purpose,
    pub identity: Identity,
    browser: [u8; 32],
    expires_at: Instant,
}

impl std::fmt::Debug for SingleSignOnService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("SingleSignOnService").finish_non_exhaustive()
    }
}

impl SingleSignOnService {
    pub fn new(datastore: StoreDatastore, own_port: u16) -> Self {
        Self {
            store: SingleSignOnStore::new(datastore),
            own_port: Arc::new(AtomicU16::new(own_port)),
            attempts: Arc::default(),
        }
    }

    pub(crate) fn set_own_port(&self, port: u16) {
        self.own_port.store(port, Ordering::Relaxed);
    }

    /// The owner's setup, whether or not it is turned on.
    pub fn provider(&self) -> Result<Option<Provider>> {
        self.store.provider()
    }

    /// The provider people can sign in with right now.
    pub fn active(&self) -> Result<Option<Provider>> {
        Ok(self.store.provider()?.filter(|provider| provider.enabled))
    }

    pub fn usage(&self) -> Result<Usage> {
        match self.store.provider()? {
            Some(provider) => self.store.usage(&provider.issuer),
            None => Ok(Usage::default()),
        }
    }

    /// Checks the setup against the provider before turning it on. Turning it off never
    /// needs the provider, so a broken one can always be switched off.
    pub async fn save(&self, input: ProviderInput) -> Result<Provider> {
        let mut provider = checked(input, self.store.provider()?)?;
        if provider.enabled {
            let endpoints = provider::check(&provider.issuer, self.reach(&provider))
                .await
                .map_err(|error| anyhow!("The provider can’t be used yet. {error}"))?;
            // Accounts are filed under the provider's own spelling.
            provider.issuer = endpoints.issuer;
        }
        self.store.save(provider.clone())?;
        self.attempts.lock().clear();
        Ok(provider)
    }

    pub fn remove(&self) -> Result<()> {
        self.store.remove()?;
        self.attempts.lock().clear();
        Ok(())
    }

    pub fn connected_account(&self, user_id: UserId) -> Result<Option<ConnectedAccount>> {
        match self.store.provider()? {
            Some(provider) => self.store.account_of(&provider.issuer, user_id),
            None => Ok(None),
        }
    }

    pub fn disconnect(&self, user_id: UserId) -> Result<bool> {
        match self.store.provider()? {
            Some(provider) => self.store.disconnect(&provider.issuer, user_id),
            None => Ok(false),
        }
    }

    pub(crate) fn connect(&self, finished: &Finished, user_id: UserId) -> Result<()> {
        self.store.connect(&finished.provider.name, &finished.identity, user_id)
    }

    pub(crate) fn user_of(&self, identity: &Identity) -> Result<Option<UserId>> {
        self.store.user_of(identity)
    }

    /// Prepares a trip to the provider. `address` is where the browser has VOLT open and
    /// has to be one the owner listed; `browser` is that browser's secret from an earlier
    /// trip, so that two open tabs don't get in each other's way.
    pub async fn start(
        &self,
        purpose: Purpose,
        address: &str,
        browser: Option<&str>,
    ) -> Result<Started> {
        let provider = self.active()?.ok_or(SingleSignOnError::NotSetUp)?;
        let Some(address) = provider.addresses.iter().find(|known| *known == address) else {
            bail!(
                "{} only works at the address {}. Open VOLT there and try again.",
                provider.name,
                provider.addresses.join(" or ")
            );
        };
        let endpoints = provider::discover(&provider.issuer, self.reach(&provider))
            .await
            .map_err(|error| unavailable(&provider, &error))?;
        let exchange = Exchange {
            endpoints,
            redirect_url: format!("{address}{REDIRECT_PATH}"),
            verifier: random_secret(),
            nonce: random_secret(),
        };
        let state = random_secret();
        let browser = browser
            .filter(|secret| secret.len() == SECRET_CHARS)
            .map_or_else(random_secret, str::to_string);
        let url = provider::authorization_url(&provider, &exchange, &state);
        let now = Instant::now();
        let mut attempts = self.attempts.lock();
        attempts.retain(|_, attempt| attempt.expires_at > now);
        if attempts.len() >= MAX_ATTEMPTS {
            bail!("Too many people are signing in at once. Try again in a few minutes.");
        }
        attempts.insert(
            state,
            Attempt {
                browser: digest(&browser),
                purpose,
                expires_at: now + ATTEMPT_LIFETIME,
                stage: Stage::Away(Box::new(exchange)),
            },
        );
        Ok(Started { url, browser })
    }

    /// Finds out who came back. Each trip counts once, unless it is kept for a PIN or code.
    pub(crate) async fn finish(
        &self,
        state: &str,
        browser: Option<&str>,
        code: &str,
        issuer: Option<&str>,
    ) -> Result<Finished> {
        let attempt = self
            .take(state, browser)
            .ok_or(SingleSignOnError::Expired)?;
        let provider = self.active()?.ok_or(SingleSignOnError::NotSetUp)?;
        let identity = match attempt.stage {
            Stage::Known(identity) => identity,
            Stage::Away(exchange) => {
                if issuer.is_some_and(|issuer| issuer != exchange.endpoints.issuer) {
                    return Err(SingleSignOnError::Expired.into());
                }
                provider::redeem(&provider, &exchange, code, self.reach(&provider))
                    .await
                    .map_err(|error| unavailable(&provider, &error))?
            }
        };
        Ok(Finished {
            provider,
            purpose: attempt.purpose,
            identity,
            browser: attempt.browser,
            expires_at: attempt.expires_at,
        })
    }

    /// Lets the same browser continue with a PIN or a code, without another trip.
    pub(crate) fn keep(&self, state: &str, finished: Finished) {
        self.attempts.lock().insert(
            state.to_string(),
            Attempt {
                browser: finished.browser,
                purpose: finished.purpose,
                expires_at: finished.expires_at,
                stage: Stage::Known(finished.identity),
            },
        );
    }

    fn take(&self, state: &str, browser: Option<&str>) -> Option<Attempt> {
        let browser = digest(browser?);
        let mut attempts = self.attempts.lock();
        let attempt = attempts.get(state)?;
        if attempt.expires_at <= Instant::now() || !bool::from(attempt.browser.ct_eq(&browser)) {
            return None;
        }
        attempts.remove(state)
    }

    fn reach(&self, provider: &Provider) -> Reach {
        Reach {
            allow_home_network: provider.allow_home_network,
            own_port: self.own_port.load(Ordering::Relaxed),
        }
    }
}

impl Provider {
    /// Whether somebody new may have an account, going by the owner's rule.
    pub(crate) fn welcomes(&self, identity: &Identity) -> Result<(), SingleSignOnError> {
        let refused =
            || Err(SingleSignOnError::NotConnected(identity.label(), self.name.clone()));
        match self.new_people {
            NewPeople::Nobody => refused(),
            NewPeople::Anyone => Ok(()),
            NewPeople::Listed => {
                // Without confirmation, people could claim any address they like.
                let Some(email) = identity.email.as_deref().filter(|_| identity.email_verified)
                else {
                    return Err(SingleSignOnError::EmailNotConfirmed(self.name.clone()));
                };
                let domain = email.rsplit_once('@').map(|(_, domain)| domain);
                let listed = self
                    .allowed_emails
                    .iter()
                    .any(|entry| entry == email || Some(entry.as_str()) == domain);
                if listed { Ok(()) } else { refused() }
            }
        }
    }

    pub fn redirect_urls(&self) -> Vec<String> {
        self.addresses.iter().map(|address| format!("{address}{REDIRECT_PATH}")).collect()
    }
}

fn unavailable(provider: &Provider, error: &anyhow::Error) -> SingleSignOnError {
    tracing::warn!(provider = %provider.name, reason = %error, "single sign-on failed");
    SingleSignOnError::Unavailable(provider.name.clone(), error.to_string())
}

pub(crate) fn random_secret() -> String {
    let mut bytes = [0_u8; 32];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

fn digest(value: &str) -> [u8; 32] {
    Sha256::digest(value.as_bytes()).into()
}

fn checked(input: ProviderInput, before: Option<Provider>) -> Result<Provider> {
    let name = input.name.trim().to_string();
    if name.is_empty()
        || name.chars().count() > MAX_NAME_CHARS
        || name.chars().any(char::is_control)
    {
        bail!("Give the provider a name of up to {MAX_NAME_CHARS} characters. People see it on the sign-in button.");
    }
    let issuer = provider::normalize_issuer(&input.issuer)?;
    let client_id = credential(&input.client_id, "client ID")?;
    if client_id.is_empty() {
        bail!("Enter the client ID from the provider’s settings.");
    }
    let client_secret = match input.client_secret {
        Some(secret) => Some(credential(&secret, "client secret")?).filter(|s| !s.is_empty()),
        // A secret is never sent to a different provider than it was entered for.
        None => before
            .filter(|before| before.issuer.trim_end_matches('/') == issuer.trim_end_matches('/'))
            .and_then(|before| before.client_secret),
    };
    let addresses = distinct(input.addresses.iter().map(|address| own_address(address)))?;
    if addresses.len() > MAX_ADDRESSES {
        bail!("List up to {MAX_ADDRESSES} addresses.");
    }
    if input.enabled && addresses.is_empty() {
        bail!("Enter at least one address that people open VOLT at.");
    }
    let allowed_emails = distinct(input.allowed_emails.iter().map(|entry| allowed_email(entry)))?;
    if allowed_emails.len() > MAX_ALLOWED_EMAILS {
        bail!("List up to {MAX_ALLOWED_EMAILS} email addresses and domains.");
    }
    match input.new_people {
        NewPeople::Listed if input.enabled && allowed_emails.is_empty() => {
            bail!("List the email addresses or domains that may join.");
        }
        NewPeople::Anyone if provider::is_google(&issuer) => {
            bail!("Anybody can have a Google account, so choose who may join by email address instead.");
        }
        _ => {}
    }
    Ok(Provider {
        enabled: input.enabled,
        name,
        issuer,
        client_id,
        client_secret,
        allow_home_network: input.allow_home_network,
        addresses,
        new_people: input.new_people,
        allowed_emails,
        all_libraries: input.all_libraries,
        library_ids: if input.all_libraries {
            Vec::new()
        } else {
            input.library_ids.into_iter().collect::<BTreeSet<_>>().into_iter().collect()
        },
    })
}

fn credential(value: &str, what: &str) -> Result<String> {
    let value = value.trim();
    if value.chars().count() > MAX_CREDENTIAL_CHARS || value.chars().any(char::is_control) {
        bail!("That {what} doesn’t look right. Copy it again from the provider’s settings.");
    }
    Ok(value.to_string())
}

fn distinct(values: impl Iterator<Item = Result<String>>) -> Result<Vec<String>> {
    let mut kept = Vec::new();
    for value in values {
        let value = value?;
        if !kept.contains(&value) {
            kept.push(value);
        }
    }
    Ok(kept)
}

/// Reduces an address of this server to what browsers call its origin.
fn own_address(raw: &str) -> Result<String> {
    let url = outbound::parse_address(raw)?;
    let host = url.host().ok_or_else(|| anyhow!("The address needs a host name."))?;
    if url.scheme() == "http" && !outbound::is_home_host(&host) {
        bail!("{} has to start with https://, because it isn’t on your home network.", raw.trim());
    }
    Ok(url.origin().ascii_serialization())
}

fn allowed_email(raw: &str) -> Result<String> {
    let entry = raw.trim().trim_start_matches('@').to_lowercase();
    let domain = entry.rsplit_once('@').map_or(entry.as_str(), |(_, domain)| domain);
    let plausible = !entry.starts_with('@')
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && entry.matches('@').count() <= 1
        && entry.chars().count() <= 254
        && !entry.chars().any(|character| character.is_whitespace() || character.is_control());
    if !plausible {
        bail!("“{}” isn’t an email address or a domain.", raw.trim());
    }
    if PUBLIC_MAIL_DOMAINS.contains(&entry.as_str()) {
        bail!("Anybody can get a {entry} address. List each person’s full address instead.");
    }
    Ok(entry)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> ProviderInput {
        ProviderInput {
            enabled: true,
            name: " Authentik ".into(),
            issuer: "https://id.example.com/o/volt/".into(),
            client_id: "volt".into(),
            client_secret: Some("secret".into()),
            allow_home_network: false,
            addresses: vec!["https://volt.example.com/player/".into(), "http://192.168.1.5:8096".into()],
            new_people: NewPeople::Nobody,
            allowed_emails: Vec::new(),
            all_libraries: true,
            library_ids: vec!["ignored".into()],
        }
    }

    fn problem(change: impl FnOnce(&mut ProviderInput)) -> String {
        let mut changed = input();
        change(&mut changed);
        checked(changed, None).err().expect("should be refused").to_string()
    }

    #[test]
    fn a_setup_is_tidied() {
        let saved = checked(input(), None).ok().unwrap();
        assert_eq!(saved.name, "Authentik");
        assert_eq!(saved.addresses, ["https://volt.example.com", "http://192.168.1.5:8096"]);
        assert_eq!(saved.redirect_urls()[0], "https://volt.example.com/player/sso");
        assert!(saved.library_ids.is_empty());
    }

    #[test]
    fn mistakes_that_would_let_strangers_in_are_refused() {
        assert!(problem(|i| i.addresses = vec!["http://volt.example.com".into()]).contains("https://"));
        assert!(problem(|i| i.addresses.clear()).contains("at least one address"));
        assert!(problem(|i| i.new_people = NewPeople::Listed).contains("List the email"));
        assert!(problem(|i| i.allowed_emails = vec!["@Gmail.com".into()]).contains("Anybody can get"));
        assert!(problem(|i| i.allowed_emails = vec!["anna".into()]).contains("isn’t an email"));
        assert!(problem(|i| {
            i.issuer = "https://accounts.google.com".into();
            i.new_people = NewPeople::Anyone;
        })
        .contains("Google"));
    }

    #[test]
    fn a_kept_secret_stays_with_the_provider_it_was_entered_for() {
        let before = checked(input(), None).ok();
        let mut same = input();
        same.client_secret = None;
        same.issuer = "https://id.example.com/o/volt".into();
        let kept = checked(same.clone(), before.clone()).ok().unwrap();
        assert_eq!(kept.client_secret.as_deref(), Some("secret"));

        same.issuer = "https://evil.example.com".into();
        assert_eq!(checked(same, before.clone()).ok().unwrap().client_secret, None);

        let mut cleared = input();
        cleared.client_secret = Some(String::new());
        assert_eq!(checked(cleared, before).ok().unwrap().client_secret, None);
    }

    #[test]
    fn new_people_need_a_confirmed_address_on_the_list() {
        let mut listed = input();
        listed.new_people = NewPeople::Listed;
        listed.allowed_emails = vec!["Anna@gmail.com".into(), "example.com".into()];
        let provider = checked(listed, None).ok().unwrap();
        let person = |email: &str, email_verified| Identity {
            issuer: provider.issuer.clone(),
            subject: "1".into(),
            username: None,
            name: None,
            email: Some(email.into()),
            email_verified,
        };
        assert!(provider.welcomes(&person("anna@gmail.com", true)).is_ok());
        assert!(provider.welcomes(&person("ben@example.com", true)).is_ok());
        for stranger in ["ben@gmail.com", "ben@notexample.com", "ben@example.com.evil.com", "ben@sub.example.com"] {
            assert!(matches!(
                provider.welcomes(&person(stranger, true)),
                Err(SingleSignOnError::NotConnected(..))
            ), "{stranger}");
        }
        assert!(matches!(
            provider.welcomes(&person("anna@gmail.com", false)),
            Err(SingleSignOnError::EmailNotConfirmed(_))
        ));
    }
}
