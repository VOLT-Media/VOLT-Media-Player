use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, bail};
use serde::Serialize;
use uuid::Uuid;
use volt_model::events::envelope::EventEnvelope;
use volt_model::server_events::{
    RequestedTitle, TITLE_REQUEST_ARRIVED_TOPIC, TITLE_REQUEST_DECIDED_TOPIC,
    TITLE_REQUEST_SEND_FAILED_TOPIC, TITLE_REQUEST_WITHDRAWN_TOPIC, TITLE_REQUESTED_TOPIC,
    TitleRequestArrived, TitleRequestDecided, TitleRequestSendFailed, TitleRequestWithdrawn,
    TitleRequested,
};

use super::downloader::Service;
use super::{
    LinkedService, MAX_WAITING_PER_PERSON, RequestKind, RequestState, Requester, SendState,
    TitleRequest,
};
use crate::metadata::model::TitleRef;
use crate::persistence::event_store::insert_event_log_row_tx;
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{
    SqlArg, SqlExec, SqlRow, SqlRuntime, SqlTx, StoreDatastore, TxFuture,
};

const GONE: &str = "That request no longer exists.";

/// Files of a title that can be played now. `x` is the title's row in `metadata_external_refs`.
const PLAYABLE: &str = "((x.owner_kind = 'movie' AND EXISTS (
        SELECT 1 FROM media_sources s WHERE s.owner_kind = 'movie' AND s.owner_id = x.owner_id
           AND s.availability_status = 'available' AND s.probe_status = 'ready'))
    OR (x.owner_kind = 'series' AND EXISTS (
        SELECT 1 FROM episodes e JOIN media_sources s
            ON s.owner_kind = 'episode' AND s.owner_id = e.episode_id
         WHERE e.series_id = x.owner_id
           AND s.availability_status = 'available' AND s.probe_status = 'ready')))";

#[derive(Debug, Clone)]
pub(crate) struct NewRequest {
    pub user_id: String,
    pub kind: RequestKind,
    pub title: String,
    pub year: Option<i32>,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
    pub references: Vec<TitleRef>,
}

/// A title in a library that somebody is still waiting for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Found {
    pub request_id: String,
    pub user_id: String,
    pub item_ref: String,
    pub library_id: String,
}

/// An approved request on its way to Radarr or Sonarr.
#[derive(Debug, Clone)]
pub(super) struct Outgoing {
    pub request_id: String,
    pub kind: RequestKind,
    pub references: Vec<TitleRef>,
    pub attempts: i64,
}

#[derive(Debug, Clone)]
pub(super) struct SendResult {
    pub state: SendState,
    pub note: Option<String>,
    pub next_at_ms: Option<i64>,
}

#[derive(Clone)]
pub(super) struct RequestStore {
    datastore: StoreDatastore,
}

fn text(value: impl ToString) -> SqlArg {
    SqlArg::Text(value.to_string())
}

fn or_null(value: Option<String>) -> SqlArg {
    SqlArg::OptText(value)
}

async fn event<T: Serialize>(
    tx: &mut SqlTx<'_>,
    topic: &str,
    payload: &T,
) -> Result<EventEnvelope> {
    insert_event_log_row_tx(tx, topic.to_string(), None, serde_json::to_value(payload)?).await
}

/// The title and state of a request.
async fn load(
    tx: &mut SqlTx<'_>,
    id: &str,
) -> Result<(RequestedTitle, RequestState, Option<SendState>)> {
    let row = SqlRuntime::fetch_optional(
        SqlExec::Tx(tx),
        "SELECT title, year, state, send_state FROM title_requests WHERE request_id = {}",
        &[text(id)],
    )
    .await?
    .context(GONE)?;
    Ok((
        RequestedTitle {
            request_id: id.to_string(),
            title: row.text("title")?,
            year: year(&row)?,
        },
        RequestState::parse(&row.text("state")?),
        row.opt_text("send_state")?.as_deref().map(SendState::parse),
    ))
}

async fn people_of(tx: &mut SqlTx<'_>, id: &str) -> Result<Vec<String>> {
    SqlRuntime::fetch_all(
        SqlExec::Tx(tx),
        "SELECT user_id FROM title_request_people WHERE request_id = {} ORDER BY asked_at_ms",
        &[text(id)],
    )
    .await?
    .iter()
    .map(|row| row.text("user_id"))
    .collect()
}

fn year(row: &SqlRow) -> Result<Option<i32>> {
    Ok(row
        .opt_i64("year")?
        .and_then(|year| i32::try_from(year).ok()))
}

impl RequestStore {
    pub fn new(datastore: StoreDatastore) -> Self {
        Self { datastore }
    }

    fn write<T, F>(&self, name: &'static str, op: F) -> Result<T>
    where
        T: Send + 'static,
        F: for<'tx, 'db> Fn(&'tx mut SqlTx<'db>) -> TxFuture<'tx, T> + Send + Sync + 'static,
    {
        let datastore = self.datastore.clone();
        wait_for_sql(async move { SqlRuntime::run_in_transaction(&datastore, name, op).await })
    }

    fn execute(&self, name: &'static str, sql: &'static str, args: Vec<SqlArg>) -> Result<u64> {
        self.write(name, move |tx| {
            let args = args.clone();
            Box::pin(async move { tx.execute(sql, &args).await })
        })
    }

    fn read(&self, sql: String, args: Vec<SqlArg>) -> Result<Vec<SqlRow>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move { SqlRuntime::fetch_all(datastore.read_exec(), &sql, &args).await })
    }

    /// Everything, or what one person asked for. The newest change comes first.
    pub fn list(&self, user: Option<&str>) -> Result<Vec<TitleRequest>> {
        let (filter, args) = match user {
            Some(user) => (
                "WHERE EXISTS (SELECT 1 FROM title_request_people mine
                    WHERE mine.request_id = r.request_id AND mine.user_id = {})",
                vec![text(user)],
            ),
            None => ("", Vec::new()),
        };
        let mut people = BTreeMap::<String, Vec<Requester>>::new();
        for row in self.read(
            format!(
                "SELECT r.request_id, p.user_id, u.display_name, p.asked_at_ms, p.item_id, p.arrived_at_ms
                   FROM title_requests r
                   JOIN title_request_people p ON p.request_id = r.request_id
                   JOIN users u ON u.user_id = p.user_id
                 {filter} ORDER BY p.asked_at_ms, p.user_id"
            ),
            args.clone(),
        )? {
            people.entry(row.text("request_id")?).or_default().push(Requester {
                user_id: row.text("user_id")?,
                name: row.text("display_name")?,
                asked_at_ms: row.i64("asked_at_ms")?,
                arrived: row.opt_i64("arrived_at_ms")?.is_some(),
                item_id: row.opt_text("item_id")?,
                cannot_see_it: false,
            });
        }
        self.read(
            format!("SELECT r.* FROM title_requests r {filter} ORDER BY r.updated_at_ms DESC, r.request_id DESC"),
            args,
        )?
        .iter()
        .map(|row| {
            let id = row.text("request_id")?;
            Ok(TitleRequest {
                kind: RequestKind::parse(&row.text("kind")?),
                title: row.text("title")?,
                year: year(row)?,
                overview: row.opt_text("overview")?,
                poster_url: row.opt_text("poster_url")?,
                state: RequestState::parse(&row.text("state")?),
                reason: row.opt_text("reason")?,
                send_state: row.opt_text("send_state")?.as_deref().map(SendState::parse),
                send_note: row.opt_text("send_note")?,
                next_send_at_ms: row.opt_i64("next_send_at_ms")?,
                created_at_ms: row.i64("created_at_ms")?,
                updated_at_ms: row.i64("updated_at_ms")?,
                people: people.remove(&id).unwrap_or_default(),
                id,
            })
        })
        .collect()
    }

    /// The ids and states of what `user` asked for, by reference.
    pub fn asked_by(
        &self,
        user: &str,
        kind: RequestKind,
    ) -> Result<BTreeMap<TitleRef, (String, RequestState)>> {
        self.read(
            "SELECT f.namespace, f.value, r.request_id, r.state FROM title_request_people p
               JOIN title_requests r ON r.request_id = p.request_id
               JOIN title_request_refs f ON f.request_id = r.request_id
              WHERE p.user_id = {} AND r.kind = {}"
                .into(),
            vec![text(user), text(kind.as_str())],
        )?
        .iter()
        .map(|row| {
            Ok((
                TitleRef::new(row.text("namespace")?, row.text("value")?),
                (
                    row.text("request_id")?,
                    RequestState::parse(&row.text("state")?),
                ),
            ))
        })
        .collect()
    }

    /// Playable titles with one of these ids, as pairs of the id and the title.
    pub fn in_libraries(
        &self,
        kind: RequestKind,
        references: &[TitleRef],
    ) -> Result<Vec<(TitleRef, String)>> {
        if references.is_empty() {
            return Ok(Vec::new());
        }
        let wanted = vec!["(x.namespace = {} AND x.value = {})"; references.len()].join(" OR ");
        let mut args = vec![text(kind.as_str())];
        for reference in references {
            args.extend([text(&reference.namespace), text(&reference.value)]);
        }
        self.read(
            format!(
                "SELECT x.namespace, x.value, x.owner_id FROM metadata_external_refs x
                  WHERE x.owner_kind = {{}} AND ({wanted}) AND {PLAYABLE} ORDER BY x.owner_id"
            ),
            args,
        )?
        .iter()
        .map(|row| {
            Ok((
                TitleRef::new(row.text("namespace")?, row.text("value")?),
                row.text("owner_id")?,
            ))
        })
        .collect()
    }

    /// Adds a request, or adds the person to one that others already made. The event is
    /// empty when they had asked before and nothing changed.
    pub fn ask(
        &self,
        wanted: NewRequest,
        in_library: bool,
        now_ms: i64,
    ) -> Result<(String, RequestState, Option<EventEnvelope>)> {
        self.write("ask_for_title", move |tx| {
            let wanted = wanted.clone();
            Box::pin(async move {
                let mut existing = None;
                for reference in &wanted.references {
                    let row = SqlRuntime::fetch_optional(
                        SqlExec::Tx(tx),
                        "SELECT request_id FROM title_request_refs
                          WHERE kind = {} AND namespace = {} AND value = {}",
                        &[text(wanted.kind.as_str()), text(&reference.namespace), text(&reference.value)],
                    )
                    .await?;
                    if let Some(row) = row {
                        existing = Some(row.text("request_id")?);
                        break;
                    }
                }
                let mut reopen = false;
                if let Some(id) = &existing {
                    let (_, state, _) = load(tx, id).await?;
                    let asked = people_of(tx, id).await?.contains(&wanted.user_id);
                    if asked && state == RequestState::Declined {
                        bail!("The server owner has already declined this.");
                    }
                    // It was here once and has been deleted since.
                    let gone = state == RequestState::Arrived && !in_library;
                    if asked && !gone {
                        return Ok((id.clone(), state, None));
                    }
                    reopen = gone || state == RequestState::Declined;
                }
                let waiting = SqlRuntime::fetch_optional(
                    SqlExec::Tx(tx),
                    "SELECT COUNT(*) AS waiting FROM title_request_people p
                       JOIN title_requests r ON r.request_id = p.request_id
                      WHERE p.user_id = {} AND r.state = 'waiting'",
                    &[text(&wanted.user_id)],
                )
                .await?
                .context("the count of requests is missing")?
                .i64("waiting")?;
                if waiting >= MAX_WAITING_PER_PERSON {
                    bail!("You already have {waiting} requests waiting. Wait for an answer, or withdraw one.");
                }
                let id = existing.clone().unwrap_or_else(|| Uuid::now_v7().to_string());
                if existing.is_none() {
                    tx.execute(
                        "INSERT INTO title_requests (request_id, kind, title, year, overview, poster_url,
                            state, created_at_ms, updated_at_ms)
                         VALUES ({}, {}, {}, {}, {}, {}, 'waiting', {}, {})",
                        &[
                            text(&id),
                            text(wanted.kind.as_str()),
                            text(&wanted.title),
                            SqlArg::OptI64(wanted.year.map(i64::from)),
                            or_null(wanted.overview.clone()),
                            or_null(wanted.poster_url.clone()),
                            SqlArg::I64(now_ms),
                            SqlArg::I64(now_ms),
                        ],
                    )
                    .await?;
                }
                for reference in &wanted.references {
                    tx.execute(
                        "INSERT INTO title_request_refs (kind, namespace, value, request_id)
                         VALUES ({}, {}, {}, {}) ON CONFLICT (kind, namespace, value) DO NOTHING",
                        &[
                            text(wanted.kind.as_str()),
                            text(&reference.namespace),
                            text(&reference.value),
                            text(&id),
                        ],
                    )
                    .await?;
                }
                if reopen {
                    tx.execute(
                        "UPDATE title_requests SET state = 'waiting', reason = NULL, send_state = NULL,
                            send_note = NULL, send_attempts = 0, next_send_at_ms = NULL
                          WHERE request_id = {}",
                        &[text(&id)],
                    )
                    .await?;
                    tx.execute(
                        "UPDATE title_request_people SET arrived_at_ms = NULL, item_id = NULL
                          WHERE request_id = {}",
                        &[text(&id)],
                    )
                    .await?;
                }
                tx.execute(
                    "INSERT INTO title_request_people (request_id, user_id, asked_at_ms) VALUES ({}, {}, {})
                     ON CONFLICT (request_id, user_id) DO UPDATE SET asked_at_ms = excluded.asked_at_ms",
                    &[text(&id), text(&wanted.user_id), SqlArg::I64(now_ms)],
                )
                .await?;
                tx.execute(
                    "UPDATE title_requests SET updated_at_ms = {} WHERE request_id = {}",
                    &[SqlArg::I64(now_ms), text(&id)],
                )
                .await?;
                let (request, state, _) = load(tx, &id).await?;
                if state == RequestState::Approved {
                    // The owner has already said yes.
                    return Ok((id, state, None));
                }
                let asked = TitleRequested { request, user_id: wanted.user_id };
                let event = event(tx, TITLE_REQUESTED_TOPIC, &asked).await?;
                Ok((id, state, Some(event)))
            })
        })
    }

    /// Takes a person off a request, and removes one that nobody else made.
    pub fn withdraw(&self, id: &str, user: &str) -> Result<Option<EventEnvelope>> {
        let (id, user) = (id.to_string(), user.to_string());
        self.write("withdraw_title_request", move |tx| {
            let (id, user) = (id.clone(), user.clone());
            Box::pin(async move {
                let (request, state, _) = load(tx, &id).await?;
                if !people_of(tx, &id).await?.contains(&user) {
                    bail!(GONE);
                }
                if state != RequestState::Waiting {
                    bail!("This request has already been answered.");
                }
                tx.execute(
                    "DELETE FROM title_request_people WHERE request_id = {} AND user_id = {}",
                    &[text(&id), text(&user)],
                )
                .await?;
                if !people_of(tx, &id).await?.is_empty() {
                    return Ok(None);
                }
                tx.execute(
                    "DELETE FROM title_requests WHERE request_id = {}",
                    &[text(&id)],
                )
                .await?;
                event(
                    tx,
                    TITLE_REQUEST_WITHDRAWN_TOPIC,
                    &TitleRequestWithdrawn { request },
                )
                .await
                .map(Some)
            })
        })
    }

    pub fn remove(&self, id: &str) -> Result<(RequestedTitle, EventEnvelope)> {
        let id = id.to_string();
        self.write("remove_title_request", move |tx| {
            let id = id.clone();
            Box::pin(async move {
                let (request, _, _) = load(tx, &id).await?;
                tx.execute(
                    "DELETE FROM title_requests WHERE request_id = {}",
                    &[text(&id)],
                )
                .await?;
                let withdrawn = TitleRequestWithdrawn { request };
                let event = event(tx, TITLE_REQUEST_WITHDRAWN_TOPIC, &withdrawn).await?;
                Ok((withdrawn.request, event))
            })
        })
    }

    pub fn decide(
        &self,
        id: &str,
        approved: bool,
        reason: Option<String>,
        send: bool,
        now_ms: i64,
    ) -> Result<(RequestedTitle, EventEnvelope)> {
        let id = id.to_string();
        self.write("decide_title_request", move |tx| {
            let (id, reason) = (id.clone(), reason.clone());
            Box::pin(async move {
                let (request, state, _) = load(tx, &id).await?;
                let undecided = state == RequestState::Waiting
                    || (approved && state == RequestState::Declined);
                if !undecided {
                    bail!("This request has already been answered.");
                }
                let next = if approved { RequestState::Approved } else { RequestState::Declined };
                let send = approved && send;
                tx.execute(
                    "UPDATE title_requests SET state = {}, reason = {}, send_state = {}, send_note = NULL,
                        send_attempts = 0, next_send_at_ms = {}, updated_at_ms = {} WHERE request_id = {}",
                    &[
                        text(next.as_str()),
                        or_null(reason.clone()),
                        or_null(send.then(|| SendState::Waiting.as_str().to_string())),
                        SqlArg::OptI64(send.then_some(now_ms)),
                        SqlArg::I64(now_ms),
                        text(&id),
                    ],
                )
                .await?;
                let decided = TitleRequestDecided {
                    request,
                    approved,
                    reason,
                    user_ids: people_of(tx, &id).await?,
                };
                let event = event(tx, TITLE_REQUEST_DECIDED_TOPIC, &decided).await?;
                Ok((decided.request, event))
            })
        })
    }

    /// Passes an approved request on, for the first time or again.
    pub fn send_again(&self, id: &str, now_ms: i64) -> Result<RequestedTitle> {
        let id = id.to_string();
        self.write("send_title_request", move |tx| {
            let id = id.clone();
            Box::pin(async move {
                let (request, state, sent) = load(tx, &id).await?;
                if state != RequestState::Approved || sent == Some(SendState::Sent) {
                    bail!("Only an approved request that hasn’t been sent yet can be sent.");
                }
                tx.execute(
                    "UPDATE title_requests SET send_state = 'waiting', send_note = NULL, send_attempts = 0,
                        next_send_at_ms = {} WHERE request_id = {}",
                    &[SqlArg::I64(now_ms), text(&id)],
                )
                .await?;
                Ok(request)
            })
        })
    }

    /// The people who are still waiting for a title that is in a library by now.
    pub fn found(&self) -> Result<Vec<Found>> {
        self.read(
            format!(
                "SELECT DISTINCT r.request_id, r.kind, p.user_id, x.owner_id,
                        COALESCE(m.library_root_id, t.library_root_id) AS library_root_id
                   FROM title_requests r
                   JOIN title_request_people p ON p.request_id = r.request_id AND p.arrived_at_ms IS NULL
                   JOIN title_request_refs f ON f.request_id = r.request_id
                   JOIN metadata_external_refs x
                     ON x.owner_kind = r.kind AND x.namespace = f.namespace AND x.value = f.value
                   LEFT JOIN movies m ON r.kind = 'movie' AND m.movie_id = x.owner_id
                   LEFT JOIN series t ON r.kind = 'series' AND t.series_id = x.owner_id
                  WHERE r.state <> 'declined' AND {PLAYABLE}
                    AND (m.movie_id IS NOT NULL OR t.series_id IS NOT NULL)
                  ORDER BY r.request_id, x.owner_id, p.user_id"
            ),
            Vec::new(),
        )?
        .iter()
        .map(|row| {
            Ok(Found {
                request_id: row.text("request_id")?,
                user_id: row.text("user_id")?,
                item_ref: format!("{}:{}", row.text("kind")?, row.text("owner_id")?),
                library_id: row.text("library_root_id")?,
            })
        })
        .collect()
    }

    /// Records that these people have their title. Empty when they already knew.
    pub fn arrived(
        &self,
        id: &str,
        users: Vec<String>,
        item_ref: Option<String>,
        library_id: Option<String>,
        now_ms: i64,
    ) -> Result<Option<(RequestedTitle, EventEnvelope)>> {
        let id = id.to_string();
        self.write("title_request_arrived", move |tx| {
            let (id, users, item_ref, library_id) = (
                id.clone(),
                users.clone(),
                item_ref.clone(),
                library_id.clone(),
            );
            Box::pin(async move {
                let item_id = item_ref
                    .as_deref()
                    .and_then(|item| item.split_once(':'))
                    .map(|(_, id)| id.to_string());
                let mut told = Vec::new();
                for user in users {
                    let changed = tx
                        .execute(
                            "UPDATE title_request_people SET arrived_at_ms = {}, item_id = {}
                              WHERE request_id = {} AND user_id = {} AND arrived_at_ms IS NULL",
                            &[
                                SqlArg::I64(now_ms),
                                or_null(item_id.clone()),
                                text(&id),
                                text(&user),
                            ],
                        )
                        .await?;
                    if changed > 0 {
                        told.push(user);
                    }
                }
                if told.is_empty() {
                    return Ok(None);
                }
                // Nothing is left to do in Radarr or Sonarr either.
                tx.execute(
                    "UPDATE title_requests SET state = 'arrived', updated_at_ms = {},
                        send_state = CASE WHEN send_state = 'sent' THEN send_state ELSE NULL END,
                        send_note = NULL, next_send_at_ms = NULL WHERE request_id = {}",
                    &[SqlArg::I64(now_ms), text(&id)],
                )
                .await?;
                let (request, _, _) = load(tx, &id).await?;
                let arrived = TitleRequestArrived {
                    request,
                    item_ref,
                    library_root_id: library_id,
                    user_ids: told,
                };
                let event = event(tx, TITLE_REQUEST_ARRIVED_TOPIC, &arrived).await?;
                Ok(Some((arrived.request, event)))
            })
        })
    }

    /// Requests of people who are no longer here.
    pub fn remove_orphans(&self) -> Result<()> {
        self.execute(
            "remove_orphaned_title_requests",
            "DELETE FROM title_requests WHERE NOT EXISTS (
                SELECT 1 FROM title_request_people p WHERE p.request_id = title_requests.request_id)",
            Vec::new(),
        )
        .map(drop)
    }

    pub fn due(&self, now_ms: i64) -> Result<Vec<Outgoing>> {
        self.read(
            "SELECT request_id, kind, send_attempts FROM title_requests
              WHERE send_state = 'waiting' AND state = 'approved' AND next_send_at_ms <= {}
              ORDER BY next_send_at_ms, request_id"
                .into(),
            vec![SqlArg::I64(now_ms)],
        )?
        .iter()
        .map(|row| {
            let id = row.text("request_id")?;
            Ok(Outgoing {
                kind: RequestKind::parse(&row.text("kind")?),
                attempts: row.i64("send_attempts")?,
                references: self
                    .read(
                        "SELECT namespace, value FROM title_request_refs WHERE request_id = {}"
                            .into(),
                        vec![text(&id)],
                    )?
                    .iter()
                    .map(|row| Ok(TitleRef::new(row.text("namespace")?, row.text("value")?)))
                    .collect::<Result<_>>()?,
                request_id: id,
            })
        })
        .collect()
    }

    pub fn finish_send(
        &self,
        outgoing: &Outgoing,
        result: SendResult,
    ) -> Result<Option<EventEnvelope>> {
        let outgoing = outgoing.clone();
        self.write("finish_title_request_send", move |tx| {
            let (outgoing, result) = (outgoing.clone(), result.clone());
            Box::pin(async move {
                let changed = tx
                    .execute(
                        "UPDATE title_requests SET send_state = {}, send_note = {}, send_attempts = {},
                            next_send_at_ms = {}
                          WHERE request_id = {} AND send_state = 'waiting' AND state = 'approved'",
                        &[
                            text(result.state.as_str()),
                            or_null(result.note.clone()),
                            SqlArg::I64(outgoing.attempts + 1),
                            SqlArg::OptI64(result.next_at_ms),
                            text(&outgoing.request_id),
                        ],
                    )
                    .await?;
                if changed == 0 || result.state != SendState::Failed {
                    return Ok(None);
                }
                let (request, _, _) = load(tx, &outgoing.request_id).await?;
                let failed = TitleRequestSendFailed {
                    request,
                    service: outgoing.kind.service_name().to_string(),
                    message: result.note.unwrap_or_default(),
                };
                event(tx, TITLE_REQUEST_SEND_FAILED_TOPIC, &failed).await.map(Some)
            })
        })
    }

    pub fn services(&self) -> Result<Vec<Service>> {
        self.read(
            "SELECT * FROM title_request_services ORDER BY kind".into(),
            Vec::new(),
        )?
        .iter()
        .map(|row| {
            Ok(Service {
                api_key: row.text("api_key")?,
                link: LinkedService {
                    kind: RequestKind::parse(&row.text("kind")?),
                    url: row.text("url")?,
                    allow_home_network: row.i64("allow_home_network")? != 0,
                    quality_profile_id: row.i64("quality_profile_id")?,
                    root_folder: row.text("root_folder")?,
                    monitor: row.text("monitor")?,
                    search_now: row.i64("search_now")? != 0,
                },
            })
        })
        .collect()
    }

    pub fn service(&self, kind: RequestKind) -> Result<Option<Service>> {
        Ok(self
            .services()?
            .into_iter()
            .find(|service| service.link.kind == kind))
    }

    pub fn save_service(&self, service: Service, now_ms: i64) -> Result<()> {
        let Service { link, api_key } = service;
        self.execute(
            "save_title_request_service",
            "INSERT INTO title_request_services (kind, url, api_key, allow_home_network,
                quality_profile_id, root_folder, monitor, search_now, updated_at_ms)
             VALUES ({}, {}, {}, {}, {}, {}, {}, {}, {})
             ON CONFLICT (kind) DO UPDATE SET
                url = excluded.url, api_key = excluded.api_key,
                allow_home_network = excluded.allow_home_network,
                quality_profile_id = excluded.quality_profile_id, root_folder = excluded.root_folder,
                monitor = excluded.monitor, search_now = excluded.search_now,
                updated_at_ms = excluded.updated_at_ms",
            vec![
                text(link.kind.as_str()),
                text(link.url),
                text(api_key),
                SqlArg::I64(link.allow_home_network.into()),
                SqlArg::I64(link.quality_profile_id),
                text(link.root_folder),
                text(link.monitor),
                SqlArg::I64(link.search_now.into()),
                SqlArg::I64(now_ms),
            ],
        )
        .map(drop)
    }

    pub fn remove_service(&self, kind: RequestKind) -> Result<()> {
        self.execute(
            "remove_title_request_service",
            "DELETE FROM title_request_services WHERE kind = {}",
            vec![text(kind.as_str())],
        )
        .map(drop)
    }

    pub fn people_waiting(&self, id: &str) -> Result<BTreeSet<String>> {
        self.read(
            "SELECT user_id FROM title_request_people WHERE request_id = {} AND arrived_at_ms IS NULL".into(),
            vec![text(id)],
        )?
        .iter()
        .map(|row| row.text("user_id"))
        .collect()
    }
}
