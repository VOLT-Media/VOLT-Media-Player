pub const LIST_LIBRARY_ROOTS: &str = "
    select library_root_id, name, path, collection_type, enabled, created_at_ms
    from library_roots
    order by created_at_ms asc, library_root_id asc
";

pub const LIST_INGEST_CANDIDATES: &str = "
    select
        c.ingest_candidate_id as candidate_ingest_candidate_id,
        c.library_root_id as candidate_library_root_id,
        c.media_source_id as candidate_media_source_id,
        c.ingest_status as candidate_ingest_status,
        c.metadata_status as candidate_metadata_status,
        c.discovered_at_ms as candidate_discovered_at_ms,
        c.updated_at_ms as candidate_updated_at_ms,
        c.unavailable_at_ms as candidate_unavailable_at_ms,
        s.media_source_id as source_media_source_id,
        s.library_root_id as source_library_root_id,
        s.owner_kind as source_owner_kind,
        s.owner_id as source_owner_id,
        s.absolute_path as source_absolute_path,
        s.relative_path as source_relative_path,
        s.display_name as source_display_name,
        s.file_size_bytes as source_file_size_bytes,
        s.modified_at_ms as source_modified_at_ms,
        s.source_signature_scheme as source_source_signature_scheme,
        s.source_signature_value as source_source_signature_value,
        s.file_signature as source_file_signature,
        s.availability_status as source_availability_status,
        s.probe_status as source_probe_status,
        s.probe_error as source_probe_error,
        s.technical_details_json as source_technical_details_json,
        s.created_at_ms as source_created_at_ms,
        s.updated_at_ms as source_updated_at_ms,
        s.last_seen_at_ms as source_last_seen_at_ms,
        s.unavailable_at_ms as source_unavailable_at_ms
    from ingest_candidates c
    inner join media_sources s on s.media_source_id = c.media_source_id
";
