use std::sync::Arc;

use anyhow::Result;
use serde_json::json;
use volt_model::operations::{EVENT_LOG_PRUNED_TOPIC, EventLogPruned};

use crate::audit::model::{
    ActionContext, AuditActorRef, AuditCategory, AuditInsertRow, AuditOutcome, AuditResourceRef,
};
use crate::audit::service::AuditService;
use crate::event_bus::EventBus;
use crate::retention::model::EventPruneReport;

pub fn publish_event_log_pruned(
    audit: &AuditService,
    event_bus: &Arc<EventBus>,
    action_context: &ActionContext,
    actor: AuditActorRef,
    report: &EventPruneReport,
    skip_zero_deletions: bool,
) -> Result<()> {
    if skip_zero_deletions && report.deleted_event_count == 0 {
        return Ok(());
    }

    let event = audit.record_event(
        action_context,
        EVENT_LOG_PRUNED_TOPIC,
        &EventLogPruned {
            cutoff_ms: report.cutoff_ms,
            deleted_event_count: report.deleted_event_count,
            oldest_retained_sequence: report.oldest_retained_sequence,
            oldest_retained_occurred_at_ms: report.oldest_retained_occurred_at_ms,
        },
        event_log_pruned_audit_row(action_context, actor, report),
    )?;
    event_bus.publish_committed(event)?;
    Ok(())
}

fn event_log_pruned_audit_row(
    action_context: &ActionContext,
    actor: AuditActorRef,
    report: &EventPruneReport,
) -> AuditInsertRow {
    AuditInsertRow {
        category: AuditCategory::Operations,
        action: "prune_event_log".to_string(),
        outcome: AuditOutcome::Succeeded,
        origin: action_context.origin,
        actor,
        resource: Some(AuditResourceRef {
            kind: "server".to_string(),
            id: "server".to_string(),
        }),
        target: None,
        summary_json: json!({
            "cutoff_ms": report.cutoff_ms,
            "deleted_event_count": report.deleted_event_count,
            "oldest_retained_sequence": report.oldest_retained_sequence,
            "oldest_retained_occurred_at_ms": report.oldest_retained_occurred_at_ms,
        }),
    }
}
