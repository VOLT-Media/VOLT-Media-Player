//! Answers what a plugin asks VOLT for while it runs.

use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use parking_lot::{Mutex, MutexGuard};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use uuid::Uuid;
use volt_plugin_api::package::{PackageManifest, Permission};
use volt_plugin_api::view::is_title;
use volt_plugin_host::sandbox::HostCalls;

use super::data::{Changes, MAX_KEY_LENGTH, MAX_VALUE_BYTES};
use super::installed::{Person, PluginRuntime};
use crate::app::titles::reference_from_search;
use crate::authz::model::ActorContext;
use crate::identity::profile::ViewingRule;
use crate::integrations::outbound;
use crate::metadata::model::{TitleKind, TitleMatch, TitleRef, WantedTitle};
use crate::notifications::service::PluginMessage;
use crate::parallel::map_concurrently;

/// How long one call may wait for other computers, all requests together.
const PATIENCE: Duration = Duration::from_secs(120);
const MAX_REQUESTS: usize = 30;
const MAX_LOOKUPS: usize = 30;
const RESULTS: usize = 10;
/// How many age ratings are looked up at the same time.
const RATING_LOOKUPS: usize = 6;
const MAX_QUERY_LENGTH: usize = 200;
const MAX_OVERVIEW_LENGTH: usize = 2000;
const MAX_TITLES: usize = 5000;
const MAX_PEOPLE: usize = 1000;
const MAX_MESSAGES: usize = 200;
const MAX_MESSAGE_TITLE: usize = 200;
const MAX_MESSAGE_BODY: usize = 1000;
const MAX_LOG_LENGTH: usize = 1000;
const MAX_BODY_BYTES: usize = 1024 * 1024;

/// These belong to the connection, which is VOLT's.
const FORBIDDEN_HEADERS: [&str; 6] =
    ["host", "connection", "content-length", "transfer-encoding", "upgrade", "te"];

enum Message {
    Send(PluginMessage),
    Settle(String),
}

/// One run of a plugin. Only one run of a plugin holds `turn` at a time, so that two of them
/// never change the same data at once. It is given up while the plugin waits for an answer
/// from elsewhere, or a slow service would keep everybody else waiting.
pub(super) struct Calls<'a> {
    runtime: &'a PluginRuntime,
    plugin: &'a PackageManifest,
    person: Option<&'a Person>,
    turns: &'a Mutex<()>,
    turn: Option<MutexGuard<'a, ()>>,
    changes: Changes,
    messages: Vec<Message>,
    requests: usize,
    lookups: usize,
    deadline: Instant,
    pub run_soon: bool,
}

#[derive(Deserialize)]
struct Key {
    key: String,
}

#[derive(Deserialize)]
struct Entry {
    key: String,
    value: Value,
}

#[derive(Deserialize)]
struct Prefix {
    #[serde(default)]
    prefix: String,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Movie,
    Series,
}

#[derive(Deserialize)]
struct Search {
    /// Movies and shows together when left out.
    kind: Option<Kind>,
    query: String,
}

#[derive(Deserialize)]
struct Lookup {
    kind: Kind,
    reference: String,
}

#[derive(Deserialize)]
struct Find {
    titles: Vec<FindTitle>,
    /// Whose view of the libraries matters.
    #[serde(default)]
    people: Vec<String>,
}

#[derive(Deserialize)]
struct FindTitle {
    kind: Kind,
    references: Vec<String>,
}

#[derive(Deserialize)]
struct Send {
    /// Ids of people. Left out, it goes to the owner.
    to: Option<Vec<String>>,
    key: String,
    title: String,
    #[serde(default)]
    body: String,
    /// The page of this plugin it opens.
    page: Option<String>,
    /// The title it opens instead, `movie:<id>` or `series:<id>`.
    open_title: Option<String>,
}

#[derive(Deserialize)]
struct Request {
    #[serde(default = "get")]
    method: String,
    url: String,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    #[serde(default)]
    body: Option<Value>,
    /// The address may be a device at home.
    #[serde(default)]
    home_network: bool,
}

fn get() -> String {
    "GET".into()
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Movie => "movie",
            Self::Series => "series",
        }
    }

    fn title_kind(self) -> TitleKind {
        match self {
            Self::Movie => TitleKind::Movie,
            Self::Series => TitleKind::Series,
        }
    }
}

fn read<T: DeserializeOwned>(input: Value) -> Result<T> {
    serde_json::from_value(input).context("the plugin asked for something in the wrong way")
}

fn reference(text: &str) -> Result<TitleRef> {
    let (namespace, value) = text.split_once(':').context("that isn’t a title’s id")?;
    Ok(TitleRef::new(namespace, value))
}

fn written(reference: &TitleRef) -> String {
    format!("{}:{}", reference.namespace, reference.value)
}

fn within(text: String, limit: usize) -> String {
    if text.chars().count() <= limit { text } else { text.chars().take(limit).collect() }
}

fn describe(kind: Kind, title: TitleMatch) -> Value {
    json!({
        "kind": kind.as_str(),
        "reference": written(&title.reference),
        "title": title.title,
        "year": title.year,
        "overview": title.overview.map(|text| within(text, MAX_OVERVIEW_LENGTH)),
        "poster_url": title.poster_url,
    })
}

impl HostCalls for Calls<'_> {
    fn call(&mut self, method: &str, input: Value) -> std::result::Result<Value, String> {
        self.answer(method, input).map_err(|error| error.to_string())
    }
}

impl<'a> Calls<'a> {
    pub fn new(
        runtime: &'a PluginRuntime,
        plugin: &'a PackageManifest,
        turns: &'a Mutex<()>,
        person: Option<&'a Person>,
    ) -> Self {
        Self {
            runtime,
            plugin,
            person,
            turns,
            turn: Some(turns.lock()),
            changes: Changes::new(),
            messages: Vec::new(),
            requests: 0,
            lookups: 0,
            deadline: Instant::now() + PATIENCE,
            run_soon: false,
        }
    }

    /// Keeps what the plugin did. Without this, it all counts as not done.
    pub fn commit(&mut self) -> Result<()> {
        let changes = std::mem::take(&mut self.changes);
        if !changes.is_empty() {
            self.runtime.store.change(&self.plugin.id, changes)?;
        }
        for message in std::mem::take(&mut self.messages) {
            match message {
                Message::Send(message) => {
                    self.runtime.notifications.send_from_plugin(&self.plugin.id, message)?;
                }
                Message::Settle(key) => {
                    self.runtime.notifications.settle_plugin_message(&self.plugin.id, &key)?;
                }
            }
        }
        Ok(())
    }

    /// Lets others have their turn while `work` waits for something slow.
    fn waiting<T>(&mut self, work: impl FnOnce(&Self) -> T) -> Result<T> {
        self.commit()?;
        self.turn = None;
        let done = work(self);
        self.turn = Some(self.turns.lock());
        Ok(done)
    }

    fn allowed(&self, permission: Permission) -> Result<()> {
        if !self.plugin.may(permission) {
            bail!("The plugin didn’t say that it needs this, so VOLT doesn’t allow it.");
        }
        Ok(())
    }

    fn answer(&mut self, method: &str, input: Value) -> Result<Value> {
        match method {
            "storage.get" => {
                let Key { key } = read(input)?;
                let stored = match self.changes.get(&key) {
                    Some(changed) => changed.clone(),
                    None => self.runtime.store.value(&self.plugin.id, &key)?,
                };
                Ok(stored.map(|value| serde_json::from_str(&value)).transpose()?.unwrap_or_default())
            }
            "storage.set" => {
                let Entry { key, value } = read(input)?;
                let value = value.to_string();
                if key.is_empty() || key.chars().count() > MAX_KEY_LENGTH {
                    bail!("The key is empty or too long.");
                }
                if value.len() > MAX_VALUE_BYTES {
                    bail!("The value is too large.");
                }
                self.changes.insert(key, Some(value));
                Ok(Value::Null)
            }
            "storage.delete" => {
                self.changes.insert(read::<Key>(input)?.key, None);
                Ok(Value::Null)
            }
            "storage.list" => {
                let Prefix { prefix } = read(input)?;
                let mut values = self.runtime.store.values(&self.plugin.id, &prefix)?;
                for (key, value) in self.changes.iter().filter(|(key, _)| key.starts_with(&prefix)) {
                    match value {
                        Some(value) => values.insert(key.clone(), value.clone()),
                        None => values.remove(key),
                    };
                }
                let mut entries = Map::new();
                for (key, value) in values {
                    entries.insert(key, serde_json::from_str(&value)?);
                }
                Ok(Value::Object(entries))
            }
            "titles.ready" => {
                self.allowed(Permission::Titles)?;
                Ok(self.runtime.metadata.ready_providers().next().is_some().into())
            }
            "titles.search" => self.search(read(input)?),
            "titles.get" => self.look_up(read(input)?),
            "library.find" => self.find(read(input)?),
            "people.list" => {
                self.allowed(Permission::People)?;
                let owner = self.runtime.identity.owner_user_id()?;
                Ok(self
                    .runtime
                    .identity
                    .list_users()?
                    .into_iter()
                    .map(|user| {
                        json!({
                            "id": user.profile.id.to_string(),
                            "name": user.profile.display_name,
                            "is_owner": owner == Some(user.profile.id),
                        })
                    })
                    .collect())
            }
            "messages.send" => self.send(read(input)?),
            "messages.settle" => {
                self.allowed(Permission::Notifications)?;
                self.messages.push(Message::Settle(read::<Key>(input)?.key));
                Ok(Value::Null)
            }
            "http.request" => self.request(read(input)?),
            "run_soon" => {
                self.run_soon = true;
                Ok(Value::Null)
            }
            "new_id" => Ok(Uuid::now_v7().to_string().into()),
            "log" => {
                let text = within(input.as_str().unwrap_or_default().to_string(), MAX_LOG_LENGTH);
                tracing::info!(plugin = self.plugin.id, "{text}");
                Ok(Value::Null)
            }
            _ => bail!("This version of VOLT doesn’t know “{method}”."),
        }
    }

    fn count_lookup(&mut self) -> Result<&'a Person> {
        self.allowed(Permission::Titles)?;
        let person = self
            .person
            .context("Titles can only be looked up while somebody uses the plugin.")?;
        self.lookups += 1;
        if self.lookups > MAX_LOOKUPS || !self.runtime.lookups.allow(&person.id) {
            bail!("That was a lot of searches. Wait a minute and try again.");
        }
        Ok(person)
    }

    fn wanted(&self, kind: Kind, reference: &TitleRef) -> Result<Option<WantedTitle>> {
        self.runtime
            .metadata
            .first_answer(|provider| provider.wanted_title(kind.title_kind(), reference))
    }

    /// The best movie, the best show, the second movie and so on, or only one kind.
    fn search(&mut self, search: Search) -> Result<Value> {
        let person = self.count_lookup()?;
        let query = search.query.trim();
        if query.is_empty() {
            return Ok(json!([]));
        }
        if query.chars().count() > MAX_QUERY_LENGTH {
            bail!("That search is too long.");
        }
        let kinds = search.kind.map_or(vec![Kind::Movie, Kind::Series], |kind| vec![kind]);
        let answers = self.waiting(|calls| {
            map_concurrently(&kinds, kinds.len(), |kind| calls.search_kind(*kind, query, &person.rule))
        })?;
        let mut failure = None;
        let mut lists = Vec::new();
        for (kind, answer) in kinds.into_iter().zip(answers) {
            match answer {
                Ok(found) => lists.push(found.into_iter().map(move |title| describe(kind, title))),
                Err(error) => failure = Some(error),
            }
        }
        // One kind failing must not hide the other.
        if let Some(error) = failure.filter(|_| lists.is_empty()) {
            tracing::warn!(%error, "a plugin's search failed");
            bail!("The search didn’t work. Try again in a moment.");
        }
        let mut mixed = Vec::new();
        loop {
            let before = mixed.len();
            mixed.extend(lists.iter_mut().filter_map(Iterator::next));
            if mixed.len() == before {
                return Ok(mixed.into());
            }
        }
    }

    /// Search results have no age rating, so each is looked up for people who have a limit.
    /// One whose rating can't be read is left out.
    fn search_kind(&self, kind: Kind, query: &str, rule: &ViewingRule) -> Result<Vec<TitleMatch>> {
        let mut found = match reference_from_search(kind.title_kind(), query) {
            Some(reference) => {
                self.wanted(kind, &reference)?.map(|wanted| wanted.details).into_iter().collect()
            }
            None => self
                .runtime
                .metadata
                .first_answer(|provider| {
                    let found = provider.search_titles(kind.title_kind(), query, None)?;
                    Ok((!found.is_empty()).then_some(found))
                })?
                .unwrap_or_default(),
        };
        found.truncate(RESULTS);
        if rule.unrestricted() {
            return Ok(found);
        }
        let mut allowed = map_concurrently(&found, RATING_LOOKUPS, |title| {
            matches!(
                self.wanted(kind, &title.reference),
                Ok(Some(wanted)) if rule.allows(wanted.certificate.as_deref())
            )
        })
        .into_iter();
        found.retain(|_| allowed.next() == Some(true));
        Ok(found)
    }

    /// One title with all its ids, or nothing when it is unknown or above the person's limit.
    fn look_up(&mut self, lookup: Lookup) -> Result<Value> {
        let person = self.count_lookup()?;
        let wanted_reference = reference(&lookup.reference)?;
        let wanted = self.waiting(|calls| calls.wanted(lookup.kind, &wanted_reference))??;
        let Some(wanted) = wanted.filter(|wanted| person.rule.allows(wanted.certificate.as_deref()))
        else {
            return Ok(Value::Null);
        };
        let mut title = describe(lookup.kind, wanted.details);
        title["references"] = wanted.references.iter().map(written).collect();
        Ok(title)
    }

    /// For every title asked about, the matching titles in the libraries and which of
    /// `people` can watch each.
    fn find(&mut self, find: Find) -> Result<Value> {
        self.allowed(Permission::Library)?;
        if find.titles.len() > MAX_TITLES || find.people.len() > MAX_PEOPLE {
            bail!("That is too much at once.");
        }
        let mut wanted = HashMap::<&str, Vec<TitleRef>>::new();
        let mut asked = Vec::new();
        for title in &find.titles {
            let references =
                title.references.iter().map(|text| reference(text)).collect::<Result<Vec<_>>>()?;
            wanted.entry(title.kind.as_str()).or_default().extend(references.clone());
            asked.push((title.kind.as_str(), references));
        }
        let mut found = HashMap::<(&str, TitleRef), Vec<(String, String)>>::new();
        for (kind, references) in wanted {
            for title in self.runtime.store.in_libraries(kind, &references)? {
                found.entry((kind, title.reference)).or_default().push((title.item, title.library));
            }
        }
        let mut people = Vec::<(String, ActorContext)>::new();
        if !found.is_empty() {
            for id in &find.people {
                if let Some(actor) = self.runtime.identity.background_actor_for(id.parse()?)? {
                    people.push((id.clone(), actor));
                }
            }
        }
        let mut seen_by = HashMap::<String, Vec<String>>::new();
        let mut answers = Vec::new();
        for (kind, references) in asked {
            let mut items = BTreeMap::new();
            for (item, library) in references
                .into_iter()
                .filter_map(|reference| found.get(&(kind, reference)))
                .flatten()
            {
                if !seen_by.contains_key(item) {
                    let mut seers = Vec::new();
                    for (id, actor) in &people {
                        let library = Some(library.parse()?);
                        if self.runtime.notifications.may_see(actor, library, Some(item))? {
                            seers.push(id.clone());
                        }
                    }
                    seen_by.insert(item.clone(), seers);
                }
                items.insert(item.clone(), seen_by[item].clone());
            }
            answers.push(
                items
                    .into_iter()
                    .map(|(item, people)| json!({ "item": item, "people": people }))
                    .collect::<Value>(),
            );
        }
        Ok(answers.into())
    }

    fn send(&mut self, send: Send) -> Result<Value> {
        self.allowed(Permission::Notifications)?;
        if self.messages.len() >= MAX_MESSAGES {
            bail!("That is too many messages at once.");
        }
        let to = match send.to {
            Some(to) => to,
            None => self.runtime.identity.owner_user_id()?.iter().map(ToString::to_string).collect(),
        };
        if to.len() > MAX_PEOPLE || send.key.chars().count() > MAX_KEY_LENGTH {
            bail!("That is too much at once.");
        }
        let item = send.open_title.filter(|item| is_title(item));
        let page = send.page.as_deref().and_then(|page| self.plugin.page(page));
        let link = match (&item, page) {
            (Some(item), _) => format!("/player/open/{item}"),
            (None, Some(page)) => page_link(&self.plugin.id, page),
            (None, None) => "/player/notifications".into(),
        };
        self.messages.push(Message::Send(PluginMessage {
            to,
            key: send.key,
            title: within(send.title, MAX_MESSAGE_TITLE),
            body: within(send.body, MAX_MESSAGE_BODY),
            link,
            item,
        }));
        Ok(Value::Null)
    }

    fn request(&mut self, request: Request) -> Result<Value> {
        self.requests += 1;
        if self.requests > MAX_REQUESTS || Instant::now() >= self.deadline {
            bail!("The plugin contacted other computers for too long.");
        }
        let home = request.home_network && self.plugin.may(Permission::HomeNetwork);
        if !home {
            self.allowed(Permission::Internet)?;
        }
        let internet = self.plugin.may(Permission::Internet);
        let method = match request.method.to_ascii_uppercase().as_str() {
            "GET" => reqwest::Method::GET,
            "POST" => reqwest::Method::POST,
            "PUT" => reqwest::Method::PUT,
            "PATCH" => reqwest::Method::PATCH,
            "DELETE" => reqwest::Method::DELETE,
            _ => bail!("VOLT can’t send that kind of request."),
        };
        for (name, value) in &request.headers {
            if FORBIDDEN_HEADERS.contains(&name.to_ascii_lowercase().as_str())
                || reqwest::header::HeaderName::try_from(name.as_str()).is_err()
                || reqwest::header::HeaderValue::try_from(value.as_str()).is_err()
            {
                bail!("The plugin wanted to send a header that isn’t allowed.");
            }
        }
        let body = request.body.map(|body| body.to_string());
        if body.as_ref().is_some_and(|body| body.len() > MAX_BODY_BYTES) {
            bail!("The plugin wanted to send too much.");
        }
        let url = outbound::parse_address(&request.url)?;
        let left = self.deadline.saturating_duration_since(Instant::now());
        let own_port = self.runtime.own_port();
        let answer = self.waiting(|_| {
            tokio::runtime::Handle::current().block_on(tokio::time::timeout(left, async {
                let destination = outbound::resolve(&url, home).await?;
                // VOLT trusts requests from this computer more than others.
                if destination.is_on_this_computer(own_port) {
                    bail!("That address is this VOLT server itself.");
                }
                if !internet && destination.is_on_the_internet() {
                    bail!("The plugin may only contact devices at home.");
                }
                let headers: Vec<_> = request
                    .headers
                    .iter()
                    .map(|(name, value)| (name.as_str(), value.clone()))
                    .collect();
                destination.json(method, &headers, body).await
            }))
        })?;
        let answer = answer.map_err(|_| anyhow!("It didn’t answer in time."))??;
        Ok(json!({ "status": answer.status, "body": answer.body }))
    }
}

pub(super) fn page_link(plugin: &str, page: &volt_plugin_api::package::PluginPage) -> String {
    use volt_plugin_api::package::PageHome;
    match page.home {
        PageHome::Player => format!("/player/plugins/{plugin}/{}", page.id),
        PageHome::Admin => format!("/admin/plugins/{plugin}/{}", page.id),
    }
}
