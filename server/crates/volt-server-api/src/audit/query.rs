use async_graphql::{Context, Object};
use volt_server_core::audit::model::AuditEntry;
use volt_server_core::authz::model::ActorContext;

use crate::audit::types::{
    AuditEntryType, AuditLogConnectionType, AuditLogFilterInput, AuditLogHistoryInput,
    ConnectionPageInput, parse_history_input, parse_page_input,
};
use crate::context::{ApiContext, app_context, request_actor};

#[derive(Default)]
pub struct AuditQuery;

#[Object]
impl AuditQuery {
    async fn audit_log(
        &self,
        ctx: &Context<'_>,
        filter: Option<AuditLogFilterInput>,
        page: Option<ConnectionPageInput>,
    ) -> async_graphql::Result<AuditLogConnectionType> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let filter = filter
            .map(TryInto::try_into)
            .transpose()?
            .unwrap_or_default();
        let page = parse_page_input(page)?;
        let (entries, total_count) = api
            .app
            .audit_log(actor, filter, page)
            .map_err(to_graphql_error)?;
        Ok(AuditLogConnectionType {
            nodes: named_entries(api, actor, entries)?,
            total_count,
        })
    }

    async fn audit_log_history(
        &self,
        ctx: &Context<'_>,
        input: Option<AuditLogHistoryInput>,
    ) -> async_graphql::Result<Vec<AuditEntryType>> {
        let api = app_context(ctx);
        let actor = request_actor(ctx);
        let (after_sequence, limit, filter) = parse_history_input(input)?;
        let entries = api
            .app
            .audit_log_history(actor, after_sequence, limit, filter)
            .map_err(to_graphql_error)?;
        named_entries(api, actor, entries)
    }
}

fn named_entries(
    api: &ApiContext,
    actor: &ActorContext,
    entries: Vec<AuditEntry>,
) -> async_graphql::Result<Vec<AuditEntryType>> {
    let names = api
        .app
        .audit_log_names(actor, &entries)
        .map_err(to_graphql_error)?;
    Ok(entries
        .into_iter()
        .map(|entry| AuditEntryType::new(entry, &names))
        .collect())
}

fn to_graphql_error(error: impl std::fmt::Display) -> async_graphql::Error {
    async_graphql::Error::new(error.to_string())
}
