//! Connections from this server to other services: webhooks and Trakt.
//!
//! Both follow the event log. `runtime` reads each event once, turns it into rows in
//! the same transaction that moves the cursor, and the two senders work through those
//! rows. Nothing is lost when the server restarts or the other side is down.

mod media;
pub mod outbound;
mod runtime;
pub mod trakt;
pub mod webhooks;

pub use runtime::IntegrationRuntime;

/// How far into a title counts as having watched it.
const WATCHED_PERCENT: u64 = 95;

pub(crate) fn reached_the_end(position_ms: u64, runtime_ms: Option<u64>) -> bool {
    runtime_ms.is_some_and(|runtime| {
        runtime > 0 && position_ms.saturating_mul(100) >= runtime.saturating_mul(WATCHED_PERCENT)
    })
}

fn now_ms() -> i64 {
    i64::try_from(volt_model::common::time::TimestampMs::now().0).unwrap_or(i64::MAX)
}

fn unsigned(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

/// RFC 3339 in UTC with milliseconds, as Trakt and webhook receivers expect.
fn rfc3339(at_ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at_ms)
        .unwrap_or_default()
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
