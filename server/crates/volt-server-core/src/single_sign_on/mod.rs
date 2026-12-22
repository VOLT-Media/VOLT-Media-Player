//! Optional sign-in through the owner's own OpenID Connect provider, such as Authentik,
//! Keycloak or Google.
//!
//! It is always an extra way in. Passwords keep working whatever the provider does, so a
//! provider that is broken or misconfigured can't lock the owner out. The provider only
//! says who somebody is: account PINs, two-step sign-in, access from outside the home,
//! session limits and library access are decided by VOLT as for every other sign-in.
//!
//! A provider account is matched to a VOLT account by the provider's own subject alone.
//! Names and email addresses never connect the two, because whoever controls the
//! provider account can often change them. People connect their existing account
//! themselves, with their VOLT password.

mod provider;
mod service;
mod store;

use thiserror::Error;
use volt_model::identity::ids::{SessionId, UserId};

pub(crate) use service::{Finished, random_secret};
pub(crate) use store::connect_in;
pub use service::SingleSignOnService;

/// Where the provider sends people back to, on each of the server's addresses.
pub const REDIRECT_PATH: &str = "/player/sso";

/// Who gets a VOLT account by signing in with the provider for the first time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewPeople {
    /// Only people who already have an account and connected it.
    Nobody,
    /// Addresses, or whole domains, on the owner's list.
    Listed,
    /// Everybody the provider lets in.
    Anyone,
}

impl NewPeople {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Nobody => "nobody",
            Self::Listed => "listed",
            Self::Anyone => "anyone",
        }
    }
}

/// The owner's setup. No `Debug`: it holds the client secret.
#[derive(Clone, PartialEq, Eq)]
pub struct Provider {
    pub enabled: bool,
    pub name: String,
    pub issuer: String,
    pub client_id: String,
    pub client_secret: Option<String>,
    pub allow_home_network: bool,
    /// The addresses people open VOLT at, such as `https://volt.example.com`.
    pub addresses: Vec<String>,
    pub new_people: NewPeople,
    pub allowed_emails: Vec<String>,
    pub all_libraries: bool,
    pub library_ids: Vec<String>,
}

#[derive(Clone)]
pub struct ProviderInput {
    pub enabled: bool,
    pub name: String,
    pub issuer: String,
    pub client_id: String,
    /// `None` keeps the stored secret, and an empty one removes it.
    pub client_secret: Option<String>,
    pub allow_home_network: bool,
    pub addresses: Vec<String>,
    pub new_people: NewPeople,
    pub allowed_emails: Vec<String>,
    pub all_libraries: bool,
    pub library_ids: Vec<String>,
}

/// A provider account that is connected to a VOLT account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectedAccount {
    pub label: String,
    pub connected_at_ms: i64,
}

/// How many people depend on the provider.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub connected: i64,
    /// Of those, the people who have no password to fall back on.
    pub without_password: i64,
}

/// Who the provider says is signing in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub issuer: String,
    pub subject: String,
    pub username: Option<String>,
    pub name: Option<String>,
    pub email: Option<String>,
    pub email_verified: bool,
}

impl Identity {
    /// What people recognise the provider account by.
    pub fn label(&self) -> String {
        [&self.email, &self.username, &self.name]
            .into_iter()
            .flatten()
            .next()
            .unwrap_or(&self.subject)
            .clone()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    SignIn,
    /// Connects the provider account to the VOLT account that is already signed in.
    Connect {
        user_id: UserId,
        session_id: SessionId,
    },
}

/// Where to send the browser, and the secret that only that browser gets.
pub struct Started {
    pub url: String,
    pub browser: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SingleSignOnError {
    #[error("Signing in with another service isn’t set up on this server. Use your VOLT password.")]
    NotSetUp,
    #[error("{0} can’t be used right now. {1} You can still sign in with your VOLT password.")]
    Unavailable(String, String),
    #[error("This sign-in took too long or was started in another browser. Start again.")]
    Expired,
    #[error("{0} is not connected to a VOLT account here. If you have one, sign in with your VOLT password, then connect {1} in Settings, under Account. Otherwise ask the person who runs this server.")]
    NotConnected(String, String),
    #[error("{0} didn’t confirm which email address is yours, so VOLT can’t make an account for you. Ask the person who runs this server.")]
    EmailNotConfirmed(String),
    #[error("That {0} account is already connected to another VOLT account here.")]
    ConnectedToSomebodyElse(String),
    #[error("Your account is already connected. Disconnect it first to use a different one.")]
    AlreadyConnected,
}

impl SingleSignOnError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotSetUp => "SINGLE_SIGN_ON_OFF",
            Self::Unavailable(..) => "SINGLE_SIGN_ON_UNAVAILABLE",
            Self::Expired => "SINGLE_SIGN_ON_EXPIRED",
            Self::NotConnected(..) | Self::EmailNotConfirmed(_) => "SINGLE_SIGN_ON_NOT_CONNECTED",
            Self::ConnectedToSomebodyElse(_) | Self::AlreadyConnected => "SINGLE_SIGN_ON_CONFLICT",
        }
    }
}
