//! Asking for movies and shows, and answering those requests.

use std::collections::HashMap;

use anyhow::{Context, Result, anyhow, bail};
use serde::Serialize;
use serde_json::json;
use volt_model::identity::ids::UserId;
use volt_model::operations::{INTEGRATION_CHANGED_TOPIC, IntegrationChanged};

use super::App;
use super::titles::reference_from_search;
use crate::audit::model::{
    ActionContext, AuditActorRef, AuditCategory, AuditInsertRow, AuditOutcome, AuditResourceRef,
};
use crate::authz::model::ActorContext;
use crate::identity::profile::ViewingRule;
use crate::metadata::model::{TitleMatch, TitleRef, WantedTitle};
use crate::parallel::map_concurrently;
use crate::requests::{
    LinkedService, NewRequest, RequestKind, RequestState, ServiceCheck, ServiceInput, TitleRequest,
};

const KINDS: [RequestKind; 2] = [RequestKind::Movie, RequestKind::Series];
const RESULTS_PER_KIND: usize = 10;
/// How many age ratings are looked up at the same time.
const RATING_LOOKUPS: usize = 6;
const MAX_SEARCH_LENGTH: usize = 200;
const MAX_OVERVIEW_LENGTH: usize = 2000;

/// What a person's own requests page shows.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MyRequests {
    /// Whether the owner takes requests.
    pub accepting: bool,
    /// Whether the server has a source to look titles up in.
    pub can_search: bool,
    pub requests: Vec<MyRequest>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MyRequest {
    pub id: String,
    pub kind: RequestKind,
    pub title: String,
    pub year: Option<i32>,
    pub poster_url: Option<String>,
    pub state: RequestState,
    pub reason: Option<String>,
    pub asked_at_ms: i64,
    /// `movie:<id>` or `series:<id>` once this person can watch it.
    pub item_ref: Option<String>,
}

/// A search result to ask for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestableTitle {
    pub kind: RequestKind,
    /// `tmdb:603`, to ask for it with.
    pub reference: String,
    pub title: String,
    pub year: Option<u16>,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
    /// Set when this person can watch it already.
    pub item_ref: Option<String>,
    /// Set when this person asked for it before.
    pub state: Option<RequestState>,
}

/// What the owner's page shows.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestDesk {
    pub accepting: bool,
    pub can_search: bool,
    pub requests: Vec<TitleRequest>,
    pub services: Vec<LinkedService>,
}

impl App {
    pub fn my_title_requests(&self, actor: &ActorContext) -> Result<MyRequests> {
        let user = requester(actor)?.to_string();
        let mut requests = Vec::new();
        for request in self.requests.list(Some(&user))? {
            let Some(mine) = request.people.iter().find(|person| person.user_id == user) else {
                continue;
            };
            let state = match request.state {
                RequestState::Arrived if !mine.arrived => RequestState::Approved,
                state => state,
            };
            let item = mine
                .item_id
                .as_ref()
                .filter(|_| state == RequestState::Arrived);
            let visible = match item {
                Some(id) => self.visible_title(actor, id)?.is_some(),
                None => false,
            };
            requests.push(MyRequest {
                item_ref: item
                    .filter(|_| visible)
                    .map(|id| format!("{}:{id}", request.kind.as_str())),
                asked_at_ms: mine.asked_at_ms,
                id: request.id,
                kind: request.kind,
                title: request.title,
                year: request.year,
                poster_url: request.poster_url,
                state,
                reason: request.reason,
            });
        }
        Ok(MyRequests {
            accepting: self.requests.accepting()?,
            can_search: self.can_look_up_titles(),
            requests,
        })
    }

    fn can_look_up_titles(&self) -> bool {
        self.metadata.ready_providers().next().is_some()
    }

    fn ensure_accepting(&self, actor: &ActorContext) -> Result<()> {
        if !self.can_look_up_titles() {
            bail!(
                "The server can’t look up titles yet. The owner has to set up a metadata source."
            );
        }
        if !self.requests.accepting()? && !self.actor_is_owner(actor)? {
            bail!("The server owner isn’t taking requests right now.");
        }
        Ok(())
    }

    /// Looks for titles outside the libraries, by name, id, or TMDB or IMDb address.
    pub fn search_requestable_titles(
        &self,
        actor: &ActorContext,
        query: &str,
    ) -> Result<Vec<RequestableTitle>> {
        let user = requester(actor)?.to_string();
        let rule = self.account_age_group(actor)?;
        self.ensure_accepting(actor)?;
        let query = query.trim();
        if query.is_empty() {
            return Ok(Vec::new());
        }
        if query.chars().count() > MAX_SEARCH_LENGTH {
            bail!("That search is too long.");
        }
        self.requests.count_search(&user)?;
        let answers = map_concurrently(&KINDS, KINDS.len(), |kind| {
            self.look_up_titles(*kind, query)
        });
        // One kind failing must not hide the other.
        if answers.iter().all(Result::is_err) {
            for answer in answers {
                answer.context("The search didn’t work. Try again in a moment.")?;
            }
            return Ok(Vec::new());
        }
        let mut lists = Vec::new();
        for (kind, answer) in KINDS.into_iter().zip(answers) {
            let found = self.allowed_titles(kind, answer.unwrap_or_default(), rule);
            lists.push(
                self.described_titles(actor, &user, kind, found)?
                    .into_iter(),
            );
        }
        // The best movie, the best show, the second movie and so on.
        let mut mixed = Vec::new();
        loop {
            let before = mixed.len();
            mixed.extend(lists.iter_mut().filter_map(Iterator::next));
            if mixed.len() == before {
                return Ok(mixed);
            }
        }
    }

    fn look_up_titles(&self, kind: RequestKind, query: &str) -> Result<Vec<TitleMatch>> {
        if let Some(reference) = reference_from_search(kind.into(), query) {
            return Ok(self
                .wanted_title(kind, &reference)?
                .map(|wanted| wanted.details)
                .into_iter()
                .collect());
        }
        let mut found = self
            .metadata
            .first_answer(|provider| {
                let found = provider.search_titles(kind.into(), query, None)?;
                Ok((!found.is_empty()).then_some(found))
            })?
            .unwrap_or_default();
        found.truncate(RESULTS_PER_KIND);
        Ok(found)
    }

    fn wanted_title(&self, kind: RequestKind, reference: &TitleRef) -> Result<Option<WantedTitle>> {
        self.metadata
            .first_answer(|provider| provider.wanted_title(kind.into(), reference))
    }

    /// Search results have no age rating, so each is looked up for people who have a limit.
    /// One whose rating can't be read is left out.
    fn allowed_titles(
        &self,
        kind: RequestKind,
        found: Vec<TitleMatch>,
        rule: ViewingRule,
    ) -> Vec<TitleMatch> {
        if rule.unrestricted() {
            return found;
        }
        let allowed = map_concurrently(&found, RATING_LOOKUPS, |title| {
            matches!(
                self.wanted_title(kind, &title.reference),
                Ok(Some(wanted)) if rule.allows(wanted.certificate.as_deref())
            )
        });
        found
            .into_iter()
            .zip(allowed)
            .filter_map(|(title, allowed)| allowed.then_some(title))
            .collect()
    }

    fn described_titles(
        &self,
        actor: &ActorContext,
        user: &str,
        kind: RequestKind,
        found: Vec<TitleMatch>,
    ) -> Result<Vec<RequestableTitle>> {
        let references: Vec<_> = found.iter().map(|title| title.reference.clone()).collect();
        let mut watchable = HashMap::new();
        for (reference, id) in self.requests.in_libraries(kind, &references)? {
            if !watchable.contains_key(&reference) && self.visible_title(actor, &id)?.is_some() {
                watchable.insert(reference, format!("{}:{id}", kind.as_str()));
            }
        }
        let asked = self.requests.asked_by(user, kind)?;
        Ok(found
            .into_iter()
            .map(|title| {
                let item_ref = watchable.remove(&title.reference);
                RequestableTitle {
                    kind,
                    state: asked
                        .get(&title.reference)
                        .map(|(_, state)| *state)
                        // It was here once and has been deleted since, so it can be asked again.
                        .filter(|state| *state != RequestState::Arrived),
                    item_ref,
                    reference: format!("{}:{}", title.reference.namespace, title.reference.value),
                    title: title.title,
                    year: title.year,
                    overview: title.overview,
                    poster_url: title.poster_url,
                }
            })
            .collect())
    }

    /// Asks the owner for a title. The owner's own requests are approved at once.
    pub fn request_title(
        &self,
        context: &ActionContext,
        actor: &ActorContext,
        kind: RequestKind,
        reference: &str,
    ) -> Result<RequestState> {
        let user = requester(actor)?;
        let rule = self.account_age_group(actor)?;
        self.ensure_accepting(actor)?;
        self.requests.count_search(&user.to_string())?;
        let missing = "That title was not found. Search for it again.";
        let (namespace, value) = reference.split_once(':').context(missing)?;
        // The details come from the source, never from whoever asks.
        let wanted = self
            .wanted_title(kind, &TitleRef::new(namespace, value))?
            .context(missing)?;
        if !rule.allows(wanted.certificate.as_deref()) {
            bail!("{missing}");
        }
        let in_libraries = self.requests.in_libraries(kind, &wanted.references)?;
        for (_, id) in &in_libraries {
            if self.visible_title(actor, id)?.is_some() {
                bail!("You can watch this already. Search for it in your library.");
            }
        }
        let details = wanted.details;
        let asked = self.requests.ask(
            NewRequest {
                user_id: user.to_string(),
                kind,
                title: details.title,
                year: details.year.map(i32::from),
                overview: details
                    .overview
                    .map(|overview| overview.chars().take(MAX_OVERVIEW_LENGTH).collect()),
                poster_url: details.poster_url,
                references: wanted.references,
            },
            !in_libraries.is_empty(),
        )?;
        if asked.state == RequestState::Waiting && self.actor_is_owner(actor)? {
            self.approve_title_request(context, actor, &asked.id, true)?;
            return Ok(RequestState::Approved);
        }
        Ok(asked.state)
    }

    pub fn withdraw_title_request(&self, actor: &ActorContext, id: &str) -> Result<()> {
        self.requests.withdraw(id, &requester(actor)?.to_string())
    }

    pub fn title_request_desk(&self, actor: &ActorContext) -> Result<RequestDesk> {
        self.ensure_owner(actor)?;
        Ok(RequestDesk {
            accepting: self.requests.accepting()?,
            can_search: self.can_look_up_titles(),
            requests: self.requests.list(None)?,
            services: self.requests.services()?,
        })
    }

    /// `send` also passes it to Radarr or Sonarr, if one is linked.
    pub fn approve_title_request(
        &self,
        context: &ActionContext,
        actor: &ActorContext,
        id: &str,
        send: bool,
    ) -> Result<()> {
        self.owner_changes(context, actor, "approve_title_request")?;
        let title = self.requests.approve(id, send)?.title;
        self.record_request_action(context, actor, "approve_title_request", id, &title)
    }

    pub fn decline_title_request(
        &self,
        context: &ActionContext,
        actor: &ActorContext,
        id: &str,
        reason: Option<String>,
    ) -> Result<()> {
        self.owner_changes(context, actor, "decline_title_request")?;
        let title = self.requests.decline(id, reason)?.title;
        self.record_request_action(context, actor, "decline_title_request", id, &title)
    }

    pub fn send_title_request(
        &self,
        context: &ActionContext,
        actor: &ActorContext,
        id: &str,
    ) -> Result<()> {
        self.owner_changes(context, actor, "send_title_request")?;
        let title = self.requests.send_again(id)?.title;
        self.record_request_action(context, actor, "send_title_request", id, &title)
    }

    /// Tells everybody that a title is here, for one VOLT couldn't recognise.
    pub fn finish_title_request(
        &self,
        context: &ActionContext,
        actor: &ActorContext,
        id: &str,
    ) -> Result<()> {
        self.owner_changes(context, actor, "finish_title_request")?;
        let title = self.requests.mark_arrived(id)?.title;
        self.record_request_action(context, actor, "finish_title_request", id, &title)
    }

    pub fn remove_title_request(
        &self,
        context: &ActionContext,
        actor: &ActorContext,
        id: &str,
    ) -> Result<()> {
        self.owner_changes(context, actor, "remove_title_request")?;
        let title = self.requests.remove(id)?.title;
        self.record_request_action(context, actor, "remove_title_request", id, &title)
    }

    pub fn set_accepting_title_requests(
        &self,
        context: &ActionContext,
        actor: &ActorContext,
        accepting: bool,
    ) -> Result<()> {
        self.owner_changes(context, actor, "set_title_requests")?;
        self.requests.set_accepting(accepting)?;
        let action = if accepting {
            "allow_title_requests"
        } else {
            "stop_title_requests"
        };
        self.record_request_action(context, actor, action, "title_requests", "")
    }

    /// Connects to a Radarr or Sonarr without saving it.
    pub async fn check_request_service(
        &self,
        actor: &ActorContext,
        input: &ServiceInput,
    ) -> Result<ServiceCheck> {
        self.ensure_owner(actor)?;
        self.requests.check_service(input).await
    }

    pub async fn save_request_service(
        &self,
        context: &ActionContext,
        actor: &ActorContext,
        input: &ServiceInput,
    ) -> Result<()> {
        self.owner_changes(context, actor, "link_request_service")?;
        self.requests.save_service(input).await?;
        let name = input.kind.service_name();
        self.record_request_action(context, actor, "link_request_service", name, name)
    }

    pub fn remove_request_service(
        &self,
        context: &ActionContext,
        actor: &ActorContext,
        kind: RequestKind,
    ) -> Result<()> {
        self.owner_changes(context, actor, "unlink_request_service")?;
        self.requests.remove_service(kind)?;
        let name = kind.service_name();
        self.record_request_action(context, actor, "unlink_request_service", name, name)
    }

    fn record_request_action(
        &self,
        context: &ActionContext,
        actor: &ActorContext,
        action: &str,
        id: &str,
        title: &str,
    ) -> Result<()> {
        let event = self.audit.record_event(
            context,
            INTEGRATION_CHANGED_TOPIC,
            &IntegrationChanged {
                integration: "title_requests".to_string(),
                change: action.to_string(),
            },
            AuditInsertRow {
                category: AuditCategory::Operations,
                action: action.to_string(),
                outcome: AuditOutcome::Succeeded,
                origin: context.origin,
                actor: AuditActorRef::from_actor(actor),
                resource: Some(AuditResourceRef {
                    kind: "title_request".to_string(),
                    id: id.to_string(),
                }),
                target: None,
                summary_json: json!({ "title": title }),
            },
        )?;
        self.event_bus
            .publish_committed(event)
            .map(drop)
            .map_err(|error| anyhow!(error.to_string()))
    }
}

fn requester(actor: &ActorContext) -> Result<UserId> {
    actor.user_id().context("Sign in to ask for titles.")
}
