use anyhow::Result;
use volt_model::common::time::TimestampMs;
use volt_model::identity::ids::UserId;
use volt_model::personalization::{
    DISPLAY_PREFERENCES_UPDATED_TOPIC, DisplayPreferencesUpdated, USER_ITEM_DATA_UPDATED_TOPIC,
    UserItemDataUpdated,
};

use crate::audit::model::{
    ActionCommit, ActionContext, AuditActorRef, AuditCategory, AuditInsertRow, AuditOutcome,
    AuditResourceRef, AuditTargetRef,
};
use crate::persistence::event_store::{insert_audit_log_row_tx, insert_event_log_row_tx};
use crate::personalization::model::{DisplayPreferences, PersonalizedItemRef, UserItemData};
use crate::personalization::store::PersonalizationStore;

#[derive(Debug, Clone)]
pub struct PersonalizationService {
    store: PersonalizationStore,
}

impl PersonalizationService {
    pub fn new(store: PersonalizationStore) -> Self {
        Self { store }
    }

    pub fn display_preferences(
        &self,
        user_id: UserId,
        display_preferences_id: &str,
        client: &str,
    ) -> Result<DisplayPreferences> {
        self.store
            .display_preferences(user_id, display_preferences_id, client)
    }

    pub fn save_display_preferences(
        &self,
        user_id: UserId,
        preferences: DisplayPreferences,
    ) -> Result<DisplayPreferences> {
        self.store.save_display_preferences(user_id, preferences)
    }

    pub fn save_display_preferences_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        user_id: UserId,
        preferences: DisplayPreferences,
    ) -> Result<ActionCommit<DisplayPreferences>> {
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        let store = self.store.clone();
        let mut preferences = preferences;
        preferences.updated_at_ms = TimestampMs::now().0;
        self.store
            .run_in_transaction("save_display_preferences_with_action", move |tx| {
                let action_context = action_context.clone();
                let audit_actor = audit_actor.clone();
                let store = store.clone();
                let preferences = preferences.clone();
                Box::pin(async move {
                    store
                        .save_display_preferences_in(tx, user_id, &preferences)
                        .await?;
                    let preferences = store
                        .fetch_display_preferences_in(
                            tx,
                            user_id,
                            &preferences.display_preferences_id,
                            &preferences.client,
                        )
                        .await?;
                    let event = insert_display_preferences_event_tx(
                        tx,
                        &action_context,
                        user_id,
                        &preferences,
                    )
                    .await?;
                    insert_display_preferences_audit_tx(
                        tx,
                        &event,
                        action_context.origin,
                        audit_actor,
                        user_id,
                        &preferences,
                    )
                    .await?;
                    Ok(ActionCommit::new(preferences, event))
                })
            })
    }

    pub(crate) fn user_items(&self, user_id: UserId) -> Result<Vec<UserItemData>> {
        self.store.user_items(user_id)
    }

    pub fn user_item_data(
        &self,
        user_id: UserId,
        item: &PersonalizedItemRef,
    ) -> Result<UserItemData> {
        self.store.user_item_data(user_id, item)
    }

    pub fn set_favorite(
        &self,
        user_id: UserId,
        item: &PersonalizedItemRef,
        is_favorite: bool,
    ) -> Result<UserItemData> {
        self.store.set_favorite(user_id, item, is_favorite)
    }

    pub fn set_favorite_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        user_id: UserId,
        item: &PersonalizedItemRef,
        is_favorite: bool,
    ) -> Result<ActionCommit<UserItemData>> {
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        let item = item.clone();
        let store = self.store.clone();
        let updated_at_ms = TimestampMs::now().0;
        self.store
            .run_in_transaction("set_user_item_favorite_with_action", move |tx| {
                let action_context = action_context.clone();
                let audit_actor = audit_actor.clone();
                let item = item.clone();
                let store = store.clone();
                Box::pin(async move {
                    store
                        .set_favorite_in(tx, user_id, &item, is_favorite, updated_at_ms)
                        .await?;
                    let data = store.fetch_user_item_data_in(tx, user_id, &item).await?;
                    let event =
                        insert_user_item_data_event_tx(tx, &action_context, user_id, &data).await?;
                    insert_user_item_data_audit_tx(
                        tx,
                        &event,
                        action_context.origin,
                        audit_actor,
                        user_id,
                        "set_user_item_favorite",
                        &data,
                    )
                    .await?;
                    Ok(ActionCommit::new(data, event))
                })
            })
    }

    pub fn set_rating(
        &self,
        user_id: UserId,
        item: &PersonalizedItemRef,
        personal_rating: Option<f64>,
    ) -> Result<UserItemData> {
        self.store.set_rating(user_id, item, personal_rating)
    }

    pub fn set_rating_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        user_id: UserId,
        item: &PersonalizedItemRef,
        personal_rating: Option<f64>,
    ) -> Result<ActionCommit<UserItemData>> {
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        let item = item.clone();
        let store = self.store.clone();
        let updated_at_ms = TimestampMs::now().0;
        self.store
            .run_in_transaction("set_user_item_rating_with_action", move |tx| {
                let action_context = action_context.clone();
                let audit_actor = audit_actor.clone();
                let item = item.clone();
                let store = store.clone();
                Box::pin(async move {
                    store
                        .set_rating_in(tx, user_id, &item, personal_rating, updated_at_ms)
                        .await?;
                    let data = store.fetch_user_item_data_in(tx, user_id, &item).await?;
                    let event =
                        insert_user_item_data_event_tx(tx, &action_context, user_id, &data).await?;
                    insert_user_item_data_audit_tx(
                        tx,
                        &event,
                        action_context.origin,
                        audit_actor,
                        user_id,
                        "set_user_item_rating",
                        &data,
                    )
                    .await?;
                    Ok(ActionCommit::new(data, event))
                })
            })
    }

    pub fn set_played(
        &self,
        user_id: UserId,
        item: &PersonalizedItemRef,
        played: bool,
        last_played_at_ms: Option<u64>,
    ) -> Result<UserItemData> {
        self.store
            .set_played(user_id, item, played, last_played_at_ms)
    }

    /// Marks several items in one transaction, so a season or series is never left
    /// half watched. The audit entry and returned data describe the first item; every
    /// item gets its own update event.
    pub fn set_played_many_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        user_id: UserId,
        items: Vec<PersonalizedItemRef>,
        played: bool,
        last_played_at_ms: Option<u64>,
    ) -> Result<ActionCommit<Vec<UserItemData>>> {
        if items.is_empty() {
            anyhow::bail!("at least one item is required");
        }
        let action_context = action_context.clone();
        let store = self.store.clone();
        let updated_at_ms = TimestampMs::now().0;
        let last_played_at_ms = played.then_some(last_played_at_ms.unwrap_or(updated_at_ms));
        self.store
            .run_in_transaction("set_user_items_played_with_action", move |tx| {
                let action_context = action_context.clone();
                let audit_actor = audit_actor.clone();
                let items = items.clone();
                let store = store.clone();
                Box::pin(async move {
                    let mut saved = Vec::with_capacity(items.len());
                    let mut events = Vec::with_capacity(items.len());
                    for item in &items {
                        store
                            .set_played_in(
                                tx,
                                user_id,
                                item,
                                played,
                                last_played_at_ms,
                                updated_at_ms,
                            )
                            .await?;
                        let data = store.fetch_user_item_data_in(tx, user_id, item).await?;
                        events.push(
                            insert_user_item_data_event_tx(tx, &action_context, user_id, &data)
                                .await?,
                        );
                        saved.push(data);
                    }
                    let primary_event = events.remove(0);
                    insert_user_item_data_audit_tx(
                        tx,
                        &primary_event,
                        action_context.origin,
                        audit_actor,
                        user_id,
                        "set_user_item_played",
                        &saved[0],
                    )
                    .await?;
                    let mut commit = ActionCommit::new(saved, primary_event);
                    commit.secondary_events = events;
                    Ok(commit)
                })
            })
    }

    pub fn set_played_with_action(
        &self,
        action_context: &ActionContext,
        audit_actor: AuditActorRef,
        user_id: UserId,
        item: &PersonalizedItemRef,
        played: bool,
        last_played_at_ms: Option<u64>,
    ) -> Result<ActionCommit<UserItemData>> {
        let action_context = action_context.clone();
        let audit_actor = audit_actor.clone();
        let item = item.clone();
        let store = self.store.clone();
        let updated_at_ms = TimestampMs::now().0;
        let last_played_at_ms = played.then_some(last_played_at_ms.unwrap_or(updated_at_ms));
        self.store
            .run_in_transaction("set_user_item_played_with_action", move |tx| {
                let action_context = action_context.clone();
                let audit_actor = audit_actor.clone();
                let item = item.clone();
                let store = store.clone();
                Box::pin(async move {
                    store
                        .set_played_in(tx, user_id, &item, played, last_played_at_ms, updated_at_ms)
                        .await?;
                    let data = store.fetch_user_item_data_in(tx, user_id, &item).await?;
                    let event =
                        insert_user_item_data_event_tx(tx, &action_context, user_id, &data).await?;
                    insert_user_item_data_audit_tx(
                        tx,
                        &event,
                        action_context.origin,
                        audit_actor,
                        user_id,
                        "set_user_item_played",
                        &data,
                    )
                    .await?;
                    Ok(ActionCommit::new(data, event))
                })
            })
    }
}

async fn insert_display_preferences_event_tx(
    tx: &mut crate::persistence::sql::runtime::SqlTx<'_>,
    action_context: &ActionContext,
    user_id: UserId,
    preferences: &DisplayPreferences,
) -> Result<volt_model::events::envelope::EventEnvelope> {
    insert_event_log_row_tx(
        tx,
        DISPLAY_PREFERENCES_UPDATED_TOPIC.to_string(),
        Some(action_context.correlation_id),
        serde_json::to_value(display_preferences_updated(user_id, preferences))?,
    )
    .await
}

async fn insert_display_preferences_audit_tx(
    tx: &mut crate::persistence::sql::runtime::SqlTx<'_>,
    event: &volt_model::events::envelope::EventEnvelope,
    origin: crate::audit::model::AuditOrigin,
    audit_actor: AuditActorRef,
    user_id: UserId,
    preferences: &DisplayPreferences,
) -> Result<()> {
    insert_audit_log_row_tx(
        tx,
        event,
        &AuditInsertRow {
            category: AuditCategory::Library,
            action: "save_display_preferences".to_string(),
            outcome: AuditOutcome::Succeeded,
            origin,
            actor: audit_actor,
            resource: Some(AuditResourceRef {
                kind: "display_preferences".to_string(),
                id: format!(
                    "{}:{}",
                    preferences.display_preferences_id, preferences.client
                ),
            }),
            target: Some(AuditTargetRef {
                kind: "user".to_string(),
                id: user_id.to_string(),
            }),
            summary_json: serde_json::json!({
                "display_preferences_id": preferences.display_preferences_id,
                "client": preferences.client,
                "sort_by": preferences.sort_by,
                "sort_order": preferences.sort_order,
                "show_backdrop": preferences.show_backdrop,
                "show_sidebar": preferences.show_sidebar,
                "updated_at_ms": preferences.updated_at_ms,
            }),
        },
    )
    .await
}

pub(crate) async fn insert_user_item_data_event_tx(
    tx: &mut crate::persistence::sql::runtime::SqlTx<'_>,
    action_context: &ActionContext,
    user_id: UserId,
    data: &UserItemData,
) -> Result<volt_model::events::envelope::EventEnvelope> {
    insert_event_log_row_tx(
        tx,
        USER_ITEM_DATA_UPDATED_TOPIC.to_string(),
        Some(action_context.correlation_id),
        serde_json::to_value(user_item_data_updated(user_id, data))?,
    )
    .await
}

async fn insert_user_item_data_audit_tx(
    tx: &mut crate::persistence::sql::runtime::SqlTx<'_>,
    event: &volt_model::events::envelope::EventEnvelope,
    origin: crate::audit::model::AuditOrigin,
    audit_actor: AuditActorRef,
    user_id: UserId,
    action: &str,
    data: &UserItemData,
) -> Result<()> {
    insert_audit_log_row_tx(
        tx,
        event,
        &AuditInsertRow {
            category: AuditCategory::Library,
            action: action.to_string(),
            outcome: AuditOutcome::Succeeded,
            origin,
            actor: audit_actor,
            resource: Some(AuditResourceRef {
                kind: "user_item_data".to_string(),
                id: data.item_ref.clone(),
            }),
            target: Some(AuditTargetRef {
                kind: "user".to_string(),
                id: user_id.to_string(),
            }),
            summary_json: serde_json::json!({
                "item_ref": data.item_ref.clone(),
                "item_kind": data.item_kind.as_str(),
                "item_id": data.item_id.clone(),
                "is_favorite": data.is_favorite,
                "personal_rating": data.personal_rating,
                "played": data.played,
                "play_count": data.play_count,
                "last_played_at_ms": data.last_played_at_ms,
                "updated_at_ms": data.updated_at_ms,
            }),
        },
    )
    .await
}

fn display_preferences_updated(
    user_id: UserId,
    preferences: &DisplayPreferences,
) -> DisplayPreferencesUpdated {
    DisplayPreferencesUpdated {
        user_id,
        display_preferences_id: preferences.display_preferences_id.clone(),
        client: preferences.client.clone(),
        view_type: preferences.view_type.clone(),
        sort_by: preferences.sort_by.clone(),
        index_by: preferences.index_by.clone(),
        remember_indexing: preferences.remember_indexing,
        primary_image_height: preferences.primary_image_height,
        primary_image_width: preferences.primary_image_width,
        custom_prefs: preferences.custom_prefs.clone(),
        scroll_direction: preferences.scroll_direction.clone(),
        show_backdrop: preferences.show_backdrop,
        remember_sorting: preferences.remember_sorting,
        sort_order: preferences.sort_order.clone(),
        show_sidebar: preferences.show_sidebar,
        updated_at_ms: preferences.updated_at_ms,
    }
}

fn user_item_data_updated(user_id: UserId, data: &UserItemData) -> UserItemDataUpdated {
    UserItemDataUpdated {
        user_id,
        item_ref: data.item_ref.clone(),
        item_kind: data.item_kind.as_str().to_string(),
        item_id: data.item_id.clone(),
        is_favorite: data.is_favorite,
        personal_rating: data.personal_rating,
        played: data.played,
        play_count: data.play_count,
        last_played_at_ms: data.last_played_at_ms,
        updated_at_ms: data.updated_at_ms,
    }
}
