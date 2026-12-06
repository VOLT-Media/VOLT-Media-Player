use super::{Channel, Source, network};
use crate::{AppConfig, authz::model::ActorContext};
use anyhow::{Context, Result, bail};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use volt_model::identity::ids::{SessionId, UserId};

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct StreamUnavailable(pub String);

pub struct Stream {
    pub id: String,
    pub session: SessionId,
    pub user: UserId,
    pub root: PathBuf,
    pub channel: String,
    pub source: String,
    pub directory: PathBuf,
    cancelled: AtomicBool,
    touched: Mutex<Instant>,
    pub error: Mutex<Option<String>>,
}
static STREAMS: OnceLock<Mutex<HashMap<String, Arc<Stream>>>> = OnceLock::new();
/// Owned by the Live TV workers. VOD's database-backed lease sweeper must not
/// delete this namespace; workers remove their buffers on stop/idle/failure,
/// and startup recovery removes buffers left by an unclean server exit.
pub(crate) const WORK_DIRECTORY: &str = "live-tv";
pub(crate) fn has_active_streams_in(root: &Path) -> bool {
    streams().lock().unwrap().values().any(|stream| {
        stream.directory.starts_with(root.join(WORK_DIRECTORY))
            && !stream.cancelled.load(Ordering::Relaxed)
    })
}
fn streams() -> &'static Mutex<HashMap<String, Arc<Stream>>> {
    STREAMS.get_or_init(Default::default)
}

type Device = (PathBuf, String);
static RECORDERS: OnceLock<Mutex<HashMap<Device, usize>>> = OnceLock::new();
fn recorders() -> &'static Mutex<HashMap<Device, usize>> {
    RECORDERS.get_or_init(Default::default)
}
pub(super) struct RecordingSlot(Device);
impl Drop for RecordingSlot {
    fn drop(&mut self) {
        let mut slots = recorders().lock().unwrap();
        if let Some(n) = slots.get_mut(&self.0) {
            *n -= 1;
            if *n == 0 {
                slots.remove(&self.0);
            }
        }
    }
}
pub(super) fn recording_slot(root: &Path, source: &Source) -> Result<RecordingSlot> {
    let mut slots = recorders().lock().unwrap();
    let device = (root.to_owned(), source.id.clone());
    let viewers = streams()
        .lock()
        .unwrap()
        .values()
        .filter(|s| s.root == root && s.source == source.id)
        .count();
    let count = slots.entry(device.clone()).or_default();
    anyhow::ensure!(
        viewers + *count < source.tuner_count,
        "All tuners on this device are in use."
    );
    *count += 1;
    Ok(RecordingSlot(device))
}
pub fn get(id: &str) -> Option<Arc<Stream>> {
    streams()
        .lock()
        .unwrap()
        .get(id)
        .cloned()
        .filter(|s| !s.cancelled.load(Ordering::Relaxed))
}
pub fn touch(stream: &Stream) {
    *stream.touched.lock().unwrap() = Instant::now();
}
pub fn stop(id: &str) {
    if let Some(s) = streams().lock().unwrap().remove(id) {
        s.cancelled.store(true, Ordering::Relaxed);
    }
}
pub fn stop_root(root: &Path) {
    let ids: Vec<_> = streams()
        .lock()
        .unwrap()
        .values()
        .filter(|s| s.root == root)
        .map(|s| s.id.clone())
        .collect();
    for id in ids {
        stop(&id);
    }
}
pub fn stop_source(root: &Path, source: &str) {
    let ids: Vec<_> = streams()
        .lock()
        .unwrap()
        .values()
        .filter(|s| s.root == root && s.source == source)
        .map(|s| s.id.clone())
        .collect();
    for id in ids {
        stop(&id);
    }
}
pub fn start(
    config: &AppConfig,
    actor: &ActorContext,
    channel: &Channel,
    source: &Source,
) -> Result<Arc<Stream>> {
    let session = actor.session_id().context("Sign in to watch Live TV")?;
    let user = actor.user_id().context("Sign in to watch Live TV")?;
    let (url, addresses) = network::channel_endpoint(&channel.url, &source.url)?;
    let ffmpeg = crate::media_runtime::process::resolve_tool_path(
        config,
        "ffmpeg",
        config.media_ffmpeg_path.as_deref(),
    )
    .path
    .context("Set up FFmpeg in Playback & encoding before watching Live TV")?;
    let recorder_slots = recorders().lock().unwrap();
    let recording_count = recorder_slots
        .get(&(config.database_path.clone(), source.id.clone()))
        .copied()
        .unwrap_or(0);
    let mut all = streams().lock().unwrap();
    let old: Vec<_> = all
        .values()
        .filter(|s| s.root == config.database_path && s.session == session)
        .map(|s| s.id.clone())
        .collect();
    for id in old {
        if let Some(s) = all.remove(&id) {
            s.cancelled.store(true, Ordering::Relaxed);
        }
    }
    if all
        .values()
        .filter(|s| s.root == config.database_path)
        .count()
        >= 4
    {
        bail!("All Live TV playback slots are busy. Try again after another viewer stops.");
    }
    if all
        .values()
        .filter(|s| s.root == config.database_path && s.source == source.id)
        .count()
        + recording_count
        >= source.tuner_count
    {
        bail!("All tuners on this device are in use.");
    }
    let active = all
        .values()
        .filter(|s| s.root == config.database_path && s.user == user)
        .count() as u32;
    if actor.max_active_sessions.is_some_and(|max| active >= max) {
        bail!("Your account has reached its simultaneous Live TV limit");
    }
    let mut random = [0u8; 32];
    aws_lc_rs::rand::fill(&mut random).map_err(|_| anyhow::anyhow!("Unable to start Live TV"))?;
    let id = random
        .iter()
        .map(|v| format!("{v:02x}"))
        .collect::<String>();
    let directory = config.playback_hls_root_dir.join(WORK_DIRECTORY).join(&id);
    std::fs::create_dir_all(&directory)?;
    let stream = Arc::new(Stream {
        id: id.clone(),
        session,
        user,
        root: config.database_path.clone(),
        channel: channel.id.clone(),
        source: source.id.clone(),
        directory,
        cancelled: AtomicBool::new(false),
        touched: Mutex::new(Instant::now()),
        error: Mutex::new(None),
    });
    all.insert(id.clone(), stream.clone());
    drop(all);
    drop(recorder_slots);
    let worker = stream.clone();
    if std::thread::Builder::new().name("volt-live-tv".into()).spawn(move||{
        let result=tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(anyhow::Error::from).and_then(|rt|rt.block_on(run(worker.clone(),ffmpeg,url,addresses)));
        if let Err(error) = &result {
            tracing::warn!(source = %worker.source, channel = %worker.channel, error = %error, "Live TV stream stopped");
            *worker.error.lock().unwrap()=Some(error.downcast_ref::<StreamUnavailable>()
                .map(|e| e.0.clone()).unwrap_or_else(|| if worker.channel.starts_with("kodi:") {
                    "The add-on stream stopped. Retry or choose another item.".into()
                } else {
                    "The tuner stream stopped. Retry the channel or check the tuner connection.".into()
                }));
        }
        // Keep a failed status briefly so a starting client can display it.
        if result.is_err(){std::thread::sleep(Duration::from_secs(15));}
        streams().lock().unwrap().remove(&worker.id);
        let _=std::fs::remove_dir_all(&worker.directory);
    }).is_err(){stop(&id);let _=std::fs::remove_dir_all(&stream.directory);bail!("Could not start the Live TV player");}
    Ok(stream)
}
async fn run(
    stream: Arc<Stream>,
    ffmpeg: PathBuf,
    url: url::Url,
    addresses: Vec<std::net::SocketAddr>,
) -> Result<()> {
    let http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .resolve_to_addrs(url.host_str().unwrap(), &addresses)
        .build()?;
    let startup = if stream.channel.starts_with("kodi:") {
        42
    } else {
        15
    };
    let mut response = tokio::time::timeout(Duration::from_secs(startup), http.get(url).send())
        .await
        .context("The source did not respond in time")?
        .map_err(|e| e.without_url())?;
    if !response.status().is_success() {
        let status = response.status().as_u16();
        if stream.channel.starts_with("kodi:") {
            let failure = response.headers().get("X-Volt-Live-Failure").and_then(|v| v.to_str().ok());
            let message = match (status, failure) {
                (404 | 410, _) => "This channel is no longer available. Refresh Live TV and choose another channel.",
                (503, _) => "The add-on is busy with another playback session. Try again shortly.",
                (502, Some("resolve-timeout")) => "The channel providers timed out while locating a stream. Try again later.",
                (502, Some("resolve-failed")) => "The channel providers could not supply a stream address.",
                (502, Some("no-media")) => "The channel providers returned stream addresses, but none delivered playable video.",
                _ => "The add-on could not open this channel. Try another channel or retry later.",
            };
            bail!(StreamUnavailable(message.into()));
        }
        let message = match status {
            404 | 410 => "This channel is no longer available from your tuner. Refresh the guide and choose another channel.".into(),
            401 | 403 => "The tuner refused access to this channel. Check its access settings.".into(),
            _ => format!("The tuner could not open this channel (HTTP {status}). Try another channel or retry shortly."),
        };
        bail!(StreamUnavailable(message));
    }
    let content = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if content.contains("mpegurl") || content.contains("text/") || content.contains("json") {
        bail!("A direct MPEG-TS channel stream is required");
    }
    let mut command = tokio::process::Command::new(ffmpeg);
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    // FFmpeg receives only a pipe, never the configured URL or playlist contents.
    command
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-fflags",
            "+genpts+discardcorrupt",
            "-protocol_whitelist",
            "pipe",
            "-f",
            "mpegts",
            "-i",
            "pipe:0",
            "-map",
            "0:v:0",
            "-map",
            "0:a:0?",
            "-sn",
            "-dn",
            "-vf",
            "bwdif=mode=send_frame:parity=auto:deint=interlaced,scale=w='min(1280,iw)':h=-2",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "23",
            "-threads",
            "2",
            "-pix_fmt",
            "yuv420p",
            "-force_key_frames",
            "expr:gte(t,n_forced*2)",
            "-c:a",
            "aac",
            "-ac",
            "2",
            "-b:a",
            "160k",
            "-f",
            "hls",
            "-hls_time",
            "2",
            "-hls_list_size",
            "6",
            "-hls_delete_threshold",
            "2",
            "-hls_flags",
            "delete_segments+independent_segments+temp_file",
            "-hls_segment_filename",
        ])
        .arg(stream.directory.join("segment_%06d.ts"))
        .arg(stream.directory.join("index.m3u8"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let mut child = command.spawn()?;
    let mut stderr = child
        .stderr
        .take()
        .context("Could not read decoder diagnostics")?;
    // Keep only a bounded tail while continuously draining the pipe. FFmpeg
    // never receives a source URL, so this cannot disclose tuner credentials.
    let diagnostics = tokio::spawn(async move {
        let mut tail = Vec::new();
        let mut bytes = [0u8; 2048];
        while let Ok(count) = stderr.read(&mut bytes).await {
            if count == 0 {
                break;
            }
            tail.extend_from_slice(&bytes[..count]);
            if tail.len() > 4096 {
                tail.drain(..tail.len() - 4096);
            }
        }
        String::from_utf8_lossy(&tail).into_owned()
    });
    let mut input = child
        .stdin
        .take()
        .context("Could not open the tuner decoder")?;
    let transfer = async {
        while let Some(bytes) = tokio::time::timeout(Duration::from_secs(15), response.chunk())
            .await
            .context("The tuner stopped sending data for 15 seconds")?
            .map_err(|e| e.without_url())?
        {
            input.write_all(&bytes).await?;
        }
        if stream.channel.starts_with("kodi:") {
            input.shutdown().await?;
            drop(input);
            Ok(())
        } else {
            Err(anyhow::anyhow!("The tuner closed the channel connection"))
        }
    };
    tokio::pin!(transfer);
    let began = Instant::now();
    let mut finished_input = false;
    let result = loop {
        tokio::select! {
            result=&mut transfer, if !finished_input => match result {
                Ok(()) => finished_input = true,
                Err(e) => break Err(e),
            },
            _=tokio::time::sleep(Duration::from_secs(1))=>{
                if stream.cancelled.load(Ordering::Relaxed) {break Ok(());}
                if stream.touched.lock().unwrap().elapsed()>Duration::from_secs(45) {
                    tracing::info!(channel = %stream.channel, "Live TV viewer stopped requesting segments");
                    break Ok(());
                }
                if began.elapsed()>Duration::from_secs(8*3600) {break Ok(());}
                if let Some(status) = child.try_wait()? {
                    if !finished_input || !status.success() {
                        break Err(anyhow::anyhow!("Decoder stopped ({status})"));
                    }
                    // Retain the final playlist and segments until the viewer leaves.
                }
            }
        }
    };
    let _ = child.kill().await;
    let _ = child.wait().await;
    let detail = diagnostics.await.unwrap_or_default();
    if result.is_err() && !detail.is_empty() {
        tracing::warn!(channel = %stream.channel, diagnostic = %detail, "Live TV decoder diagnostics");
    }
    result
}
pub fn valid_file(name: &str) -> bool {
    name == "index.m3u8"
        || name
            .strip_prefix("segment_")
            .and_then(|s| s.strip_suffix(".ts"))
            .is_some_and(|s| s.len() >= 6 && s.len() <= 10 && s.bytes().all(|b| b.is_ascii_digit()))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_generated_segment_names_are_allowed() {
        for file in [
            "../index.m3u8",
            "segment_../x.ts",
            "segment_000000.ts/../key",
            "secret",
            "index.m3u8?token=1",
        ] {
            assert!(!valid_file(file));
        }
        assert!(valid_file("index.m3u8"));
        assert!(valid_file("segment_000123.ts"));
    }
}
