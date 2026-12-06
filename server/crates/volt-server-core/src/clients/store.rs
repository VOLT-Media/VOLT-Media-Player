use std::str::FromStr;

use anyhow::{Context, Result};
use uuid::Uuid;
use volt_model::common::time::TimestampMs;
use volt_model::identity::ids::UserId;

use crate::clients::model::{
    AuthorizedClient, ClientAuthorizationError, ClientAuthorizationState, ServerAccessPolicy, StoredClient,
};
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{
    SqlArg, SqlExec, SqlRow, SqlRuntime, SqlTx, StoreDatastore, TxFuture,
};

const CLIENT_COLUMNS: &str = "
    client_id, client_device_id, name, platform, state, pairing_code, token_hash,
    token_issued, requested_at_ms, decided_at_ms, decided_by_user_id, last_seen_at_ms,
    remote_address
";

#[derive(Clone)]
pub(crate) struct ClientStore {
    datastore: StoreDatastore,
}

impl std::fmt::Debug for ClientStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("ClientStore").finish_non_exhaustive()
    }
}

impl ClientStore {
    pub fn new(datastore: StoreDatastore) -> Self {
        Self { datastore }
    }

    pub(crate) fn with_transaction<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: for<'tx, 'db> Fn(&'tx mut SqlTx<'db>) -> TxFuture<'tx, T> + Send + Sync + 'static,
    {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "client_authorization_transaction", f).await
        })
    }

    pub fn find_by_device_id(&self, client_device_id: &str) -> Result<Option<StoredClient>> {
        self.fetch_optional(
            "client_device_id = {}",
            SqlArg::Text(client_device_id.to_string()),
        )
    }

    pub fn find_by_id(&self, client_id: Uuid) -> Result<Option<StoredClient>> {
        self.fetch_optional("client_id = {}", SqlArg::Text(client_id.to_string()))
    }

    pub fn find_pending_by_pairing_code(&self, pairing_code: &str) -> Result<Option<StoredClient>> {
        Ok(self
            .fetch_optional("pairing_code = {}", SqlArg::Text(pairing_code.to_string()))?
            .filter(|stored| stored.client.state == ClientAuthorizationState::Pending))
    }

    pub fn find_by_token_hash(&self, token_hash: &str) -> Result<Option<StoredClient>> {
        self.fetch_optional("token_hash = {}", SqlArg::Text(token_hash.to_string()))
    }

    pub fn list(&self, state: Option<ClientAuthorizationState>) -> Result<Vec<AuthorizedClient>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            let rows = match state {
                Some(state) => {
                    SqlRuntime::fetch_all(
                        datastore.read_exec(),
                        &format!(
                            "SELECT {CLIENT_COLUMNS} FROM authorized_clients
                              WHERE state = {{}}
                              ORDER BY requested_at_ms DESC"
                        ),
                        &[SqlArg::Text(state.as_str().to_string())],
                    )
                    .await?
                }
                None => {
                    SqlRuntime::fetch_all(
                        datastore.read_exec(),
                        &format!(
                            "SELECT {CLIENT_COLUMNS} FROM authorized_clients
                              ORDER BY requested_at_ms DESC"
                        ),
                        &[],
                    )
                    .await?
                }
            };
            rows.iter()
                .map(|row| row_to_stored_client(row).map(|stored| stored.client))
                .collect()
        })
    }

    pub fn pairing_code_in_use(&self, pairing_code: &str) -> Result<bool> {
        Ok(self
            .fetch_optional("pairing_code = {}", SqlArg::Text(pairing_code.to_string()))?
            .is_some())
    }

    pub fn touch_last_seen(&self, client_id: Uuid, at: TimestampMs) -> Result<()> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "touch_client_last_seen", move |tx| {
                Box::pin(async move {
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "UPDATE authorized_clients SET last_seen_at_ms = {} WHERE client_id = {}",
                        &[timestamp_arg(at)?, SqlArg::Text(client_id.to_string())],
                    )
                    .await?;
                    Ok(())
                })
            })
            .await
        })
    }

    pub fn load_policy(&self) -> Result<ServerAccessPolicy> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            let row = SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "SELECT account_creation_allowed, trust_loopback_clients
                   FROM server_access_policy
                  WHERE policy_id = 1",
                &[],
            )
            .await?;
            match row {
                Some(row) => Ok(ServerAccessPolicy {
                    account_creation_allowed: row.bool("account_creation_allowed")?,
                    trust_loopback_clients: row.bool("trust_loopback_clients")?,
                }),
                None => Ok(ServerAccessPolicy::default()),
            }
        })
    }

    fn fetch_optional(&self, predicate: &str, arg: SqlArg) -> Result<Option<StoredClient>> {
        let datastore = self.datastore.clone();
        let sql = format!("SELECT {CLIENT_COLUMNS} FROM authorized_clients WHERE {predicate}");
        wait_for_sql(async move {
            SqlRuntime::fetch_optional(datastore.read_exec(), &sql, &[arg])
                .await?
                .as_ref()
                .map(row_to_stored_client)
                .transpose()
        })
    }
}

pub(crate) async fn save_client_tx(
    tx: &mut SqlTx<'_>,
    stored: &StoredClient,
    expected: Option<&StoredClient>,
) -> Result<()> {
    let client = &stored.client;
    let mut args = vec![
        SqlArg::Text(client.client_device_id.clone()),
        SqlArg::Text(client.name.clone()),
        SqlArg::Text(client.platform.clone()),
        SqlArg::Text(client.state.as_str().to_string()),
        SqlArg::OptText(client.pairing_code.clone()),
        SqlArg::OptText(stored.token_hash.clone()),
        SqlArg::Bool(stored.token_issued),
        timestamp_arg(client.requested_at)?,
        opt_timestamp_arg(client.decided_at)?,
        SqlArg::OptText(client.decided_by.map(|user_id| user_id.to_string())),
        opt_timestamp_arg(client.last_seen_at)?,
        SqlArg::OptText(client.remote_address.clone()),
        SqlArg::Text(client.id.to_string()),
    ];
    let sql = if expected.is_none() {
        "
        INSERT INTO authorized_clients (
            client_device_id, name, platform, state, pairing_code, token_hash, token_issued,
            requested_at_ms, decided_at_ms, decided_by_user_id, last_seen_at_ms, remote_address,
            client_id
        )
        VALUES ({}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {})
        "
    } else {
        "
        UPDATE authorized_clients
           SET client_device_id = {}, name = {}, platform = {}, state = {}, pairing_code = {},
               token_hash = {}, token_issued = {}, requested_at_ms = {}, decided_at_ms = {},
               decided_by_user_id = {}, last_seen_at_ms = {}, remote_address = {}
         WHERE client_id = {}
           AND state = {} AND COALESCE(token_hash, '') = {}
           AND requested_at_ms = {} AND COALESCE(decided_at_ms, -1) = {}
        "
    };
    if let Some(previous) = expected {
        args.extend([
            SqlArg::Text(previous.client.state.as_str().to_string()),
            SqlArg::Text(previous.token_hash.clone().unwrap_or_default()),
            timestamp_arg(previous.client.requested_at)?,
            SqlArg::I64(previous.client.decided_at.map_or(-1, |at| at.0 as i64)),
        ]);
    }
    if SqlRuntime::execute(SqlExec::Tx(tx), sql, &args).await? != 1 {
        return Err(ClientAuthorizationError::StateChanged.into());
    }
    Ok(())
}

pub(crate) async fn save_policy_tx(tx: &mut SqlTx<'_>, policy: &ServerAccessPolicy, expected: &ServerAccessPolicy) -> Result<()> {
    let affected = SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        INSERT INTO server_access_policy (
            policy_id, account_creation_allowed, trust_loopback_clients, updated_at_ms
        )
        VALUES (1, {}, {}, {})
        ON CONFLICT (policy_id) DO UPDATE
            SET account_creation_allowed = excluded.account_creation_allowed,
                trust_loopback_clients = excluded.trust_loopback_clients,
                updated_at_ms = excluded.updated_at_ms
            WHERE server_access_policy.account_creation_allowed = {}
              AND server_access_policy.trust_loopback_clients = {}
        ",
        &[
            SqlArg::Bool(policy.account_creation_allowed),
            SqlArg::Bool(policy.trust_loopback_clients),
            timestamp_arg(TimestampMs::now())?,
            SqlArg::Bool(expected.account_creation_allowed),
            SqlArg::Bool(expected.trust_loopback_clients),
        ],
    )
    .await?;
    if affected != 1 { return Err(ClientAuthorizationError::StateChanged.into()); }
    Ok(())
}

/// Revokes every live session (and its refresh tokens) that was opened from the
/// device registered under this client's device id.
pub(crate) async fn revoke_sessions_for_client_device_tx(
    tx: &mut SqlTx<'_>,
    client_device_id: &str,
) -> Result<u32> {
    let now = timestamp_arg(TimestampMs::now())?;
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        UPDATE refresh_tokens
           SET revoked_at_ms = {}
         WHERE revoked_at_ms IS NULL
           AND session_id IN (
               SELECT s.session_id
                 FROM sessions s
                 JOIN devices d ON d.device_id = s.device_id
                WHERE d.client_device_id = {}
           )
        ",
        &[now.clone(), SqlArg::Text(client_device_id.to_string())],
    )
    .await?;
    let revoked = SqlRuntime::execute(
        SqlExec::Tx(tx),
        "
        UPDATE sessions
           SET revoked_at_ms = {}
         WHERE revoked_at_ms IS NULL
           AND device_id IN (SELECT device_id FROM devices WHERE client_device_id = {})
        ",
        &[now, SqlArg::Text(client_device_id.to_string())],
    )
    .await?;
    u32::try_from(revoked).context("revoked session count does not fit in u32")
}

fn row_to_stored_client(row: &SqlRow) -> Result<StoredClient> {
    Ok(StoredClient {
        client: AuthorizedClient {
            id: Uuid::parse_str(&row.text("client_id")?)?,
            client_device_id: row.text("client_device_id")?,
            name: row.text("name")?,
            platform: row.text("platform")?,
            state: ClientAuthorizationState::from_str(&row.text("state")?)?,
            pairing_code: row.opt_text("pairing_code")?,
            requested_at: timestamp_from_i64(row.i64("requested_at_ms")?)?,
            decided_at: row
                .opt_i64("decided_at_ms")?
                .map(timestamp_from_i64)
                .transpose()?,
            decided_by: row
                .opt_text("decided_by_user_id")?
                .map(|value| UserId::from_str(&value))
                .transpose()?,
            last_seen_at: row
                .opt_i64("last_seen_at_ms")?
                .map(timestamp_from_i64)
                .transpose()?,
            remote_address: row.opt_text("remote_address")?,
        },
        token_hash: row.opt_text("token_hash")?,
        token_issued: row.bool("token_issued")?,
    })
}

fn timestamp_arg(timestamp: TimestampMs) -> Result<SqlArg> {
    Ok(SqlArg::I64(
        i64::try_from(timestamp.0).context("timestamp does not fit in SQL integer")?,
    ))
}

fn opt_timestamp_arg(timestamp: Option<TimestampMs>) -> Result<SqlArg> {
    Ok(SqlArg::OptI64(
        timestamp
            .map(|timestamp| i64::try_from(timestamp.0))
            .transpose()
            .context("timestamp does not fit in SQL integer")?,
    ))
}

fn timestamp_from_i64(value: i64) -> Result<TimestampMs> {
    Ok(TimestampMs(
        u64::try_from(value).context("timestamp is negative")?,
    ))
}

#[cfg(test)]
mod policy_tests {
    use super::*;
    #[test]
    fn stale_policy_save_cannot_restore_a_changed_security_toggle() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut config = crate::AppConfig::default();
        config.database_path = root.path().join("volt.sqlite3");
        config.search_data_dir = root.path().join("search");
        config.smg_base_url = None;
        let app = crate::App::new(config)?;
        let store = ClientStore::new(app.datastore().datastore());
        let original = store.load_policy()?;
        let disabled_trust = ServerAccessPolicy { trust_loopback_clients: false, ..original };
        store.with_transaction(move |tx| Box::pin(async move { save_policy_tx(tx, &disabled_trust, &original).await }))?;
        let changed_signup = ServerAccessPolicy { account_creation_allowed: true, ..original };
        assert!(store.with_transaction(move |tx| Box::pin(async move { save_policy_tx(tx, &changed_signup, &original).await })).is_err());
        assert_eq!(store.load_policy()?, disabled_trust);
        Ok(())
    }
}
