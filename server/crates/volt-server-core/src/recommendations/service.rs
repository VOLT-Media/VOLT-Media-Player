use super::{
    model::*,
    store::{RecommendationStore, json as sql_json, number, text},
};
use crate::{
    config::AppConfig,
    event_bus::EventBus,
    persistence::{
        event_store::insert_event_log_row_tx,
        sql::runtime::{SqlArg, SqlRuntime},
    },
};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::sync::Arc;
use volt_model::{common::time::TimestampMs, events::envelope::EventEnvelope};
mod catalog;
mod categories;
mod evaluation;
mod events;
mod query;
mod home;

#[derive(Debug, Clone)]
pub struct RecommendationService {
    pub(crate) store: RecommendationStore,
    pub(crate) config: AppConfig,
    pub(crate) events: Arc<EventBus>,
    content_filter: crate::library::content_filter::ContentFilter,
}
impl RecommendationService {
    pub fn new(store: RecommendationStore, config: AppConfig, events: Arc<EventBus>) -> Self {
        Self {
            store,
            config,
            events,
            content_filter: Default::default(),
        }
    }
    pub fn with_content_filter(mut self, filter: crate::library::content_filter::ContentFilter) -> Self {
        self.content_filter=filter; self
    }
    fn available_filter(&self) -> String {
        if self.content_filter.rule.unrestricted() { return catalog::AVAILABLE.into(); }
        // Fixed certification vocabulary only; no user or metadata text is interpolated.
        let labels=["U","G","TV-G","TV-Y","ALL","0","TV-Y7","TV-Y7-FV","7","7+","PG","TV-PG","12","12A","12+","PG-13","13","13+","TV-14","14","14+","15","15+","16","16+","R","NC-17","TV-MA","18","18+","R18"];
        let allowed=labels.iter().filter(|s|self.content_filter.rule.allows(Some(s))).map(|s|format!("'age:{}'",super::features::normalize(s))).collect::<Vec<_>>().join(",");
        if !self.content_filter.rule.hide_unrated {
            let disallowed=labels.iter().filter(|s|!self.content_filter.rule.allows(Some(s))).map(|s|format!("'age:{}'",super::features::normalize(s))).collect::<Vec<_>>().join(",");
            if disallowed.is_empty() { return catalog::AVAILABLE.into(); }
            return format!("({} AND NOT EXISTS (SELECT 1 FROM recommendation_features af WHERE af.item_ref=t.item_ref AND af.feature IN ({disallowed})))",catalog::AVAILABLE);
        }
        format!("({} AND EXISTS (SELECT 1 FROM recommendation_features af WHERE af.item_ref=t.item_ref AND af.feature IN ({allowed})) AND NOT EXISTS (SELECT 1 FROM recommendation_features af WHERE af.item_ref=t.item_ref AND af.feature LIKE 'age:%' AND af.feature NOT IN ({allowed})))",catalog::AVAILABLE)
    }
    pub fn maintain(&self) -> Result<Value> {
        let titles = self.index_library_batch(128)?;
        let events = self.process_event_batch(512)?;
        let expired = self.expire_impressions()?;
        self.prune()?;
        Ok(
            json!({"indexedTitles":titles,"processedEvents":events,"expiredImpressions":expired,"modelVersion":MODEL_VERSION}),
        )
    }
    pub fn record_interactions(
        &self,
        user: &str,
        session: &str,
        events: Vec<BehaviorEvent>,
    ) -> Result<usize> {
        ensure!(
            events.len() <= 50,
            "at most 50 interaction events per batch"
        );
        let now = TimestampMs::now().0;
        let recent=self.store.read("SELECT COUNT(*) AS n FROM recommendation_events WHERE user_id={} AND occurred_at_ms >= {}",vec![text(user),number(now.saturating_sub(60_000))])?.remove(0).i64("n")?;
        ensure!(
            recent + (events.len() as i64) <= 600,
            "interaction rate limit exceeded; retry later"
        );
        let mut checked = Vec::new();
        for mut event in events {
            ensure!(
                event.kind.is_client(),
                "playback and preference events must come from Volt's authoritative services"
            );
            ensure!(
                !event.event_id.is_empty() && event.event_id.len() <= 80,
                "invalid interaction id"
            );
            ensure!(
                event.query.as_ref().is_none_or(|s| s.len() <= 256)
                    && event.surface.as_ref().is_none_or(|s| s.len() <= 64)
                    && event.device.as_ref().is_none_or(|s| s.len() <= 40),
                "interaction text is too long"
            );
            ensure!(
                event.position.is_none_or(|p| p < 50),
                "invalid recommendation position"
            );
            if matches!(event.kind, EventKind::Impression | EventKind::Click) {
                let request_id = event
                    .request_id
                    .as_deref()
                    .ok_or_else(|| anyhow::anyhow!("recommendation request is required"))?;
                let rows=self.store.read("SELECT data_json FROM recommendation_requests WHERE user_id = {} AND request_id = {} AND created_at_ms >= {}",vec![text(user),text(request_id),number(now.saturating_sub(2*60*60*1000))])?;
                let page: RecommendationPage = rows
                    .first()
                    .map(super::store::decode)
                    .transpose()?
                    .ok_or_else(|| anyhow::anyhow!("recommendation request has expired"))?;
                let item = page
                    .items
                    .get(event.position.unwrap_or(u32::MAX) as usize)
                    .ok_or_else(|| anyhow::anyhow!("recommendation position was not issued"))?;
                ensure!(
                    event.item_ref.as_deref() == Some(&item.item_ref),
                    "recommendation item does not match issued position"
                );
                event.surface = Some(
                    serde_json::to_value(page.surface)?
                        .as_str()
                        .unwrap_or_default()
                        .to_string(),
                );
            }
            event.context_session_id = Some(session.into());
            event.user_id = user.into();
            event.session_id = session.into();
            event.occurred_at_ms = now;
            event.position_ms = 0;
            event.runtime_ms = None;
            event.rating = None;
            checked.push(event);
        }
        let committed:Vec<EventEnvelope>=self.store.transaction("record_recommendation_interactions",move|tx| {
            let checked=checked.clone(); Box::pin(async move {
                let mut result=Vec::new();
                for event in checked {
                    let inserted=tx.execute("INSERT INTO recommendation_events(user_id,event_id,occurred_at_ms,data_json,processed) VALUES ({},{},{},{},0) ON CONFLICT(user_id,event_id) DO NOTHING",&[text(&event.user_id),text(&event.event_id),number(event.occurred_at_ms),sql_json(&event)?]).await?;
                    if inserted>0 { result.push(insert_event_log_row_tx(tx,INTERACTION_TOPIC.into(),None,serde_json::to_value(&event)?).await?); }
                }
                Ok(result)
            })
        })?;
        let count = committed.len();
        for event in committed {
            self.events.publish_committed(event)?;
        }
        Ok(count)
    }
    pub fn register_model(&self, model: RankingModel) -> Result<()> {
        model.validate()?;
        ensure!(
            model.version != MODEL_VERSION,
            "the baseline model is immutable"
        );
        let committed=self.store.transaction("register_recommendation_model",move|tx| { let model=model.clone(); Box::pin(async move {
            tx.execute("INSERT INTO recommendation_models(version,data_json,created_at_ms) VALUES ({},{},{})",&[text(&model.version),sql_json(&model)?,number(TimestampMs::now().0)]).await?;
            insert_event_log_row_tx(tx,"recommendations.model_registered".into(),None,json!({"version":model.version})).await
        })})?;
        self.events.publish_committed(committed)?;
        Ok(())
    }
    pub fn activate_model(&self,version:&str)->Result<()> {
        let model=self.store.model(Some(version))?;
        let committed=self.store.transaction("activate_recommendation_model",move|tx| {let version=model.version.clone();Box::pin(async move {
            tx.execute("INSERT INTO recommendation_state(state_key,value_json) VALUES ('active_model',{}) ON CONFLICT(state_key) DO UPDATE SET value_json=excluded.value_json",&[sql_json(&version)?]).await?;
            insert_event_log_row_tx(tx,"recommendations.model_activated".into(),None,json!({"version":version})).await
        })})?;
        self.events.publish_committed(committed)?;Ok(())
    }
    fn prune(&self) -> Result<()> {
        let now = TimestampMs::now().0;
        let last=self.store.read("SELECT value_json AS data_json FROM recommendation_state WHERE state_key = 'last_prune'",vec![])?.first().map(super::store::decode::<u64>).transpose()?.unwrap_or(0);
        if now.saturating_sub(last) < 60 * 60 * 1000 {
            return Ok(());
        }
        self.store.transaction("prune_recommendations",move|tx| Box::pin(async move {
            for (table,column,cutoff) in [("recommendation_events","occurred_at_ms",now.saturating_sub(90*DAY)),("recommendation_watch","updated_at_ms",now.saturating_sub(90*DAY)),("recommendation_requests","created_at_ms",now.saturating_sub(2*60*60*1000)),("recommendation_outcomes","shown_at_ms",now.saturating_sub(90*DAY)),("recommendation_metrics","day_number",now/DAY-730.min(now/DAY))] {
                tx.execute(&format!("DELETE FROM {table} WHERE {column} < {{}}"),&[number(cutoff)]).await?;
            }
            // Windowed caps cover every user in one operation, without loading their history.
            for (table,key,time,cap) in [("recommendation_events","event_id","occurred_at_ms",20000),("recommendation_watch","session_id","updated_at_ms",5000),("recommendation_requests","request_id","created_at_ms",100),("recommendation_history","item_ref","last_at_ms",5000)] {
                tx.execute(&format!("DELETE FROM {table} WHERE (user_id,{key}) IN (SELECT user_id,{key} FROM (SELECT user_id,{key},ROW_NUMBER() OVER (PARTITION BY user_id ORDER BY {time} DESC,{key}) AS rn FROM {table}) ranked WHERE rn > {cap})"),&[]).await?;
            }
            tx.execute("DELETE FROM recommendation_outcomes WHERE (user_id,request_id,item_ref) IN (SELECT user_id,request_id,item_ref FROM (SELECT user_id,request_id,item_ref,ROW_NUMBER() OVER (PARTITION BY user_id ORDER BY shown_at_ms DESC,request_id,item_ref) AS rn FROM recommendation_outcomes) ranked WHERE rn > 25000)",&[]).await?;
            tx.execute("INSERT INTO recommendation_state(state_key,value_json) VALUES ('last_prune',{}) ON CONFLICT(state_key) DO UPDATE SET value_json=excluded.value_json",&[text(now)]).await?;
            Ok(())
        }))
    }
}
