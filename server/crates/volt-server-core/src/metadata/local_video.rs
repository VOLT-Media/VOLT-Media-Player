use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use chrono::{Datelike, NaiveDate};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use volt_model::identity::ids::MediaSourceId;
use volt_model::library::MediaSourceSummary;

use crate::config::AppConfig;
use crate::media_runtime::process::{resolve_tool_path, run_command_with_timeout};

#[derive(Debug, Clone)]
pub struct LocalVideoMetadata {
    root: PathBuf,
    ffmpeg: Option<PathBuf>,
    ffprobe: Option<PathBuf>,
}

#[derive(Default, Deserialize)]
pub(crate) struct DownloadInfo {
    pub title: Option<String>,
    pub channel: Option<String>,
    pub uploader: Option<String>,
    /// yt-dlp channel identity, used to find the channel picture.
    pub channel_id: Option<String>,
    pub channel_url: Option<String>,
    pub uploader_url: Option<String>,
    pub description: Option<String>,
    upload_date: Option<String>,
    /// A date tag embedded in the file. Kept apart from `upload_date` so that it never changes
    /// the release year, which identifies the title (and its watch history).
    #[serde(skip)]
    tagged_date: Option<String>,
}

impl DownloadInfo {
    /// The upload date, from yt-dlp's `20250615` form or an embedded `2025-06-15` tag.
    pub(crate) fn release_date(&self) -> Option<NaiveDate> {
        parse_date(self.upload_date.as_deref()).or_else(|| parse_date(self.tagged_date.as_deref()))
    }

    pub(super) fn release_year(&self) -> Option<u16> {
        u16::try_from(parse_date(self.upload_date.as_deref())?.year()).ok()
    }
}

fn parse_date(value: Option<&str>) -> Option<NaiveDate> {
    let value = value?.trim();
    NaiveDate::parse_from_str(value, "%Y%m%d")
        .ok()
        .or_else(|| NaiveDate::parse_from_str(value.get(..10)?, "%Y-%m-%d").ok())
}

impl LocalVideoMetadata {
    pub fn new(config: &AppConfig) -> Self {
        Self {
            root: thumbnail_root(config),
            ffmpeg: resolve_tool_path(config, "ffmpeg", config.media_ffmpeg_path.as_deref()).path,
            ffprobe: resolve_tool_path(config, "ffprobe", config.media_ffprobe_path.as_deref())
                .path,
        }
    }

    pub(crate) fn download_info(&self, path: &str) -> DownloadInfo {
        let mut info = read_sidecar(Path::new(path)).unwrap_or_default();
        if (info.title.is_none()
            || (info.channel.is_none() && info.uploader.is_none())
            || info.upload_date.is_none())
            && let Some(probe) = &self.ffprobe
            && let Ok(output) = run_command_with_timeout(
                probe.as_os_str(),
                &[
                    "-v",
                    "error",
                    "-protocol_whitelist",
                    "file",
                    "-show_entries",
                    "format_tags=title,artist,album_artist,uploader,channel,date,upload_date",
                    "-of",
                    "json",
                    "-i",
                    path,
                ],
                Duration::from_secs(10),
            )
            && output.status.success()
            && let Ok(value) = serde_json::from_slice::<serde_json::Value>(&output.stdout)
            && let Some(tags) = value["format"]["tags"].as_object()
        {
            let tag = |name: &str| {
                tags.iter()
                    .find(|(key, _)| key.eq_ignore_ascii_case(name))
                    .and_then(|(_, value)| value.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            };
            info.title = info.title.or_else(|| tag("title"));
            info.tagged_date = tag("upload_date").or_else(|| tag("date"));
            info.channel = info
                .channel
                .or(info.uploader.take())
                .or_else(|| tag("channel"))
                .or_else(|| tag("uploader"))
                .or_else(|| tag("artist"))
                .or_else(|| tag("album_artist"));
        }
        info.channel = info.channel.or(info.uploader.take());
        info
    }

    pub fn thumbnail(&self, source: &MediaSourceSummary) -> Result<PathBuf> {
        let directory = self.root.join(source.id.to_string());
        let dest = directory.join(signature_name(&source.source_signature_value));
        if !dest.is_file() {
            // Ingest and browse can request the same source concurrently.
            static ENCODERS: [parking_lot::Mutex<()>; 2] =
                [const { parking_lot::Mutex::new(()) }; 2];
            let lane = usize::from(source.id.0.as_bytes()[15]) % ENCODERS.len();
            let _encoder = ENCODERS[lane].lock();
            if dest.is_file() {
                return Ok(dest);
            }
            let encoder = self
                .ffmpeg
                .as_ref()
                .context("local artwork requires ffmpeg")?;
            fs::create_dir_all(&directory)?;
            let tmp = directory.join(format!(".{}.webp", uuid::Uuid::now_v7()));
            let input = Path::new(&source.path);
            let details = source.technical_details.as_ref();
            let encode = |path: &Path, stream: &str, seconds: f64| -> Result<()> {
                let mut command = Command::new(encoder);
                command.args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-y",
                    "-protocol_whitelist",
                    "file",
                ]);
                // Seeking, even to zero, can discard the single MP4 attached-picture packet.
                if seconds > 0.0 {
                    command.arg("-ss").arg(format!("{seconds:.3}"));
                }
                command
                    .arg("-i")
                    .arg(path)
                    .args([
                        "-map",
                        stream,
                        "-frames:v",
                        "1",
                        "-vf",
                        "scale=w=960:h=960:force_original_aspect_ratio=decrease",
                        "-c:v",
                        "libwebp",
                        "-threads",
                        "1",
                    ])
                    .arg(&tmp);
                super::artwork_cache::run_encoder(&mut command)?;
                ensure!(fs::metadata(&tmp)?.len() > 0, "empty local thumbnail");
                Ok(())
            };
            let sidecar = ["webp", "jpg", "jpeg", "png"]
                .into_iter()
                .map(|ext| input.with_extension(ext))
                .filter(|path| fs::symlink_metadata(path).is_ok_and(|m| m.is_file()))
                .any(|path| encode(&path, "0:v:0", 0.0).is_ok());
            let result = (|| -> Result<()> {
                if !sidecar {
                    let cover = details
                        .as_ref()
                        .into_iter()
                        .flat_map(|d| &d.attachment_tracks)
                        .filter(|t| t.attached_picture)
                        .any(|t| encode(input, &format!("0:{}", t.stream_index), 0.0).is_ok());
                    if !cover {
                        let seconds = details
                            .as_ref()
                            .and_then(|d| d.duration_ms)
                            .unwrap_or(0)
                            .min(300_000) as f64
                            / 10_000.0;
                        if seconds == 0.0 || encode(input, "0:V:0", seconds).is_err() {
                            encode(input, "0:V:0", 0.0)?;
                        }
                    }
                }
                match fs::rename(&tmp, &dest) {
                    Err(_) if dest.is_file() => Ok(()),
                    result => Ok(result?),
                }
            })();
            let _ = fs::remove_file(tmp);
            result?;
        }
        Ok(dest)
    }
}

fn read_sidecar(input: &Path) -> Option<DownloadInfo> {
    let path = input.with_extension("info.json");
    let metadata = fs::symlink_metadata(&path).ok()?;
    if !metadata.is_file() || metadata.len() > 16 * 1024 * 1024 {
        return None;
    }
    let data = fs::File::open(path).ok()?.take(16 * 1024 * 1024 + 1);
    serde_json::from_reader(data).ok()
}

fn thumbnail_root(config: &AppConfig) -> PathBuf {
    config
        .database_path
        .parent()
        .unwrap_or(Path::new("data"))
        .join("local-thumbnails")
}

fn signature_name(signature: &str) -> String {
    format!("{:x}.webp", Sha256::digest(signature.as_bytes()))
}

pub fn thumbnail_path(config: &AppConfig, id: MediaSourceId, signature: &str) -> PathBuf {
    thumbnail_root(config)
        .join(id.to_string())
        .join(signature_name(signature))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn youtube_download_uses_matching_sidecar_and_uploader() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("clip-001.S01E02.mkv");
        fs::write(
            path.with_extension("info.json"),
            br#"{"title":"Episode titles are literal","uploader":"Channel","description":"Notes","upload_date":"20250615"}"#,
        )?;
        let local = LocalVideoMetadata {
            root: dir.path().into(),
            ffmpeg: None,
            ffprobe: None,
        };
        let info = local.download_info(path.to_str().unwrap());
        assert_eq!(info.release_year(), Some(2025));
        assert_eq!(info.release_date().map(|d| d.to_string()).as_deref(), Some("2025-06-15"));
        assert_eq!(info.title.as_deref(), Some("Episode titles are literal"));
        assert_eq!(info.channel.as_deref(), Some("Channel"));
        assert_eq!(info.description.as_deref(), Some("Notes"));
        Ok(())
    }

    #[test]
    fn upload_date_reads_yt_dlp_and_embedded_forms() {
        let date = |value: &str| DownloadInfo {
            upload_date: Some(value.into()),
            ..Default::default()
        }
        .release_date()
        .map(|date| date.to_string());
        assert_eq!(date("20250615").as_deref(), Some("2025-06-15"));
        assert_eq!(date("2024-02-29T10:00:00Z").as_deref(), Some("2024-02-29"));
        assert_eq!(date("2025"), None);
        // An embedded tag gives the date but not the year that identifies the title.
        let tagged = DownloadInfo {
            tagged_date: Some("20240101".into()),
            ..Default::default()
        };
        assert_eq!(tagged.release_date().map(|d| d.to_string()).as_deref(), Some("2024-01-01"));
        assert_eq!(tagged.release_year(), None);
    }
}
