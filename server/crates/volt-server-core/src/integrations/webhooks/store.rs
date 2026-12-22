use anyhow::{Result, bail};
use uuid::Uuid;

use super::message::Message;
use super::{Delivery, DeliveryState, Webhook, WebhookFormat, WebhookInput};
use crate::integrations::media::text;
use crate::integrations::now_ms;
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{
    SqlArg, SqlExec, SqlRow, SqlRuntime, SqlTx, StoreDatastore,
};

const MAX_WEBHOOKS: i64 = 25;
/// Finished deliveries kept for the history, per webhook.
const HISTORY_LENGTH: i64 = 100;
/// A receiver that stays down for long doesn't fill the database.
const MAX_WAITING: i64 = 1_000;

const WEBHOOK_COLUMNS: &str =
    "webhook_id, name, url, format, events_json, allow_home_network, enabled, created_at_ms";
const DELIVERY_COLUMNS: &str = "delivery_id, event_type, summary, state, attempts, next_attempt_at_ms,
    response_status, error, created_at_ms, finished_at_ms";

#[derive(Clone)]
pub(super) struct WebhookStore {
    datastore: StoreDatastore,
}

/// A delivery that is due, with everything needed to send it.
#[derive(Clone)]
pub(super) struct Due {
    pub delivery_id: String,
    pub webhook_id: String,
    pub url: String,
    pub format: WebhookFormat,
    pub secret: String,
    pub allow_home_network: bool,
    pub body: String,
    pub summary: String,
    pub attempts: i64,
}

pub(super) struct Outcome {
    pub state: DeliveryState,
    pub next_attempt_at_ms: i64,
    pub response_status: Option<u16>,
    pub error: Option<String>,
}

fn flag(value: bool) -> SqlArg {
    SqlArg::I64(value.into())
}

fn read_webhook(row: &SqlRow) -> Result<Webhook> {
    Ok(Webhook {
        id: row.text("webhook_id")?,
        name: row.text("name")?,
        url: row.text("url")?,
        format: WebhookFormat::parse(&row.text("format")?),
        events: serde_json::from_str(&row.text("events_json")?)?,
        allow_home_network: row.i64("allow_home_network")? != 0,
        enabled: row.i64("enabled")? != 0,
        created_at_ms: row.i64("created_at_ms")?,
        last_delivery: None,
        waiting: 0,
    })
}

fn read_delivery(row: &SqlRow) -> Result<Delivery> {
    Ok(Delivery {
        id: row.text("delivery_id")?,
        event_type: row.text("event_type")?,
        summary: row.text("summary")?,
        state: DeliveryState::parse(&row.text("state")?),
        attempts: row.i64("attempts")?,
        next_attempt_at_ms: row.i64("next_attempt_at_ms")?,
        response_status: row.opt_i64("response_status")?,
        error: row.opt_text("error")?,
        created_at_ms: row.i64("created_at_ms")?,
        finished_at_ms: row.opt_i64("finished_at_ms")?,
    })
}

/// Queues a message for every webhook that wants it.
pub(in crate::integrations) async fn enqueue_tx(
    tx: &mut SqlTx<'_>,
    message: &Message,
    server_name: &str,
    occurred_at_ms: i64,
) -> Result<bool> {
    let webhooks = SqlRuntime::fetch_all(
        SqlExec::Tx(tx),
        &format!("SELECT {WEBHOOK_COLUMNS} FROM webhooks WHERE enabled = 1"),
        &[],
    )
    .await?;
    let mut queued = false;
    for row in &webhooks {
        let webhook = read_webhook(row)?;
        if !webhook.events.iter().any(|event| event == message.event_type) {
            continue;
        }
        let waiting = SqlRuntime::fetch_optional(
            SqlExec::Tx(tx),
            "SELECT COUNT(*) AS waiting FROM webhook_deliveries WHERE webhook_id = {} AND state = 'pending'",
            &[text(&webhook.id)],
        )
        .await?
        .map_or(Ok(0), |row| row.i64("waiting"))?;
        if waiting >= MAX_WAITING {
            continue;
        }
        let id = format!("msg_{}", Uuid::now_v7().simple());
        let body = message.body(&id, server_name, occurred_at_ms);
        insert_delivery(tx, &webhook.id, &id, message, &body).await?;
        queued = true;
    }
    Ok(queued)
}

async fn insert_delivery(
    tx: &mut SqlTx<'_>,
    webhook_id: &str,
    delivery_id: &str,
    message: &Message,
    body: &str,
) -> Result<()> {
    let now = now_ms();
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "INSERT INTO webhook_deliveries
            (delivery_id, webhook_id, event_type, summary, body, state, next_attempt_at_ms, created_at_ms)
         VALUES ({}, {}, {}, {}, {}, 'pending', {}, {})",
        &[
            text(delivery_id),
            text(webhook_id),
            text(message.event_type),
            text(&message.summary),
            text(body),
            SqlArg::I64(now),
            SqlArg::I64(now),
        ],
    )
    .await?;
    Ok(())
}

async fn finish_tx(tx: &mut SqlTx<'_>, webhook_id: &str, delivery_id: &str, outcome: &Outcome) -> Result<()> {
    let finished = outcome.state != DeliveryState::Pending;
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "UPDATE webhook_deliveries
            SET state = {}, attempts = attempts + 1, next_attempt_at_ms = {},
                response_status = {}, error = {}, finished_at_ms = {}
          WHERE delivery_id = {}",
        &[
            text(outcome.state.as_str()),
            SqlArg::I64(outcome.next_attempt_at_ms),
            SqlArg::OptI64(outcome.response_status.map(i64::from)),
            SqlArg::OptText(outcome.error.clone()),
            SqlArg::OptI64(finished.then(now_ms)),
            text(delivery_id),
        ],
    )
    .await?;
    if finished {
        SqlRuntime::execute(
            SqlExec::Tx(tx),
            "DELETE FROM webhook_deliveries
              WHERE webhook_id = {} AND state <> 'pending' AND delivery_id NOT IN (
                    SELECT delivery_id FROM webhook_deliveries
                     WHERE webhook_id = {} AND state <> 'pending'
                     ORDER BY created_at_ms DESC, delivery_id DESC LIMIT {})",
            &[text(webhook_id), text(webhook_id), SqlArg::I64(HISTORY_LENGTH)],
        )
        .await?;
    }
    Ok(())
}

impl WebhookStore {
    pub fn new(datastore: StoreDatastore) -> Self {
        Self { datastore }
    }

    pub fn list(&self) -> Result<Vec<Webhook>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                datastore.read_exec(),
                &format!("SELECT {WEBHOOK_COLUMNS} FROM webhooks ORDER BY created_at_ms, webhook_id"),
                &[],
            )
            .await?;
            let mut webhooks = Vec::with_capacity(rows.len());
            for row in &rows {
                let mut webhook = read_webhook(row)?;
                webhook.last_delivery = SqlRuntime::fetch_optional(
                    datastore.read_exec(),
                    &format!(
                        "SELECT {DELIVERY_COLUMNS} FROM webhook_deliveries
                          WHERE webhook_id = {{}} AND state <> 'pending'
                          ORDER BY finished_at_ms DESC, delivery_id DESC LIMIT 1"
                    ),
                    &[text(&webhook.id)],
                )
                .await?
                .as_ref()
                .map(read_delivery)
                .transpose()?;
                webhook.waiting = SqlRuntime::fetch_optional(
                    datastore.read_exec(),
                    "SELECT COUNT(*) AS waiting FROM webhook_deliveries
                      WHERE webhook_id = {} AND state = 'pending'",
                    &[text(&webhook.id)],
                )
                .await?
                .map_or(Ok(0), |row| row.i64("waiting"))?;
                webhooks.push(webhook);
            }
            Ok(webhooks)
        })
    }

    pub fn create(&self, input: WebhookInput, secret: String) -> Result<String> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "create_webhook", move |tx| {
                let (input, secret) = (input.clone(), secret.clone());
                Box::pin(async move {
                    let count = SqlRuntime::fetch_optional(
                        SqlExec::Tx(tx),
                        "SELECT COUNT(*) AS total FROM webhooks",
                        &[],
                    )
                    .await?
                    .map_or(Ok(0), |row| row.i64("total"))?;
                    if count >= MAX_WEBHOOKS {
                        bail!("A server can have at most {MAX_WEBHOOKS} webhooks.");
                    }
                    let id = Uuid::now_v7().to_string();
                    let now = now_ms();
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "INSERT INTO webhooks (webhook_id, name, url, format, events_json, signing_secret,
                                               allow_home_network, enabled, created_at_ms, updated_at_ms)
                         VALUES ({}, {}, {}, {}, {}, {}, {}, {}, {}, {})",
                        &[
                            text(&id),
                            text(&input.name),
                            text(&input.url),
                            text(input.format.as_str()),
                            text(serde_json::to_string(&input.events)?),
                            text(&secret),
                            flag(input.allow_home_network),
                            flag(input.enabled),
                            SqlArg::I64(now),
                            SqlArg::I64(now),
                        ],
                    )
                    .await?;
                    Ok(id)
                })
            })
            .await
        })
    }

    pub fn update(&self, id: &str, input: WebhookInput) -> Result<bool> {
        let datastore = self.datastore.clone();
        let id = id.to_string();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "update_webhook", move |tx| {
                let (id, input) = (id.clone(), input.clone());
                Box::pin(async move {
                    let changed = SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "UPDATE webhooks SET name = {}, url = {}, format = {}, events_json = {},
                                allow_home_network = {}, enabled = {}, updated_at_ms = {}
                          WHERE webhook_id = {}",
                        &[
                            text(&input.name),
                            text(&input.url),
                            text(input.format.as_str()),
                            text(serde_json::to_string(&input.events)?),
                            flag(input.allow_home_network),
                            flag(input.enabled),
                            SqlArg::I64(now_ms()),
                            text(&id),
                        ],
                    )
                    .await?;
                    if !input.enabled {
                        // Old news shouldn't arrive when it is turned on again.
                        SqlRuntime::execute(
                            SqlExec::Tx(tx),
                            "DELETE FROM webhook_deliveries WHERE webhook_id = {} AND state = 'pending'",
                            &[text(&id)],
                        )
                        .await?;
                    }
                    Ok(changed == 1)
                })
            })
            .await
        })
    }

    pub fn set_secret(&self, id: &str, secret: &str) -> Result<bool> {
        self.change(
            "UPDATE webhooks SET signing_secret = {}, updated_at_ms = {} WHERE webhook_id = {}",
            vec![text(secret), SqlArg::I64(now_ms()), text(id)],
        )
    }

    pub fn delete(&self, id: &str) -> Result<bool> {
        self.change("DELETE FROM webhooks WHERE webhook_id = {}", vec![text(id)])
    }

    /// Queues a finished delivery again. False when it is gone, waiting, or turned off.
    pub fn resend(&self, delivery_id: &str) -> Result<bool> {
        self.change(
            "UPDATE webhook_deliveries
                SET state = 'pending', attempts = 0, next_attempt_at_ms = {}, finished_at_ms = NULL,
                    response_status = NULL, error = NULL
              WHERE delivery_id = {} AND state <> 'pending'
                AND webhook_id IN (SELECT webhook_id FROM webhooks WHERE enabled = 1)",
            vec![SqlArg::I64(now_ms()), text(delivery_id)],
        )
    }

    fn change(&self, sql: &'static str, args: Vec<SqlArg>) -> Result<bool> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "change_webhook", move |tx| {
                let args = args.clone();
                Box::pin(async move { Ok(SqlRuntime::execute(SqlExec::Tx(tx), sql, &args).await? == 1) })
            })
            .await
        })
    }

    pub fn deliveries(&self, webhook_id: &str) -> Result<Vec<Delivery>> {
        let datastore = self.datastore.clone();
        let webhook_id = webhook_id.to_string();
        wait_for_sql(async move {
            SqlRuntime::fetch_all(
                datastore.read_exec(),
                &format!(
                    "SELECT {DELIVERY_COLUMNS} FROM webhook_deliveries WHERE webhook_id = {{}}
                      ORDER BY created_at_ms DESC, delivery_id DESC LIMIT 50"
                ),
                &[text(webhook_id)],
            )
            .await?
            .iter()
            .map(read_delivery)
            .collect()
        })
    }

    /// The oldest due delivery of each webhook that is turned on.
    pub fn due(&self) -> Result<Vec<Due>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::fetch_all(
                datastore.read_exec(),
                "SELECT d.delivery_id, d.webhook_id, d.body, d.summary, d.attempts,
                        w.url, w.format, w.signing_secret, w.allow_home_network
                   FROM webhook_deliveries d
                   JOIN webhooks w ON w.webhook_id = d.webhook_id
                  WHERE w.enabled = 1 AND d.delivery_id = (
                        SELECT n.delivery_id FROM webhook_deliveries n
                         WHERE n.webhook_id = w.webhook_id AND n.state = 'pending'
                           AND n.next_attempt_at_ms <= {}
                         ORDER BY n.created_at_ms, n.delivery_id LIMIT 1)",
                &[SqlArg::I64(now_ms())],
            )
            .await?
            .iter()
            .map(read_due)
            .collect()
        })
    }

    pub fn finish(&self, webhook_id: &str, delivery_id: &str, outcome: Outcome) -> Result<()> {
        let datastore = self.datastore.clone();
        let (webhook_id, delivery_id) = (webhook_id.to_string(), delivery_id.to_string());
        let outcome = std::sync::Arc::new(outcome);
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "finish_webhook_delivery", move |tx| {
                let (webhook_id, delivery_id, outcome) =
                    (webhook_id.clone(), delivery_id.clone(), outcome.clone());
                Box::pin(async move { finish_tx(tx, &webhook_id, &delivery_id, &outcome).await })
            })
            .await
        })
    }

    /// Stores a test as interrupted, so that the sender leaves it to the caller.
    pub fn insert_test(&self, webhook_id: &str, server_name: &str) -> Result<Option<Due>> {
        let datastore = self.datastore.clone();
        let (webhook_id, server_name) = (webhook_id.to_string(), server_name.to_string());
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "test_webhook", move |tx| {
                let (webhook_id, server_name) = (webhook_id.clone(), server_name.clone());
                Box::pin(async move {
                    let exists = SqlRuntime::fetch_optional(
                        SqlExec::Tx(tx),
                        "SELECT webhook_id FROM webhooks WHERE webhook_id = {}",
                        &[text(&webhook_id)],
                    )
                    .await?;
                    if exists.is_none() {
                        return Ok(None);
                    }
                    let id = format!("msg_{}", Uuid::now_v7().simple());
                    let message = Message::test();
                    let body = message.body(&id, &server_name, now_ms());
                    insert_delivery(tx, &webhook_id, &id, &message, &body).await?;
                    let outcome = Outcome {
                        state: DeliveryState::Failed,
                        next_attempt_at_ms: now_ms(),
                        response_status: None,
                        error: Some("The test was interrupted.".to_string()),
                    };
                    finish_tx(tx, &webhook_id, &id, &outcome).await?;
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "UPDATE webhook_deliveries SET attempts = 0 WHERE delivery_id = {}",
                        &[text(&id)],
                    )
                    .await?;
                    SqlRuntime::fetch_optional(
                        SqlExec::Tx(tx),
                        "SELECT d.delivery_id, d.webhook_id, d.body, d.summary, d.attempts,
                                w.url, w.format, w.signing_secret, w.allow_home_network
                           FROM webhook_deliveries d JOIN webhooks w ON w.webhook_id = d.webhook_id
                          WHERE d.delivery_id = {}",
                        &[text(&id)],
                    )
                    .await?
                    .as_ref()
                    .map(read_due)
                    .transpose()
                })
            })
            .await
        })
    }
}

fn read_due(row: &SqlRow) -> Result<Due> {
    Ok(Due {
        delivery_id: row.text("delivery_id")?,
        webhook_id: row.text("webhook_id")?,
        url: row.text("url")?,
        format: WebhookFormat::parse(&row.text("format")?),
        secret: row.text("signing_secret")?,
        allow_home_network: row.i64("allow_home_network")? != 0,
        body: row.text("body")?,
        summary: row.text("summary")?,
        attempts: row.i64("attempts")?,
    })
}
