create table if not exists hardware_acceleration_policy (
    singleton_id integer not null primary key,
    policy_mode text not null,
    forced_stack_kind text null,
    hardware_decoding_codecs_json text not null default '["h264","vc1"]',
    enable_decoding_color_depth_10_hevc integer not null default 1,
    enable_decoding_color_depth_10_vp9 integer not null default 1,
    enable_decoding_color_depth_10_hevc_rext integer not null default 0,
    enable_decoding_color_depth_12_hevc_rext integer not null default 0,
    updated_at_ms integer not null,
    check (singleton_id = 1)
);

create table if not exists hardware_acceleration_validation_state (
    singleton_id integer not null primary key,
    host_fingerprint text not null,
    ffmpeg_version text null,
    fixture_bundle_digest text null,
    validation_schema_version integer not null,
    status_json text not null,
    updated_at_ms integer not null,
    check (singleton_id = 1)
);
