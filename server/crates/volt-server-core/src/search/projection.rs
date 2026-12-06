use anyhow::{Context, Result, anyhow};
use serde_json::Value;
use volt_model::common::time::TimestampMs;
use volt_model::identity::ids::LibraryId;

use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{
    SqlArg, SqlExec, SqlRow, SqlRuntime, SqlTx, StoreDatastore,
};
use crate::search::model::{
    SEARCH_SCHEMA_VERSION, SearchChange, SearchChangeKind, SearchDocument, SearchGenerationState,
    SearchSyncState, parse_search_section_kind, search_section_kind_str,
};

#[derive(Debug, Clone)]
pub struct SearchProjection {
    datastore: StoreDatastore,
}

impl SearchProjection {
    pub(crate) fn with_datastore(datastore: StoreDatastore) -> Self {
        Self { datastore }
    }

    pub fn upsert_document(&self, document: &SearchDocument) -> Result<()> {
        let datastore = self.datastore.clone();
        let document = document.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "search_upsert_document", move |tx| {
                let document = document.clone();
                Box::pin(async move {
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "
                        insert into search_documents (
                            document_id,
                            owner_kind,
                            section_kind,
                            resource_id,
                            title,
                            subtitle,
                            library_ids_json,
                            ranking_priority,
                            payload_json,
                            updated_at_ms
                        )
                        values ({}, {}, {}, {}, {}, {}, {}, {}, {}, {})
                        on conflict(document_id) do update set
                            owner_kind = excluded.owner_kind,
                            section_kind = excluded.section_kind,
                            resource_id = excluded.resource_id,
                            title = excluded.title,
                            subtitle = excluded.subtitle,
                            library_ids_json = excluded.library_ids_json,
                            ranking_priority = excluded.ranking_priority,
                            payload_json = excluded.payload_json,
                            updated_at_ms = excluded.updated_at_ms
                        ",
                        &[
                            SqlArg::Text(document.document_id.clone()),
                            SqlArg::Text(serde_json::to_string(&document.owner_kind)?),
                            SqlArg::Text(
                                search_section_kind_str(document.section_kind).to_string(),
                            ),
                            SqlArg::Text(document.resource_id.clone()),
                            SqlArg::Text(document.title.clone()),
                            SqlArg::OptText(document.subtitle.clone()),
                            SqlArg::Text(serde_json::to_string(&document.library_ids)?),
                            SqlArg::I64(document.ranking_priority),
                            SqlArg::Text(serde_json::to_string(&document.payload_json)?),
                            SqlArg::I64(i64_from_u64(document.updated_at_ms, "updated_at_ms")?),
                        ],
                    )
                    .await?;
                    insert_change_tx(
                        tx,
                        document.document_id.as_str(),
                        SearchChangeKind::Upsert,
                        document.updated_at_ms,
                    )
                    .await
                })
            })
            .await
        })
    }

    pub fn delete_document(&self, document_id: &str) -> Result<()> {
        let datastore = self.datastore.clone();
        let document_id = document_id.to_string();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "search_delete_document", move |tx| {
                let document_id = document_id.clone();
                Box::pin(async move {
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "delete from search_documents where document_id = {}",
                        &[SqlArg::Text(document_id.clone())],
                    )
                    .await?;
                    insert_change_tx(
                        tx,
                        document_id.as_str(),
                        SearchChangeKind::Delete,
                        TimestampMs::now().0,
                    )
                    .await
                })
            })
            .await
        })
    }

    pub fn get_document(&self, document_id: &str) -> Result<Option<SearchDocument>> {
        let datastore = self.datastore.clone();
        let document_id = document_id.to_string();
        wait_for_sql(async move {
            SqlRuntime::fetch_optional(
                datastore.read_exec(),
                SEARCH_DOCUMENT_SELECT,
                &[SqlArg::Text(document_id)],
            )
            .await?
            .as_ref()
            .map(map_document_row)
            .transpose()
        })
    }

    pub fn list_documents_page(&self, offset: u64, limit: u64) -> Result<Vec<SearchDocument>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                datastore.read_exec(),
                "
                select
                    document_id,
                    owner_kind,
                    section_kind,
                    resource_id,
                    title,
                    subtitle,
                    library_ids_json,
                    ranking_priority,
                    payload_json,
                    updated_at_ms
                from search_documents
                order by document_id asc
                limit {} offset {}
                ",
                &[
                    SqlArg::I64(i64_from_u64(limit, "limit")?),
                    SqlArg::I64(i64_from_u64(offset, "offset")?),
                ],
            )
            .await?;
            rows.iter().map(map_document_row).collect()
        })
    }

    pub fn list_changes_after(&self, last_change_id: u64, limit: u64) -> Result<Vec<SearchChange>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                datastore.read_exec(),
                "
                select change_id, document_id, change_kind, occurred_at_ms
                from search_changes
                where change_id > {}
                order by change_id asc
                limit {}
                ",
                &[
                    SqlArg::I64(i64_from_u64(last_change_id, "last_change_id")?),
                    SqlArg::I64(i64_from_u64(limit, "limit")?),
                ],
            )
            .await?;
            rows.iter().map(map_change_row).collect()
        })
    }

    pub fn generation_state(&self) -> Result<SearchGenerationState> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "
                select active_generation_id, schema_version, last_successful_rebuild_at_ms
                from search_generation
                where singleton_id = 1
                ",
                &[],
            )
            .await?
            .as_ref()
            .map(map_generation_row)
            .transpose()?
            .ok_or_else(|| anyhow!("search generation state row is missing"))
        })
    }

    pub fn sync_state(&self) -> Result<SearchSyncState> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "
                select
                    last_applied_change_id,
                    last_observed_event_sequence,
                    last_successful_sync_at_ms,
                    last_error_code,
                    last_error_summary
                from search_sync_state
                where singleton_id = 1
                ",
                &[],
            )
            .await?
            .as_ref()
            .map(map_sync_row)
            .transpose()?
            .ok_or_else(|| anyhow!("search sync state row is missing"))
        })
    }

    pub fn record_sync_success(
        &self,
        last_applied_change_id: u64,
        last_observed_event_sequence: u64,
        observed_at_ms: u64,
    ) -> Result<()> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "search_record_sync_success", move |tx| {
                Box::pin(async move {
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "
                        update search_sync_state
                        set
                            last_applied_change_id = {},
                            last_observed_event_sequence = {},
                            last_successful_sync_at_ms = {},
                            last_error_code = null,
                            last_error_summary = null
                        where singleton_id = 1
                        ",
                        &[
                            SqlArg::I64(i64_from_u64(
                                last_applied_change_id,
                                "last_applied_change_id",
                            )?),
                            SqlArg::I64(i64_from_u64(
                                last_observed_event_sequence,
                                "last_observed_event_sequence",
                            )?),
                            SqlArg::I64(i64_from_u64(observed_at_ms, "observed_at_ms")?),
                        ],
                    )
                    .await?;
                    Ok(())
                })
            })
            .await
        })
    }

    pub fn record_runtime_error(
        &self,
        last_observed_event_sequence: u64,
        error_code: &str,
        error_summary: &str,
    ) -> Result<()> {
        let datastore = self.datastore.clone();
        let error_code = error_code.to_string();
        let error_summary = error_summary.to_string();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "search_record_runtime_error", move |tx| {
                let error_code = error_code.clone();
                let error_summary = error_summary.clone();
                Box::pin(async move {
                    let observed =
                        i64_from_u64(last_observed_event_sequence, "last_observed_event_sequence")?;
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "
                        update search_sync_state
                        set
                            last_observed_event_sequence =
                                case
                                    when last_observed_event_sequence > {}
                                    then last_observed_event_sequence
                                    else {}
                                end,
                            last_error_code = {},
                            last_error_summary = {}
                        where singleton_id = 1
                        ",
                        &[
                            SqlArg::I64(observed),
                            SqlArg::I64(observed),
                            SqlArg::Text(error_code),
                            SqlArg::Text(error_summary),
                        ],
                    )
                    .await?;
                    Ok(())
                })
            })
            .await
        })
    }

    pub fn observe_event_sequence(&self, sequence: u64) -> Result<()> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "search_observe_event_sequence", move |tx| {
                Box::pin(async move {
                    let sequence = i64_from_u64(sequence, "sequence")?;
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "
                        update search_sync_state
                        set last_observed_event_sequence =
                            case
                                when last_observed_event_sequence > {}
                                then last_observed_event_sequence
                                else {}
                            end
                        where singleton_id = 1
                        ",
                        &[SqlArg::I64(sequence), SqlArg::I64(sequence)],
                    )
                    .await?;
                    Ok(())
                })
            })
            .await
        })
    }

    pub fn advance_generation(&self, rebuilt_at_ms: u64) -> Result<SearchGenerationState> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "search_advance_generation", move |tx| {
                Box::pin(async move {
                    let current = SqlRuntime::fetch_optional(
                        SqlExec::Tx(tx),
                        "
                        select active_generation_id, schema_version
                        from search_generation
                        where singleton_id = 1
                        ",
                        &[],
                    )
                    .await?
                    .as_ref()
                    .map(|row| {
                        Ok::<_, anyhow::Error>((
                            u64_from_i64(row.i64("active_generation_id")?, "active_generation_id")?,
                            u32_from_i64(row.i64("schema_version")?, "schema_version")?,
                        ))
                    })
                    .transpose()?
                    .ok_or_else(|| anyhow!("search generation state row is missing"))?;
                    let next_generation_id = current.0.saturating_add(1).max(1);
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "
                        update search_generation
                        set
                            active_generation_id = {},
                            schema_version = {},
                            last_successful_rebuild_at_ms = {}
                        where singleton_id = 1
                        ",
                        &[
                            SqlArg::I64(i64_from_u64(next_generation_id, "active_generation_id")?),
                            SqlArg::I64(i64::from(SEARCH_SCHEMA_VERSION)),
                            SqlArg::I64(i64_from_u64(rebuilt_at_ms, "rebuilt_at_ms")?),
                        ],
                    )
                    .await?;
                    Ok(SearchGenerationState {
                        active_generation_id: next_generation_id,
                        schema_version: SEARCH_SCHEMA_VERSION,
                        last_successful_rebuild_at_ms: Some(rebuilt_at_ms),
                    })
                })
            })
            .await
        })
    }
}

const SEARCH_DOCUMENT_SELECT: &str = "
    select
        document_id,
        owner_kind,
        section_kind,
        resource_id,
        title,
        subtitle,
        library_ids_json,
        ranking_priority,
        payload_json,
        updated_at_ms
    from search_documents
    where document_id = {}
";

async fn insert_change_tx(
    transaction: &mut SqlTx<'_>,
    document_id: &str,
    kind: SearchChangeKind,
    occurred_at_ms: u64,
) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "
        insert into search_changes (document_id, change_kind, occurred_at_ms)
        values ({}, {}, {})
        ",
        &[
            SqlArg::Text(document_id.to_string()),
            SqlArg::Text(kind.as_str().to_string()),
            SqlArg::I64(i64_from_u64(occurred_at_ms, "occurred_at_ms")?),
        ],
    )
    .await?;
    Ok(())
}

fn map_document_row(row: &SqlRow) -> Result<SearchDocument> {
    let owner_kind_json = row.text("owner_kind")?;
    let libraries_json = row.text("library_ids_json")?;
    let payload_json = row.text("payload_json")?;
    let section_kind = row.text("section_kind")?;
    Ok(SearchDocument {
        document_id: row.text("document_id")?,
        owner_kind: serde_json::from_str(&owner_kind_json)
            .with_context(|| format!("invalid search owner kind {owner_kind_json}"))?,
        section_kind: parse_search_section_kind(&section_kind)
            .with_context(|| format!("invalid search section kind {section_kind}"))?,
        resource_id: row.text("resource_id")?,
        title: row.text("title")?,
        subtitle: row.opt_text("subtitle")?,
        library_ids: serde_json::from_str::<Vec<LibraryId>>(&libraries_json)
            .context("invalid search document library ids")?,
        ranking_priority: row.i64("ranking_priority")?,
        payload_json: serde_json::from_str::<Value>(&payload_json)
            .context("invalid search document payload")?,
        updated_at_ms: u64_from_i64(row.i64("updated_at_ms")?, "updated_at_ms")?,
    })
}

fn map_change_row(row: &SqlRow) -> Result<SearchChange> {
    let kind = row.text("change_kind")?;
    Ok(SearchChange {
        change_id: u64_from_i64(row.i64("change_id")?, "change_id")?,
        document_id: row.text("document_id")?,
        kind: SearchChangeKind::parse(&kind)?,
        occurred_at_ms: u64_from_i64(row.i64("occurred_at_ms")?, "occurred_at_ms")?,
    })
}

fn map_generation_row(row: &SqlRow) -> Result<SearchGenerationState> {
    Ok(SearchGenerationState {
        active_generation_id: u64_from_i64(
            row.i64("active_generation_id")?,
            "active_generation_id",
        )?,
        schema_version: u32_from_i64(row.i64("schema_version")?, "schema_version")?,
        last_successful_rebuild_at_ms: row
            .opt_i64("last_successful_rebuild_at_ms")?
            .map(|value| u64_from_i64(value, "last_successful_rebuild_at_ms"))
            .transpose()?,
    })
}

fn map_sync_row(row: &SqlRow) -> Result<SearchSyncState> {
    Ok(SearchSyncState {
        last_applied_change_id: u64_from_i64(
            row.i64("last_applied_change_id")?,
            "last_applied_change_id",
        )?,
        last_observed_event_sequence: u64_from_i64(
            row.i64("last_observed_event_sequence")?,
            "last_observed_event_sequence",
        )?,
        last_successful_sync_at_ms: row
            .opt_i64("last_successful_sync_at_ms")?
            .map(|value| u64_from_i64(value, "last_successful_sync_at_ms"))
            .transpose()?,
        last_error_code: row.opt_text("last_error_code")?,
        last_error_summary: row.opt_text("last_error_summary")?,
    })
}

fn i64_from_u64(value: u64, field: &str) -> Result<i64> {
    i64::try_from(value).with_context(|| format!("{field} does not fit in SQL integer"))
}

fn u64_from_i64(value: i64, field: &str) -> Result<u64> {
    u64::try_from(value).with_context(|| format!("{field} is negative"))
}

fn u32_from_i64(value: i64, field: &str) -> Result<u32> {
    u32::try_from(value).with_context(|| format!("{field} is negative or too large"))
}
