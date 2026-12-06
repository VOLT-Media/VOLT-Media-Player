use anyhow::{Result, bail};
use volt_model::devices::capability::DeviceClientCapabilities;
use volt_model::devices::device::DeviceProfile;
use volt_model::devices::events::{
    DEVICE_CAPABILITIES_UPDATED_TOPIC, DEVICE_CUSTOM_NAME_UPDATED_TOPIC, DEVICE_DELETED_TOPIC,
    DEVICE_RENAMED_TOPIC, DeviceCapabilitiesUpdated, DeviceCustomNameUpdated, DeviceDeleted,
    DeviceRenamed,
};
use volt_model::identity::ids::DeviceId;

use crate::audit::model::{
    ActionCommit, ActionContext, AuditActorRef, AuditCategory, AuditInsertRow, AuditOutcome,
    AuditResourceRef,
};
use crate::identity::persistence::IdentityStore;
use crate::persistence::event_store::{insert_audit_log_row_tx, insert_event_log_row_tx};
use crate::persistence::sql::runtime::StoreDatastore;

#[derive(Debug, Clone)]
pub struct DeviceService {
    store: IdentityStore,
}

impl DeviceService {
    pub fn new(datastore: StoreDatastore) -> Self {
        Self {
            store: IdentityStore::new(datastore),
        }
    }

    pub fn list_devices(&self) -> Result<Vec<DeviceProfile>> {
        self.store.list_devices()
    }

    pub fn rename_device(&self, device_id: DeviceId, name: &str) -> Result<()> {
        self.store.rename_device(device_id, name)
    }

    pub fn set_device_custom_name(
        &self,
        device_id: DeviceId,
        custom_name: Option<&str>,
    ) -> Result<()> {
        self.store.set_device_custom_name(device_id, custom_name)
    }

    pub fn update_device_capabilities(
        &self,
        device_id: DeviceId,
        capabilities: &DeviceClientCapabilities,
    ) -> Result<bool> {
        self.store
            .update_device_capabilities(device_id, capabilities)
    }

    pub fn delete_device(&self, device_id: DeviceId) -> Result<bool> {
        self.store.delete_device(device_id)
    }

    pub fn rename_device_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        device_id: DeviceId,
        name: &str,
    ) -> Result<ActionCommit<DeviceId>> {
        let name = name.trim();
        if name.is_empty() {
            bail!("device name cannot be empty");
        }

        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        let name = name.to_string();
        let store = self.store.clone();
        self.store.with_transaction(move |transaction| {
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            let name = name.clone();
            let store = store.clone();
            Box::pin(async move {
                store
                    .rename_device_in(transaction, device_id, &name)
                    .await?;
                let event = insert_event_log_row_tx(
                    transaction,
                    DEVICE_RENAMED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(DeviceRenamed {
                        device_id,
                        name: name.clone(),
                    })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    transaction,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Identity,
                        action: "rename_current_device".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(AuditResourceRef {
                            kind: "device".to_string(),
                            id: device_id.to_string(),
                        }),
                        target: None,
                        summary_json: serde_json::json!({
                            "name": name,
                        }),
                    },
                )
                .await?;
                Ok(ActionCommit::new(device_id, event))
            })
        })
    }

    pub fn set_device_custom_name_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        device_id: DeviceId,
        custom_name: Option<&str>,
    ) -> Result<ActionCommit<DeviceId>> {
        let custom_name = custom_name.map(str::trim).filter(|value| !value.is_empty());
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        let custom_name = custom_name.map(str::to_string);
        let store = self.store.clone();
        self.store.with_transaction(move |transaction| {
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            let custom_name = custom_name.clone();
            let store = store.clone();
            Box::pin(async move {
                store
                    .set_device_custom_name_in(transaction, device_id, custom_name.as_deref())
                    .await?;
                let event = insert_event_log_row_tx(
                    transaction,
                    DEVICE_CUSTOM_NAME_UPDATED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(DeviceCustomNameUpdated {
                        device_id,
                        custom_name: custom_name.clone(),
                    })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    transaction,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Identity,
                        action: "set_device_custom_name".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(AuditResourceRef {
                            kind: "device".to_string(),
                            id: device_id.to_string(),
                        }),
                        target: None,
                        summary_json: serde_json::json!({
                            "custom_name": custom_name,
                        }),
                    },
                )
                .await?;
                Ok(ActionCommit::new(device_id, event))
            })
        })
    }

    pub fn update_device_capabilities_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        device_id: DeviceId,
        capabilities: &DeviceClientCapabilities,
    ) -> Result<ActionCommit<DeviceId>> {
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        let capabilities = capabilities.clone();
        let store = self.store.clone();
        self.store.with_transaction(move |transaction| {
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            let capabilities = capabilities.clone();
            let store = store.clone();
            Box::pin(async move {
                let updated = store
                    .update_device_capabilities_in(transaction, device_id, &capabilities)
                    .await?;
                if !updated {
                    bail!("device not found");
                }
                let event = insert_event_log_row_tx(
                    transaction,
                    DEVICE_CAPABILITIES_UPDATED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(DeviceCapabilitiesUpdated {
                        device_id,
                        capabilities: capabilities.clone(),
                    })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    transaction,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Identity,
                        action: "update_device_capabilities".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(AuditResourceRef {
                            kind: "device".to_string(),
                            id: device_id.to_string(),
                        }),
                        target: None,
                        summary_json: serde_json::json!({
                            "capabilities": capabilities,
                        }),
                    },
                )
                .await?;
                Ok(ActionCommit::new(device_id, event))
            })
        })
    }

    pub fn delete_device_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        device_id: DeviceId,
    ) -> Result<ActionCommit<DeviceId>> {
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        let store = self.store.clone();
        self.store.with_transaction(move |transaction| {
            let action_context = action_context.clone();
            let audit_actor = audit_actor.clone();
            let store = store.clone();
            Box::pin(async move {
                let deleted = store.delete_device_in(transaction, device_id).await?;
                if !deleted {
                    bail!("device not found");
                }
                let event = insert_event_log_row_tx(
                    transaction,
                    DEVICE_DELETED_TOPIC.to_string(),
                    Some(action_context.correlation_id),
                    serde_json::to_value(DeviceDeleted { device_id })?,
                )
                .await?;
                insert_audit_log_row_tx(
                    transaction,
                    &event,
                    &AuditInsertRow {
                        category: AuditCategory::Identity,
                        action: "delete_device".to_string(),
                        outcome: AuditOutcome::Succeeded,
                        origin: action_context.origin,
                        actor: audit_actor,
                        resource: Some(AuditResourceRef {
                            kind: "device".to_string(),
                            id: device_id.to_string(),
                        }),
                        target: None,
                        summary_json: serde_json::json!({}),
                    },
                )
                .await?;
                Ok(ActionCommit::new(device_id, event))
            })
        })
    }
}
