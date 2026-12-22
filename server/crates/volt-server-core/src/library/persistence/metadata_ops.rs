use std::collections::HashMap;

use anyhow::{Result, anyhow};
use serde_json::json;
use volt_model::artwork::{PRIMARY_ARTWORK_UPDATED_TOPIC, PrimaryArtworkUpdated};
use volt_model::common::time::TimestampMs;
use volt_model::identity::ids::{
    EpisodeId, IngestCandidateId, LibraryId, MediaSourceId, MovieId, SeasonId, SeriesId,
};
use volt_model::library::{
    EpisodeMetadataUpdated, LibraryItemKind, MediaSourceTechnicalDetails, MetadataEnrichmentState,
    MovieMetadataUpdated, SeasonMetadataUpdated, SeriesMetadataUpdated,
};

use crate::audit::model::{
    ActionCommit, ActionContext, AuditActorRef, AuditCategory, AuditInsertRow, AuditOutcome,
    AuditResourceRef, AuditTargetRef,
};
use crate::library::commands::{
    UpdateEpisodeMetadata, UpdateMovieMetadata, UpdateSeasonMetadata, UpdateSeriesMetadata,
};
use crate::library::events::{
    LIBRARY_EPISODE_METADATA_UPDATED_TOPIC, LIBRARY_MOVIE_METADATA_UPDATED_TOPIC,
    LIBRARY_SEASON_METADATA_UPDATED_TOPIC, LIBRARY_SERIES_METADATA_UPDATED_TOPIC,
};
use crate::library::queries::LIST_INGEST_CANDIDATES;
use crate::library::record::{
    EpisodeRecord, IngestCandidateWithSourceRecord, MediaSourceRecord, MovieRecord, SeasonRecord,
    SeriesRecord,
};
use crate::metadata::model::{
    LockedField, ResolvedEpisodeMetadata, ResolvedExternalRef, ResolvedMovieMetadata,
};
use crate::persistence::event_store::{insert_audit_log_row_tx, insert_event_log_row_tx};
use crate::persistence::sql::runtime::{SqlArg, SqlExec, SqlRuntime, SqlTx};

use super::overrides::{
    ChangedFields, find_owner_by_ref_tx, keep_locked_episode, keep_locked_movie,
    keep_locked_series, load_override, load_refs_tx, lock_fields_tx,
};
use super::rows::{
    i64_from_u64, map_episode_record, map_episode_sql_row, map_ingest_candidate_with_source_record,
    map_movie_record, map_movie_sql_row, map_season_record, map_season_sql_row, map_series_record,
    map_series_sql_row, opt_u16_arg, opt_u64_arg,
};
use super::{EPISODE_SELECT_COLUMNS, MOVIE_SELECT_COLUMNS, SERIES_SELECT_COLUMNS, sql_in_clause};

pub(super) fn source_runtime_ms(source: &MediaSourceRecord) -> Option<u64> {
    source
        .technical_details_json
        .as_deref()
        .and_then(|json| serde_json::from_str::<MediaSourceTechnicalDetails>(json).ok())
        .and_then(|details| details.duration_ms)
}

pub(super) async fn load_ingest_candidate_with_source_tx(
    transaction: &mut SqlTx<'_>,
    candidate_id: IngestCandidateId,
) -> Result<Option<IngestCandidateWithSourceRecord>> {
    let mut sql = LIST_INGEST_CANDIDATES.to_string();
    sql.push_str(" where c.ingest_candidate_id = {}");
    SqlRuntime::fetch_optional(
        SqlExec::Tx(transaction),
        &sql,
        &[SqlArg::Text(candidate_id.to_string())],
    )
    .await?
    .as_ref()
    .map(map_ingest_candidate_with_source_record)
    .transpose()
}

fn incoming_poster(existing: Option<&str>, incoming: Option<&str>) -> Option<String> {
    // Preserve a provider or custom poster when enrichment falls back to a file frame.
    match incoming {
        Some(url) if url.starts_with("/artwork/local/source/") => existing.filter(|url| !url.is_empty()).or(incoming),
        _ => incoming,
    }.map(str::to_owned)
}

pub(super) async fn upsert_movie_tx(
    transaction: &mut SqlTx<'_>,
    library_root_id: LibraryId,
    metadata: &ResolvedMovieMetadata,
    fallback_runtime_ms: Option<u64>,
    existing_id: Option<MovieId>,
) -> Result<MovieRecord> {
    let runtime_ms = metadata.runtime_ms.or(fallback_runtime_ms);
    let existing = if let Some(id) = existing_id {
        load_movie(SqlExec::Tx(transaction), id).await?
    } else if metadata.provider.as_deref() == Some("local-youtube") {
        // Downloads from different channels can have identical titles.
        None
    } else {
        let named = find_movie_by_title_tx(
            transaction,
            library_root_id,
            &metadata.title,
            metadata.release_year,
        )
        .await?;
        match named {
            Some(movie) => Some(movie),
            None => {
                let same_ref = find_owner_by_ref_tx(
                    transaction,
                    LibraryItemKind::Movie,
                    library_root_id,
                    &metadata.external_refs,
                )
                .await?;
                match same_ref {
                    Some(id) => load_movie(SqlExec::Tx(transaction), id.parse()?).await?,
                    None => None,
                }
            }
        }
    };
    if let Some(existing) = existing {
        let locked = load_override(
            SqlExec::Tx(transaction),
            LibraryItemKind::Movie,
            &existing.id.to_string(),
        )
        .await?
        .locked;
        let mut metadata = metadata.clone();
        keep_locked_movie(&mut metadata, &existing, &locked);
        if metadata.provider.as_deref() == Some("local-youtube") || should_apply_incoming_metadata(
            existing.metadata_enrichment_state,
            metadata.enrichment_state,
        ) {
            SqlRuntime::execute(
                SqlExec::Tx(transaction),
                "
                update movies
                set title = {},
                    sort_title = {},
                    summary = {},
                    release_year = {},
                    poster_url = COALESCE({}, poster_url),
                    runtime_ms = {},
                    status = {},
                    studio = {},
                    language = {},
                    metadata_enrichment_state = {},
                    metadata_provider = {},
                    metadata_enriched_at_ms = {},
                    metadata_complete = {},
                    updated_at_ms = {}
                where movie_id = {}
                ",
                &[
                    SqlArg::Text(metadata.title.clone()),
                    SqlArg::OptText(metadata.sort_title.clone()),
                    SqlArg::OptText(metadata.summary.clone()),
                    opt_u16_arg(metadata.release_year),
                    SqlArg::OptText(if metadata.provider.as_deref() == Some("local-youtube") {
                        metadata.poster_url.clone()
                    } else {
                        incoming_poster(existing.poster_url.as_deref(), metadata.poster_url.as_deref())
                    }),
                    opt_u64_arg(runtime_ms, "runtime_ms")?,
                    SqlArg::OptText(metadata.status.clone()),
                    SqlArg::OptText(metadata.studio.clone()),
                    SqlArg::OptText(metadata.language.clone()),
                    SqlArg::Text(metadata.enrichment_state.as_str().to_string()),
                    SqlArg::OptText(metadata.provider.clone()),
                    opt_u64_arg(Some(metadata.enriched_at_ms), "metadata_enriched_at_ms")?,
                    SqlArg::Bool(true),
                    SqlArg::I64(i64_from_u64(TimestampMs::now().0, "updated_at_ms")?),
                    SqlArg::Text(existing.id.to_string()),
                ],
            )
            .await?;
            if !locked.contains(&LockedField::Genres) {
                sync_movie_genres_tx(transaction, existing.id, &metadata.genres).await?;
            }
        } else {
            SqlRuntime::execute(
                SqlExec::Tx(transaction),
                "
                update movies
                set poster_url = COALESCE(poster_url, {}), metadata_complete = {},
                    updated_at_ms = {}
                where movie_id = {}
                ",
                &[
                    SqlArg::OptText(metadata.poster_url.clone()),
                    SqlArg::Bool(true),
                    SqlArg::I64(i64_from_u64(TimestampMs::now().0, "updated_at_ms")?),
                    SqlArg::Text(existing.id.to_string()),
                ],
            )
            .await?;
        }
        return load_movie(SqlExec::Tx(transaction), existing.id)
            .await?
            .ok_or_else(|| anyhow!("movie not found after update"));
    }

    let movie_id = MovieId::new();
    let now_ms = TimestampMs::now().0;
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "
        insert into movies (
            movie_id,
            library_root_id,
            title,
            sort_title,
            summary,
            release_year,
            poster_url,
            runtime_ms,
            status,
            studio,
            language,
            metadata_enrichment_state,
            metadata_provider,
            metadata_enriched_at_ms,
            metadata_complete,
            created_at_ms,
            updated_at_ms
        )
        values ({}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {})
        ",
        &[
            SqlArg::Text(movie_id.to_string()),
            SqlArg::Text(library_root_id.to_string()),
            SqlArg::Text(metadata.title.clone()),
            SqlArg::OptText(metadata.sort_title.clone()),
            SqlArg::OptText(metadata.summary.clone()),
            opt_u16_arg(metadata.release_year),
            SqlArg::OptText(metadata.poster_url.clone()),
            opt_u64_arg(runtime_ms, "runtime_ms")?,
            SqlArg::OptText(metadata.status.clone()),
            SqlArg::OptText(metadata.studio.clone()),
            SqlArg::OptText(metadata.language.clone()),
            SqlArg::Text(metadata.enrichment_state.as_str().to_string()),
            SqlArg::OptText(metadata.provider.clone()),
            opt_u64_arg(Some(metadata.enriched_at_ms), "metadata_enriched_at_ms")?,
            SqlArg::Bool(true),
            SqlArg::I64(i64_from_u64(now_ms, "created_at_ms")?),
            SqlArg::I64(i64_from_u64(now_ms, "updated_at_ms")?),
        ],
    )
    .await?;
    sync_movie_genres_tx(transaction, movie_id, &metadata.genres).await?;
    load_movie(SqlExec::Tx(transaction), movie_id)
        .await?
        .ok_or_else(|| anyhow!("movie not found after insert"))
}

/// Removing a poster hands it back to refreshes.
fn released_poster(poster_url: Option<&str>) -> &'static [LockedField] {
    if poster_url.is_none() {
        &[LockedField::Poster]
    } else {
        &[]
    }
}

async fn note_changed_refs_tx(
    transaction: &mut SqlTx<'_>,
    changed: &mut ChangedFields,
    owner_kind: LibraryItemKind,
    owner_id: &str,
    refs: &[volt_model::library::MetadataExternalRef],
) -> Result<()> {
    let before = load_refs_tx(transaction, owner_kind, owner_id).await?;
    let after = refs
        .iter()
        .map(|reference| {
            (
                reference.namespace.trim().to_string(),
                reference.value.trim().to_string(),
            )
        })
        .filter(|(namespace, value)| !namespace.is_empty() && !value.is_empty())
        .collect();
    changed.note(LockedField::ExternalRefs, &before, &after);
    Ok(())
}

pub(super) async fn load_movie_genres_tx(
    transaction: &mut SqlTx<'_>,
    movie_id: MovieId,
) -> Result<Vec<String>> {
    SqlRuntime::fetch_all(
        SqlExec::Tx(transaction),
        "select genre from movie_genres where movie_id = {} order by position_index",
        &[SqlArg::Text(movie_id.to_string())],
    )
    .await?
    .iter()
    .map(|row| row.text("genre"))
    .collect()
}

async fn sync_movie_genres_tx(
    transaction: &mut SqlTx<'_>,
    movie_id: MovieId,
    genres: &[String],
) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "delete from movie_genres where movie_id = {}",
        &[SqlArg::Text(movie_id.to_string())],
    )
    .await?;
    for (index, genre) in normalized_genres(genres).into_iter().enumerate() {
        SqlRuntime::execute(
            SqlExec::Tx(transaction),
            "insert into movie_genres (movie_id, genre, position_index)
             values ({}, {}, {})",
            &[
                SqlArg::Text(movie_id.to_string()),
                SqlArg::Text(genre),
                SqlArg::I64(i64::try_from(index)?),
            ],
        )
        .await?;
    }
    Ok(())
}

pub(super) async fn update_movie_metadata_tx(
    transaction: &mut SqlTx<'_>,
    movie_id: MovieId,
    update: &UpdateMovieMetadata,
) -> Result<Option<MovieRecord>> {
    let Some(existing) = load_movie(SqlExec::Tx(transaction), movie_id).await? else {
        return Ok(None);
    };
    let mut changed = ChangedFields::default();
    changed.note(LockedField::Title, &existing.title, &update.title);
    changed.note(LockedField::SortTitle, &existing.sort_title, &update.sort_title);
    changed.note(LockedField::Summary, &existing.summary, &update.summary);
    changed.note(LockedField::Year, &existing.release_year, &update.release_year);
    if let Some(genres) = &update.genres {
        let before = load_movie_genres_tx(transaction, movie_id).await?;
        changed.note(LockedField::Genres, &before, &normalized_genres(genres));
    }
    note_changed_refs_tx(
        transaction,
        &mut changed,
        LibraryItemKind::Movie,
        &movie_id.to_string(),
        &update.external_refs,
    )
    .await?;
    lock_fields_tx(
        transaction,
        LibraryItemKind::Movie,
        &movie_id.to_string(),
        changed.into_vec(),
        &[],
    )
    .await?;

    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "
        update movies
        set title = {},
            sort_title = {},
            summary = {},
            release_year = {},
            metadata_complete = {},
            updated_at_ms = {}
        where movie_id = {}
        ",
        &[
            SqlArg::Text(update.title.clone()),
            SqlArg::OptText(update.sort_title.clone()),
            SqlArg::OptText(update.summary.clone()),
            opt_u16_arg(update.release_year),
            SqlArg::Bool(true),
            SqlArg::I64(i64_from_u64(TimestampMs::now().0, "updated_at_ms")?),
            SqlArg::Text(movie_id.to_string()),
        ],
    )
    .await?;
    if let Some(genres) = &update.genres {
        sync_movie_genres_tx(transaction, movie_id, genres).await?;
    }
    let refs = update
        .external_refs
        .iter()
        .map(|reference| ResolvedExternalRef {
            namespace: reference.namespace.clone(),
            value: reference.value.clone(),
        })
        .collect::<Vec<_>>();
    sync_external_refs_tx(
        transaction,
        LibraryItemKind::Movie,
        &movie_id.to_string(),
        &refs,
        false,
    )
    .await?;
    load_movie(SqlExec::Tx(transaction), movie_id).await
}

pub(super) async fn update_movie_metadata_with_event_tx(
    transaction: &mut SqlTx<'_>,
    action_context: &ActionContext,
    audit_actor: AuditActorRef,
    movie_id: MovieId,
    update: &UpdateMovieMetadata,
) -> Result<Option<ActionCommit<MovieRecord>>> {
    let Some(movie) = update_movie_metadata_tx(transaction, movie_id, update).await? else {
        return Ok(None);
    };
    let event = insert_event_log_row_tx(
        transaction,
        LIBRARY_MOVIE_METADATA_UPDATED_TOPIC.to_string(),
        Some(action_context.correlation_id),
        serde_json::to_value(MovieMetadataUpdated {
            movie_id: movie.id,
            library_root_id: movie.library_root_id,
            title: movie.title.clone(),
            sort_title: movie.sort_title.clone(),
            summary: movie.summary.clone(),
            release_year: movie.release_year,
            poster_url: movie.poster_url.clone(),
            metadata_complete: movie.metadata_complete,
            external_refs: update.external_refs.clone(),
            genres: update.genres.clone(),
        })?,
    )
    .await?;
    insert_audit_log_row_tx(
        transaction,
        &event,
        &AuditInsertRow {
            category: AuditCategory::Library,
            action: "update_movie_metadata".to_string(),
            outcome: AuditOutcome::Succeeded,
            origin: action_context.origin,
            actor: audit_actor.clone(),
            resource: Some(AuditResourceRef {
                kind: "movie".to_string(),
                id: movie.id.to_string(),
            }),
            target: audit_actor
                .session_id
                .as_ref()
                .map(|session_id| AuditTargetRef {
                    kind: "session".to_string(),
                    id: session_id.to_string(),
                }),
            summary_json: json!({
                "movie_id": movie.id,
                "library_root_id": movie.library_root_id,
                "title": movie.title,
                "release_year": movie.release_year,
                "external_ref_count": update.external_refs.len(),
                "genres_changed": update.genres.is_some(),
            }),
        },
    )
    .await?;
    Ok(Some(ActionCommit::new(movie, event)))
}

pub(super) async fn update_movie_poster_url_tx(
    transaction: &mut SqlTx<'_>,
    movie_id: MovieId,
    poster_url: Option<&str>,
) -> Result<Option<MovieRecord>> {
    if load_movie(SqlExec::Tx(transaction), movie_id)
        .await?
        .is_none()
    {
        return Ok(None);
    }

    lock_fields_tx(
        transaction,
        LibraryItemKind::Movie,
        &movie_id.to_string(),
        poster_url.map(|_| LockedField::Poster),
        released_poster(poster_url),
    )
    .await?;
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "
        update movies
        set poster_url = {},
            updated_at_ms = {}
        where movie_id = {}
        ",
        &[
            SqlArg::OptText(poster_url.map(str::to_string)),
            SqlArg::I64(i64_from_u64(TimestampMs::now().0, "updated_at_ms")?),
            SqlArg::Text(movie_id.to_string()),
        ],
    )
    .await?;
    load_movie(SqlExec::Tx(transaction), movie_id).await
}

pub(super) async fn update_movie_poster_url_with_event_tx(
    transaction: &mut SqlTx<'_>,
    action_context: &ActionContext,
    audit_actor: AuditActorRef,
    movie_id: MovieId,
    poster_url: Option<&str>,
) -> Result<Option<ActionCommit<MovieRecord>>> {
    let Some(movie) = update_movie_poster_url_tx(transaction, movie_id, poster_url).await? else {
        return Ok(None);
    };
    let event = insert_event_log_row_tx(
        transaction,
        PRIMARY_ARTWORK_UPDATED_TOPIC.to_string(),
        Some(action_context.correlation_id),
        serde_json::to_value(PrimaryArtworkUpdated {
            item_kind: LibraryItemKind::Movie,
            item_id: movie.id.to_string(),
            library_root_id: movie.library_root_id,
            image_type: "primary".to_string(),
            url: movie.poster_url.clone(),
        })?,
    )
    .await?;
    insert_audit_log_row_tx(
        transaction,
        &event,
        &AuditInsertRow {
            category: AuditCategory::Library,
            action: primary_artwork_audit_action("movie", poster_url),
            outcome: AuditOutcome::Succeeded,
            origin: action_context.origin,
            actor: audit_actor.clone(),
            resource: Some(AuditResourceRef {
                kind: "movie".to_string(),
                id: movie.id.to_string(),
            }),
            target: audit_actor
                .session_id
                .as_ref()
                .map(|session_id| AuditTargetRef {
                    kind: "session".to_string(),
                    id: session_id.to_string(),
                }),
            summary_json: json!({
                "item_kind": "movie",
                "item_id": movie.id,
                "library_root_id": movie.library_root_id,
                "image_type": "primary",
                "url": movie.poster_url,
            }),
        },
    )
    .await?;
    Ok(Some(ActionCommit::new(movie, event)))
}

pub(super) async fn update_series_metadata_tx(
    transaction: &mut SqlTx<'_>,
    series_id: SeriesId,
    update: &UpdateSeriesMetadata,
) -> Result<Option<SeriesRecord>> {
    let Some(existing) = load_series(SqlExec::Tx(transaction), series_id).await? else {
        return Ok(None);
    };
    let mut changed = ChangedFields::default();
    changed.note(LockedField::Title, &existing.title, &update.title);
    changed.note(LockedField::SortTitle, &existing.sort_title, &update.sort_title);
    changed.note(LockedField::Summary, &existing.summary, &update.summary);
    changed.note(LockedField::Year, &existing.year, &update.release_year);
    changed.note(LockedField::AiredOn, &existing.first_aired_on, &update.first_aired_on);
    changed.note(LockedField::Poster, &existing.poster_url, &update.image_url);
    note_changed_refs_tx(
        transaction,
        &mut changed,
        LibraryItemKind::Series,
        &series_id.to_string(),
        &update.external_refs,
    )
    .await?;
    lock_fields_tx(
        transaction,
        LibraryItemKind::Series,
        &series_id.to_string(),
        changed.into_vec(),
        released_poster(update.image_url.as_deref()),
    )
    .await?;

    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "
        update series
        set title = {},
            sort_title = {},
            summary = {},
            year = {},
            first_aired_on = {},
            poster_url = {},
            metadata_complete = {},
            updated_at_ms = {}
        where series_id = {}
        ",
        &[
            SqlArg::Text(update.title.clone()),
            SqlArg::OptText(update.sort_title.clone()),
            SqlArg::OptText(update.summary.clone()),
            opt_u16_arg(update.release_year),
            SqlArg::OptText(update.first_aired_on.clone()),
            SqlArg::OptText(update.image_url.clone()),
            SqlArg::Bool(true),
            SqlArg::I64(i64_from_u64(TimestampMs::now().0, "updated_at_ms")?),
            SqlArg::Text(series_id.to_string()),
        ],
    )
    .await?;
    let refs = update
        .external_refs
        .iter()
        .map(|reference| ResolvedExternalRef {
            namespace: reference.namespace.clone(),
            value: reference.value.clone(),
        })
        .collect::<Vec<_>>();
    sync_external_refs_tx(
        transaction,
        LibraryItemKind::Series,
        &series_id.to_string(),
        &refs,
        false,
    )
    .await?;
    load_series(SqlExec::Tx(transaction), series_id).await
}

pub(super) async fn update_series_metadata_with_event_tx(
    transaction: &mut SqlTx<'_>,
    action_context: &ActionContext,
    audit_actor: AuditActorRef,
    series_id: SeriesId,
    update: &UpdateSeriesMetadata,
) -> Result<Option<ActionCommit<SeriesRecord>>> {
    let Some(series) = update_series_metadata_tx(transaction, series_id, update).await? else {
        return Ok(None);
    };
    let event = insert_event_log_row_tx(
        transaction,
        LIBRARY_SERIES_METADATA_UPDATED_TOPIC.to_string(),
        Some(action_context.correlation_id),
        serde_json::to_value(SeriesMetadataUpdated {
            series_id: series.id,
            library_root_id: series.library_root_id,
            title: series.title.clone(),
            sort_title: series.sort_title.clone(),
            summary: series.summary.clone(),
            year: series.year,
            first_aired_on: series.first_aired_on.clone(),
            poster_url: series.poster_url.clone(),
            metadata_complete: series.metadata_complete,
            external_refs: update.external_refs.clone(),
        })?,
    )
    .await?;
    insert_audit_log_row_tx(
        transaction,
        &event,
        &AuditInsertRow {
            category: AuditCategory::Library,
            action: "update_series_metadata".to_string(),
            outcome: AuditOutcome::Succeeded,
            origin: action_context.origin,
            actor: audit_actor.clone(),
            resource: Some(AuditResourceRef {
                kind: "series".to_string(),
                id: series.id.to_string(),
            }),
            target: audit_actor
                .session_id
                .as_ref()
                .map(|session_id| AuditTargetRef {
                    kind: "session".to_string(),
                    id: session_id.to_string(),
                }),
            summary_json: json!({
                "series_id": series.id,
                "library_root_id": series.library_root_id,
                "title": series.title,
                "year": series.year,
                "external_ref_count": update.external_refs.len(),
            }),
        },
    )
    .await?;
    Ok(Some(ActionCommit::new(series, event)))
}

pub(super) async fn update_series_poster_url_tx(
    transaction: &mut SqlTx<'_>,
    series_id: SeriesId,
    poster_url: Option<&str>,
) -> Result<Option<SeriesRecord>> {
    if load_series(SqlExec::Tx(transaction), series_id)
        .await?
        .is_none()
    {
        return Ok(None);
    }

    lock_fields_tx(
        transaction,
        LibraryItemKind::Series,
        &series_id.to_string(),
        poster_url.map(|_| LockedField::Poster),
        released_poster(poster_url),
    )
    .await?;
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "
        update series
        set poster_url = {},
            updated_at_ms = {}
        where series_id = {}
        ",
        &[
            SqlArg::OptText(poster_url.map(str::to_string)),
            SqlArg::I64(i64_from_u64(TimestampMs::now().0, "updated_at_ms")?),
            SqlArg::Text(series_id.to_string()),
        ],
    )
    .await?;
    load_series(SqlExec::Tx(transaction), series_id).await
}

pub(super) async fn update_series_poster_url_with_event_tx(
    transaction: &mut SqlTx<'_>,
    action_context: &ActionContext,
    audit_actor: AuditActorRef,
    series_id: SeriesId,
    poster_url: Option<&str>,
) -> Result<Option<ActionCommit<SeriesRecord>>> {
    let Some(series) = update_series_poster_url_tx(transaction, series_id, poster_url).await?
    else {
        return Ok(None);
    };
    let event = insert_event_log_row_tx(
        transaction,
        PRIMARY_ARTWORK_UPDATED_TOPIC.to_string(),
        Some(action_context.correlation_id),
        serde_json::to_value(PrimaryArtworkUpdated {
            item_kind: LibraryItemKind::Series,
            item_id: series.id.to_string(),
            library_root_id: series.library_root_id,
            image_type: "primary".to_string(),
            url: series.poster_url.clone(),
        })?,
    )
    .await?;
    insert_audit_log_row_tx(
        transaction,
        &event,
        &AuditInsertRow {
            category: AuditCategory::Library,
            action: primary_artwork_audit_action("series", poster_url),
            outcome: AuditOutcome::Succeeded,
            origin: action_context.origin,
            actor: audit_actor.clone(),
            resource: Some(AuditResourceRef {
                kind: "series".to_string(),
                id: series.id.to_string(),
            }),
            target: audit_actor
                .session_id
                .as_ref()
                .map(|session_id| AuditTargetRef {
                    kind: "session".to_string(),
                    id: session_id.to_string(),
                }),
            summary_json: json!({
                "item_kind": "series",
                "item_id": series.id,
                "library_root_id": series.library_root_id,
                "image_type": "primary",
                "url": series.poster_url,
            }),
        },
    )
    .await?;
    Ok(Some(ActionCommit::new(series, event)))
}

fn primary_artwork_audit_action(item_kind: &str, poster_url: Option<&str>) -> String {
    if poster_url.is_some() {
        format!("set_{item_kind}_primary_artwork")
    } else {
        format!("delete_{item_kind}_primary_artwork")
    }
}

pub(super) async fn update_season_metadata_tx(
    transaction: &mut SqlTx<'_>,
    season_id: SeasonId,
    update: &UpdateSeasonMetadata,
) -> Result<Option<SeasonRecord>> {
    let Some(existing) = load_season(SqlExec::Tx(transaction), season_id).await? else {
        return Ok(None);
    };
    let season_number =
        resolve_season_number_update(transaction, &existing, update.season_number).await?;
    let title = update.title.clone().unwrap_or(existing.title);
    let now_ms = TimestampMs::now().0;
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "
            update seasons
            set title = {},
                season_number = {},
                updated_at_ms = {}
            where season_id = {}
            ",
        &[
            SqlArg::Text(title),
            SqlArg::I64(i64::from(season_number)),
            SqlArg::I64(i64_from_u64(now_ms, "updated_at_ms")?),
            SqlArg::Text(season_id.to_string()),
        ],
    )
    .await?;
    let refs = update
        .external_refs
        .iter()
        .map(|reference| ResolvedExternalRef {
            namespace: reference.namespace.clone(),
            value: reference.value.clone(),
        })
        .collect::<Vec<_>>();
    sync_external_refs_tx(
        transaction,
        LibraryItemKind::Season,
        &season_id.to_string(),
        &refs,
        false,
    )
    .await?;
    load_season(SqlExec::Tx(transaction), season_id).await
}

pub(super) async fn update_season_metadata_with_event_tx(
    transaction: &mut SqlTx<'_>,
    action_context: &ActionContext,
    audit_actor: AuditActorRef,
    season_id: SeasonId,
    update: &UpdateSeasonMetadata,
) -> Result<Option<ActionCommit<SeasonRecord>>> {
    let Some(season) = update_season_metadata_tx(transaction, season_id, update).await? else {
        return Ok(None);
    };
    let series = load_series(SqlExec::Tx(transaction), season.series_id)
        .await?
        .ok_or_else(|| anyhow!("season series was not found after metadata update"))?;
    let event = insert_event_log_row_tx(
        transaction,
        LIBRARY_SEASON_METADATA_UPDATED_TOPIC.to_string(),
        Some(action_context.correlation_id),
        serde_json::to_value(SeasonMetadataUpdated {
            season_id: season.id,
            series_id: season.series_id,
            library_root_id: series.library_root_id,
            title: season.title.clone(),
            season_number: season.season_number,
            external_refs: update.external_refs.clone(),
        })?,
    )
    .await?;
    insert_audit_log_row_tx(
        transaction,
        &event,
        &AuditInsertRow {
            category: AuditCategory::Library,
            action: "update_season_metadata".to_string(),
            outcome: AuditOutcome::Succeeded,
            origin: action_context.origin,
            actor: audit_actor.clone(),
            resource: Some(AuditResourceRef {
                kind: "season".to_string(),
                id: season.id.to_string(),
            }),
            target: audit_actor
                .session_id
                .as_ref()
                .map(|session_id| AuditTargetRef {
                    kind: "session".to_string(),
                    id: session_id.to_string(),
                }),
            summary_json: json!({
                "season_id": season.id,
                "series_id": season.series_id,
                "library_root_id": series.library_root_id,
                "title": season.title,
                "season_number": season.season_number,
                "external_ref_count": update.external_refs.len(),
            }),
        },
    )
    .await?;
    Ok(Some(ActionCommit::new(season, event)))
}

async fn resolve_season_number_update(
    transaction: &mut SqlTx<'_>,
    existing: &SeasonRecord,
    season_number: Option<u32>,
) -> Result<u32> {
    let Some(season_number) = season_number else {
        return Ok(existing.season_number);
    };
    if season_number == existing.season_number {
        return Ok(season_number);
    }
    if let Some(conflicting) =
        load_season_by_number_tx(transaction, existing.series_id, season_number).await?
    {
        if conflicting.id != existing.id {
            return Ok(existing.season_number);
        }
    }
    Ok(season_number)
}

pub(super) async fn update_episode_metadata_tx(
    transaction: &mut SqlTx<'_>,
    episode_id: EpisodeId,
    update: &UpdateEpisodeMetadata,
) -> Result<Option<EpisodeRecord>> {
    let Some(existing) = load_episode(SqlExec::Tx(transaction), episode_id).await? else {
        return Ok(None);
    };
    let season_id = if let Some(season_number) = update.season_number {
        upsert_season_tx(transaction, existing.series_id, season_number)
            .await?
            .id
    } else {
        existing.season_id
    };
    let episode_number = update.episode_number.unwrap_or(existing.episode_number);
    let mut changed = ChangedFields::default();
    changed.note(LockedField::Title, &existing.title, &update.title);
    changed.note(LockedField::Summary, &existing.summary, &update.summary);
    changed.note(LockedField::AiredOn, &existing.aired_on, &update.aired_on);
    changed.note(
        LockedField::Number,
        &(existing.season_id, existing.episode_number),
        &(season_id, episode_number),
    );
    note_changed_refs_tx(
        transaction,
        &mut changed,
        LibraryItemKind::Episode,
        &episode_id.to_string(),
        &update.external_refs,
    )
    .await?;
    lock_fields_tx(
        transaction,
        LibraryItemKind::Episode,
        &episode_id.to_string(),
        changed.into_vec(),
        &[],
    )
    .await?;

    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "
        update episodes
        set season_id = {},
            title = {},
            episode_number = {},
            summary = {},
            aired_on = {},
            metadata_complete = {},
            updated_at_ms = {}
        where episode_id = {}
        ",
        &[
            SqlArg::Text(season_id.to_string()),
            SqlArg::Text(update.title.clone()),
            SqlArg::I64(i64::from(episode_number)),
            SqlArg::OptText(update.summary.clone()),
            SqlArg::OptText(update.aired_on.clone()),
            SqlArg::Bool(true),
            SqlArg::I64(i64_from_u64(TimestampMs::now().0, "updated_at_ms")?),
            SqlArg::Text(episode_id.to_string()),
        ],
    )
    .await?;
    let refs = update
        .external_refs
        .iter()
        .map(|reference| ResolvedExternalRef {
            namespace: reference.namespace.clone(),
            value: reference.value.clone(),
        })
        .collect::<Vec<_>>();
    sync_external_refs_tx(
        transaction,
        LibraryItemKind::Episode,
        &episode_id.to_string(),
        &refs,
        false,
    )
    .await?;
    load_episode(SqlExec::Tx(transaction), episode_id).await
}

pub(super) async fn update_episode_metadata_with_event_tx(
    transaction: &mut SqlTx<'_>,
    action_context: &ActionContext,
    audit_actor: AuditActorRef,
    episode_id: EpisodeId,
    update: &UpdateEpisodeMetadata,
) -> Result<Option<ActionCommit<EpisodeRecord>>> {
    let Some(episode) = update_episode_metadata_tx(transaction, episode_id, update).await? else {
        return Ok(None);
    };
    let series = load_series(SqlExec::Tx(transaction), episode.series_id)
        .await?
        .ok_or_else(|| anyhow!("episode series was not found after metadata update"))?;
    let event = insert_event_log_row_tx(
        transaction,
        LIBRARY_EPISODE_METADATA_UPDATED_TOPIC.to_string(),
        Some(action_context.correlation_id),
        serde_json::to_value(EpisodeMetadataUpdated {
            episode_id: episode.id,
            series_id: episode.series_id,
            season_id: episode.season_id,
            library_root_id: series.library_root_id,
            title: episode.title.clone(),
            episode_number: episode.episode_number,
            summary: episode.summary.clone(),
            aired_on: episode.aired_on.clone(),
            metadata_complete: episode.metadata_complete,
            external_refs: update.external_refs.clone(),
        })?,
    )
    .await?;
    insert_audit_log_row_tx(
        transaction,
        &event,
        &AuditInsertRow {
            category: AuditCategory::Library,
            action: "update_episode_metadata".to_string(),
            outcome: AuditOutcome::Succeeded,
            origin: action_context.origin,
            actor: audit_actor.clone(),
            resource: Some(AuditResourceRef {
                kind: "episode".to_string(),
                id: episode.id.to_string(),
            }),
            target: audit_actor
                .session_id
                .as_ref()
                .map(|session_id| AuditTargetRef {
                    kind: "session".to_string(),
                    id: session_id.to_string(),
                }),
            summary_json: json!({
                "episode_id": episode.id,
                "series_id": episode.series_id,
                "season_id": episode.season_id,
                "library_root_id": series.library_root_id,
                "title": episode.title,
                "episode_number": episode.episode_number,
                "external_ref_count": update.external_refs.len(),
            }),
        },
    )
    .await?;
    Ok(Some(ActionCommit::new(episode, event)))
}

fn normalized_genres(genres: &[String]) -> Vec<String> {
    let mut normalized = Vec::new();
    for genre in genres {
        let genre = genre.trim();
        if genre.is_empty()
            || normalized
                .iter()
                .any(|existing: &String| existing.eq_ignore_ascii_case(genre))
        {
            continue;
        }
        normalized.push(genre.to_string());
    }
    normalized
}

pub(super) async fn find_movie_by_title_tx(
    transaction: &mut SqlTx<'_>,
    library_root_id: LibraryId,
    title: &str,
    release_year: Option<u16>,
) -> Result<Option<MovieRecord>> {
    let sql = format!(
        "
                select
                    {MOVIE_SELECT_COLUMNS}
                from movies
                where library_root_id = {{}}
                  and title = {{}}
                  and ((release_year is null and {{}} is null) or release_year = {{}})
                limit 1
                "
    );
    let release_year = opt_u16_arg(release_year);
    SqlRuntime::fetch_optional(
        SqlExec::Tx(transaction),
        &sql,
        &[
            SqlArg::Text(library_root_id.to_string()),
            SqlArg::Text(title.to_string()),
            release_year.clone(),
            release_year,
        ],
    )
    .await?
    .as_ref()
    .map(map_movie_record)
    .transpose()
}

pub(super) async fn upsert_series_tx(
    transaction: &mut SqlTx<'_>,
    library_root_id: LibraryId,
    metadata: &crate::metadata::model::ResolvedSeriesMetadata,
    existing_id: Option<SeriesId>,
) -> Result<SeriesRecord> {
    let existing = if let Some(id) = existing_id {
        load_series(SqlExec::Tx(transaction), id).await?
    } else {
        match find_series_by_title_tx(transaction, library_root_id, &metadata.title, metadata.year)
            .await?
        {
            Some(series) => Some(series),
            None => {
                let same_ref = find_owner_by_ref_tx(
                    transaction,
                    LibraryItemKind::Series,
                    library_root_id,
                    &metadata.external_refs,
                )
                .await?;
                match same_ref {
                    Some(id) => load_series(SqlExec::Tx(transaction), id.parse()?).await?,
                    None => None,
                }
            }
        }
    };
    if let Some(existing) = existing {
        let locked = load_override(
            SqlExec::Tx(transaction),
            LibraryItemKind::Series,
            &existing.id.to_string(),
        )
        .await?
        .locked;
        let mut metadata = metadata.clone();
        keep_locked_series(&mut metadata, &existing, &locked);
        if should_apply_incoming_metadata(
            existing.metadata_enrichment_state,
            metadata.enrichment_state,
        ) {
            SqlRuntime::execute(
                SqlExec::Tx(transaction),
                "
                update series
                set title = {},
                    sort_title = {},
                    summary = {},
                    year = {},
                    first_aired_on = {},
                    poster_url = COALESCE({}, poster_url),
                    runtime_ms = {},
                    status = {},
                    network = {},
                    country = {},
                    language = {},
                    metadata_enrichment_state = {},
                    metadata_provider = {},
                    metadata_enriched_at_ms = {},
                    metadata_complete = {},
                    updated_at_ms = {}
                where series_id = {}
                ",
                &[
                    SqlArg::Text(metadata.title.clone()),
                    SqlArg::OptText(metadata.sort_title.clone()),
                    SqlArg::OptText(metadata.summary.clone()),
                    opt_u16_arg(metadata.year),
                    SqlArg::OptText(metadata.first_aired_on.clone()),
                    SqlArg::OptText(incoming_poster(existing.poster_url.as_deref(), metadata.poster_url.as_deref())),
                    opt_u64_arg(metadata.runtime_ms, "runtime_ms")?,
                    SqlArg::OptText(metadata.status.clone()),
                    SqlArg::OptText(metadata.network.clone()),
                    SqlArg::OptText(metadata.country.clone()),
                    SqlArg::OptText(metadata.language.clone()),
                    SqlArg::Text(metadata.enrichment_state.as_str().to_string()),
                    SqlArg::OptText(metadata.provider.clone()),
                    opt_u64_arg(Some(metadata.enriched_at_ms), "metadata_enriched_at_ms")?,
                    SqlArg::Bool(true),
                    SqlArg::I64(i64_from_u64(TimestampMs::now().0, "updated_at_ms")?),
                    SqlArg::Text(existing.id.to_string()),
                ],
            )
            .await?;
        } else {
            SqlRuntime::execute(
                SqlExec::Tx(transaction),
                "
                update series
                set poster_url = COALESCE(poster_url, {}), metadata_complete = {},
                    updated_at_ms = {}
                where series_id = {}
                ",
                &[
                    SqlArg::OptText(metadata.poster_url.clone()),
                    SqlArg::Bool(true),
                    SqlArg::I64(i64_from_u64(TimestampMs::now().0, "updated_at_ms")?),
                    SqlArg::Text(existing.id.to_string()),
                ],
            )
            .await?;
        }
        return load_series(SqlExec::Tx(transaction), existing.id)
            .await?
            .ok_or_else(|| anyhow!("series not found after update"));
    }

    let series_id = SeriesId::new();
    let now_ms = TimestampMs::now().0;
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "
        insert into series (
            series_id,
            library_root_id,
            title,
            sort_title,
            summary,
            year,
            first_aired_on,
            poster_url,
            runtime_ms,
            status,
            network,
            country,
            language,
            metadata_enrichment_state,
            metadata_provider,
            metadata_enriched_at_ms,
            metadata_complete,
            created_at_ms,
            updated_at_ms
        )
        values ({}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {})
        ",
        &[
            SqlArg::Text(series_id.to_string()),
            SqlArg::Text(library_root_id.to_string()),
            SqlArg::Text(metadata.title.clone()),
            SqlArg::OptText(metadata.sort_title.clone()),
            SqlArg::OptText(metadata.summary.clone()),
            opt_u16_arg(metadata.year),
            SqlArg::OptText(metadata.first_aired_on.clone()),
            SqlArg::OptText(metadata.poster_url.clone()),
            opt_u64_arg(metadata.runtime_ms, "runtime_ms")?,
            SqlArg::OptText(metadata.status.clone()),
            SqlArg::OptText(metadata.network.clone()),
            SqlArg::OptText(metadata.country.clone()),
            SqlArg::OptText(metadata.language.clone()),
            SqlArg::Text(metadata.enrichment_state.as_str().to_string()),
            SqlArg::OptText(metadata.provider.clone()),
            opt_u64_arg(Some(metadata.enriched_at_ms), "metadata_enriched_at_ms")?,
            SqlArg::Bool(true),
            SqlArg::I64(i64_from_u64(now_ms, "created_at_ms")?),
            SqlArg::I64(i64_from_u64(now_ms, "updated_at_ms")?),
        ],
    )
    .await?;
    load_series(SqlExec::Tx(transaction), series_id)
        .await?
        .ok_or_else(|| anyhow!("series not found after insert"))
}

pub(super) async fn find_series_by_title_tx(
    transaction: &mut SqlTx<'_>,
    library_root_id: LibraryId,
    title: &str,
    year: Option<u16>,
) -> Result<Option<SeriesRecord>> {
    let sql = format!(
        "
                select
                    {SERIES_SELECT_COLUMNS}
                from series
                where library_root_id = {{}}
                  and title = {{}}
                  and (year is null or {{}} is null or year = {{}})
                order by case when year is null then 1 else 0 end
                limit 1
                "
    );
    SqlRuntime::fetch_optional(
        SqlExec::Tx(transaction),
        &sql,
        &[
            SqlArg::Text(library_root_id.to_string()),
            SqlArg::Text(title.to_string()),
            opt_u16_arg(year),
            opt_u16_arg(year),
        ],
    )
    .await?
    .as_ref()
    .map(map_series_record)
    .transpose()
}

pub(super) async fn upsert_season_tx(
    transaction: &mut SqlTx<'_>,
    series_id: SeriesId,
    season_number: u32,
) -> Result<SeasonRecord> {
    if let Some(existing) = load_season_by_number_tx(transaction, series_id, season_number).await? {
        return Ok(existing);
    }

    let season_id = SeasonId::new();
    let now_ms = TimestampMs::now().0;
    let title = format!("Season {season_number}");
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "
        insert into seasons (
            season_id,
            series_id,
            season_number,
            title,
            created_at_ms,
            updated_at_ms
        )
        values ({}, {}, {}, {}, {}, {})
        ",
        &[
            SqlArg::Text(season_id.to_string()),
            SqlArg::Text(series_id.to_string()),
            SqlArg::I64(i64::from(season_number)),
            SqlArg::Text(title),
            SqlArg::I64(i64_from_u64(now_ms, "created_at_ms")?),
            SqlArg::I64(i64_from_u64(now_ms, "updated_at_ms")?),
        ],
    )
    .await?;
    load_season(SqlExec::Tx(transaction), season_id)
        .await?
        .ok_or_else(|| anyhow!("season not found after insert"))
}

pub(super) async fn load_season_by_number_tx(
    transaction: &mut SqlTx<'_>,
    series_id: SeriesId,
    season_number: u32,
) -> Result<Option<SeasonRecord>> {
    SqlRuntime::fetch_optional(
        SqlExec::Tx(transaction),
        "
            select
                season_id,
                series_id,
                season_number,
                title,
                created_at_ms,
                updated_at_ms
            from seasons
            where series_id = {}
              and season_number = {}
            limit 1
            ",
        &[
            SqlArg::Text(series_id.to_string()),
            SqlArg::I64(i64::from(season_number)),
        ],
    )
    .await?
    .as_ref()
    .map(map_season_record)
    .transpose()
}

/// Moves a file's episode when a better match gives it another number, so that watch
/// progress moves along. An episode with other files, or a number that is already taken,
/// is left alone and the file joins the other episode instead.
pub(super) async fn renumber_episode_tx(
    tx: &mut SqlTx<'_>,
    episode_id: &str,
    season: &SeasonRecord,
    number: u32,
) -> Result<()> {
    let Some(episode) = load_episode(SqlExec::Tx(tx), episode_id.parse()?).await? else {
        return Ok(());
    };
    let same_place = episode.season_id == season.id && episode.episode_number == number;
    if same_place
        || episode.series_id != season.series_id
        || load_episode_by_number_tx(tx, season.id, number)
            .await?
            .is_some()
    {
        return Ok(());
    }
    let files = SqlRuntime::fetch_all(
        SqlExec::Tx(tx),
        "select media_source_id from media_sources
          where owner_kind = 'episode' and owner_id = {} limit 2",
        &[SqlArg::Text(episode_id.to_string())],
    )
    .await?;
    if files.len() > 1 {
        return Ok(());
    }
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "update episodes set season_id = {}, episode_number = {} where episode_id = {}",
        &[
            SqlArg::Text(season.id.to_string()),
            SqlArg::I64(i64::from(number)),
            SqlArg::Text(episode_id.to_string()),
        ],
    )
    .await?;
    let old_season = episode.season_id.to_string();
    SqlRuntime::execute(
        SqlExec::Tx(tx),
        "delete from seasons where season_id = {}
            and not exists (select 1 from episodes where season_id = {})",
        &[SqlArg::Text(old_season.clone()), SqlArg::Text(old_season)],
    )
    .await?;
    Ok(())
}

pub(super) async fn upsert_episode_tx(
    transaction: &mut SqlTx<'_>,
    series_id: SeriesId,
    season_id: SeasonId,
    metadata: &ResolvedEpisodeMetadata,
    fallback_runtime_ms: Option<u64>,
) -> Result<EpisodeRecord> {
    let runtime_ms = metadata.runtime_ms.or(fallback_runtime_ms);
    if let Some(existing) =
        load_episode_by_number_tx(transaction, season_id, metadata.episode_number).await?
    {
        let locked = load_override(
            SqlExec::Tx(transaction),
            LibraryItemKind::Episode,
            &existing.id.to_string(),
        )
        .await?
        .locked;
        let mut metadata = metadata.clone();
        keep_locked_episode(&mut metadata, &existing, &locked);
        if should_apply_incoming_metadata(
            existing.metadata_enrichment_state,
            metadata.enrichment_state,
        ) {
            SqlRuntime::execute(
                SqlExec::Tx(transaction),
                "
                update episodes
                set title = {},
                    summary = {},
                    runtime_ms = {},
                    aired_on = {},
                    absolute_number = {},
                    is_filler = {},
                    is_recap = {},
                    metadata_enrichment_state = {},
                    metadata_provider = {},
                    metadata_enriched_at_ms = {},
                    metadata_complete = {},
                    updated_at_ms = {}
                where episode_id = {}
                ",
                &[
                    SqlArg::Text(metadata.title.clone()),
                    SqlArg::OptText(metadata.summary.clone()),
                    opt_u64_arg(runtime_ms, "runtime_ms")?,
                    SqlArg::OptText(metadata.aired_on.clone()),
                    SqlArg::OptI64(metadata.absolute_number.map(i64::from)),
                    SqlArg::Bool(metadata.is_filler),
                    SqlArg::Bool(metadata.is_recap),
                    SqlArg::Text(metadata.enrichment_state.as_str().to_string()),
                    SqlArg::OptText(metadata.provider.clone()),
                    opt_u64_arg(Some(metadata.enriched_at_ms), "metadata_enriched_at_ms")?,
                    SqlArg::Bool(true),
                    SqlArg::I64(i64_from_u64(TimestampMs::now().0, "updated_at_ms")?),
                    SqlArg::Text(existing.id.to_string()),
                ],
            )
            .await?;
        } else {
            SqlRuntime::execute(
                SqlExec::Tx(transaction),
                "
                update episodes
                set metadata_complete = {},
                    updated_at_ms = {}
                where episode_id = {}
                ",
                &[
                    SqlArg::Bool(true),
                    SqlArg::I64(i64_from_u64(TimestampMs::now().0, "updated_at_ms")?),
                    SqlArg::Text(existing.id.to_string()),
                ],
            )
            .await?;
        }
        return load_episode(SqlExec::Tx(transaction), existing.id)
            .await?
            .ok_or_else(|| anyhow!("episode not found after update"));
    }

    let episode_id = EpisodeId::new();
    let now_ms = TimestampMs::now().0;
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "
        insert into episodes (
            episode_id,
            series_id,
            season_id,
            title,
            episode_number,
            summary,
            runtime_ms,
            aired_on,
            absolute_number,
            is_filler,
            is_recap,
            metadata_enrichment_state,
            metadata_provider,
            metadata_enriched_at_ms,
            metadata_complete,
            created_at_ms,
            updated_at_ms
        )
        values ({}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {})
        ",
        &[
            SqlArg::Text(episode_id.to_string()),
            SqlArg::Text(series_id.to_string()),
            SqlArg::Text(season_id.to_string()),
            SqlArg::Text(metadata.title.clone()),
            SqlArg::I64(i64::from(metadata.episode_number)),
            SqlArg::OptText(metadata.summary.clone()),
            opt_u64_arg(runtime_ms, "runtime_ms")?,
            SqlArg::OptText(metadata.aired_on.clone()),
            SqlArg::OptI64(metadata.absolute_number.map(i64::from)),
            SqlArg::Bool(metadata.is_filler),
            SqlArg::Bool(metadata.is_recap),
            SqlArg::Text(metadata.enrichment_state.as_str().to_string()),
            SqlArg::OptText(metadata.provider.clone()),
            opt_u64_arg(Some(metadata.enriched_at_ms), "metadata_enriched_at_ms")?,
            SqlArg::Bool(true),
            SqlArg::I64(i64_from_u64(now_ms, "created_at_ms")?),
            SqlArg::I64(i64_from_u64(now_ms, "updated_at_ms")?),
        ],
    )
    .await?;
    load_episode(SqlExec::Tx(transaction), episode_id)
        .await?
        .ok_or_else(|| anyhow!("episode not found after insert"))
}

pub(super) async fn load_episode_by_number_tx(
    transaction: &mut SqlTx<'_>,
    season_id: SeasonId,
    episode_number: u32,
) -> Result<Option<EpisodeRecord>> {
    let sql = format!(
        "
                select
                    {EPISODE_SELECT_COLUMNS}
                from episodes
                where season_id = {{}}
                  and episode_number = {{}}
                limit 1
                "
    );
    SqlRuntime::fetch_optional(
        SqlExec::Tx(transaction),
        &sql,
        &[
            SqlArg::Text(season_id.to_string()),
            SqlArg::I64(i64::from(episode_number)),
        ],
    )
    .await?
    .as_ref()
    .map(map_episode_record)
    .transpose()
}

pub(super) async fn attach_source_owner_tx(
    transaction: &mut SqlTx<'_>,
    media_source_id: MediaSourceId,
    owner_kind: LibraryItemKind,
    owner_id: String,
) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "
        update media_sources
        set owner_kind = {},
            owner_id = {},
            updated_at_ms = {}
        where media_source_id = {}
        ",
        &[
            SqlArg::Text(owner_kind.as_str().to_string()),
            SqlArg::Text(owner_id),
            SqlArg::I64(i64_from_u64(TimestampMs::now().0, "updated_at_ms")?),
            SqlArg::Text(media_source_id.to_string()),
        ],
    )
    .await?;
    Ok(())
}

pub(super) async fn mark_metadata_complete_tx(
    transaction: &mut SqlTx<'_>,
    candidate_id: IngestCandidateId,
) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "
        update ingest_candidates
        set ingest_status = 'resolved',
            metadata_status = 'complete',
            updated_at_ms = {},
            unavailable_at_ms = null
        where ingest_candidate_id = {}
        ",
        &[
            SqlArg::I64(i64_from_u64(TimestampMs::now().0, "updated_at_ms")?),
            SqlArg::Text(candidate_id.to_string()),
        ],
    )
    .await?;
    Ok(())
}

pub(super) async fn sync_external_refs_tx(
    transaction: &mut SqlTx<'_>,
    owner_kind: LibraryItemKind,
    owner_id: &str,
    refs: &[ResolvedExternalRef],
    preserve_existing: bool,
) -> Result<()> {
    if preserve_existing {
        return Ok(());
    }

    let mut deduped = HashMap::<String, String>::new();
    for reference in refs {
        if reference.namespace.trim().is_empty() || reference.value.trim().is_empty() {
            continue;
        }
        deduped.insert(
            reference.namespace.trim().to_string(),
            reference.value.trim().to_string(),
        );
    }

    if deduped.is_empty() {
        SqlRuntime::execute(
            SqlExec::Tx(transaction),
            "
            delete from metadata_external_refs
            where owner_kind = {} and owner_id = {}
            ",
            &[
                SqlArg::Text(owner_kind.as_str().to_string()),
                SqlArg::Text(owner_id.to_string()),
            ],
        )
        .await?;
        return Ok(());
    }

    for (namespace, value) in &deduped {
        SqlRuntime::execute(
            SqlExec::Tx(transaction),
            "
            insert into metadata_external_refs (owner_kind, owner_id, namespace, value)
            values ({}, {}, {}, {})
            on conflict(owner_kind, owner_id, namespace) do update
            set value = excluded.value
            ",
            &[
                SqlArg::Text(owner_kind.as_str().to_string()),
                SqlArg::Text(owner_id.to_string()),
                SqlArg::Text(namespace.clone()),
                SqlArg::Text(value.clone()),
            ],
        )
        .await?;
    }

    let placeholders = sql_in_clause(deduped.len());
    let sql = format!(
        "
        delete from metadata_external_refs
        where owner_kind = {{}}
          and owner_id = {{}}
          and namespace not in ({placeholders})
        "
    );
    let mut params = vec![
        SqlArg::Text(owner_kind.as_str().to_string()),
        SqlArg::Text(owner_id.to_string()),
    ];
    for namespace in deduped.keys() {
        params.push(SqlArg::Text(namespace.clone()));
    }
    SqlRuntime::execute(SqlExec::Tx(transaction), &sql, &params).await?;
    Ok(())
}

pub(super) fn should_apply_incoming_metadata(
    existing: Option<MetadataEnrichmentState>,
    incoming: MetadataEnrichmentState,
) -> bool {
    incoming == MetadataEnrichmentState::SmgEnriched
        || existing != Some(MetadataEnrichmentState::SmgEnriched)
}

pub(super) fn should_preserve_existing_refs(
    existing: Option<MetadataEnrichmentState>,
    incoming: MetadataEnrichmentState,
) -> bool {
    !should_apply_incoming_metadata(existing, incoming)
}

pub(super) async fn load_movie(
    exec: SqlExec<'_, '_>,
    movie_id: MovieId,
) -> Result<Option<MovieRecord>> {
    let sql = format!(
        "
        select
            {MOVIE_SELECT_COLUMNS}
        from movies
        where movie_id = {{}}
        "
    );
    SqlRuntime::fetch_optional(exec, &sql, &[SqlArg::Text(movie_id.to_string())])
        .await?
        .as_ref()
        .map(map_movie_sql_row)
        .transpose()
}

pub(super) async fn load_series(
    exec: SqlExec<'_, '_>,
    series_id: SeriesId,
) -> Result<Option<SeriesRecord>> {
    let sql = format!(
        "
        select
            {SERIES_SELECT_COLUMNS}
        from series
        where series_id = {{}}
        "
    );
    SqlRuntime::fetch_optional(exec, &sql, &[SqlArg::Text(series_id.to_string())])
        .await?
        .as_ref()
        .map(map_series_sql_row)
        .transpose()
}

pub(super) async fn load_season(
    exec: SqlExec<'_, '_>,
    season_id: SeasonId,
) -> Result<Option<SeasonRecord>> {
    SqlRuntime::fetch_optional(
        exec,
        "
        select
            season_id,
            series_id,
            season_number,
            title,
            created_at_ms,
            updated_at_ms
        from seasons
        where season_id = {}
        ",
        &[SqlArg::Text(season_id.to_string())],
    )
    .await?
    .as_ref()
    .map(map_season_sql_row)
    .transpose()
}

pub(super) async fn load_episode(
    exec: SqlExec<'_, '_>,
    episode_id: EpisodeId,
) -> Result<Option<EpisodeRecord>> {
    let sql = format!(
        "
        select
            {EPISODE_SELECT_COLUMNS}
        from episodes
        where episode_id = {{}}
        "
    );
    SqlRuntime::fetch_optional(exec, &sql, &[SqlArg::Text(episode_id.to_string())])
        .await?
        .as_ref()
        .map(map_episode_sql_row)
        .transpose()
}
