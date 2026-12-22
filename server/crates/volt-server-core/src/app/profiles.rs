use super::*;
use crate::identity::profile::{AgeGroup, PinChange, ProfileSettings, ViewingRule};

impl App {
    pub(crate) fn content_filter_for_actor(
        &self,
        actor: &ActorContext,
    ) -> Result<crate::library::content_filter::ContentFilter> {
        Ok(crate::library::content_filter::ContentFilter::new(
            self.account_age_group(actor)?,
            &self.config,
        ))
    }
    pub(crate) fn library_for_actor(
        &self,
        actor: &ActorContext,
    ) -> Result<DefaultLibraryService<StoreLibraryRepository>> {
        Ok(self
            .library
            .clone()
            .with_content_filter(self.content_filter_for_actor(actor)?))
    }
    pub(crate) fn player_for_actor(
        &self,
        actor: &ActorContext,
    ) -> Result<PlayerService<StoreLibraryRepository>> {
        Ok(self
            .player
            .with_content_filter(self.content_filter_for_actor(actor)?))
    }
    /// Whether `actor`'s viewing rule allows the title behind `item_ref`
    /// (`movie:<id>`, `series:<id>` or `episode:<id>`). Unknown titles are hidden.
    pub fn item_allowed_for_actor(&self, actor: &ActorContext, item_ref: &str) -> bool {
        self.ensure_item_age(actor, item_ref).is_ok()
    }
    pub(crate) fn ensure_item_age(&self, actor: &ActorContext, item_ref: &str) -> Result<()> {
        self.ensure_item_age_for_group(self.account_age_group(actor)?, item_ref)
    }
    fn ensure_item_age_for_group(&self, age: ViewingRule, item_ref: &str) -> Result<()> {
        if age.unrestricted() {
            return Ok(());
        }
        let item = PersonalizedItemRef::parse(item_ref)
            .ok_or_else(|| anyhow!("Invalid item reference."))?;
        let repo = self.library.repository();
        let poster = match item.kind {
            PersonalizedItemKind::Movie => repo
                .get_movie(item.item_id.parse()?)?
                .and_then(|m| m.poster_url),
            PersonalizedItemKind::Series => repo
                .get_series(item.item_id.parse()?)?
                .and_then(|m| m.poster_url),
            PersonalizedItemKind::Episode => {
                let episode = repo
                    .get_episode(item.item_id.parse()?)?
                    .ok_or_else(|| anyhow!("Title not found."))?;
                repo.get_series(episode.series_id)?
                    .and_then(|m| m.poster_url)
            }
        };
        if !crate::library::content_filter::ContentFilter::new(age, &self.config)
            .allows(poster.as_deref())
        {
            return Err(crate::identity::profile::ProfileError::ContentRestricted.into());
        }
        Ok(())
    }
    pub(crate) fn ensure_media_age(&self, actor: &ActorContext, media_id: &str) -> Result<()> {
        if self.account_age_group(actor)?.unrestricted() {
            return Ok(());
        }
        let item = self.playback.resolve_item(media_id)?;
        self.ensure_item_age(
            actor,
            &format!("{}:{}", item.item_kind.as_str(), item.item_id),
        )
    }
    pub(crate) fn ensure_catalog_id_age(&self, actor: &ActorContext, id: &str) -> Result<()> {
        if self.account_age_group(actor)?.unrestricted() {
            return Ok(());
        }
        if PersonalizedItemRef::parse(id).is_some() {
            return self.ensure_item_age(actor, id);
        }
        let repository = self.library.repository();
        let item_ref = if repository.get_movie(id.parse()?)?.is_some() {
            format!("movie:{id}")
        } else if repository.get_series(id.parse()?)?.is_some() {
            format!("series:{id}")
        } else if let Some(season) = repository.get_season(id.parse()?)? {
            format!("series:{}", season.series_id)
        } else {
            format!("episode:{id}")
        };
        self.ensure_item_age(actor, &item_ref)
    }
    /// Refuses titles that `actor` cannot open, so that nobody can save the id of a
    /// title in a library that is hidden from them, or above their age rating.
    pub(crate) fn ensure_titles_visible(&self, actor: &ActorContext, ids: &[String]) -> Result<()> {
        let repository = self.library.repository();
        for id in ids {
            let id = id.trim();
            let id = id.split_once(':').map_or(id, |(_, id)| id);
            // Other things can be saved too, such as songs. Those are not titles.
            let (Ok(movie), Ok(series), Ok(season), Ok(episode)) =
                (id.parse(), id.parse(), id.parse(), id.parse())
            else {
                continue;
            };
            let library_id = if let Some(movie) = repository.get_movie(movie)? {
                Some(movie.library_root_id)
            } else {
                let series_id = if let Some(episode) = repository.get_episode(episode)? {
                    episode.series_id
                } else if let Some(season) = repository.get_season(season)? {
                    season.series_id
                } else {
                    series
                };
                repository
                    .get_series(series_id)?
                    .map(|series| series.library_root_id)
            };
            let Some(library_id) = library_id else {
                continue;
            };
            if self.authz.can_browse_library(actor, library_id).is_err()
                || self.ensure_catalog_id_age(actor, id).is_err()
            {
                bail!("title not found");
            }
        }
        Ok(())
    }
    pub(crate) fn ensure_source_age(
        &self,
        actor: &ActorContext,
        id: volt_model::identity::ids::MediaSourceId,
    ) -> Result<()> {
        if self.account_age_group(actor)?.unrestricted() {
            return Ok(());
        }
        let source = self
            .library
            .repository()
            .get_media_source(id)?
            .ok_or_else(|| anyhow!("Media source not found."))?;
        let kind = source
            .owner_kind
            .ok_or(crate::identity::profile::ProfileError::ContentRestricted)?;
        let owner = source
            .owner_id
            .ok_or(crate::identity::profile::ProfileError::ContentRestricted)?;
        self.ensure_item_age(actor, &format!("{}:{}", kind.as_str(), owner))
    }
    pub(crate) fn ensure_lease_profile(
        &self,
        lease: &volt_model::identity::ids::StreamLeaseId,
        request_is_remote: bool,
    ) -> Result<()> {
        let session = self
            .playback
            .profile_session_for_lease(lease)?
            .ok_or_else(|| anyhow!("Playback session not found."))?;
        // Re-check the account's current policy on every lease read, so turning off
        // playback, remote access or a library grant stops streams already running.
        let actor = self
            .identity
            .actor_for_active_session(session.auth_session_id, request_is_remote)?;
        self.authz
            .can_start_playback(&actor)
            .map_err(|e| anyhow!(e.to_string()))?;
        let source = self
            .library
            .repository()
            .get_media_source(session.media_source_id)?
            .ok_or_else(|| anyhow!("Media source not found."))?;
        self.authz
            .can_play_library(&actor, source.library_root_id)
            .map_err(|e| anyhow!(e.to_string()))?;
        self.identity.ensure_profile_unlocked(session.user_id, session.device_id)?;
        self.ensure_item_age_for_group(
            self.identity.profile_settings(session.user_id)?.rule,
            &format!("{}:{}", session.item_kind.as_str(), session.item_id),
        )
    }
    pub fn account_profile_settings(
        &self,
        actor: &ActorContext,
        user_id: UserId,
    ) -> Result<ProfileSettings> {
        if actor.user_id() != Some(user_id) {
            self.authz
                .can_read_users(actor)
                .map_err(|e| anyhow!(e.to_string()))?;
        }
        self.identity.profile_settings(user_id)
    }

    pub fn set_account_profile_with_action(
        &self,
        action: &ActionContext,
        actor: &ActorContext,
        user_id: UserId,
        age: AgeGroup,
        pin: PinChange,
    ) -> Result<ProfileSettings> {
        self.set_account_viewing_with_action(action, actor, user_id, age, pin, None)
    }

    pub fn set_account_viewing_with_action(
        &self, action: &ActionContext, actor: &ActorContext, user_id: UserId,
        age: AgeGroup, pin: PinChange, rule: Option<ViewingRule>,
    ) -> Result<ProfileSettings> {
        self.account_age_group(actor)?;
        self.authz
            .can_manage_users(actor)
            .map_err(|e| anyhow!(e.to_string()))?;
        if !actor.is_admin() {
            bail!("Only a server administrator can change account PINs and age groups.");
        }
        let user = self
            .identity
            .find_user(user_id)?
            .ok_or_else(|| anyhow!("Account not found."))?;
        if user.profile.role == volt_model::identity::access::Role::Admin && (age != AgeGroup::Adult || rule.is_some_and(|rule| !rule.unrestricted()))
        {
            bail!(
                "Admin accounts must use the Adult age group. Use a regular account for restricted viewing."
            );
        }
        if self.identity.owner_user_id()? == Some(user_id)
            && actor.user_id() != Some(user_id)
            && !actor.is_system
        {
            bail!("Only the owner can change their account PIN.");
        }
        self.save_account_profile(action, actor, user_id, age, pin, rule)
    }

    pub(super) fn save_account_profile(
        &self,
        action: &ActionContext,
        actor: &ActorContext,
        user_id: UserId,
        age: AgeGroup,
        pin: PinChange,
        rule: Option<ViewingRule>,
    ) -> Result<ProfileSettings> {
        let pin_changed = !matches!(pin, PinChange::Keep);
        let settings = self.identity.set_profile_settings(user_id, age, pin, rule)?;
        // Changing a PIN locks the account everywhere. The device it was changed on just
        // proved who is using it, so it stays unlocked instead of dropping them out.
        if pin_changed
            && actor.user_id() == Some(user_id)
            && let Some(device_id) = actor.device_id()
        {
            self.identity.unlock_profile(user_id, device_id)?;
        }
        let event=self.audit.record_event(action,"identity.profile_settings_updated",&serde_json::json!({"userId":user_id,"ageGroup":age,"pinEnabled":settings.pin_enabled}),AuditInsertRow {
            category:AuditCategory::Identity,action:"set_account_profile".into(),outcome:AuditOutcome::Succeeded,origin:action.origin,actor:AuditActorRef::from_actor(actor),resource:Some(AuditResourceRef{kind:"user".into(),id:user_id.to_string()}),target:None,
            summary_json:serde_json::json!({"age_group":age.as_str(),"pin_enabled":settings.pin_enabled,"pin_changed":pin_changed,"maximum_uk_age":settings.rule.maximum,"hide_unrated":settings.rule.hide_unrated}),
        })?;
        self.event_bus.publish_committed(event)?;
        Ok(settings)
    }

    pub fn lock_account_profile(&self, actor: &ActorContext) -> Result<bool> {
        self.authz
            .ensure_authenticated(actor)
            .map_err(|e| anyhow!(e.to_string()))?;
        self.identity.lock_profile(
            actor.user_id().unwrap(),
            actor
                .device_id()
                .ok_or_else(|| anyhow!("Device session required."))?,
        )?;
        Ok(true)
    }

    pub(crate) fn account_age_group(&self, actor: &ActorContext) -> Result<ViewingRule> {
        if actor.is_system {
            return Ok(ViewingRule::default());
        }
        // WebSocket contexts may outlive an account lock; recheck the server-side unlock.
        if let (Some(user), Some(device)) = (actor.user_id(), actor.device_id()) {
            self.identity.ensure_profile_unlocked(user, device)?;
        }
        actor
            .user_id()
            .map(|id| self.identity.profile_settings(id).map(|s| s.rule))
            .unwrap_or_else(|| Ok(ViewingRule::default()))
    }
}
