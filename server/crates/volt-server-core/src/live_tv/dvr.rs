use super::{Channel, Program, SECTION, Settings, Source, channels, network, stream};
use crate::{app::live_tv::edit_lock, configuration::service::ConfigurationService, server_events::ServerEventsService};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{io::AsyncWriteExt, sync::watch, task::JoinSet};
use volt_model::server_events::{
    RECORDING_COMPLETED_TOPIC, RECORDING_FAILED_TOPIC, RecordingFinished,
};

const JOBS: &str = "volt-live-tv-recordings";
fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DvrSettings {
    pub directory: String,
    pub pre_padding_minutes: i32,
    pub post_padding_minutes: i32,
    pub retention_days: i32,
}
impl DvrSettings {
    pub(crate) fn validated(
        directory: String,
        pre: i32,
        post: i32,
        retention: i32,
    ) -> Result<Self> {
        ensure!(
            (0..=120).contains(&pre) && (0..=120).contains(&post),
            "Padding must be between 0 and 120 minutes"
        );
        ensure!(
            (0..=3650).contains(&retention),
            "Retention must be between 0 and 3650 days"
        );
        let directory = directory.trim();
        if !directory.is_empty() {
            let path = Path::new(directory);
            ensure!(
                path.is_absolute() && path.is_dir(),
                "Choose an existing absolute recording folder on the server"
            );
        }
        Ok(Self {
            directory: directory.into(),
            pre_padding_minutes: pre,
            post_padding_minutes: post,
            retention_days: retention,
        })
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Scheduled,
    Recording,
    Completed,
    Cancelled,
    Failed,
    Interrupted,
}
impl Status {
    fn active(self) -> bool {
        matches!(self, Self::Scheduled | Self::Recording)
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Job {
    id: String,
    owner: String,
    source: String,
    channel_id: String,
    channel_name: String,
    title: String,
    starts_at: i64,
    ends_at: i64,
    capture_start: i64,
    capture_end: i64,
    directory: PathBuf,
    expires_at: Option<i64>,
    status: Status,
    message: Option<String>,
    /// The recording has ended and nobody has been told yet.
    #[serde(default)]
    unreported: bool,
}
impl Job {
    fn end(&mut self, status: Status, message: Option<String>) {
        self.status = status;
        self.message = message;
        self.unreported = true;
    }
    fn public(&self) -> Value {
        json!({"id":self.id,"channelId":self.channel_id,"channelName":self.channel_name,"title":self.title,"startsAt":self.starts_at,"endsAt":self.ends_at,"status":self.status,"message":self.message})
    }
    fn file(&self, ext: &str) -> PathBuf {
        self.directory.join(format!("volt-{}.{}", self.id, ext))
    }
}
fn read(store: &ConfigurationService) -> Result<Vec<Job>> {
    Ok(store
        .override_value(JOBS)?
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or_default())
}
fn save(store: &ConfigurationService, jobs: &[Job]) -> Result<()> {
    store.save_override(JOBS, serde_json::to_value(jobs)?)?;
    Ok(())
}
fn settings(store: &ConfigurationService) -> Result<Settings> {
    Ok(store
        .override_value(SECTION)?
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or_default())
}
/// Where recordings are saved, when Live TV recording is set up.
pub(crate) fn recording_directory(store: &ConfigurationService) -> Result<Option<PathBuf>> {
    let directory = settings(store)?.dvr.directory;
    Ok((!directory.is_empty()).then(|| PathBuf::from(directory)))
}
pub(crate) fn list(store: &ConfigurationService, owner: &str, admin: bool) -> Result<Value> {
    Ok(Value::Array(
        read(store)?
            .iter()
            .filter(|j| admin || j.owner == owner)
            .map(Job::public)
            .collect(),
    ))
}
pub(crate) fn cancel(
    store: &ConfigurationService,
    owner: &str,
    admin: bool,
    id: &str,
) -> Result<Value> {
    let _guard = edit_lock();
    let mut jobs = read(store)?;
    let job = jobs
        .iter_mut()
        .find(|j| j.id == id && (admin || j.owner == owner))
        .context("Recording not found")?;
    ensure!(
        job.status.active() || job.status == Status::Cancelled,
        "This recording has already ended"
    );
    job.status = Status::Cancelled;
    let reply = job.public();
    save(store, &jobs)?;
    Ok(reply)
}
pub(crate) fn schedule(
    store: &ConfigurationService,
    owner: &str,
    channel_id: &str,
    start: i64,
) -> Result<Value> {
    let _guard = edit_lock();
    let config = settings(store)?;
    ensure!(config.enabled, "Live TV is disabled");
    ensure!(
        !config.dvr.directory.is_empty(),
        "Ask your server administrator to set a DVR recording folder."
    );
    for source in &config.sources {
        if source.kind == "kodi" {
            continue;
        }
        let Some(channel) = channels(store, &source.id)?
            .into_iter()
            .find(|c| c.id == channel_id)
        else {
            continue;
        };
        let guide: Vec<Program> = store
            .override_value(&format!("{SECTION}-guide-{}", source.id))?
            .map(serde_json::from_value)
            .transpose()?
            .unwrap_or_default();
        let p = guide
            .iter()
            .find(|p| p.channel_id == channel_id && p.starts_at == start && p.ends_at > now())
            .context("This programme is no longer in the tuner guide")?;
        let mut jobs = read(store)?;
        if let Some(existing) = jobs.iter().find(|j| {
            j.owner == owner
                && j.channel_id == channel_id
                && j.starts_at == start
                && j.status.active()
        }) {
            return Ok(existing.public());
        }
        ensure!(
            jobs.iter()
                .filter(|j| j.owner == owner && j.status.active())
                .count()
                < MAX_ACTIVE_RECORDINGS_PER_USER,
            "You already have {MAX_ACTIVE_RECORDINGS_PER_USER} recordings scheduled. Cancel one first."
        );
        let directory = PathBuf::from(&config.dvr.directory)
            .canonicalize()
            .context("Recording folder unavailable")?;
        ensure!(
            !low_on_space(&directory),
            "The recording folder's drive is almost full"
        );
        let begin = p
            .starts_at
            .saturating_sub(i64::from(config.dvr.pre_padding_minutes) * 60_000);
        let end = p
            .ends_at
            .saturating_add(i64::from(config.dvr.post_padding_minutes) * 60_000);
        let mut edges: Vec<_> = jobs
            .iter()
            .filter(|j| {
                j.source == source.id
                    && j.status.active()
                    && begin < j.capture_end
                    && j.capture_start < end
            })
            .flat_map(|j| {
                [
                    (begin.max(j.capture_start), 1i32),
                    (end.min(j.capture_end), -1),
                ]
            })
            .collect();
        edges.sort_unstable();
        let mut concurrent = 0;
        for (_, delta) in edges {
            concurrent += delta;
            ensure!(
                concurrent < source.tuner_count as i32,
                "All tuner slots are reserved during this programme"
            );
        }
        ensure!(source.tuner_count > 0, "No tuner slots are available");
        let mut bytes = [0u8; 16];
        aws_lc_rs::rand::fill(&mut bytes)
            .map_err(|_| anyhow::anyhow!("Could not generate a recording ID"))?;
        let job = Job {
            id: bytes.iter().map(|b| format!("{b:02x}")).collect(),
            owner: owner.into(),
            source: source.id.clone(),
            channel_id: channel.id,
            channel_name: channel.name,
            title: p.title.clone(),
            starts_at: start,
            ends_at: p.ends_at,
            capture_start: begin,
            capture_end: end,
            directory,
            expires_at: (config.dvr.retention_days > 0)
                .then(|| end.saturating_add(i64::from(config.dvr.retention_days) * 86_400_000)),
            status: Status::Scheduled,
            message: None,
            unreported: false,
        };
        let reply = job.public();
        jobs.push(job);
        save(store, &jobs)?;
        return Ok(reply);
    }
    bail!("Recording requires a mapped programme from a network tuner")
}

async fn capture(
    job: &Job,
    source: Source,
    channel: Channel,
    mut cancel: watch::Receiver<bool>,
) -> Result<()> {
    let (url, addresses) =
        tokio::task::spawn_blocking(move || network::channel_endpoint(&channel.url, &source.url))
            .await??;
    let http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .resolve_to_addrs(url.host_str().context("Tuner address missing")?, &addresses)
        .build()?;
    let mut response = tokio::select! {
        _=cancel.changed()=>bail!("Recording stopped"),
        res=tokio::time::timeout(Duration::from_secs(15),http.get(url).send())=>res.context("Tuner did not respond")?.map_err(|e|e.without_url())?
    };
    ensure!(
        response.status().is_success(),
        "Tuner returned HTTP {}",
        response.status().as_u16()
    );
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|header| header.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    ensure!(
        !content_type.contains("mpegurl")
            && !content_type.starts_with("text/")
            && !content_type.contains("json"),
        "The tuner did not supply a direct MPEG-TS stream"
    );
    let mut output = tokio::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(job.file("part"))
        .await
        .context("Could not create recording file")?;
    let mut probe = Vec::new();
    let mut verified = false;
    let mut written = 0u64;
    let mut next_space_check = SPACE_CHECK_INTERVAL_BYTES;
    let deadline = tokio::time::Instant::now()
        + Duration::from_millis(job.capture_end.saturating_sub(now()).max(0) as u64);
    loop {
        tokio::select! {
            biased;
            _=cancel.changed()=>bail!("Recording stopped"),
            _=tokio::time::sleep_until(deadline)=>break,
            result = tokio::time::timeout(Duration::from_secs(20), response.chunk()) => {
                let bytes = result.context("Tuner stopped sending packets")?
                    .map_err(|e| e.without_url())?
                    .context("Tuner stream ended before the programme finished")?;
                if verified {
                    output.write_all(&bytes).await?;
                    written += bytes.len() as u64;
                    if written >= next_space_check {
                        next_space_check = written + SPACE_CHECK_INTERVAL_BYTES;
                        let directory = job.directory.clone();
                        if tokio::task::spawn_blocking(move || low_on_space(&directory))
                            .await
                            .unwrap_or(false)
                        {
                            bail!("Recording stopped to preserve free disk space");
                        }
                    }
                    continue;
                }
                let count = (377 - probe.len()).min(bytes.len());
                probe.extend_from_slice(&bytes[..count]);
                if probe.len() == 377 {
                    ensure!(probe[0] == 0x47 && probe[188] == 0x47 && probe[376] == 0x47,
                        "The tuner did not supply a direct MPEG-TS stream");
                    output.write_all(&probe).await?;
                    output.write_all(&bytes[count..]).await?;
                    verified = true;
                }
            }
        }
    }
    ensure!(verified, "The tuner did not deliver MPEG-TS packets");
    output.flush().await?;
    // A timer can stop capture in the middle of an HTTP chunk boundary.
    let length = output.metadata().await?.len();
    output.set_len(length - length % 188).await?;
    output.sync_all().await?;
    Ok(())
}

fn finish(store: &ConfigurationService, id: &str, result: Result<()>) -> Result<()> {
    let _guard = edit_lock();
    let mut jobs = read(store)?;
    let Some(job) = jobs.iter_mut().find(|j| j.id == id) else {
        return Ok(());
    };
    if job.status == Status::Recording {
        let result = result.and_then(|()| {
            std::fs::rename(job.file("part"), job.file("ts"))
                .context("Could not finalize recording")
        });
        match result {
            Ok(()) => job.end(Status::Completed, None),
            Err(error) => job.end(Status::Failed, Some(error.to_string())),
        }
    }
    if job.status != Status::Completed {
        remove_if_present(&job.file("part"))?;
    }
    save(store, &jobs)
}
fn remove_if_present(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}
/// Records how each recording ended. A crash in between records it again rather than never.
pub(crate) fn report_finished(store: &ConfigurationService, events: &ServerEventsService) -> Result<()> {
    let _guard = edit_lock();
    let mut jobs = read(store)?;
    let mut reported = false;
    for job in jobs.iter_mut().filter(|job| job.unreported) {
        let topic = if job.status == Status::Completed {
            RECORDING_COMPLETED_TOPIC
        } else {
            RECORDING_FAILED_TOPIC
        };
        events.record(
            topic,
            &RecordingFinished {
                recording_id: job.id.clone(),
                owner_user_id: job.owner.clone(),
                title: job.title.clone(),
                channel_name: job.channel_name.clone(),
                error: job.message.clone(),
            },
        )?;
        job.unreported = false;
        reported = true;
    }
    if reported {
        save(store, &jobs)?;
    }
    Ok(())
}
struct Launch {
    job: Job,
    source: Source,
    channel: Channel,
    slot: stream::RecordingSlot,
}
fn tick(
    store: &ConfigurationService,
    identity: &crate::identity::service::IdentityService,
    root: &Path,
    running: &HashMap<String, watch::Sender<bool>>,
) -> Result<Vec<Launch>> {
    let _guard = edit_lock();
    let mut jobs = read(store)?;
    if jobs.is_empty() {
        return Ok(Vec::new());
    }
    let config = settings(store)?;
    let time = now();
    let mut changed = false;
    let mut launches = Vec::new();
    let mut expired = Vec::new();
    for job in &mut jobs {
        let source = config
            .sources
            .iter()
            .find(|s| s.id == job.source && s.kind != "kodi");
        let owner = job.owner.clone();
        let authorized = || -> Result<bool> {
            let owner = owner.parse()?;
            Ok(identity
                .find_user(owner)?
                .is_some_and(|u| !u.profile.disabled && u.policy.playback_allowed)
                && identity.profile_settings(owner)?.rule.allows(None))
        };
        if let Some(signal) = running.get(&job.id) {
            if job.status == Status::Cancelled
                || !config.enabled
                || source.is_none()
                || !authorized()?
            {
                signal.send_replace(true);
            }
            continue;
        }
        if job.status == Status::Recording {
            if job.file("ts").is_file() {
                job.end(Status::Completed, None);
            } else {
                remove_if_present(&job.file("part"))?;
                job.end(
                    Status::Interrupted,
                    Some("Server stopped during recording".into()),
                );
            }
            changed = true;
        }
        if job.status == Status::Completed && job.expires_at.is_some_and(|t| t <= time) {
            remove_if_present(&job.file("ts"))?;
            expired.push(job.id.clone());
            changed = true;
            continue;
        }
        if job.status != Status::Scheduled || job.capture_start > time {
            continue;
        }
        let prepare = (|| -> Result<_> {
            ensure!(
                time < job.capture_end,
                "The scheduled recording window has ended"
            );
            ensure!(config.enabled, "Live TV is disabled");
            ensure!(authorized()?, "Account no longer has Live TV access");
            let source = source.context("Tuner removed")?;
            let channel = channels(store, &source.id)?
                .into_iter()
                .find(|c| c.id == job.channel_id)
                .context("Channel no longer available")?;
            let slot = stream::recording_slot(root, source)?;
            Ok((source.clone(), channel, slot))
        })();
        match prepare {
            Ok((source, channel, slot)) => {
                job.status = Status::Recording;
                launches.push(Launch {
                    job: job.clone(),
                    source,
                    channel,
                    slot,
                });
            }
            Err(error) => job.end(Status::Failed, Some(error.to_string())),
        }
        changed = true;
    }
    if changed {
        jobs.retain(|j| !expired.contains(&j.id));
        save(store, &jobs)?;
    }
    Ok(launches)
}
pub(crate) fn spawn(
    store: ConfigurationService,
    identity: crate::identity::service::IdentityService,
    events: ServerEventsService,
    root: PathBuf,
    mut shutdown: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut active = HashMap::<String, watch::Sender<bool>>::new();
        let mut workers = JoinSet::<(String, Result<()>)>::new();
        let mut clock = tokio::time::interval(Duration::from_secs(1));
        loop {
            if *shutdown.borrow() {
                break;
            }
            tokio::select! {
                _ = shutdown.changed() => break,
                Some(done) = workers.join_next(), if !workers.is_empty() => {
                    if let Ok((id, result)) = done {
                        active.remove(&id);
                        if let Err(error) = finish(&store, &id, result) {
                            tracing::error!(%error, "DVR completion failed");
                        }
                    }
                }
                _ = clock.tick() => {
                    match tick(&store, &identity, &root, &active) {
                        Ok(launches) => for launch in launches {
                            let (signal, cancelled) = watch::channel(false);
                            active.insert(launch.job.id.clone(), signal);
                            workers.spawn(async move {
                                let result = capture(&launch.job, launch.source, launch.channel, cancelled).await;
                                drop(launch.slot);
                                (launch.job.id, result)
                            });
                        },
                        Err(error) => tracing::error!(%error, "DVR scheduler failed"),
                    }
                    if let Err(error) = report_finished(&store, &events) {
                        tracing::error!(%error, "could not record how a recording ended");
                    }
                }
            }
        }
        for signal in active.values() {
            signal.send_replace(true);
        }
        while workers.join_next().await.is_some() {}
        // A shutdown keeps the persisted recording state so recovery can distinguish
        // an interrupted programme from a tuner or storage failure.
    })
}

/// Recordings one account may have scheduled or in progress at once.
const MAX_ACTIVE_RECORDINGS_PER_USER: usize = 20;
/// Free space a recording leaves on its drive for the database and playback.
const MIN_FREE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const SPACE_CHECK_INTERVAL_BYTES: u64 = 64 * 1024 * 1024;

fn low_on_space(directory: &std::path::Path) -> bool {
    free_bytes(directory).is_some_and(|free| free < MIN_FREE_BYTES)
}

/// Space left on the disk that holds `directory`, when the system can tell.
pub(crate) fn free_bytes(directory: &std::path::Path) -> Option<u64> {
    let normalized = directory
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .to_lowercase();
    sysinfo::Disks::new_with_refreshed_list()
        .iter()
        .filter(|disk| normalized.starts_with(&disk.mount_point().to_string_lossy().to_lowercase()))
        .max_by_key(|disk| disk.mount_point().as_os_str().len())
        .map(|disk| disk.available_space())
}
