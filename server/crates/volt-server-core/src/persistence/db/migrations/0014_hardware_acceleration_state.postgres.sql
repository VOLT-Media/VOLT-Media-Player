create table if not exists hardware_acceleration_policy (
    singleton_id integer not null primary key,
    policy_mode text not null,
    forced_stack_kind text null,
    hardware_decoding_codecs_json text not null default '["h264","vc1"]',
    enable_decoding_color_depth_10_hevc boolean not null default true,
    enable_decoding_color_depth_10_vp9 boolean not null default true,
    enable_decoding_color_depth_10_hevc_rext boolean not null default false,
    enable_decoding_color_depth_12_hevc_rext boolean not null default false,
    updated_at_ms bigint not null,
    check (singleton_id = 1)
);

create table if not exists hardware_acceleration_validation_state (
    singleton_id integer not null primary key,
    host_fingerprint text not null,
    ffmpeg_version text null,
    fixture_bundle_digest text null,
    validation_schema_version integer not null,
    status_json jsonb not null,
    updated_at_ms bigint not null,
    check (singleton_id = 1)
);
