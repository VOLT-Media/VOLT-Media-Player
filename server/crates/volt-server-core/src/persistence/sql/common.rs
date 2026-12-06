use anyhow::{Context, Result};
use chrono::{DateTime, Utc};

pub(crate) fn parse_utc_datetime(raw: &str) -> Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .map(|value| value.with_timezone(&Utc))
        .with_context(|| format!("invalid UTC timestamp '{raw}'"))
}
