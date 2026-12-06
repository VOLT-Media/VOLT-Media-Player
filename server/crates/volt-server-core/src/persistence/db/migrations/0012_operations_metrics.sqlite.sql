create table if not exists minute_metrics (
    metric_key text not null,
    bucket_start_ms integer not null,
    count integer not null,
    sum real not null,
    min real not null,
    max real not null,
    last real not null,
    primary key (metric_key, bucket_start_ms)
);

create table if not exists hour_metrics (
    metric_key text not null,
    bucket_start_ms integer not null,
    count integer not null,
    sum real not null,
    min real not null,
    max real not null,
    last real not null,
    primary key (metric_key, bucket_start_ms)
);

create index if not exists idx_minute_metrics_bucket_start
    on minute_metrics(bucket_start_ms);

create index if not exists idx_hour_metrics_bucket_start
    on hour_metrics(bucket_start_ms);
