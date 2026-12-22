use anyhow::{Context, Result, anyhow};
use argon2::password_hash::rand_core::{OsRng, RngCore};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use volt_model::common::time::TimestampMs;

use crate::persistence::sql::runtime::{SqlArg, SqlExec, SqlRuntime, StoreDatastore};

const JWT_ACCESS_SIGNING_SEED_NAME: &str = "jwt_access_signing_seed";
const PLAYBACK_TOKEN_PEPPER_NAME: &str = "playback_token_pepper";
const INSTALLATION_ID_NAME: &str = "installation_id";

#[derive(Clone)]
pub struct ServerSecretStore {
    datastore: StoreDatastore,
}

impl ServerSecretStore {
    pub fn new(datastore: StoreDatastore) -> Self {
        Self { datastore }
    }

    pub async fn ensure_bootstrap_secrets(&self) -> Result<()> {
        self.ensure_secret(JWT_ACCESS_SIGNING_SEED_NAME).await?;
        self.ensure_secret(PLAYBACK_TOKEN_PEPPER_NAME).await?;
        self.ensure_secret(INSTALLATION_ID_NAME).await?;
        Ok(())
    }

    pub async fn ensure_installation_id(&self) -> Result<String> {
        self.ensure_secret(INSTALLATION_ID_NAME).await
    }

    pub async fn ensure_secret(&self, secret_name: &str) -> Result<String> {
        self.ensure_secret_with(secret_name, generate_server_secret())
            .await
    }

    /// The stored secret, or `fresh` once it has been stored as the secret.
    pub async fn ensure_secret_with(&self, secret_name: &str, fresh: String) -> Result<String> {
        let secret_name = secret_name.to_string();
        SqlRuntime::run_in_transaction(&self.datastore, "ensure_server_secret", move |tx| {
            let secret_name = secret_name.clone();
            let secret_value = fresh.clone();
            Box::pin(async move {
                if let Some(row) = SqlRuntime::fetch_optional(
                    SqlExec::Tx(tx),
                    "SELECT secret_value
                           FROM server_secrets
                          WHERE secret_name = {}",
                    &[SqlArg::Text(secret_name.clone())],
                )
                .await?
                {
                    return row.text("secret_value");
                }

                let updated_at_ms = i64::try_from(TimestampMs::now().0)
                    .context("secret updated_at_ms does not fit in SQL integer")?;
                let inserted = SqlRuntime::execute(
                    SqlExec::Tx(tx),
                    "INSERT INTO server_secrets (secret_name, secret_value, updated_at_ms)
                         VALUES ({}, {}, {})",
                    &[
                        SqlArg::Text(secret_name),
                        SqlArg::Text(secret_value.clone()),
                        SqlArg::I64(updated_at_ms),
                    ],
                )
                .await?;
                if inserted != 1 {
                    return Err(anyhow!("failed to insert server secret"));
                }

                Ok(secret_value)
            })
        })
        .await
    }
}

fn generate_server_secret() -> String {
    let mut bytes = [0_u8; 32];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}
