//! Sends waiting notifications to browsers.

use std::time::Duration;

use anyhow::Result;
use serde_json::json;

use super::model::Notification;
use super::service::NotificationService;
use super::store::WebPushDelivery;
use super::web_push::{Message, Outcome};

const PER_RUN: usize = 64;
const AT_ONCE: usize = 8;
const MAX_ATTEMPTS: i64 = 5;
const FIRST_RETRY: Duration = Duration::from_secs(60);
const LONGEST_RETRY: Duration = Duration::from_secs(6 * 60 * 60);
/// How long a push service keeps a message for a browser that is not running.
const LIFETIME: Duration = Duration::from_secs(2 * 24 * 60 * 60);
const MAX_TITLE_CHARS: usize = 200;
const MAX_BODY_CHARS: usize = 400;

impl NotificationService {
    pub(super) fn deliver(&self, now_ms: u64) -> Result<()> {
        let due = self.store.due_web_pushes(now_ms, PER_RUN)?;
        for group in due.chunks(AT_ONCE) {
            // One slow push service must not hold up the others.
            let outcomes: Vec<_> = std::thread::scope(|scope| {
                let sending: Vec<_> = group
                    .iter()
                    .map(|delivery| scope.spawn(|| self.send(delivery)))
                    .collect();
                sending
                    .into_iter()
                    .map(|thread| {
                        thread
                            .join()
                            .unwrap_or_else(|_| Outcome::Refused("it crashed".into()))
                    })
                    .collect()
            });
            for (delivery, outcome) in group.iter().zip(outcomes) {
                self.settle_delivery(delivery, outcome, now_ms)?;
            }
        }
        Ok(())
    }

    fn send(&self, delivery: &WebPushDelivery) -> Outcome {
        self.push.send(
            &delivery.address,
            &Message {
                payload: &payload(&delivery.notification),
                topic: &delivery.notification.group,
                lifetime: LIFETIME,
            },
        )
    }

    fn settle_delivery(
        &self,
        delivery: &WebPushDelivery,
        outcome: Outcome,
        now_ms: u64,
    ) -> Result<()> {
        let id = &delivery.notification.id;
        match outcome {
            Outcome::Delivered => self.store.finish_delivery(&delivery.endpoint_id, id),
            Outcome::Gone => self.store.remove_endpoint(&delivery.endpoint_id),
            Outcome::Later { wait, reason } if delivery.attempts + 1 < MAX_ATTEMPTS => {
                tracing::debug!(reason, "a browser alert will be sent again");
                let wait = wait
                    .unwrap_or_else(|| FIRST_RETRY * 4_u32.pow(delivery.attempts as u32))
                    .clamp(FIRST_RETRY, LONGEST_RETRY);
                self.store.retry_delivery(
                    &delivery.endpoint_id,
                    id,
                    now_ms + wait.as_millis() as u64,
                )
            }
            Outcome::Later { reason, .. } | Outcome::Refused(reason) => {
                tracing::warn!(reason, "a browser alert could not be sent");
                self.store.finish_delivery(&delivery.endpoint_id, id)
            }
        }
    }
}

/// What the player's service worker shows.
pub(super) fn payload(notification: &Notification) -> Vec<u8> {
    json!({
        "id": notification.id,
        "group": notification.group,
        "title": shortened(&notification.title, MAX_TITLE_CHARS),
        "body": shortened(&notification.body, MAX_BODY_CHARS),
        "link": notification.link,
    })
    .to_string()
    .into_bytes()
}

fn shortened(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut short: String = text.chars().take(limit - 1).collect();
    short.push('…');
    short
}
