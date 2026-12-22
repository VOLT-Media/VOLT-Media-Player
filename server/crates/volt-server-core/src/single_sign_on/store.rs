use anyhow::{Context, Result, bail};
use volt_model::common::time::TimestampMs;
use volt_model::identity::ids::UserId;

use super::{ConnectedAccount, Identity, NewPeople, Provider, SingleSignOnError, Usage};
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{SqlArg, SqlExec, SqlRow, SqlRuntime, SqlTx, StoreDatastore};

#[derive(Clone)]
pub(super) struct SingleSignOnStore {
    datastore: StoreDatastore,
}

fn flag(value: bool) -> SqlArg {
    SqlArg::I64(value.into())
}

fn text(value: &str) -> SqlArg {
    SqlArg::Text(value.to_string())
}

fn now_ms() -> Result<i64> {
    Ok(i64::try_from(TimestampMs::now().0)?)
}

impl SingleSignOnStore {
    pub fn new(datastore: StoreDatastore) -> Self {
        Self { datastore }
    }

    pub fn provider(&self) -> Result<Option<Provider>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            let row = SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "SELECT enabled, name, issuer, client_id, client_secret, allow_home_network,
                        addresses_json, new_people, allowed_emails_json, all_libraries
                   FROM single_sign_on_provider WHERE singleton = 1",
                &[],
            )
            .await?;
            let Some(row) = row else { return Ok(None) };
            let libraries = SqlRuntime::fetch_all(
                datastore.read_exec(),
                "SELECT library_id FROM single_sign_on_libraries ORDER BY library_id",
                &[],
            )
            .await?;
            let library_ids =
                libraries.iter().map(|row| row.text("library_id")).collect::<Result<_>>()?;
            row_to_provider(&row, library_ids).map(Some)
        })
    }

    pub fn save(&self, provider: Provider) -> Result<()> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "save_single_sign_on", move |tx| {
                let provider = provider.clone();
                Box::pin(async move {
                    clear_provider(tx).await?;
                    tx.execute(
                        "INSERT INTO single_sign_on_provider (
                            singleton, enabled, name, issuer, client_id, client_secret,
                            allow_home_network, addresses_json, new_people,
                            allowed_emails_json, all_libraries, updated_at_ms
                         ) VALUES (1, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {})",
                        &[
                            flag(provider.enabled),
                            text(&provider.name),
                            text(&provider.issuer),
                            text(&provider.client_id),
                            SqlArg::OptText(provider.client_secret.clone()),
                            flag(provider.allow_home_network),
                            SqlArg::Text(serde_json::to_string(&provider.addresses)?),
                            text(provider.new_people.as_str()),
                            SqlArg::Text(serde_json::to_string(&provider.allowed_emails)?),
                            flag(provider.all_libraries),
                            SqlArg::I64(now_ms()?),
                        ],
                    )
                    .await?;
                    for library_id in &provider.library_ids {
                        tx.execute(
                            "INSERT INTO single_sign_on_libraries (library_id) VALUES ({})",
                            &[text(library_id)],
                        )
                        .await?;
                    }
                    Ok(())
                })
            })
            .await
        })
    }

    /// Forgets the provider and every connection to it.
    pub fn remove(&self) -> Result<()> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "remove_single_sign_on", |tx| {
                Box::pin(async move {
                    clear_provider(tx).await?;
                    tx.execute("DELETE FROM single_sign_on_accounts", &[]).await?;
                    Ok(())
                })
            })
            .await
        })
    }

    pub fn usage(&self, issuer: &str) -> Result<Usage> {
        let datastore = self.datastore.clone();
        let issuer = issuer.to_string();
        wait_for_sql(async move {
            let row = SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "SELECT COUNT(*) AS connected,
                        COUNT(CASE WHEN p.has_password = 0 THEN 1 END) AS without_password
                   FROM single_sign_on_accounts a
                   JOIN password_credentials p ON p.user_id = a.user_id
                  WHERE a.issuer = {}",
                &[SqlArg::Text(issuer)],
            )
            .await?
            .context("no usage row")?;
            Ok(Usage {
                connected: row.i64("connected")?,
                without_password: row.i64("without_password")?,
            })
        })
    }

    pub fn user_of(&self, identity: &Identity) -> Result<Option<UserId>> {
        let datastore = self.datastore.clone();
        let args = [text(&identity.issuer), text(&identity.subject)];
        wait_for_sql(async move {
            SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "SELECT user_id FROM single_sign_on_accounts WHERE issuer = {} AND subject = {}",
                &args,
            )
            .await?
            .map(|row| Ok(row.text("user_id")?.parse()?))
            .transpose()
        })
    }

    pub fn account_of(&self, issuer: &str, user_id: UserId) -> Result<Option<ConnectedAccount>> {
        let datastore = self.datastore.clone();
        let args = [text(issuer), SqlArg::Text(user_id.to_string())];
        wait_for_sql(async move {
            SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "SELECT label, connected_at_ms FROM single_sign_on_accounts
                  WHERE issuer = {} AND user_id = {}",
                &args,
            )
            .await?
            .map(|row| {
                Ok(ConnectedAccount {
                    label: row.text("label")?,
                    connected_at_ms: row.i64("connected_at_ms")?,
                })
            })
            .transpose()
        })
    }

    pub fn disconnect(&self, issuer: &str, user_id: UserId) -> Result<bool> {
        let datastore = self.datastore.clone();
        let args = [text(issuer), SqlArg::Text(user_id.to_string())];
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "disconnect_single_sign_on", move |tx| {
                let args = args.clone();
                Box::pin(async move {
                    let removed = tx
                        .execute(
                            "DELETE FROM single_sign_on_accounts WHERE issuer = {} AND user_id = {}",
                            &args,
                        )
                        .await?;
                    Ok(removed > 0)
                })
            })
            .await
        })
    }

    pub fn connect(&self, provider: &str, identity: &Identity, user_id: UserId) -> Result<()> {
        let datastore = self.datastore.clone();
        let (provider, identity) = (provider.to_string(), identity.clone());
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "connect_single_sign_on", move |tx| {
                let (provider, identity) = (provider.clone(), identity.clone());
                Box::pin(async move { connect_in(tx, &provider, &identity, user_id).await })
            })
            .await
        })
    }
}

/// Connects a provider account inside the caller's transaction. Neither side can have
/// another connection already.
pub(crate) async fn connect_in(
    tx: &mut SqlTx<'_>,
    provider: &str,
    identity: &Identity,
    user_id: UserId,
) -> Result<()> {
    let user = user_id.to_string();
    let added = tx
        .execute(
            "INSERT INTO single_sign_on_accounts (issuer, subject, user_id, label, connected_at_ms)
             VALUES ({}, {}, {}, {}, {}) ON CONFLICT DO NOTHING",
            &[
                text(&identity.issuer),
                text(&identity.subject),
                text(&user),
                SqlArg::Text(identity.label()),
                SqlArg::I64(now_ms()?),
            ],
        )
        .await?;
    if added == 1 {
        return Ok(());
    }
    let holder = SqlRuntime::fetch_optional(
        SqlExec::Tx(tx),
        "SELECT user_id FROM single_sign_on_accounts WHERE issuer = {} AND subject = {}",
        &[text(&identity.issuer), text(&identity.subject)],
    )
    .await?
    .map(|row| row.text("user_id"))
    .transpose()?;
    Err(match holder {
        Some(holder) if holder != user => {
            SingleSignOnError::ConnectedToSomebodyElse(provider.to_string())
        }
        _ => SingleSignOnError::AlreadyConnected,
    }
    .into())
}

async fn clear_provider(tx: &mut SqlTx<'_>) -> Result<()> {
    tx.execute("DELETE FROM single_sign_on_provider", &[]).await?;
    tx.execute("DELETE FROM single_sign_on_libraries", &[]).await?;
    Ok(())
}

fn row_to_provider(row: &SqlRow, library_ids: Vec<String>) -> Result<Provider> {
    Ok(Provider {
        enabled: row.i64("enabled")? != 0,
        name: row.text("name")?,
        issuer: row.text("issuer")?,
        client_id: row.text("client_id")?,
        client_secret: row.opt_text("client_secret")?,
        allow_home_network: row.i64("allow_home_network")? != 0,
        addresses: serde_json::from_str(&row.text("addresses_json")?)?,
        new_people: match row.text("new_people")?.as_str() {
            "nobody" => NewPeople::Nobody,
            "listed" => NewPeople::Listed,
            "anyone" => NewPeople::Anyone,
            other => bail!("unknown single sign-on rule '{other}'"),
        },
        allowed_emails: serde_json::from_str(&row.text("allowed_emails_json")?)?,
        all_libraries: row.i64("all_libraries")? != 0,
        library_ids,
    })
}
