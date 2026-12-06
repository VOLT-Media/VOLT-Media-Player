//! Server-side trailer hydration publishes complete local files before playback.
//! Explicit requests share the same bounded cache and never query SMG.
mod background;
use crate::config::AppConfig;
use anyhow::{Context, Result, bail};
pub(crate) use background::{cached_identity, spawn};
use serde::{Deserialize, Serialize};
use serde_json::Value;
#[cfg(test)]
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

const MAX_BYTES: u64 = 256 * 1024 * 1024;
const MAX_SECONDS: f64 = 600.;
const JOB_TIMEOUT: Duration = Duration::from_secs(240);
const RETRY_AFTER: Duration = Duration::from_secs(300);
const BACKGROUND_RETRY_AFTER: Duration = Duration::from_secs(24 * 60 * 60);
static JOBS: OnceLock<Mutex<HashMap<PathBuf, Job>>> = OnceLock::new();
struct Job {
    started: Instant,
    failure: Option<String>,
    message: &'static str,
}
#[derive(Clone, Debug)]
pub struct TrailerIdentity {
    pub kind: String,
    pub title: String,
    pub language: String,
    pub imdb_id: Option<String>,
    pub tmdb_id: Option<u64>,
    pub tvdb_id: Option<u64>,
    pub candidates: Vec<TrailerSource>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrailerSource {
    pub provider: String,
    pub url: String,
    pub language: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrailerManifest {
    pub source: TrailerSource,
    pub title: String,
    pub duration_seconds: f64,
    pub bytes: u64,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrailerStatus {
    pub state: String,
    pub message: Option<String>,
    pub stream_url: Option<String>,
    pub provider: Option<String>,
}
impl TrailerStatus {
    pub fn pending() -> Self {
        Self {
            state: "PREPARING".into(),
            message: Some("Getting your trailer ready…".into()),
            stream_url: None,
            provider: None,
        }
    }
    pub fn unavailable(message: &str) -> Self {
        Self {
            state: "UNAVAILABLE".into(),
            message: Some(message.into()),
            stream_url: None,
            provider: None,
        }
    }
}
#[derive(Clone)]
pub struct TrailerCache {
    root: PathBuf,
    ffmpeg: Option<PathBuf>,
    ffprobe: Option<PathBuf>,
    downloader: Option<PathBuf>,
    language: String,
}
impl TrailerCache {
    pub fn new(config: &AppConfig) -> Self {
        let tools = |name, value| {
            crate::media_runtime::process::resolve_tool_path(config, name, value).path
        };
        let explicit = std::env::var_os("VOLT_TRAILER_DOWNLOADER").map(PathBuf::from);
        let bundled = std::env::current_exe()
            .ok()
            .and_then(|exe| {
                exe.parent().map(|parent| {
                    parent
                        .join("resources/trailer-tools")
                        .join(if cfg!(windows) {
                            "yt-dlp.exe"
                        } else {
                            "yt-dlp"
                        })
                })
            })
            .filter(|p| p.is_file());
        let downloader = explicit
            .filter(|p| p.is_file())
            .or(bundled)
            .or_else(|| tools("yt-dlp", None));
        Self {
            root: config
                .database_path
                .parent()
                .unwrap_or(Path::new("data"))
                .join("trailers"),
            ffmpeg: tools("ffmpeg", config.media_ffmpeg_path.as_deref()),
            ffprobe: tools("ffprobe", config.media_ffprobe_path.as_deref()),
            downloader,
            language: normalize_language(&config.smg_default_language),
        }
    }
    pub fn key(&self, identity: &TrailerIdentity) -> PathBuf {
        // Include provider identity and language so an incorrect old match never poisons a rematch.
        self.root.join(format!(
            "{:x}",
            Sha256::digest(
                format!(
                    "trailer-v1:{}:{}:{}:{:?}:{:?}:{:?}:{:?}",
                    identity.kind,
                    identity.title,
                    identity.language,
                    identity.imdb_id,
                    identity.tmdb_id,
                    identity.tvdb_id,
                    identity
                        .candidates
                        .iter()
                        .map(|c| (&c.provider, &c.url, &c.language))
                        .collect::<Vec<_>>()
                )
                .as_bytes()
            )
        ))
    }
    pub fn ready(directory: &Path) -> Option<TrailerManifest> {
        let manifest: TrailerManifest =
            serde_json::from_slice(&fs::read(directory.join("complete.json")).ok()?).ok()?;
        let metadata = fs::metadata(directory.join("trailer.mp4")).ok()?;
        (metadata.is_file()
            && metadata.len() == manifest.bytes
            && manifest.bytes > 0
            && manifest.bytes <= MAX_BYTES
            && manifest.duration_seconds > 0.
            && manifest.duration_seconds <= MAX_SECONDS)
            .then_some(manifest)
    }
    pub fn request(&self, identity: TrailerIdentity) -> TrailerStatus {
        self.request_with_priority(identity, false)
    }
    pub(crate) fn background_slot_free() -> bool {
        JOBS.get_or_init(Default::default)
            .lock()
            .unwrap()
            .values()
            .all(|job| job.failure.is_some())
    }
    pub(crate) fn warm(&self, identity: TrailerIdentity) -> TrailerStatus {
        self.request_with_priority(identity, true)
    }
    fn failure_path(directory: &Path) -> PathBuf {
        directory.with_extension("unavailable.json")
    }
    fn failure_is_recent(directory: &Path, retry_after: Duration) -> bool {
        fs::metadata(Self::failure_path(directory))
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|time| time.elapsed().ok())
            .is_some_and(|elapsed| elapsed < retry_after)
    }
    fn request_with_priority(&self, identity: TrailerIdentity, background: bool) -> TrailerStatus {
        let destination = self.key(&identity);
        if let Some(manifest) = Self::ready(&destination) {
            return TrailerStatus {
                state: "READY".into(),
                message: None,
                stream_url: None,
                provider: Some(manifest.source.provider),
            };
        }
        if Self::failure_is_recent(
            &destination,
            if background {
                BACKGROUND_RETRY_AFTER
            } else {
                RETRY_AFTER
            },
        ) {
            return TrailerStatus::unavailable(
                "No trailer is available right now. Volt will check again automatically.",
            );
        }
        if identity.imdb_id.is_none()
            && identity.tmdb_id.is_none()
            && identity.tvdb_id.is_none()
            && identity.candidates.is_empty()
        {
            return TrailerStatus::unavailable(
                "A trailer will be available after this title's metadata has been matched.",
            );
        }
        if self.downloader.is_none() || self.ffmpeg.is_none() || self.ffprobe.is_none() {
            return TrailerStatus::unavailable(
                "Trailers need the server's video download and conversion tools. Ask your server owner to finish trailer setup.",
            );
        }
        let mut jobs = JOBS.get_or_init(Default::default).lock().unwrap();
        jobs.retain(|_, job| job.failure.is_none() || job.started.elapsed() < RETRY_AFTER);
        if let Some(job) = jobs.get(&destination) {
            return job
                .failure
                .as_deref()
                .map(TrailerStatus::unavailable)
                .unwrap_or_else(|| {
                    let mut status = TrailerStatus::pending();
                    status.message = Some(job.message.into());
                    status
                });
        }
        if jobs.values().filter(|job| job.failure.is_none()).count()
            >= if background { 1 } else { 2 }
        {
            let mut status = TrailerStatus::pending();
            status.message = Some("Your trailer is queued…".into());
            return status;
        }
        jobs.insert(
            destination.clone(),
            Job {
                started: Instant::now(),
                failure: None,
                message: "Finding the trailer…",
            },
        );
        let cache = self.clone();
        let key = destination.clone();
        if std::thread::Builder::new().name("volt-trailer".into()).spawn(move || {
            let result = cache.resolve(&identity, &key);
            let mut jobs = JOBS.get().unwrap().lock().unwrap();
            match result {
                Ok(()) => { let _ = fs::remove_file(Self::failure_path(&key)); jobs.remove(&key); },
                Err(error) => {
                    tracing::warn!(title = %identity.title, %error, "trailer resolution unavailable");
                    let _ = fs::write(Self::failure_path(&key), b"{\"state\":\"UNAVAILABLE\"}");
                    if let Some(job) = jobs.get_mut(&key) {
                        job.failure = Some("No trailer is available right now. Volt will check again automatically.".into());
                    }
                }
            }
        }).is_err() { jobs.remove(&destination); return TrailerStatus::unavailable("The server could not start the trailer. Please try again."); }
        TrailerStatus::pending()
    }
    fn resolve(&self, identity: &TrailerIdentity, destination: &Path) -> Result<()> {
        fs::create_dir_all(&self.root)?;
        // Background hydration must leave room for the database and playback.
        let resolved = fs::canonicalize(&self.root)?;
        let normalized = resolved
            .to_string_lossy()
            .trim_start_matches(r"\\?\")
            .to_lowercase();
        let disks = sysinfo::Disks::new_with_refreshed_list();
        if disks
            .iter()
            .filter(|disk| {
                normalized.starts_with(&disk.mount_point().to_string_lossy().to_lowercase())
            })
            .max_by_key(|disk| disk.mount_point().as_os_str().len())
            .is_some_and(|disk| disk.available_space() < 2 * 1024 * 1024 * 1024)
        {
            bail!("Trailer hydration paused to preserve free disk space");
        }
        let cached_bytes: u64 = fs::read_dir(&self.root)?
            .filter_map(Result::ok)
            .filter_map(|entry| fs::metadata(entry.path().join("trailer.mp4")).ok())
            .map(|m| m.len())
            .sum();
        if cached_bytes >= 10 * 1024 * 1024 * 1024 {
            bail!("Trailer cache is full; server owner can clear unused trailer folders")
        }
        let temporary = self.root.join(format!(".{}", uuid::Uuid::now_v7()));
        fs::create_dir(&temporary)?;
        let result = (|| {
            let started = Instant::now();
            let sources = self.sources(identity)?;
            tracing::info!(
                elapsed_ms = started.elapsed().as_millis() as u64,
                candidates = sources.len(),
                "trailer sources resolved"
            );
            for source in sources.into_iter().take(5) {
                if started.elapsed() > JOB_TIMEOUT {
                    break;
                }
                if !valid_video_url(&source.url) {
                    continue;
                }
                set_job_message(destination, "Downloading the trailer to Volt…");
                match self.download_encode(&source, &temporary, started, Some(destination)) {
                    Ok(duration) => {
                        let bytes = fs::metadata(temporary.join("trailer.mp4"))?.len();
                        let manifest = TrailerManifest {
                            source,
                            title: identity.title.clone(),
                            duration_seconds: duration,
                            bytes,
                        };
                        fs::write(
                            temporary.join("complete.json"),
                            serde_json::to_vec(&manifest)?,
                        )?;
                        // Keep only the finished file and its provenance, never partially published bytes.
                        for entry in fs::read_dir(&temporary)? {
                            let path = entry?.path();
                            if path
                                .file_name()
                                .is_some_and(|n| n != "trailer.mp4" && n != "complete.json")
                                && path.is_file()
                            {
                                fs::remove_file(path)?;
                            }
                        }
                        match fs::rename(&temporary, destination) {
                            Ok(()) => (),
                            Err(_) if Self::ready(destination).is_some() => (),
                            Err(e) => return Err(e.into()),
                        }
                        return Ok(());
                    }
                    Err(error) => {
                        tracing::debug!(provider=%source.provider, %error, "trailer candidate unavailable");
                        #[cfg(test)]
                        eprintln!("Trailer candidate failed: {error:#}");
                    }
                }
            }
            bail!("No supported trailer candidate was available")
        })();
        if temporary.is_dir() {
            let _ = fs::remove_dir_all(&temporary);
        }
        result
    }
    fn sources(&self, identity: &TrailerIdentity) -> Result<Vec<TrailerSource>> {
        let mut sources: Vec<_> = identity
            .candidates
            .iter()
            .filter(|s| valid_video_url(&s.url) && normalize_language(&s.language) == self.language)
            .cloned()
            .collect();
        if !sources.is_empty() {
            return Ok(sources);
        }
        // TMDB uses matched IDs, never a fuzzy name search, and only official trailers in the selected language.
        if let Ok(token) = std::env::var("VOLT_TMDB_READ_TOKEN") {
            if !token.trim().is_empty() {
                if let Ok(mut tmdb) = http_client("api.themoviedb.org")
                    .and_then(|http| tmdb_sources(&http, &token, identity, &self.language))
                {
                    sources.append(&mut tmdb);
                }
            }
        }
        if !sources.is_empty() {
            return Ok(sources);
        }
        // Both catalogs identify the exact title. TMDB's /videos endpoint filters
        // the video list (not just UI labels) by the requested language; it does
        // not fall back to English for locales with no videos. Keep TVDB's own
        // per-video language checks, but do not require overlap between catalogs.
        let (tvdb, tmdb) = std::thread::scope(|scope| {
            let tvdb = scope.spawn(|| {
                identity
                    .tvdb_id
                    .and_then(|id| {
                        let kind = if identity.kind == "movie" {
                            "movie"
                        } else {
                            "series"
                        };
                        http_client("thetvdb.com")
                            .and_then(|http| {
                                get_text(
                                    &http,
                                    &format!("https://thetvdb.com/dereferrer/{kind}/{id}"),
                                    None,
                                )
                            })
                            .ok()
                            .map(|body| tvdb_public_sources(&body, kind, id, &self.language))
                    })
                    .unwrap_or_default()
            });
            let tmdb = scope.spawn(|| {
                identity.tmdb_id.and_then(|id| {
                    let kind = if identity.kind == "movie" { "movie" } else { "tv" };
                    let locale = if self.language == "en" { "en-US" } else { self.language.as_str() };
                    http_client("www.themoviedb.org").and_then(|http|
                        get_text(&http, &format!("https://www.themoviedb.org/{kind}/{id}/videos?language={locale}"), None))
                        .ok().map(|body| tmdb_public_sources(&body, kind, id, &self.language))
                }).unwrap_or_default()
            });
            (
                tvdb.join().unwrap_or_default(),
                tmdb.join().unwrap_or_default(),
            )
        });
        sources = prefer_verified_sources(tvdb, tmdb);
        if !sources.is_empty() {
            return Ok(sources);
        }
        // IMDb's public title page identifies its actual trailer video; do not guess a video ID or scrape protected playback.
        if let Some(id) = identity.imdb_id.as_deref().filter(|id| valid_imdb_id(id)) {
            if let Ok(body) = http_client("www.imdb.com").and_then(|http| {
                get_text(&http, &format!("https://www.imdb.com/title/{id}/"), None)
            }) {
                sources.extend(imdb_sources(&body, &self.language));
            }
        }
        sources.dedup_by(|a, b| a.url == b.url);
        Ok(sources)
    }
    fn download_encode(
        &self,
        source: &TrailerSource,
        directory: &Path,
        started: Instant,
        job_key: Option<&Path>,
    ) -> Result<f64> {
        for entry in fs::read_dir(directory)? {
            let path = entry?.path();
            if path.is_file() {
                fs::remove_file(path)?;
            }
        }
        let proxy = DownloadProxy::start()?;
        let download = |format: &str, output: &str| -> Result<()> {
            let mut command = Command::new(
                self.downloader
                    .as_ref()
                    .context("Missing video downloader")?,
            );
            command
                .env("NO_PROXY", "")
                .env("no_proxy", "")
                .args(["--proxy", &proxy.url]);
            command
                .args([
                    "--ignore-config",
                    "--no-plugin-dirs",
                    "--fixup",
                    "never",
                    "--no-playlist",
                    "--no-cache-dir",
                    "--no-progress",
                    "--quiet",
                    "--no-warnings",
                    "--no-part",
                    "--no-continue",
                    "--socket-timeout",
                    "15",
                    "--retries",
                    "1",
                    "--fragment-retries",
                    "1",
                    "--max-filesize",
                    "128M",
                    "--match-filter",
                    "duration <= 600 & !is_live",
                    "--format",
                    format,
                    "--downloader",
                    "native",
                    "--use-extractors",
                    "youtube,imdb",
                    "--output",
                ])
                .arg(directory.join(output))
                .arg("--")
                .arg(&source.url);
            bounded_command(
                command,
                directory,
                Duration::from_secs(90).min(JOB_TIMEOUT.saturating_sub(started.elapsed())),
            )
        };
        download(
            "best[ext=mp4][vcodec^=avc1][height<=720]/bestvideo[ext=mp4][vcodec^=avc1][height<=720]/best[ext=mp4][height<=720]/bestvideo[ext=mp4][height<=720]",
            "source.mp4",
        )?;
        let input = directory.join("source.mp4");
        if !input.is_file() {
            bail!("Provider did not supply a supported MP4 trailer")
        }
        let probe = self.ffprobe.as_ref().context("Missing trailer probe")?;
        let input_probe = probe_media(probe, &input, directory)?;
        video_duration(&input_probe)?;
        let has_audio = media_stream(&input_probe, "audio").is_some();
        let audio = directory.join("audio.m4a");
        if !has_audio {
            download("bestaudio[ext=m4a]", "audio.m4a")?;
        }
        tracing::info!(
            elapsed_ms = started.elapsed().as_millis() as u64,
            "trailer download complete"
        );
        if let Some(key) = job_key {
            set_job_message(key, "Preparing trailer playback…");
        }
        self.prepare_local(
            &input,
            (!has_audio).then_some(audio.as_path()),
            directory,
            started,
        )
    }

    // Downloaded media is already local. Repackage compatible streams instead
    // of decoding and encoding every frame; unknown formats stay on the safe
    // H.264/AAC conversion path. No provider URL reaches FFmpeg or the client.
    fn prepare_local(
        &self,
        input: &Path,
        separate_audio: Option<&Path>,
        directory: &Path,
        started: Instant,
    ) -> Result<f64> {
        let probe = self.ffprobe.as_ref().context("Missing trailer probe")?;
        let input_probe = probe_media(probe, input, directory)?;
        let duration = video_duration(&input_probe)?;
        let audio_probe = match separate_audio {
            Some(audio) => probe_media(probe, audio, directory)?,
            None => input_probe.clone(),
        };
        let copy_video = media_stream(&input_probe, "video").is_some_and(copyable_video);
        let copy_audio = media_stream(&audio_probe, "audio").is_some_and(copyable_audio);
        let convert = |copy_video: bool, copy_audio: bool| -> Result<f64> {
            let mut encode = Command::new(self.ffmpeg.as_ref().context("Missing trailer encoder")?);
            encode
                .args([
                    "-nostdin",
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-y",
                    "-protocol_whitelist",
                    "file,pipe",
                    "-i",
                ])
                .arg(input);
            if let Some(audio) = separate_audio {
                encode
                    .args(["-protocol_whitelist", "file,pipe", "-i"])
                    .arg(audio);
            }
            encode.args([
                "-map",
                "0:v:0",
                "-map",
                if separate_audio.is_some() {
                    "1:a:0"
                } else {
                    "0:a:0"
                },
                "-sn",
                "-dn",
                "-map_metadata",
                "-1",
                "-map_chapters",
                "-1",
            ]);
            if copy_video {
                encode.args(["-c:v", "copy"]);
            } else {
                encode.args([
                    "-vf",
                    "scale=w='min(1280,iw)':h=-2",
                    "-c:v",
                    "libx264",
                    "-preset",
                    "veryfast",
                    "-crf",
                    "23",
                    "-pix_fmt",
                    "yuv420p",
                    "-threads",
                    "2",
                ]);
            }
            if copy_audio {
                encode.args(["-c:a", "copy"]);
            } else {
                encode.args(["-c:a", "aac", "-ac", "2", "-b:a", "128k"]);
            }
            encode
                .args(["-movflags", "+faststart", "-t", "600", "-fs", "134217728"])
                .arg(directory.join("trailer.mp4"));
            bounded_command(
                encode,
                directory,
                Duration::from_secs(120).min(JOB_TIMEOUT.saturating_sub(started.elapsed())),
            )?;
            let output = probe_media(probe, &directory.join("trailer.mp4"), directory)?;
            let actual = video_duration(&output)?;
            if (actual - duration).abs() > 2. || media_stream(&output, "audio").is_none() {
                bail!("Trailer conversion was incomplete")
            }
            Ok(actual)
        };
        let preparation = Instant::now();
        let result = match convert(copy_video, copy_audio) {
            Ok(duration) => Ok(duration),
            Err(error) if copy_video || copy_audio => {
                tracing::debug!(%error, "trailer remux failed; falling back to conversion");
                convert(false, false)
            }
            Err(error) => Err(error),
        };
        tracing::info!(
            copy_video,
            copy_audio,
            elapsed_ms = preparation.elapsed().as_millis() as u64,
            "trailer local preparation finished"
        );
        result
    }
}
fn prefer_verified_sources(
    tvdb: Vec<TrailerSource>,
    tmdb: Vec<TrailerSource>,
) -> Vec<TrailerSource> {
    let mut seen = std::collections::HashSet::new();
    let mut tmdb = tmdb.into_iter();
    let first = tmdb.next().into_iter();
    first
        .chain(tvdb)
        .chain(tmdb)
        .filter(|source| seen.insert(source.url.clone()))
        .collect()
}
fn set_job_message(key: &Path, message: &'static str) {
    if let Some(mut jobs) = JOBS.get().and_then(|jobs| jobs.lock().ok()) {
        if let Some(job) = jobs.get_mut(key) {
            job.message = message;
        }
    }
}
fn media_stream<'a>(probe: &'a Value, kind: &str) -> Option<&'a Value> {
    probe["streams"]
        .as_array()?
        .iter()
        .find(|s| s["codec_type"] == kind)
}
fn copyable_video(stream: &Value) -> bool {
    let size_ok = |key: &str, max: u64| {
        stream[key]
            .as_u64()
            .is_some_and(|n| n > 0 && n <= max && n % 2 == 0)
    };
    let rate = stream["avg_frame_rate"]
        .as_str()
        .and_then(|rate| rate.split_once('/'))
        .and_then(|(n, d)| Some(n.parse::<f64>().ok()? / d.parse::<f64>().ok()?));
    stream["codec_name"] == "h264"
        && stream["pix_fmt"] == "yuv420p"
        && matches!(
            stream["profile"].as_str(),
            Some("Baseline" | "Constrained Baseline" | "Main" | "High")
        )
        && stream["level"].as_u64().is_some_and(|n| n > 0 && n <= 41)
        && size_ok("width", 1280)
        && size_ok("height", 720)
        && rate.is_some_and(|rate| rate.is_finite() && rate > 0. && rate <= 30.)
        && !matches!(
            stream["color_transfer"].as_str(),
            Some("smpte2084" | "arib-std-b67")
        )
        && matches!(
            stream["field_order"].as_str(),
            Some("progressive" | "unknown") | None
        )
}
fn copyable_audio(stream: &Value) -> bool {
    stream["codec_name"] == "aac"
        && stream["profile"] == "LC"
        && stream["channels"]
            .as_u64()
            .is_some_and(|n| (1..=2).contains(&n))
        && stream["sample_rate"]
            .as_str()
            .and_then(|v| v.parse::<u32>().ok())
            .is_some_and(|n| (8000..=48000).contains(&n))
}
fn video_duration(probe: &Value) -> Result<f64> {
    if media_stream(probe, "video").is_none() {
        bail!("Trailer contains no video")
    }
    let duration: f64 = probe["format"]["duration"]
        .as_str()
        .context("Missing trailer duration")?
        .parse()
        .context("Invalid trailer duration")?;
    if !duration.is_finite() || duration <= 0. || duration > MAX_SECONDS {
        bail!("Video is not a trailer-length asset")
    }
    Ok(duration)
}
fn http_client(host: &str) -> Result<reqwest::blocking::Client> {
    let mut builder = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .redirect(if matches!(host, "www.themoviedb.org" | "thetvdb.com") {
            let host = host.to_string();
            reqwest::redirect::Policy::custom(move |attempt| {
                let url = attempt.url();
                if attempt.previous().len() < 3
                    && url.scheme() == "https"
                    && url.host_str() == Some(host.as_str())
                    && url.port().is_none()
                    && url.username().is_empty()
                    && url.password().is_none()
                {
                    attempt.follow()
                } else {
                    attempt.stop()
                }
            })
        } else {
            reqwest::redirect::Policy::none()
        })
        .no_proxy()
        .user_agent("Volt/1.0 trailer metadata");
    let addresses = public_addresses(host)?;
    builder = builder.resolve_to_addrs(host, &addresses);
    Ok(builder.build()?)
}
fn get_text(http: &reqwest::blocking::Client, url: &str, token: Option<&str>) -> Result<String> {
    let mut request = http.get(url);
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let response = request.send()?.error_for_status()?;
    let mut text = String::new();
    response
        .take(4 * 1024 * 1024 + 1)
        .read_to_string(&mut text)?;
    if text.len() > 4 * 1024 * 1024 {
        bail!("Provider response too large")
    }
    Ok(text)
}
fn tmdb_sources(
    http: &reqwest::blocking::Client,
    token: &str,
    identity: &TrailerIdentity,
    language: &str,
) -> Result<Vec<TrailerSource>> {
    let kind = if identity.kind == "movie" {
        "movie"
    } else {
        "tv"
    };
    let mut id = identity.tmdb_id;
    if id.is_none() {
        let (external, namespace) =
            if let Some(imdb) = identity.imdb_id.as_deref().filter(|v| valid_imdb_id(v)) {
                (imdb.to_string(), "imdb_id")
            } else if kind == "tv" {
                (
                    identity.tvdb_id.context("No matching TMDB ID")?.to_string(),
                    "tvdb_id",
                )
            } else {
                bail!("No matching TMDB ID")
            };
        let value: Value = serde_json::from_str(&get_text(
            http,
            &format!("https://api.themoviedb.org/3/find/{external}?external_source={namespace}"),
            Some(token),
        )?)?;
        let results = value[format!("{kind}_results")]
            .as_array()
            .context("No exact provider match")?;
        if results.len() == 1 {
            id = results[0]["id"].as_u64();
        }
    }
    let id = id.context("No exact TMDB identity")?;
    let value: Value = serde_json::from_str(&get_text(
        http,
        &format!("https://api.themoviedb.org/3/{kind}/{id}/videos?language={language}"),
        Some(token),
    )?)?;
    Ok(select_tmdb_sources(&value, language))
}
pub fn select_tmdb_sources(value: &Value, language: &str) -> Vec<TrailerSource> {
    let mut entries: Vec<_> = value["results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| {
            v["type"] == "Trailer"
                && v["official"] == true
                && v["site"] == "YouTube"
                && v["iso_639_1"]
                    .as_str()
                    .is_some_and(|l| normalize_language(l) == normalize_language(language))
        })
        .collect();
    entries.sort_by_key(|v| std::cmp::Reverse(v["published_at"].as_str().unwrap_or("")));
    entries
        .into_iter()
        .filter_map(|v| {
            let key = v["key"].as_str()?;
            if key.len() != 11
                || !key
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
            {
                return None;
            }
            Some(TrailerSource {
                provider: "TMDB".into(),
                url: format!("https://www.youtube.com/watch?v={key}"),
                language: language.into(),
            })
        })
        .collect()
}
fn tvdb_public_sources(html: &str, kind: &str, id: u64, language: &str) -> Vec<TrailerSource> {
    let label = if kind == "movie" {
        "TheTVDB.com Movie ID"
    } else {
        "TheTVDB.com Series ID"
    };
    let Some(identity) = html
        .split(&format!("<strong>{label}</strong>"))
        .nth(1)
        .and_then(|v| v.split("</li>").next())
    else {
        return vec![];
    };
    if !identity.contains(&format!("<span>{id}</span>")) {
        return vec![];
    }
    let expected = match normalize_language(language).as_str() {
        "en" => "English",
        "fr" => "French",
        "de" => "German",
        "es" => "Spanish",
        "ja" => "Japanese",
        "it" => "Italian",
        "pt" => "Portuguese",
        "ko" => "Korean",
        _ => return vec![],
    };
    let Some(section) = html
        .split("<strong>Trailers</strong>")
        .nth(1)
        .and_then(|v| v.split("</li>").next())
    else {
        return vec![];
    };
    section
        .split("<span>")
        .skip(1)
        .filter(|entry| entry.contains(&format!("<small class=\"text-muted\">{expected}</small>")))
        .filter_map(|entry| {
            let url = entry.split("<a href=\"").nth(1)?.split('"').next()?;
            valid_video_url(url).then(|| TrailerSource {
                provider: "TVDB".into(),
                url: url.into(),
                language: language.into(),
            })
        })
        .collect()
}
fn tmdb_public_sources(html: &str, kind: &str, id: u64, language: &str) -> Vec<TrailerSource> {
    // Public /videos pages are filtered by the requested locale. Require the exact
    // canonical title identity and a Trailer card. Prefer verified publishers;
    // older catalog trailers can predate publisher verification.
    // Markup changes fail closed; no search results, clips or arbitrary embeds.
    let canonical = format!("content=\"https://www.themoviedb.org/{kind}/{id}");
    if !html.contains(&(canonical.clone() + "-")) && !html.contains(&(canonical + "\"")) {
        return vec![];
    }
    let Some(panel) = html
        .split("<section class=\"panel video\">")
        .nth(1)
        .and_then(|s| s.split("</section>").next())
    else {
        return vec![];
    };
    let mut sources = Vec::new();
    for card in panel.split("class=\"video card default\"").skip(1) {
        if !card.contains("<h3 class=\"sub\">Trailer ") {
            continue;
        }
        let Some(key) = card
            .split("data-site=\"YouTube\" data-id=\"")
            .nth(1)
            .and_then(|s| s.split('"').next())
        else {
            continue;
        };
        let url = format!("https://www.youtube.com/watch?v={key}");
        if valid_video_url(&url) {
            sources.push((
                !card.contains("glyphicons verify-check"),
                TrailerSource {
                    provider: "TMDB".into(),
                    url,
                    language: language.into(),
                },
            ))
        }
    }
    sources.sort_by_key(|(unverified, _)| *unverified);
    sources.into_iter().map(|(_, source)| source).collect()
}
fn imdb_sources(html: &str, language: &str) -> Vec<TrailerSource> {
    // JSON-LD is structured public metadata, not arbitrary webpage links or protected video URLs.
    let mut sources = Vec::new();
    for script in html.split("<script").skip(1) {
        let Some((attributes, body)) = script.split_once('>') else {
            continue;
        };
        if !attributes.contains("application/ld+json") {
            continue;
        }
        let Some(json) = body.split("</script>").next() else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(json) else {
            continue;
        };
        let video = &value["trailer"];
        if video["@type"] != "VideoObject" {
            continue;
        }
        // IMDb's title locale is not reliable enough to silently select a foreign trailer.
        let Some(supplied) = video["inLanguage"]
            .as_str()
            .or_else(|| value["inLanguage"].as_str())
        else {
            continue;
        };
        if normalize_language(supplied) != normalize_language(language) {
            continue;
        }
        if let Some(url) = video["embedUrl"].as_str().or_else(|| video["url"].as_str()) {
            if valid_video_url(url) {
                sources.push(TrailerSource {
                    provider: "IMDb".into(),
                    url: url.into(),
                    language: language.into(),
                });
            }
        }
    }
    sources
}
pub fn valid_video_url(value: &str) -> bool {
    let Ok(url) = url::Url::parse(value) else {
        return false;
    };
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.fragment().is_some()
    {
        return false;
    }
    match url.host_str() {
        Some("www.youtube.com" | "youtube.com") => {
            url.path() == "/watch"
                && url.query_pairs().count() == 1
                && url.query_pairs().any(|(k, v)| {
                    k == "v"
                        && v.len() == 11
                        && v.bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
                })
        }
        Some("www.imdb.com" | "imdb.com") => {
            let segments: Vec<_> = url.path().trim_matches('/').split('/').collect();
            url.query().is_none()
                && segments.len() == 2
                && segments[0] == "video"
                && segments[1]
                    .strip_prefix("vi")
                    .is_some_and(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
        }
        _ => false,
    }
}
fn valid_imdb_id(id: &str) -> bool {
    id.strip_prefix("tt")
        .is_some_and(|s| s.len() >= 5 && s.len() <= 12 && s.bytes().all(|c| c.is_ascii_digit()))
}
pub fn normalize_language(language: &str) -> String {
    match language.split(['-', '_']).next().unwrap_or("en") {
        "eng" => "en",
        "fra" | "fre" => "fr",
        "deu" | "ger" => "de",
        "spa" => "es",
        "jpn" => "ja",
        value => value,
    }
    .into()
}
fn bounded_command(mut command: Command, directory: &Path, timeout: Duration) -> Result<()> {
    let stderr_path = directory.join("tool-errors.txt");
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(fs::File::create(&stderr_path)?);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = command.spawn().context("Unable to start trailer tool")?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                bail!(
                    "Trailer tool could not process this provider video: {}",
                    fs::read_to_string(&stderr_path)
                        .unwrap_or_default()
                        .chars()
                        .take(2048)
                        .collect::<String>()
                )
            };
            return Ok(());
        }
        let size: u64 = fs::read_dir(directory)?
            .filter_map(Result::ok)
            .filter_map(|e| e.metadata().ok())
            .map(|m| m.len())
            .sum();
        if start.elapsed() > timeout || size > MAX_BYTES {
            let _ = child.kill();
            let _ = child.wait();
            bail!("Trailer processing limit reached")
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
fn probe_media(probe: &Path, input: &Path, directory: &Path) -> Result<Value> {
    let output = directory.join("probe.json");
    let mut command = Command::new(probe);
    command
        .args([
            "-v",
            "error",
            "-protocol_whitelist",
            "file,pipe",
            "-show_entries",
            "format=duration:stream=codec_type,codec_name,profile,level,pix_fmt,width,height,avg_frame_rate,color_transfer,field_order,channels,sample_rate",
            "-of",
            "json",
        ])
        .arg(input)
        .stdin(Stdio::null())
        .stdout(fs::File::create(&output)?)
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = command.spawn()?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                bail!("Invalid trailer video")
            };
            break;
        }
        if start.elapsed() > Duration::from_secs(10) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("Trailer probe timed out")
        };
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(serde_json::from_slice(&fs::read(output)?)?)
}

/// The downloader's every HTTPS request (including redirects and extracted CDN URLs)
/// crosses this proxy. It only connects to approved public provider hosts, using
/// the validated IP directly so DNS cannot change between checking and connecting.
struct DownloadProxy {
    url: String,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}
impl Drop for DownloadProxy {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Release);
    }
}
impl DownloadProxy {
    fn start() -> Result<Self> {
        use std::net::TcpListener;
        use std::sync::{
            Arc,
            atomic::{AtomicBool, AtomicUsize, Ordering},
        };
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let url = format!("http://{}", listener.local_addr()?);
        let stop = Arc::new(AtomicBool::new(false));
        let ended = stop.clone();
        let active = Arc::new(AtomicUsize::new(0));
        std::thread::Builder::new()
            .name("volt-trailer-proxy".into())
            .spawn(move || {
                while !ended.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            if active.load(Ordering::Acquire) >= 12 {
                                continue;
                            }
                            active.fetch_add(1, Ordering::AcqRel);
                            let count = active.clone();
                            if std::thread::Builder::new()
                                .name("volt-trailer-connect".into())
                                .spawn(move || {
                                    let result = proxy_connect(stream);
                                    #[cfg(test)]
                                    if let Err(error) = &result {
                                        eprintln!("Trailer proxy rejected/failed: {error:#}");
                                    }
                                    let _ = result;
                                    count.fetch_sub(1, Ordering::AcqRel);
                                })
                                .is_err()
                            {
                                active.fetch_sub(1, Ordering::AcqRel);
                            }
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(25))
                        }
                        Err(_) => break,
                    }
                }
            })?;
        Ok(Self { url, stop })
    }
}
fn allowed_download_host(host: &str) -> bool {
    matches!(
        host,
        "youtube.com"
            | "www.youtube.com"
            | "youtubei.googleapis.com"
            | "youtubei.youtube.com"
            | "m.youtube.com"
            | "www.imdb.com"
            | "imdb.com"
    ) || [
        ".googlevideo.com",
        ".ytimg.com",
        ".media-imdb.com",
        ".media-amazon.com",
    ]
    .iter()
    .any(|suffix| host.ends_with(suffix))
}
fn public_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(ip) => {
            let o = ip.octets();
            !ip.is_private()
                && !ip.is_loopback()
                && !ip.is_link_local()
                && !ip.is_broadcast()
                && !ip.is_documentation()
                && !ip.is_unspecified()
                && !ip.is_multicast()
                && o[0] != 0
                && o[0] < 224
                && !(o[0] == 100 && (64..=127).contains(&o[1]))
                && !(o[0] == 198 && (o[1] == 18 || o[1] == 19))
        }
        std::net::IpAddr::V6(ip) => {
            if let Some(ip) = ip.to_ipv4_mapped() {
                return public_ip(ip.into());
            }
            let s = ip.segments();
            (s[0] & 0xe000) == 0x2000
                && s[0] != 0x2002
                && !(s[0] == 0x2001 && (s[1] == 0xdb8 || s[1] < 0x200))
        }
    }
}
fn public_addresses(host: &str) -> Result<Vec<std::net::SocketAddr>> {
    use std::net::ToSocketAddrs;
    let addresses: Vec<_> = (host, 443).to_socket_addrs()?.collect();
    if addresses.is_empty() || addresses.iter().any(|addr| !public_ip(addr.ip())) {
        bail!("Provider resolved to a non-public address")
    }
    Ok(addresses)
}
fn proxy_connect(local: std::net::TcpStream) -> Result<()> {
    proxy_connect_with(local, public_addresses)
}
fn proxy_connect_with<F>(mut local: std::net::TcpStream, resolve: F) -> Result<()>
where
    F: FnOnce(&str) -> Result<Vec<std::net::SocketAddr>>,
{
    use std::{
        io::Write,
        net::{Shutdown, TcpStream},
    };
    // Windows accepted sockets inherit the listener's nonblocking mode.
    local.set_nonblocking(false)?;
    local.set_read_timeout(Some(Duration::from_secs(20)))?;
    local.set_write_timeout(Some(Duration::from_secs(20)))?;
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while head.len() < 8192 && !head.ends_with(b"\r\n\r\n") {
        local.read_exact(&mut byte)?;
        head.push(byte[0]);
    }
    let request = std::str::from_utf8(&head)?;
    let words: Vec<_> = request
        .lines()
        .next()
        .unwrap_or("")
        .split_whitespace()
        .collect();
    if words.len() != 3 || words[0] != "CONNECT" {
        bail!("Only HTTPS provider traffic is allowed")
    }
    let authority = words[1];
    let host = authority
        .strip_suffix(":443")
        .context("Only HTTPS port 443 is allowed")?;
    if !allowed_download_host(host) {
        bail!("Unapproved video origin: {host}")
    }
    let remote = resolve(host)?
        .into_iter()
        .find_map(|address| TcpStream::connect_timeout(&address, Duration::from_secs(10)).ok())
        .context("Unable to connect to video provider")?;
    remote.set_read_timeout(Some(Duration::from_secs(30)))?;
    remote.set_write_timeout(Some(Duration::from_secs(30)))?;
    local.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")?;
    let mut left = local.try_clone()?;
    let mut right = remote.try_clone()?;
    let writer = std::thread::spawn(move || {
        let _ = std::io::copy(&mut left, &mut right);
        let _ = right.shutdown(Shutdown::Both);
    });
    let mut remote = remote;
    let _ = std::io::copy(&mut remote, &mut local);
    let _ = local.shutdown(Shutdown::Both);
    let _ = writer.join();
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tvdb_checks_exact_identity_and_individual_video_language() {
        let html = r#"<strong>TheTVDB.com Movie ID</strong><span>795</span></li><strong>Trailers</strong><span><small class="text-muted">Spanish</small><a href="https://www.youtube.com/watch?v=spanish0001">Trailer</a></span><span><small class="text-muted">English</small><a href="https://www.youtube.com/watch?v=abcdefghijk">Trailer</a></span></li>"#;
        let selected = tvdb_public_sources(html, "movie", 795, "eng");
        assert_eq!(selected.len(), 1);
        assert!(selected[0].url.ends_with("abcdefghijk"));
        assert!(tvdb_public_sources(html, "movie", 796, "en").is_empty());
        assert!(tvdb_public_sources(html, "series", 795, "en").is_empty());
        assert!(tvdb_public_sources(html, "movie", 795, "fr").is_empty());
    }
    #[test]
    fn tmdb_public_prefers_verified_publishers_and_rejects_wrong_identity_and_clips() {
        let html = r#"<meta property="og:url" content="https://www.themoviedb.org/movie/35-test"><section class="panel video"><div class="video card default"><a data-site="YouTube" data-id="abcdefghijk"></a><h3 class="sub">Trailer &#x02022; 2m</h3><span class="glyphicons verify-check"></span></div><div class="video card default"><a data-site="YouTube" data-id="12345678901"></a><h3 class="sub">Trailer &#x02022; 2m</h3></div><div class="video card default"><a data-site="YouTube" data-id="qwertyuiopa"></a><h3 class="sub">Clip &#x02022; 2m</h3><span class="glyphicons verify-check"></span></div></section>"#;
        let selected = tmdb_public_sources(html, "movie", 35, "en");
        assert_eq!(selected.len(), 2);
        assert!(selected[0].url.ends_with("abcdefghijk"));
        assert!(selected[1].url.ends_with("12345678901"));
        assert!(tmdb_public_sources(html, "movie", 350, "en").is_empty());
    }
    #[test]
    fn private_networks_and_similar_provider_domains_are_rejected() {
        for ip in [
            "127.0.0.1",
            "10.2.3.4",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "198.18.0.1",
            "224.0.0.1",
            "::1",
            "fe80::1",
            "fc00::1",
            "::ffff:127.0.0.1",
            "2001:db8::1",
        ] {
            assert!(!public_ip(ip.parse().unwrap()), "{ip}")
        }
        assert!(public_ip("8.8.8.8".parse().unwrap()));
        assert!(public_ip("2606:4700:4700::1111".parse().unwrap()));
        for host in [
            "localhost",
            "127.0.0.1",
            "youtube.com.evil.org",
            "www.youtube.com@127.0.0.1",
            "imdb.com:80",
            "googlevideo.com.evil.test",
        ] {
            assert!(!allowed_download_host(host), "{host}")
        }
        assert!(allowed_download_host("rr1.googlevideo.com"));
    }
    #[test]
    fn proxy_rejects_http_and_unapproved_connect_without_upstream_access() {
        use std::io::{Read, Write};
        for request in [
            "GET http://127.0.0.1/ HTTP/1.1\r\n\r\n",
            "CONNECT localhost:443 HTTP/1.1\r\n\r\n",
            "CONNECT www.youtube.com:80 HTTP/1.1\r\n\r\n",
            "CONNECT [::1]:443 HTTP/1.1\r\n\r\n",
            "CONNECT www.youtube.com@127.0.0.1:443 HTTP/1.1\r\n\r\n",
        ] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let server = std::thread::spawn(move || {
                let (stream, _) = listener.accept().unwrap();
                assert!(proxy_connect(stream).is_err());
            });
            let mut client = std::net::TcpStream::connect(address).unwrap();
            client.write_all(request.as_bytes()).unwrap();
            let mut body = Vec::new();
            client.read_to_end(&mut body).unwrap();
            assert!(body.is_empty());
            server.join().unwrap();
        }
    }
    #[test]
    fn accepted_nonblocking_socket_tunnels_using_one_pinned_resolution() {
        use std::{
            io::{Read, Write},
            net::{Shutdown, TcpListener, TcpStream},
        };
        let upstream = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = upstream.local_addr().unwrap();
        let upstream_thread = std::thread::spawn(move || {
            let (mut stream, _) = upstream.accept().unwrap();
            let mut input = [0; 4];
            stream.read_exact(&mut input).unwrap();
            assert_eq!(&input, b"ping");
            stream.write_all(b"pong").unwrap();
            stream.shutdown(Shutdown::Write).unwrap();
        });
        let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
        proxy.set_nonblocking(true).unwrap();
        let mut client = TcpStream::connect(proxy.local_addr().unwrap()).unwrap();
        // Windows can complete connect before nonblocking accept is ready.
        // Keep the accepted-socket mode under test, but wait for readiness.
        let accepting = Instant::now();
        let accepted = loop {
            match proxy.accept() {
                Ok((stream, _)) => break stream,
                Err(error)
                    if error.kind() == std::io::ErrorKind::WouldBlock
                        && accepting.elapsed() < Duration::from_secs(2) =>
                {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(error) => panic!("proxy did not accept test connection: {error}"),
            }
        };
        let worker = std::thread::spawn(move || {
            proxy_connect_with(accepted, |host| {
                assert_eq!(host, "www.youtube.com");
                Ok(vec![address])
            })
            .unwrap()
        });
        client
            .write_all(b"CONNECT www.youtube.com:443 HTTP/1.1\r\nHost: www.youtube.com\r\n\r\n")
            .unwrap();
        let mut head = Vec::new();
        let mut byte = [0];
        while !head.ends_with(b"\r\n\r\n") {
            client.read_exact(&mut byte).unwrap();
            head.push(byte[0]);
        }
        assert!(head.starts_with(b"HTTP/1.1 200"));
        client.write_all(b"ping").unwrap();
        let mut reply = [0; 4];
        client.read_exact(&mut reply).unwrap();
        assert_eq!(&reply, b"pong");
        client.shutdown(Shutdown::Both).unwrap();
        worker.join().unwrap();
        upstream_thread.join().unwrap();
    }

    #[test]
    fn cache_identity_includes_title_language_and_candidate() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = AppConfig::default();
        config.database_path = dir.path().join("volt.sqlite3");
        let cache = TrailerCache::new(&config);
        let mut identity = TrailerIdentity {
            kind: "movie".into(),
            title: "One".into(),
            language: "en".into(),
            imdb_id: None,
            tmdb_id: None,
            tvdb_id: None,
            candidates: vec![],
        };
        let first = cache.key(&identity);
        identity.title = "Two".into();
        assert_ne!(cache.key(&identity), first);
        let second = cache.key(&identity);
        identity.language = "fr".into();
        assert_ne!(cache.key(&identity), second);
    }
    #[test]
    #[ignore = "Explicit public provider download; requires FFmpeg, FFprobe and yt-dlp"]
    fn official_trailer_end_to_end() {
        let root = std::env::var_os("VOLT_TRAILER_TEST_ROOT")
            .map(PathBuf::from)
            .expect("set isolated trailer test folder");
        fs::create_dir_all(&root).unwrap();
        let mut config = AppConfig::default();
        config.database_path = root.join("test.sqlite3");
        config.media_ffmpeg_path = Some(PathBuf::from(
            r"C:\Program Files\Jellyfin\Server\ffmpeg.exe",
        ));
        config.media_ffprobe_path = Some(PathBuf::from(
            r"C:\Program Files\Jellyfin\Server\ffprobe.exe",
        ));
        let cache = TrailerCache::new(&config);
        let identity = TrailerIdentity {
            kind: "movie".into(),
            title: "The Simpsons Movie".into(),
            language: "en".into(),
            imdb_id: Some("tt0462538".into()),
            tmdb_id: Some(35),
            tvdb_id: Some(795),
            candidates: vec![],
        };
        let destination = cache.key(&identity);
        let started = Instant::now();
        cache.resolve(&identity, &destination).unwrap();
        println!(
            "cold preparation elapsed_ms={}",
            started.elapsed().as_millis()
        );
        let manifest = TrailerCache::ready(&destination).unwrap();
        assert!(manifest.duration_seconds > 30.);
        assert_eq!(cache.request(identity).state, "READY");
    }
    #[test]
    fn rejects_arbitrary_origins_and_url_confusion() {
        for url in [
            "http://127.0.0.1/a",
            "https://youtube.com.evil.test/watch?v=abcdefghijk",
            "https://www.youtube.com@127.0.0.1/watch?v=abcdefghijk",
            "https://www.youtube.com/watch?v=abcdefghijk&list=evil",
            "file:///movie.mkv",
            "https://www.imdb.com/title/tt1234567/",
            "https://www.imdb.com/video/vi1/../title",
            "https://www.youtube.com:444/watch?v=abcdefghijk",
        ] {
            assert!(!valid_video_url(url), "{url}")
        }
        assert!(valid_video_url(
            "https://www.youtube.com/watch?v=abcdefghijk"
        ));
        assert!(valid_video_url("https://www.imdb.com/video/vi1234567/"));
    }
    #[test]
    fn exact_official_language_trailers_only() {
        let value = json!({"results":[{"type":"Trailer","official":true,"site":"YouTube","iso_639_1":"en","key":"abcdefghijk"},{"type":"Clip","official":true,"site":"YouTube","iso_639_1":"en","key":"12345678901"},{"type":"Trailer","official":true,"site":"YouTube","iso_639_1":"fr","key":"12345678901"},{"type":"Trailer","official":false,"site":"YouTube","iso_639_1":"en","key":"12345678901"}]});
        assert_eq!(select_tmdb_sources(&value, "eng").len(), 1);
    }
    #[test]
    fn imdb_selects_structured_trailer_never_random_embeds() {
        let html = r#"<script type="application/ld+json">{"trailer":{"@type":"VideoObject","embedUrl":"https://www.imdb.com/video/vi12345/","inLanguage":"en"}}</script><a href="https://www.imdb.com/video/vi99/">clip</a>"#;
        assert_eq!(imdb_sources(html, "en").len(), 1);
        assert!(imdb_sources(html, "fr").is_empty());
    }
    fn compatible_video() -> Value {
        json!({"codec_type":"video","codec_name":"h264","pix_fmt":"yuv420p",
            "profile":"High","level":31,"width":1280,"height":720,
            "avg_frame_rate":"30000/1001","field_order":"progressive"})
    }
    #[test]
    fn remux_requires_known_portable_video_and_audio() {
        let video = compatible_video();
        assert!(copyable_video(&video));
        for (key, value) in [
            ("codec_name", json!("hevc")),
            ("pix_fmt", json!("yuv420p10le")),
            ("profile", json!("High 10")),
            ("level", json!(51)),
            ("width", json!(1920)),
            ("height", json!(1080)),
            ("width", json!(1279)),
            ("avg_frame_rate", json!("60/1")),
            ("avg_frame_rate", json!("1/0")),
            ("avg_frame_rate", json!("0/0")),
            ("color_transfer", json!("smpte2084")),
            ("field_order", json!("tt")),
            ("width", Value::Null),
        ] {
            let mut bad = video.clone();
            bad[key] = value;
            assert!(!copyable_video(&bad), "unexpected copy for {key}");
        }
        assert!(!copyable_video(&json!({})));
        let audio = json!({"codec_type":"audio","codec_name":"aac","profile":"LC","channels":2,"sample_rate":"48000"});
        assert!(copyable_audio(&audio));
        for (key, value) in [
            ("codec_name", json!("opus")),
            ("profile", json!("HE-AAC")),
            ("channels", json!(6)),
            ("sample_rate", json!("96000")),
            ("channels", Value::Null),
        ] {
            let mut bad = audio.clone();
            bad[key] = value;
            assert!(!copyable_audio(&bad));
        }
        assert!(!copyable_audio(&json!({})));
    }
    #[test]
    fn independent_catalogs_supply_fallbacks_and_deduplicate_videos() {
        let source = |provider: &str, key: &str| TrailerSource {
            provider: provider.into(),
            url: format!("https://www.youtube.com/watch?v={key}"),
            language: "en".into(),
        };
        let result = prefer_verified_sources(
            vec![
                source("TVDB", "known-first"),
                source("TVDB", "known-second"),
            ],
            vec![
                source("TMDB", "independent"),
                source("TMDB", "known-second"),
            ],
        );
        assert_eq!(result.len(), 3);
        assert!(result[0].url.ends_with("independent"));
        assert!(result[1].url.ends_with("known-first"));
        assert!(result[2].url.ends_with("known-second"));
        assert_eq!(
            prefer_verified_sources(vec![], vec![source("TMDB", "independent")]).len(),
            1
        );
    }
    #[test]
    fn persisted_unavailability_prevents_restart_retry_storms_but_ready_cache_wins() {
        let dir = tempfile::tempdir().unwrap();
        let config = AppConfig {
            database_path: dir.path().join("volt.sqlite3"),
            ..AppConfig::default()
        };
        let cache = TrailerCache::new(&config);
        let identity = TrailerIdentity {
            kind: "movie".into(),
            title: "No trailer".into(),
            language: "en".into(),
            imdb_id: Some("tt1234567".into()),
            tmdb_id: None,
            tvdb_id: None,
            candidates: vec![],
        };
        let key = cache.key(&identity);
        fs::create_dir_all(&cache.root).unwrap();
        fs::write(TrailerCache::failure_path(&key), b"{}").unwrap();
        assert!(TrailerCache::failure_is_recent(
            &key,
            BACKGROUND_RETRY_AFTER
        ));
        assert!(!TrailerCache::failure_is_recent(&key, Duration::ZERO));
        assert_eq!(
            TrailerCache::new(&config).request(identity.clone()).state,
            "UNAVAILABLE"
        );
        fs::create_dir_all(&key).unwrap();
        fs::write(key.join("trailer.mp4"), b"local").unwrap();
        fs::write(
            key.join("complete.json"),
            serde_json::to_vec(&TrailerManifest {
                title: identity.title.clone(),
                source: TrailerSource {
                    provider: "TMDB".into(),
                    url: "https://www.youtube.com/watch?v=abcdefghijk".into(),
                    language: "en".into(),
                },
                bytes: 5,
                duration_seconds: 90.,
            })
            .unwrap(),
        )
        .unwrap();
        assert_eq!(cache.warm(identity).state, "READY");
    }
    #[test]
    #[ignore = "Downloads two independently matched TMDB trailers into an isolated test cache"]
    fn independent_tmdb_trailers_end_to_end() {
        let root = PathBuf::from(
            std::env::var_os("VOLT_TRAILER_TEST_ROOT").expect("isolated test folder"),
        );
        fs::create_dir_all(&root).unwrap();
        let config = AppConfig {
            database_path: root.join("test.sqlite3"),
            media_ffmpeg_path: Some(PathBuf::from(
                r"C:\Program Files\Jellyfin\Server\ffmpeg.exe",
            )),
            media_ffprobe_path: Some(PathBuf::from(
                r"C:\Program Files\Jellyfin\Server\ffprobe.exe",
            )),
            ..AppConfig::default()
        };
        let cache = TrailerCache::new(&config);
        for (title, tmdb, tvdb) in [("Grown Ups", 38365, 1509), ("Role Models", 15373, 4994)] {
            let identity = TrailerIdentity {
                kind: "movie".into(),
                title: title.into(),
                language: "en".into(),
                imdb_id: None,
                tmdb_id: Some(tmdb),
                tvdb_id: Some(tvdb),
                candidates: vec![],
            };
            let key = cache.key(&identity);
            let started = Instant::now();
            cache.resolve(&identity, &key).unwrap();
            let manifest = TrailerCache::ready(&key).unwrap();
            assert!(manifest.duration_seconds > 30.);
            assert_eq!(manifest.source.provider, "TMDB");
            assert_eq!(manifest.source.language, "en");
            println!(
                "{title}: fresh preparation {} ms, {} seconds",
                started.elapsed().as_millis(),
                manifest.duration_seconds
            );
        }
    }
    #[test]
    fn duration_rejects_invalid_and_unbounded_media() {
        for value in ["NaN", "inf", "-1", "0", "601"] {
            assert!(
                video_duration(
                    &json!({"streams":[compatible_video()],"format":{"duration":value}})
                )
                .is_err()
            );
        }
        assert!(video_duration(&json!({"streams":[],"format":{"duration":"30"}})).is_err());
        assert_eq!(
            video_duration(&json!({"streams":[compatible_video()],"format":{"duration":"30.5"}}))
                .unwrap(),
            30.5
        );
    }

    #[test]
    #[ignore = "Local FFmpeg integration/benchmark; set VOLT_TRAILER_BENCH_INPUT and tool paths"]
    fn local_trailer_fast_path_benchmark() {
        let input =
            PathBuf::from(std::env::var_os("VOLT_TRAILER_BENCH_INPUT").expect("benchmark input"));
        let root =
            PathBuf::from(std::env::var_os("VOLT_TRAILER_TEST_ROOT").expect("isolated test root"));
        fs::create_dir_all(&root).unwrap();
        let work = tempfile::tempdir_in(&root).unwrap();
        let mut config = AppConfig::default();
        config.database_path = work.path().join("test.sqlite3");
        config.media_ffmpeg_path = Some(PathBuf::from(
            std::env::var_os("VOLT_MEDIA_FFMPEG_PATH").expect("ffmpeg"),
        ));
        config.media_ffprobe_path = Some(PathBuf::from(
            std::env::var_os("VOLT_MEDIA_FFPROBE_PATH").expect("ffprobe"),
        ));
        let cache = TrailerCache::new(&config);
        let ffmpeg = cache.ffmpeg.as_ref().unwrap();
        let ffprobe = cache.ffprobe.as_ref().unwrap();
        let hash_video = |input: &Path, name: &str| {
            let output = work.path().join(name);
            let mut command = Command::new(ffmpeg);
            command
                .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-i"])
                .arg(input)
                .args(["-map", "0:v:0", "-c", "copy", "-f", "hash"])
                .arg(&output);
            bounded_command(command, work.path(), Duration::from_secs(20)).unwrap();
            fs::read_to_string(output).unwrap()
        };
        let source_hash = hash_video(&input, "source.sha256");
        let begin = Instant::now();
        let fast_duration = cache
            .prepare_local(&input, None, work.path(), Instant::now())
            .unwrap();
        let fast_ms = begin.elapsed().as_millis();
        assert_eq!(
            hash_video(&work.path().join("trailer.mp4"), "fast.sha256"),
            source_hash,
            "compatible video must not be re-encoded"
        );
        let baseline = work.path().join("baseline.mp4");
        let mut command = Command::new(ffmpeg);
        command
            .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-i"])
            .arg(&input)
            .args([
                "-map",
                "0:v:0",
                "-map",
                "0:a:0",
                "-sn",
                "-dn",
                "-map_metadata",
                "-1",
                "-vf",
                "scale=w='min(1280,iw)':h=-2",
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-crf",
                "23",
                "-pix_fmt",
                "yuv420p",
                "-threads",
                "2",
                "-c:a",
                "aac",
                "-ac",
                "2",
                "-b:a",
                "128k",
                "-movflags",
                "+faststart",
            ])
            .arg(&baseline);
        let begin = Instant::now();
        bounded_command(command, work.path(), Duration::from_secs(120)).unwrap();
        let baseline_ms = begin.elapsed().as_millis();
        let baseline_duration =
            video_duration(&probe_media(ffprobe, &baseline, work.path()).unwrap()).unwrap();
        assert!((baseline_duration - fast_duration).abs() < 1.);
        println!(
            "TRAILER_BENCH fast_ms={fast_ms} baseline_encode_ms={baseline_ms} duration={fast_duration} video_packets_identical=true"
        );

        // A genuinely incompatible video/audio fixture must still be converted.
        let legacy = work.path().join("legacy.mp4");
        let mut command = Command::new(ffmpeg);
        command
            .args([
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x180:rate=24",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=44100",
                "-t",
                "2",
                "-c:v",
                "mpeg4",
                "-c:a",
                "mp3",
            ])
            .arg(&legacy);
        bounded_command(command, work.path(), Duration::from_secs(20)).unwrap();
        cache
            .prepare_local(&legacy, None, work.path(), Instant::now())
            .unwrap();
        let converted =
            probe_media(ffprobe, &work.path().join("trailer.mp4"), work.path()).unwrap();
        assert_eq!(
            media_stream(&converted, "video").unwrap()["codec_name"],
            "h264"
        );
        assert_eq!(
            media_stream(&converted, "video").unwrap()["pix_fmt"],
            "yuv420p"
        );
        assert_eq!(
            media_stream(&converted, "audio").unwrap()["codec_name"],
            "aac"
        );
        assert_eq!(media_stream(&converted, "audio").unwrap()["channels"], 2);
        // Separate downloaded audio is packaged locally with the same safeguards.
        let video_only = work.path().join("video-only.mp4");
        let audio_only = work.path().join("audio-only.m4a");
        for (destination, stream) in [(&video_only, "0:v:0"), (&audio_only, "0:a:0")] {
            let mut command = Command::new(ffmpeg);
            command
                .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-i"])
                .arg(&input)
                .args(["-map", stream, "-c", "copy"])
                .arg(destination);
            bounded_command(command, work.path(), Duration::from_secs(20)).unwrap();
        }
        cache
            .prepare_local(&video_only, Some(&audio_only), work.path(), Instant::now())
            .unwrap();
        assert_eq!(
            hash_video(&work.path().join("trailer.mp4"), "separate.sha256"),
            source_hash
        );
        assert!(
            media_stream(
                &probe_media(ffprobe, &work.path().join("trailer.mp4"), work.path()).unwrap(),
                "audio"
            )
            .is_some()
        );
    }

    #[test]
    #[ignore = "Explicit verified public trailer download; requires FFmpeg, FFprobe and yt-dlp"]
    fn hangover_cold_trailer_benchmark() {
        let root =
            PathBuf::from(std::env::var_os("VOLT_TRAILER_TEST_ROOT").expect("isolated test root"));
        fs::create_dir_all(&root).unwrap();
        let work = tempfile::tempdir_in(&root).unwrap();
        let mut config = AppConfig::default();
        config.database_path = work.path().join("test.sqlite3");
        config.media_ffmpeg_path = Some(PathBuf::from(
            std::env::var_os("VOLT_MEDIA_FFMPEG_PATH").unwrap(),
        ));
        config.media_ffprobe_path = Some(PathBuf::from(
            std::env::var_os("VOLT_MEDIA_FFPROBE_PATH").unwrap(),
        ));
        let cache = TrailerCache::new(&config);
        // Exact source recorded by the live title's validated TVDB manifest.
        let source = TrailerSource {
            provider: "TVDB".into(),
            language: "en".into(),
            url: "https://www.youtube.com/watch?v=KLAkxSjs8ZY".into(),
        };
        let begin = Instant::now();
        let duration = cache
            .download_encode(&source, work.path(), begin, None)
            .unwrap();
        let cold_ms = begin.elapsed().as_millis();
        let output = probe_media(
            cache.ffprobe.as_ref().unwrap(),
            &work.path().join("trailer.mp4"),
            work.path(),
        )
        .unwrap();
        assert!(media_stream(&output, "video").is_some_and(copyable_video));
        assert!(media_stream(&output, "audio").is_some_and(copyable_audio));
        assert!(duration > 100. && duration < 140.);
        println!("TRAILER_COLD download_and_prepare_ms={cold_ms} duration={duration}");
    }

    #[test]
    fn incomplete_or_changed_files_are_not_ready() {
        let dir = tempfile::tempdir().unwrap();
        assert!(TrailerCache::ready(dir.path()).is_none());
        fs::write(dir.path().join("trailer.mp4"), [1, 2, 3]).unwrap();
        let manifest = TrailerManifest {
            source: TrailerSource {
                provider: "TMDB".into(),
                url: "https://www.youtube.com/watch?v=abcdefghijk".into(),
                language: "en".into(),
            },
            title: "Test".into(),
            duration_seconds: 30.,
            bytes: 3,
        };
        fs::write(
            dir.path().join("complete.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        assert!(TrailerCache::ready(dir.path()).is_some());
        fs::write(dir.path().join("trailer.mp4"), [1]).unwrap();
        assert!(TrailerCache::ready(dir.path()).is_none());
    }
}
