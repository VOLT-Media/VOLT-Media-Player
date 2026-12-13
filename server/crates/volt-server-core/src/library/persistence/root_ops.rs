use anyhow::{Result, anyhow, bail};
use serde_json::json;
use volt_model::common::time::TimestampMs;
use volt_model::events::envelope::EventEnvelope;
use volt_model::identity::ids::LibraryId;
use volt_model::library::{
    LibraryRootAdded, LibraryRootCollectionTypeUpdated, LibraryRootEnabledUpdated,
    LibraryRootPathUpdated, LibraryRootRemoved, LibraryRootRenamed, LibraryRootSummary,
};

use crate::audit::model::{
    ActionCommit, ActionContext, AuditActorRef, AuditCategory, AuditInsertRow, AuditOutcome,
    AuditResourceRef,
};
use crate::library::commands::{
    AddLibraryRoot, AddLibraryRootPath, AddLibraryRootPathOutcome,
    RemoveLibraryRootPath, RemoveLibraryRootPathOutcome, RenameLibraryRoot,
    RenameLibraryRootOutcome, UpdateLibraryRootCollectionType,
    UpdateLibraryRootCollectionTypeOutcome, UpdateLibraryRootEnabled,
    UpdateLibraryRootEnabledOutcome, UpdateLibraryRootPath, UpdateLibraryRootPathOutcome,
};
use crate::library::events::{
    LIBRARY_ROOT_ADDED_TOPIC, LIBRARY_ROOT_COLLECTION_TYPE_UPDATED_TOPIC,
    LIBRARY_ROOT_ENABLED_UPDATED_TOPIC, LIBRARY_ROOT_PATH_UPDATED_TOPIC,
    LIBRARY_ROOT_REMOVED_TOPIC, LIBRARY_ROOT_RENAMED_TOPIC,
};
use crate::library::queries::LIST_LIBRARY_ROOTS;
use crate::library::record::LibraryRootRecord;
use crate::persistence::event_store::{insert_audit_log_row_tx, insert_event_log_row_tx};
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{SqlArg, SqlExec, SqlRuntime, SqlTx, StoreDatastore};

use super::rows::{i64_from_u64, map_root_sql_row};
use super::{delete_owner_projection_rows, text_column_values};

pub(super) fn list_roots(datastore: StoreDatastore) -> Result<Vec<LibraryRootRecord>> {
    wait_for_sql(async move {
        let rows = SqlRuntime::fetch_all(datastore.read_exec(), LIST_LIBRARY_ROOTS, &[]).await?;
        rows.iter().map(map_root_sql_row).collect()
    })
}

pub(super) fn get_root(
    datastore: StoreDatastore,
    root_id: LibraryId,
) -> Result<Option<LibraryRootRecord>> {
    wait_for_sql(async move {
        SqlRuntime::fetch_optional(
            datastore.read_exec(),
            "SELECT library_root_id, name, path, collection_type, enabled, created_at_ms
               FROM library_roots
              WHERE library_root_id = {}",
            &[SqlArg::Text(root_id.to_string())],
        )
        .await?
        .as_ref()
        .map(map_root_sql_row)
        .transpose()
    })
}

pub(super) fn list_root_paths(
    datastore: StoreDatastore,
    root_id: LibraryId,
) -> Result<Vec<String>> {
    wait_for_sql(async move {
        let rows = SqlRuntime::fetch_all(
            datastore.read_exec(),
            "
            select path
            from library_root_paths
            where library_root_id = {}
            order by position_index asc, path asc
            ",
            &[SqlArg::Text(root_id.to_string())],
        )
        .await?;
        rows.iter().map(|row| row.text("path")).collect()
    })
}

pub(super) fn add_root(
    datastore: StoreDatastore,
    action_context: &ActionContext,
    audit_actor: AuditActorRef,
    command: AddLibraryRoot,
) -> Result<ActionCommit<LibraryRootSummary>> {
    let action_context = action_context.clone();
    wait_for_sql(async move {
        SqlRuntime::run_in_transaction(&datastore, "add_library_root", move |tx| {
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            let command = command.clone();
            Box::pin(async move {
                let root = LibraryRootSummary {
                    id: LibraryId::new(),
                    name: command.name,
                    path: command.path,
                    collection_type: command.collection_type,
                    enabled: true,
                };

                let existing = SqlRuntime::fetch_optional(
                    SqlExec::Tx(tx),
                    "SELECT library_root_id
                       FROM library_root_paths
                      WHERE path = {}
                      LIMIT 1",
                    &[SqlArg::Text(root.path.clone())],
                )
                .await?;
                if existing.is_some() {
                    bail!("library root path already exists");
                }

                SqlRuntime::execute(
                    SqlExec::Tx(tx),
                    "INSERT INTO library_roots (
                        library_root_id,
                        name,
                        path,
                        collection_type,
                        created_at_ms
                    )
                    VALUES ({}, {}, {}, {}, {})",
                    &[
                        SqlArg::Text(root.id.to_string()),
                        SqlArg::Text(root.name.clone()),
                        SqlArg::Text(root.path.clone()),
                        SqlArg::OptText(root.collection_type.clone()),
                        SqlArg::I64(i64_from_u64(TimestampMs::now().0, "created_at_ms")?),
                    ],
                )
                .await?;
                insert_library_root_path_tx(tx, root.id, &root.path, 0).await?;

                let event = insert_event_log_row_tx(
                    tx,
                    LIBRARY_ROOT_ADDED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(LibraryRootAdded { root: root.clone() })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    tx,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Library,
                        action: "add_library_root".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(AuditResourceRef {
                            kind: "library_root".to_string(),
                            id: root.id.to_string(),
                        }),
                        target: None,
                        summary_json: json!({
                            "name": root.name,
                            "path": root.path,
                            "collection_type": root.collection_type,
                        }),
                    },
                )
                .await?;

                Ok(ActionCommit::new(root, event))
            })
        })
        .await
    })
}

pub(super) fn configure_root(
    datastore: StoreDatastore,
    action: &ActionContext,
    actor: AuditActorRef,
    command: crate::library::commands::ConfigureLibraryRoot,
) -> Result<ActionCommit<LibraryRootSummary>> {
    let action = action.clone();
    wait_for_sql(async move {
        SqlRuntime::run_in_transaction(&datastore, "configure_library_root", move |tx| {
            let command = command.clone();
            let action = action.clone();
            let actor = actor.clone();
            Box::pin(async move {
                let id = command.id.unwrap_or_else(LibraryId::new);
                let id_arg = SqlArg::Text(id.to_string());
                let previous = if command.id.is_some() {
                    Some(
                        get_root_tx(tx, id)
                            .await?
                            .ok_or_else(|| anyhow!("library root not found"))?,
                    )
                } else {
                    None
                };
                let name_arg = SqlArg::Text(command.name.clone());
                if previous.as_ref().is_none_or(|old| old.name != command.name)
                    && SqlRuntime::fetch_optional(
                        SqlExec::Tx(tx),
                        "select library_root_id from library_roots where name = {} and library_root_id <> {}",
                        &[name_arg.clone(), id_arg.clone()],
                    )
                    .await?
                    .is_some()
                {
                    bail!("library root name already exists");
                }
                for path in &command.paths {
                    if library_root_path_conflicts_tx(tx, id, path).await? {
                        bail!("folder already belongs to another library: {path}");
                    }
                }
                let root = LibraryRootSummary {
                    id,
                    name: command.name,
                    path: command
                        .paths
                        .first()
                        .ok_or_else(|| anyhow!("a library requires a folder"))?
                        .clone(),
                    collection_type: command.collection_type,
                    enabled: previous.as_ref().is_none_or(|old| old.enabled),
                };
                let path_arg = SqlArg::Text(root.path.clone());
                let type_arg = SqlArg::OptText(root.collection_type.clone());
                let (topic, payload) = if let Some(previous) = previous {
                    tx.execute("update library_roots set name = {}, path = {}, collection_type = {} where library_root_id = {}", &[name_arg, path_arg, type_arg, id_arg.clone()]).await?;
                    refresh_collection_metadata_tx(
                        tx,
                        id,
                        previous.collection_type.as_deref(),
                        root.collection_type.as_deref(),
                    )
                    .await?;
                    tx.execute(
                        "delete from library_root_paths where library_root_id = {}",
                        &[id_arg],
                    )
                    .await?;
                    (
                        LIBRARY_ROOT_PATH_UPDATED_TOPIC,
                        serde_json::to_value(LibraryRootPathUpdated {
                            root: root.clone(),
                            previous_path: previous.path,
                        })?,
                    )
                } else {
                    tx.execute("insert into library_roots (library_root_id,name,path,collection_type,created_at_ms) values ({},{},{},{},{})", &[id_arg,name_arg,path_arg,type_arg,SqlArg::I64(i64_from_u64(TimestampMs::now().0, "created_at_ms")?)]).await?;
                    (
                        LIBRARY_ROOT_ADDED_TOPIC,
                        serde_json::to_value(LibraryRootAdded { root: root.clone() })?,
                    )
                };
                for (position, path) in command.paths.iter().enumerate() {
                    insert_library_root_path_tx(tx, id, path, i64::try_from(position)?).await?;
                }
                let event =
                    insert_event_log_row_tx(tx, topic.to_string(), Some(action.correlation_id), payload)
                        .await?;
                insert_audit_log_row_tx(tx, &event, &AuditInsertRow {
                category: AuditCategory::Library, action: "configure_library_root".into(), outcome: AuditOutcome::Succeeded,
                origin: action.origin, actor, resource: Some(AuditResourceRef { kind: "library_root".into(), id: id.to_string() }),
                target: None, summary_json: json!({"name": root.name, "paths": command.paths, "collection_type": root.collection_type}),
            }).await?;
                Ok(ActionCommit::new(root, event))
            })
        }).await
    })
}

#[derive(Clone)]
pub(super) enum RootSelector {
    Name(String),
    Id(LibraryId),
}

pub(super) fn remove_root(
    datastore: StoreDatastore,
    action_context: &ActionContext,
    audit_actor: AuditActorRef,
    selector: RootSelector,
) -> Result<Option<ActionCommit<LibraryRootSummary>>> {
    let action_context = action_context.clone();

    wait_for_sql(async move {
        SqlRuntime::run_in_transaction(&datastore, "remove_library_root", move |tx| {
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            let selector = selector.clone();
            Box::pin(async move {
                let record = match selector {
                    RootSelector::Name(name) => root_by_unique_name_tx(tx, &name).await?,
                    RootSelector::Id(id) => get_root_tx(tx, id).await?,
                };
                let Some(root_record) = record else {
                    return Ok(None);
                };
                let root = LibraryRootSummary {
                    id: root_record.id,
                    name: root_record.name,
                    path: root_record.path,
                    collection_type: root_record.collection_type,
                    enabled: root_record.enabled,
                };
                delete_library_root_contents_tx(tx, root.id).await?;
                SqlRuntime::execute(
                    SqlExec::Tx(tx),
                    "delete from library_roots where library_root_id = {}",
                    &[SqlArg::Text(root.id.to_string())],
                )
                .await?;

                let event = insert_event_log_row_tx(
                    tx,
                    LIBRARY_ROOT_REMOVED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(LibraryRootRemoved { root: root.clone() })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    tx,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Library,
                        action: "remove_library_root".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(AuditResourceRef {
                            kind: "library_root".to_string(),
                            id: root.id.to_string(),
                        }),
                        target: None,
                        summary_json: json!({
                            "name": root.name,
                            "path": root.path,
                            "collection_type": root.collection_type,
                        }),
                    },
                )
                .await?;

                Ok(Some(ActionCommit::new(root, event)))
            })
        })
        .await
    })
}

pub(super) fn add_root_path_by_name(
    datastore: StoreDatastore,
    command: AddLibraryRootPath,
) -> Result<AddLibraryRootPathOutcome> {
    wait_for_sql(async move {
        SqlRuntime::run_in_transaction(&datastore, "add_library_root_path", move |tx| {
            let command = command.clone();
            Box::pin(async move {
                let Some(root_record) = root_by_unique_name_tx(tx, &command.name).await? else {
                    return Ok(AddLibraryRootPathOutcome::NotFound);
                };
                let paths = list_library_root_paths_tx(tx, root_record.id).await?;
                if paths.iter().any(|path| path == &command.path) {
                    return Ok(AddLibraryRootPathOutcome::AlreadyPresent);
                }
                if library_root_path_conflicts_tx(tx, root_record.id, &command.path).await? {
                    return Ok(AddLibraryRootPathOutcome::Conflict);
                }

                let position_index = next_library_root_path_position_tx(tx, root_record.id).await?;
                insert_library_root_path_tx(tx, root_record.id, &command.path, position_index)
                    .await?;
                Ok(AddLibraryRootPathOutcome::AlreadyPresent)
            })
        })
        .await
    })
}

pub(super) fn remove_root_path_by_name(
    datastore: StoreDatastore,
    action_context: &ActionContext,
    audit_actor: AuditActorRef,
    command: RemoveLibraryRootPath,
) -> Result<RemoveLibraryRootPathOutcome<ActionCommit<LibraryRootSummary>>> {
    let action_context = action_context.clone();

    wait_for_sql(async move {
        SqlRuntime::run_in_transaction(&datastore, "remove_library_root_path", move |tx| {
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            let command = command.clone();
            Box::pin(async move {
                let Some(root_record) = root_by_unique_name_tx(tx, &command.name).await? else {
                    return Ok(RemoveLibraryRootPathOutcome::NotFound);
                };
                let paths = list_library_root_paths_tx(tx, root_record.id).await?;
                if !paths.iter().any(|path| path == &command.path) {
                    return Ok(RemoveLibraryRootPathOutcome::NotPresent);
                }
                if paths.len() > 1 {
                    let (root, event) = remove_secondary_root_path_tx(
                        tx,
                        action_context.clone(),
                        audit_actor,
                        root_record,
                        &paths,
                        command.path,
                    )
                    .await?;
                    return Ok(RemoveLibraryRootPathOutcome::Removed(ActionCommit::new(
                        root, event,
                    )));
                }
                if root_record.path != command.path {
                    return Ok(RemoveLibraryRootPathOutcome::NotPresent);
                }

                let root = LibraryRootSummary {
                    id: root_record.id,
                    name: root_record.name,
                    path: root_record.path,
                    collection_type: root_record.collection_type,
                    enabled: root_record.enabled,
                };
                delete_library_root_contents_tx(tx, root.id).await?;
                SqlRuntime::execute(
                    SqlExec::Tx(tx),
                    "delete from library_roots where library_root_id = {}",
                    &[SqlArg::Text(root.id.to_string())],
                )
                .await?;

                let event = insert_event_log_row_tx(
                    tx,
                    LIBRARY_ROOT_REMOVED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(LibraryRootRemoved { root: root.clone() })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    tx,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Library,
                        action: "remove_library_root_path".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(AuditResourceRef {
                            kind: "library_root".to_string(),
                            id: root.id.to_string(),
                        }),
                        target: None,
                        summary_json: json!({
                            "name": root.name,
                            "path": root.path,
                            "collection_type": root.collection_type,
                        }),
                    },
                )
                .await?;

                Ok(RemoveLibraryRootPathOutcome::Removed(ActionCommit::new(
                    root, event,
                )))
            })
        })
        .await
    })
}

pub(super) fn rename_root_by_name(
    datastore: StoreDatastore,
    action_context: &ActionContext,
    audit_actor: AuditActorRef,
    command: RenameLibraryRoot,
) -> Result<RenameLibraryRootOutcome<ActionCommit<LibraryRootSummary>>> {
    let action_context = action_context.clone();

    wait_for_sql(async move {
        SqlRuntime::run_in_transaction(&datastore, "rename_library_root", move |tx| {
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            let command = command.clone();
            Box::pin(async move {
                let Some(root_record) = root_by_unique_name_tx(tx, &command.name).await? else {
                    return Ok(RenameLibraryRootOutcome::NotFound);
                };
                if root_record.name != command.new_name {
                    let conflicts = SqlRuntime::fetch_all(
                        SqlExec::Tx(tx),
                        "
                        select library_root_id
                        from library_roots
                        where name = {} and library_root_id <> {}
                        limit 1
                        ",
                        &[
                            SqlArg::Text(command.new_name.clone()),
                            SqlArg::Text(root_record.id.to_string()),
                        ],
                    )
                    .await?;
                    if !conflicts.is_empty() {
                        return Ok(RenameLibraryRootOutcome::Conflict);
                    }

                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "update library_roots set name = {} where library_root_id = {}",
                        &[
                            SqlArg::Text(command.new_name.clone()),
                            SqlArg::Text(root_record.id.to_string()),
                        ],
                    )
                    .await?;
                }

                let root = LibraryRootSummary {
                    id: root_record.id,
                    name: command.new_name,
                    path: root_record.path,
                    collection_type: root_record.collection_type,
                    enabled: root_record.enabled,
                };
                let event = insert_event_log_row_tx(
                    tx,
                    LIBRARY_ROOT_RENAMED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(LibraryRootRenamed {
                        root: root.clone(),
                        previous_name: root_record.name.clone(),
                    })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    tx,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Library,
                        action: "rename_library_root".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(AuditResourceRef {
                            kind: "library_root".to_string(),
                            id: root.id.to_string(),
                        }),
                        target: None,
                        summary_json: json!({
                            "previous_name": root_record.name,
                            "name": root.name,
                            "path": root.path,
                            "collection_type": root.collection_type,
                        }),
                    },
                )
                .await?;

                Ok(RenameLibraryRootOutcome::Renamed(ActionCommit::new(
                    root, event,
                )))
            })
        })
        .await
    })
}

pub(super) fn update_root_path_by_name(
    datastore: StoreDatastore,
    action_context: &ActionContext,
    audit_actor: AuditActorRef,
    command: UpdateLibraryRootPath,
) -> Result<UpdateLibraryRootPathOutcome<ActionCommit<LibraryRootSummary>>> {
    let action_context = action_context.clone();

    wait_for_sql(async move {
        SqlRuntime::run_in_transaction(&datastore, "update_library_root_path", move |tx| {
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            let command = command.clone();
            Box::pin(async move {
                let Some(root_record) = root_by_unique_name_tx(tx, &command.name).await? else {
                    return Ok(UpdateLibraryRootPathOutcome::NotFound);
                };

                if root_record.path != command.path {
                    if library_root_path_conflicts_tx(tx, root_record.id, &command.path).await? {
                        return Ok(UpdateLibraryRootPathOutcome::Conflict);
                    }

                    set_primary_library_root_path_tx(
                        tx,
                        root_record.id,
                        &root_record.path,
                        &command.path,
                    )
                    .await?;
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "update library_roots set path = {} where library_root_id = {}",
                        &[
                            SqlArg::Text(command.path.clone()),
                            SqlArg::Text(root_record.id.to_string()),
                        ],
                    )
                    .await?;
                }

                let root = LibraryRootSummary {
                    id: root_record.id,
                    name: root_record.name,
                    path: command.path,
                    collection_type: root_record.collection_type,
                    enabled: root_record.enabled,
                };
                let event = insert_event_log_row_tx(
                    tx,
                    LIBRARY_ROOT_PATH_UPDATED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(LibraryRootPathUpdated {
                        root: root.clone(),
                        previous_path: root_record.path.clone(),
                    })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    tx,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Library,
                        action: "update_library_root_path".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(AuditResourceRef {
                            kind: "library_root".to_string(),
                            id: root.id.to_string(),
                        }),
                        target: None,
                        summary_json: json!({
                            "name": root.name,
                            "previous_path": root_record.path,
                            "path": root.path,
                            "collection_type": root.collection_type,
                        }),
                    },
                )
                .await?;

                Ok(UpdateLibraryRootPathOutcome::Updated(ActionCommit::new(
                    root, event,
                )))
            })
        })
        .await
    })
}

async fn refresh_collection_metadata_tx(
    tx: &mut SqlTx<'_>,
    id: LibraryId,
    previous: Option<&str>,
    current: Option<&str>,
) -> Result<()> {
    if previous != current && (current == Some("youtube") || previous == Some("youtube")) {
        tx.execute(
            "update ingest_candidates set metadata_status = 'pending' where library_root_id = {} and ingest_status != 'unavailable'",
            &[SqlArg::Text(id.to_string())],
        ).await?;
    }
    Ok(())
}

pub(super) fn update_root_collection_type(
    datastore: StoreDatastore,
    action_context: &ActionContext,
    audit_actor: AuditActorRef,
    command: UpdateLibraryRootCollectionType,
) -> Result<UpdateLibraryRootCollectionTypeOutcome<ActionCommit<LibraryRootSummary>>> {
    let action_context = action_context.clone();

    wait_for_sql(async move {
        SqlRuntime::run_in_transaction(
            &datastore,
            "update_library_root_collection_type",
            move |tx| {
                let action_context = action_context.clone();
                let audit_actor = audit_actor.clone();
                let command = command.clone();
                Box::pin(async move {
                    let Some(root_record) = get_root_tx(tx, command.root_id).await? else {
                        return Ok(UpdateLibraryRootCollectionTypeOutcome::NotFound);
                    };
                    let previous_collection_type = root_record.collection_type.clone();

                    if root_record.collection_type != command.collection_type {
                        SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "update library_roots set collection_type = {} where library_root_id = {}",
                        &[
                            SqlArg::OptText(command.collection_type.clone()),
                            SqlArg::Text(root_record.id.to_string()),
                        ],
                    )
                    .await?;
                        refresh_collection_metadata_tx(tx, root_record.id, previous_collection_type.as_deref(), command.collection_type.as_deref()).await?;
                    }

                    let root = LibraryRootSummary {
                        id: root_record.id,
                        name: root_record.name,
                        path: root_record.path,
                        collection_type: command.collection_type,
                        enabled: root_record.enabled,
                    };
                    let event = insert_event_log_row_tx(
                        tx,
                        LIBRARY_ROOT_COLLECTION_TYPE_UPDATED_TOPIC.to_string(),
                        Some(action_context.correlation_id),
                        serde_json::to_value(LibraryRootCollectionTypeUpdated {
                            root: root.clone(),
                            previous_collection_type: previous_collection_type.clone(),
                        })?,
                    )
                    .await?;
                    insert_audit_log_row_tx(
                        tx,
                        &event,
                        &AuditInsertRow {
                            category: AuditCategory::Library,
                            action: "update_library_root_collection_type".to_string(),
                            outcome: AuditOutcome::Succeeded,
                            origin: action_context.origin,
                            actor: audit_actor,
                            resource: Some(AuditResourceRef {
                                kind: "library_root".to_string(),
                                id: root.id.to_string(),
                            }),
                            target: None,
                            summary_json: json!({
                                "name": root.name,
                                "path": root.path,
                                "previous_collection_type": previous_collection_type,
                                "collection_type": root.collection_type,
                            }),
                        },
                    )
                    .await?;

                    Ok(UpdateLibraryRootCollectionTypeOutcome::Updated(
                        ActionCommit::new(root, event),
                    ))
                })
            },
        )
        .await
    })
}

pub(super) fn update_root_enabled(
    datastore: StoreDatastore,
    action_context: &ActionContext,
    audit_actor: AuditActorRef,
    command: UpdateLibraryRootEnabled,
) -> Result<UpdateLibraryRootEnabledOutcome<ActionCommit<LibraryRootSummary>>> {
    let action_context = action_context.clone();

    wait_for_sql(async move {
        SqlRuntime::run_in_transaction(&datastore, "update_library_root_enabled", move |tx| {
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            let command = command.clone();
            Box::pin(async move {
                let Some(root_record) = get_root_tx(tx, command.root_id).await? else {
                    return Ok(UpdateLibraryRootEnabledOutcome::NotFound);
                };
                let previous_enabled = root_record.enabled;

                if root_record.enabled != command.enabled {
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "update library_roots set enabled = {} where library_root_id = {}",
                        &[
                            SqlArg::Bool(command.enabled),
                            SqlArg::Text(root_record.id.to_string()),
                        ],
                    )
                    .await?;
                }

                let root = LibraryRootSummary {
                    id: root_record.id,
                    name: root_record.name,
                    path: root_record.path,
                    collection_type: root_record.collection_type,
                    enabled: command.enabled,
                };
                let event = insert_event_log_row_tx(
                    tx,
                    LIBRARY_ROOT_ENABLED_UPDATED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(LibraryRootEnabledUpdated {
                        root: root.clone(),
                        previous_enabled,
                    })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    tx,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Library,
                        action: "update_library_root_enabled".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(AuditResourceRef {
                            kind: "library_root".to_string(),
                            id: root.id.to_string(),
                        }),
                        target: None,
                        summary_json: json!({
                            "name": root.name,
                            "path": root.path,
                            "previous_enabled": previous_enabled,
                            "enabled": root.enabled,
                        }),
                    },
                )
                .await?;

                Ok(UpdateLibraryRootEnabledOutcome::Updated(ActionCommit::new(
                    root, event,
                )))
            })
        })
        .await
    })
}

async fn get_root_tx(tx: &mut SqlTx<'_>, root_id: LibraryId) -> Result<Option<LibraryRootRecord>> {
    SqlRuntime::fetch_optional(
        SqlExec::Tx(tx),
        "
        select library_root_id, name, path, collection_type, enabled, created_at_ms
        from library_roots
        where library_root_id = {}
        ",
        &[SqlArg::Text(root_id.to_string())],
    )
    .await?
    .as_ref()
    .map(map_root_sql_row)
    .transpose()
}

async fn root_by_unique_name_tx(
    tx: &mut SqlTx<'_>,
    name: &str,
) -> Result<Option<LibraryRootRecord>> {
    let rows = SqlRuntime::fetch_all(
        SqlExec::Tx(tx),
        "
        select library_root_id, name, path, collection_type, enabled, created_at_ms
        from library_roots
        where name = {}
        order by created_at_ms asc, library_root_id asc
        ",
        &[SqlArg::Text(name.to_string())],
    )
    .await?;
    let root_count = rows.len();
    let mut roots = rows
        .iter()
        .map(map_root_sql_row)
        .collect::<Result<Vec<_>>>()?;
    let root = roots.pop();
    if root_count > 1 {
        bail!("multiple library roots match name `{}`", name);
    }
    Ok(root)
}

async fn list_library_root_paths_tx(
    transaction: &mut SqlTx<'_>,
    root_id: LibraryId,
) -> Result<Vec<String>> {
    let rows = SqlRuntime::fetch_all(
        SqlExec::Tx(transaction),
        "
        select path
        from library_root_paths
        where library_root_id = {}
        order by position_index asc, path asc
        ",
        &[SqlArg::Text(root_id.to_string())],
    )
    .await?;
    rows.iter().map(|row| row.text("path")).collect()
}

async fn insert_library_root_path_tx(
    transaction: &mut SqlTx<'_>,
    root_id: LibraryId,
    path: &str,
    position_index: i64,
) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "
        insert into library_root_paths (
            library_root_id,
            path,
            position_index
        )
        values ({}, {}, {})
        ",
        &[
            SqlArg::Text(root_id.to_string()),
            SqlArg::Text(path.to_string()),
            SqlArg::I64(position_index),
        ],
    )
    .await?;
    Ok(())
}

async fn library_root_path_conflicts_tx(
    transaction: &mut SqlTx<'_>,
    root_id: LibraryId,
    path: &str,
) -> Result<bool> {
    SqlRuntime::fetch_optional(
        SqlExec::Tx(transaction),
        "
        select library_root_id
        from library_root_paths
        where path = {}
          and library_root_id <> {}
        limit 1
        ",
        &[
            SqlArg::Text(path.to_string()),
            SqlArg::Text(root_id.to_string()),
        ],
    )
    .await
    .map(|row| row.is_some())
}

async fn next_library_root_path_position_tx(
    transaction: &mut SqlTx<'_>,
    root_id: LibraryId,
) -> Result<i64> {
    let row = SqlRuntime::fetch_optional(
        SqlExec::Tx(transaction),
        "
        select coalesce(max(position_index), -1) + 1 as next_position
        from library_root_paths
        where library_root_id = {}
        ",
        &[SqlArg::Text(root_id.to_string())],
    )
    .await?;
    row.as_ref()
        .map(|row| row.i64("next_position"))
        .transpose()
        .map(|value| value.unwrap_or(0))
}

async fn delete_library_root_path_tx(
    transaction: &mut SqlTx<'_>,
    root_id: LibraryId,
    path: &str,
) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "
        delete from library_root_paths
        where library_root_id = {}
          and path = {}
        ",
        &[
            SqlArg::Text(root_id.to_string()),
            SqlArg::Text(path.to_string()),
        ],
    )
    .await?;
    Ok(())
}

async fn set_primary_library_root_path_tx(
    transaction: &mut SqlTx<'_>,
    root_id: LibraryId,
    previous_path: &str,
    path: &str,
) -> Result<()> {
    if previous_path == path {
        return Ok(());
    }
    if library_root_path_conflicts_tx(transaction, root_id, path).await? {
        bail!("library root path already exists");
    }
    let paths = list_library_root_paths_tx(transaction, root_id).await?;
    if paths.iter().any(|existing| existing == path) {
        delete_library_root_path_tx(transaction, root_id, previous_path).await?;
        SqlRuntime::execute(
            SqlExec::Tx(transaction),
            "
            update library_root_paths
            set position_index = 0
            where library_root_id = {}
              and path = {}
            ",
            &[
                SqlArg::Text(root_id.to_string()),
                SqlArg::Text(path.to_string()),
            ],
        )
        .await?;
    } else {
        SqlRuntime::execute(
            SqlExec::Tx(transaction),
            "
            update library_root_paths
            set path = {},
                position_index = 0
            where library_root_id = {}
              and path = {}
            ",
            &[
                SqlArg::Text(path.to_string()),
                SqlArg::Text(root_id.to_string()),
                SqlArg::Text(previous_path.to_string()),
            ],
        )
        .await?;
    }
    Ok(())
}

async fn remove_secondary_root_path_tx(
    tx: &mut SqlTx<'_>,
    action_context: ActionContext,
    audit_actor: AuditActorRef,
    root_record: LibraryRootRecord,
    paths: &[String],
    removed_path: String,
) -> Result<(LibraryRootSummary, EventEnvelope)> {
    delete_library_root_path_tx(tx, root_record.id, &removed_path).await?;
    let mut root_path = root_record.path.clone();
    if root_record.path == removed_path {
        let new_primary_path = paths
            .iter()
            .find(|path| *path != &removed_path)
            .cloned()
            .ok_or_else(|| anyhow!("library root has no remaining path"))?;
        SqlRuntime::execute(
            SqlExec::Tx(tx),
            "update library_roots set path = {} where library_root_id = {}",
            &[
                SqlArg::Text(new_primary_path.clone()),
                SqlArg::Text(root_record.id.to_string()),
            ],
        )
        .await?;
        SqlRuntime::execute(
            SqlExec::Tx(tx),
            "
            update library_root_paths
            set position_index = 0
            where library_root_id = {}
              and path = {}
            ",
            &[
                SqlArg::Text(root_record.id.to_string()),
                SqlArg::Text(new_primary_path.clone()),
            ],
        )
        .await?;
        root_path = new_primary_path;
    }

    let root = LibraryRootSummary {
        id: root_record.id,
        name: root_record.name,
        path: root_path,
        collection_type: root_record.collection_type,
        enabled: root_record.enabled,
    };
    let event = insert_event_log_row_tx(
        tx,
        LIBRARY_ROOT_PATH_UPDATED_TOPIC.to_string(),
        Some(action_context.correlation_id),
        serde_json::to_value(LibraryRootPathUpdated {
            root: root.clone(),
            previous_path: removed_path.clone(),
        })?,
    )
    .await?;
    insert_audit_log_row_tx(
        tx,
        &event,
        &AuditInsertRow {
            category: AuditCategory::Library,
            action: "remove_library_root_path".to_string(),
            outcome: AuditOutcome::Succeeded,
            origin: action_context.origin,
            actor: audit_actor,
            resource: Some(AuditResourceRef {
                kind: "library_root".to_string(),
                id: root.id.to_string(),
            }),
            target: None,
            summary_json: json!({
                "name": root.name,
                "path": root.path,
                "removed_path": removed_path,
                "collection_type": root.collection_type,
            }),
        },
    )
    .await?;

    Ok((root, event))
}

async fn delete_library_root_contents_tx(tx: &mut SqlTx<'_>, root_id: LibraryId) -> Result<()> {
    let root_id = root_id.to_string();
    let movie_ids = text_column_values(
        tx,
        "select movie_id from movies where library_root_id = {}",
        &[SqlArg::Text(root_id.clone())],
        "movie_id",
    )
    .await?;
    let series_ids = text_column_values(
        tx,
        "select series_id from series where library_root_id = {}",
        &[SqlArg::Text(root_id.clone())],
        "series_id",
    )
    .await?;
    let episode_ids = text_column_values(
        tx,
        "
        select episodes.episode_id
        from episodes
        inner join series on series.series_id = episodes.series_id
        where series.library_root_id = {}
        ",
        &[SqlArg::Text(root_id.clone())],
        "episode_id",
    )
    .await?;

    delete_owner_projection_rows(tx, "movie", &movie_ids).await?;
    delete_owner_projection_rows(tx, "series", &series_ids).await?;
    delete_owner_projection_rows(tx, "episode", &episode_ids).await
}
