use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use parking_lot::Mutex;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::sync::{Notify, watch};
use tokio::task::JoinHandle;
use tracing::{info, warn};
use volt_model::common::time::TimestampMs;

use super::store::OfflineDownloadStore;
use crate::library::record::MediaSourceRecord;
use crate::library::persistence::StoreLibraryRepository;
use crate::media_runtime::stream::{OfflineSubtitleSource, StreamWorkerCompilation};
use crate::persistence::sql::runtime::StoreDatastore;
use crate::playback::service::{OfflineDownloadPlan, OfflineMethod, PlaybackService};
use crate::runtime::process::ManagedProcessSpec;
use crate::transcode::service::TranscodeService;

/// Left free on the disk after a file is made.
const MIN_FREE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const LOW_SPACE_MESSAGE: &str = "The server is low on disk space, so it can't prepare this video.";
const FAILED_MESSAGE: &str = "The server couldn't prepare this video.";
/// A failure is remembered this long, so that a phone that keeps asking doesn't repeat it.
const FAILURE_TTL: Duration = Duration::from_secs(30 * 60);
/// Writing the index of a very large file to its start reports nothing while it runs.
const STALL_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const SPACE_CHECK_INTERVAL: Duration = Duration::from_secs(30);
const CLEANUP_INTERVAL: Duration = Duration::from_secs(60 * 60);
const MAX_ERROR_OUTPUT: usize = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreparedFile {
    Ready(PathBuf),
    /// `percent` is `None` while other videos are ahead of it.
    Preparing { percent: Option<u8> },
    Failed(String),
}

#[derive(Debug, Clone)]
pub(crate) struct PrepareRequest {
    pub key: String,
    pub source: MediaSourceRecord,
    pub plan: OfflineDownloadPlan,
    pub duration_ms: Option<u64>,
    /// Whether the person may have a video converted when copying its picture fails.
    pub may_convert: bool,
}

#[derive(Debug, Default)]
struct Work {
    waiting: VecDeque<PrepareRequest>,
    current: Option<Current>,
    failures: HashMap<String, (String, Instant)>,
}

#[derive(Debug)]
struct Current {
    key: String,
    percent: u8,
    cancelled: bool,
}

/// Makes one file at a time: a conversion already uses the whole machine.
#[derive(Debug, Clone)]
pub struct OfflineDownloadService {
    pub(crate) store: OfflineDownloadStore,
    directory: PathBuf,
    playback: PlaybackService<StoreLibraryRepository>,
    transcode: TranscodeService,
    work: Arc<Mutex<Work>>,
    wake: Arc<Notify>,
}

impl OfflineDownloadService {
    pub(crate) fn new(
        datastore: StoreDatastore,
        directory: PathBuf,
        playback: PlaybackService<StoreLibraryRepository>,
        transcode: TranscodeService,
    ) -> Self {
        Self {
            store: OfflineDownloadStore::new(datastore),
            directory,
            playback,
            transcode,
            work: Arc::default(),
            wake: Arc::default(),
        }
    }

    fn prepared_path(&self, key: &str) -> PathBuf {
        self.directory.join(format!("{key}.mp4"))
    }

    fn partial_path(&self, key: &str) -> PathBuf {
        self.directory.join(format!("{key}.partial"))
    }

    /// The file if it exists. Otherwise it joins the queue, and the answer says how far it is.
    pub(crate) fn prepared_file(&self, request: PrepareRequest) -> PreparedFile {
        let path = self.prepared_path(&request.key);
        let mut work = self.work.lock();
        if path.is_file() {
            return PreparedFile::Ready(path);
        }
        if let Some(current) = work
            .current
            .as_mut()
            .filter(|current| current.key == request.key)
        {
            // Asking again takes back a cancellation that has not happened yet.
            current.cancelled = false;
            return PreparedFile::Preparing {
                percent: Some(current.percent),
            };
        }
        work.failures.retain(|_, (_, at)| at.elapsed() < FAILURE_TTL);
        if let Some((message, _)) = work.failures.get(&request.key) {
            return PreparedFile::Failed(message.clone());
        }
        if !work.waiting.iter().any(|waiting| waiting.key == request.key) {
            work.waiting.push_back(request);
            self.wake.notify_one();
        }
        PreparedFile::Preparing { percent: None }
    }

    /// Lets a person try again straight away.
    pub(crate) fn forget_failure(&self, key: &str) {
        self.work.lock().failures.remove(key);
    }

    /// Removes a download. Its prepared file goes too, unless someone else still needs it.
    pub(crate) fn release(&self, id: &str, prepared_key: Option<&str>) -> Result<()> {
        self.store.delete(id)?;
        if let Some(key) = prepared_key
            && !self.store.is_prepared_key_used(key)?
        {
            let mut work = self.work.lock();
            work.waiting.retain(|request| request.key != key);
            if let Some(current) = work.current.as_mut().filter(|current| current.key == key) {
                current.cancelled = true;
            }
            // Windows keeps a file that is still being sent. The hourly clean-up gets it.
            if let Err(error) = remove_file(&self.prepared_path(key)) {
                tracing::debug!(%error, "a prepared video could not be removed yet");
            }
        }
        Ok(())
    }

    pub(crate) fn spawn(&self, mut shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        let service = self.clone();
        tokio::spawn(async move {
            service.clean_up(true).await;
            let mut cleanup = tokio::time::interval(CLEANUP_INTERVAL);
            cleanup.tick().await;
            loop {
                let next = service.next_request();
                if let Some(request) = next {
                    tokio::select! {
                        () = service.run(request) => {}
                        // Dropping the work stops ffmpeg with it.
                        _ = shutdown.changed() => return,
                    }
                    continue;
                }
                tokio::select! {
                    () = service.wake.notified() => {}
                    _ = cleanup.tick() => service.clean_up(false).await,
                    _ = shutdown.changed() => return,
                }
            }
        })
    }

    fn next_request(&self) -> Option<PrepareRequest> {
        let mut work = self.work.lock();
        let request = work.waiting.pop_front()?;
        work.current = Some(Current {
            key: request.key.clone(),
            percent: 0,
            cancelled: false,
        });
        Some(request)
    }

    async fn run(&self, request: PrepareRequest) {
        let result = self.prepare(&request).await;
        let partial = self.partial_path(&request.key);
        let mut work = self.work.lock();
        let cancelled = work.current.take().is_some_and(|current| current.cancelled);
        let result = result.and_then(|()| {
            if !cancelled {
                std::fs::rename(&partial, self.prepared_path(&request.key))?;
            }
            Ok(())
        });
        let _ = remove_file(&partial);
        if let Err(error) = result
            && !cancelled
        {
            warn!(path = %request.source.path, error = %format!("{error:#}"), "a video could not be prepared for offline viewing");
            let message = if error.is::<LowSpace>() {
                LOW_SPACE_MESSAGE
            } else {
                FAILED_MESSAGE
            };
            work.failures
                .insert(request.key, (message.to_string(), Instant::now()));
        }
    }

    async fn prepare(&self, request: &PrepareRequest) -> Result<()> {
        self.check_space(request.plan.estimated_bytes).await?;
        let service = self.clone();
        let job = request.clone();
        let attempts = tokio::task::spawn_blocking(move || service.attempts(&job)).await??;
        let mut failure = anyhow!("there is no way to prepare this video");
        for attempt in attempts {
            match self.run_attempt(request, &attempt.process).await {
                Ok(()) => {
                    info!(path = %request.source.path, "a video is ready for offline viewing");
                    return Ok(());
                }
                Err(error) if error.is::<LowSpace>() || self.is_cancelled() => return Err(error),
                Err(error) => {
                    warn!(path = %request.source.path, error = %format!("{error:#}"), "trying another way to prepare a video");
                    failure = error;
                }
            }
        }
        Err(failure)
    }

    /// Every way to make the file, best first: as planned, then without the film's own
    /// subtitles, which are the most common thing ffmpeg can't write, then a new picture.
    fn attempts(&self, request: &PrepareRequest) -> Result<Vec<StreamWorkerCompilation>> {
        std::fs::create_dir_all(&self.directory)?;
        let output = self.partial_path(&request.key);
        let plan = self
            .playback
            .offline_file_plan(&request.source, &request.plan, &output)?;
        let mut attempts = self.transcode.compile_offline_file(&plan)?;
        let mut plain = plan.clone();
        plain
            .subtitles
            .retain(|track| matches!(track.source, OfflineSubtitleSource::File(_)));
        if plain.subtitles.len() < plan.subtitles.len() {
            attempts.extend(self.transcode.compile_offline_file(&plain)?);
        }
        if request.plan.method == OfflineMethod::Remux
            && request.may_convert
            && self.transcode.supports_hls_transcode()
        {
            plain.video.method = volt_model::playback::model::PlaybackMethod::HlsTranscode;
            for track in &mut plain.audio {
                track.copy = false;
                track.channels = track.channels.min(2);
            }
            attempts.extend(self.transcode.compile_offline_file(&plain)?);
        }
        Ok(attempts)
    }

    fn is_cancelled(&self) -> bool {
        self.work
            .lock()
            .current
            .as_ref()
            .is_none_or(|current| current.cancelled)
    }

    fn report_progress(&self, percent: u8) {
        if let Some(current) = self.work.lock().current.as_mut() {
            current.percent = percent;
        }
    }

    async fn check_space(&self, needed_bytes: u64) -> Result<()> {
        let directory = self.directory.clone();
        let free = tokio::task::spawn_blocking(move || {
            std::fs::create_dir_all(&directory)?;
            // The disk list holds full paths, so a relative folder would match none of them.
            let directory = directory.canonicalize()?;
            anyhow::Ok(crate::live_tv::dvr::free_bytes(&directory))
        })
        .await??;
        if free.is_some_and(|free| free < needed_bytes.saturating_add(MIN_FREE_BYTES)) {
            return Err(LowSpace.into());
        }
        Ok(())
    }

    async fn run_attempt(&self, request: &PrepareRequest, spec: &ManagedProcessSpec) -> Result<()> {
        self.report_progress(0);
        let mut child = tokio::process::Command::new(&spec.program)
            .args(&spec.args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("failed to start {}", spec.program.display()))?;
        let stdout = child.stdout.take().context("ffmpeg has no output")?;
        let stderr = child.stderr.take().context("ffmpeg has no error output")?;
        let errors = tokio::spawn(read_error_output(stderr));
        let mut lines = BufReader::new(stdout).lines();
        let mut space_checked = Instant::now();
        loop {
            let line = tokio::time::timeout(STALL_TIMEOUT, lines.next_line())
                .await
                .context("ffmpeg stopped making progress")??;
            let Some(line) = line else { break };
            if self.is_cancelled() {
                bail!("nobody needs this video any more");
            }
            if let Some(percent) = progress_percent(&line, request.duration_ms) {
                self.report_progress(percent);
            }
            if space_checked.elapsed() >= SPACE_CHECK_INTERVAL {
                self.check_space(0).await?;
                space_checked = Instant::now();
            }
        }
        let status = tokio::time::timeout(STALL_TIMEOUT, child.wait())
            .await
            .context("ffmpeg did not stop")??;
        if !status.success() {
            bail!("ffmpeg {status}: {}", errors.await.unwrap_or_default().trim());
        }
        Ok(())
    }

    /// Drops expired downloads and every file nobody can fetch any more.
    async fn clean_up(&self, starting: bool) {
        let service = self.clone();
        let result = tokio::task::spawn_blocking(move || -> Result<()> {
            service.store.delete_expired(TimestampMs::now().0)?;
            let entries = match std::fs::read_dir(&service.directory) {
                Ok(entries) => entries,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(error) => return Err(error.into()),
            };
            for entry in entries {
                let path = entry?.path();
                let Some(key) = path.file_stem().and_then(|name| name.to_str()) else {
                    continue;
                };
                let unused = match path.extension().and_then(|extension| extension.to_str()) {
                    Some("partial") => starting,
                    Some("mp4") => !service.store.is_prepared_key_used(key)?,
                    _ => false,
                };
                if unused {
                    remove_file(&path)?;
                }
            }
            Ok(())
        })
        .await;
        if let Err(error) = result.unwrap_or_else(|error| Err(error.into())) {
            warn!(%error, "old offline downloads could not be removed");
        }
    }
}

#[derive(Debug)]
struct LowSpace;

impl std::fmt::Display for LowSpace {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(LOW_SPACE_MESSAGE)
    }
}

impl std::error::Error for LowSpace {}

fn remove_file(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// The end of what ffmpeg printed. It is read to the end, or ffmpeg would block on it.
async fn read_error_output(mut stderr: tokio::process::ChildStderr) -> String {
    let mut output = Vec::new();
    let mut buffer = [0; 4096];
    while let Ok(read @ 1..) = stderr.read(&mut buffer).await {
        output.extend_from_slice(&buffer[..read]);
        let excess = output.len().saturating_sub(MAX_ERROR_OUTPUT);
        output.drain(..excess);
    }
    String::from_utf8_lossy(&output).into_owned()
}

/// ffmpeg's `out_time_us` is in microseconds. 100 is only reported once the file is ready.
fn progress_percent(line: &str, duration_ms: Option<u64>) -> Option<u8> {
    let duration_ms = duration_ms.filter(|duration| *duration > 0)?;
    let position_us = line.strip_prefix("out_time_us=")?.trim().parse::<u64>().ok()?;
    u8::try_from((position_us / 10 / duration_ms).min(99)).ok()
}

#[cfg(test)]
mod tests {
    use super::progress_percent;

    #[test]
    fn progress_is_a_share_of_the_running_time() {
        assert_eq!(progress_percent("out_time_us=30000000", Some(60_000)), Some(50));
        assert_eq!(progress_percent("out_time_us=61000000", Some(60_000)), Some(99));
        assert_eq!(progress_percent("out_time_us=N/A", Some(60_000)), None);
        assert_eq!(progress_percent("out_time_us=1", None), None);
        assert_eq!(progress_percent("speed=2x", Some(60_000)), None);
    }
}
