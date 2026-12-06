create table if not exists minute_metrics (
    metric_key text not null,
    bucket_start_ms bigint not null,
    count bigint not null,
    sum double precision not null,
    min double precision not null,
    max double precision not null,
    last double precision not null,
    primary key (metric_key, bucket_start_ms)
);

create table if not exists hour_metrics (
    metric_key text not null,
    bucket_start_ms bigint not null,
    count bigint not null,
    sum double precision not null,
    min double precision not null,
    max double precision not null,
    last double precision not null,
    primary key (metric_key, bucket_start_ms)
);

create index if not exists idx_minute_metrics_bucket_start
    on minute_metrics(bucket_start_ms);

create index if not exists idx_hour_metrics_bucket_start
    on hour_metrics(bucket_start_ms);
