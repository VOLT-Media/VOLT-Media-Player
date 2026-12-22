mod rows;

#[cfg(test)]
mod worker_generation_tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn idle_cleanup_rechecks_the_selected_lease_and_heartbeat() -> Result<()> {
        let pool = SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await?;
        sqlx::raw_sql("
            CREATE TABLE playback_sessions (playback_session_id TEXT, active_stream_lease_id TEXT,
                state TEXT, updated_at_ms INTEGER, worker_attached INTEGER, stopped_at_ms INTEGER,
                last_heartbeat_at_ms INTEGER, startup_deadline_at_ms INTEGER, active_stream_lease_expires_at_ms INTEGER);
            CREATE TABLE stream_leases (stream_lease_id TEXT, revoked_at_ms INTEGER);
        ").execute(&pool).await?;
        let session = PlaybackSessionId::new();
        let lease = StreamLeaseId::new();
        sqlx::query("INSERT INTO playback_sessions (playback_session_id,active_stream_lease_id,worker_attached,last_heartbeat_at_ms) VALUES (?,?,1,10)")
            .bind(session.to_string()).bind(lease.to_string()).execute(&pool).await?;
        sqlx::query("INSERT INTO stream_leases (stream_lease_id) VALUES (?)")
            .bind(lease.to_string()).execute(&pool).await?;
        let store = PlaybackStore::new(StoreDatastore::Sqlite {
            pool: pool.clone(),
            writer_gate: Default::default(),
        });
        assert_eq!(store.idle_worker_leases(20)?, vec![(session, lease.clone())]);
        sqlx::query("UPDATE playback_sessions SET last_heartbeat_at_ms = 25").execute(&pool).await?;
        assert!(!store.release_idle_worker(session, &lease, 20, 30)?);
        assert!(!store.release_idle_worker(session, &StreamLeaseId::new(), 30, 40)?);
        let revoked: Option<i64> = sqlx::query_scalar("SELECT revoked_at_ms FROM stream_leases").fetch_one(&pool).await?;
        assert_eq!(revoked, None);
        assert!(store.release_idle_worker(session, &lease, 30, 40)?);
        let result: (String, Option<String>, i64) = sqlx::query_as(
            "SELECT state, active_stream_lease_id, revoked_at_ms FROM playback_sessions CROSS JOIN stream_leases"
        ).fetch_one(&pool).await?;
        assert_eq!(result, ("idle".into(), None, 40));
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn obsolete_worker_failure_preserves_replacement_lease() -> Result<()> {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await?;
        let session = PlaybackSessionId::new();
        let previous = StreamLeaseId::new();
        let current = StreamLeaseId::new();
        sqlx::raw_sql("
            CREATE TABLE playback_sessions (playback_session_id TEXT, active_stream_lease_id TEXT,
                current_stream_generation INTEGER, state TEXT, updated_at_ms INTEGER,
                last_heartbeat_at_ms INTEGER, stopped_at_ms INTEGER, worker_attached INTEGER,
                terminal_failure_summary TEXT, active_stream_lease_expires_at_ms INTEGER, startup_deadline_at_ms INTEGER);
            CREATE TABLE stream_leases (playback_session_id TEXT, revoked_at_ms INTEGER);
        ").execute(&pool).await?;
        sqlx::query("INSERT INTO playback_sessions (playback_session_id,active_stream_lease_id,current_stream_generation) VALUES (?,?,2)")
            .bind(session.to_string()).bind(current.to_string()).execute(&pool).await?;
        sqlx::query("INSERT INTO stream_leases (playback_session_id) VALUES (?)")
            .bind(session.to_string()).execute(&pool).await?;
        let store = PlaybackStore::new(StoreDatastore::Sqlite {
            pool: pool.clone(),
            writer_gate: Default::default(),
        });
        for (lease, generation, revoked) in [(previous, 1, None), (current, 2, Some(42))] {
            store.mark_session_failed_if_current(session, &lease, generation, "worker exited".into(), 42)?;
            let revoked_at: Option<i64> = sqlx::query_scalar("SELECT revoked_at_ms FROM stream_leases")
                .fetch_one(&pool).await?;
            assert_eq!(revoked_at, revoked);
        }
        Ok(())
    }
}

use std::path::PathBuf;

use anyhow::Result;
use volt_model::common::time::TimestampMs;
use volt_model::identity::ids::{
    DeviceId, LibraryId, MediaSourceId, PlaybackSessionId, SessionId, StreamLeaseId, UserId,
};
use volt_model::media_runtime::TranscodeExecutionPath;
use volt_model::playback::model::{PlaybackBookmark, PlaybackItemKind, PlaybackMethod};
use volt_model::playback::state::PlaybackState;

use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{SqlArg, SqlExec, SqlRuntime, SqlTx, StoreDatastore};

pub(crate) use rows::{
    LeaseAccessRow, LeaseTouchResult, PlaybackSessionRow, StreamLeaseRow, WorkerStopReason,
};
use rows::{
    bookmark_is_resumable, existing_bookmark_is_resumable, i64_from_u64, parse_id, row_to_bookmark,
    row_to_lease_access, row_to_playback_session, row_to_stream_lease, u64_from_i64,
};

#[derive(Clone)]
pub(crate) struct PlaybackStore {
    datastore: StoreDatastore,
}

impl std::fmt::Debug for PlaybackStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PlaybackStore")
            .finish_non_exhaustive()
    }
}

impl PlaybackStore {
    pub(crate) fn new(datastore: StoreDatastore) -> Self {
        Self { datastore }
    }

    pub(crate) fn bookmark_for_item(
        &self,
        user_id: UserId,
        item_kind: PlaybackItemKind,
        item_id: &str,
    ) -> Result<Option<PlaybackBookmark>> {
        let datastore = self.datastore.clone();
        let item_id = item_id.to_string();
        wait_for_sql(async move {
            SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "
                SELECT item_kind, item_id, position_ms, runtime_ms, updated_at_ms
                  FROM playback_bookmarks
                 WHERE user_id = {}
                   AND item_kind = {}
                   AND item_id = {}
                 LIMIT 1
                ",
                &[
                    SqlArg::Text(user_id.to_string()),
                    SqlArg::Text(item_kind.as_str().to_string()),
                    SqlArg::Text(item_id),
                ],
            )
            .await?
            .as_ref()
            .map(row_to_bookmark)
            .transpose()
        })
    }

    pub(crate) fn set_bookmark(&self, write: BookmarkWrite) -> Result<()> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "set_playback_bookmark", move |tx| {
                let write = write.clone();
                Box::pin(async move { upsert_or_clear_bookmark_tx(tx, &write).await })
            })
            .await
        })
    }

    /// The version of an item this person picked, if any.
    pub(crate) fn version_choice(
        &self,
        user_id: UserId,
        item_kind: PlaybackItemKind,
        item_id: &str,
    ) -> Result<Option<MediaSourceId>> {
        let datastore = self.datastore.clone();
        let item_id = item_id.to_string();
        wait_for_sql(async move {
            SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "
                SELECT media_source_id
                  FROM playback_version_choices
                 WHERE user_id = {}
                   AND item_kind = {}
                   AND item_id = {}
                ",
                &[
                    SqlArg::Text(user_id.to_string()),
                    SqlArg::Text(item_kind.as_str().to_string()),
                    SqlArg::Text(item_id),
                ],
            )
            .await?
            .map(|row| {
                row.text("media_source_id")?
                    .parse::<MediaSourceId>()
                    .map_err(|error| anyhow::anyhow!("invalid media_source_id: {error}"))
            })
            .transpose()
        })
    }

    /// Remembers a version, or forgets the choice when there is none.
    pub(crate) fn set_version_choice(
        &self,
        user_id: UserId,
        item_kind: PlaybackItemKind,
        item_id: &str,
        media_source_id: Option<MediaSourceId>,
        updated_at_ms: u64,
    ) -> Result<()> {
        let datastore = self.datastore.clone();
        let item_id = item_id.to_string();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "set_playback_version_choice", move |tx| {
                let item_id = item_id.clone();
                Box::pin(async move {
                    let mut args = vec![
                        SqlArg::Text(user_id.to_string()),
                        SqlArg::Text(item_kind.as_str().to_string()),
                        SqlArg::Text(item_id),
                    ];
                    let Some(media_source_id) = media_source_id else {
                        SqlRuntime::execute(
                            SqlExec::Tx(tx),
                            "
                            DELETE FROM playback_version_choices
                             WHERE user_id = {} AND item_kind = {} AND item_id = {}
                            ",
                            &args,
                        )
                        .await?;
                        return Ok(());
                    };
                    args.push(SqlArg::Text(media_source_id.to_string()));
                    args.push(SqlArg::I64(i64_from_u64(updated_at_ms, "updated_at_ms")?));
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "
                        INSERT INTO playback_version_choices (
                            user_id, item_kind, item_id, media_source_id, updated_at_ms
                        ) VALUES ({}, {}, {}, {}, {})
                        ON CONFLICT(user_id, item_kind, item_id) DO UPDATE SET
                            media_source_id = excluded.media_source_id,
                            updated_at_ms = excluded.updated_at_ms
                        ",
                        &args,
                    )
                    .await?;
                    Ok(())
                })
            })
            .await
        })
    }

    pub(crate) fn recent_bookmarks(
        &self,
        user_id: UserId,
        min_position_ms: u64,
        limit: u32,
    ) -> Result<Vec<PlaybackBookmark>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::fetch_all(
                datastore.read_exec(),
                "
                SELECT item_kind, item_id, position_ms, runtime_ms, updated_at_ms
                  FROM playback_bookmarks
                 WHERE user_id = {}
                   AND position_ms >= {}
                 ORDER BY updated_at_ms DESC, item_id ASC
                 LIMIT {}
                ",
                &[
                    SqlArg::Text(user_id.to_string()),
                    SqlArg::I64(i64_from_u64(min_position_ms, "min_position_ms")?),
                    SqlArg::I64(i64::from(limit)),
                ],
            )
            .await?
            .iter()
            .map(row_to_bookmark)
            .collect()
        })
    }

    pub(crate) fn record_progress(&self, progress: PlaybackProgressWrite) -> Result<()> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(
                &datastore,
                "record_playback_progress",
                move |transaction| {
                    let progress = progress.clone();
                    Box::pin(async move {
                        SqlRuntime::execute(
                            SqlExec::Tx(transaction),
                            "
                            UPDATE playback_sessions
                               SET position_ms = {},
                                   is_paused = {},
                                   is_muted = {},
                                   volume_level = {},
                                   state = CASE WHEN active_stream_lease_id = {}
                                       AND state IN ('ready', 'active', 'idle', 'playing', 'paused')
                                       THEN {} ELSE state END,
                                   active_stream_lease_expires_at_ms = CASE WHEN active_stream_lease_id = {}
                                       THEN {} ELSE active_stream_lease_expires_at_ms END,
                                   updated_at_ms = {},
                                   last_heartbeat_at_ms = {}
                             WHERE playback_session_id = {}
                               AND stopped_at_ms IS NULL
                            ",
                            &[
                                SqlArg::I64(i64_from_u64(progress.position_ms, "position_ms")?),
                                SqlArg::Bool(progress.is_paused),
                                SqlArg::Bool(progress.is_muted),
                                SqlArg::OptI64(progress.volume_level.map(i64::from)),
                                SqlArg::OptText(progress.active_lease_id.as_ref().map(ToString::to_string)),
                                SqlArg::Text(progress.state.as_str().to_string()),
                                SqlArg::OptText(progress.active_lease_id.as_ref().map(ToString::to_string)),
                                SqlArg::OptI64(progress.lease_expires_at_ms
                                    .map(|value| i64_from_u64(value, "active_stream_lease_expires_at_ms"))
                                    .transpose()?),
                                SqlArg::I64(i64_from_u64(progress.updated_at_ms, "updated_at_ms")?),
                                SqlArg::I64(i64_from_u64(
                                    progress.updated_at_ms,
                                    "last_heartbeat_at_ms",
                                )?),
                                SqlArg::Text(progress.playback_session_id.to_string()),
                            ],
                        )
                        .await?;

                        if let (Some(lease_id), Some(expires_at_ms)) =
                            (progress.active_lease_id, progress.lease_expires_at_ms)
                        {
                            SqlRuntime::execute(
                                SqlExec::Tx(transaction),
                                "
                                UPDATE stream_leases
                                   SET last_accessed_at_ms = {},
                                       expires_at_ms = {}
                                 WHERE stream_lease_id = {}
                                   AND revoked_at_ms IS NULL
                                ",
                                &[
                                    SqlArg::I64(i64_from_u64(
                                        progress.updated_at_ms,
                                        "last_accessed_at_ms",
                                    )?),
                                    SqlArg::I64(i64_from_u64(expires_at_ms, "expires_at_ms")?),
                                    SqlArg::Text(lease_id.to_string()),
                                ],
                            )
                            .await?;
                        }

                        upsert_bookmark_preserving_existing_resumable_tx(
                            transaction,
                            &progress.bookmark,
                        )
                        .await
                    })
                },
            )
            .await
        })
    }

    pub(crate) fn start_playback(&self, write: StartPlaybackWrite) -> Result<()> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "start_playback", move |transaction| {
                let write = write.clone();
                Box::pin(async move {
                    insert_playback_session_tx(transaction, &write.session).await?;
                    insert_stream_lease_tx(transaction, &write.lease).await
                })
            })
            .await
        })
    }

    pub(crate) fn record_ping(&self, ping: PlaybackPingWrite) -> Result<()> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(
                &datastore,
                "ping_playback_session",
                move |transaction| {
                    let ping = ping.clone();
                    Box::pin(async move {
                        SqlRuntime::execute(
                            SqlExec::Tx(transaction),
                            "
                        UPDATE playback_sessions
                           SET updated_at_ms = {},
                               last_heartbeat_at_ms = {},
                               active_stream_lease_expires_at_ms = CASE WHEN active_stream_lease_id = {}
                                   THEN {} ELSE active_stream_lease_expires_at_ms END
                         WHERE playback_session_id = {}
                        ",
                            &[
                                SqlArg::I64(i64_from_u64(ping.updated_at_ms, "updated_at_ms")?),
                                SqlArg::I64(i64_from_u64(
                                    ping.updated_at_ms,
                                    "last_heartbeat_at_ms",
                                )?),
                                SqlArg::OptText(ping.active_lease_id.as_ref().map(ToString::to_string)),
                                SqlArg::OptI64(
                                    ping.lease_expires_at_ms
                                        .map(|value| {
                                            i64_from_u64(value, "active_stream_lease_expires_at_ms")
                                        })
                                        .transpose()?,
                                ),
                                SqlArg::Text(ping.playback_session_id.to_string()),
                            ],
                        )
                        .await?;

                        if let (Some(lease_id), Some(expires_at_ms)) =
                            (ping.active_lease_id, ping.lease_expires_at_ms)
                        {
                            SqlRuntime::execute(
                                SqlExec::Tx(transaction),
                                "
                            UPDATE stream_leases
                               SET last_accessed_at_ms = {},
                                   expires_at_ms = {}
                             WHERE stream_lease_id = {}
                               AND revoked_at_ms IS NULL
                            ",
                                &[
                                    SqlArg::I64(i64_from_u64(
                                        ping.updated_at_ms,
                                        "last_accessed_at_ms",
                                    )?),
                                    SqlArg::I64(i64_from_u64(expires_at_ms, "expires_at_ms")?),
                                    SqlArg::Text(lease_id.to_string()),
                                ],
                            )
                            .await?;
                        }

                        Ok(())
                    })
                },
            )
            .await
        })
    }

    pub(crate) fn record_direct_seek(&self, write: DirectSeekWrite) -> Result<()> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "record_direct_seek", move |transaction| {
                let write = write.clone();
                Box::pin(async move {
                    SqlRuntime::execute(
                        SqlExec::Tx(transaction),
                        "
                        UPDATE playback_sessions
                           SET position_ms = {},
                               updated_at_ms = {},
                               last_heartbeat_at_ms = {}
                         WHERE playback_session_id = {}
                        ",
                        &[
                            SqlArg::I64(i64_from_u64(write.position_ms, "position_ms")?),
                            SqlArg::I64(i64_from_u64(write.updated_at_ms, "updated_at_ms")?),
                            SqlArg::I64(i64_from_u64(write.updated_at_ms, "last_heartbeat_at_ms")?),
                            SqlArg::Text(write.playback_session_id.to_string()),
                        ],
                    )
                    .await?;
                    Ok(())
                })
            })
            .await
        })
    }

    pub(crate) fn record_hls_seek(&self, write: HlsSeekWrite) -> Result<()> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(
                &datastore,
                "seek_playback_session",
                move |transaction| {
                    let write = write.clone();
                    Box::pin(async move {
                        insert_stream_lease_tx(transaction, &write.new_lease).await?;
                        if let Some(active_lease_id) = &write.previous_active_lease_id {
                            SqlRuntime::execute(
                                SqlExec::Tx(transaction),
                                "
                            UPDATE stream_leases
                               SET expires_at_ms = {}
                             WHERE stream_lease_id = {}
                               AND revoked_at_ms IS NULL
                            ",
                                &[
                                    SqlArg::I64(i64_from_u64(
                                        write.previous_lease_expires_at_ms,
                                        "expires_at_ms",
                                    )?),
                                    SqlArg::Text(active_lease_id.to_string()),
                                ],
                            )
                            .await?;
                        }
                        SqlRuntime::execute(
                            SqlExec::Tx(transaction),
                            "
                        UPDATE playback_sessions
                           SET position_ms = {},
                               state = {},
                               updated_at_ms = {},
                               last_heartbeat_at_ms = {},
                               worker_attached = {},
                               active_stream_lease_id = {},
                               active_stream_lease_expires_at_ms = {},
                               work_directory = {},
                               startup_deadline_at_ms = {},
                               terminal_failure_summary = NULL,
                               transcode_execution_path_json = {},
                               current_stream_generation = {}
                         WHERE playback_session_id = {}
                        ",
                            &[
                                SqlArg::I64(i64_from_u64(write.position_ms, "position_ms")?),
                                SqlArg::Text(PlaybackState::Seeking.as_str().to_string()),
                                SqlArg::I64(i64_from_u64(write.updated_at_ms, "updated_at_ms")?),
                                SqlArg::I64(i64_from_u64(
                                    write.updated_at_ms,
                                    "last_heartbeat_at_ms",
                                )?),
                                SqlArg::Bool(true),
                                SqlArg::Text(write.new_lease.stream_lease_id.to_string()),
                                SqlArg::I64(i64_from_u64(
                                    write.new_lease.expires_at_ms,
                                    "active_stream_lease_expires_at_ms",
                                )?),
                                SqlArg::OptText(write.new_lease.work_directory.clone()),
                                SqlArg::I64(i64_from_u64(
                                    write.startup_deadline_at_ms,
                                    "startup_deadline_at_ms",
                                )?),
                                SqlArg::OptJson(
                                    write
                                        .transcode_execution_path
                                        .as_ref()
                                        .map(serde_json::to_value)
                                        .transpose()?,
                                ),
                                SqlArg::I64(i64_from_u64(
                                    write.new_lease.stream_generation,
                                    "current_stream_generation",
                                )?),
                                SqlArg::Text(write.playback_session_id.to_string()),
                            ],
                        )
                        .await?;
                        Ok(())
                    })
                },
            )
            .await
        })
    }

    pub(crate) fn end_session(&self, write: EndPlaybackWrite) -> Result<()> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "end_playback_session", move |transaction| {
                let write = write.clone();
                Box::pin(async move {
                    SqlRuntime::execute(
                        SqlExec::Tx(transaction),
                        "
                        UPDATE playback_sessions
                           SET position_ms = {},
                               state = {},
                               updated_at_ms = {},
                               last_heartbeat_at_ms = {},
                               stopped_at_ms = {},
                               worker_attached = {},
                               active_stream_lease_id = NULL,
                               active_stream_lease_expires_at_ms = NULL,
                               startup_deadline_at_ms = NULL
                         WHERE playback_session_id = {}
                        ",
                        &[
                            SqlArg::I64(i64_from_u64(write.position_ms, "position_ms")?),
                            SqlArg::Text(PlaybackState::Ended.as_str().to_string()),
                            SqlArg::I64(i64_from_u64(write.updated_at_ms, "updated_at_ms")?),
                            SqlArg::I64(i64_from_u64(write.updated_at_ms, "last_heartbeat_at_ms")?),
                            SqlArg::I64(i64_from_u64(write.updated_at_ms, "stopped_at_ms")?),
                            SqlArg::Bool(false),
                            SqlArg::Text(write.playback_session_id.to_string()),
                        ],
                    )
                    .await?;
                    revoke_session_leases_tx(
                        transaction,
                        write.playback_session_id,
                        write.updated_at_ms,
                    )
                    .await?;
                    upsert_or_clear_bookmark_tx(transaction, &write.bookmark).await
                })
            })
            .await
        })
    }

    pub(crate) fn preempt_device_sessions(
        &self,
        user_id: UserId,
        device_id: DeviceId,
        now_ms: u64,
        replaceable: fn(&PlaybackSessionRow) -> bool,
    ) -> Result<Vec<PlaybackSessionRow>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(
                &datastore,
                "preempt_device_sessions",
                move |transaction| {
                    Box::pin(async move {
                        let mut sessions =
                            load_active_sessions_for_device_tx(transaction, user_id, device_id)
                                .await?;
                        sessions.retain(replaceable);
                        for session in &sessions {
                            mark_session_ended_tx(transaction, session.playback_session_id, now_ms)
                                .await?;
                            revoke_session_leases_tx(
                                transaction,
                                session.playback_session_id,
                                now_ms,
                            )
                            .await?;
                            upsert_or_clear_bookmark_tx(
                                transaction,
                                &BookmarkWrite {
                                    user_id: session.user_id,
                                    library_root_id: session.library_root_id,
                                    item_kind: session.item_kind,
                                    item_id: session.item_id.clone(),
                                    media_source_id: session.media_source_id,
                                    position_ms: session.position_ms,
                                    runtime_ms: session.runtime_ms,
                                    updated_at_ms: now_ms,
                                },
                            )
                            .await?;
                        }
                        Ok(sessions)
                    })
                },
            )
            .await
        })
    }

    pub(crate) fn load_session(
        &self,
        playback_session_id: PlaybackSessionId,
    ) -> Result<Option<PlaybackSessionRow>> {
        let datastore = self.datastore.clone();
        wait_for_sql(
            async move { load_session_row(datastore.read_exec(), playback_session_id).await },
        )
    }

    pub(crate) fn active_sessions_for_user(
        &self,
        user_id: UserId,
        device_id: Option<DeviceId>,
        min_last_activity_at_ms: Option<u64>,
    ) -> Result<Vec<PlaybackSessionRow>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            load_active_sessions_for_user(
                datastore.read_exec(),
                user_id,
                device_id,
                min_last_activity_at_ms,
            )
            .await
        })
    }

    pub(crate) fn load_active_lease(
        &self,
        playback_session_id: PlaybackSessionId,
    ) -> Result<Option<StreamLeaseRow>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "
                SELECT
                    stream_lease_id,
                    playback_session_id,
                    media_source_id,
                    route_scope,
                    media_time_origin_ms,
                    requested_position_ms,
                    stream_generation,
                    created_at_ms,
                    last_accessed_at_ms,
                    expires_at_ms,
                    work_directory
                  FROM stream_leases
                 WHERE playback_session_id = {}
                   AND revoked_at_ms IS NULL
                 ORDER BY created_at_ms DESC
                 LIMIT 1
                ",
                &[SqlArg::Text(playback_session_id.to_string())],
            )
            .await?
            .as_ref()
            .map(|row| row_to_stream_lease(row, ""))
            .transpose()
        })
    }

    pub(crate) fn load_lease_access(
        &self,
        stream_lease_id: &StreamLeaseId,
    ) -> Result<Option<LeaseAccessRow>> {
        let datastore = self.datastore.clone();
        let stream_lease_id = stream_lease_id.clone();
        wait_for_sql(async move {
            SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "
                SELECT
                    s.playback_session_id AS session_playback_session_id,
                    s.auth_session_id AS session_auth_session_id,
                    s.user_id AS session_user_id,
                    s.device_id AS session_device_id,
                    s.library_root_id AS session_library_root_id,
                    s.item_kind AS session_item_kind,
                    s.item_id AS session_item_id,
                    s.media_source_id AS session_media_source_id,
                    s.mode AS session_mode,
                    s.state AS session_state,
                    s.position_ms AS session_position_ms,
                    s.is_paused AS session_is_paused,
                    s.is_muted AS session_is_muted,
                    s.volume_level AS session_volume_level,
                    s.runtime_ms AS session_runtime_ms,
                    s.selected_audio_track_index AS session_selected_audio_track_index,
                    s.selected_subtitle_track_index AS session_selected_subtitle_track_index,
                    s.started_at_ms AS session_started_at_ms,
                    s.updated_at_ms AS session_updated_at_ms,
                    s.last_heartbeat_at_ms AS session_last_heartbeat_at_ms,
                    s.stopped_at_ms AS session_stopped_at_ms,
                    s.worker_attached AS session_worker_attached,
                    s.active_stream_lease_id AS session_active_stream_lease_id,
                    s.active_stream_lease_expires_at_ms AS session_active_stream_lease_expires_at_ms,
                    s.work_directory AS session_work_directory,
                    s.terminal_failure_summary AS session_terminal_failure_summary,
                    s.decision_json AS session_decision_json,
                    s.transcode_execution_path_json AS session_transcode_execution_path_json,
                    s.current_stream_generation AS session_current_stream_generation,
                    l.stream_lease_id AS lease_stream_lease_id,
                    l.playback_session_id AS lease_playback_session_id,
                    l.media_source_id AS lease_media_source_id,
                    l.route_scope AS lease_route_scope,
                    l.media_time_origin_ms AS lease_media_time_origin_ms,
                    l.requested_position_ms AS lease_requested_position_ms,
                    l.stream_generation AS lease_stream_generation,
                    l.created_at_ms AS lease_created_at_ms,
                    l.last_accessed_at_ms AS lease_last_accessed_at_ms,
                    l.expires_at_ms AS lease_expires_at_ms,
                    l.work_directory AS lease_work_directory,
                    m.absolute_path,
                    m.container,
                    m.bitrate_bps,
                    m.width,
                    m.height,
                    m.video_codec,
                    m.video_profile,
                    m.video_level,
                    m.video_bit_depth,
                    m.frame_rate,
                    m.technical_details_json,
                    m.audio_tracks_json
                  FROM stream_leases l
                  JOIN playback_sessions s
                    ON s.playback_session_id = l.playback_session_id
                  JOIN media_sources m
                    ON m.media_source_id = l.media_source_id
                 WHERE l.stream_lease_id = {}
                   AND l.revoked_at_ms IS NULL
                 LIMIT 1
                ",
                &[SqlArg::Text(stream_lease_id.to_string())],
            )
            .await?
            .as_ref()
            .map(row_to_lease_access)
            .transpose()
        })
    }

    pub(crate) fn touch_lease(
        &self,
        access: &LeaseAccessRow,
        require_ready: bool,
        session_resume_ttl_ms: u64,
        now_ms: u64,
    ) -> Result<LeaseTouchResult> {
        if access.lease.expires_at_ms <= now_ms || access.session.stopped_at_ms.is_some() {
            self.revoke_lease(access.lease.stream_lease_id.clone(), now_ms)?;
            return Ok(LeaseTouchResult::Expired);
        }
        if require_ready && !matches!(
            access.session.state,
            PlaybackState::Ready | PlaybackState::Active | PlaybackState::Idle
        ) {
            return Ok(LeaseTouchResult::WorkerStarting);
        }

        let datastore = self.datastore.clone();
        let stream_lease_id = access.lease.stream_lease_id.clone();
        let playback_session_id = access.session.playback_session_id;
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "touch_stream_lease", move |transaction| {
                let stream_lease_id = stream_lease_id.clone();
                Box::pin(async move {
                    let expires_at_ms = i64_from_u64(now_ms + session_resume_ttl_ms, "expires_at_ms")?;
                    let touched = SqlRuntime::execute(
                        SqlExec::Tx(transaction),
                        "
                        UPDATE stream_leases
                           SET last_accessed_at_ms = {},
                               expires_at_ms = {}
                         WHERE stream_lease_id = {}
                           AND revoked_at_ms IS NULL
                        ",
                        &[
                            SqlArg::I64(i64_from_u64(now_ms, "last_accessed_at_ms")?),
                            SqlArg::I64(expires_at_ms),
                            SqlArg::Text(stream_lease_id.to_string()),
                        ],
                    )
                    .await?;
                    if touched == 0 {
                        return Ok(LeaseTouchResult::Expired);
                    }
                    SqlRuntime::execute(
                        SqlExec::Tx(transaction),
                        "
                        UPDATE playback_sessions
                           SET last_heartbeat_at_ms = {},
                               updated_at_ms = {},
                               active_stream_lease_expires_at_ms = {}
                         WHERE playback_session_id = {}
                           AND active_stream_lease_id = {}
                        ",
                        &[
                            SqlArg::I64(i64_from_u64(now_ms, "last_heartbeat_at_ms")?),
                            SqlArg::I64(i64_from_u64(now_ms, "updated_at_ms")?),
                            SqlArg::I64(expires_at_ms),
                            SqlArg::Text(playback_session_id.to_string()),
                            SqlArg::Text(stream_lease_id.to_string()),
                        ],
                    )
                    .await?;
                    Ok(LeaseTouchResult::Touched)
                })
            })
            .await
        })
    }

    pub(crate) fn cleanup_stale_state(&self, now_ms: u64, session_expiry_ms: u64) -> Result<()> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(
                &datastore,
                "cleanup_stale_playback_state",
                move |transaction| {
                    Box::pin(async move {
                        SqlRuntime::execute(
                            SqlExec::Tx(transaction),
                            "
                        UPDATE stream_leases
                           SET revoked_at_ms = {}
                         WHERE revoked_at_ms IS NULL
                           AND expires_at_ms <= {}
                        ",
                            &[
                                SqlArg::I64(i64_from_u64(now_ms, "revoked_at_ms")?),
                                SqlArg::I64(i64_from_u64(now_ms, "expires_at_ms")?),
                            ],
                        )
                        .await?;
                        SqlRuntime::execute(
                            SqlExec::Tx(transaction),
                            "
                        UPDATE playback_sessions
                           SET state = {},
                               updated_at_ms = {},
                               stopped_at_ms = {},
                               worker_attached = {},
                               active_stream_lease_id = NULL,
                               active_stream_lease_expires_at_ms = NULL
                         WHERE stopped_at_ms IS NULL
                           AND last_heartbeat_at_ms < {}
                        ",
                            &[
                                SqlArg::Text(PlaybackState::Ended.as_str().to_string()),
                                SqlArg::I64(i64_from_u64(now_ms, "updated_at_ms")?),
                                SqlArg::I64(i64_from_u64(now_ms, "stopped_at_ms")?),
                                SqlArg::Bool(false),
                                SqlArg::I64(i64_from_u64(session_expiry_ms, "session_expiry_ms")?),
                            ],
                        )
                        .await?;
                        SqlRuntime::execute(
                            SqlExec::Tx(transaction),
                            "
                        UPDATE stream_leases
                           SET revoked_at_ms = {}
                         WHERE revoked_at_ms IS NULL
                           AND playback_session_id IN (
                               SELECT playback_session_id
                                 FROM playback_sessions
                                WHERE stopped_at_ms IS NOT NULL
                           )
                        ",
                            &[SqlArg::I64(i64_from_u64(now_ms, "revoked_at_ms")?)],
                        )
                        .await?;
                        Ok(())
                    })
                },
            )
            .await
        })
    }

    pub(crate) fn idle_worker_leases(
        &self,
        idle_before_ms: u64,
    ) -> Result<Vec<(PlaybackSessionId, StreamLeaseId)>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                datastore.read_exec(),
                "
                SELECT playback_session_id, active_stream_lease_id
                 FROM playback_sessions
                 WHERE worker_attached = {}
                   AND stopped_at_ms IS NULL
                   AND active_stream_lease_id IS NOT NULL
                   AND last_heartbeat_at_ms < {}
                ",
                &[
                    SqlArg::Bool(true),
                    SqlArg::I64(i64_from_u64(idle_before_ms, "idle_before_ms")?),
                ],
            )
            .await?;
            rows.iter()
                .map(|row| Ok((
                    parse_id(row.text("playback_session_id")?, "playback_session_id")?,
                    parse_id(row.text("active_stream_lease_id")?, "active_stream_lease_id")?,
                )))
                .collect()
        })
    }

    pub(crate) fn release_idle_worker(
        &self,
        session_id: PlaybackSessionId,
        lease_id: &StreamLeaseId,
        idle_before_ms: u64,
        now_ms: u64,
    ) -> Result<bool> {
        let datastore = self.datastore.clone();
        let lease_id = lease_id.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "release_idle_worker", move |transaction| {
                let lease_id = lease_id.clone();
                Box::pin(async move {
                    let released = SqlRuntime::execute(
                        SqlExec::Tx(transaction),
                        "UPDATE playback_sessions
                            SET state = {}, updated_at_ms = {}, worker_attached = {},
                                active_stream_lease_id = NULL, active_stream_lease_expires_at_ms = NULL,
                                startup_deadline_at_ms = NULL
                          WHERE playback_session_id = {} AND active_stream_lease_id = {}
                            AND worker_attached = {} AND stopped_at_ms IS NULL
                            AND last_heartbeat_at_ms < {}",
                        &[
                            SqlArg::Text(PlaybackState::Idle.as_str().to_string()),
                            SqlArg::I64(i64_from_u64(now_ms, "updated_at_ms")?),
                            SqlArg::Bool(false),
                            SqlArg::Text(session_id.to_string()),
                            SqlArg::Text(lease_id.to_string()),
                            SqlArg::Bool(true),
                            SqlArg::I64(i64_from_u64(idle_before_ms, "idle_before_ms")?),
                        ],
                    ).await?;
                    if released > 0 {
                        revoke_lease_tx(transaction, &lease_id, now_ms).await?;
                    }
                    Ok(released > 0)
                })
            }).await
        })
    }

    pub(crate) fn expired_work_dirs(&self, now_ms: u64) -> Result<Vec<(StreamLeaseId, PathBuf)>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                datastore.read_exec(),
                "
                SELECT stream_lease_id, work_directory
                  FROM stream_leases
                 WHERE work_directory IS NOT NULL
                   AND (
                       (revoked_at_ms IS NOT NULL AND revoked_at_ms <= {})
                       OR expires_at_ms <= {}
                   )
                ",
                &[
                    SqlArg::I64(i64_from_u64(now_ms, "revoked_at_ms")?),
                    SqlArg::I64(i64_from_u64(now_ms, "expires_at_ms")?),
                ],
            )
            .await?;
            rows.iter()
                .map(|row| {
                    Ok((
                        parse_id(row.text("stream_lease_id")?, "stream_lease_id")?,
                        PathBuf::from(row.text("work_directory")?),
                    ))
                })
                .collect()
        })
    }

    pub(crate) fn clear_lease_work_directory(&self, lease_id: StreamLeaseId) -> Result<()> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(
                &datastore,
                "clear_lease_work_directory",
                move |transaction| {
                    let lease_id = lease_id.clone();
                    Box::pin(async move {
                        SqlRuntime::execute(
                            SqlExec::Tx(transaction),
                            "UPDATE stream_leases SET work_directory = NULL WHERE stream_lease_id = {}",
                            &[SqlArg::Text(lease_id.to_string())],
                        )
                        .await?;
                        Ok(())
                    })
                },
            )
            .await
        })
    }

    pub(crate) fn recover_streaming_state(&self, now_ms: u64) -> Result<()> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "recover_streaming_state", move |transaction| {
                Box::pin(async move {
                    SqlRuntime::execute(
                        SqlExec::Tx(transaction),
                        "
                        UPDATE playback_sessions
                           SET state = {},
                               updated_at_ms = {},
                               last_heartbeat_at_ms = {},
                               stopped_at_ms = {},
                               worker_attached = {},
                               terminal_failure_summary = 'server restarted while stream worker was active',
                               active_stream_lease_id = NULL,
                               active_stream_lease_expires_at_ms = NULL
                         WHERE worker_attached = {}
                           AND stopped_at_ms IS NULL
                        ",
                        &[
                            SqlArg::Text(PlaybackState::Failed.as_str().to_string()),
                            SqlArg::I64(i64_from_u64(now_ms, "updated_at_ms")?),
                            SqlArg::I64(i64_from_u64(now_ms, "last_heartbeat_at_ms")?),
                            SqlArg::I64(i64_from_u64(now_ms, "stopped_at_ms")?),
                            SqlArg::Bool(false),
                            SqlArg::Bool(true),
                        ],
                    )
                    .await?;
                    SqlRuntime::execute(
                        SqlExec::Tx(transaction),
                        "
                        UPDATE stream_leases
                           SET revoked_at_ms = {}
                         WHERE revoked_at_ms IS NULL
                           AND playback_session_id IN (
                               SELECT playback_session_id
                                 FROM playback_sessions
                                WHERE state = {}
                                  AND stopped_at_ms = {}
                           )
                        ",
                        &[
                            SqlArg::I64(i64_from_u64(now_ms, "revoked_at_ms")?),
                            SqlArg::Text(PlaybackState::Failed.as_str().to_string()),
                            SqlArg::I64(i64_from_u64(now_ms, "stopped_at_ms")?),
                        ],
                    )
                    .await?;
                    Ok(())
                })
            })
            .await
        })
    }

    pub(crate) fn clear_all_work_directories(&self) -> Result<()> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(
                &datastore,
                "clear_playback_work_directories",
                move |transaction| {
                    Box::pin(async move {
                        SqlRuntime::execute(
                            SqlExec::Tx(transaction),
                            "UPDATE stream_leases SET work_directory = NULL",
                            &[],
                        )
                        .await?;
                        SqlRuntime::execute(
                            SqlExec::Tx(transaction),
                            "UPDATE playback_sessions SET work_directory = NULL",
                            &[],
                        )
                        .await?;
                        Ok(())
                    })
                },
            )
            .await
        })
    }

    pub(crate) fn has_active_hls_sessions(&self) -> Result<bool> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            let count = SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "
                SELECT COUNT(*) AS active_count
                  FROM playback_sessions
                 WHERE stopped_at_ms IS NULL
                   AND mode IN ({}, {})
                ",
                &[
                    SqlArg::Text(PlaybackMethod::HlsRemux.as_str().to_string()),
                    SqlArg::Text(PlaybackMethod::HlsTranscode.as_str().to_string()),
                ],
            )
            .await?
            .as_ref()
            .map(|row| row.i64("active_count"))
            .transpose()?
            .unwrap_or(0);
            Ok(count > 0)
        })
    }

    pub(crate) fn live_work_directories(&self) -> Result<Vec<PathBuf>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                datastore.read_exec(),
                "
                SELECT DISTINCT work_directory
                  FROM stream_leases
                 WHERE revoked_at_ms IS NULL
                   AND work_directory IS NOT NULL
                ",
                &[],
            )
            .await?;
            rows.iter()
                .map(|row| Ok(PathBuf::from(row.text("work_directory")?)))
                .collect()
        })
    }

    pub(crate) fn work_directories_for_leases(
        &self,
        lease_ids: Vec<StreamLeaseId>,
    ) -> Result<Vec<PathBuf>> {
        let mut work_directories = Vec::new();
        for lease_id in lease_ids {
            if let Some(work_directory) = self.work_directory_for_lease(lease_id)? {
                work_directories.push(work_directory);
            }
        }
        Ok(work_directories)
    }

    pub(crate) fn session_is_current_worker(
        &self,
        playback_session_id: PlaybackSessionId,
        lease_id: &StreamLeaseId,
        stream_generation: u64,
    ) -> Result<bool> {
        Ok(self
            .load_session(playback_session_id)?
            .is_some_and(|session| {
                session.worker_attached
                    && session.stopped_at_ms.is_none()
                    && session.active_lease_id.as_ref() == Some(lease_id)
                    && session.current_stream_generation == stream_generation
            }))
    }

    pub(crate) fn mark_session_ready_if_current(
        &self,
        playback_session_id: PlaybackSessionId,
        lease_id: &StreamLeaseId,
        stream_generation: u64,
        now_ms: u64,
    ) -> Result<()> {
        let datastore = self.datastore.clone();
        let lease_id = lease_id.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(
                &datastore,
                "mark_session_ready_if_current",
                move |transaction| {
                    let playback_session_id = playback_session_id;
                    let lease_id = lease_id.clone();
                    Box::pin(async move {
                        SqlRuntime::execute(
                            SqlExec::Tx(transaction),
                            "
                            UPDATE playback_sessions
                               SET state = CASE WHEN is_paused THEN {} ELSE {} END,
                                   updated_at_ms = {},
                                   startup_deadline_at_ms = NULL
                             WHERE playback_session_id = {}
                               AND active_stream_lease_id = {}
                               AND current_stream_generation = {}
                            ",
                            &[
                                SqlArg::Text(PlaybackState::Idle.as_str().to_string()),
                                SqlArg::Text(PlaybackState::Ready.as_str().to_string()),
                                SqlArg::I64(i64_from_u64(now_ms, "updated_at_ms")?),
                                SqlArg::Text(playback_session_id.to_string()),
                                SqlArg::Text(lease_id.to_string()),
                                SqlArg::I64(i64_from_u64(
                                    stream_generation,
                                    "current_stream_generation",
                                )?),
                            ],
                        )
                        .await?;
                        Ok(())
                    })
                },
            )
            .await
        })
    }

    pub(crate) fn mark_session_failed_if_current(
        &self,
        playback_session_id: PlaybackSessionId,
        lease_id: &StreamLeaseId,
        stream_generation: u64,
        failure_summary: String,
        now_ms: u64,
    ) -> Result<()> {
        let datastore = self.datastore.clone();
        let lease_id = lease_id.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(
                &datastore,
                "mark_session_failed_if_current",
                move |transaction| {
                    let lease_id = lease_id.clone();
                    let failure_summary = failure_summary.clone();
                    Box::pin(async move {
                        let updated = SqlRuntime::execute(
                            SqlExec::Tx(transaction),
                            "
                        UPDATE playback_sessions
                           SET state = {},
                               updated_at_ms = {},
                               last_heartbeat_at_ms = {},
                               stopped_at_ms = {},
                               worker_attached = {},
                               terminal_failure_summary = {},
                               active_stream_lease_id = NULL,
                               active_stream_lease_expires_at_ms = NULL,
                               startup_deadline_at_ms = NULL
                         WHERE playback_session_id = {}
                           AND active_stream_lease_id = {}
                           AND current_stream_generation = {}
                        ",
                            &[
                                SqlArg::Text(PlaybackState::Failed.as_str().to_string()),
                                SqlArg::I64(i64_from_u64(now_ms, "updated_at_ms")?),
                                SqlArg::I64(i64_from_u64(now_ms, "last_heartbeat_at_ms")?),
                                SqlArg::I64(i64_from_u64(now_ms, "stopped_at_ms")?),
                                SqlArg::Bool(false),
                                SqlArg::Text(failure_summary),
                                SqlArg::Text(playback_session_id.to_string()),
                                SqlArg::Text(lease_id.to_string()),
                                SqlArg::I64(i64_from_u64(
                                    stream_generation,
                                    "current_stream_generation",
                                )?),
                            ],
                        )
                        .await?;
                        if updated != 0 {
                            revoke_session_leases_tx(transaction, playback_session_id, now_ms).await?;
                        }
                        Ok(())
                    })
                },
            )
            .await
        })
    }

    pub(crate) fn mark_worker_stopped(
        &self,
        playback_session_id: PlaybackSessionId,
        lease_id: &StreamLeaseId,
        reason: WorkerStopReason,
        now_ms: u64,
    ) -> Result<()> {
        let datastore = self.datastore.clone();
        let lease_id = lease_id.clone();
        wait_for_sql(async move {
            match reason {
                WorkerStopReason::Replace => {
                    SqlRuntime::run_in_transaction(
                        &datastore,
                        "mark_worker_replaced",
                        move |transaction| {
                            let lease_id = lease_id.clone();
                            Box::pin(async move {
                                SqlRuntime::execute(
                                    SqlExec::Tx(transaction),
                                    "
                                    UPDATE stream_leases
                                       SET revoked_at_ms = COALESCE(revoked_at_ms, {})
                                     WHERE stream_lease_id = {}
                                    ",
                                    &[
                                        SqlArg::I64(i64_from_u64(now_ms, "revoked_at_ms")?),
                                        SqlArg::Text(lease_id.to_string()),
                                    ],
                                )
                                .await
                            })
                        },
                    )
                    .await?;
                }
                WorkerStopReason::Idle => {} // The lease was released before signaling the worker.
                WorkerStopReason::End | WorkerStopReason::Shutdown => {
                    SqlRuntime::run_in_transaction(
                        &datastore,
                        "mark_worker_detached",
                        move |transaction| {
                            let lease_id = lease_id.clone();
                            Box::pin(async move {
                                SqlRuntime::execute(
                                    SqlExec::Tx(transaction),
                                    "
                                    UPDATE playback_sessions
                                       SET worker_attached = {},
                                           startup_deadline_at_ms = NULL
                                     WHERE playback_session_id = {}
                                       AND active_stream_lease_id = {}
                                    ",
                                    &[
                                        SqlArg::Bool(false),
                                        SqlArg::Text(playback_session_id.to_string()),
                                        SqlArg::Text(lease_id.to_string()),
                                    ],
                                )
                                .await
                            })
                        },
                    )
                    .await?;
                }
            }
            Ok(())
        })
    }

    /// How many people are watching this way right now. Left out are the ones whose player
    /// went quiet, although their session stays open so that it can carry on.
    pub(crate) fn active_session_count_for_method(&self, method: PlaybackMethod) -> Result<u64> {
        let datastore = self.datastore.clone();
        let heard_from_after = TimestampMs::now().0.saturating_sub(super::SILENT_AFTER_MS);
        wait_for_sql(async move {
            let count = SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "
                SELECT COUNT(*) AS active_count
                  FROM playback_sessions
                 WHERE stopped_at_ms IS NULL
                   AND mode = {}
                   AND last_heartbeat_at_ms > {}
                ",
                &[
                    SqlArg::Text(method.as_str().to_string()),
                    SqlArg::I64(i64_from_u64(heard_from_after, "heard_from_after")?),
                ],
            )
            .await?
            .as_ref()
            .map(|row| row.i64("active_count"))
            .transpose()?
            .unwrap_or(0);
            u64_from_i64(count, "active_count")
        })
    }

    fn revoke_lease(&self, lease_id: StreamLeaseId, now_ms: u64) -> Result<()> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::run_in_transaction(&datastore, "revoke_lease", move |transaction| {
                let lease_id = lease_id.clone();
                Box::pin(async move {
                    revoke_lease_exec(SqlExec::Tx(transaction), &lease_id, now_ms).await
                })
            })
            .await
        })
    }

    fn work_directory_for_lease(&self, lease_id: StreamLeaseId) -> Result<Option<PathBuf>> {
        let datastore = self.datastore.clone();
        wait_for_sql(async move {
            SqlRuntime::fetch_optional(
                datastore.read_exec(),
                "
                SELECT work_directory
                  FROM stream_leases
                 WHERE stream_lease_id = {}
                 LIMIT 1
                ",
                &[SqlArg::Text(lease_id.to_string())],
            )
            .await?
            .as_ref()
            .map(|row| row.opt_text("work_directory"))
            .transpose()
            .map(|value| value.flatten().map(PathBuf::from))
        })
    }
}

#[derive(Debug, Clone)]
pub(crate) struct BookmarkWrite {
    pub(crate) user_id: UserId,
    pub(crate) library_root_id: LibraryId,
    pub(crate) item_kind: PlaybackItemKind,
    pub(crate) item_id: String,
    pub(crate) media_source_id: MediaSourceId,
    pub(crate) position_ms: u64,
    pub(crate) runtime_ms: Option<u64>,
    pub(crate) updated_at_ms: u64,
}

#[derive(Debug, Clone)]
pub(crate) struct PlaybackProgressWrite {
    pub(crate) playback_session_id: PlaybackSessionId,
    pub(crate) active_lease_id: Option<StreamLeaseId>,
    pub(crate) position_ms: u64,
    pub(crate) is_paused: bool,
    pub(crate) is_muted: bool,
    pub(crate) volume_level: Option<u32>,
    pub(crate) state: PlaybackState,
    pub(crate) lease_expires_at_ms: Option<u64>,
    pub(crate) updated_at_ms: u64,
    pub(crate) bookmark: BookmarkWrite,
}

#[derive(Debug, Clone)]
pub(crate) struct PlaybackPingWrite {
    pub(crate) playback_session_id: PlaybackSessionId,
    pub(crate) active_lease_id: Option<StreamLeaseId>,
    pub(crate) lease_expires_at_ms: Option<u64>,
    pub(crate) updated_at_ms: u64,
}

#[derive(Debug, Clone)]
pub(crate) struct PlaybackSessionWrite {
    pub(crate) playback_session_id: PlaybackSessionId,
    pub(crate) auth_session_id: SessionId,
    pub(crate) user_id: UserId,
    pub(crate) device_id: DeviceId,
    pub(crate) library_root_id: LibraryId,
    pub(crate) item_kind: PlaybackItemKind,
    pub(crate) item_id: String,
    pub(crate) media_source_id: MediaSourceId,
    pub(crate) selected_method: PlaybackMethod,
    pub(crate) state: PlaybackState,
    pub(crate) position_ms: u64,
    pub(crate) runtime_ms: Option<u64>,
    pub(crate) selected_audio_track_index: Option<u32>,
    pub(crate) selected_subtitle_track_index: Option<u32>,
    pub(crate) started_at_ms: u64,
    pub(crate) worker_attached: bool,
    pub(crate) transcode_execution_path: Option<TranscodeExecutionPath>,
    pub(crate) active_lease_id: StreamLeaseId,
    pub(crate) active_lease_expires_at_ms: u64,
    pub(crate) work_directory: Option<String>,
    pub(crate) startup_deadline_at_ms: Option<u64>,
    pub(crate) decision_json: String,
    pub(crate) current_stream_generation: u64,
}

#[derive(Debug, Clone)]
pub(crate) struct StartPlaybackWrite {
    pub(crate) session: PlaybackSessionWrite,
    pub(crate) lease: StreamLeaseRow,
}

#[derive(Debug, Clone)]
pub(crate) struct DirectSeekWrite {
    pub(crate) playback_session_id: PlaybackSessionId,
    pub(crate) position_ms: u64,
    pub(crate) updated_at_ms: u64,
}

#[derive(Debug, Clone)]
pub(crate) struct HlsSeekWrite {
    pub(crate) playback_session_id: PlaybackSessionId,
    pub(crate) previous_active_lease_id: Option<StreamLeaseId>,
    pub(crate) previous_lease_expires_at_ms: u64,
    pub(crate) new_lease: StreamLeaseRow,
    pub(crate) position_ms: u64,
    pub(crate) startup_deadline_at_ms: u64,
    pub(crate) transcode_execution_path: Option<TranscodeExecutionPath>,
    pub(crate) updated_at_ms: u64,
}

#[derive(Debug, Clone)]
pub(crate) struct EndPlaybackWrite {
    pub(crate) playback_session_id: PlaybackSessionId,
    pub(crate) position_ms: u64,
    pub(crate) updated_at_ms: u64,
    pub(crate) bookmark: BookmarkWrite,
}

async fn insert_playback_session_tx(
    transaction: &mut SqlTx<'_>,
    session: &PlaybackSessionWrite,
) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "
        INSERT INTO playback_sessions (
            playback_session_id,
            auth_session_id,
            user_id,
            device_id,
            library_root_id,
            item_kind,
            item_id,
            media_source_id,
            mode,
            state,
            position_ms,
            is_paused,
            is_muted,
            volume_level,
            runtime_ms,
            selected_audio_track_index,
            selected_subtitle_track_index,
            started_at_ms,
            updated_at_ms,
            last_heartbeat_at_ms,
            stopped_at_ms,
            worker_attached,
            active_stream_lease_id,
            active_stream_lease_expires_at_ms,
            work_directory,
            startup_deadline_at_ms,
            terminal_failure_summary,
            decision_json,
            transcode_execution_path_json,
            current_stream_generation
        ) VALUES (
            {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {},
            NULL, {}, {}, {}, {}, {}, NULL, {}, {}, {}
        )
        ",
        &[
            SqlArg::Text(session.playback_session_id.to_string()),
            SqlArg::Text(session.auth_session_id.to_string()),
            SqlArg::Text(session.user_id.to_string()),
            SqlArg::Text(session.device_id.to_string()),
            SqlArg::Text(session.library_root_id.to_string()),
            SqlArg::Text(session.item_kind.as_str().to_string()),
            SqlArg::Text(session.item_id.clone()),
            SqlArg::Text(session.media_source_id.to_string()),
            SqlArg::Text(session.selected_method.as_str().to_string()),
            SqlArg::Text(session.state.as_str().to_string()),
            SqlArg::I64(i64_from_u64(session.position_ms, "position_ms")?),
            SqlArg::Bool(false),
            SqlArg::Bool(false),
            SqlArg::OptI64(None),
            SqlArg::OptI64(
                session
                    .runtime_ms
                    .map(|value| i64_from_u64(value, "runtime_ms"))
                    .transpose()?,
            ),
            SqlArg::OptI64(session.selected_audio_track_index.map(i64::from)),
            SqlArg::OptI64(session.selected_subtitle_track_index.map(i64::from)),
            SqlArg::I64(i64_from_u64(session.started_at_ms, "started_at_ms")?),
            SqlArg::I64(i64_from_u64(session.started_at_ms, "updated_at_ms")?),
            SqlArg::I64(i64_from_u64(session.started_at_ms, "last_heartbeat_at_ms")?),
            SqlArg::Bool(session.worker_attached),
            SqlArg::Text(session.active_lease_id.to_string()),
            SqlArg::I64(i64_from_u64(
                session.active_lease_expires_at_ms,
                "active_stream_lease_expires_at_ms",
            )?),
            SqlArg::OptText(session.work_directory.clone()),
            SqlArg::OptI64(
                session
                    .startup_deadline_at_ms
                    .map(|value| i64_from_u64(value, "startup_deadline_at_ms"))
                    .transpose()?,
            ),
            SqlArg::Text(session.decision_json.clone()),
            SqlArg::OptJson(
                session
                    .transcode_execution_path
                    .as_ref()
                    .map(serde_json::to_value)
                    .transpose()?,
            ),
            SqlArg::I64(i64_from_u64(
                session.current_stream_generation,
                "current_stream_generation",
            )?),
        ],
    )
    .await?;
    Ok(())
}

async fn insert_stream_lease_tx(transaction: &mut SqlTx<'_>, lease: &StreamLeaseRow) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "
        INSERT INTO stream_leases (
            stream_lease_id,
            playback_session_id,
            media_source_id,
            route_scope,
            media_time_origin_ms,
            requested_position_ms,
            stream_generation,
            created_at_ms,
            last_accessed_at_ms,
            expires_at_ms,
            revoked_at_ms,
            work_directory
        ) VALUES ({}, {}, {}, {}, {}, {}, {}, {}, {}, {}, NULL, {})
        ",
        &[
            SqlArg::Text(lease.stream_lease_id.to_string()),
            SqlArg::Text(lease.playback_session_id.to_string()),
            SqlArg::Text(lease.media_source_id.to_string()),
            SqlArg::Text(lease.route_scope.as_str().to_string()),
            SqlArg::I64(i64_from_u64(
                lease.media_time_origin_ms,
                "media_time_origin_ms",
            )?),
            SqlArg::I64(i64_from_u64(
                lease.requested_position_ms,
                "requested_position_ms",
            )?),
            SqlArg::I64(i64_from_u64(lease.stream_generation, "stream_generation")?),
            SqlArg::I64(i64_from_u64(lease.created_at_ms, "created_at_ms")?),
            SqlArg::I64(i64_from_u64(
                lease.last_accessed_at_ms,
                "last_accessed_at_ms",
            )?),
            SqlArg::I64(i64_from_u64(lease.expires_at_ms, "expires_at_ms")?),
            SqlArg::OptText(lease.work_directory.clone()),
        ],
    )
    .await?;
    Ok(())
}

async fn upsert_or_clear_bookmark_tx(
    transaction: &mut SqlTx<'_>,
    bookmark: &BookmarkWrite,
) -> Result<()> {
    if bookmark_is_resumable(bookmark.position_ms, bookmark.runtime_ms) {
        upsert_bookmark(SqlExec::Tx(transaction), bookmark).await
    } else {
        SqlRuntime::execute(
            SqlExec::Tx(transaction),
            "
            DELETE FROM playback_bookmarks
             WHERE user_id = {}
               AND item_kind = {}
               AND item_id = {}
            ",
            &[
                SqlArg::Text(bookmark.user_id.to_string()),
                SqlArg::Text(bookmark.item_kind.as_str().to_string()),
                SqlArg::Text(bookmark.item_id.clone()),
            ],
        )
        .await?;
        Ok(())
    }
}

async fn revoke_session_leases_tx(
    transaction: &mut SqlTx<'_>,
    playback_session_id: PlaybackSessionId,
    now_ms: u64,
) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "
        UPDATE stream_leases
           SET revoked_at_ms = {}
         WHERE playback_session_id = {}
           AND revoked_at_ms IS NULL
        ",
        &[
            SqlArg::I64(i64_from_u64(now_ms, "revoked_at_ms")?),
            SqlArg::Text(playback_session_id.to_string()),
        ],
    )
    .await?;
    Ok(())
}

async fn revoke_lease_tx(
    transaction: &mut SqlTx<'_>,
    lease_id: &StreamLeaseId,
    now_ms: u64,
) -> Result<()> {
    revoke_lease_exec(SqlExec::Tx(transaction), lease_id, now_ms).await
}

async fn revoke_lease_exec(
    exec: SqlExec<'_, '_>,
    lease_id: &StreamLeaseId,
    now_ms: u64,
) -> Result<()> {
    SqlRuntime::execute(
        exec,
        "
        UPDATE stream_leases
           SET revoked_at_ms = {}
         WHERE stream_lease_id = {}
        ",
        &[
            SqlArg::I64(i64_from_u64(now_ms, "revoked_at_ms")?),
            SqlArg::Text(lease_id.to_string()),
        ],
    )
    .await?;
    Ok(())
}

async fn mark_session_ended_tx(
    transaction: &mut SqlTx<'_>,
    playback_session_id: PlaybackSessionId,
    now_ms: u64,
) -> Result<()> {
    SqlRuntime::execute(
        SqlExec::Tx(transaction),
        "
        UPDATE playback_sessions
           SET state = {},
               updated_at_ms = {},
               last_heartbeat_at_ms = {},
               stopped_at_ms = {},
               worker_attached = {},
               active_stream_lease_id = NULL,
               active_stream_lease_expires_at_ms = NULL,
               startup_deadline_at_ms = NULL
         WHERE playback_session_id = {}
        ",
        &[
            SqlArg::Text(PlaybackState::Ended.as_str().to_string()),
            SqlArg::I64(i64_from_u64(now_ms, "updated_at_ms")?),
            SqlArg::I64(i64_from_u64(now_ms, "last_heartbeat_at_ms")?),
            SqlArg::I64(i64_from_u64(now_ms, "stopped_at_ms")?),
            SqlArg::Bool(false),
            SqlArg::Text(playback_session_id.to_string()),
        ],
    )
    .await?;
    Ok(())
}

async fn load_session_row(
    exec: SqlExec<'_, '_>,
    playback_session_id: PlaybackSessionId,
) -> Result<Option<PlaybackSessionRow>> {
    SqlRuntime::fetch_optional(
        exec,
        "
        SELECT
            playback_session_id,
            auth_session_id,
            user_id,
            device_id,
            library_root_id,
            item_kind,
            item_id,
            media_source_id,
            mode,
            state,
            position_ms,
            is_paused,
            is_muted,
            volume_level,
            runtime_ms,
            selected_audio_track_index,
            selected_subtitle_track_index,
            started_at_ms,
            updated_at_ms,
            last_heartbeat_at_ms,
            stopped_at_ms,
            worker_attached,
            active_stream_lease_id,
            active_stream_lease_expires_at_ms,
            work_directory,
            terminal_failure_summary,
            decision_json,
            transcode_execution_path_json,
            current_stream_generation
          FROM playback_sessions
         WHERE playback_session_id = {}
         LIMIT 1
        ",
        &[SqlArg::Text(playback_session_id.to_string())],
    )
    .await?
    .as_ref()
    .map(|row| row_to_playback_session(row, ""))
    .transpose()
}

async fn load_active_sessions_for_user(
    exec: SqlExec<'_, '_>,
    user_id: UserId,
    device_id: Option<DeviceId>,
    min_last_activity_at_ms: Option<u64>,
) -> Result<Vec<PlaybackSessionRow>> {
    let mut args = vec![SqlArg::Text(user_id.to_string())];
    let device_filter = if let Some(device_id) = device_id {
        args.push(SqlArg::Text(device_id.to_string()));
        " AND device_id = {}"
    } else {
        ""
    };
    let active_within_filter = if let Some(min_last_activity_at_ms) = min_last_activity_at_ms {
        args.push(SqlArg::I64(i64_from_u64(
            min_last_activity_at_ms,
            "min_last_activity_at_ms",
        )?));
        " AND last_heartbeat_at_ms >= {}"
    } else {
        ""
    };
    let sql = format!(
        "
        SELECT
            playback_session_id,
            auth_session_id,
            user_id,
            device_id,
            library_root_id,
            item_kind,
            item_id,
            media_source_id,
            mode,
            state,
            position_ms,
            is_paused,
            is_muted,
            volume_level,
            runtime_ms,
            selected_audio_track_index,
            selected_subtitle_track_index,
            started_at_ms,
            updated_at_ms,
            last_heartbeat_at_ms,
            stopped_at_ms,
            worker_attached,
            active_stream_lease_id,
            active_stream_lease_expires_at_ms,
            work_directory,
            terminal_failure_summary,
            decision_json,
            transcode_execution_path_json,
            current_stream_generation
          FROM playback_sessions
         WHERE user_id = {{}}
           {device_filter}
           {active_within_filter}
           AND stopped_at_ms IS NULL
         ORDER BY updated_at_ms DESC, started_at_ms DESC
        "
    );
    let rows = SqlRuntime::fetch_all(exec, &sql, &args).await?;
    rows.iter()
        .map(|row| row_to_playback_session(row, ""))
        .collect()
}

async fn load_active_sessions_for_device_tx(
    transaction: &mut SqlTx<'_>,
    user_id: UserId,
    device_id: DeviceId,
) -> Result<Vec<PlaybackSessionRow>> {
    let rows = SqlRuntime::fetch_all(
        SqlExec::Tx(transaction),
        "
        SELECT
            playback_session_id,
            auth_session_id,
            user_id,
            device_id,
            library_root_id,
            item_kind,
            item_id,
            media_source_id,
            mode,
            state,
            position_ms,
            is_paused,
            is_muted,
            volume_level,
            runtime_ms,
            selected_audio_track_index,
            selected_subtitle_track_index,
            started_at_ms,
            updated_at_ms,
            last_heartbeat_at_ms,
            stopped_at_ms,
            worker_attached,
            active_stream_lease_id,
            active_stream_lease_expires_at_ms,
            work_directory,
            terminal_failure_summary,
            decision_json,
            transcode_execution_path_json,
            current_stream_generation
          FROM playback_sessions
         WHERE user_id = {}
           AND device_id = {}
           AND stopped_at_ms IS NULL
        ",
        &[
            SqlArg::Text(user_id.to_string()),
            SqlArg::Text(device_id.to_string()),
        ],
    )
    .await?;
    rows.iter()
        .map(|row| row_to_playback_session(row, ""))
        .collect()
}

async fn upsert_bookmark_preserving_existing_resumable_tx(
    transaction: &mut SqlTx<'_>,
    bookmark: &BookmarkWrite,
) -> Result<()> {
    if !bookmark_is_resumable(bookmark.position_ms, bookmark.runtime_ms) {
        let existing = SqlRuntime::fetch_optional(
            SqlExec::Tx(transaction),
            "
            SELECT position_ms, runtime_ms
              FROM playback_bookmarks
             WHERE user_id = {}
               AND item_kind = {}
               AND item_id = {}
            ",
            &[
                SqlArg::Text(bookmark.user_id.to_string()),
                SqlArg::Text(bookmark.item_kind.as_str().to_string()),
                SqlArg::Text(bookmark.item_id.clone()),
            ],
        )
        .await?;
        if existing
            .as_ref()
            .map(existing_bookmark_is_resumable)
            .transpose()?
            .unwrap_or(false)
        {
            return Ok(());
        }
    }

    upsert_bookmark(SqlExec::Tx(transaction), bookmark).await
}

async fn upsert_bookmark(exec: SqlExec<'_, '_>, bookmark: &BookmarkWrite) -> Result<()> {
    SqlRuntime::execute(
        exec,
        "
        INSERT INTO playback_bookmarks (
            user_id,
            item_kind,
            item_id,
            library_root_id,
            media_source_id,
            position_ms,
            runtime_ms,
            updated_at_ms
        ) VALUES ({}, {}, {}, {}, {}, {}, {}, {})
        ON CONFLICT(user_id, item_kind, item_id) DO UPDATE SET
            library_root_id = excluded.library_root_id,
            media_source_id = excluded.media_source_id,
            position_ms = excluded.position_ms,
            runtime_ms = excluded.runtime_ms,
            updated_at_ms = excluded.updated_at_ms
        ",
        &[
            SqlArg::Text(bookmark.user_id.to_string()),
            SqlArg::Text(bookmark.item_kind.as_str().to_string()),
            SqlArg::Text(bookmark.item_id.clone()),
            SqlArg::Text(bookmark.library_root_id.to_string()),
            SqlArg::Text(bookmark.media_source_id.to_string()),
            SqlArg::I64(i64_from_u64(bookmark.position_ms, "position_ms")?),
            SqlArg::OptI64(
                bookmark
                    .runtime_ms
                    .map(|value| i64_from_u64(value, "runtime_ms"))
                    .transpose()?,
            ),
            SqlArg::I64(i64_from_u64(bookmark.updated_at_ms, "updated_at_ms")?),
        ],
    )
    .await?;
    Ok(())
}
