use super::{Channel, Program, SECTION, Settings, Source, channels, feed, stream};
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
    /// Readable name of the finished file. Older recordings have none.
    #[serde(default)]
    file_name: Option<String>,
}
impl Job {
    fn end(&mut self, status: Status, message: Option<String>) {
        self.status = status;
        self.message = message;
        self.unreported = true;
    }
    fn public(&self) -> Value {
        json!({"id":self.id,"channelId":self.channel_id,"channelName":self.channel_name,"title":self.title,"startsAt":self.starts_at,"endsAt":self.ends_at,"status":self.status,"message":self.message,"fileName":(self.status == Status::Completed).then(|| self.file("ts").file_name().map(|n| n.to_string_lossy().into_owned()))})
    }
    fn file(&self, ext: &str) -> PathBuf {
        match (&self.file_name, ext) {
            (Some(name), "ts") => self.directory.join(name),
            _ => self.directory.join(format!("volt-{}.{}", self.id, ext)),
        }
    }
}
/// "Title - Channel - 2026-12-22 2030 [1a2b3c4d].ts", safe on every system.
fn file_name(title: &str, channel: &str, starts_at: i64, id: &str) -> String {
    let clean = |text: &str, max: usize| {
        let text: String = text
            .chars()
            .map(|c| {
                if c.is_control() || "<>:\"/\\|?*[]".contains(c) {
                    ' '
                } else {
                    c
                }
            })
            .collect();
        let mut short = String::new();
        for word in text.split_whitespace() {
            if short.len() + word.len() > max {
                break;
            }
            if !short.is_empty() {
                short.push(' ');
            }
            short.push_str(word);
        }
        short.trim_matches(['.', ' ']).to_owned()
    };
    let when = chrono::DateTime::from_timestamp_millis(starts_at)
        .unwrap_or_default()
        .with_timezone(&chrono::Local)
        .format("%Y-%m-%d %H%M");
    let parts = [
        clean(title, 100),
        clean(channel, 50),
        format!("{when} [{}]", &id[..id.len().min(8)]),
    ];
    let name: Vec<_> = parts.into_iter().filter(|p| !p.is_empty()).collect();
    format!("{}.ts", name.join(" - "))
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
/// The file of a finished recording this account may play, and its title.
pub(crate) fn playable(
    store: &ConfigurationService,
    owner: &str,
    admin: bool,
    id: &str,
) -> Result<(PathBuf, String)> {
    let job = read(store)?
        .into_iter()
        .find(|j| j.id == id && (admin || j.owner == owner))
        .context("Recording not found")?;
    ensure!(
        job.status == Status::Completed,
        "This recording has not finished"
    );
    let file = job.file("ts");
    ensure!(
        file.is_file(),
        "The recording's file is no longer in the recordings folder"
    );
    Ok((file, job.title))
}
/// Remove an ended recording from the list together with its file.
pub(crate) fn delete(
    store: &ConfigurationService,
    owner: &str,
    admin: bool,
    id: &str,
) -> Result<()> {
    let _guard = edit_lock();
    let mut jobs = read(store)?;
    let index = jobs
        .iter()
        .position(|j| j.id == id && (admin || j.owner == owner))
        .context("Recording not found")?;
    ensure!(
        !jobs[index].status.active(),
        "Cancel this recording before deleting it"
    );
    for ext in ["ts", "part"] {
        remove_if_present(&jobs[index].file(ext))
            .context("The recording's file could not be deleted")?;
    }
    jobs.remove(index);
    save(store, &jobs)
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
        let id: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let job = Job {
            file_name: Some(file_name(&p.title, &channel.name, start, &id)),
            id,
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

/// Add packets from one connection to the recording. Returns how it ended and
/// leaves `written` at the size of what was saved.
enum Ended {
    Programme,
    Stopped,
    DiskFull,
    Lost(anyhow::Error),
}
async fn receive(
    job: &Job,
    source: &Source,
    channel: &Channel,
    output: &mut tokio::fs::File,
    written: &mut u64,
    cancel: &mut watch::Receiver<bool>,
    deadline: tokio::time::Instant,
) -> Result<Ended> {
    let connect = async {
        let (url, response) = tokio::time::timeout(
            Duration::from_secs(15),
            feed::request(&channel.url, &source.url),
        )
        .await
        .context("Tuner did not respond")??;
        ensure!(
            response.status().is_success(),
            "Tuner returned HTTP {}",
            response.status().as_u16()
        );
        feed::Feed::new(url, response, &source.url).await
    };
    let mut packets = tokio::select! {
        biased;
        _ = cancel.changed() => return Ok(Ended::Stopped),
        _ = tokio::time::sleep_until(deadline) => return Ok(Ended::Programme),
        feed = connect => match feed {
            Ok(feed) => feed,
            Err(error) => return Ok(Ended::Lost(error)),
        },
    };
    let mut probe = Vec::new();
    let mut verified = false;
    let mut next_space_check = *written + SPACE_CHECK_INTERVAL_BYTES;
    loop {
        let bytes = tokio::select! {
            biased;
            _ = cancel.changed() => return Ok(Ended::Stopped),
            _ = tokio::time::sleep_until(deadline) => return Ok(Ended::Programme),
            result = tokio::time::timeout(Duration::from_secs(40), packets.chunk()) => match result {
                Ok(Ok(Some(bytes))) => bytes,
                Ok(Ok(None)) => return Ok(Ended::Lost(anyhow::anyhow!("Tuner stream ended early"))),
                Ok(Err(error)) => return Ok(Ended::Lost(error)),
                Err(_) => return Ok(Ended::Lost(anyhow::anyhow!("Tuner stopped sending packets"))),
            }
        };
        if !verified {
            probe.extend_from_slice(&bytes);
            if probe.len() < 377 {
                continue;
            }
            if probe[0] != 0x47 || probe[188] != 0x47 || probe[376] != 0x47 {
                return Ok(Ended::Lost(anyhow::anyhow!(
                    "The tuner did not supply an MPEG-TS stream"
                )));
            }
            output.write_all(&probe).await?;
            *written += probe.len() as u64;
            verified = true;
            continue;
        }
        output.write_all(&bytes).await?;
        *written += bytes.len() as u64;
        if *written >= next_space_check {
            next_space_check = *written + SPACE_CHECK_INTERVAL_BYTES;
            let directory = job.directory.clone();
            if tokio::task::spawn_blocking(move || low_on_space(&directory))
                .await
                .unwrap_or(false)
            {
                return Ok(Ended::DiskFull);
            }
        }
    }
}

/// Record until the programme ends, reconnecting after a lost signal. The result
/// is a remark for the viewer when part of the programme is missing.
async fn capture(
    store: &ConfigurationService,
    job: &Job,
    source: Source,
    channel: Channel,
    mut cancel: watch::Receiver<bool>,
) -> Result<Option<String>> {
    // A server restart continues the file it had already started.
    let mut output = tokio::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(job.file("part"))
        .await
        .context("Could not create recording file")?;
    let mut written = output.metadata().await?.len();
    let mut remark = (written > 0).then(|| MISSED_WHILE_STOPPED.to_owned());
    let deadline = tokio::time::Instant::now()
        + Duration::from_millis(job.capture_end.saturating_sub(now()).max(0) as u64);
    let mut wait = Duration::from_secs(1);
    let mut last_error = None;
    loop {
        // Packets must stay aligned across connections.
        written -= written % 188;
        output.set_len(written).await?;
        let before = written;
        let ended = receive(
            job,
            &source,
            &channel,
            &mut output,
            &mut written,
            &mut cancel,
            deadline,
        )
        .await?;
        output.flush().await?;
        match ended {
            Ended::Programme => break,
            Ended::Stopped => bail!("Recording stopped"),
            Ended::DiskFull => {
                remark = Some("Stopped early to keep space free on the drive".into());
                break;
            }
            Ended::Lost(error) => {
                if written > before {
                    wait = Duration::from_secs(1);
                }
                tracing::warn!(recording = %job.id, %error, "Live TV recording lost its signal; trying again");
                if written > 0 {
                    remark = Some("The signal was lost for part of this recording".into());
                }
                note(store, &job.id, &format!("{error}. Trying again."))?;
                last_error = Some(error);
                tokio::select! {
                    _ = cancel.changed() => bail!("Recording stopped"),
                    _ = tokio::time::sleep_until(deadline) => break,
                    _ = tokio::time::sleep(wait) => {}
                }
                wait = (wait * 2).min(Duration::from_secs(20));
            }
        }
    }
    // A timer can stop capture in the middle of a packet.
    output.set_len(written - written % 188).await?;
    output.sync_all().await?;
    if written < 188 {
        return Err(last_error.unwrap_or_else(|| {
            anyhow::anyhow!("The tuner did not deliver any video")
        }));
    }
    Ok(remark)
}
const MISSED_WHILE_STOPPED: &str = "The server stopped during this recording, so part is missing";
const WAITING_FOR_TUNER: &str = "Waiting for a free tuner";

/// Tell the viewer what a running recording is waiting for.
fn note(store: &ConfigurationService, id: &str, message: &str) -> Result<()> {
    let _guard = edit_lock();
    let mut jobs = read(store)?;
    if let Some(job) = jobs
        .iter_mut()
        .find(|j| j.id == id && j.status == Status::Recording)
        && job.message.as_deref() != Some(message)
    {
        job.message = Some(message.into());
        save(store, &jobs)?;
    }
    Ok(())
}
/// Keep whatever a stopped recording had saved. False when there is nothing.
fn salvage(job: &mut Job, message: &str) -> Result<bool> {
    let part = job.file("part");
    let length = std::fs::metadata(&part).map_or(0, |m| m.len());
    if length < 188 {
        return Ok(false);
    }
    std::fs::OpenOptions::new()
        .write(true)
        .open(&part)?
        .set_len(length - length % 188)?;
    std::fs::rename(&part, job.file("ts")).context("Could not finalize recording")?;
    job.end(Status::Completed, Some(message.into()));
    Ok(true)
}

fn finish(store: &ConfigurationService, id: &str, result: Result<Option<String>>) -> Result<()> {
    let _guard = edit_lock();
    let mut jobs = read(store)?;
    let Some(job) = jobs.iter_mut().find(|j| j.id == id) else {
        return Ok(());
    };
    if job.status == Status::Recording {
        let result = result.and_then(|remark| {
            std::fs::rename(job.file("part"), job.file("ts"))
                .context("Could not finalize recording")?;
            Ok(remark)
        });
        match result {
            Ok(remark) => job.end(Status::Completed, remark),
            Err(error) => {
                if !salvage(job, "Recording stopped early").unwrap_or(false) {
                    job.end(Status::Failed, Some(error.to_string()));
                }
            }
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
            } else if job.capture_end > time {
                // The programme is still on: continue the same file below.
                job.status = Status::Scheduled;
            } else if !salvage(job, MISSED_WHILE_STOPPED)? {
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
        if time >= job.capture_end {
            // A restarted recording may have waited for a tuner until the end.
            if !salvage(job, MISSED_WHILE_STOPPED)? {
                let waited = job.message.as_deref() == Some(WAITING_FOR_TUNER);
                let reason = if waited {
                    "No tuner was free during this programme"
                } else {
                    "The scheduled recording window has ended"
                };
                job.end(Status::Failed, Some(reason.into()));
            }
            changed = true;
            continue;
        }
        let prepare = (|| -> Result<_> {
            ensure!(config.enabled, "Live TV is disabled");
            ensure!(authorized()?, "Account no longer has Live TV access");
            let source = source.context("Tuner removed")?;
            let channel = channels(store, &source.id)?
                .into_iter()
                .find(|c| c.id == job.channel_id)
                .context("Channel no longer available")?;
            Ok((source.clone(), channel, stream::recording_slot(root, source)))
        })();
        match prepare {
            Ok((_, _, None)) => {
                // Someone may stop watching at any moment, so keep trying.
                if job.message.as_deref() == Some(WAITING_FOR_TUNER) {
                    continue;
                }
                job.message = Some(WAITING_FOR_TUNER.into());
            }
            Ok((source, channel, Some(slot))) => {
                job.status = Status::Recording;
                job.message = None;
                launches.push(Launch {
                    job: job.clone(),
                    source,
                    channel,
                    slot,
                });
            }
            Err(error) => {
                if !salvage(job, "Recording stopped early")? {
                    job.end(Status::Failed, Some(error.to_string()));
                }
            }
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
        let mut workers = JoinSet::<(String, Result<Option<String>>)>::new();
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
                            let store = store.clone();
                            workers.spawn(async move {
                                let result = capture(&store, &launch.job, launch.source, launch.channel, cancelled).await;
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recording_files_have_readable_names_that_are_safe_everywhere() {
        let id = "0123456789abcdef";
        let name = file_name("Who/What: \"News\"?", "One HD", 0, id);
        assert!(name.starts_with("Who What News - One HD - 19"), "{name}");
        assert!(name.ends_with(" [01234567].ts"), "{name}");
        // Nothing usable in the title still gives a unique file.
        assert!(file_name("../..", "", 0, id).contains("[01234567]"));
        assert!(!file_name("../..", "", 0, id).starts_with('.'));
        assert!(file_name(&"é ".repeat(400), &"x".repeat(400), 0, id).len() < 200);
    }
}
