//! Stored data behind the "Titles & artwork" page and the cast lists.

use std::collections::BTreeMap;

use anyhow::{Context, Result};
use volt_model::common::time::TimestampMs;
use volt_model::identity::ids::LibraryId;
use volt_model::library::LibraryItemKind;

use super::model::{TitleKind, TitleRef};
use super::tmdb::{TmdbCredit, TmdbPerson};
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{
    SqlArg, SqlExec, SqlRow, SqlRuntime, SqlTx, StoreDatastore, TxFuture,
};
use crate::text_search::fold;

/// Libraries whose files are never looked up in a film or TV database.
const UNMATCHED_COLLECTIONS: &str = "'youtube', 'music', 'games', 'books', 'photos', 'homevideos'";

#[derive(Debug, Clone)]
pub struct TitleStore {
    datastore: StoreDatastore,
}

/// Which titles the admin page lists.
#[derive(Debug, Clone, Default)]
pub struct AdminTitleFilter {
    pub search: Option<String>,
    /// The libraries to look in. None are searched when this is empty.
    pub library_ids: Vec<LibraryId>,
    pub kind: Option<TitleKind>,
    pub needs_match: bool,
    pub limit: u32,
    pub offset: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdminTitleRow {
    pub kind: TitleKind,
    pub id: String,
    pub library_id: LibraryId,
    pub library_name: String,
    pub title: String,
    pub year: Option<u16>,
    pub poster_url: Option<String>,
    pub provider: Option<String>,
    /// The admin chose to keep the file's own details.
    pub uses_file_details: bool,
}

#[derive(Debug, Clone, Default)]
pub struct AdminTitlePage {
    pub total: u64,
    pub items: Vec<AdminTitleRow>,
}

/// A title whose cast has to be fetched, with its known ids.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditTarget {
    pub kind: TitleKind,
    pub id: String,
    pub references: Vec<TitleRef>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonRecord {
    pub id: String,
    pub tmdb_id: i64,
    pub name: String,
    pub biography: Option<String>,
    pub profile_path: Option<String>,
    pub birthday: Option<String>,
    pub deathday: Option<String>,
    pub birthplace: Option<String>,
    pub details_fetched_at_ms: Option<u64>,
}

/// Just enough of a person to find them by name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonName {
    pub id: String,
    pub name: String,
    pub has_photo: bool,
    pub credits: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitleCredit {
    pub person: PersonRecord,
    pub cast: bool,
    pub character: Option<String>,
    pub job: Option<String>,
    pub position: u32,
}

/// One title a person worked on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonTitle {
    pub kind: TitleKind,
    pub id: String,
    pub character: Option<String>,
    pub job: Option<String>,
}

fn text(value: impl ToString) -> SqlArg {
    SqlArg::Text(value.to_string())
}

fn integer(value: u64) -> SqlArg {
    SqlArg::I64(i64::try_from(value).unwrap_or(i64::MAX))
}

fn kind_name(kind: TitleKind) -> &'static str {
    LibraryItemKind::from(kind).as_str()
}

fn read_kind(row: &SqlRow, column: &str) -> Result<TitleKind> {
    Ok(match row.text(column)?.as_str() {
        "movie" => TitleKind::Movie,
        _ => TitleKind::Series,
    })
}

const PERSON_COLUMNS: &str = "p.person_id, p.tmdb_id, p.name, p.biography, p.profile_path,
    p.birthday, p.deathday, p.birthplace, p.details_fetched_at_ms";

fn read_person(row: &SqlRow) -> Result<PersonRecord> {
    Ok(PersonRecord {
        id: row.text("person_id")?,
        tmdb_id: row.i64("tmdb_id")?,
        name: row.text("name")?,
        biography: row.opt_text("biography")?,
        profile_path: row.opt_text("profile_path")?,
        birthday: row.opt_text("birthday")?,
        deathday: row.opt_text("deathday")?,
        birthplace: row.opt_text("birthplace")?,
        details_fetched_at_ms: row
            .opt_i64("details_fetched_at_ms")?
            .and_then(|value| u64::try_from(value).ok()),
    })
}

fn person_id(tmdb_id: i64) -> String {
    format!("tmdb-{tmdb_id}")
}

impl TitleStore {
    pub(crate) fn new(datastore: StoreDatastore) -> Self {
        Self { datastore }
    }

    fn read(&self, sql: impl Into<String>, args: Vec<SqlArg>) -> Result<Vec<SqlRow>> {
        let sql = sql.into();
        let datastore = self.datastore.clone();
        wait_for_sql(async move { SqlRuntime::fetch_all(datastore.read_exec(), &sql, &args).await })
    }

    fn transaction<T, F>(&self, name: &'static str, action: F) -> Result<T>
    where
        T: Send + 'static,
        F: for<'a, 'db> Fn(&'a mut SqlTx<'db>) -> TxFuture<'a, T> + Send + Sync + 'static,
    {
        let datastore = self.datastore.clone();
        wait_for_sql(async move { SqlRuntime::run_in_transaction(&datastore, name, action).await })
    }

    pub(super) fn provider_credential(&self, provider: &str) -> Result<Option<String>> {
        self.read(
            "select credential from metadata_provider_credentials where provider_key = {}",
            vec![text(provider)],
        )?
        .first()
        .map(|row| row.text("credential"))
        .transpose()
    }

    pub(super) fn save_provider_credential(
        &self,
        provider: &str,
        credential: Option<&str>,
    ) -> Result<()> {
        let provider = provider.to_string();
        let credential = credential.map(str::to_string);
        self.transaction("save_provider_credential", move |tx| {
            let provider = provider.clone();
            let credential = credential.clone();
            Box::pin(async move {
                let (sql, args) = match credential {
                    Some(credential) => (
                        "insert into metadata_provider_credentials
                            (provider_key, credential, updated_at_ms) values ({}, {}, {})
                         on conflict(provider_key) do update
                         set credential = excluded.credential,
                             updated_at_ms = excluded.updated_at_ms",
                        vec![
                            text(provider),
                            text(credential),
                            integer(TimestampMs::now().0),
                        ],
                    ),
                    None => (
                        "delete from metadata_provider_credentials where provider_key = {}",
                        vec![text(provider)],
                    ),
                };
                SqlRuntime::execute(SqlExec::Tx(tx), sql, &args).await?;
                Ok(())
            })
        })
    }

    /// Lists the films and shows that have files, with their match state.
    pub fn admin_titles(&self, filter: &AdminTitleFilter) -> Result<AdminTitlePage> {
        let titles = "select 'movie' as kind, m.movie_id as title_id, m.library_root_id, m.title,
                    coalesce(m.sort_title, m.title) as sort_key, m.release_year as title_year,
                    m.poster_url, m.metadata_provider
               from movies m
              where exists (select 1 from media_sources s where s.owner_kind = 'movie'
                        and s.owner_id = m.movie_id and s.availability_status = 'available')
             union all
             select 'series' as kind, t.series_id as title_id, t.library_root_id, t.title,
                    coalesce(t.sort_title, t.title) as sort_key, t.year as title_year,
                    t.poster_url, t.metadata_provider
               from series t
              where exists (select 1 from episodes e join media_sources s
                         on s.owner_kind = 'episode' and s.owner_id = e.episode_id
                      where e.series_id = t.series_id and s.availability_status = 'available')";
        let mut conditions = vec![format!(
            "coalesce(r.collection_type, '') not in ({UNMATCHED_COLLECTIONS})"
        )];
        let mut args = Vec::new();
        let typed = filter.search.as_deref().map(str::trim).filter(|typed| !typed.is_empty());
        if filter.library_ids.is_empty() {
            return Ok(AdminTitlePage::default());
        }
        conditions.push(format!(
            "t.library_root_id in ({})",
            vec!["{}"; filter.library_ids.len()].join(", ")
        ));
        args.extend(filter.library_ids.iter().map(text));
        if let Some(kind) = filter.kind {
            conditions.push("t.kind = {}".to_string());
            args.push(text(kind_name(kind)));
        }
        if filter.needs_match {
            conditions.push(
                "t.metadata_provider is null and coalesce(o.match_namespace, '') != 'none'"
                    .to_string(),
            );
        }
        let from = format!(
            "from ({titles}) t
             join library_roots r on r.library_root_id = t.library_root_id
             left join title_metadata_overrides o
                    on o.owner_kind = t.kind and o.owner_id = t.title_id
             where {}",
            conditions.join(" and ")
        );
        let rows = format!(
            "select t.kind, t.title_id, t.library_root_id, r.name as library_name, t.title,
                    t.title_year, t.poster_url, t.metadata_provider, o.match_namespace
             {from}
             order by lower(t.sort_key), t.title_id"
        );
        let (total, rows) = if let Some(typed) = typed {
            // SQLite and PostgreSQL compare accents differently, so names are compared here.
            let typed = fold(typed);
            let mut found = Vec::new();
            for row in self.read(rows, args)? {
                if !typed.is_empty() && fold(&row.text("title")?).contains(&typed) {
                    found.push(row);
                }
            }
            let total = found.len() as u64;
            let page = found.into_iter().skip(filter.offset as usize).take(filter.limit as usize);
            (total, page.collect())
        } else {
            let total = self
                .read(format!("select count(*) as total {from}"), args.clone())?
                .first()
                .map(|row| row.i64("total"))
                .transpose()?
                .unwrap_or_default();
            args.push(SqlArg::I64(i64::from(filter.limit)));
            args.push(SqlArg::I64(i64::from(filter.offset)));
            let rows = self.read(format!("{rows} limit {{}} offset {{}}"), args)?;
            (u64::try_from(total).unwrap_or_default(), rows)
        };
        Ok(AdminTitlePage {
            total,
            items: rows
                .iter()
                .map(|row| {
                    Ok(AdminTitleRow {
                        kind: read_kind(row, "kind")?,
                        id: row.text("title_id")?,
                        library_id: row.text("library_root_id")?.parse()?,
                        library_name: row.text("library_name")?,
                        title: row.text("title")?,
                        year: row
                            .opt_i64("title_year")?
                            .and_then(|year| u16::try_from(year).ok()),
                        poster_url: row.opt_text("poster_url")?.filter(|url| !url.is_empty()),
                        provider: row.opt_text("metadata_provider")?,
                        uses_file_details: row.opt_text("match_namespace")?.as_deref()
                            == Some("none"),
                    })
                })
                .collect::<Result<_>>()?,
        })
    }

    /// Titles whose cast was never fetched or was fetched before `stale_before_ms`.
    pub(super) fn titles_needing_credits(
        &self,
        stale_before_ms: u64,
        limit: u32,
    ) -> Result<Vec<CreditTarget>> {
        let rows = self.read(
            "select r.owner_kind, r.owner_id, r.namespace, r.value
               from metadata_external_refs r
               join (
                    select distinct x.owner_kind, x.owner_id from metadata_external_refs x
                      left join title_credit_state c
                             on c.owner_kind = x.owner_kind and c.owner_id = x.owner_id
                     where x.owner_kind in ('movie', 'series')
                       and x.namespace in ('tmdb', 'imdb', 'tvdb')
                       and (c.fetched_at_ms is null or c.fetched_at_ms < {})
                     order by x.owner_kind, x.owner_id limit {}
               ) due on due.owner_kind = r.owner_kind and due.owner_id = r.owner_id
              order by r.owner_kind, r.owner_id",
            vec![integer(stale_before_ms), SqlArg::I64(i64::from(limit))],
        )?;
        let mut targets = BTreeMap::<(String, String), CreditTarget>::new();
        for row in &rows {
            let kind = read_kind(row, "owner_kind")?;
            let id = row.text("owner_id")?;
            targets
                .entry((row.text("owner_kind")?, id.clone()))
                .or_insert_with(|| CreditTarget {
                    kind,
                    id,
                    references: Vec::new(),
                })
                .references
                .push(TitleRef::new(row.text("namespace")?, row.text("value")?));
        }
        Ok(targets.into_values().collect())
    }

    pub(super) fn save_credits(&self, target: &CreditTarget, credits: &[TmdbCredit]) -> Result<()> {
        let target = target.clone();
        let credits = credits.to_vec();
        self.transaction("save_title_credits", move |tx| {
            let target = target.clone();
            let credits = credits.clone();
            Box::pin(async move { save_credits_tx(tx, &target, &credits).await })
        })
    }

    pub fn movie_genres(&self, id: &str) -> Result<Vec<String>> {
        self.read(
            "select genre from movie_genres where movie_id = {} order by position_index",
            vec![text(id)],
        )?
        .iter()
        .map(|row| row.text("genre"))
        .collect()
    }

    pub fn title_credits(&self, kind: TitleKind, id: &str) -> Result<Vec<TitleCredit>> {
        self.read(
            format!(
                "select {PERSON_COLUMNS}, c.credit_kind, c.character_name, c.job, c.position
                   from title_credits c join people p on p.person_id = c.person_id
                  where c.owner_kind = {{}} and c.owner_id = {{}}
                  order by c.credit_kind, c.position"
            ),
            vec![text(kind_name(kind)), text(id)],
        )?
        .iter()
        .map(|row| {
            Ok(TitleCredit {
                person: read_person(row)?,
                cast: row.text("credit_kind")? == "cast",
                character: row.opt_text("character_name")?,
                job: row.opt_text("job")?,
                position: u32::try_from(row.i64("position")?).unwrap_or_default(),
            })
        })
        .collect()
    }

    pub fn person(&self, id: &str) -> Result<Option<PersonRecord>> {
        self.read(
            format!("select {PERSON_COLUMNS} from people p where p.person_id = {{}}"),
            vec![text(id)],
        )?
        .first()
        .map(read_person)
        .transpose()
    }

    /// Changes whenever someone is added, removed or renamed.
    pub(super) fn people_version(&self) -> Result<String> {
        let rows = self.read(
            "select count(*) as people, coalesce(max(updated_at_ms), 0) as updated from people",
            Vec::new(),
        )?;
        let row = rows.first().context("people could not be counted")?;
        Ok(format!("{}:{}", row.i64("people")?, row.i64("updated")?))
    }

    pub(super) fn people_names(&self) -> Result<Vec<PersonName>> {
        self.read(
            "select p.person_id, p.name, p.profile_path, count(c.person_id) as credits
               from people p join title_credits c on c.person_id = p.person_id
              group by p.person_id, p.name, p.profile_path",
            Vec::new(),
        )?
        .iter()
        .map(|row| {
            Ok(PersonName {
                id: row.text("person_id")?,
                name: row.text("name")?,
                has_photo: row.opt_text("profile_path")?.is_some(),
                credits: u64::try_from(row.i64("credits")?).unwrap_or_default(),
            })
        })
        .collect()
    }

    /// Pairs of a person and a title they worked on.
    pub(super) fn titles_of_people(&self, ids: &[&str]) -> Result<Vec<(String, String)>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let places = vec!["{}"; ids.len()].join(", ");
        self.read(
            format!("select person_id, owner_id from title_credits where person_id in ({places})"),
            ids.iter().map(text).collect(),
        )?
        .iter()
        .map(|row| Ok((row.text("person_id")?, row.text("owner_id")?)))
        .collect()
    }

    /// Every title in the library a person worked on. A person with several credits on a
    /// title is listed once, with the acting credit first.
    pub fn person_titles(&self, id: &str) -> Result<Vec<PersonTitle>> {
        let rows = self.read(
            "select owner_kind, owner_id, character_name, job from title_credits
              where person_id = {} order by owner_kind, owner_id, credit_kind, position",
            vec![text(id)],
        )?;
        let mut titles = Vec::<PersonTitle>::new();
        for row in &rows {
            let title = PersonTitle {
                kind: read_kind(row, "owner_kind")?,
                id: row.text("owner_id")?,
                character: row.opt_text("character_name")?,
                job: row.opt_text("job")?,
            };
            match titles.last_mut().filter(|last| last.id == title.id) {
                Some(last) => {
                    last.character = last.character.take().or(title.character);
                    last.job = last.job.take().or(title.job);
                }
                None => titles.push(title),
            }
        }
        Ok(titles)
    }

    pub(super) fn save_person_details(&self, id: &str, person: Option<&TmdbPerson>) -> Result<()> {
        let id = id.to_string();
        let person = person.cloned();
        self.transaction("save_person_details", move |tx| {
            let id = id.clone();
            let person = person.clone();
            Box::pin(async move {
                let now = integer(TimestampMs::now().0);
                let Some(person) = person else {
                    // TMDB no longer has this person: remember that instead of asking again.
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "update people set details_fetched_at_ms = {} where person_id = {}",
                        &[now, text(id)],
                    )
                    .await?;
                    return Ok(());
                };
                SqlRuntime::execute(
                    SqlExec::Tx(tx),
                    "update people set name = {}, biography = {},
                         profile_path = coalesce({}, profile_path), birthday = {}, deathday = {},
                         birthplace = {}, details_fetched_at_ms = {}, updated_at_ms = {}
                      where person_id = {}",
                    &[
                        text(person.name),
                        SqlArg::OptText(person.biography),
                        SqlArg::OptText(person.profile_path),
                        SqlArg::OptText(person.birthday),
                        SqlArg::OptText(person.deathday),
                        SqlArg::OptText(person.birthplace),
                        now.clone(),
                        now,
                        text(id),
                    ],
                )
                .await?;
                Ok(())
            })
        })
    }

    /// Queues files whose title has no match yet, for when a source becomes available.
    pub(crate) fn queue_unmatched_titles(&self) -> Result<u64> {
        self.transaction("queue_unmatched_titles", |tx| {
            Box::pin(async move {
                SqlRuntime::execute(
                    SqlExec::Tx(tx),
                    "update ingest_candidates set metadata_status = 'pending'
                      where metadata_status != 'pending' and ingest_status != 'unavailable'
                        and media_source_id in (
                          select s.media_source_id from media_sources s
                            join movies m on s.owner_kind = 'movie' and m.movie_id = s.owner_id
                           where m.metadata_provider is null
                          union all
                          select s.media_source_id from media_sources s
                            join episodes e on s.owner_kind = 'episode' and e.episode_id = s.owner_id
                           where e.metadata_provider is null)",
                    &[],
                )
                .await
            })
        })
    }
}

async fn save_credits_tx(
    tx: &mut SqlTx<'_>,
    target: &CreditTarget,
    credits: &[TmdbCredit],
) -> Result<()> {
    let owner = [text(kind_name(target.kind)), text(&target.id)];
    let now = integer(TimestampMs::now().0);
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "delete from title_credits where owner_kind = {} and owner_id = {}",
        &owner,
    )
    .await?;
    for (position, credit) in credits.iter().enumerate() {
        let person = person_id(credit.tmdb_person_id);
        SqlRuntime::execute(
            SqlExec::Tx(tx),
            "insert into people (person_id, tmdb_id, name, profile_path, updated_at_ms)
             values ({}, {}, {}, {}, {})
             on conflict(person_id) do update
             set name = excluded.name,
                 profile_path = coalesce(excluded.profile_path, people.profile_path),
                 updated_at_ms = excluded.updated_at_ms",
            &[
                text(&person),
                SqlArg::I64(credit.tmdb_person_id),
                text(&credit.name),
                SqlArg::OptText(credit.profile_path.clone()),
                now.clone(),
            ],
        )
        .await?;
        SqlRuntime::execute(
            SqlExec::Tx(tx),
            "insert into title_credits (owner_kind, owner_id, credit_kind, position, person_id,
                 character_name, job) values ({}, {}, {}, {}, {}, {}, {})",
            &[
                owner[0].clone(),
                owner[1].clone(),
                text(if credit.cast { "cast" } else { "crew" }),
                SqlArg::I64(i64::try_from(position)?),
                text(&person),
                SqlArg::OptText(credit.character.clone()),
                SqlArg::OptText(credit.job.clone()),
            ],
        )
        .await?;
    }
    let source = target
        .references
        .first()
        .map(|reference| format!("{}:{}", reference.namespace, reference.value))
        .context("title has no reference")?;
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "insert into title_credit_state (owner_kind, owner_id, source_ref, fetched_at_ms)
         values ({}, {}, {}, {})
         on conflict(owner_kind, owner_id) do update
         set source_ref = excluded.source_ref, fetched_at_ms = excluded.fetched_at_ms",
        &[owner[0].clone(), owner[1].clone(), text(source), now],
    )
    .await?;
    Ok(())
}
