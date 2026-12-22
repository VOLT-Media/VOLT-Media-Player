//! Multi-account roster kept on a client: saved servers and the accounts
//! signed in to them, keyed by `(serverId, userId)`.
//!
//! The roster holds only presentation data (names, last used, whether a
//! session is stored). Secrets — client tokens and refresh tokens — live in
//! platform secure storage keyed by [`AccountKey::storage_suffix`] /
//! [`client_token_storage_key`], never in the serialised roster.

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const ROSTER_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountKey {
    pub server_id: String,
    pub user_id: String,
}

impl AccountKey {
    pub fn new(server_id: impl Into<String>, user_id: impl Into<String>) -> Self {
        Self {
            server_id: server_id.into(),
            user_id: user_id.into(),
        }
    }

    /// Stable suffix for secure-storage keys (refresh tokens).
    pub fn storage_suffix(&self) -> String {
        format!("{}.{}", storage_safe(&self.server_id), storage_safe(&self.user_id))
    }
}

/// Secure-storage key for a server's client token.
pub fn client_token_storage_key(server_id: &str) -> String {
    format!("volt.client_token.{}", storage_safe(server_id))
}

/// Secure-storage key for an account's refresh token.
pub fn refresh_token_storage_key(key: &AccountKey) -> String {
    format!("volt.refresh_token.{}", key.storage_suffix())
}

fn storage_safe(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '_'
            }
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedServer {
    /// Server id from the handshake once approved; the endpoint until then.
    pub id: String,
    pub endpoint: String,
    /// Name the server reports.
    #[serde(default)]
    pub name: Option<String>,
    /// Local label the person chose; wins over [`Self::name`] for display.
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub last_used_at_ms: u64,
}

impl SavedServer {
    pub fn new(endpoint: impl Into<String>) -> Self {
        let endpoint = endpoint.into();
        Self {
            id: endpoint.clone(),
            endpoint,
            name: None,
            label: None,
            last_used_at_ms: 0,
        }
    }

    pub fn display_name(&self) -> &str {
        self.label
            .as_deref()
            .filter(|label| !label.trim().is_empty())
            .or(self.name.as_deref().filter(|name| !name.trim().is_empty()))
            .unwrap_or(&self.endpoint)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedAccount {
    pub server_id: String,
    pub user_id: String,
    pub username: String,
    pub display_name: String,
    #[serde(default)]
    pub avatar_url: Option<String>,
    #[serde(default)]
    pub last_used_at_ms: u64,
    /// Whether a resumable session (refresh token / cookie) is stored.
    #[serde(default)]
    pub signed_in: bool,
}

impl SavedAccount {
    pub fn key(&self) -> AccountKey {
        AccountKey::new(self.server_id.clone(), self.user_id.clone())
    }
}

/// What [`AccountRoster::forget_server`] removed, so the caller can delete the
/// matching secrets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForgottenServer {
    pub server: SavedServer,
    pub accounts: Vec<AccountKey>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountRoster {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    servers: Vec<SavedServer>,
    #[serde(default)]
    accounts: Vec<SavedAccount>,
    #[serde(default)]
    active_server_id: Option<String>,
    #[serde(default)]
    active_account: Option<AccountKey>,
}

impl AccountRoster {
    pub fn new() -> Self {
        Self {
            version: ROSTER_VERSION,
            ..Self::default()
        }
    }

    /// Lenient decode: a corrupt roster starts empty rather than failing
    /// startup.
    pub fn from_json(value: &Value) -> Self {
        let mut roster: Self = serde_json::from_value(value.clone()).unwrap_or_default();
        roster.version = ROSTER_VERSION;
        roster
            .accounts
            .retain(|account| !account.server_id.is_empty() && !account.user_id.is_empty());
        roster
    }

    pub fn from_json_str(raw: &str) -> Self {
        serde_json::from_str::<Value>(raw)
            .map(|value| Self::from_json(&value))
            .unwrap_or_else(|_| Self::new())
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    // --- servers -----------------------------------------------------------

    /// Servers, most recently used first.
    pub fn servers(&self) -> Vec<&SavedServer> {
        let mut servers: Vec<&SavedServer> = self.servers.iter().collect();
        servers.sort_by_key(|server| std::cmp::Reverse(server.last_used_at_ms));
        servers
    }

    pub fn server(&self, server_id: &str) -> Option<&SavedServer> {
        self.servers.iter().find(|server| server.id == server_id)
    }

    pub fn server_by_endpoint(&self, endpoint: &str) -> Option<&SavedServer> {
        self.servers
            .iter()
            .find(|server| server.endpoint == endpoint)
    }

    /// Insert or update a server, matched by id or endpoint. When a server
    /// saved under its endpoint learns its real id, its accounts follow.
    pub fn upsert_server(&mut self, server: SavedServer) -> &SavedServer {
        let existing = self
            .servers
            .iter()
            .position(|saved| saved.id == server.id)
            .or_else(|| {
                self.servers
                    .iter()
                    .position(|saved| saved.endpoint == server.endpoint)
            });
        let index = match existing {
            Some(index) => {
                let previous_id = self.servers[index].id.clone();
                let saved = &mut self.servers[index];
                saved.endpoint = server.endpoint;
                if server.name.is_some() {
                    saved.name = server.name;
                }
                if server.label.is_some() {
                    saved.label = server.label;
                }
                saved.last_used_at_ms = saved.last_used_at_ms.max(server.last_used_at_ms);
                if previous_id != server.id {
                    saved.id = server.id.clone();
                    self.rekey_server(&previous_id, &server.id);
                }
                index
            }
            None => {
                self.servers.push(server);
                self.servers.len() - 1
            }
        };
        &self.servers[index]
    }

    fn rekey_server(&mut self, previous_id: &str, next_id: &str) {
        for account in &mut self.accounts {
            if account.server_id == previous_id {
                account.server_id = next_id.to_string();
            }
        }
        if self.active_server_id.as_deref() == Some(previous_id) {
            self.active_server_id = Some(next_id.to_string());
        }
        if let Some(active) = &mut self.active_account
            && active.server_id == previous_id
        {
            active.server_id = next_id.to_string();
        }
    }

    pub fn rename_server(&mut self, server_id: &str, label: Option<String>) -> bool {
        let Some(server) = self.servers.iter_mut().find(|server| server.id == server_id) else {
            return false;
        };
        server.label = label
            .map(|label| label.trim().to_string())
            .filter(|label| !label.is_empty());
        true
    }

    pub fn touch_server(&mut self, server_id: &str, now_ms: u64) {
        if let Some(server) = self.servers.iter_mut().find(|server| server.id == server_id) {
            server.last_used_at_ms = now_ms;
        }
        self.active_server_id = Some(server_id.to_string());
    }

    pub fn active_server(&self) -> Option<&SavedServer> {
        self.active_server_id
            .as_deref()
            .and_then(|server_id| self.server(server_id))
    }

    pub fn forget_server(&mut self, server_id: &str) -> Option<ForgottenServer> {
        let index = self.servers.iter().position(|server| server.id == server_id)?;
        let server = self.servers.remove(index);
        let accounts = self
            .accounts
            .iter()
            .filter(|account| account.server_id == server_id)
            .map(SavedAccount::key)
            .collect();
        self.accounts.retain(|account| account.server_id != server_id);
        if self.active_server_id.as_deref() == Some(server_id) {
            self.active_server_id = None;
        }
        if self
            .active_account
            .as_ref()
            .is_some_and(|active| active.server_id == server_id)
        {
            self.active_account = None;
        }
        Some(ForgottenServer { server, accounts })
    }

    // --- accounts ----------------------------------------------------------

    /// Accounts saved for a server, most recently used first.
    pub fn accounts_for_server(&self, server_id: &str) -> Vec<&SavedAccount> {
        let mut accounts: Vec<&SavedAccount> = self
            .accounts
            .iter()
            .filter(|account| account.server_id == server_id)
            .collect();
        accounts.sort_by(|a, b| {
            b.last_used_at_ms
                .cmp(&a.last_used_at_ms)
                .then_with(|| a.display_name.cmp(&b.display_name))
        });
        accounts
    }

    pub fn account(&self, key: &AccountKey) -> Option<&SavedAccount> {
        self.accounts.iter().find(|account| account.key() == *key)
    }

    /// Record a successful sign-in: saves or refreshes the tile, marks it
    /// signed in and makes it the active account.
    pub fn remember_account(&mut self, mut account: SavedAccount, now_ms: u64) -> AccountKey {
        let key = account.key();
        account.last_used_at_ms = now_ms;
        account.signed_in = true;
        match self.accounts.iter_mut().find(|saved| saved.key() == key) {
            Some(saved) => {
                saved.username = account.username;
                saved.display_name = account.display_name;
                if account.avatar_url.is_some() {
                    saved.avatar_url = account.avatar_url;
                }
                saved.last_used_at_ms = now_ms;
                saved.signed_in = true;
            }
            None => self.accounts.push(account),
        }
        self.active_account = Some(key.clone());
        self.active_server_id = Some(key.server_id.clone());
        key
    }

    /// Sign out but keep the tile, so the account can sign in again with its
    /// username pre-filled.
    pub fn sign_out(&mut self, key: &AccountKey) -> bool {
        let Some(account) = self.accounts.iter_mut().find(|saved| saved.key() == *key) else {
            return false;
        };
        account.signed_in = false;
        if self.active_account.as_ref() == Some(key) {
            self.active_account = None;
        }
        true
    }

    /// Remove the tile entirely (Remove from this device).
    pub fn remove_account(&mut self, key: &AccountKey) -> Option<SavedAccount> {
        let index = self.accounts.iter().position(|saved| saved.key() == *key)?;
        if self.active_account.as_ref() == Some(key) {
            self.active_account = None;
        }
        Some(self.accounts.remove(index))
    }

    pub fn set_active(&mut self, key: Option<AccountKey>) {
        if let Some(key) = &key {
            self.active_server_id = Some(key.server_id.clone());
        }
        self.active_account = key;
    }

    pub fn active_account(&self) -> Option<&SavedAccount> {
        self.active_account.as_ref().and_then(|key| self.account(key))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{
        AccountKey, AccountRoster, SavedAccount, SavedServer, client_token_storage_key,
        refresh_token_storage_key,
    };

    fn account(server_id: &str, user_id: &str, name: &str) -> SavedAccount {
        SavedAccount {
            server_id: server_id.to_string(),
            user_id: user_id.to_string(),
            username: name.to_lowercase(),
            display_name: name.to_string(),
            avatar_url: None,
            last_used_at_ms: 0,
            signed_in: false,
        }
    }

    #[test]
    fn remembers_accounts_per_server_most_recent_first() {
        let mut roster = AccountRoster::new();
        roster.upsert_server(SavedServer::new("https://a.example"));
        roster.remember_account(account("https://a.example", "u1", "Alex"), 10);
        roster.remember_account(account("https://a.example", "u2", "Blair"), 20);
        roster.remember_account(account("srv_b", "u1", "Casey"), 30);

        let names: Vec<&str> = roster
            .accounts_for_server("https://a.example")
            .iter()
            .map(|account| account.display_name.as_str())
            .collect();
        assert_eq!(names, vec!["Blair", "Alex"]);
        assert_eq!(
            roster.active_account().map(|account| account.display_name.as_str()),
            Some("Casey")
        );
        assert!(roster.accounts_for_server("https://a.example")[0].signed_in);
    }

    #[test]
    fn same_user_on_two_servers_are_distinct_accounts() {
        let mut roster = AccountRoster::new();
        roster.remember_account(account("srv_a", "u1", "Alex"), 1);
        roster.remember_account(account("srv_b", "u1", "Alex"), 2);
        assert_eq!(roster.accounts_for_server("srv_a").len(), 1);
        assert_eq!(roster.accounts_for_server("srv_b").len(), 1);
    }

    #[test]
    fn re_remembering_updates_in_place() {
        let mut roster = AccountRoster::new();
        roster.remember_account(account("srv", "u1", "Alex"), 1);
        let mut renamed = account("srv", "u1", "Alex Doe");
        renamed.username = "alexd".to_string();
        roster.remember_account(renamed, 5);

        let accounts = roster.accounts_for_server("srv");
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0].display_name, "Alex Doe");
        assert_eq!(accounts[0].username, "alexd");
        assert_eq!(accounts[0].last_used_at_ms, 5);
    }

    #[test]
    fn sign_out_keeps_the_tile_and_remove_drops_it() {
        let mut roster = AccountRoster::new();
        let key = roster.remember_account(account("srv", "u1", "Alex"), 1);

        assert!(roster.sign_out(&key));
        let saved = roster.account(&key).expect("tile kept");
        assert!(!saved.signed_in);
        assert!(roster.active_account().is_none());

        assert!(roster.remove_account(&key).is_some());
        assert!(roster.account(&key).is_none());
        assert!(roster.remove_account(&key).is_none());
    }

    #[test]
    fn server_learning_its_id_rekeys_accounts() {
        let mut roster = AccountRoster::new();
        roster.upsert_server(SavedServer::new("http://10.0.0.2:7070"));
        roster.remember_account(account("http://10.0.0.2:7070", "u1", "Alex"), 1);

        let mut identified = SavedServer::new("http://10.0.0.2:7070");
        identified.id = "srv_1".to_string();
        identified.name = Some("Den".to_string());
        roster.upsert_server(identified);

        assert_eq!(roster.servers().len(), 1);
        assert_eq!(roster.server("srv_1").unwrap().display_name(), "Den");
        assert_eq!(roster.accounts_for_server("srv_1").len(), 1);
        assert_eq!(
            roster.active_account().unwrap().key(),
            AccountKey::new("srv_1", "u1")
        );
    }

    #[test]
    fn rename_and_forget_server() {
        let mut roster = AccountRoster::new();
        let mut server = SavedServer::new("https://a.example");
        server.id = "srv_a".to_string();
        server.name = Some("Server".to_string());
        roster.upsert_server(server);
        roster.remember_account(account("srv_a", "u1", "Alex"), 1);
        roster.remember_account(account("srv_a", "u2", "Blair"), 2);
        roster.remember_account(account("srv_b", "u3", "Casey"), 3);

        assert!(roster.rename_server("srv_a", Some("  Living room ".to_string())));
        assert_eq!(roster.server("srv_a").unwrap().display_name(), "Living room");
        assert!(roster.rename_server("srv_a", Some("   ".to_string())));
        assert_eq!(roster.server("srv_a").unwrap().display_name(), "Server");

        roster.set_active(Some(AccountKey::new("srv_a", "u1")));
        let forgotten = roster.forget_server("srv_a").expect("server existed");
        assert_eq!(forgotten.accounts.len(), 2);
        assert!(roster.server("srv_a").is_none());
        assert!(roster.accounts_for_server("srv_a").is_empty());
        assert_eq!(roster.accounts_for_server("srv_b").len(), 1);
        assert!(roster.active_account().is_none());
        assert!(roster.forget_server("srv_a").is_none());
    }

    #[test]
    fn servers_sort_by_last_use_and_track_active() {
        let mut roster = AccountRoster::new();
        roster.upsert_server(SavedServer::new("https://a"));
        roster.upsert_server(SavedServer::new("https://b"));
        roster.touch_server("https://b", 5);
        roster.touch_server("https://a", 9);
        let endpoints: Vec<&str> = roster
            .servers()
            .iter()
            .map(|server| server.endpoint.as_str())
            .collect();
        assert_eq!(endpoints, vec!["https://a", "https://b"]);
        assert_eq!(roster.active_server().unwrap().endpoint, "https://a");
    }

    #[test]
    fn round_trips_json_and_tolerates_garbage() {
        let mut roster = AccountRoster::new();
        roster.upsert_server(SavedServer::new("https://a"));
        roster.remember_account(account("https://a", "u1", "Alex"), 7);
        let restored = AccountRoster::from_json(&roster.to_json());
        assert_eq!(restored, roster);

        assert_eq!(AccountRoster::from_json_str("not json"), AccountRoster::new());
        let partial = AccountRoster::from_json(&json!({
            "accounts": [{ "serverId": "", "userId": "u", "username": "x", "displayName": "X" }]
        }));
        assert!(partial.accounts_for_server("").is_empty());
    }

    #[test]
    fn storage_keys_are_filesystem_and_keychain_safe() {
        assert_eq!(
            client_token_storage_key("https://a.example:7070"),
            "volt.client_token.https___a_example_7070"
        );
        assert_eq!(
            refresh_token_storage_key(&AccountKey::new("srv_1", "user-1")),
            "volt.refresh_token.srv_1.user-1"
        );
    }
}
