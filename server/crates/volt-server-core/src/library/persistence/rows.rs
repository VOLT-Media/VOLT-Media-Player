use std::path::Path;

use anyhow::{Context, Result, anyhow};
use volt_model::identity::ids::LibraryId;
use volt_model::library::{
    IngestStatus, LibraryItemKind, MediaSourceAvailability, MediaSourceProbeStatus,
    MetadataEnrichmentState, MetadataStatus,
};

use crate::library::model::ScannedMediaFile;
use crate::library::record::{
    EpisodeRecord, IngestCandidateRecord, IngestCandidateWithSourceRecord, LibraryRootRecord,
    MediaSourceRecord, MetadataExternalRefRecord, MovieRecord, SeasonRecord, SeriesRecord,
};
use crate::library::scanner::filesystem::deep_fingerprint_file;
use crate::persistence::sql::runtime::{SqlArg, SqlRow};

pub(super) fn map_root_sql_row(row: &SqlRow) -> Result<LibraryRootRecord> {
    let id = row.text("library_root_id")?;
    Ok(LibraryRootRecord {
        id: id
            .parse::<LibraryId>()
            .with_context(|| format!("invalid library_root_id {id}"))?,
        name: row.text("name")?,
        path: row.text("path")?,
        collection_type: row.opt_text("collection_type")?,
        enabled: row.bool("enabled")?,
        created_at_ms: u64_from_i64(row.i64("created_at_ms")?, "created_at_ms")?,
    })
}

pub(super) fn parse_sql_id<T>(value: String, field: &str) -> Result<T>
where
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    value.parse().map_err(|error| anyhow!("{field}: {error}"))
}

pub(super) fn opt_u16_sql(row: &SqlRow, column: &str) -> Result<Option<u16>> {
    row.opt_i64(column)?
        .map(|value| u16::try_from(value).with_context(|| format!("{column} out of range")))
        .transpose()
}

pub(super) fn u32_sql(row: &SqlRow, column: &str) -> Result<u32> {
    u32::try_from(row.i64(column)?).with_context(|| format!("{column} out of range"))
}

pub(super) fn opt_u32_sql(row: &SqlRow, column: &str) -> Result<Option<u32>> {
    row.opt_i64(column)?
        .map(|value| u32::try_from(value).with_context(|| format!("{column} out of range")))
        .transpose()
}

pub(super) fn map_movie_sql_row(row: &SqlRow) -> Result<MovieRecord> {
    Ok(MovieRecord {
        id: parse_sql_id(row.text("movie_id")?, "movie_id")?,
        library_root_id: parse_sql_id(row.text("library_root_id")?, "library_root_id")?,
        title: row.text("title")?,
        sort_title: row.opt_text("sort_title")?,
        summary: row.opt_text("summary")?,
        release_year: opt_u16_sql(row, "release_year")?,
        release_date: row.opt_text("release_date")?,
        poster_url: row.opt_text("poster_url")?,
        runtime_ms: row
            .opt_i64("runtime_ms")?
            .map(|value| u64_from_i64(value, "runtime_ms"))
            .transpose()?,
        status: row.opt_text("status")?,
        studio: row.opt_text("studio")?,
        language: row.opt_text("language")?,
        metadata_enrichment_state: row
            .opt_text("metadata_enrichment_state")?
            .as_deref()
            .and_then(MetadataEnrichmentState::parse),
        metadata_provider: row.opt_text("metadata_provider")?,
        metadata_enriched_at_ms: row
            .opt_i64("metadata_enriched_at_ms")?
            .map(|value| u64_from_i64(value, "metadata_enriched_at_ms"))
            .transpose()?,
        metadata_complete: row.bool("metadata_complete")?,
        created_at_ms: u64_from_i64(row.i64("created_at_ms")?, "created_at_ms")?,
        updated_at_ms: u64_from_i64(row.i64("updated_at_ms")?, "updated_at_ms")?,
    })
}

pub(super) fn map_series_sql_row(row: &SqlRow) -> Result<SeriesRecord> {
    Ok(SeriesRecord {
        id: parse_sql_id(row.text("series_id")?, "series_id")?,
        library_root_id: parse_sql_id(row.text("library_root_id")?, "library_root_id")?,
        title: row.text("title")?,
        sort_title: row.opt_text("sort_title")?,
        summary: row.opt_text("summary")?,
        year: opt_u16_sql(row, "year")?,
        first_aired_on: row.opt_text("first_aired_on")?,
        poster_url: row.opt_text("poster_url")?,
        runtime_ms: row
            .opt_i64("runtime_ms")?
            .map(|value| u64_from_i64(value, "runtime_ms"))
            .transpose()?,
        status: row.opt_text("status")?,
        network: row.opt_text("network")?,
        country: row.opt_text("country")?,
        language: row.opt_text("language")?,
        metadata_enrichment_state: row
            .opt_text("metadata_enrichment_state")?
            .as_deref()
            .and_then(MetadataEnrichmentState::parse),
        metadata_provider: row.opt_text("metadata_provider")?,
        metadata_enriched_at_ms: row
            .opt_i64("metadata_enriched_at_ms")?
            .map(|value| u64_from_i64(value, "metadata_enriched_at_ms"))
            .transpose()?,
        metadata_complete: row.bool("metadata_complete")?,
        created_at_ms: u64_from_i64(row.i64("created_at_ms")?, "created_at_ms")?,
        updated_at_ms: u64_from_i64(row.i64("updated_at_ms")?, "updated_at_ms")?,
    })
}

pub(super) fn map_season_sql_row(row: &SqlRow) -> Result<SeasonRecord> {
    Ok(SeasonRecord {
        id: parse_sql_id(row.text("season_id")?, "season_id")?,
        series_id: parse_sql_id(row.text("series_id")?, "series_id")?,
        season_number: u32_sql(row, "season_number")?,
        title: row.text("title")?,
        created_at_ms: u64_from_i64(row.i64("created_at_ms")?, "created_at_ms")?,
        updated_at_ms: u64_from_i64(row.i64("updated_at_ms")?, "updated_at_ms")?,
    })
}

pub(super) fn map_episode_sql_row(row: &SqlRow) -> Result<EpisodeRecord> {
    Ok(EpisodeRecord {
        id: parse_sql_id(row.text("episode_id")?, "episode_id")?,
        series_id: parse_sql_id(row.text("series_id")?, "series_id")?,
        season_id: parse_sql_id(row.text("season_id")?, "season_id")?,
        title: row.text("title")?,
        episode_number: u32_sql(row, "episode_number")?,
        summary: row.opt_text("summary")?,
        runtime_ms: row
            .opt_i64("runtime_ms")?
            .map(|value| u64_from_i64(value, "runtime_ms"))
            .transpose()?,
        aired_on: row.opt_text("aired_on")?,
        absolute_number: opt_u32_sql(row, "absolute_number")?,
        is_filler: row.bool("is_filler")?,
        is_recap: row.bool("is_recap")?,
        metadata_enrichment_state: row
            .opt_text("metadata_enrichment_state")?
            .as_deref()
            .and_then(MetadataEnrichmentState::parse),
        metadata_provider: row.opt_text("metadata_provider")?,
        metadata_enriched_at_ms: row
            .opt_i64("metadata_enriched_at_ms")?
            .map(|value| u64_from_i64(value, "metadata_enriched_at_ms"))
            .transpose()?,
        metadata_complete: row.bool("metadata_complete")?,
        created_at_ms: u64_from_i64(row.i64("created_at_ms")?, "created_at_ms")?,
        updated_at_ms: u64_from_i64(row.i64("updated_at_ms")?, "updated_at_ms")?,
    })
}

pub(super) fn map_media_source_sql_row(row: &SqlRow) -> Result<MediaSourceRecord> {
    let availability = row.text("availability_status")?;
    let probe_status = row.text("probe_status")?;
    Ok(MediaSourceRecord {
        id: parse_sql_id(row.text("media_source_id")?, "media_source_id")?,
        library_root_id: parse_sql_id(row.text("library_root_id")?, "library_root_id")?,
        owner_kind: row
            .opt_text("owner_kind")?
            .as_deref()
            .and_then(LibraryItemKind::parse),
        owner_id: row.opt_text("owner_id")?,
        path: row.text("absolute_path")?,
        relative_path: row.text("relative_path")?,
        display_name: row.text("display_name")?,
        file_size_bytes: u64_from_i64(row.i64("file_size_bytes")?, "file_size_bytes")?,
        modified_at_ms: u64_from_i64(row.i64("modified_at_ms")?, "modified_at_ms")?,
        source_signature_scheme: row.text("source_signature_scheme")?,
        source_signature_value: row.text("source_signature_value")?,
        file_signature: row.text("file_signature")?,
        availability: MediaSourceAvailability::parse(&availability)
            .ok_or_else(|| anyhow!("invalid media source availability {availability}"))?,
        probe_status: MediaSourceProbeStatus::parse(&probe_status)
            .ok_or_else(|| anyhow!("invalid media source probe status {probe_status}"))?,
        probe_error: row.opt_text("probe_error")?,
        technical_details_json: row.opt_text("technical_details_json")?,
        created_at_ms: u64_from_i64(row.i64("created_at_ms")?, "created_at_ms")?,
        updated_at_ms: u64_from_i64(row.i64("updated_at_ms")?, "updated_at_ms")?,
        last_seen_at_ms: u64_from_i64(row.i64("last_seen_at_ms")?, "last_seen_at_ms")?,
        unavailable_at_ms: row
            .opt_i64("unavailable_at_ms")?
            .map(|value| u64_from_i64(value, "unavailable_at_ms"))
            .transpose()?,
    })
}

pub(super) fn map_metadata_external_ref_sql_row(row: &SqlRow) -> Result<MetadataExternalRefRecord> {
    let owner_kind = row.text("owner_kind")?;
    Ok(MetadataExternalRefRecord {
        owner_kind: LibraryItemKind::parse(&owner_kind)
            .ok_or_else(|| anyhow!("invalid library item kind {owner_kind}"))?,
        owner_id: row.text("owner_id")?,
        namespace: row.text("namespace")?,
        value: row.text("value")?,
    })
}

pub(super) fn i64_from_u64(value: u64, field: &str) -> Result<i64> {
    i64::try_from(value).with_context(|| format!("{field} does not fit in SQL integer"))
}

pub(super) fn u64_from_i64(value: i64, field: &str) -> Result<u64> {
    u64::try_from(value).with_context(|| format!("{field} is negative"))
}

pub(super) fn source_signature_key(scheme: &str, value: &str) -> String {
    format!("{scheme}:{value}")
}

pub(super) fn scanned_source_signature_key(scanned: &ScannedMediaFile) -> String {
    source_signature_key(
        &scanned.source_signature_scheme,
        &scanned.source_signature_value,
    )
}

pub(super) fn record_source_signature_key(record: &MediaSourceRecord) -> String {
    source_signature_key(
        &record.source_signature_scheme,
        &record.source_signature_value,
    )
}

pub(super) fn deep_fingerprint_for_scanned(scanned: &ScannedMediaFile) -> Option<String> {
    deep_fingerprint_file(Path::new(&scanned.absolute_path), scanned.file_size_bytes)
        .map_err(|error| {
            tracing::warn!(
                path = %scanned.absolute_path,
                error = %error,
                "failed to compute deep fingerprint for scanned media source"
            );
            error
        })
        .ok()
}

pub(super) fn deep_fingerprint_for_record(record: &MediaSourceRecord) -> Option<String> {
    if !record.file_signature.is_empty() && record.file_signature != record.source_signature_value {
        return Some(record.file_signature.clone());
    }
    deep_fingerprint_file(Path::new(&record.path), record.file_size_bytes)
        .map_err(|error| {
            tracing::warn!(
                path = %record.path,
                error = %error,
                "failed to compute deep fingerprint for stored media source"
            );
            error
        })
        .ok()
}

pub(super) fn map_movie_record(row: &SqlRow) -> Result<MovieRecord> {
    Ok(MovieRecord {
        id: parse_id(row.text("movie_id")?, "movie_id")?,
        library_root_id: parse_id(row.text("library_root_id")?, "library_root_id")?,
        title: row.text("title")?,
        sort_title: row.opt_text("sort_title")?,
        summary: row.opt_text("summary")?,
        release_year: opt_u16(row.opt_i64("release_year")?, "release_year")?,
        release_date: row.opt_text("release_date")?,
        poster_url: row.opt_text("poster_url")?,
        runtime_ms: opt_u64(row.opt_i64("runtime_ms")?, "runtime_ms")?,
        status: row.opt_text("status")?,
        studio: row.opt_text("studio")?,
        language: row.opt_text("language")?,
        metadata_enrichment_state: row
            .opt_text("metadata_enrichment_state")?
            .as_deref()
            .and_then(MetadataEnrichmentState::parse),
        metadata_provider: row.opt_text("metadata_provider")?,
        metadata_enriched_at_ms: opt_u64(
            row.opt_i64("metadata_enriched_at_ms")?,
            "metadata_enriched_at_ms",
        )?,
        metadata_complete: row.bool("metadata_complete")?,
        created_at_ms: u64_from_i64(row.i64("created_at_ms")?, "created_at_ms")?,
        updated_at_ms: u64_from_i64(row.i64("updated_at_ms")?, "updated_at_ms")?,
    })
}

pub(super) fn map_series_record(row: &SqlRow) -> Result<SeriesRecord> {
    Ok(SeriesRecord {
        id: parse_id(row.text("series_id")?, "series_id")?,
        library_root_id: parse_id(row.text("library_root_id")?, "library_root_id")?,
        title: row.text("title")?,
        sort_title: row.opt_text("sort_title")?,
        summary: row.opt_text("summary")?,
        year: opt_u16(row.opt_i64("year")?, "year")?,
        first_aired_on: row.opt_text("first_aired_on")?,
        poster_url: row.opt_text("poster_url")?,
        runtime_ms: opt_u64(row.opt_i64("runtime_ms")?, "runtime_ms")?,
        status: row.opt_text("status")?,
        network: row.opt_text("network")?,
        country: row.opt_text("country")?,
        language: row.opt_text("language")?,
        metadata_enrichment_state: row
            .opt_text("metadata_enrichment_state")?
            .as_deref()
            .and_then(MetadataEnrichmentState::parse),
        metadata_provider: row.opt_text("metadata_provider")?,
        metadata_enriched_at_ms: opt_u64(
            row.opt_i64("metadata_enriched_at_ms")?,
            "metadata_enriched_at_ms",
        )?,
        metadata_complete: row.bool("metadata_complete")?,
        created_at_ms: u64_from_i64(row.i64("created_at_ms")?, "created_at_ms")?,
        updated_at_ms: u64_from_i64(row.i64("updated_at_ms")?, "updated_at_ms")?,
    })
}

pub(super) fn map_season_record(row: &SqlRow) -> Result<SeasonRecord> {
    Ok(SeasonRecord {
        id: parse_id(row.text("season_id")?, "season_id")?,
        series_id: parse_id(row.text("series_id")?, "series_id")?,
        season_number: u32_from_i64(row.i64("season_number")?, "season_number")?,
        title: row.text("title")?,
        created_at_ms: u64_from_i64(row.i64("created_at_ms")?, "created_at_ms")?,
        updated_at_ms: u64_from_i64(row.i64("updated_at_ms")?, "updated_at_ms")?,
    })
}

pub(super) fn map_episode_record(row: &SqlRow) -> Result<EpisodeRecord> {
    Ok(EpisodeRecord {
        id: parse_id(row.text("episode_id")?, "episode_id")?,
        series_id: parse_id(row.text("series_id")?, "series_id")?,
        season_id: parse_id(row.text("season_id")?, "season_id")?,
        title: row.text("title")?,
        episode_number: u32_from_i64(row.i64("episode_number")?, "episode_number")?,
        summary: row.opt_text("summary")?,
        runtime_ms: opt_u64(row.opt_i64("runtime_ms")?, "runtime_ms")?,
        aired_on: row.opt_text("aired_on")?,
        absolute_number: opt_u32(row.opt_i64("absolute_number")?, "absolute_number")?,
        is_filler: row.bool("is_filler")?,
        is_recap: row.bool("is_recap")?,
        metadata_enrichment_state: row
            .opt_text("metadata_enrichment_state")?
            .as_deref()
            .and_then(MetadataEnrichmentState::parse),
        metadata_provider: row.opt_text("metadata_provider")?,
        metadata_enriched_at_ms: opt_u64(
            row.opt_i64("metadata_enriched_at_ms")?,
            "metadata_enriched_at_ms",
        )?,
        metadata_complete: row.bool("metadata_complete")?,
        created_at_ms: u64_from_i64(row.i64("created_at_ms")?, "created_at_ms")?,
        updated_at_ms: u64_from_i64(row.i64("updated_at_ms")?, "updated_at_ms")?,
    })
}

pub(super) fn map_media_source_record(row: &SqlRow) -> Result<MediaSourceRecord> {
    map_media_source_record_with_prefix(row, "")
}

pub(super) fn map_media_source_record_with_prefix(
    row: &SqlRow,
    prefix: &str,
) -> Result<MediaSourceRecord> {
    Ok(MediaSourceRecord {
        id: parse_id(text_col(row, prefix, "media_source_id")?, "media_source_id")?,
        library_root_id: parse_id(text_col(row, prefix, "library_root_id")?, "library_root_id")?,
        owner_kind: opt_text_col(row, prefix, "owner_kind")?
            .as_deref()
            .and_then(LibraryItemKind::parse),
        owner_id: opt_text_col(row, prefix, "owner_id")?,
        path: text_col(row, prefix, "absolute_path")?,
        relative_path: text_col(row, prefix, "relative_path")?,
        display_name: text_col(row, prefix, "display_name")?,
        file_size_bytes: u64_from_i64(i64_col(row, prefix, "file_size_bytes")?, "file_size_bytes")?,
        modified_at_ms: u64_from_i64(i64_col(row, prefix, "modified_at_ms")?, "modified_at_ms")?,
        source_signature_scheme: text_col(row, prefix, "source_signature_scheme")?,
        source_signature_value: text_col(row, prefix, "source_signature_value")?,
        file_signature: text_col(row, prefix, "file_signature")?,
        availability: parse_availability(text_col(row, prefix, "availability_status")?)?,
        probe_status: parse_probe_status(text_col(row, prefix, "probe_status")?)?,
        probe_error: opt_text_col(row, prefix, "probe_error")?,
        technical_details_json: opt_text_col(row, prefix, "technical_details_json")?,
        created_at_ms: u64_from_i64(i64_col(row, prefix, "created_at_ms")?, "created_at_ms")?,
        updated_at_ms: u64_from_i64(i64_col(row, prefix, "updated_at_ms")?, "updated_at_ms")?,
        last_seen_at_ms: u64_from_i64(i64_col(row, prefix, "last_seen_at_ms")?, "last_seen_at_ms")?,
        unavailable_at_ms: opt_u64(
            opt_i64_col(row, prefix, "unavailable_at_ms")?,
            "unavailable_at_ms",
        )?,
    })
}

pub(super) fn map_ingest_candidate_with_source_record(
    row: &SqlRow,
) -> Result<IngestCandidateWithSourceRecord> {
    Ok(IngestCandidateWithSourceRecord {
        candidate: IngestCandidateRecord {
            id: parse_id(
                row.text("candidate_ingest_candidate_id")?,
                "candidate_ingest_candidate_id",
            )?,
            library_root_id: parse_id(
                row.text("candidate_library_root_id")?,
                "candidate_library_root_id",
            )?,
            media_source_id: parse_id(
                row.text("candidate_media_source_id")?,
                "candidate_media_source_id",
            )?,
            ingest_status: parse_ingest_status(row.text("candidate_ingest_status")?)?,
            metadata_status: parse_metadata_status(row.text("candidate_metadata_status")?)?,
            discovered_at_ms: u64_from_i64(
                row.i64("candidate_discovered_at_ms")?,
                "candidate_discovered_at_ms",
            )?,
            updated_at_ms: u64_from_i64(
                row.i64("candidate_updated_at_ms")?,
                "candidate_updated_at_ms",
            )?,
            unavailable_at_ms: opt_u64(
                row.opt_i64("candidate_unavailable_at_ms")?,
                "candidate_unavailable_at_ms",
            )?,
        },
        source: map_media_source_record_with_prefix(row, "source_")?,
    })
}

pub(super) fn text_col(row: &SqlRow, prefix: &str, column: &str) -> Result<String> {
    if prefix.is_empty() {
        row.text(column)
    } else {
        row.text(&format!("{prefix}{column}"))
    }
}

pub(super) fn opt_text_col(row: &SqlRow, prefix: &str, column: &str) -> Result<Option<String>> {
    if prefix.is_empty() {
        row.opt_text(column)
    } else {
        row.opt_text(&format!("{prefix}{column}"))
    }
}

pub(super) fn i64_col(row: &SqlRow, prefix: &str, column: &str) -> Result<i64> {
    if prefix.is_empty() {
        row.i64(column)
    } else {
        row.i64(&format!("{prefix}{column}"))
    }
}

pub(super) fn opt_i64_col(row: &SqlRow, prefix: &str, column: &str) -> Result<Option<i64>> {
    if prefix.is_empty() {
        row.opt_i64(column)
    } else {
        row.opt_i64(&format!("{prefix}{column}"))
    }
}

pub(super) fn parse_id<T>(value: String, field: &str) -> Result<T>
where
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    value.parse().map_err(|error| anyhow!("{field}: {error}"))
}

pub(super) fn parse_ingest_status(value: String) -> Result<IngestStatus> {
    IngestStatus::parse(&value).ok_or_else(|| anyhow!("invalid ingest status {value}"))
}

pub(super) fn parse_metadata_status(value: String) -> Result<MetadataStatus> {
    MetadataStatus::parse(&value).ok_or_else(|| anyhow!("invalid metadata status {value}"))
}

pub(super) fn parse_probe_status(value: String) -> Result<MediaSourceProbeStatus> {
    MediaSourceProbeStatus::parse(&value).ok_or_else(|| anyhow!("invalid probe status {value}"))
}

pub(super) fn parse_availability(value: String) -> Result<MediaSourceAvailability> {
    MediaSourceAvailability::parse(&value)
        .ok_or_else(|| anyhow!("invalid availability status {value}"))
}

pub(super) fn opt_u16(value: Option<i64>, field: &str) -> Result<Option<u16>> {
    value
        .map(|value| u16::try_from(value).with_context(|| format!("{field} is out of range")))
        .transpose()
}

pub(super) fn opt_u32(value: Option<i64>, field: &str) -> Result<Option<u32>> {
    value
        .map(|value| u32::try_from(value).with_context(|| format!("{field} is out of range")))
        .transpose()
}

pub(super) fn opt_u64(value: Option<i64>, field: &str) -> Result<Option<u64>> {
    value.map(|value| u64_from_i64(value, field)).transpose()
}

pub(super) fn u32_from_i64(value: i64, field: &str) -> Result<u32> {
    u32::try_from(value).with_context(|| format!("{field} is negative or too large"))
}

pub(super) fn opt_u16_arg(value: Option<u16>) -> SqlArg {
    SqlArg::OptI64(value.map(i64::from))
}

pub(super) fn opt_u64_arg(value: Option<u64>, field: &str) -> Result<SqlArg> {
    Ok(SqlArg::OptI64(
        value.map(|value| i64_from_u64(value, field)).transpose()?,
    ))
}
