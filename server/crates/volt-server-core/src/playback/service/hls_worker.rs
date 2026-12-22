use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, sleep};
use volt_model::identity::ids::{PlaybackSessionId, StreamLeaseId};
use volt_model::media_runtime::TranscodeExecutionPath;
use volt_model::common::time::TimestampMs;
use volt_model::playback::model::PlaybackMethod;

use crate::library::repository::LibraryRepository;
use crate::media_runtime::stream::{
    HlsOutputAudioMode, HlsOutputVideoCodec, HlsSourceVideo, HlsSubtitleTrack, HlsWorkerPlan,
    StreamWorkerCompilation,
};
use crate::playback::store::{PlaybackStore, StreamLeaseRow, WorkerStopReason};
use crate::runtime::process::ManagedProcess;

use super::{INIT_SEGMENT_NAME, PlaybackRuntimeState, PlaybackService, VARIANT_PLAYLIST_NAME};

/// Players report in every few seconds, so one that has been silent this long has most
/// likely gone. Only applied when another viewer needs the slot.
const RECLAIM_WORKER_AFTER: Duration = Duration::from_secs(30);

/// Shown to the viewer as it is.
const SERVER_BUSY: &str =
    "The server is already streaming as many videos as it can. Try again in a minute.";

#[derive(Debug, Clone)]
pub(super) struct ActiveWorkerHandle {
    pub(super) lease_id: StreamLeaseId,
    pub(super) stream_generation: u64,
    pub(super) command_tx: mpsc::UnboundedSender<WorkerCommand>,
    pub(super) startup: Option<watch::Receiver<()>>,
}

#[derive(Debug)]
pub(super) struct PreparedHlsWorker {
    capacity: Arc<()>,
    pub(super) workspace_usage_bytes: u64,
    runtime_handle: Handle,
    playback_session_id: PlaybackSessionId,
    lease_id: StreamLeaseId,
    stream_generation: u64,
    method: PlaybackMethod,
    work_dir: PathBuf,
    compilation: StreamWorkerCompilation,
    transcode_execution_path: Option<TranscodeExecutionPath>,
    command_tx: mpsc::UnboundedSender<WorkerCommand>,
    command_rx: mpsc::UnboundedReceiver<WorkerCommand>,
    startup_started_at: Instant,
}

#[derive(Debug)]
pub(super) enum WorkerCommand {
    Stop(WorkerStopReason),
}

impl PreparedHlsWorker {
    pub(super) fn transcode_execution_path(&self) -> Option<TranscodeExecutionPath> {
        self.transcode_execution_path.clone()
    }
}

impl<R> PlaybackService<R>
where
    R: LibraryRepository + Clone + 'static,
{
    /// Stops the workers of players that have not reported in for `idle_for`. A player that
    /// comes back gets a new worker.
    pub(super) fn stop_idle_workers(&self, idle_for: Duration) -> Result<Vec<PlaybackSessionId>> {
        let now_ms = TimestampMs::now().0;
        let idle_before_ms = now_ms.saturating_sub(idle_for.as_millis() as u64);
        let mut stopped = Vec::new();
        for (session_id, lease_id) in self.store.idle_worker_leases(idle_before_ms)? {
            if !self
                .store
                .release_idle_worker(session_id, &lease_id, idle_before_ms, now_ms)?
            {
                continue;
            }
            stopped.push(session_id);
            let workers = self.state.workers.lock();
            if let Some(worker) = workers
                .get(&session_id)
                .filter(|worker| worker.lease_id == lease_id)
            {
                let _ = worker
                    .command_tx
                    .send(WorkerCommand::Stop(WorkerStopReason::Idle));
            }
        }
        Ok(stopped)
    }

    /// Frees the slots of players that went away without saying so, such as a closed tab,
    /// so that they do not keep the next viewer out.
    fn reclaim_worker_slots(&self) -> Result<()> {
        let stopped = self.stop_idle_workers(RECLAIM_WORKER_AFTER)?;
        if stopped.is_empty() {
            return Ok(());
        }
        self.prune_stale_worker_handles()?;
        let mut slots = self.state.worker_slots.lock();
        for session_id in stopped {
            slots.remove(&session_id);
        }
        Ok(())
    }

    pub(super) fn reserve_worker_slot(&self, session: PlaybackSessionId) -> Result<Arc<()>> {
        let full = {
            let mut slots = self.state.worker_slots.lock();
            slots.retain(|_, slot| slot.strong_count() > 0);
            slots.len() >= self.max_concurrent_workers && !slots.contains_key(&session)
        };
        if full {
            self.reclaim_worker_slots()?;
        }
        let mut slots = self.state.worker_slots.lock();
        slots.retain(|_, slot| slot.strong_count() > 0);
        if let Some(slot) = slots.get(&session).and_then(std::sync::Weak::upgrade) {
            return Ok(slot);
        }
        if slots.len() >= self.max_concurrent_workers {
            self.record_worker_capacity_rejection();
            bail!(SERVER_BUSY);
        }
        let slot = Arc::new(());
        slots.insert(session, Arc::downgrade(&slot));
        Ok(slot)
    }

    pub(super) fn prepare_hls_worker(
        &self,
        playback_session_id: PlaybackSessionId,
        lease: &StreamLeaseRow,
        method: PlaybackMethod,
        source_path: &str,
        start_position_ms: u64,
        source_video: Option<HlsSourceVideo>,
        output_video_codec: HlsOutputVideoCodec,
        target_video_ref_frames: Option<u32>,
        target_video_level: Option<String>,
        target_video_width: Option<u32>,
        target_video_height: Option<u32>,
        target_video_bitrate_bps: Option<u64>,
        output_audio_mode: HlsOutputAudioMode,
        target_audio_bitrate_bps: Option<u64>,
        target_audio_sample_rate_hz: Option<u32>,
        target_audio_channels: Option<u32>,
        tone_map_hdr_to_sdr: bool,
        selected_audio_track_index: Option<u32>,
        selected_subtitle_track: Option<HlsSubtitleTrack>,
    ) -> Result<PreparedHlsWorker> {
        self.prune_stale_worker_handles()?;
        let capacity = self.reserve_worker_slot(playback_session_id)?;
        let workers = self.state.workers.lock();
        if workers.len() >= self.max_concurrent_workers
            && !workers.contains_key(&playback_session_id)
        {
            self.record_worker_capacity_rejection();
            bail!(SERVER_BUSY);
        }
        drop(workers);

        let runtime_handle = Handle::try_current()
            .map_err(|_| anyhow!("stream workers require a running tokio runtime"))?;
        let work_dir = PathBuf::from(
            lease
                .work_directory
                .clone()
                .ok_or_else(|| anyhow!("HLS leases require a work directory"))?,
        );
        fs::create_dir_all(&work_dir)?;
        let workspace_usage_bytes = hls_workspace_usage_bytes(&self.hls_root_dir)?;
        if workspace_usage_bytes >= self.hls_workspace_budget_bytes {
            self.record_worker_capacity_rejection();
            bail!(
                "HLS workspace budget exhausted (usage={} budget={})",
                workspace_usage_bytes,
                self.hls_workspace_budget_bytes
            );
        }
        let plan = HlsWorkerPlan {
            method,
            source_path: PathBuf::from(source_path),
            work_dir: work_dir.clone(),
            start_position_ms,
            source_video,
            output_video_codec,
            target_video_ref_frames,
            target_video_level,
            target_video_width,
            target_video_height,
            target_video_bitrate_bps,
            output_audio_mode,
            target_audio_bitrate_bps,
            target_audio_sample_rate_hz,
            target_audio_channels,
            tone_map_hdr_to_sdr,
            selected_audio_track_index,
            selected_subtitle_track,
            transcode_execution_path: None,
        };
        let compiled_plan = self
            .transcode
            .compile_hls_worker_with_derived_requirements(&plan)?;
        let transcode_execution_path = (method == PlaybackMethod::HlsTranscode)
            .then_some(compiled_plan.execution_path.clone());
        let mut compilation = compiled_plan.compilation;
        if method == PlaybackMethod::HlsRemux
            && self
                .artifacts
                .ready_seek_artifact(lease.media_source_id)?
                .is_some_and(|artifact| artifact.seek_points_ms.contains(&start_position_ms))
        {
            compilation.start_on_keyframe(start_position_ms);
        }
        let (command_tx, command_rx) = mpsc::unbounded_channel();
        Ok(PreparedHlsWorker {
            capacity,
            workspace_usage_bytes,
            runtime_handle,
            playback_session_id,
            lease_id: lease.stream_lease_id.clone(),
            stream_generation: lease.stream_generation,
            method,
            work_dir,
            compilation,
            transcode_execution_path,
            command_tx,
            command_rx,
            startup_started_at: Instant::now(),
        })
    }

    fn prune_stale_worker_handles(&self) -> Result<()> {
        let handles = self.state.workers.lock().clone();
        if handles.is_empty() {
            return Ok(());
        }
        let mut stale = Vec::new();
        for (playback_session_id, handle) in handles {
            let is_current = self.store.session_is_current_worker(
                playback_session_id,
                &handle.lease_id,
                handle.stream_generation,
            )?;
            if !is_current {
                stale.push((playback_session_id, handle));
            }
        }
        if stale.is_empty() {
            return Ok(());
        }
        for (playback_session_id, handle) in stale {
            let removed = {
                let mut workers = self.state.workers.lock();
                let remove_current = workers.get(&playback_session_id).is_some_and(|current| {
                    current.lease_id == handle.lease_id
                        && current.stream_generation == handle.stream_generation
                });
                if remove_current {
                    workers.remove(&playback_session_id)
                } else {
                    None
                }
            };
            if let Some(removed) = removed {
                self.state
                    .live_worker_leases
                    .lock()
                    .remove(&removed.lease_id);
                let _ = removed
                    .command_tx
                    .send(WorkerCommand::Stop(WorkerStopReason::Shutdown));
            }
        }
        Ok(())
    }

    pub(crate) async fn wait_for_hls_startup(&self, lease_id: &StreamLeaseId) {
        let startup = self.state.workers.lock().values()
            .find(|worker| &worker.lease_id == lease_id)
            .and_then(|worker| worker.startup.clone());
        if let Some(mut startup) = startup {
            // The sender drops after the session becomes ready or the worker exits.
            // Bound the response time so slow workers retain the normal retry path.
            let _ = tokio::time::timeout(Duration::from_secs(6), startup.changed()).await;
        }
    }

    pub(super) fn launch_hls_worker(&self, prepared: PreparedHlsWorker) {
        let store = self.store.clone();
        let startup_timeout = self.startup_timeout;
        let workers = Arc::clone(&self.state);
        let operations = self.operations.clone();
        let session_id = prepared.playback_session_id;
        let worker_lease_id = prepared.lease_id.clone();
        let ready_lease_id = prepared.lease_id.clone();
        let worker_generation = prepared.stream_generation;
        let ready_generation = prepared.stream_generation;
        let method = prepared.method;
        let (startup_finished, startup) = watch::channel(());
        let active_handle = ActiveWorkerHandle {
            lease_id: prepared.lease_id.clone(),
            stream_generation: prepared.stream_generation,
            command_tx: prepared.command_tx.clone(),
            startup: Some(startup),
        };
        self.state
            .live_worker_leases
            .lock()
            .insert(prepared.lease_id.clone());
        let previous = self.state.workers.lock().insert(session_id, active_handle);
        let PreparedHlsWorker {
            capacity,
            runtime_handle,
            work_dir,
            compilation,
            mut command_rx,
            startup_started_at,
            ..
        } = prepared;

        runtime_handle.spawn(async move {
            let _capacity = capacity;
            let mut process = match ManagedProcess::spawn(compilation.process) {
                Ok(process) => process,
                Err(error) => {
                    if let Some(operations) = operations.as_ref() {
                        operations.record_stream_worker_failed(method);
                    }
                    let _ = mark_session_failed_if_current(
                        &store,
                        session_id,
                        &worker_lease_id,
                        worker_generation,
                        format!("failed to start ffmpeg worker: {error}"),
                    );
                    cleanup_worker_handle(&workers, session_id, &worker_lease_id, worker_generation);
                    return;
                }
            };

            let startup_deadline = Instant::now() + startup_timeout;
            loop {
                if manifest_ready(&work_dir) {
                    if let Some(operations) = operations.as_ref() {
                        operations.record_stream_worker_started(
                            method,
                            startup_started_at.elapsed().as_secs_f64() * 1000.0,
                        );
                    }
                    let _ = mark_session_ready_if_current(
                        &store,
                        session_id,
                        &ready_lease_id,
                        ready_generation,
                    );
                    break;
                }
                match process.try_wait().await {
                    Ok(Some(status)) => {
                        // A short VOD can publish its final manifest and exit between the
                        // filesystem check and try_wait. Recheck before reporting failure.
                        if status.success() && manifest_ready(&work_dir) {
                            continue;
                        }
                        if let Some(operations) = operations.as_ref() {
                            operations.record_stream_worker_failed(method);
                        }
                        let _ = mark_session_failed_if_current(
                            &store,
                            session_id,
                            &worker_lease_id,
                            worker_generation,
                            format!("ffmpeg exited before stream became ready ({status})"),
                        );
                        cleanup_worker_handle(
                            &workers,
                            session_id,
                            &worker_lease_id,
                            worker_generation,
                        );
                        return;
                    }
                    Ok(None) => {}
                    Err(error) => {
                        if let Some(operations) = operations.as_ref() {
                            operations.record_stream_worker_failed(method);
                        }
                        let _ = mark_session_failed_if_current(
                            &store,
                            session_id,
                            &worker_lease_id,
                            worker_generation,
                            format!("failed while polling ffmpeg worker: {error}"),
                        );
                        cleanup_worker_handle(
                            &workers,
                            session_id,
                            &worker_lease_id,
                            worker_generation,
                        );
                        return;
                    }
                }
                if Instant::now() >= startup_deadline {
                    let _ = process.terminate(Duration::from_secs(2)).await;
                    if let Some(operations) = operations.as_ref() {
                        operations.record_stream_worker_failed(method);
                    }
                    let _ = mark_session_failed_if_current(
                        &store,
                        session_id,
                        &worker_lease_id,
                        worker_generation,
                        "ffmpeg worker did not produce a manifest before the startup deadline",
                    );
                    cleanup_worker_handle(&workers, session_id, &worker_lease_id, worker_generation);
                    return;
                }
                if let Ok(command) = command_rx.try_recv() {
                    let WorkerCommand::Stop(reason) = command;
                    let _ = process.terminate(Duration::from_secs(2)).await;
                    let _ = mark_worker_stopped(&store, session_id, &worker_lease_id, reason);
                    cleanup_worker_handle(&workers, session_id, &worker_lease_id, worker_generation);
                    return;
                }
                sleep(Duration::from_millis(75)).await;
            }

            drop(startup_finished);
            loop {
                tokio::select! {
                    command = command_rx.recv() => {
                        match command {
                            Some(WorkerCommand::Stop(reason)) => {
                                let _ = process.terminate(Duration::from_secs(2)).await;
                                let _ = mark_worker_stopped(&store, session_id, &worker_lease_id, reason);
                                cleanup_worker_handle(&workers, session_id, &worker_lease_id, worker_generation);
                                return;
                            }
                            None => {
                                let _ = process.terminate(Duration::from_secs(2)).await;
                                let _ = mark_worker_stopped(&store, session_id, &worker_lease_id, WorkerStopReason::Shutdown);
                                cleanup_worker_handle(&workers, session_id, &worker_lease_id, worker_generation);
                                return;
                            }
                        }
                    }
                    _ = sleep(Duration::from_secs(1)) => {
                        match process.try_wait().await {
                            Ok(Some(status)) => {
                                if status.success() {
                                    let _ = mark_worker_stopped(
                                        &store,
                                        session_id,
                                        &worker_lease_id,
                                        WorkerStopReason::End,
                                    );
                                } else {
                                    if let Some(operations) = operations.as_ref() {
                                        operations.record_stream_worker_failed(method);
                                    }
                                    let _ = mark_session_failed_if_current(
                                        &store,
                                        session_id,
                                        &worker_lease_id,
                                        worker_generation,
                                        format!("ffmpeg worker exited unexpectedly ({status})"),
                                    );
                                }
                                cleanup_worker_handle(&workers, session_id, &worker_lease_id, worker_generation);
                                return;
                            }
                            Ok(None) => {}
                            Err(error) => {
                                if let Some(operations) = operations.as_ref() {
                                    operations.record_stream_worker_failed(method);
                                }
                                let _ = mark_session_failed_if_current(
                                    &store,
                                    session_id,
                                    &worker_lease_id,
                                    worker_generation,
                                    format!("failed while polling ffmpeg worker: {error}"),
                                );
                                cleanup_worker_handle(&workers, session_id, &worker_lease_id, worker_generation);
                                return;
                            }
                        }
                    }
                }
            }
        });

        if let Some(previous) = previous {
            let _ = previous
                .command_tx
                .send(WorkerCommand::Stop(WorkerStopReason::Replace));
        }
    }
}

fn manifest_ready(work_dir: &Path) -> bool {
    let variant = work_dir.join(VARIANT_PLAYLIST_NAME);
    let init = work_dir.join(INIT_SEGMENT_NAME);
    variant.exists() && init.exists()
}

pub(super) fn cleanup_worker_handle(
    state: &Arc<PlaybackRuntimeState>,
    playback_session_id: PlaybackSessionId,
    lease_id: &StreamLeaseId,
    stream_generation: u64,
) {
    state.live_worker_leases.lock().remove(lease_id);
    let mut workers = state.workers.lock();
    let remove_current = workers.get(&playback_session_id).is_some_and(|worker| {
        &worker.lease_id == lease_id && worker.stream_generation == stream_generation
    });
    if remove_current {
        workers.remove(&playback_session_id);
    }
}

fn mark_session_ready_if_current(
    store: &PlaybackStore,
    playback_session_id: PlaybackSessionId,
    lease_id: &StreamLeaseId,
    stream_generation: u64,
) -> Result<()> {
    let now_ms = volt_model::common::time::TimestampMs::now().0;
    store.mark_session_ready_if_current(playback_session_id, lease_id, stream_generation, now_ms)
}

fn mark_session_failed_if_current(
    store: &PlaybackStore,
    playback_session_id: PlaybackSessionId,
    lease_id: &StreamLeaseId,
    stream_generation: u64,
    failure_summary: impl Into<String>,
) -> Result<()> {
    let now_ms = volt_model::common::time::TimestampMs::now().0;
    store.mark_session_failed_if_current(
        playback_session_id,
        lease_id,
        stream_generation,
        failure_summary.into(),
        now_ms,
    )
}

fn mark_worker_stopped(
    store: &PlaybackStore,
    playback_session_id: PlaybackSessionId,
    lease_id: &StreamLeaseId,
    reason: WorkerStopReason,
) -> Result<()> {
    let now_ms = volt_model::common::time::TimestampMs::now().0;
    store.mark_worker_stopped(playback_session_id, lease_id, reason, now_ms)
}

pub(super) fn work_directory_tree_is_live(path: &Path, live_work_directories: &[PathBuf]) -> bool {
    live_work_directories.iter().any(|work_directory| {
        work_directory == path
            || work_directory.starts_with(path)
            || path.starts_with(work_directory)
    })
}

pub(super) fn hls_workspace_usage_bytes(root: &Path) -> Result<u64> {
    fn walk(path: &Path) -> Result<u64> {
        let mut total = 0_u64;
        if !path.exists() {
            return Ok(0);
        }
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            let entry_path = entry.path();
            let metadata = entry.metadata()?;
            if metadata.is_dir() {
                total = total.saturating_add(walk(&entry_path)?);
            } else if metadata.is_file() {
                total = total.saturating_add(metadata.len());
            }
        }
        Ok(total)
    }

    walk(root)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use tokio::sync::mpsc;
    use volt_model::identity::ids::{PlaybackSessionId, StreamLeaseId};

    use super::{
        ActiveWorkerHandle, WorkerCommand, cleanup_worker_handle, work_directory_tree_is_live,
    };
    use crate::playback::service::PlaybackRuntimeState;

    #[test]
    fn nested_hls_workdir_keeps_parent_session_directory_live() {
        let session_dir = Path::new("./data/playback/hls/session-1");
        let nested_workdir = PathBuf::from("./data/playback/hls/session-1/hls_transcode");

        assert!(work_directory_tree_is_live(session_dir, &[nested_workdir]));
    }

    #[test]
    fn unrelated_hls_workdir_tree_is_not_live() {
        let session_dir = Path::new("./data/playback/hls/session-2");
        let nested_workdir = PathBuf::from("./data/playback/hls/session-1/hls_transcode");

        assert!(!work_directory_tree_is_live(session_dir, &[nested_workdir]));
    }

    #[test]
    fn cleanup_worker_handle_preserves_replacement_worker_until_it_exits() {
        let state = Arc::new(PlaybackRuntimeState::default());
        let session_id = PlaybackSessionId::new();
        let replaced_lease_id = StreamLeaseId::new();
        let current_lease_id = StreamLeaseId::new();
        let (command_tx, _command_rx) = mpsc::unbounded_channel::<WorkerCommand>();

        state
            .live_worker_leases
            .lock()
            .extend([replaced_lease_id.clone(), current_lease_id.clone()]);
        state.workers.lock().insert(
            session_id,
            ActiveWorkerHandle {
                lease_id: current_lease_id.clone(),
                stream_generation: 2,
                command_tx,
                startup: None,
            },
        );

        cleanup_worker_handle(&state, session_id, &replaced_lease_id, 1);

        let live_worker_leases = state.live_worker_leases.lock();
        assert!(!live_worker_leases.contains(&replaced_lease_id));
        assert!(live_worker_leases.contains(&current_lease_id));
        drop(live_worker_leases);

        let active_worker = state
            .workers
            .lock()
            .get(&session_id)
            .cloned()
            .expect("replacement worker should remain active");
        assert_eq!(active_worker.lease_id, current_lease_id);
        assert_eq!(active_worker.stream_generation, 2);
    }
}
