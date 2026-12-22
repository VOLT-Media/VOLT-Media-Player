use super::*;
use crate::live_tv::{self, Program, SECTION, Settings, Source};
use anyhow::Context;
use serde_json::{Value, json};
use std::sync::{Mutex, OnceLock};
static EDIT: OnceLock<Mutex<()>> = OnceLock::new();
pub(crate) fn edit_lock() -> std::sync::MutexGuard<'static, ()> {
    EDIT.get_or_init(Default::default).lock().unwrap()
}
impl App {
    pub fn configure_live_tv_dvr(
        &self,
        actor: &ActorContext,
        directory: String,
        pre: i32,
        post: i32,
        retention: i32,
    ) -> Result<Value> {
        self.ensure_live_admin(actor)?;
        let prefs = live_tv::dvr::DvrSettings::validated(directory, pre, post, retention)?;
        let _guard = edit_lock();
        let mut settings = self.live_settings()?;
        settings.dvr = prefs;
        self.configuration
            .save_override(SECTION, serde_json::to_value(settings)?)?;
        self.live_tv_settings(actor)
    }
    pub fn live_tv_recordings(&self, actor: &ActorContext) -> Result<Value> {
        anyhow::ensure!(
            self.live_access(actor)?,
            "Live TV playback access is required"
        );
        let owner = actor
            .user_id()
            .context("Sign in to view recordings")?
            .to_string();
        live_tv::dvr::list(
            &self.configuration,
            &owner,
            self.ensure_live_admin(actor).is_ok(),
        )
    }
    pub fn cancel_live_tv_recording(&self, actor: &ActorContext, id: &str) -> Result<Value> {
        anyhow::ensure!(
            self.live_access(actor)?,
            "Live TV playback access is required"
        );
        let owner = actor
            .user_id()
            .context("Sign in to cancel recordings")?
            .to_string();
        live_tv::dvr::cancel(
            &self.configuration,
            &owner,
            self.ensure_live_admin(actor).is_ok(),
            id,
        )
    }
    pub fn delete_live_tv_recording(&self, actor: &ActorContext, id: &str) -> Result<bool> {
        anyhow::ensure!(
            self.live_access(actor)?,
            "Live TV playback access is required"
        );
        let owner = actor
            .user_id()
            .context("Sign in to delete recordings")?
            .to_string();
        live_tv::dvr::delete(
            &self.configuration,
            &owner,
            self.ensure_live_admin(actor).is_ok(),
            id,
        )?;
        Ok(true)
    }
    pub fn schedule_live_tv_recording(
        &self,
        actor: &ActorContext,
        channel: &str,
        start: i64,
    ) -> Result<Value> {
        anyhow::ensure!(
            self.live_access(actor)?,
            "Live TV playback access is required"
        );
        self.authz
            .can_start_playback(actor)
            .map_err(|e| anyhow!(e.to_string()))?;
        let owner = actor
            .user_id()
            .context("Sign in to schedule recordings")?
            .to_string();
        live_tv::dvr::schedule(&self.configuration, &owner, channel, start)
    }
    fn live_settings(&self) -> Result<Settings> {
        Ok(self
            .configuration
            .override_value(SECTION)?
            .map(serde_json::from_value)
            .transpose()?
            .unwrap_or_default())
    }
    fn ensure_live_admin(&self, actor: &ActorContext) -> Result<()> {
        self.authz
            .can_manage_configuration(actor)
            .map_err(|e| anyhow!(e.to_string()))?;
        self.account_age_group(actor)?;
        Ok(())
    }
    fn live_access(&self, actor: &ActorContext) -> Result<bool> {
        self.authz
            .ensure_authenticated(actor)
            .map_err(|e| anyhow!(e.to_string()))?;
        Ok(self.account_age_group(actor)?.allows(None)
            && actor.playback_allowed
            && (!actor.request_is_remote || actor.remote_access_allowed))
    }
    pub fn live_tv_settings(&self, actor: &ActorContext) -> Result<Value> {
        self.ensure_live_admin(actor)?;
        let settings = self.live_settings()?;
        let mut value = serde_json::to_value(&settings)?;
        for (index, s) in settings.sources.iter().enumerate() {
            value["sources"][index]["channelCount"] =
                json!(live_tv::channels(&self.configuration, &s.id)?.len());
        }
        Ok(value)
    }
    pub fn configure_live_tv(
        &self,
        actor: &ActorContext,
        enabled: bool,
        provider: String,
    ) -> Result<Value> {
        self.ensure_live_admin(actor)?;
        if !provider.is_empty() && live_tv::official_provider(&provider).is_none() {
            bail!("Choose a supported free TV service");
        }
        let _lock = EDIT.get_or_init(Default::default).lock().unwrap();
        let mut settings = self.live_settings()?;
        settings.enabled = enabled;
        settings.free_provider = provider;
        self.configuration
            .save_override(SECTION, serde_json::to_value(settings)?)?;
        if !enabled {
            live_tv::stream::stop_root(&self.config.database_path);
            live_tv::kodi_host::stop(&self.config.database_path);
        }
        self.live_tv_settings(actor)
    }
    pub fn add_live_tv_source(
        &self,
        actor: &ActorContext,
        name: String,
        kind: String,
        url: String,
        guide_url: Option<String>,
        device_guide: bool,
        simultaneous: i32,
    ) -> Result<Value> {
        self.ensure_live_admin(actor)?;
        // Tuner hardware reports its own number; channel lists cannot.
        if !(1..=16).contains(&simultaneous) {
            bail!("Choose between 1 and 16 streams at the same time");
        }
        if !self.live_settings()?.enabled {
            bail!("Enable Live TV before adding a tuner");
        }
        if !matches!(kind.as_str(), "hdhomerun" | "m3u" | "kodi") {
            bail!("Choose a supported source type");
        }
        if name.trim().is_empty() || name.len() > 100 {
            bail!("Give the tuner a name of up to 100 characters");
        }
        let address = if kind == "kodi" {
            live_tv::kodi_host::address(&self.config)?;
            "volt://local-plugins".to_owned()
        } else {
            let normalized = if kind == "hdhomerun" && !url.contains("://") {
                format!("http://{}", url.trim())
            } else {
                url.trim().to_owned()
            };
            let (parsed, _) = live_tv::network::endpoint(&normalized)?;
            if kind == "hdhomerun" && (parsed.path() != "/" || parsed.query().is_some()) {
                bail!("Enter the tuner's base address, without a channel path");
            }
            parsed.to_string()
        };
        let guide_url = guide_url.filter(|v| kind != "kodi" && !v.trim().is_empty());
        if let Some(guide) = &guide_url {
            live_tv::network::endpoint(guide)?;
        }
        let source = Source {
            id: uuid::Uuid::now_v7().to_string(),
            name: name.trim().into(),
            url: address,
            guide_url,
            device_guide,
            tuner_count: if kind == "m3u" { simultaneous as usize } else { 1 },
            kind,
            channels: vec![],
            programs: vec![],
            refreshed_at: 0,
            guide_checked_at: 0,
            guide_message: None,
        };
        let source = live_tv::network::refresh(&source)?;
        let _lock = EDIT.get_or_init(Default::default).lock().unwrap();
        let mut settings = self.live_settings()?;
        if !settings.enabled {
            bail!("Live TV was turned off while connecting");
        }
        if settings.sources.len() >= 8 {
            bail!("You can add up to eight tuner sources");
        }
        if settings.sources.iter().any(|s| s.url == source.url) {
            bail!("This tuner has already been added");
        }
        live_tv::save_cache(&self.configuration, &source)?;
        settings.sources.push(source);
        self.configuration
            .save_override(SECTION, serde_json::to_value(settings)?)?;
        self.live_tv_settings(actor)
    }
    pub fn remove_live_tv_source(&self, actor: &ActorContext, id: &str) -> Result<Value> {
        self.ensure_live_admin(actor)?;
        let _lock = EDIT.get_or_init(Default::default).lock().unwrap();
        let mut settings = self.live_settings()?;
        if settings
            .sources
            .iter()
            .any(|s| s.id == id && s.kind == "kodi")
        {
            live_tv::kodi_host::stop(&self.config.database_path);
        }
        settings.sources.retain(|s| s.id != id);
        self.configuration
            .save_override(SECTION, serde_json::to_value(settings)?)?;
        self.configuration
            .save_override(&format!("{SECTION}-channels-{id}"), json!([]))?;
        self.configuration
            .save_override(&format!("{SECTION}-guide-{id}"), json!([]))?;
        live_tv::stream::stop_source(&self.config.database_path, id);
        // Revalidation prevents removed channels from issuing any more segments.
        self.live_tv_settings(actor)
    }
    pub fn refresh_live_tv(&self, actor: &ActorContext) -> Result<Value> {
        self.ensure_live_admin(actor)?;
        let settings = self.live_settings()?;
        if !settings.enabled {
            bail!("Live TV is disabled");
        }
        for source in settings.sources {
            let refreshed = live_tv::network::refresh(&source)?;
            let _lock = EDIT.get_or_init(Default::default).lock().unwrap();
            let mut current = self.live_settings()?;
            if !current.enabled {
                break;
            }
            if let Some(entry) = current
                .sources
                .iter_mut()
                .find(|s| s.id == source.id && s.url == source.url)
            {
                *entry = refreshed.clone();
                live_tv::save_cache(&self.configuration, &refreshed)?;
                self.configuration
                    .save_override(SECTION, serde_json::to_value(current)?)?;
            }
        }
        self.live_tv_settings(actor)
    }
    pub fn live_tv_guide(&self, actor: &ActorContext, with_programs: bool) -> Result<Value> {
        let allowed = self.live_access(actor)?;
        let settings = self.live_settings()?;
        let kodi_sources: Vec<_> = settings
            .sources
            .iter()
            .filter(|s| s.kind == "kodi")
            .map(|s| json!({"id":s.id,"name":s.name}))
            .collect();
        if !allowed {
            return Ok(json!({"enabled":false,"channels":[],"provider":null}));
        }
        if !settings.enabled {
            // Hosted add-ons appear on the home screen without the TV guide.
            return Ok(
                json!({"enabled":false,"channels":[],"provider":null,"kodiSources":kodi_sources}),
            );
        }
        let mut channels = Vec::new();
        let now = chrono::Utc::now().timestamp_millis();
        if with_programs {
            let guide_end = now + chrono::Duration::days(3).num_milliseconds();
            for s in &settings.sources {
                let entries = live_tv::channels(&self.configuration, &s.id)?;
                let programs: Vec<Program> = self
                    .configuration
                    .override_value(&format!("{SECTION}-guide-{}", s.id))?
                    .map(serde_json::from_value)
                    .transpose()?
                    .unwrap_or_default();
                let mut by_channel = std::collections::HashMap::<&str, Vec<&Program>>::new();
                for p in &programs {
                    if p.ends_at > now && p.starts_at < guide_end {
                        by_channel.entry(&p.channel_id).or_default().push(p);
                    }
                }
                for c in entries {
                    let schedule = by_channel.get(c.id.as_str()).cloned().unwrap_or_default();
                    channels.push(json!({"id":c.id,"name":c.name,"number":c.number,"group":c.group,"sourceName":s.name,"programs":schedule}));
                }
            }
        }
        channels.sort_by(|a, b| {
            let number = |v: &Value| {
                v["number"]
                    .as_str()
                    .and_then(|n| n.parse::<f64>().ok())
                    .unwrap_or(f64::MAX)
            };
            number(a)
                .total_cmp(&number(b))
                .then_with(|| a["name"].as_str().cmp(&b["name"].as_str()))
        });
        let provider = live_tv::official_provider(&settings.free_provider)
            .map(|(name, url)| json!({"name":name,"url":url}));
        Ok(
            json!({"enabled":true,"dvrSupported":true,"channels":channels,"provider":provider,"serverTime":now,"kodiSources":kodi_sources}),
        )
    }
    fn local_plugin_source(&self, source: &Source) -> Result<Source> {
        let mut local = source.clone();
        local.url = live_tv::kodi_host::address(&self.config)?;
        Ok(local)
    }
    pub fn kodi_menu(&self, actor: &ActorContext, source_id: &str, folder: &str) -> Result<Value> {
        let settings = self.live_settings()?;
        if !self.live_access(actor)? {
            bail!("Kodi browsing is unavailable for this profile");
        }
        let source = settings
            .sources
            .iter()
            .find(|s| s.kind == "kodi" && s.id == source_id)
            .ok_or_else(|| anyhow!("Kodi source unavailable"))?;
        Ok(serde_json::to_value(live_tv::network::kodi_menu(
            &self.local_plugin_source(source)?,
            folder,
        )?)?)
    }
    pub fn manage_kodi(
        &self,
        actor: &ActorContext,
        source_id: &str,
        action: &str,
        value: &str,
    ) -> Result<Value> {
        self.ensure_live_admin(actor)?;
        // Repository and add-on changes install code that the server executes.
        if action != "state" {
            self.authz
                .can_manage_plugins(actor)
                .map_err(|e| anyhow!(e.to_string()))?;
        }
        let settings = self.live_settings()?;
        let source = settings
            .sources
            .iter()
            .find(|s| s.kind == "kodi" && s.id == source_id)
            .ok_or_else(|| anyhow!("Kodi source unavailable"))?;
        live_tv::network::manage_kodi(&self.local_plugin_source(source)?, action, value)
    }
    pub fn refresh_live_tv_guide(&self, actor: &ActorContext, force: bool) -> Result<Value> {
        if self.live_access(actor)? {
            live_tv::refresh_due(
                &self.configuration,
                if force {
                    live_tv::RefreshMode::Manual
                } else {
                    live_tv::RefreshMode::Scheduled
                },
            )?;
        }
        self.live_tv_guide(actor, true)
    }
    pub fn start_live_tv(&self, actor: &ActorContext, id: &str) -> Result<Value> {
        if !self.live_access(actor)? {
            bail!("Live TV is available to adult profiles with playback access");
        }
        self.authz
            .can_start_playback(actor)
            .map_err(|e| anyhow!(e.to_string()))?;
        if !actor.transcoding_allowed {
            bail!("Your account needs video conversion access to watch Live TV");
        }
        if let Some(recording) = id.strip_prefix(live_tv::stream::RECORDING_PREFIX) {
            let owner = actor
                .user_id()
                .context("Sign in to view recordings")?
                .to_string();
            let (file, title) = live_tv::dvr::playable(
                &self.configuration,
                &owner,
                self.ensure_live_admin(actor).is_ok(),
                recording,
            )?;
            let stream = live_tv::stream::start_recording(&self.config, actor, id, file)?;
            return Ok(
                json!({"id":stream.id,"streamUrl":format!("/media/live-tv/{}/index.m3u8",stream.id),"channelName":title}),
            );
        }
        // Tuner lineups can change independently of programme-guide downloads.
        // Refresh stale addresses before opening a channel on every platform.
        if !id.starts_with("kodi:") {
            live_tv::refresh_due(&self.configuration, live_tv::RefreshMode::Playback)?;
        }
        let settings = self.live_settings()?;
        if !settings.enabled && !id.starts_with("kodi:") {
            bail!("Live TV is disabled");
        }
        for mut source in settings.sources {
            let channel = if source.kind == "kodi" {
                let Some(item) = id
                    .strip_prefix(&format!("kodi:{}:", source.id))
                    .filter(|v| live_tv::network::kodi_item_id(v))
                else {
                    continue;
                };
                source = self.local_plugin_source(&source)?;
                Some(live_tv::Channel {
                    id: id.to_owned(),
                    name: source.name.clone(),
                    guide_id: String::new(),
                    number: String::new(),
                    group: String::new(),
                    url: url::Url::parse(&source.url)?
                        .join(&format!("play/{item}"))?
                        .into(),
                })
            } else {
                live_tv::channels(&self.configuration, &source.id)?
                    .into_iter()
                    .find(|c| c.id == id)
            };
            if let Some(channel) = channel {
                let stream = live_tv::stream::start(&self.config, actor, &channel, &source)?;
                return Ok(
                    json!({"id":stream.id,"streamUrl":format!("/media/live-tv/{}/index.m3u8",stream.id),"channelName":channel.name}),
                );
            }
        }
        bail!(
            "This channel is no longer carried by your tuner. Refresh the guide and choose an available channel."
        )
    }
    pub fn stop_live_tv(&self, actor: &ActorContext, id: &str) -> Result<bool> {
        self.authz
            .ensure_authenticated(actor)
            .map_err(|e| anyhow!(e.to_string()))?;
        if let Some(s) = live_tv::stream::get(id) {
            if s.root != self.config.database_path || actor.session_id() != Some(s.session) {
                bail!("This is not your Live TV session");
            }
            live_tv::stream::stop(id);
        }
        Ok(true)
    }
    pub fn live_tv_file(&self, id: &str, file: &str, remote: bool) -> Result<std::path::PathBuf> {
        if !live_tv::stream::valid_file(file) {
            bail!("Invalid Live TV file");
        }
        let stream = live_tv::stream::get(id).ok_or_else(|| anyhow!("Live TV session ended"))?;
        if stream.root != self.config.database_path {
            bail!("Live TV session ended");
        }
        let actor = self
            .identity
            .actor_for_active_session(stream.session, remote)?;
        if !self.live_access(&actor)? || !actor.transcoding_allowed {
            live_tv::stream::stop(id);
            bail!("Live TV access changed");
        }
        let settings = self.live_settings()?;
        if !stream
            .channel
            .starts_with(live_tv::stream::RECORDING_PREFIX)
            && (!settings.enabled || !settings.sources.iter().any(|s| s.id == stream.source))
        {
            live_tv::stream::stop(id);
            bail!("Live TV was turned off or the tuner removed");
        }
        if let Some(message) = stream.error.lock().unwrap().as_ref() {
            bail!(live_tv::stream::StreamUnavailable(message.clone()));
        }
        live_tv::stream::touch(&stream);
        Ok(stream.directory.join(file))
    }
}
