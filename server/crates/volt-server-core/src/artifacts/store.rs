use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{Context, Result, anyhow};
use tracing::warn;
use volt_model::identity::ids::{LibraryId, MediaSourceId};
use volt_model::library::SubtitleDeliveryKind;

use crate::artifacts::model::{
    SeekArtifactCounts, SeekArtifactRecord, SeekArtifactStatus, SubtitleArtifactRecord,
    SubtitleArtifactStatus, TrickplayArtifactRecord, TrickplayArtifactStatus,
};
use crate::persistence::sql::blocking::wait_for_sql;
use crate::persistence::sql::runtime::{
    SqlArg, SqlExec, SqlRow, SqlRuntime, SqlTx, StoreDatastore, TxFuture,
};

#[derive(Clone)]
pub struct ArtifactStore {
    datastore: StoreDatastore,
}

impl std::fmt::Debug for ArtifactStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ArtifactStore")
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
pub(crate) struct SubtitleArtifactCandidate {
    pub stream_index: u32,
    pub source_revision: String,
    pub subtitle_source_path: String,
    pub codec: Option<String>,
    pub language: Option<String>,
    pub title: Option<String>,
    pub is_default: bool,
    pub is_forced: bool,
    pub is_sdh: bool,
    pub delivery_kind: SubtitleDeliveryKind,
    pub format: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct SeekArtifactCandidate {
    pub media_source_id: MediaSourceId,
    pub source_revision: String,
    pub container: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct TrickplayArtifactCandidate {
    pub media_source_id: MediaSourceId,
    pub source_revision: String,
    pub width: u32,
    pub height: u32,
    pub tile_width: u32,
    pub tile_height: u32,
    pub interval_ms: u64,
    pub thumbnail_count: u32,
    pub tile_count: u32,
    pub output_dir: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TrickplayMediaSourceCandidate {
    pub media_source_id: MediaSourceId,
    pub source_revision: String,
    pub duration_ms: u64,
    pub source_width: u32,
    pub source_height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TrickplaySourceInput {
    pub source_path: String,
    pub video_codec: Option<String>,
    pub video_bit_depth: Option<u32>,
}

impl ArtifactStore {
    pub fn new(datastore: StoreDatastore) -> Self {
        Self { datastore }
    }

    pub(crate) fn run_in_transaction<T, F>(&self, op_name: &'static str, op: F) -> Result<T>
    where
        T: Send + 'static,
        F: for<'tx, 'db> Fn(&'tx mut SqlTx<'db>) -> TxFuture<'tx, T> + Send + Sync + 'static,
    {
        let datastore = self.datastore.clone();
        wait_for_sql(async move { SqlRuntime::run_in_transaction(&datastore, op_name, op).await })
    }

    pub(crate) fn sync_subtitle_artifacts_for_source(
        &self,
        media_source_id: MediaSourceId,
        candidates: Vec<SubtitleArtifactCandidate>,
    ) -> Result<Vec<String>> {
        self.run_in_transaction("sync_subtitle_artifacts_for_source", move |tx| {
            let candidates = candidates.clone();
            Box::pin(async move {
                let existing = load_subtitle_records_for_source_tx(tx, media_source_id).await?;
                let existing_by_stream = existing
                    .iter()
                    .cloned()
                    .map(|record| (record.stream_index, record))
                    .collect::<BTreeMap<_, _>>();
                let keep_indexes = candidates
                    .iter()
                    .map(|candidate| candidate.stream_index)
                    .collect::<BTreeSet<_>>();
                let now_ms =
                    i64_from_u64(volt_model::common::time::TimestampMs::now().0, "now_ms")?;

                for candidate in &candidates {
                    let existing = existing_by_stream.get(&candidate.stream_index);
                    let (status, artifact_path, failure_summary, failed_at_ms) =
                        resolved_artifact_state(existing, candidate);
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "INSERT INTO subtitle_artifacts (
                            media_source_id,
                            stream_index,
                            source_revision,
                            subtitle_source_path,
                            codec,
                            language,
                            title,
                            is_default,
                            is_forced,
                            is_sdh,
                            delivery_kind,
                            status,
                            format,
                            artifact_path,
                            failure_summary,
                            updated_at_ms,
                            failed_at_ms
                        )
                        VALUES ({}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {})
                        ON CONFLICT(media_source_id, stream_index) DO UPDATE SET
                            source_revision = excluded.source_revision,
                            subtitle_source_path = excluded.subtitle_source_path,
                            codec = excluded.codec,
                            language = excluded.language,
                            title = excluded.title,
                            is_default = excluded.is_default,
                            is_forced = excluded.is_forced,
                            is_sdh = excluded.is_sdh,
                            delivery_kind = excluded.delivery_kind,
                            status = excluded.status,
                            format = excluded.format,
                            artifact_path = excluded.artifact_path,
                            failure_summary = excluded.failure_summary,
                            updated_at_ms = excluded.updated_at_ms,
                            failed_at_ms = excluded.failed_at_ms",
                        &[
                            SqlArg::Text(media_source_id.to_string()),
                            SqlArg::I64(i64::from(candidate.stream_index)),
                            SqlArg::Text(candidate.source_revision.clone()),
                            SqlArg::Text(candidate.subtitle_source_path.clone()),
                            SqlArg::OptText(candidate.codec.clone()),
                            SqlArg::OptText(candidate.language.clone()),
                            SqlArg::OptText(candidate.title.clone()),
                            bool_arg(candidate.is_default),
                            bool_arg(candidate.is_forced),
                            bool_arg(candidate.is_sdh),
                            SqlArg::Text(
                                subtitle_delivery_kind_as_str(candidate.delivery_kind).to_string(),
                            ),
                            SqlArg::Text(status.as_str().to_string()),
                            SqlArg::OptText(candidate.format.clone()),
                            SqlArg::OptText(artifact_path),
                            SqlArg::OptText(failure_summary),
                            SqlArg::I64(now_ms),
                            opt_i64_arg(failed_at_ms, "failed_at_ms")?,
                        ],
                    )
                    .await?;
                }

                let stale_paths = existing
                    .into_iter()
                    .filter(|record| !keep_indexes.contains(&record.stream_index))
                    .filter_map(|record| record.artifact_path)
                    .collect::<Vec<_>>();
                for stale in existing_by_stream
                    .keys()
                    .copied()
                    .filter(|stream_index| !keep_indexes.contains(stream_index))
                {
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "DELETE FROM subtitle_artifacts
                          WHERE media_source_id = {}
                            AND stream_index = {}",
                        &[
                            SqlArg::Text(media_source_id.to_string()),
                            SqlArg::I64(i64::from(stale)),
                        ],
                    )
                    .await?;
                }

                Ok(stale_paths)
            })
        })
    }

    pub(crate) fn upsert_ready_subtitle_artifact(
        &self,
        media_source_id: MediaSourceId,
        candidate: SubtitleArtifactCandidate,
        artifact_path: String,
    ) -> Result<()> {
        self.run_in_transaction("upsert_ready_subtitle_artifact", move |tx| {
            let candidate = candidate.clone();
            let artifact_path = artifact_path.clone();
            Box::pin(async move {
                let now_ms =
                    i64_from_u64(volt_model::common::time::TimestampMs::now().0, "now_ms")?;
                SqlRuntime::execute(
                    SqlExec::Tx(tx),
                    "INSERT INTO subtitle_artifacts (
                        media_source_id,
                        stream_index,
                        source_revision,
                        subtitle_source_path,
                        codec,
                        language,
                        title,
                        is_default,
                        is_forced,
                        is_sdh,
                        delivery_kind,
                        status,
                        format,
                        artifact_path,
                        failure_summary,
                        updated_at_ms,
                        failed_at_ms
                    )
                    VALUES ({}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {})
                    ON CONFLICT(media_source_id, stream_index) DO UPDATE SET
                        source_revision = excluded.source_revision,
                        subtitle_source_path = excluded.subtitle_source_path,
                        codec = excluded.codec,
                        language = excluded.language,
                        title = excluded.title,
                        is_default = excluded.is_default,
                        is_forced = excluded.is_forced,
                        is_sdh = excluded.is_sdh,
                        delivery_kind = excluded.delivery_kind,
                        status = excluded.status,
                        format = excluded.format,
                        artifact_path = excluded.artifact_path,
                        failure_summary = excluded.failure_summary,
                        updated_at_ms = excluded.updated_at_ms,
                        failed_at_ms = excluded.failed_at_ms",
                    &[
                        SqlArg::Text(media_source_id.to_string()),
                        SqlArg::I64(i64::from(candidate.stream_index)),
                        SqlArg::Text(candidate.source_revision),
                        SqlArg::Text(candidate.subtitle_source_path),
                        SqlArg::OptText(candidate.codec),
                        SqlArg::OptText(candidate.language),
                        SqlArg::OptText(candidate.title),
                        bool_arg(candidate.is_default),
                        bool_arg(candidate.is_forced),
                        bool_arg(candidate.is_sdh),
                        SqlArg::Text(
                            subtitle_delivery_kind_as_str(candidate.delivery_kind).to_string(),
                        ),
                        SqlArg::Text(SubtitleArtifactStatus::Ready.as_str().to_string()),
                        SqlArg::OptText(candidate.format),
                        SqlArg::Text(artifact_path),
                        SqlArg::OptText(None),
                        SqlArg::I64(now_ms),
                        SqlArg::OptI64(None),
                    ],
                )
                .await?;
                Ok(())
            })
        })
    }

    pub fn load_subtitle_records_for_source(
        &self,
        media_source_id: MediaSourceId,
    ) -> Result<Vec<SubtitleArtifactRecord>> {
        let store = self.clone();
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                store.datastore.read_exec(),
                SUBTITLE_ARTIFACT_SELECT_BY_SOURCE,
                &[SqlArg::Text(media_source_id.to_string())],
            )
            .await?;
            rows.iter().map(map_subtitle_artifact_row).collect()
        })
    }

    pub fn load_subtitle_record(
        &self,
        media_source_id: MediaSourceId,
        stream_index: u32,
    ) -> Result<Option<SubtitleArtifactRecord>> {
        let store = self.clone();
        wait_for_sql(async move {
            SqlRuntime::fetch_optional(
                store.datastore.read_exec(),
                SUBTITLE_ARTIFACT_SELECT_ONE,
                &[
                    SqlArg::Text(media_source_id.to_string()),
                    SqlArg::I64(i64::from(stream_index)),
                ],
            )
            .await?
            .as_ref()
            .map(map_subtitle_artifact_row)
            .transpose()
        })
    }

    pub fn delete_subtitle_artifact(
        &self,
        media_source_id: MediaSourceId,
        stream_index: u32,
    ) -> Result<Option<SubtitleArtifactRecord>> {
        self.run_in_transaction("delete_subtitle_artifact", move |tx| {
            Box::pin(async move {
                let record = load_subtitle_record_tx(tx, media_source_id, stream_index).await?;
                if record.is_some() {
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "DELETE FROM subtitle_artifacts
                          WHERE media_source_id = {}
                            AND stream_index = {}",
                        &[
                            SqlArg::Text(media_source_id.to_string()),
                            SqlArg::I64(i64::from(stream_index)),
                        ],
                    )
                    .await?;
                }
                Ok(record)
            })
        })
    }

    pub fn list_pending_subtitle_records(&self, limit: u32) -> Result<Vec<SubtitleArtifactRecord>> {
        let store = self.clone();
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                store.datastore.read_exec(),
                SUBTITLE_ARTIFACT_SELECT_PENDING,
                &[SqlArg::I64(i64::from(limit))],
            )
            .await?;
            rows.iter().map(map_subtitle_artifact_row).collect()
        })
    }

    pub fn mark_subtitle_ready(
        &self,
        media_source_id: MediaSourceId,
        stream_index: u32,
        artifact_path: &str,
    ) -> Result<()> {
        let artifact_path = artifact_path.to_string();
        self.run_in_transaction("mark_subtitle_ready", move |tx| {
            let artifact_path = artifact_path.clone();
            Box::pin(async move {
                SqlRuntime::execute(
                    SqlExec::Tx(tx),
                    "UPDATE subtitle_artifacts
                        SET status = 'ready',
                            artifact_path = {},
                            failure_summary = NULL,
                            failed_at_ms = NULL,
                            updated_at_ms = {}
                      WHERE media_source_id = {}
                        AND stream_index = {}",
                    &[
                        SqlArg::Text(artifact_path),
                        i64_arg(
                            volt_model::common::time::TimestampMs::now().0,
                            "updated_at_ms",
                        )?,
                        SqlArg::Text(media_source_id.to_string()),
                        SqlArg::I64(i64::from(stream_index)),
                    ],
                )
                .await?;
                Ok(())
            })
        })
    }

    pub fn mark_subtitle_failed(
        &self,
        media_source_id: MediaSourceId,
        stream_index: u32,
        failure_summary: &str,
    ) -> Result<()> {
        let failure_summary = failure_summary.to_string();
        self.run_in_transaction("mark_subtitle_failed", move |tx| {
            let failure_summary = failure_summary.clone();
            Box::pin(async move {
                let now_ms = i64_arg(
                    volt_model::common::time::TimestampMs::now().0,
                    "failed_at_ms",
                )?;
                SqlRuntime::execute(
                    SqlExec::Tx(tx),
                    "UPDATE subtitle_artifacts
                        SET status = 'failed',
                            failure_summary = {},
                            failed_at_ms = {},
                            updated_at_ms = {}
                      WHERE media_source_id = {}
                        AND stream_index = {}",
                    &[
                        SqlArg::Text(failure_summary),
                        now_ms.clone(),
                        now_ms,
                        SqlArg::Text(media_source_id.to_string()),
                        SqlArg::I64(i64::from(stream_index)),
                    ],
                )
                .await?;
                Ok(())
            })
        })
    }

    pub fn sync_seek_artifact_candidates(&self, limit: u32) -> Result<()> {
        let candidates = self.list_seek_candidates(limit)?;
        if candidates.is_empty() {
            return Ok(());
        }

        self.run_in_transaction("sync_seek_artifact_candidates", move |tx| {
            let candidates = candidates.clone();
            Box::pin(async move {
                let now_ms = volt_model::common::time::TimestampMs::now().0;
                for candidate in candidates {
                    let existing = load_seek_record_tx(tx, candidate.media_source_id).await?;
                    let (
                        status,
                        failure_summary,
                        failed_at_ms,
                        seek_points_json,
                        first_keyframe_ms,
                        last_keyframe_ms,
                        max_keyframe_gap_ms,
                    ) = resolve_seek_artifact_state(existing.as_ref(), &candidate, now_ms)?;
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "INSERT INTO seek_artifacts (
                            media_source_id,
                            source_revision,
                            container,
                            status,
                            seek_points_ms_json,
                            first_keyframe_ms,
                            last_keyframe_ms,
                            max_keyframe_gap_ms,
                            failure_summary,
                            updated_at_ms,
                            failed_at_ms
                        )
                        VALUES ({}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {})
                        ON CONFLICT(media_source_id) DO UPDATE SET
                            source_revision = excluded.source_revision,
                            container = excluded.container,
                            status = excluded.status,
                            seek_points_ms_json = excluded.seek_points_ms_json,
                            first_keyframe_ms = excluded.first_keyframe_ms,
                            last_keyframe_ms = excluded.last_keyframe_ms,
                            max_keyframe_gap_ms = excluded.max_keyframe_gap_ms,
                            failure_summary = excluded.failure_summary,
                            updated_at_ms = excluded.updated_at_ms,
                            failed_at_ms = excluded.failed_at_ms",
                        &[
                            SqlArg::Text(candidate.media_source_id.to_string()),
                            SqlArg::Text(candidate.source_revision),
                            SqlArg::OptText(candidate.container),
                            SqlArg::Text(status.as_str().to_string()),
                            SqlArg::OptText(seek_points_json),
                            opt_i64_arg(first_keyframe_ms, "first_keyframe_ms")?,
                            opt_i64_arg(last_keyframe_ms, "last_keyframe_ms")?,
                            opt_i64_arg(max_keyframe_gap_ms, "max_keyframe_gap_ms")?,
                            SqlArg::OptText(failure_summary),
                            i64_arg(now_ms, "now_ms")?,
                            opt_i64_arg(failed_at_ms, "failed_at_ms")?,
                        ],
                    )
                    .await?;
                }
                Ok(())
            })
        })
    }

    pub fn load_seek_record(
        &self,
        media_source_id: MediaSourceId,
    ) -> Result<Option<SeekArtifactRecord>> {
        let store = self.clone();
        wait_for_sql(async move {
            SqlRuntime::fetch_optional(
                store.datastore.read_exec(),
                SEEK_ARTIFACT_SELECT_ONE,
                &[SqlArg::Text(media_source_id.to_string())],
            )
            .await?
            .as_ref()
            .map(map_seek_artifact_row)
            .transpose()
        })
    }

    pub fn list_pending_seek_records(&self, limit: u32) -> Result<Vec<SeekArtifactRecord>> {
        let store = self.clone();
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                store.datastore.read_exec(),
                SEEK_ARTIFACT_SELECT_PENDING,
                &[SqlArg::I64(i64::from(limit))],
            )
            .await?;
            rows.iter().map(map_seek_artifact_row).collect()
        })
    }

    pub fn mark_seek_ready(
        &self,
        media_source_id: MediaSourceId,
        output: &crate::media_runtime::seek::SeekArtifactOutput,
    ) -> Result<()> {
        let output = output.clone();
        self.run_in_transaction("mark_seek_ready", move |tx| {
            let output = output.clone();
            Box::pin(async move {
                let now_ms = i64_arg(
                    volt_model::common::time::TimestampMs::now().0,
                    "updated_at_ms",
                )?;
                SqlRuntime::execute(
                    SqlExec::Tx(tx),
                    "UPDATE seek_artifacts
                        SET status = 'ready',
                            seek_points_ms_json = {},
                            first_keyframe_ms = {},
                            last_keyframe_ms = {},
                            max_keyframe_gap_ms = {},
                            failure_summary = NULL,
                            failed_at_ms = NULL,
                            updated_at_ms = {}
                      WHERE media_source_id = {}",
                    &[
                        SqlArg::Text(serde_json::to_string(&output.seek_points_ms)?),
                        opt_i64_arg(output.first_keyframe_ms, "first_keyframe_ms")?,
                        opt_i64_arg(output.last_keyframe_ms, "last_keyframe_ms")?,
                        opt_i64_arg(output.max_keyframe_gap_ms, "max_keyframe_gap_ms")?,
                        now_ms,
                        SqlArg::Text(media_source_id.to_string()),
                    ],
                )
                .await?;
                Ok(())
            })
        })
    }

    pub fn mark_seek_failed(
        &self,
        media_source_id: MediaSourceId,
        failure_summary: &str,
    ) -> Result<()> {
        let failure_summary = failure_summary.to_string();
        self.run_in_transaction("mark_seek_failed", move |tx| {
            let failure_summary = failure_summary.clone();
            Box::pin(async move {
                let now_ms = i64_arg(
                    volt_model::common::time::TimestampMs::now().0,
                    "failed_at_ms",
                )?;
                SqlRuntime::execute(
                    SqlExec::Tx(tx),
                    "UPDATE seek_artifacts
                        SET status = 'failed',
                            failure_summary = {},
                            failed_at_ms = {},
                            updated_at_ms = {}
                      WHERE media_source_id = {}",
                    &[
                        SqlArg::Text(failure_summary),
                        now_ms.clone(),
                        now_ms,
                        SqlArg::Text(media_source_id.to_string()),
                    ],
                )
                .await?;
                Ok(())
            })
        })
    }

    pub(crate) fn sync_trickplay_artifact_candidates(
        &self,
        candidates: Vec<TrickplayArtifactCandidate>,
    ) -> Result<()> {
        if candidates.is_empty() {
            return Ok(());
        }

        self.run_in_transaction("sync_trickplay_artifact_candidates", move |tx| {
            let candidates = candidates.clone();
            Box::pin(async move {
                let now_ms = volt_model::common::time::TimestampMs::now().0;
                for candidate in candidates {
                    let existing =
                        load_trickplay_record_tx(tx, candidate.media_source_id, candidate.width)
                            .await?;
                    let (status, failure_summary, failed_at_ms, tile_count) =
                        resolve_trickplay_artifact_state(existing.as_ref(), &candidate);
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "INSERT INTO trickplay_artifacts (
                            media_source_id,
                            width,
                            source_revision,
                            status,
                            height,
                            tile_width,
                            tile_height,
                            interval_ms,
                            thumbnail_count,
                            tile_count,
                            output_dir,
                            failure_summary,
                            updated_at_ms,
                            failed_at_ms
                        )
                        VALUES ({}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {})
                        ON CONFLICT(media_source_id, width) DO UPDATE SET
                            source_revision = excluded.source_revision,
                            status = excluded.status,
                            height = excluded.height,
                            tile_width = excluded.tile_width,
                            tile_height = excluded.tile_height,
                            interval_ms = excluded.interval_ms,
                            thumbnail_count = excluded.thumbnail_count,
                            tile_count = excluded.tile_count,
                            output_dir = excluded.output_dir,
                            failure_summary = excluded.failure_summary,
                            updated_at_ms = excluded.updated_at_ms,
                            failed_at_ms = excluded.failed_at_ms",
                        &[
                            SqlArg::Text(candidate.media_source_id.to_string()),
                            i64_arg(u64::from(candidate.width), "width")?,
                            SqlArg::Text(candidate.source_revision),
                            SqlArg::Text(status.as_str().to_string()),
                            i64_arg(u64::from(candidate.height), "height")?,
                            i64_arg(u64::from(candidate.tile_width), "tile_width")?,
                            i64_arg(u64::from(candidate.tile_height), "tile_height")?,
                            i64_arg(candidate.interval_ms, "interval_ms")?,
                            i64_arg(u64::from(candidate.thumbnail_count), "thumbnail_count")?,
                            i64_arg(u64::from(tile_count), "tile_count")?,
                            SqlArg::Text(candidate.output_dir),
                            SqlArg::OptText(failure_summary),
                            i64_arg(now_ms, "now_ms")?,
                            opt_i64_arg(failed_at_ms, "failed_at_ms")?,
                        ],
                    )
                    .await?;
                }
                Ok(())
            })
        })
    }

    pub(crate) fn load_trickplay_record(
        &self,
        media_source_id: MediaSourceId,
        width: u32,
    ) -> Result<Option<TrickplayArtifactRecord>> {
        let store = self.clone();
        wait_for_sql(async move {
            SqlRuntime::fetch_optional(
                store.datastore.read_exec(),
                TRICKPLAY_ARTIFACT_SELECT_ONE,
                &[
                    SqlArg::Text(media_source_id.to_string()),
                    i64_arg(u64::from(width), "width")?,
                ],
            )
            .await?
            .as_ref()
            .map(map_trickplay_artifact_row)
            .transpose()
        })
    }

    pub(crate) fn list_pending_trickplay_records(
        &self,
        limit: u32,
    ) -> Result<Vec<TrickplayArtifactRecord>> {
        let store = self.clone();
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                store.datastore.read_exec(),
                TRICKPLAY_ARTIFACT_SELECT_PENDING,
                &[SqlArg::I64(i64::from(limit))],
            )
            .await?;
            rows.iter().map(map_trickplay_artifact_row).collect()
        })
    }

    pub(crate) fn mark_trickplay_ready(
        &self,
        media_source_id: MediaSourceId,
        width: u32,
        tile_count: u32,
    ) -> Result<()> {
        self.run_in_transaction("mark_trickplay_ready", move |tx| {
            Box::pin(async move {
                let now_ms = i64_arg(
                    volt_model::common::time::TimestampMs::now().0,
                    "updated_at_ms",
                )?;
                SqlRuntime::execute(
                    SqlExec::Tx(tx),
                    "UPDATE trickplay_artifacts
                        SET status = 'ready',
                            tile_count = {},
                            failure_summary = NULL,
                            failed_at_ms = NULL,
                            updated_at_ms = {}
                      WHERE media_source_id = {}
                        AND width = {}",
                    &[
                        i64_arg(u64::from(tile_count), "tile_count")?,
                        now_ms,
                        SqlArg::Text(media_source_id.to_string()),
                        i64_arg(u64::from(width), "width")?,
                    ],
                )
                .await?;
                Ok(())
            })
        })
    }

    pub(crate) fn mark_trickplay_failed(
        &self,
        media_source_id: MediaSourceId,
        width: u32,
        failure_summary: &str,
    ) -> Result<()> {
        let failure_summary = failure_summary.to_string();
        self.run_in_transaction("mark_trickplay_failed", move |tx| {
            let failure_summary = failure_summary.clone();
            Box::pin(async move {
                let now_ms = i64_arg(
                    volt_model::common::time::TimestampMs::now().0,
                    "failed_at_ms",
                )?;
                SqlRuntime::execute(
                    SqlExec::Tx(tx),
                    "UPDATE trickplay_artifacts
                        SET status = 'failed',
                            failure_summary = {},
                            failed_at_ms = {},
                            updated_at_ms = {}
                      WHERE media_source_id = {}
                        AND width = {}",
                    &[
                        SqlArg::Text(failure_summary),
                        now_ms.clone(),
                        now_ms,
                        SqlArg::Text(media_source_id.to_string()),
                        i64_arg(u64::from(width), "width")?,
                    ],
                )
                .await?;
                Ok(())
            })
        })
    }

    pub fn seek_artifact_counts(&self, root_id: Option<LibraryId>) -> Result<SeekArtifactCounts> {
        let store = self.clone();
        wait_for_sql(async move {
            let (sql, args) = if let Some(root_id) = root_id {
                (
                    "SELECT status, COUNT(*) AS total_count
                       FROM seek_artifacts a
                       JOIN media_sources s ON s.media_source_id = a.media_source_id
                      WHERE s.library_root_id = {}
                      GROUP BY status",
                    vec![SqlArg::Text(root_id.to_string())],
                )
            } else {
                (
                    "SELECT status, COUNT(*) AS total_count
                       FROM seek_artifacts a
                       JOIN media_sources s ON s.media_source_id = a.media_source_id
                      GROUP BY status",
                    Vec::new(),
                )
            };
            read_seek_counts(store.datastore.read_exec(), sql, &args).await
        })
    }

    pub fn source_has_subtitle_artifacts(&self, media_source_id: MediaSourceId) -> Result<bool> {
        let store = self.clone();
        wait_for_sql(async move {
            let count = SqlRuntime::fetch_optional(
                store.datastore.read_exec(),
                "SELECT COUNT(*) AS total_count
                   FROM subtitle_artifacts
                  WHERE media_source_id = {}",
                &[SqlArg::Text(media_source_id.to_string())],
            )
            .await?
            .map(|row| row.i64("total_count"))
            .transpose()?
            .unwrap_or_default();
            Ok(count > 0)
        })
    }

    pub fn active_subtitle_source_ids(&self) -> Result<BTreeSet<String>> {
        let store = self.clone();
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                store.datastore.read_exec(),
                "SELECT DISTINCT media_source_id FROM subtitle_artifacts",
                &[],
            )
            .await?;
            rows.iter().map(|row| row.text("media_source_id")).collect()
        })
    }

    fn list_seek_candidates(&self, limit: u32) -> Result<Vec<SeekArtifactCandidate>> {
        let store = self.clone();
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                store.datastore.read_exec(),
                "SELECT
                    media_source_id,
                    source_signature_scheme,
                    source_signature_value,
                    container
                   FROM media_sources
                  WHERE availability_status = 'available'
                    AND probe_status = 'ready'
                    AND video_codec IS NOT NULL
                    AND (
                        lower(coalesce(container, '')) = 'mkv'
                        OR lower(coalesce(container, '')) = 'mp4'
                        OR lower(coalesce(container, '')) LIKE '%matroska%'
                        OR lower(coalesce(container, '')) LIKE '%mp4%'
                    )
                  ORDER BY updated_at_ms ASC, media_source_id ASC
                  LIMIT {}",
                &[SqlArg::I64(i64::from(limit))],
            )
            .await?;
            rows.iter()
                .map(|row| {
                    Ok(SeekArtifactCandidate {
                        media_source_id: row.text("media_source_id")?.parse()?,
                        source_revision: format!(
                            "{}:{}",
                            row.text("source_signature_scheme")?,
                            row.text("source_signature_value")?,
                        ),
                        container: row.opt_text("container")?,
                    })
                })
                .collect()
        })
    }

    pub(crate) fn list_trickplay_media_source_candidates(
        &self,
        limit: u32,
    ) -> Result<Vec<TrickplayMediaSourceCandidate>> {
        let store = self.clone();
        wait_for_sql(async move {
            let rows = SqlRuntime::fetch_all(
                store.datastore.read_exec(),
                "SELECT
                    media_source_id,
                    source_signature_scheme,
                    source_signature_value,
                    duration_ms,
                    width,
                    height
                   FROM media_sources
                  WHERE availability_status = 'available'
                    AND probe_status = 'ready'
                    AND video_codec IS NOT NULL
                    AND duration_ms IS NOT NULL
                    AND width IS NOT NULL
                    AND height IS NOT NULL
                  ORDER BY updated_at_ms ASC, media_source_id ASC
                  LIMIT {}",
                &[SqlArg::I64(i64::from(limit))],
            )
            .await?;
            rows.iter()
                .map(|row| {
                    Ok(TrickplayMediaSourceCandidate {
                        media_source_id: row.text("media_source_id")?.parse()?,
                        source_revision: format!(
                            "{}:{}",
                            row.text("source_signature_scheme")?,
                            row.text("source_signature_value")?,
                        ),
                        duration_ms: u64_from_i64(row.i64("duration_ms")?, "duration_ms")?,
                        source_width: u32_from_i64(row.i64("width")?, "width")?,
                        source_height: u32_from_i64(row.i64("height")?, "height")?,
                    })
                })
                .collect()
        })
    }

    pub fn lookup_media_source_path(&self, media_source_id: MediaSourceId) -> Result<String> {
        let store = self.clone();
        wait_for_sql(async move {
            SqlRuntime::fetch_optional(
                store.datastore.read_exec(),
                "SELECT absolute_path
                   FROM media_sources
                  WHERE media_source_id = {}
                  LIMIT 1",
                &[SqlArg::Text(media_source_id.to_string())],
            )
            .await?
            .map(|row| row.text("absolute_path"))
            .transpose()?
            .ok_or_else(|| anyhow!("media source not found"))
        })
    }

    pub(crate) fn lookup_trickplay_source_input(
        &self,
        media_source_id: MediaSourceId,
    ) -> Result<TrickplaySourceInput> {
        let store = self.clone();
        wait_for_sql(async move {
            SqlRuntime::fetch_optional(
                store.datastore.read_exec(),
                "SELECT absolute_path, video_codec, video_bit_depth
                   FROM media_sources
                  WHERE media_source_id = {}
                  LIMIT 1",
                &[SqlArg::Text(media_source_id.to_string())],
            )
            .await?
            .map(|row| {
                Ok::<_, anyhow::Error>(TrickplaySourceInput {
                    source_path: row.text("absolute_path")?,
                    video_codec: row.opt_text("video_codec")?,
                    video_bit_depth: row
                        .opt_i64("video_bit_depth")?
                        .map(|value| u32::try_from(value).context("video_bit_depth out of range"))
                        .transpose()?,
                })
            })
            .transpose()?
            .ok_or_else(|| anyhow!("media source not found"))
        })
    }
}

const SUBTITLE_ARTIFACT_SELECT_BY_SOURCE: &str = "
    SELECT
        media_source_id,
        stream_index,
        source_revision,
        subtitle_source_path,
        codec,
        language,
        title,
        is_default,
        is_forced,
        is_sdh,
        delivery_kind,
        status,
        format,
        artifact_path,
        failure_summary,
        updated_at_ms,
        failed_at_ms
      FROM subtitle_artifacts
     WHERE media_source_id = {}
     ORDER BY stream_index ASC";

const SUBTITLE_ARTIFACT_SELECT_ONE: &str = "
    SELECT
        media_source_id,
        stream_index,
        source_revision,
        subtitle_source_path,
        codec,
        language,
        title,
        is_default,
        is_forced,
        is_sdh,
        delivery_kind,
        status,
        format,
        artifact_path,
        failure_summary,
        updated_at_ms,
        failed_at_ms
      FROM subtitle_artifacts
     WHERE media_source_id = {}
       AND stream_index = {}
     LIMIT 1";

const SUBTITLE_ARTIFACT_SELECT_PENDING: &str = "
    SELECT
        media_source_id,
        stream_index,
        source_revision,
        subtitle_source_path,
        codec,
        language,
        title,
        is_default,
        is_forced,
        is_sdh,
        delivery_kind,
        status,
        format,
        artifact_path,
        failure_summary,
        updated_at_ms,
        failed_at_ms
      FROM subtitle_artifacts
     WHERE status = 'pending'
     ORDER BY updated_at_ms ASC, media_source_id ASC, stream_index ASC
     LIMIT {}";

const SEEK_ARTIFACT_SELECT_ONE: &str = "
    SELECT
        media_source_id,
        source_revision,
        container,
        status,
        seek_points_ms_json,
        first_keyframe_ms,
        last_keyframe_ms,
        max_keyframe_gap_ms,
        failure_summary,
        updated_at_ms,
        failed_at_ms
      FROM seek_artifacts
     WHERE media_source_id = {}
     LIMIT 1";

const SEEK_ARTIFACT_SELECT_PENDING: &str = "
    SELECT
        media_source_id,
        source_revision,
        container,
        status,
        seek_points_ms_json,
        first_keyframe_ms,
        last_keyframe_ms,
        max_keyframe_gap_ms,
        failure_summary,
        updated_at_ms,
        failed_at_ms
      FROM seek_artifacts
     WHERE status = 'pending'
     ORDER BY updated_at_ms ASC, media_source_id ASC
     LIMIT {}";

const TRICKPLAY_ARTIFACT_SELECT_ONE: &str = "
    SELECT
        media_source_id,
        width,
        source_revision,
        status,
        height,
        tile_width,
        tile_height,
        interval_ms,
        thumbnail_count,
        tile_count,
        output_dir,
        failure_summary,
        updated_at_ms,
        failed_at_ms
      FROM trickplay_artifacts
     WHERE media_source_id = {}
       AND width = {}
     LIMIT 1";

const TRICKPLAY_ARTIFACT_SELECT_PENDING: &str = "
    SELECT
        media_source_id,
        width,
        source_revision,
        status,
        height,
        tile_width,
        tile_height,
        interval_ms,
        thumbnail_count,
        tile_count,
        output_dir,
        failure_summary,
        updated_at_ms,
        failed_at_ms
      FROM trickplay_artifacts
     WHERE status = 'pending'
     ORDER BY updated_at_ms ASC, media_source_id ASC, width ASC
     LIMIT {}";

async fn load_subtitle_records_for_source_tx(
    tx: &mut SqlTx<'_>,
    media_source_id: MediaSourceId,
) -> Result<Vec<SubtitleArtifactRecord>> {
    let rows = SqlRuntime::fetch_all(
        SqlExec::Tx(tx),
        SUBTITLE_ARTIFACT_SELECT_BY_SOURCE,
        &[SqlArg::Text(media_source_id.to_string())],
    )
    .await?;
    rows.iter().map(map_subtitle_artifact_row).collect()
}

async fn load_subtitle_record_tx(
    tx: &mut SqlTx<'_>,
    media_source_id: MediaSourceId,
    stream_index: u32,
) -> Result<Option<SubtitleArtifactRecord>> {
    SqlRuntime::fetch_optional(
        SqlExec::Tx(tx),
        SUBTITLE_ARTIFACT_SELECT_ONE,
        &[
            SqlArg::Text(media_source_id.to_string()),
            SqlArg::I64(i64::from(stream_index)),
        ],
    )
    .await?
    .as_ref()
    .map(map_subtitle_artifact_row)
    .transpose()
}

async fn load_seek_record_tx(
    tx: &mut SqlTx<'_>,
    media_source_id: MediaSourceId,
) -> Result<Option<SeekArtifactRecord>> {
    SqlRuntime::fetch_optional(
        SqlExec::Tx(tx),
        SEEK_ARTIFACT_SELECT_ONE,
        &[SqlArg::Text(media_source_id.to_string())],
    )
    .await?
    .as_ref()
    .map(map_seek_artifact_row)
    .transpose()
}

async fn load_trickplay_record_tx(
    tx: &mut SqlTx<'_>,
    media_source_id: MediaSourceId,
    width: u32,
) -> Result<Option<TrickplayArtifactRecord>> {
    SqlRuntime::fetch_optional(
        SqlExec::Tx(tx),
        TRICKPLAY_ARTIFACT_SELECT_ONE,
        &[
            SqlArg::Text(media_source_id.to_string()),
            i64_arg(u64::from(width), "width")?,
        ],
    )
    .await?
    .as_ref()
    .map(map_trickplay_artifact_row)
    .transpose()
}

async fn read_seek_counts(
    exec: SqlExec<'_, '_>,
    sql: &str,
    args: &[SqlArg],
) -> Result<SeekArtifactCounts> {
    let mut counts = SeekArtifactCounts {
        ready: 0,
        pending: 0,
        failed: 0,
    };
    let rows = SqlRuntime::fetch_all(exec, sql, args).await?;
    for row in rows {
        let count = u32_from_i64(row.i64("total_count")?, "total_count")?;
        match SeekArtifactStatus::parse(&row.text("status")?) {
            Some(SeekArtifactStatus::Ready) => counts.ready = count,
            Some(SeekArtifactStatus::Pending) => counts.pending = count,
            Some(SeekArtifactStatus::Failed) => counts.failed = count,
            Some(SeekArtifactStatus::Unavailable) | None => {}
        }
    }
    Ok(counts)
}

fn resolved_artifact_state(
    existing: Option<&SubtitleArtifactRecord>,
    candidate: &SubtitleArtifactCandidate,
) -> (
    SubtitleArtifactStatus,
    Option<String>,
    Option<String>,
    Option<u64>,
) {
    if matches!(
        candidate.delivery_kind,
        SubtitleDeliveryKind::EmbeddedImage | SubtitleDeliveryKind::ExternalImage
    ) {
        return (SubtitleArtifactStatus::Ready, None, None, None);
    }

    let same_revision =
        existing.is_some_and(|record| record.source_revision == candidate.source_revision);
    if let Some(existing) = existing.filter(|_| same_revision) {
        if existing.status == SubtitleArtifactStatus::Ready
            && existing
                .artifact_path
                .as_ref()
                .is_some_and(|path| Path::new(path).exists())
        {
            return (
                SubtitleArtifactStatus::Ready,
                existing.artifact_path.clone(),
                None,
                None,
            );
        }
        if existing.status == SubtitleArtifactStatus::Failed {
            return (
                SubtitleArtifactStatus::Failed,
                existing.artifact_path.clone(),
                existing.failure_summary.clone(),
                existing.failed_at_ms,
            );
        }
    }
    (SubtitleArtifactStatus::Pending, None, None, None)
}

fn resolve_seek_artifact_state(
    existing: Option<&SeekArtifactRecord>,
    candidate: &SeekArtifactCandidate,
    _now_ms: u64,
) -> Result<(
    SeekArtifactStatus,
    Option<String>,
    Option<u64>,
    Option<String>,
    Option<u64>,
    Option<u64>,
    Option<u64>,
)> {
    let same_revision =
        existing.is_some_and(|record| record.source_revision == candidate.source_revision);
    if let Some(existing) = existing.filter(|_| same_revision) {
        match existing.status {
            SeekArtifactStatus::Ready => {
                return Ok((
                    SeekArtifactStatus::Ready,
                    None,
                    None,
                    Some(serde_json::to_string(&existing.seek_points_ms)?),
                    existing.first_keyframe_ms,
                    existing.last_keyframe_ms,
                    existing.max_keyframe_gap_ms,
                ));
            }
            SeekArtifactStatus::Failed => {
                return Ok((
                    SeekArtifactStatus::Failed,
                    existing.failure_summary.clone(),
                    existing.failed_at_ms,
                    Some(serde_json::to_string(&existing.seek_points_ms)?),
                    existing.first_keyframe_ms,
                    existing.last_keyframe_ms,
                    existing.max_keyframe_gap_ms,
                ));
            }
            SeekArtifactStatus::Pending | SeekArtifactStatus::Unavailable => {}
        }
    }

    if !container_supports_seek_artifacts(candidate.container.as_deref()) {
        return Ok((
            SeekArtifactStatus::Unavailable,
            None,
            None,
            None,
            None,
            None,
            None,
        ));
    }

    Ok((
        SeekArtifactStatus::Pending,
        None,
        None,
        None,
        None,
        None,
        None,
    ))
}

fn resolve_trickplay_artifact_state(
    existing: Option<&TrickplayArtifactRecord>,
    candidate: &TrickplayArtifactCandidate,
) -> (TrickplayArtifactStatus, Option<String>, Option<u64>, u32) {
    let same_revision =
        existing.is_some_and(|record| record.source_revision == candidate.source_revision);
    if let Some(existing) = existing.filter(|_| same_revision) {
        let same_shape = existing.height == candidate.height
            && existing.tile_width == candidate.tile_width
            && existing.tile_height == candidate.tile_height
            && existing.interval_ms == candidate.interval_ms
            && existing.thumbnail_count == candidate.thumbnail_count
            && existing.output_dir == candidate.output_dir;
        if same_shape && existing.status == TrickplayArtifactStatus::Ready {
            let first_tile = Path::new(&existing.output_dir).join("0.jpg");
            if existing.tile_count > 0 && first_tile.is_file() {
                return (
                    TrickplayArtifactStatus::Ready,
                    None,
                    None,
                    existing.tile_count,
                );
            }
        }
        if same_shape && existing.status == TrickplayArtifactStatus::Failed {
            return (
                TrickplayArtifactStatus::Failed,
                existing.failure_summary.clone(),
                existing.failed_at_ms,
                existing.tile_count,
            );
        }
    }

    (
        TrickplayArtifactStatus::Pending,
        None,
        None,
        candidate.tile_count,
    )
}

fn map_subtitle_artifact_row(row: &SqlRow) -> Result<SubtitleArtifactRecord> {
    Ok(SubtitleArtifactRecord {
        media_source_id: row.text("media_source_id")?.parse()?,
        stream_index: u32_from_i64(row.i64("stream_index")?, "stream_index")?,
        source_revision: row.text("source_revision")?,
        subtitle_source_path: row.text("subtitle_source_path")?,
        codec: row.opt_text("codec")?,
        language: row.opt_text("language")?,
        title: row.opt_text("title")?,
        is_default: row.bool("is_default")?,
        is_forced: row.bool("is_forced")?,
        is_sdh: row.bool("is_sdh")?,
        delivery_kind: parse_delivery_kind(&row.text("delivery_kind")?)?,
        status: SubtitleArtifactStatus::parse(&row.text("status")?)
            .ok_or_else(|| anyhow!("invalid subtitle artifact status"))?,
        format: row.opt_text("format")?,
        artifact_path: row.opt_text("artifact_path")?,
        failure_summary: row.opt_text("failure_summary")?,
        updated_at_ms: u64_from_i64(row.i64("updated_at_ms")?, "updated_at_ms")?,
        failed_at_ms: opt_u64_col(row, "failed_at_ms")?,
    })
}

fn map_seek_artifact_row(row: &SqlRow) -> Result<SeekArtifactRecord> {
    let media_source_id_raw = row.text("media_source_id")?;
    let seek_points_ms = row
        .opt_text("seek_points_ms_json")?
        .as_deref()
        .map(|json| match serde_json::from_str::<Vec<u64>>(json) {
            Ok(points) => points,
            Err(error) => {
                warn!(
                    media_source_id = %media_source_id_raw,
                    %error,
                    "failed to parse seek artifact points; defaulting to an empty seek map"
                );
                Vec::new()
            }
        })
        .unwrap_or_default();
    Ok(SeekArtifactRecord {
        media_source_id: media_source_id_raw.parse()?,
        source_revision: row.text("source_revision")?,
        container: row.opt_text("container")?,
        status: SeekArtifactStatus::parse(&row.text("status")?)
            .ok_or_else(|| anyhow!("invalid seek artifact status"))?,
        seek_points_ms,
        first_keyframe_ms: opt_u64_col(row, "first_keyframe_ms")?,
        last_keyframe_ms: opt_u64_col(row, "last_keyframe_ms")?,
        max_keyframe_gap_ms: opt_u64_col(row, "max_keyframe_gap_ms")?,
        failure_summary: row.opt_text("failure_summary")?,
        updated_at_ms: u64_from_i64(row.i64("updated_at_ms")?, "updated_at_ms")?,
        failed_at_ms: opt_u64_col(row, "failed_at_ms")?,
    })
}

fn map_trickplay_artifact_row(row: &SqlRow) -> Result<TrickplayArtifactRecord> {
    Ok(TrickplayArtifactRecord {
        media_source_id: row.text("media_source_id")?.parse()?,
        width: u32_from_i64(row.i64("width")?, "width")?,
        source_revision: row.text("source_revision")?,
        status: TrickplayArtifactStatus::parse(&row.text("status")?)
            .ok_or_else(|| anyhow!("invalid trickplay artifact status"))?,
        height: u32_from_i64(row.i64("height")?, "height")?,
        tile_width: u32_from_i64(row.i64("tile_width")?, "tile_width")?,
        tile_height: u32_from_i64(row.i64("tile_height")?, "tile_height")?,
        interval_ms: u64_from_i64(row.i64("interval_ms")?, "interval_ms")?,
        thumbnail_count: u32_from_i64(row.i64("thumbnail_count")?, "thumbnail_count")?,
        tile_count: u32_from_i64(row.i64("tile_count")?, "tile_count")?,
        output_dir: row.text("output_dir")?,
        failure_summary: row.opt_text("failure_summary")?,
        updated_at_ms: u64_from_i64(row.i64("updated_at_ms")?, "updated_at_ms")?,
        failed_at_ms: opt_u64_col(row, "failed_at_ms")?,
    })
}

fn parse_delivery_kind(value: &str) -> Result<SubtitleDeliveryKind> {
    match value {
        "embedded_text" => Ok(SubtitleDeliveryKind::EmbeddedText),
        "embedded_image" => Ok(SubtitleDeliveryKind::EmbeddedImage),
        "external_text" => Ok(SubtitleDeliveryKind::ExternalText),
        "external_image" => Ok(SubtitleDeliveryKind::ExternalImage),
        _ => Err(anyhow!("invalid subtitle delivery kind")),
    }
}

pub(crate) fn subtitle_delivery_kind_as_str(value: SubtitleDeliveryKind) -> &'static str {
    match value {
        SubtitleDeliveryKind::EmbeddedText => "embedded_text",
        SubtitleDeliveryKind::EmbeddedImage => "embedded_image",
        SubtitleDeliveryKind::ExternalText => "external_text",
        SubtitleDeliveryKind::ExternalImage => "external_image",
    }
}

fn container_supports_seek_artifacts(container: Option<&str>) -> bool {
    let Some(container) = container.map(str::trim).filter(|value| !value.is_empty()) else {
        return false;
    };
    let normalized = container.to_ascii_lowercase();
    normalized == "mkv"
        || normalized == "mp4"
        || normalized.contains("matroska")
        || normalized.contains("mp4")
}

fn bool_arg(value: bool) -> SqlArg {
    SqlArg::Bool(value)
}

fn i64_arg(value: u64, field: &str) -> Result<SqlArg> {
    Ok(SqlArg::I64(i64_from_u64(value, field)?))
}

fn opt_i64_arg(value: Option<u64>, field: &str) -> Result<SqlArg> {
    Ok(SqlArg::OptI64(
        value.map(|value| i64_from_u64(value, field)).transpose()?,
    ))
}

fn opt_u64_col(row: &SqlRow, column: &str) -> Result<Option<u64>> {
    row.opt_i64(column)?
        .map(|value| u64_from_i64(value, column))
        .transpose()
}

fn i64_from_u64(value: u64, field: &str) -> Result<i64> {
    i64::try_from(value).with_context(|| format!("{field} does not fit in SQL integer"))
}

fn u64_from_i64(value: i64, field: &str) -> Result<u64> {
    u64::try_from(value).with_context(|| format!("{field} is negative"))
}

fn u32_from_i64(value: i64, field: &str) -> Result<u32> {
    u32::try_from(value).with_context(|| format!("{field} is negative or too large"))
}
