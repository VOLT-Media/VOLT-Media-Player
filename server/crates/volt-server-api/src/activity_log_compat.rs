use std::net::SocketAddr;
use std::str::FromStr;

use axum::Json;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{SecondsFormat, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use tracing::warn;
use volt_server_core::audit::model::{
    AuditCategory, AuditEntry, AuditLogFilter, AuditLogPage, AuditOutcome, MAX_AUDIT_LOG_LIMIT,
};
use volt_server_core::authz::model::ActorContext;

use crate::schema::{ApiState, is_remote_request, request_actor};

const SYSTEM_USER_ID: &str = "00000000-0000-0000-0000-000000000000";

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ActivityLogQuery {
    #[serde(default, alias = "StartIndex")]
    start_index: Option<i64>,
    #[serde(default, alias = "Limit")]
    limit: Option<i64>,
    #[serde(default, alias = "MinDate")]
    min_date: Option<String>,
    #[serde(default, alias = "MaxDate")]
    max_date: Option<String>,
    #[serde(default, alias = "HasUserId")]
    has_user_id: Option<bool>,
    #[serde(default, alias = "Name")]
    name: Option<String>,
    #[serde(default, alias = "Overview")]
    overview: Option<String>,
    #[serde(default, alias = "ShortOverview")]
    short_overview: Option<String>,
    #[serde(default, alias = "Type")]
    activity_type: Option<String>,
    #[serde(default, alias = "ItemId")]
    item_id: Option<String>,
    #[serde(default, alias = "Username")]
    username: Option<String>,
    #[serde(default, alias = "Severity")]
    severity: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct QueryResultResponse {
    items: Vec<ActivityLogEntryResponse>,
    total_record_count: u64,
    start_index: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct ActivityLogEntryResponse {
    id: u64,
    name: String,
    overview: Option<String>,
    short_overview: Option<String>,
    #[serde(rename = "Type")]
    activity_type: String,
    item_id: Option<String>,
    date: String,
    user_id: String,
    user_primary_image_tag: Option<String>,
    severity: &'static str,
}

pub(crate) async fn entries_handler(
    State(state): State<ApiState>,
    headers: HeaderMap,
    ConnectInfo(peer_addr): ConnectInfo<SocketAddr>,
    Query(query): Query<ActivityLogQuery>,
) -> Response {
    let actor = match authenticated_actor(&state, &headers, peer_addr) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let filter = match query.audit_filter() {
        Ok(filter) => filter,
        Err(response) => return response,
    };
    let page = match query.audit_page() {
        Ok(page) => page,
        Err(response) => return response,
    };

    let in_memory_filters = query.has_in_memory_filters();
    let store_page = if in_memory_filters {
        AuditLogPage {
            limit: MAX_AUDIT_LOG_LIMIT,
            offset: 0,
        }
    } else {
        page
    };

    let (entries, total_count) = match state.app.audit_log(&actor, filter, store_page) {
        Ok(result) => result,
        Err(error) => {
            warn!(%error, "failed to load jellyfin-compatible activity log");
            return StatusCode::FORBIDDEN.into_response();
        }
    };

    let start_index = page.offset;
    let limit = page.limit as usize;
    let items = entries
        .into_iter()
        .map(ActivityLogEntryResponse::from)
        .filter(|entry| query.matches_entry(entry))
        .collect::<Vec<_>>();

    if in_memory_filters {
        let total_record_count = items.len() as u64;
        let items = items
            .into_iter()
            .skip(start_index as usize)
            .take(limit)
            .collect();
        return (
            StatusCode::OK,
            Json(QueryResultResponse {
                items,
                total_record_count,
                start_index,
            }),
        )
            .into_response();
    }

    (
        StatusCode::OK,
        Json(QueryResultResponse {
            items,
            total_record_count: total_count,
            start_index,
        }),
    )
        .into_response()
}

impl ActivityLogQuery {
    fn audit_filter(&self) -> Result<AuditLogFilter, Response> {
        let occurred_after_ms = self
            .min_date
            .as_deref()
            .map(parse_query_date_ms)
            .transpose()?;
        let occurred_before_ms = self
            .max_date
            .as_deref()
            .map(parse_query_date_ms)
            .transpose()?;
        let category = self
            .activity_type
            .as_deref()
            .and_then(|value| normalized_value(Some(value)))
            .and_then(|value| AuditCategory::from_str(&value.to_ascii_lowercase()).ok());

        Ok(AuditLogFilter {
            occurred_after_ms,
            occurred_before_ms,
            category,
            ..AuditLogFilter::default()
        })
    }

    fn audit_page(&self) -> Result<AuditLogPage, Response> {
        let default = AuditLogPage::default();
        let limit = self.limit.unwrap_or(i64::from(default.limit));
        let offset = self.start_index.unwrap_or(i64::from(default.offset));
        if limit <= 0 || offset < 0 {
            return Err(StatusCode::BAD_REQUEST.into_response());
        }
        AuditLogPage::new(limit as u32, offset as u32)
            .map_err(|_| StatusCode::BAD_REQUEST.into_response())
    }

    fn has_in_memory_filters(&self) -> bool {
        self.has_user_id.is_some()
            || normalized_value(self.name.as_deref()).is_some()
            || normalized_value(self.overview.as_deref()).is_some()
            || normalized_value(self.short_overview.as_deref()).is_some()
            || normalized_value(self.item_id.as_deref()).is_some()
            || normalized_value(self.username.as_deref()).is_some()
            || normalized_value(self.severity.as_deref()).is_some()
            || self.activity_type_requires_memory_filter()
    }

    fn activity_type_requires_memory_filter(&self) -> bool {
        let Some(value) = normalized_value(self.activity_type.as_deref()) else {
            return false;
        };
        AuditCategory::from_str(&value.to_ascii_lowercase()).is_err()
    }

    fn matches_entry(&self, entry: &ActivityLogEntryResponse) -> bool {
        if let Some(has_user_id) = self.has_user_id {
            let entry_has_user = entry.user_id != SYSTEM_USER_ID;
            if entry_has_user != has_user_id {
                return false;
            }
        }
        if !matches_text_filter(self.name.as_deref(), &entry.name) {
            return false;
        }
        if !matches_text_filter(
            self.overview.as_deref(),
            entry.overview.as_deref().unwrap_or(""),
        ) {
            return false;
        }
        if !matches_text_filter(
            self.short_overview.as_deref(),
            entry.short_overview.as_deref().unwrap_or(""),
        ) {
            return false;
        }
        if !matches_text_filter(self.activity_type.as_deref(), &entry.activity_type) {
            return false;
        }
        if !matches_text_filter(
            self.item_id.as_deref(),
            entry.item_id.as_deref().unwrap_or(""),
        ) {
            return false;
        }
        if !matches_text_filter(self.username.as_deref(), &entry.user_id) {
            return false;
        }
        matches_text_filter(self.severity.as_deref(), entry.severity)
    }
}

impl From<AuditEntry> for ActivityLogEntryResponse {
    fn from(value: AuditEntry) -> Self {
        let overview = Some(value.event_topic);
        let short_overview = Some(format!(
            "{} {}",
            value.outcome.as_str(),
            value.origin.as_str()
        ));
        let item_id = value
            .resource
            .as_ref()
            .or(value.target.as_ref())
            .map(|reference| reference.id.clone());
        Self {
            id: value.event_sequence,
            name: value.action,
            overview,
            short_overview,
            activity_type: title_case_token(value.category.as_str()),
            item_id,
            date: timestamp_ms_to_rfc3339(value.occurred_at_ms),
            user_id: value
                .actor
                .user_id
                .map(|id| id.to_string())
                .unwrap_or_else(|| SYSTEM_USER_ID.to_string()),
            user_primary_image_tag: None,
            severity: severity_for_outcome(value.outcome),
        }
    }
}

fn parse_query_date_ms(value: &str) -> Result<u64, Response> {
    let value = value.trim();
    chrono::DateTime::parse_from_rfc3339(value)
        .map(|date| date.timestamp_millis())
        .ok()
        .and_then(|millis| u64::try_from(millis).ok())
        .ok_or_else(|| StatusCode::BAD_REQUEST.into_response())
}

fn timestamp_ms_to_rfc3339(value: u64) -> String {
    let Ok(value) = i64::try_from(value) else {
        return "1970-01-01T00:00:00.000Z".to_string();
    };
    Utc.timestamp_millis_opt(value)
        .single()
        .map(|date| date.to_rfc3339_opts(SecondsFormat::Millis, true))
        .unwrap_or_else(|| "1970-01-01T00:00:00.000Z".to_string())
}

fn severity_for_outcome(outcome: AuditOutcome) -> &'static str {
    match outcome {
        AuditOutcome::Succeeded => "Information",
        AuditOutcome::Denied => "Warning",
        AuditOutcome::Failed => "Error",
    }
}

fn title_case_token(value: &str) -> String {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    first.to_uppercase().chain(chars).collect()
}

fn matches_text_filter(filter: Option<&str>, value: &str) -> bool {
    let Some(filter) = normalized_value(filter) else {
        return true;
    };
    value
        .to_ascii_lowercase()
        .contains(&filter.to_ascii_lowercase())
}

fn normalized_value(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn authenticated_actor(
    state: &ApiState,
    headers: &HeaderMap,
    peer_addr: SocketAddr,
) -> std::result::Result<ActorContext, Response> {
    let request_is_remote = is_remote_request(peer_addr);
    let actor = request_actor(&state.app, headers, request_is_remote)?;
    if !actor.is_authenticated() && !actor.is_system {
        return Err(StatusCode::UNAUTHORIZED.into_response());
    }
    Ok(actor)
}
