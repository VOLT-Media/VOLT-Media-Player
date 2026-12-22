//! The plugins the owner installed: keeps them, and runs them when a page is opened, a
//! button is pressed or their time has come.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicU16, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use parking_lot::{Mutex, RwLock};
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use volt_model::common::time::TimestampMs;
use volt_plugin_api::package::{PackageManifest, PageHome, Permission};
use volt_plugin_api::view::{ActionResult, View};
use volt_plugin_host::package::{self, Package};
use volt_plugin_host::sandbox::Program;

use super::calls::Calls;
use super::data::{PluginStore, StoredPlugin};
use super::model::{InstalledPlugin, OfferedPlugin, OpenablePage};
use crate::identity::profile::ViewingRule;
use crate::identity::service::IdentityService;
use crate::library::persistence::StoreLibraryRepository;
use crate::metadata::service::MetadataService;
use crate::notifications::service::NotificationService;
use crate::parallel::map_concurrently;
use crate::persistence::sql::runtime::StoreDatastore;
use crate::rate_limit::RateLimiter;
use crate::server_events::spawn_loop;

const CHECK_INTERVAL: Duration = Duration::from_secs(2);
const RUNS_AT_ONCE: usize = 4;
const LOOKUPS_PER_MINUTE: u32 = 80;
const MAX_INPUT_BYTES: usize = 128 * 1024;
const MAX_PLUGINS: usize = 50;
const FAILED: &str = "This plugin had a problem. The server owner finds more on the Plugins page.";
const GONE: &str = "That plugin isn’t here any more, or it is turned off.";

/// Who uses a plugin.
#[derive(Debug, Clone)]
pub(crate) struct Person {
    pub id: String,
    pub name: String,
    pub is_owner: bool,
    /// Server settings are not available on a TV, not even to the owner.
    pub at_television: bool,
    pub language: String,
    /// The titles they may know about.
    pub rule: ViewingRule,
}

struct Loaded {
    manifest: PackageManifest,
    program: std::result::Result<Program, String>,
    enabled: bool,
    installed_at_ms: i64,
    updated_at_ms: i64,
    /// Shared with the version before, whose last call may still be running.
    turns: Arc<Mutex<()>>,
    problem: Mutex<Option<String>>,
    next_run_ms: AtomicI64,
}

#[derive(Clone)]
pub struct PluginRuntime {
    pub(super) store: PluginStore,
    pub(super) identity: IdentityService,
    pub(super) notifications: NotificationService,
    pub(super) metadata: MetadataService<StoreLibraryRepository>,
    pub(super) lookups: Arc<RateLimiter>,
    own_port: Arc<AtomicU16>,
    plugins: Arc<RwLock<BTreeMap<String, Arc<Loaded>>>>,
}

impl std::fmt::Debug for PluginRuntime {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("PluginRuntime").finish_non_exhaustive()
    }
}

fn now_ms() -> i64 {
    i64::try_from(TimestampMs::now().0).unwrap_or(i64::MAX)
}

fn load(stored: StoredPlugin, turns: Arc<Mutex<()>>) -> Loaded {
    let program = Program::load(&stored.code).map_err(|error| error.to_string());
    Loaded {
        problem: Mutex::new(program.as_ref().err().cloned()),
        program,
        manifest: stored.manifest,
        enabled: stored.enabled,
        installed_at_ms: stored.installed_at_ms,
        updated_at_ms: stored.updated_at_ms,
        turns,
        next_run_ms: AtomicI64::new(0),
    }
}

impl PluginRuntime {
    pub(crate) fn new(
        datastore: StoreDatastore,
        identity: IdentityService,
        notifications: NotificationService,
        metadata: MetadataService<StoreLibraryRepository>,
        own_port: u16,
    ) -> Result<Self> {
        let store = PluginStore::new(datastore);
        // A damaged plugin must not keep the server from starting.
        let stored = store
            .list()
            .inspect_err(|error| tracing::error!(error = format!("{error:#}"), "could not read the installed plugins"))
            .unwrap_or_default();
        let plugins = stored
            .into_iter()
            .map(|plugin| (plugin.manifest.id.clone(), Arc::new(load(plugin, Arc::default()))))
            .collect();
        Ok(Self {
            store,
            identity,
            notifications,
            metadata,
            lookups: Arc::new(RateLimiter::new(LOOKUPS_PER_MINUTE, Duration::from_secs(60))),
            own_port: Arc::new(AtomicU16::new(own_port)),
            plugins: Arc::new(RwLock::new(plugins)),
        })
    }

    pub(crate) fn set_own_port(&self, port: u16) {
        self.own_port.store(port, Ordering::Relaxed);
    }

    pub(super) fn own_port(&self) -> u16 {
        self.own_port.load(Ordering::Relaxed)
    }

    pub(crate) fn list(&self) -> Vec<InstalledPlugin> {
        self.plugins
            .read()
            .values()
            .map(|plugin| InstalledPlugin {
                manifest: plugin.manifest.clone(),
                enabled: plugin.enabled,
                problem: plugin.problem.lock().clone(),
                installed_at_ms: plugin.installed_at_ms,
                updated_at_ms: plugin.updated_at_ms,
            })
            .collect()
    }

    /// Reads a zip without installing it.
    pub(crate) fn inspect(&self, zip: &[u8]) -> Result<OfferedPlugin> {
        let Package { manifest, .. } = checked(zip)?;
        let installed_version =
            self.plugins.read().get(&manifest.id).map(|plugin| plugin.manifest.version.clone());
        Ok(OfferedPlugin { manifest, installed_version })
    }

    /// Installs a zip, or puts it in the place of the version that is there.
    /// Answers with the plugin's id and whether it was there before.
    pub(crate) fn install(&self, zip: &[u8]) -> Result<(String, bool)> {
        let Package { manifest, code } = checked(zip)?;
        let mut plugins = self.plugins.write();
        let before = plugins.get(&manifest.id).cloned();
        if before.is_none() && plugins.len() >= MAX_PLUGINS {
            bail!("Remove a plugin first. VOLT can hold {MAX_PLUGINS}.");
        }
        let now_ms = now_ms();
        self.store.save(&manifest, &code, now_ms)?;
        let id = manifest.id.clone();
        let stored = StoredPlugin {
            manifest,
            code,
            enabled: before.as_ref().is_none_or(|before| before.enabled),
            installed_at_ms: before.as_ref().map_or(now_ms, |before| before.installed_at_ms),
            updated_at_ms: now_ms,
        };
        let turns = before.as_ref().map(|before| before.turns.clone()).unwrap_or_default();
        plugins.insert(id.clone(), Arc::new(load(stored, turns)));
        Ok((id, before.is_some()))
    }

    pub(crate) fn set_enabled(&self, id: &str, enabled: bool) -> Result<()> {
        let mut plugins = self.plugins.write();
        let plugin = plugins.get(id).context(GONE)?;
        self.store.set_enabled(id, enabled)?;
        let switched = Loaded {
            manifest: plugin.manifest.clone(),
            program: plugin.program.clone(),
            enabled,
            installed_at_ms: plugin.installed_at_ms,
            updated_at_ms: plugin.updated_at_ms,
            turns: plugin.turns.clone(),
            problem: Mutex::new(plugin.program.as_ref().err().cloned()),
            next_run_ms: AtomicI64::new(0),
        };
        plugins.insert(id.to_string(), Arc::new(switched));
        Ok(())
    }

    /// What a plugin calls itself, in English if it can.
    pub(crate) fn name(&self, id: &str) -> Option<String> {
        self.plugins.read().get(id).map(|plugin| plugin.manifest.name.in_language("en").to_string())
    }

    /// Removes a plugin with everything it remembers.
    pub(crate) fn remove(&self, id: &str) -> Result<()> {
        let mut plugins = self.plugins.write();
        plugins.get(id).context(GONE)?;
        self.store.remove(id)?;
        plugins.remove(id);
        self.notifications.forget_plugin(id)
    }

    /// Whether a plugin that is on may send messages to people.
    pub(crate) fn sends_messages(&self) -> bool {
        self.plugins.read().values().any(|plugin| plugin.enabled && plugin.manifest.may(Permission::Notifications))
    }

    /// The pages of all plugins that are on. Pages in server admin are for the owner.
    pub(crate) fn pages(&self, language: &str, admin_pages: bool) -> Vec<OpenablePage> {
        self.plugins
            .read()
            .values()
            .filter(|plugin| plugin.enabled && plugin.program.is_ok())
            .flat_map(|plugin| {
                plugin
                    .manifest
                    .pages
                    .iter()
                    .filter(|page| admin_pages || page.home == PageHome::Player)
                    .map(|page| OpenablePage {
                        plugin: plugin.manifest.id.clone(),
                        page: page.id.clone(),
                        home: page.home,
                        title: page.title.in_language(language).to_string(),
                        search_text: page.search.as_ref().map(|s| s.text.in_language(language).into()),
                        search_button: page.search.as_ref().map(|s| s.button.in_language(language).into()),
                    })
            })
            .collect()
    }

    fn opened(&self, id: &str, page: &str, person: &Person) -> Result<Arc<Loaded>> {
        let plugin = self.plugins.read().get(id).cloned().filter(|plugin| plugin.enabled).context(GONE)?;
        let page = plugin.manifest.page(page).context("That page doesn’t exist.")?;
        if page.home == PageHome::Admin && !person.is_owner {
            bail!("Only the server owner can open this page.");
        }
        if page.home == PageHome::Admin && person.at_television {
            bail!("Open this page on a phone or computer. Server settings are unavailable on TV.");
        }
        Ok(plugin)
    }

    pub(crate) fn open_page(&self, id: &str, page: &str, query: &Value, person: &Person) -> Result<View> {
        let plugin = self.opened(id, page, person)?;
        let input = json!({ "call": "page", "page": page, "query": query });
        let view = self.run(&plugin, input, Some(person))?;
        read_answer::<View>(&plugin, view).map(View::sanitized)
    }

    /// Runs what a button or form stands for, and answers with the page as it is afterwards.
    pub(crate) fn act(
        &self,
        id: &str,
        page: &str,
        action: &str,
        values: &Value,
        query: &Value,
        person: &Person,
    ) -> Result<ActionResult> {
        let plugin = self.opened(id, page, person)?;
        let input = json!({ "call": "action", "page": page, "action": action, "values": values, "query": query });
        let answer = self.run(&plugin, input, Some(person))?;
        let mut result: ActionResult = read_answer(&plugin, answer)?;
        result.view = match result.form {
            Some(_) => None,
            None => Some(self.open_page(id, page, query, person)?),
        };
        Ok(result)
    }

    /// A page's answer as the plugin gave it.
    #[cfg(test)]
    pub(super) fn answer(&self, id: &str, page: &str, person: &Person) -> Result<Value> {
        self.run(&*self.opened(id, page, person)?, json!({ "call": "page" }), Some(person))
    }

    /// The error is a sentence for the person: the plugin's own, or a general one.
    fn run(&self, plugin: &Loaded, mut input: Value, person: Option<&Person>) -> Result<Value> {
        let program = plugin.program.as_ref().map_err(|_| anyhow!(FAILED))?;
        input["now_ms"] = now_ms().into();
        if let Some(person) = person {
            input["language"] = person.language.as_str().into();
            input["person"] = json!({ "id": person.id, "name": person.name, "is_owner": person.is_owner });
        }
        if input.to_string().len() > MAX_INPUT_BYTES {
            bail!("That is too much text.");
        }
        let mut calls = Calls::new(self, &plugin.manifest, &plugin.turns, person);
        let outcome = program.run(&input, &mut calls).and_then(|answer| {
            if answer.is_ok() {
                calls.commit()?;
            }
            Ok(answer)
        });
        if calls.run_soon {
            plugin.next_run_ms.store(0, Ordering::Relaxed);
        }
        match outcome {
            Ok(answer) => {
                *plugin.problem.lock() = None;
                answer.map_err(|sentence| anyhow!(sentence))
            }
            Err(error) => {
                let error = format!("{error:#}");
                tracing::warn!(plugin = plugin.manifest.id, error, "a plugin failed");
                *plugin.problem.lock() = Some(error);
                bail!(FAILED)
            }
        }
    }

    pub(crate) fn spawn(&self, shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        let runtime = self.clone();
        spawn_loop(CHECK_INTERVAL, shutdown, "background work of plugins", move || {
            runtime.run_due(now_ms());
            Ok(())
        })
    }

    /// Lets every plugin whose time has come do its background work.
    pub(crate) fn run_due(&self, now_ms: i64) {
        let due: Vec<_> = self
            .plugins
            .read()
            .values()
            .filter(|plugin| {
                plugin.enabled
                    && plugin.program.is_ok()
                    && plugin.manifest.every_seconds.is_some()
                    && plugin.next_run_ms.load(Ordering::Relaxed) <= now_ms
            })
            .cloned()
            .collect();
        let handle = tokio::runtime::Handle::current();
        map_concurrently(&due, RUNS_AT_ONCE, |plugin| {
            let _runtime = handle.enter();
            let seconds = plugin.manifest.every_seconds.unwrap_or_default();
            plugin.next_run_ms.store(now_ms.saturating_add(i64::from(seconds) * 1000), Ordering::Relaxed);
            // What went wrong is logged and kept for the Plugins page.
            let _ = self.run(plugin, json!({ "call": "background" }), None);
        });
    }
}

fn checked(zip: &[u8]) -> Result<Package> {
    let package = package::read(zip)?;
    Program::load(&package.code)?;
    Ok(package)
}

fn read_answer<T: serde::de::DeserializeOwned>(plugin: &Loaded, answer: Value) -> Result<T> {
    serde_json::from_value(answer).map_err(|error| {
        tracing::warn!(plugin = plugin.manifest.id, %error, "a plugin gave an answer that can't be read");
        *plugin.problem.lock() = Some(format!("its answer can’t be read: {error}"));
        anyhow!(FAILED)
    })
}
