CREATE TABLE library_roots (
            library_root_id text primary key,
            name text not null,
            path text not null unique,
            created_at_ms bigint not null
        );
CREATE TABLE event_log (
            sequence bigserial primary key,
            event_id text not null unique,
            topic text not null,
            occurred_at_ms bigint not null,
            correlation_id text null,
            payload_json text not null
        );
CREATE TABLE audit_log (
            event_sequence bigint primary key references event_log(sequence) on delete cascade,
            event_id text not null,
            event_topic text not null,
            occurred_at_ms bigint not null,
            correlation_id text not null,
            category text not null,
            action text not null,
            outcome text not null,
            origin text not null,
            actor_user_id text null,
            actor_session_id text null,
            actor_device_id text null,
            actor_role text not null,
            actor_is_system boolean not null,
            request_is_remote boolean not null,
            resource_kind text null,
            resource_id text null,
            target_kind text null,
            target_id text null,
            summary_json text not null
        );
CREATE TABLE users (
            user_id text primary key,
            username text not null unique,
            display_name text not null,
            role text not null,
            disabled boolean not null default false,
            created_at_ms bigint not null,
            updated_at_ms bigint not null
        );
CREATE TABLE password_credentials (
            user_id text primary key,
            password_hash text not null,
            updated_at_ms bigint not null,
            foreign key (user_id) references users(user_id) on delete cascade
        );
CREATE TABLE user_policies (
            user_id text primary key,
            remote_access_allowed boolean not null,
            playback_allowed boolean not null,
            download_allowed boolean not null,
            transcoding_allowed boolean not null,
            max_active_sessions bigint null,
            foreign key (user_id) references users(user_id) on delete cascade
        );
CREATE TABLE devices (
            device_id text primary key,
            client_device_id text not null unique,
            name text not null,
            platform text not null,
            created_at_ms bigint not null,
            updated_at_ms bigint not null,
            last_seen_at_ms bigint not null
        );
CREATE TABLE sessions (
            session_id text primary key,
            user_id text not null,
            device_id text not null,
            authentication_method text not null,
            created_at_ms bigint not null,
            last_seen_at_ms bigint not null,
            revoked_at_ms bigint null,
            foreign key (user_id) references users(user_id) on delete cascade,
            foreign key (device_id) references devices(device_id) on delete cascade
        );
CREATE TABLE refresh_tokens (
            token_id text primary key,
            session_id text not null,
            token_hash text not null,
            expires_at_ms bigint not null,
            rotated_at_ms bigint null,
            revoked_at_ms bigint null,
            foreign key (session_id) references sessions(session_id) on delete cascade
        );
CREATE TABLE global_entitlements (
            user_id text not null,
            entitlement text not null,
            primary key (user_id, entitlement),
            foreign key (user_id) references users(user_id) on delete cascade
        );
CREATE TABLE scoped_entitlements (
            user_id text not null,
            resource_kind text not null,
            resource_id text not null,
            entitlement text not null,
            primary key (user_id, resource_kind, resource_id, entitlement),
            foreign key (user_id) references users(user_id) on delete cascade
        );
CREATE TABLE server_secrets (
            secret_name text primary key,
            secret_value text not null,
            updated_at_ms bigint not null
        );
CREATE TABLE job_definitions (
            job_id text primary key,
            display_name text not null,
            description text null,
            owner_kind text not null,
            owner_id text not null,
            family_key text not null,
            schedule_json text not null,
            enabled boolean not null,
            deferred_until_ms bigint null,
            next_run_at_ms bigint null,
            last_run_id text null,
            last_run_state text null,
            last_run_started_at_ms bigint null,
            last_run_finished_at_ms bigint null,
            last_run_error_code text null,
            timeout_secs bigint null,
            supports_cancellation boolean not null,
            concurrency_policy text not null,
            registration_state text not null,
            coalesced_trigger_kind text null,
            coalesced_requester_user_id text null,
            coalesced_requester_session_id text null,
            coalesced_requester_device_id text null,
            coalesced_requester_role text null,
            coalesced_requester_is_system boolean null,
            coalesced_input_json text null,
            created_at_ms bigint not null,
            updated_at_ms bigint not null
        );
CREATE TABLE job_runs (
            job_run_id text primary key,
            job_id text not null references job_definitions(job_id),
            trigger_kind text not null,
            requester_user_id text null,
            requester_session_id text null,
            requester_device_id text null,
            requester_role text null,
            requester_is_system boolean not null,
            state text not null,
            queued_at_ms bigint not null,
            started_at_ms bigint null,
            finished_at_ms bigint null,
            progress_percent double precision null,
            progress_message text null,
            progress_detail_json text null,
            heartbeat_at_ms bigint null,
            supports_cancellation boolean not null,
            timeout_at_ms bigint null,
            input_json text null,
            result_summary_json text null,
            error_code text null,
            error_message text null
        );
CREATE TABLE movies (
            movie_id text primary key,
            library_root_id text not null references library_roots(library_root_id) on delete cascade,
            title text not null,
            sort_title text null,
            summary text null,
            release_year bigint null,
            poster_url text null,
            runtime_ms bigint null,
            status text null,
            studio text null,
            language text null,
            metadata_enrichment_state text null,
            metadata_provider text null,
            metadata_enriched_at_ms bigint null,
            metadata_complete boolean not null,
            created_at_ms bigint not null,
            updated_at_ms bigint not null
        );
CREATE TABLE series (
            series_id text primary key,
            library_root_id text not null references library_roots(library_root_id) on delete cascade,
            title text not null,
            sort_title text null,
            summary text null,
            year bigint null,
            first_aired_on text null,
            poster_url text null,
            runtime_ms bigint null,
            status text null,
            network text null,
            country text null,
            language text null,
            metadata_enrichment_state text null,
            metadata_provider text null,
            metadata_enriched_at_ms bigint null,
            metadata_complete boolean not null,
            created_at_ms bigint not null,
            updated_at_ms bigint not null
        );
CREATE TABLE seasons (
            season_id text primary key,
            series_id text not null references series(series_id) on delete cascade,
            season_number bigint not null,
            title text not null,
            created_at_ms bigint not null,
            updated_at_ms bigint not null,
            unique(series_id, season_number)
        );
CREATE TABLE episodes (
            episode_id text primary key,
            series_id text not null references series(series_id) on delete cascade,
            season_id text not null references seasons(season_id) on delete cascade,
            title text not null,
            episode_number bigint not null,
            summary text null,
            runtime_ms bigint null,
            aired_on text null,
            absolute_number bigint null,
            is_filler boolean not null default false,
            is_recap boolean not null default false,
            metadata_enrichment_state text null,
            metadata_provider text null,
            metadata_enriched_at_ms bigint null,
            metadata_complete boolean not null,
            created_at_ms bigint not null,
            updated_at_ms bigint not null,
            unique(season_id, episode_number)
        );
CREATE TABLE media_sources (
            media_source_id text primary key,
            library_root_id text not null references library_roots(library_root_id) on delete cascade,
            owner_kind text null,
            owner_id text null,
            absolute_path text not null unique,
            relative_path text not null,
            display_name text not null,
            file_size_bytes bigint not null,
            modified_at_ms bigint not null,
            source_signature_scheme text not null default 'legacy_file_signature_v1',
            source_signature_value text not null default '',
            file_signature text not null default '',
            availability_status text not null,
            probe_status text not null,
            probe_error text null,
            technical_details_json text null,
            duration_ms bigint null,
            container text null,
            video_codec text null,
            video_profile text null,
            video_level text null,
            video_bit_depth bigint null,
            video_chroma_subsampling text null,
            width bigint null,
            height bigint null,
            frame_rate double precision null,
            bitrate_bps bigint null,
            audio_tracks_json text not null,
            subtitle_tracks_json text not null,
            created_at_ms bigint not null,
            updated_at_ms bigint not null,
            last_seen_at_ms bigint not null,
            unavailable_at_ms bigint null
        );
CREATE TABLE ingest_candidates (
            ingest_candidate_id text primary key,
            library_root_id text not null references library_roots(library_root_id) on delete cascade,
            media_source_id text not null unique references media_sources(media_source_id) on delete cascade,
            ingest_status text not null,
            metadata_status text not null,
            discovered_at_ms bigint not null,
            updated_at_ms bigint not null,
            unavailable_at_ms bigint null
        );
CREATE TABLE metadata_external_refs (
            owner_kind text not null,
            owner_id text not null,
            namespace text not null,
            value text not null,
            primary key (owner_kind, owner_id, namespace)
        );
CREATE TABLE metadata_provider_state (
            provider_key text primary key,
            instance_id text null,
            client_key_pem text null,
            client_cert_pem text null,
            ca_cert_pem text null,
            cert_expires_at_ms bigint null,
            last_registration_attempt_at_ms bigint null,
            last_registration_error_code text null,
            last_registration_error_summary text null,
            updated_at_ms bigint not null
        );
CREATE INDEX idx_event_log_occurred_at_ms
            on event_log (occurred_at_ms);
CREATE INDEX idx_audit_log_occurred_at_ms_desc
            on audit_log (occurred_at_ms desc);
CREATE INDEX idx_audit_log_category_occurred_at_ms_desc
            on audit_log (category, occurred_at_ms desc);
CREATE INDEX idx_audit_log_actor_user_id_occurred_at_ms_desc
            on audit_log (actor_user_id, occurred_at_ms desc);
CREATE INDEX idx_audit_log_resource_occurred_at_ms_desc
            on audit_log (resource_kind, resource_id, occurred_at_ms desc);
CREATE INDEX idx_audit_log_correlation_id
            on audit_log (correlation_id);
CREATE INDEX idx_event_log_topic_occurred_at_ms_desc
            on event_log (topic, occurred_at_ms desc);
CREATE INDEX idx_job_definitions_next_run_at_ms
            on job_definitions (next_run_at_ms)
            where next_run_at_ms is not null;
CREATE INDEX idx_job_definitions_owner_kind_owner_id
            on job_definitions (owner_kind, owner_id);
CREATE INDEX idx_job_runs_job_id_queued_at_ms
            on job_runs (job_id, queued_at_ms desc);
CREATE INDEX idx_job_runs_state_queued_at_ms
            on job_runs (state, queued_at_ms asc);
CREATE INDEX idx_job_runs_requester_user_id_queued_at_ms
            on job_runs (requester_user_id, queued_at_ms desc);
CREATE INDEX idx_movies_library_root_id
            on movies (library_root_id);
CREATE INDEX idx_series_library_root_id
            on series (library_root_id);
CREATE INDEX idx_episodes_series_id
            on episodes (series_id);
CREATE INDEX idx_media_sources_library_root_id
            on media_sources (library_root_id);
CREATE INDEX idx_media_sources_library_root_signature
            on media_sources (library_root_id, file_signature);
CREATE INDEX idx_media_sources_library_root_source_signature
            on media_sources (library_root_id, source_signature_scheme, source_signature_value);
CREATE INDEX idx_media_sources_probe_status
            on media_sources (probe_status, availability_status, updated_at_ms asc);
CREATE INDEX idx_ingest_candidates_library_root_id
            on ingest_candidates (library_root_id, discovered_at_ms asc);
CREATE INDEX idx_ingest_candidates_media_source_id
            on ingest_candidates (media_source_id);
CREATE INDEX idx_metadata_external_refs_owner
            on metadata_external_refs (owner_kind, owner_id);
CREATE TABLE playback_sessions (
            playback_session_id text primary key,
            auth_session_id text not null references sessions(session_id) on delete cascade,
            user_id text not null references users(user_id) on delete cascade,
            device_id text not null references devices(device_id) on delete cascade,
            library_root_id text not null references library_roots(library_root_id) on delete cascade,
            item_kind text not null,
            item_id text not null,
            media_source_id text not null references media_sources(media_source_id) on delete cascade,
            mode text not null,
            state text not null,
            position_ms bigint not null,
            runtime_ms bigint null,
            selected_audio_track_index bigint null,
            selected_subtitle_track_index bigint null,
            started_at_ms bigint not null,
            updated_at_ms bigint not null,
            last_heartbeat_at_ms bigint not null,
            stopped_at_ms bigint null,
            worker_attached boolean not null default false,
            active_stream_lease_id text null,
            active_stream_lease_expires_at_ms bigint null,
            work_directory text null,
            startup_deadline_at_ms bigint null,
            terminal_failure_summary text null,
            decision_json text not null default '{}',
            current_stream_generation bigint not null default 0
        );
CREATE TABLE playback_grants (
            playback_grant_id text primary key,
            playback_session_id text not null references playback_sessions(playback_session_id) on delete cascade,
            media_source_id text not null references media_sources(media_source_id) on delete cascade,
            token_hash text not null unique,
            expires_at_ms bigint not null,
            revoked_at_ms bigint null,
            created_at_ms bigint not null,
            last_used_at_ms bigint null
        );
CREATE TABLE playback_bookmarks (
            user_id text not null references users(user_id) on delete cascade,
            item_kind text not null,
            item_id text not null,
            library_root_id text not null references library_roots(library_root_id) on delete cascade,
            media_source_id text not null references media_sources(media_source_id) on delete cascade,
            position_ms bigint not null,
            runtime_ms bigint null,
            updated_at_ms bigint not null,
            primary key (user_id, item_kind, item_id)
        );
CREATE INDEX idx_playback_sessions_user_id_updated_at_ms
            on playback_sessions (user_id, updated_at_ms desc);
CREATE INDEX idx_playback_sessions_auth_session_id
            on playback_sessions (auth_session_id);
CREATE INDEX idx_playback_sessions_last_heartbeat_at_ms
            on playback_sessions (last_heartbeat_at_ms asc)
            where stopped_at_ms is null;
CREATE INDEX idx_playback_grants_expires_at_ms
            on playback_grants (expires_at_ms asc)
            where revoked_at_ms is null;
CREATE INDEX idx_playback_grants_session_id
            on playback_grants (playback_session_id);
CREATE INDEX idx_playback_bookmarks_user_id_updated_at_ms
            on playback_bookmarks (user_id, updated_at_ms desc);
CREATE TABLE stream_leases (
            stream_lease_id text primary key,
            playback_session_id text not null references playback_sessions(playback_session_id) on delete cascade,
            media_source_id text not null references media_sources(media_source_id) on delete cascade,
            route_scope text not null,
            media_time_origin_ms bigint not null default 0,
            requested_position_ms bigint not null default 0,
            stream_generation bigint not null default 0,
            created_at_ms bigint not null,
            last_accessed_at_ms bigint not null,
            expires_at_ms bigint not null,
            revoked_at_ms bigint null,
            work_directory text null
        );
CREATE INDEX idx_stream_leases_session_id
            on stream_leases (playback_session_id, created_at_ms desc);
CREATE INDEX idx_stream_leases_expires_at_ms
            on stream_leases (expires_at_ms asc)
            where revoked_at_ms is null;
CREATE INDEX idx_stream_leases_media_source_id
            on stream_leases (media_source_id);
CREATE TABLE subtitle_artifacts (
            media_source_id text not null references media_sources(media_source_id) on delete cascade,
            stream_index bigint not null,
            source_revision text not null,
            subtitle_source_path text not null,
            codec text null,
            language text null,
            title text null,
            is_default boolean not null default false,
            is_forced boolean not null default false,
            is_sdh boolean not null default false,
            delivery_kind text not null,
            status text not null,
            format text null,
            artifact_path text null,
            failure_summary text null,
            updated_at_ms bigint not null,
            failed_at_ms bigint null,
            primary key (media_source_id, stream_index)
        );
CREATE INDEX idx_subtitle_artifacts_status_updated_at_ms
            on subtitle_artifacts (status, updated_at_ms asc);
CREATE INDEX idx_subtitle_artifacts_media_source_id
            on subtitle_artifacts (media_source_id, stream_index asc);
CREATE TABLE seek_artifacts (
            media_source_id text primary key references media_sources(media_source_id) on delete cascade,
            source_revision text not null,
            container text null,
            status text not null,
            seek_points_ms_json text null,
            first_keyframe_ms bigint null,
            last_keyframe_ms bigint null,
            max_keyframe_gap_ms bigint null,
            failure_summary text null,
            updated_at_ms bigint not null,
            failed_at_ms bigint null
        );
CREATE INDEX idx_seek_artifacts_status_updated_at_ms
            on seek_artifacts (status, updated_at_ms asc);
