//! Admin fixes to a title: the chosen match and the details that refreshes keep.

use std::collections::{BTreeSet, HashMap};

use anyhow::{Result, anyhow};
use volt_model::common::time::TimestampMs;
use volt_model::identity::ids::{LibraryId, MovieId, SeriesId};
use volt_model::library::LibraryItemKind;

use crate::library::record::IngestCandidateWithSourceRecord;
use crate::metadata::filename::{parse_media_path, split_movie_title_and_year};
use crate::metadata::matching::match_key;
use crate::metadata::model::{
    CandidateContext, LockedField, MetadataSeed, ResolvedEpisodeMetadata, ResolvedExternalRef,
    ResolvedMovieMetadata, ResolvedSeriesMetadata, TitleOverride, TitlePin, TitleRef,
};
use crate::persistence::sql::runtime::{SqlArg, SqlExec, SqlRow, SqlRuntime, SqlTx};

use super::metadata_ops::{load_episode, load_movie, load_season, load_series};
use super::rows::i64_from_u64;
use crate::library::record::{EpisodeRecord, MovieRecord, SeriesRecord};

/// Stored in `match_namespace` when a title keeps its file details.
const FILE_DETAILS: &str = "none";

fn text(value: impl ToString) -> SqlArg {
    SqlArg::Text(value.to_string())
}

fn map_override(row: &SqlRow) -> Result<TitleOverride> {
    let pin = match row.opt_text("match_namespace")? {
        Some(namespace) if namespace == FILE_DETAILS => Some(TitlePin::FileDetails),
        Some(namespace) => row
            .opt_text("match_value")?
            .map(|value| TitlePin::Title(TitleRef::new(namespace, value))),
        None => None,
    };
    Ok(TitleOverride {
        pin,
        locked: row
            .text("locked_fields")?
            .split(',')
            .filter_map(LockedField::parse)
            .collect(),
    })
}

pub(super) async fn load_override(
    exec: SqlExec<'_, '_>,
    owner_kind: LibraryItemKind,
    owner_id: &str,
) -> Result<TitleOverride> {
    Ok(SqlRuntime::fetch_optional(
        exec,
        "select match_namespace, match_value, locked_fields
           from title_metadata_overrides
          where owner_kind = {} and owner_id = {}",
        &[text(owner_kind.as_str()), text(owner_id)],
    )
    .await?
    .as_ref()
    .map(map_override)
    .transpose()?
    .unwrap_or_default())
}

pub(super) async fn save_override_tx(
    transaction: &mut SqlTx<'_>,
    owner_kind: LibraryItemKind,
    owner_id: &str,
    value: &TitleOverride,
) -> Result<()> {
    if value.pin.is_none() && value.locked.is_empty() {
        SqlRuntime::execute(
            SqlExec::Tx(transaction),
            "delete from title_metadata_overrides where owner_kind = {} and owner_id = {}",
            &[text(owner_kind.as_str()), text(owner_id)],
        )
        .await?;
        return Ok(());
    }
    let (namespace, reference) = match &value.pin {
        None => (None, None),
        Some(TitlePin::FileDetails) => (Some(FILE_DETAILS.to_string()), None),
        Some(TitlePin::Title(title)) => (Some(title.namespace.clone()), Some(title.value.clone())),
    };
    let locked = value
        .locked
        .iter()
        .map(|field| field.as_str())
        .collect::<Vec<_>>()
        .join(",");
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "insert into title_metadata_overrides
            (owner_kind, owner_id, match_namespace, match_value, locked_fields, updated_at_ms)
         values ({}, {}, {}, {}, {}, {})
         on conflict(owner_kind, owner_id) do update
         set match_namespace = excluded.match_namespace,
             match_value = excluded.match_value,
             locked_fields = excluded.locked_fields,
             updated_at_ms = excluded.updated_at_ms",
        &[
            text(owner_kind.as_str()),
            text(owner_id),
            SqlArg::OptText(namespace),
            SqlArg::OptText(reference),
            text(locked),
            SqlArg::I64(i64_from_u64(TimestampMs::now().0, "updated_at_ms")?),
        ],
    )
    .await?;
    Ok(())
}

/// Keeps `changed` fields from now on, except `released` ones, which refreshes own again.
pub(super) async fn lock_fields_tx(
    transaction: &mut SqlTx<'_>,
    owner_kind: LibraryItemKind,
    owner_id: &str,
    changed: impl IntoIterator<Item = LockedField>,
    released: &[LockedField],
) -> Result<()> {
    let existing = load_override(SqlExec::Tx(transaction), owner_kind, owner_id).await?;
    let mut updated = existing.clone();
    updated.locked.extend(changed);
    updated.locked.retain(|field| !released.contains(field));
    if updated != existing {
        save_override_tx(transaction, owner_kind, owner_id, &updated).await?;
    }
    Ok(())
}

pub(super) async fn load_refs_tx(
    transaction: &mut SqlTx<'_>,
    owner_kind: LibraryItemKind,
    owner_id: &str,
) -> Result<BTreeSet<(String, String)>> {
    SqlRuntime::fetch_all(
        SqlExec::Tx(transaction),
        "select namespace, value from metadata_external_refs
          where owner_kind = {} and owner_id = {}",
        &[text(owner_kind.as_str()), text(owner_id)],
    )
    .await?
    .iter()
    .map(|row| Ok((row.text("namespace")?, row.text("value")?)))
    .collect()
}

/// Lists the fields an edit really changed, so saving a form without touching
/// a field leaves that field to refreshes.
#[derive(Default)]
pub(super) struct ChangedFields(Vec<LockedField>);

impl ChangedFields {
    pub(super) fn note<T: PartialEq>(&mut self, field: LockedField, before: &T, after: &T) {
        if before != after {
            self.0.push(field);
        }
    }

    pub(super) fn into_vec(self) -> Vec<LockedField> {
        self.0
    }
}

pub(super) fn keep_locked_movie(
    metadata: &mut ResolvedMovieMetadata,
    existing: &MovieRecord,
    locked: &BTreeSet<LockedField>,
) {
    for field in locked {
        match field {
            LockedField::Title => metadata.title.clone_from(&existing.title),
            LockedField::SortTitle => metadata.sort_title.clone_from(&existing.sort_title),
            LockedField::Summary => metadata.summary.clone_from(&existing.summary),
            LockedField::Year => metadata.release_year = existing.release_year,
            LockedField::Poster => metadata.poster_url.clone_from(&existing.poster_url),
            _ => {}
        }
    }
}

pub(super) fn keep_locked_series(
    metadata: &mut ResolvedSeriesMetadata,
    existing: &SeriesRecord,
    locked: &BTreeSet<LockedField>,
) {
    for field in locked {
        match field {
            LockedField::Title => metadata.title.clone_from(&existing.title),
            LockedField::SortTitle => metadata.sort_title.clone_from(&existing.sort_title),
            LockedField::Summary => metadata.summary.clone_from(&existing.summary),
            LockedField::Year => metadata.year = existing.year,
            LockedField::AiredOn => metadata.first_aired_on.clone_from(&existing.first_aired_on),
            LockedField::Poster => metadata.poster_url.clone_from(&existing.poster_url),
            _ => {}
        }
    }
}

pub(super) fn keep_locked_episode(
    metadata: &mut ResolvedEpisodeMetadata,
    existing: &EpisodeRecord,
    locked: &BTreeSet<LockedField>,
) {
    for field in locked {
        match field {
            LockedField::Title => metadata.title.clone_from(&existing.title),
            LockedField::Summary => metadata.summary.clone_from(&existing.summary),
            LockedField::AiredOn => metadata.aired_on.clone_from(&existing.aired_on),
            _ => {}
        }
    }
}

/// Finds a title in the library that is the same database entry, so a second copy
/// joins it even when an admin renamed it.
pub(super) async fn find_owner_by_ref_tx(
    transaction: &mut SqlTx<'_>,
    owner_kind: LibraryItemKind,
    library_root_id: LibraryId,
    refs: &[ResolvedExternalRef],
) -> Result<Option<String>> {
    let (table, id_column) = match owner_kind {
        LibraryItemKind::Movie => ("movies", "movie_id"),
        LibraryItemKind::Series => ("series", "series_id"),
        _ => return Ok(None),
    };
    let sql = format!(
        "select t.{id_column} as title_id from {table} t
           join metadata_external_refs r on r.owner_id = t.{id_column} and r.owner_kind = {{}}
          where t.library_root_id = {{}} and r.namespace = {{}} and r.value = {{}}
          order by t.created_at_ms, t.{id_column} limit 1"
    );
    for reference in refs {
        let row = SqlRuntime::fetch_optional(
            SqlExec::Tx(transaction),
            &sql,
            &[
                text(owner_kind.as_str()),
                text(library_root_id),
                text(&reference.namespace),
                text(&reference.value),
            ],
        )
        .await?;
        if let Some(row) = row {
            return row.text("title_id").map(Some);
        }
    }
    Ok(None)
}

/// How a file name identifies its title: kind, comparable name and year.
type NameKey = (LibraryItemKind, String, Option<u16>);

fn name_key(relative_path: &str) -> Option<NameKey> {
    let (kind, title, year) = match parse_media_path(relative_path).ok()? {
        MetadataSeed::Movie(seed) => (LibraryItemKind::Movie, seed.title, seed.release_year),
        MetadataSeed::Episode(seed) => {
            let (title, year) = split_movie_title_and_year(&seed.series_title);
            (LibraryItemKind::Series, title, year)
        }
    };
    let key = match_key(&title);
    (!key.is_empty()).then_some((kind, key, year))
}

/// Titles an admin fixed in one library, by what their files are called. New files
/// with the same name join the fixed title instead of being searched again.
async fn fixed_titles_tx(
    transaction: &mut SqlTx<'_>,
    library_root_id: LibraryId,
) -> Result<HashMap<NameKey, String>> {
    let rows = SqlRuntime::fetch_all(
        SqlExec::Tx(transaction),
        "select o.owner_id as title_id, s.relative_path as relative_path
           from title_metadata_overrides o
           join media_sources s on s.owner_kind = 'movie' and s.owner_id = o.owner_id
          where o.owner_kind = 'movie' and s.library_root_id = {}
         union all
         select o.owner_id as title_id, s.relative_path as relative_path
           from title_metadata_overrides o
           join episodes e on e.series_id = o.owner_id
           join media_sources s on s.owner_kind = 'episode' and s.owner_id = e.episode_id
          where o.owner_kind = 'series' and s.library_root_id = {}",
        &[text(library_root_id), text(library_root_id)],
    )
    .await?;
    let mut titles = HashMap::new();
    for row in &rows {
        if let Some(key) = name_key(&row.text("relative_path")?) {
            titles.entry(key).or_insert(row.text("title_id")?);
        }
    }
    Ok(titles)
}

#[derive(Clone, Default)]
struct TitleState {
    provider: Option<String>,
    pin: Option<TitlePin>,
}

async fn title_state_tx(
    transaction: &mut SqlTx<'_>,
    kind: LibraryItemKind,
    id: &str,
) -> Result<TitleState> {
    let provider = match kind {
        LibraryItemKind::Movie => load_movie(SqlExec::Tx(transaction), id.parse::<MovieId>()?)
            .await?
            .and_then(|movie| movie.metadata_provider),
        _ => load_series(SqlExec::Tx(transaction), id.parse::<SeriesId>()?)
            .await?
            .and_then(|series| series.metadata_provider),
    };
    let pin = load_override(SqlExec::Tx(transaction), kind, id).await?.pin;
    Ok(TitleState { provider, pin })
}

pub(super) async fn candidate_contexts_tx(
    transaction: &mut SqlTx<'_>,
    candidates: &[IngestCandidateWithSourceRecord],
) -> Result<Vec<CandidateContext>> {
    let mut states = HashMap::<String, TitleState>::new();
    let mut fixed = HashMap::<LibraryId, HashMap<NameKey, String>>::new();
    let mut contexts = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        let source = &candidate.source;
        let mut context = CandidateContext::default();
        let mut kind = LibraryItemKind::Movie;
        match (source.owner_kind, source.owner_id.as_deref()) {
            (Some(LibraryItemKind::Movie), Some(id)) => context.title_id = Some(id.to_string()),
            (Some(LibraryItemKind::Episode), Some(id)) => {
                kind = LibraryItemKind::Series;
                if let Some(episode) = load_episode(SqlExec::Tx(transaction), id.parse()?).await? {
                    context.title_id = Some(episode.series_id.to_string());
                    let locked =
                        load_override(SqlExec::Tx(transaction), LibraryItemKind::Episode, id)
                            .await?
                            .locked;
                    if locked.contains(&LockedField::Number) {
                        let season = load_season(SqlExec::Tx(transaction), episode.season_id)
                            .await?
                            .ok_or_else(|| anyhow!("episode season not found"))?;
                        context.episode_number =
                            Some((season.season_number, episode.episode_number));
                    }
                }
            }
            _ => {
                if let std::collections::hash_map::Entry::Vacant(entry) =
                    fixed.entry(source.library_root_id)
                {
                    entry.insert(fixed_titles_tx(transaction, source.library_root_id).await?);
                }
                if let Some(key) = name_key(&source.relative_path) {
                    kind = key.0;
                    context.title_id = fixed
                        .get(&source.library_root_id)
                        .and_then(|titles| titles.get(&key))
                        .cloned();
                }
            }
        }
        if let Some(id) = context.title_id.clone() {
            let state = match states.get(&id) {
                Some(state) => state.clone(),
                None => {
                    let state = title_state_tx(transaction, kind, &id).await?;
                    states.insert(id, state.clone());
                    state
                }
            };
            context.provider = state.provider;
            context.pin = state.pin;
        }
        contexts.push(context);
    }
    Ok(contexts)
}

/// Clears what an earlier match left behind and queues the title's files, so the
/// next pass fills it in from the chosen match.
pub(super) async fn reset_title_tx(
    transaction: &mut SqlTx<'_>,
    owner_kind: LibraryItemKind,
    owner_id: &str,
    pin: Option<TitlePin>,
) -> Result<()> {
    let id = [text(owner_id)];
    let title_override = TitleOverride {
        pin,
        locked: BTreeSet::new(),
    };
    save_override_tx(transaction, owner_kind, owner_id, &title_override).await?;
    let statements: &[&str] = match owner_kind {
        LibraryItemKind::Movie => &[
            "update movies set metadata_enrichment_state = 'local_fallback',
                 metadata_provider = null, poster_url = null where movie_id = {}",
            "update ingest_candidates set metadata_status = 'pending'
              where ingest_status != 'unavailable' and media_source_id in (
                 select media_source_id from media_sources
                  where owner_kind = 'movie' and owner_id = {})",
        ],
        LibraryItemKind::Series => &[
            "update series set metadata_enrichment_state = 'local_fallback',
                 metadata_provider = null, poster_url = null where series_id = {}",
            "update episodes set metadata_enrichment_state = 'local_fallback',
                 metadata_provider = null where series_id = {}",
            // Edited episode names belonged to the old match. Edited numbers describe
            // the file, so they stay.
            "delete from title_metadata_overrides where owner_kind = 'episode'
                 and locked_fields not like '%number%'
                 and owner_id in (select episode_id from episodes where series_id = {})",
            "update title_metadata_overrides set locked_fields = 'number'
              where owner_kind = 'episode'
                 and owner_id in (select episode_id from episodes where series_id = {})",
            "delete from metadata_external_refs where owner_kind = 'episode'
                 and owner_id in (select episode_id from episodes where series_id = {})",
            "update ingest_candidates set metadata_status = 'pending'
              where ingest_status != 'unavailable' and media_source_id in (
                 select s.media_source_id from media_sources s
                   join episodes e on e.episode_id = s.owner_id
                  where s.owner_kind = 'episode' and e.series_id = {})",
        ],
        _ => return Err(anyhow!("only movies and series can be matched")),
    };
    for statement in statements {
        SqlRuntime::execute(SqlExec::Tx(transaction), statement, &id).await?;
    }
    for table in [
        "metadata_external_refs",
        "title_credits",
        "title_credit_state",
    ] {
        SqlRuntime::execute(
            SqlExec::Tx(transaction),
            &format!("delete from {table} where owner_kind = {{}} and owner_id = {{}}"),
            &[text(owner_kind.as_str()), text(owner_id)],
        )
        .await?;
    }
    Ok(())
}
