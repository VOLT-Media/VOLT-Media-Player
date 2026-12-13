use super::*;
use crate::recommendations::model::{
    BehaviorEvent, RankingModel, RecommendationInput, RecommendationPage,
};

impl App {
    fn recommendation_scope(&self, actor: &ActorContext) -> Result<(String, Vec<String>)> {
        self.authz.ensure_authenticated(actor).map_err(|error|anyhow!(error.to_string()))?;
        let user = actor
            .user_id()
            .ok_or_else(|| anyhow!("authenticated user required for recommendations"))?;
        let libraries = self
            .library_roots(actor)?
            .into_iter()
            .filter(|r| r.enabled)
            .map(|r| r.id.to_string())
            .collect();
        Ok((user.to_string(), libraries))
    }
    /// Movies, Shows and Anime browse only film and TV libraries: YouTube downloads, home videos,
    /// music and games are stored as titles too but have their own pages.
    fn discovery_scope(&self, actor: &ActorContext, kind: crate::recommendations::home::DiscoveryKind) -> Result<(String, Vec<String>)> {
        let (user, libraries) = self.recommendation_scope(actor)?;
        if matches!(kind, crate::recommendations::home::DiscoveryKind::All) {
            return Ok((user, libraries));
        }
        let separate: std::collections::HashSet<String> = self
            .library_roots(actor)?
            .into_iter()
            .filter(|r| matches!(r.collection_type.as_deref().map(str::to_ascii_lowercase).as_deref(), Some("youtube" | "homevideos" | "music" | "games" | "books")))
            .map(|r| r.id.to_string())
            .collect();
        Ok((user, libraries.into_iter().filter(|id| !separate.contains(id)).collect()))
    }
    pub fn discovery_categories(&self, actor: &ActorContext, kind: crate::recommendations::home::DiscoveryKind) -> Result<Vec<crate::recommendations::categories::DiscoveryCategory>> {
        let (user, libraries) = self.discovery_scope(actor, kind)?;
        self.recommendations.clone().with_content_filter(self.content_filter_for_actor(actor)?).discovery_categories(&user, &libraries, kind)
    }
    pub fn discovery_category(&self, actor: &ActorContext, kind: crate::recommendations::home::DiscoveryKind, category_id: &str) -> Result<RecommendationPage> {
        let (user, libraries) = self.discovery_scope(actor, kind)?;
        self.recommendations.clone().with_content_filter(self.content_filter_for_actor(actor)?).discovery_category(&user, &libraries, kind, category_id, RecommendationInput {
            session_id: actor.session_id().map(|id| id.to_string()), device: actor.device_id().map(|id| id.to_string()), ..Default::default()
        })
    }
    pub fn discovery_navigation(&self, actor: &ActorContext) -> Result<crate::recommendations::home::DiscoveryNavigation> {
        let (_, libraries) = self.discovery_scope(actor, crate::recommendations::home::DiscoveryKind::Movies)?;
        self.recommendations.clone().with_content_filter(self.content_filter_for_actor(actor)?).discovery_navigation(&libraries)
    }
    pub fn discovery_catalog(&self, actor: &ActorContext, kind: crate::recommendations::home::DiscoveryKind, offset: u64) -> Result<serde_json::Value> {
        let (user,libraries)=self.discovery_scope(actor, kind)?;
        self.recommendations.clone().with_content_filter(self.content_filter_for_actor(actor)?).discovery_catalog(&user,&libraries,kind,offset)
    }
    pub fn discovery_home(&self, actor: &ActorContext, kind: crate::recommendations::home::DiscoveryKind) -> Result<crate::recommendations::home::DiscoveryHome> {
        let (user, libraries) = self.discovery_scope(actor, kind)?;
        self.recommendations.clone().with_content_filter(self.content_filter_for_actor(actor)?).discovery_home(&user, &libraries, kind, RecommendationInput {
            session_id: actor.session_id().map(|id|id.to_string()),
            device: actor.device_id().map(|id|id.to_string()), ..Default::default()
        })
    }
    pub fn recommendations(
        &self,
        actor: &ActorContext,
        mut input: RecommendationInput,
    ) -> Result<RecommendationPage> {
        let (user, libraries) = if matches!(input.surface, crate::recommendations::model::Surface::Movies | crate::recommendations::model::Surface::Shows) {
            self.discovery_scope(actor, crate::recommendations::home::DiscoveryKind::Movies)?
        } else {
            self.recommendation_scope(actor)?
        };
        if let Some(anchor) = &input.anchor_ref {
            self.authorized_personalized_item(actor, anchor)?;
        }
        input.session_id = actor.session_id().map(|s| s.to_string());
        input.device = actor.device_id().map(|id|id.to_string());
        self.recommendations.clone().with_content_filter(self.content_filter_for_actor(actor)?).recommend(&user, &libraries, input)
    }
    pub fn record_recommendation_interactions(
        &self,
        actor: &ActorContext,
        mut events: Vec<BehaviorEvent>,
    ) -> Result<usize> {
        let (user, _) = self.recommendation_scope(actor)?;
        for event in &mut events {
            event.device = actor.device_id().map(|id|id.to_string());
            if let Some(item) = &event.item_ref {
                self.authorized_personalized_item(actor, item)?;
            }
        }
        self.recommendations.clone().with_content_filter(self.content_filter_for_actor(actor)?).record_interactions(
            &user,
            &actor
                .session_id()
                .map(|s| s.to_string())
                .unwrap_or_default(),
            events,
        )
    }
    pub fn recommendation_diagnostics(&self, actor: &ActorContext) -> Result<serde_json::Value> {
        let (user, libraries) = self.recommendation_scope(actor)?;
        self.recommendations.clone().with_content_filter(self.content_filter_for_actor(actor)?).diagnostics(&user, &libraries)
    }
    pub fn compare_recommendation_models(
        &self,
        actor: &ActorContext,
        left: &str,
        right: &str,
    ) -> Result<serde_json::Value> {
        let (user, libraries) = self.recommendation_scope(actor)?;
        self.recommendations.clone().with_content_filter(self.content_filter_for_actor(actor)?).compare(&user, &libraries, left, right)
    }
    pub fn register_recommendation_model(
        &self,
        actor: &ActorContext,
        model: RankingModel,
    ) -> Result<bool> {
        self.authz
            .can_manage_library_roots(actor)
            .map_err(|e| anyhow!(e.to_string()))?;
        self.recommendations.clone().with_content_filter(self.content_filter_for_actor(actor)?).register_model(model)?;
        Ok(true)
    }
    pub fn evaluate_recommendations(
        &self,
        actor: &ActorContext,
        cutoff: u64,
        versions: Vec<String>,
    ) -> Result<serde_json::Value> {
        let (user, libraries) = self.recommendation_scope(actor)?;
        self.recommendations.clone().with_content_filter(self.content_filter_for_actor(actor)?)
            .evaluate_history(&user, &libraries, cutoff, versions)
    }
    pub fn activate_recommendation_model(&self,actor:&ActorContext,version:&str)->Result<bool> {
        self.authz.can_manage_library_roots(actor).map_err(|e|anyhow!(e.to_string()))?;
        self.recommendations.clone().with_content_filter(self.content_filter_for_actor(actor)?).activate_model(version)?;Ok(true)
    }
    pub fn recommendation_target(
        &self,
        actor: &ActorContext,
        item_ref: &str,
    ) -> Result<serde_json::Value> {
        let item = self.authorized_personalized_item(actor, item_ref)?;
        let root = match item.kind {
            PersonalizedItemKind::Movie => self
                .library
                .repository()
                .get_movie(item.item_id.parse()?)?
                .map(|m| m.library_root_id),
            PersonalizedItemKind::Series => self
                .library
                .repository()
                .get_series(item.item_id.parse()?)?
                .map(|s| s.library_root_id),
            _ => None,
        }
        .ok_or_else(|| anyhow!("recommendation title not found"))?;
        let libraries = self.player_libraries(actor)?;
        let library = libraries
            .iter()
            .find(|l| l.id == root)
            .ok_or_else(|| anyhow!("library not accessible"))?;
        let slugs = crate::player::service::title_slug_map(
            &self.library.repository().list_movies(&[root])?,
            &self.library.repository().list_series(&[root])?,
        );
        let slug = slugs
            .get(item_ref)
            .ok_or_else(|| anyhow!("title route not found"))?;
        Ok(json!({"librarySlug":library.slug,"titleSlug":slug}))
    }
}
