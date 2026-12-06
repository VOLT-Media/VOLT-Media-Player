use anyhow::Result;
use volt_model::identity::ids::{IngestCandidateId, LibraryId, MediaSourceId};

use crate::library::model::ScannedMediaFile;
use crate::library::record::MediaSourceRecord;
use crate::persistence::sql::runtime::{SqlArg, SqlExec, SqlRuntime, SqlTx};

use super::rows::{deep_fingerprint_for_scanned, i64_from_u64, map_media_source_sql_row};

pub(super) async fn insert_new_source_tx(
    transaction: &mut SqlTx<'_>,
    root_id: LibraryId,
    scanned: &ScannedMediaFile,
    now_ms: u64,
) -> Result<()> {
    let media_source_id = MediaSourceId::new();
    let candidate_id = IngestCandidateId::new();
    let file_signature = deep_fingerprint_for_scanned(scanned).unwrap_or_default();
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "
        insert into media_sources (
            media_source_id, library_root_id, owner_kind, owner_id, absolute_path, relative_path,
            display_name, file_size_bytes, modified_at_ms, source_signature_scheme,
            source_signature_value, file_signature, availability_status, probe_status, probe_error,
            technical_details_json, duration_ms, container, video_codec, video_profile, video_level,
            video_bit_depth, video_chroma_subsampling, width, height, frame_rate, bitrate_bps,
            audio_tracks_json, subtitle_tracks_json, created_at_ms, updated_at_ms, last_seen_at_ms,
            unavailable_at_ms
        )
        values ({}, {}, null, null, {}, {}, {}, {}, {}, {}, {}, {}, 'available', 'pending', null,
                null, null, null, null, null, null, null, null, null, null, null, null, '[]', '[]',
                {}, {}, {}, null)
        ",
        &[
            SqlArg::Text(media_source_id.to_string()),
            SqlArg::Text(root_id.to_string()),
            SqlArg::Text(scanned.absolute_path.clone()),
            SqlArg::Text(scanned.relative_path.clone()),
            SqlArg::Text(scanned.display_name.clone()),
            SqlArg::I64(i64_from_u64(scanned.file_size_bytes, "file_size_bytes")?),
            SqlArg::I64(i64_from_u64(scanned.modified_at_ms, "modified_at_ms")?),
            SqlArg::Text(scanned.source_signature_scheme.clone()),
            SqlArg::Text(scanned.source_signature_value.clone()),
            SqlArg::Text(file_signature),
            SqlArg::I64(i64_from_u64(now_ms, "created_at_ms")?),
            SqlArg::I64(i64_from_u64(now_ms, "updated_at_ms")?),
            SqlArg::I64(i64_from_u64(now_ms, "last_seen_at_ms")?),
        ],
    )
    .await?;
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "
        insert into ingest_candidates (
            ingest_candidate_id, library_root_id, media_source_id, ingest_status,
            metadata_status, discovered_at_ms, updated_at_ms, unavailable_at_ms
        )
        values ({}, {}, {}, 'discovered', 'pending', {}, {}, null)
        ",
        &[
            SqlArg::Text(candidate_id.to_string()),
            SqlArg::Text(root_id.to_string()),
            SqlArg::Text(media_source_id.to_string()),
            SqlArg::I64(i64_from_u64(now_ms, "discovered_at_ms")?),
            SqlArg::I64(i64_from_u64(now_ms, "updated_at_ms")?),
        ],
    )
    .await?;
    Ok(())
}

pub(super) async fn update_seen_source_tx(
    transaction: &mut SqlTx<'_>,
    media_source_id: MediaSourceId,
    scanned: &ScannedMediaFile,
    now_ms: u64,
    moved: bool,
) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "
        update media_sources
        set absolute_path = {},
            relative_path = {},
            display_name = {},
            file_size_bytes = {},
            modified_at_ms = {},
            source_signature_scheme = {},
            source_signature_value = {},
            availability_status = 'available',
            updated_at_ms = {},
            last_seen_at_ms = {},
            unavailable_at_ms = null
        where media_source_id = {}
        ",
        &[
            SqlArg::Text(scanned.absolute_path.clone()),
            SqlArg::Text(scanned.relative_path.clone()),
            SqlArg::Text(scanned.display_name.clone()),
            SqlArg::I64(i64_from_u64(scanned.file_size_bytes, "file_size_bytes")?),
            SqlArg::I64(i64_from_u64(scanned.modified_at_ms, "modified_at_ms")?),
            SqlArg::Text(scanned.source_signature_scheme.clone()),
            SqlArg::Text(scanned.source_signature_value.clone()),
            SqlArg::I64(i64_from_u64(now_ms, "updated_at_ms")?),
            SqlArg::I64(i64_from_u64(now_ms, "last_seen_at_ms")?),
            SqlArg::Text(media_source_id.to_string()),
        ],
    )
    .await?;
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "
        update ingest_candidates
        set ingest_status = case
                when (select owner_kind from media_sources where media_source_id = {}) is not null then 'resolved'
                else 'discovered'
            end,
            metadata_status = case
                when (select owner_kind from media_sources where media_source_id = {}) is not null then metadata_status
                when {} then 'pending'
                else metadata_status
            end,
            updated_at_ms = {},
            unavailable_at_ms = null
        where media_source_id = {}
        ",
        &[
            SqlArg::Text(media_source_id.to_string()),
            SqlArg::Text(media_source_id.to_string()),
            SqlArg::Bool(moved),
            SqlArg::I64(i64_from_u64(now_ms, "updated_at_ms")?),
            SqlArg::Text(media_source_id.to_string()),
        ],
    )
    .await?;
    if moved {
        SqlRuntime::execute(
            SqlExec::Tx(transaction),
            "update media_sources set probe_error = null where media_source_id = {}",
            &[SqlArg::Text(media_source_id.to_string())],
        )
        .await?;
    }
    Ok(())
}

pub(super) async fn update_changed_source_tx(
    transaction: &mut SqlTx<'_>,
    media_source_id: MediaSourceId,
    scanned: &ScannedMediaFile,
    now_ms: u64,
) -> Result<()> {
    let file_signature = deep_fingerprint_for_scanned(scanned).unwrap_or_default();
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "
        update media_sources
        set absolute_path = {}, relative_path = {}, display_name = {}, file_size_bytes = {},
            modified_at_ms = {}, source_signature_scheme = {}, source_signature_value = {},
            file_signature = {}, owner_kind = null, owner_id = null, availability_status = 'available',
            probe_status = 'pending', probe_error = null, technical_details_json = null,
            duration_ms = null, container = null, video_codec = null, video_profile = null,
            video_level = null, video_bit_depth = null, video_chroma_subsampling = null,
            width = null, height = null, frame_rate = null, bitrate_bps = null,
            audio_tracks_json = '[]', subtitle_tracks_json = '[]', updated_at_ms = {},
            last_seen_at_ms = {}, unavailable_at_ms = null
        where media_source_id = {}
        ",
        &[
            SqlArg::Text(scanned.absolute_path.clone()),
            SqlArg::Text(scanned.relative_path.clone()),
            SqlArg::Text(scanned.display_name.clone()),
            SqlArg::I64(i64_from_u64(scanned.file_size_bytes, "file_size_bytes")?),
            SqlArg::I64(i64_from_u64(scanned.modified_at_ms, "modified_at_ms")?),
            SqlArg::Text(scanned.source_signature_scheme.clone()),
            SqlArg::Text(scanned.source_signature_value.clone()),
            SqlArg::Text(file_signature),
            SqlArg::I64(i64_from_u64(now_ms, "updated_at_ms")?),
            SqlArg::I64(i64_from_u64(now_ms, "last_seen_at_ms")?),
            SqlArg::Text(media_source_id.to_string()),
        ],
    )
    .await?;
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "
        update ingest_candidates
        set ingest_status = 'discovered',
            metadata_status = 'pending',
            updated_at_ms = {},
            unavailable_at_ms = null
        where media_source_id = {}
        ",
        &[
            SqlArg::I64(i64_from_u64(now_ms, "updated_at_ms")?),
            SqlArg::Text(media_source_id.to_string()),
        ],
    )
    .await?;
    Ok(())
}

pub(super) async fn mark_source_unavailable_tx(
    transaction: &mut SqlTx<'_>,
    media_source_id: MediaSourceId,
    now_ms: u64,
) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "
        update media_sources
        set availability_status = 'unavailable',
            updated_at_ms = {},
            unavailable_at_ms = {}
        where media_source_id = {}
        ",
        &[
            SqlArg::I64(i64_from_u64(now_ms, "updated_at_ms")?),
            SqlArg::I64(i64_from_u64(now_ms, "unavailable_at_ms")?),
            SqlArg::Text(media_source_id.to_string()),
        ],
    )
    .await?;
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "
        update ingest_candidates
        set ingest_status = 'unavailable',
            updated_at_ms = {},
            unavailable_at_ms = {}
        where media_source_id = {}
        ",
        &[
            SqlArg::I64(i64_from_u64(now_ms, "updated_at_ms")?),
            SqlArg::I64(i64_from_u64(now_ms, "unavailable_at_ms")?),
            SqlArg::Text(media_source_id.to_string()),
        ],
    )
    .await?;
    Ok(())
}

pub(super) async fn load_sources_for_root_tx(
    transaction: &mut SqlTx<'_>,
    root_id: LibraryId,
) -> Result<Vec<MediaSourceRecord>> {
    let rows = SqlRuntime::fetch_all(
        SqlExec::Tx(transaction),
        "
        select
            media_source_id, library_root_id, owner_kind, owner_id, absolute_path, relative_path,
            display_name, file_size_bytes, modified_at_ms, source_signature_scheme,
            source_signature_value, file_signature, availability_status, probe_status, probe_error,
            technical_details_json, created_at_ms, updated_at_ms, last_seen_at_ms, unavailable_at_ms
        from media_sources
        where library_root_id = {}
        order by created_at_ms asc, media_source_id asc
        ",
        &[SqlArg::Text(root_id.to_string())],
    )
    .await?;
    rows.iter().map(map_media_source_sql_row).collect()
}

pub(super) async fn load_source(
    exec: SqlExec<'_, '_>,
    media_source_id: MediaSourceId,
) -> Result<Option<MediaSourceRecord>> {
    SqlRuntime::fetch_optional(
        exec,
        "
        select
            media_source_id, library_root_id, owner_kind, owner_id, absolute_path, relative_path,
            display_name, file_size_bytes, modified_at_ms, source_signature_scheme,
            source_signature_value, file_signature, availability_status, probe_status, probe_error,
            technical_details_json, created_at_ms, updated_at_ms, last_seen_at_ms, unavailable_at_ms
        from media_sources
        where media_source_id = {}
        ",
        &[SqlArg::Text(media_source_id.to_string())],
    )
    .await?
    .as_ref()
    .map(map_media_source_sql_row)
    .transpose()
}
