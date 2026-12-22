use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use serde::Deserialize;
use volt_model::library::{
    MediaAttachmentTrack, MediaAudioTrack, MediaChapter, MediaSourceTechnicalDetails,
    MediaSubtitleTrack, SubtitleDeliveryKind,
};

use crate::library::probe::port::{MediaSourceProber, MediaToolMissing};

const DEFAULT_FFPROBE_TIMEOUT: Duration = Duration::from_secs(30);
const FFPROBE_POLL_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone)]
pub struct FfprobeMediaSourceProber {
    binary_path: Option<PathBuf>,
    timeout: Duration,
}

impl FfprobeMediaSourceProber {
    pub fn new(binary_path: Option<PathBuf>) -> Self {
        Self::with_timeout(binary_path, DEFAULT_FFPROBE_TIMEOUT)
    }

    pub fn with_timeout(binary_path: Option<PathBuf>, timeout: Duration) -> Self {
        Self {
            binary_path,
            timeout,
        }
    }

    fn binary(&self) -> &std::ffi::OsStr {
        self.binary_path
            .as_deref()
            .map(std::path::Path::as_os_str)
            .unwrap_or_else(|| std::ffi::OsStr::new("ffprobe"))
    }

    fn run_ffprobe(&self, path: &str) -> Result<Output> {
        let mut child = Command::new(self.binary())
            .args([
                "-v",
                "error",
                "-show_format",
                "-show_streams",
                "-show_chapters",
                "-print_format",
                "json",
                "--",
            ])
            .arg(path)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| match error.kind() {
                std::io::ErrorKind::NotFound => anyhow::Error::from(MediaToolMissing),
                _ => error.into(),
            })?;
        // Drain both pipes while the child runs. Waiting for exit before reading
        // deadlocks on files whose streams/chapters exceed the OS pipe capacity.
        let stdout_pipe = child.stdout.take().expect("piped ffprobe stdout");
        let stderr_pipe = child.stderr.take().expect("piped ffprobe stderr");
        let stdout_reader = thread::spawn(move || read_probe_pipe(stdout_pipe, MAX_FFPROBE_STDOUT_BYTES));
        let stderr_reader = thread::spawn(move || read_probe_pipe(stderr_pipe, MAX_FFPROBE_STDERR_BYTES));
        let started_at = Instant::now();

        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) => {}
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err(anyhow::Error::from(error));
                }
            }
            if started_at.elapsed() >= self.timeout {
                let _ = child.kill();
                let _ = child.wait();
                break Err(anyhow::anyhow!(
                    "ffprobe timed out after {} seconds",
                    self.timeout.as_secs_f64()
                ));
            }
            thread::sleep(FFPROBE_POLL_INTERVAL);
        };
        let stdout = stdout_reader
            .join()
            .map_err(|_| anyhow::anyhow!("ffprobe stdout reader panicked"))?;
        let stderr = stderr_reader
            .join()
            .map_err(|_| anyhow::anyhow!("ffprobe stderr reader panicked"))?;
        Ok(Output {
            status: status?,
            stdout: stdout?,
            stderr: stderr?,
        })
    }
}

/// Crafted media can make ffprobe print huge stream or chapter lists; keep at most
/// this much of its output in memory.
const MAX_FFPROBE_STDOUT_BYTES: u64 = 16 * 1024 * 1024;
const MAX_FFPROBE_STDERR_BYTES: u64 = 64 * 1024;

/// Reads up to `limit` bytes. Anything beyond is drained without being kept (so
/// the child never blocks on a full pipe) and the read fails.
fn read_probe_pipe(mut pipe: impl Read, limit: u64) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    (&mut pipe).take(limit).read_to_end(&mut bytes)?;
    if std::io::copy(&mut pipe, &mut std::io::sink())? > 0 {
        return Err(std::io::Error::other(format!(
            "ffprobe output exceeded {limit} bytes"
        )));
    }
    Ok(bytes)
}

impl MediaSourceProber for FfprobeMediaSourceProber {
    fn probe(&self, path: &str) -> Result<MediaSourceTechnicalDetails> {
        let output = self.run_ffprobe(path)?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            bail!("ffprobe failed: {}", stderr.trim());
        }

        let payload: FfprobePayload = serde_json::from_slice(&output.stdout)?;
        Ok(payload.into_technical_details())
    }
}

#[derive(Debug, Deserialize)]
struct FfprobePayload {
    #[serde(default)]
    streams: Vec<FfprobeStream>,
    #[serde(default)]
    chapters: Vec<FfprobeChapter>,
    format: Option<FfprobeFormat>,
}

impl FfprobePayload {
    fn into_technical_details(self) -> MediaSourceTechnicalDetails {
        let mut video_stream = None;
        let mut audio_tracks = Vec::new();
        let mut subtitle_tracks = Vec::new();
        let mut attachment_tracks = Vec::new();

        for stream in self.streams {
            match stream.codec_type.as_deref() {
                Some("video") if stream.is_attached_picture() => {
                    attachment_tracks.push(stream.into_attachment_track())
                }
                Some("video") if video_stream.is_none() => video_stream = Some(stream),
                Some("audio") => audio_tracks.push(stream.into_audio_track()),
                Some("subtitle") => subtitle_tracks.push(stream.into_subtitle_track()),
                Some("attachment") => attachment_tracks.push(stream.into_attachment_track()),
                _ => {}
            }
        }

        let container = self
            .format
            .as_ref()
            .and_then(|format| format.format_name.as_ref())
            .and_then(|format_name| format_name.split(',').next())
            .map(str::to_string);

        MediaSourceTechnicalDetails {
            duration_ms: self
                .format
                .as_ref()
                .and_then(|format| parse_f64(format.duration.as_deref()))
                .map(|seconds| (seconds * 1000.0).round() as u64),
            container,
            video_codec: video_stream
                .as_ref()
                .and_then(|stream| stream.codec_name.clone()),
            video_profile: video_stream
                .as_ref()
                .and_then(|stream| stream.profile.clone()),
            video_level: video_stream
                .as_ref()
                .and_then(|stream| stream.level.filter(|level| *level >= 0))
                .map(|level| level.to_string()),
            video_bit_depth: video_stream
                .as_ref()
                .and_then(|stream| stream.bits_per_raw_sample.as_deref())
                .and_then(parse_u32),
            video_ref_frames: video_stream.as_ref().and_then(|stream| stream.refs),
            video_is_interlaced: video_stream.as_ref().and_then(FfprobeStream::is_interlaced),
            video_rotation_degrees: video_stream
                .as_ref()
                .and_then(FfprobeStream::rotation_degrees),
            video_sample_aspect_ratio: video_stream
                .as_ref()
                .and_then(|stream| normalize_aspect_ratio(stream.sample_aspect_ratio.as_deref())),
            video_display_aspect_ratio: video_stream
                .as_ref()
                .and_then(|stream| normalize_aspect_ratio(stream.display_aspect_ratio.as_deref())),
            video_is_anamorphic: video_stream.as_ref().map(FfprobeStream::is_anamorphic),
            video_chroma_subsampling: video_stream
                .as_ref()
                .and_then(|stream| stream.pix_fmt.as_deref())
                .map(detect_chroma_subsampling),
            video_color_range: video_stream.as_ref().and_then(|stream| {
                infer_video_color_range(
                    stream.color_transfer.as_deref(),
                    stream.color_range.as_deref(),
                )
            }),
            video_color_range_type: video_stream.as_ref().and_then(infer_video_color_range_type),
            video_color_space: video_stream
                .as_ref()
                .and_then(|stream| stream.color_space.clone()),
            video_color_transfer: video_stream
                .as_ref()
                .and_then(|stream| stream.color_transfer.clone()),
            video_color_primaries: video_stream
                .as_ref()
                .and_then(|stream| stream.color_primaries.clone()),
            video_dovi_profile: video_stream.as_ref().and_then(FfprobeStream::dovi_profile),
            video_dovi_level: video_stream.as_ref().and_then(FfprobeStream::dovi_level),
            video_dovi_bl_signal_compatibility_id: video_stream
                .as_ref()
                .and_then(FfprobeStream::dovi_bl_signal_compatibility_id),
            width: video_stream.as_ref().and_then(|stream| stream.width),
            height: video_stream.as_ref().and_then(|stream| stream.height),
            frame_rate: video_stream
                .as_ref()
                .and_then(|stream| parse_frame_rate(stream.avg_frame_rate.as_deref())),
            bitrate_bps: self
                .format
                .as_ref()
                .and_then(|format| format.bit_rate.as_deref())
                .and_then(parse_u64),
            audio_tracks,
            subtitle_tracks,
            attachment_tracks,
            chapters: self
                .chapters
                .into_iter()
                .map(FfprobeChapter::into_media_chapter)
                .collect(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct FfprobeFormat {
    format_name: Option<String>,
    duration: Option<String>,
    bit_rate: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FfprobeStream {
    index: Option<u32>,
    codec_type: Option<String>,
    codec_name: Option<String>,
    codec_tag_string: Option<String>,
    profile: Option<String>,
    level: Option<i32>,
    bits_per_raw_sample: Option<String>,
    refs: Option<u32>,
    field_order: Option<String>,
    sample_aspect_ratio: Option<String>,
    display_aspect_ratio: Option<String>,
    pix_fmt: Option<String>,
    color_range: Option<String>,
    color_space: Option<String>,
    color_transfer: Option<String>,
    color_primaries: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    avg_frame_rate: Option<String>,
    bit_rate: Option<String>,
    sample_rate: Option<String>,
    channels: Option<u32>,
    bits_per_sample: Option<u32>,
    channel_layout: Option<String>,
    tags: Option<FfprobeTags>,
    disposition: Option<FfprobeDisposition>,
    #[serde(default)]
    side_data_list: Vec<FfprobeSideData>,
}

impl FfprobeStream {
    fn into_audio_track(self) -> MediaAudioTrack {
        MediaAudioTrack {
            stream_index: self.index.unwrap_or_default(),
            codec: self.codec_name,
            profile: self.profile,
            language: self.tags.as_ref().and_then(|tags| tags.language.clone()),
            channels: self.channels,
            bitrate_bps: self.bit_rate.as_deref().and_then(parse_u64),
            sample_rate_hz: self.sample_rate.as_deref().and_then(parse_u32),
            bit_depth: self
                .bits_per_sample
                .or_else(|| self.bits_per_raw_sample.as_deref().and_then(parse_u32)),
            channel_layout: self.channel_layout,
            is_default: self
                .disposition
                .as_ref()
                .is_some_and(|disposition| disposition.default != 0),
            title: self.tags.and_then(|tags| tags.title),
        }
    }

    fn into_subtitle_track(self) -> MediaSubtitleTrack {
        MediaSubtitleTrack {
            stream_index: self.index.unwrap_or_default(),
            codec: self.codec_name.clone(),
            language: self.tags.as_ref().and_then(|tags| tags.language.clone()),
            is_default: self
                .disposition
                .as_ref()
                .is_some_and(|disposition| disposition.default != 0),
            is_forced: self
                .disposition
                .as_ref()
                .is_some_and(|disposition| disposition.forced != 0),
            is_sdh: self.disposition.as_ref().is_some_and(|disposition| {
                disposition.hearing_impaired != 0 || disposition.captions != 0
            }),
            title: self.tags.and_then(|tags| tags.title),
            delivery_kind: subtitle_delivery_kind(self.codec_name.as_deref()),
        }
    }

    fn into_attachment_track(self) -> MediaAttachmentTrack {
        let attached_picture = self.is_attached_picture();
        MediaAttachmentTrack {
            stream_index: self.index.unwrap_or_default(),
            codec: self.codec_name,
            codec_tag: self.codec_tag_string,
            file_name: self.tags.as_ref().and_then(|tags| tags.filename.clone()),
            mime_type: self.tags.as_ref().and_then(|tags| tags.mimetype.clone()),
            comment: self.tags.and_then(|tags| tags.comment),
            attached_picture,
        }
    }

    fn is_attached_picture(&self) -> bool {
        self.disposition
            .as_ref()
            .is_some_and(|disposition| disposition.attached_pic != 0)
    }
}

#[derive(Debug, Deserialize)]
struct FfprobeTags {
    language: Option<String>,
    title: Option<String>,
    rotate: Option<String>,
    filename: Option<String>,
    mimetype: Option<String>,
    comment: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FfprobeDisposition {
    #[serde(default)]
    default: i32,
    #[serde(default)]
    attached_pic: i32,
    #[serde(default)]
    forced: i32,
    #[serde(default)]
    hearing_impaired: i32,
    #[serde(default)]
    captions: i32,
}

#[derive(Debug, Deserialize)]
struct FfprobeSideData {
    side_data_type: Option<String>,
    rotation: Option<i32>,
    dv_profile: Option<u32>,
    dv_level: Option<u32>,
    dv_bl_signal_compatibility_id: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct FfprobeChapter {
    start_time: Option<String>,
    end_time: Option<String>,
    tags: Option<FfprobeTags>,
}

impl FfprobeChapter {
    fn into_media_chapter(self) -> MediaChapter {
        MediaChapter {
            title: self.tags.and_then(|tags| tags.title),
            start_position_ms: parse_f64(self.start_time.as_deref())
                .map(|seconds| (seconds * 1000.0).round() as u64)
                .unwrap_or_default(),
            end_position_ms: parse_f64(self.end_time.as_deref())
                .map(|seconds| (seconds * 1000.0).round() as u64),
        }
    }
}

fn parse_f64(value: Option<&str>) -> Option<f64> {
    value.and_then(|value| value.parse::<f64>().ok())
}

fn parse_u32(value: &str) -> Option<u32> {
    value.parse::<u32>().ok()
}

fn parse_u64(value: &str) -> Option<u64> {
    value.parse::<u64>().ok()
}

fn normalize_aspect_ratio(value: Option<&str>) -> Option<String> {
    let trimmed = value?.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.to_string())
}

fn parse_ratio(value: &str) -> Option<f64> {
    let (numerator, denominator) = value.split_once(':')?;
    let numerator = numerator.parse::<f64>().ok()?;
    let denominator = denominator.parse::<f64>().ok()?;
    if denominator <= 0.0 {
        return None;
    }
    Some(numerator / denominator)
}

fn is_near_square_pixel_sar(value: Option<&str>) -> bool {
    let Some(value) = value else {
        return false;
    };
    parse_ratio(value)
        .map(|ratio| (ratio - 1.0).abs() <= 0.01)
        .unwrap_or_else(|| value == "1:1")
}

fn derived_display_aspect_ratio(width: u32, height: u32) -> Option<String> {
    if width == 0 || height == 0 {
        return None;
    }
    let divisor = gcd_u32(width, height);
    Some(format!("{}:{}", width / divisor, height / divisor))
}

fn gcd_u32(mut left: u32, mut right: u32) -> u32 {
    while right != 0 {
        let remainder = left % right;
        left = right;
        right = remainder;
    }
    left
}

fn parse_frame_rate(value: Option<&str>) -> Option<f64> {
    let raw = value?;
    let (numerator, denominator) = raw.split_once('/')?;
    let numerator = numerator.parse::<f64>().ok()?;
    let denominator = denominator.parse::<f64>().ok()?;
    if denominator <= 0.0 {
        return None;
    }
    Some(numerator / denominator)
}

fn detect_chroma_subsampling(pix_fmt: &str) -> String {
    if pix_fmt.contains("420") {
        "4:2:0".to_string()
    } else if pix_fmt.contains("422") {
        "4:2:2".to_string()
    } else if pix_fmt.contains("444") {
        "4:4:4".to_string()
    } else {
        pix_fmt.to_string()
    }
}

fn infer_video_color_range(
    color_transfer: Option<&str>,
    color_range: Option<&str>,
) -> Option<String> {
    match normalize_color_value(color_transfer).as_deref() {
        Some("smpte2084" | "arib-std-b67") => Some("hdr".to_string()),
        Some(_) => Some("sdr".to_string()),
        None => match normalize_color_value(color_range).as_deref() {
            Some("pc") | Some("tv") => Some("sdr".to_string()),
            _ => None,
        },
    }
}

fn infer_video_color_range_type(stream: &FfprobeStream) -> Option<String> {
    match normalize_color_value(stream.color_transfer.as_deref()).as_deref() {
        Some("smpte2084") if stream.has_hdr10_plus_side_data() => Some("hdr10_plus".to_string()),
        Some("smpte2084") => Some("hdr10".to_string()),
        Some("arib-std-b67") => Some("hlg".to_string()),
        Some(_) => Some("sdr".to_string()),
        None => None,
    }
}

fn normalize_color_value(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty() && !value.eq_ignore_ascii_case("unknown"))
        .map(|value| value.to_ascii_lowercase())
}

fn normalize_rotation_degrees(rotation: i32) -> i32 {
    rotation.rem_euclid(360)
}

impl FfprobeStream {
    fn dovi_side_data(&self) -> Option<&FfprobeSideData> {
        self.side_data_list.iter().find(|data| {
            data.side_data_type
                .as_deref()
                .is_some_and(|side_data_type| {
                    side_data_type
                        .to_ascii_lowercase()
                        .contains("dovi configuration")
                })
        })
    }

    fn dovi_profile(&self) -> Option<u32> {
        self.dovi_side_data()
            .and_then(|side_data| side_data.dv_profile)
    }

    fn dovi_level(&self) -> Option<u32> {
        self.dovi_side_data()
            .and_then(|side_data| side_data.dv_level)
    }

    fn dovi_bl_signal_compatibility_id(&self) -> Option<u32> {
        self.dovi_side_data()
            .and_then(|side_data| side_data.dv_bl_signal_compatibility_id)
    }

    fn has_hdr10_plus_side_data(&self) -> bool {
        self.side_data_list.iter().any(|data| {
            data.side_data_type
                .as_deref()
                .is_some_and(|side_data_type| {
                    side_data_type.to_ascii_lowercase().contains("smpte2094-40")
                })
        })
    }

    fn is_interlaced(&self) -> Option<bool> {
        let field_order = self.field_order.as_deref()?.trim();
        if field_order.is_empty() || field_order.eq_ignore_ascii_case("unknown") {
            return None;
        }
        Some(!field_order.eq_ignore_ascii_case("progressive"))
    }

    fn is_anamorphic(&self) -> bool {
        let sample_aspect_ratio = normalize_aspect_ratio(self.sample_aspect_ratio.as_deref());
        let display_aspect_ratio = normalize_aspect_ratio(self.display_aspect_ratio.as_deref());
        if sample_aspect_ratio.is_none() && display_aspect_ratio.is_none() {
            return false;
        }
        if is_near_square_pixel_sar(sample_aspect_ratio.as_deref()) {
            return false;
        }
        if sample_aspect_ratio.as_deref() != Some("0:1") {
            return true;
        }
        if display_aspect_ratio.as_deref() == Some("0:1") {
            return false;
        }
        if let (Some(display_aspect_ratio), Some(width), Some(height)) =
            (display_aspect_ratio.as_deref(), self.width, self.height)
            && let Some(derived_ratio) = derived_display_aspect_ratio(width, height)
        {
            return display_aspect_ratio != derived_ratio;
        }
        false
    }

    fn rotation_degrees(&self) -> Option<i32> {
        self.side_data_list
            .iter()
            .filter_map(|data| data.rotation)
            .map(normalize_rotation_degrees)
            .find(|rotation| *rotation != 0)
            .or_else(|| {
                self.tags
                    .as_ref()
                    .and_then(|tags| tags.rotate.as_deref())
                    .and_then(|rotation| rotation.trim().parse::<i32>().ok())
                    .map(normalize_rotation_degrees)
            })
    }
}

fn subtitle_delivery_kind(codec_name: Option<&str>) -> SubtitleDeliveryKind {
    match codec_name {
        Some("subrip" | "srt" | "ass" | "ssa" | "webvtt" | "mov_text") => {
            SubtitleDeliveryKind::EmbeddedText
        }
        Some("hdmv_pgs_subtitle" | "dvd_subtitle" | "xsub") => SubtitleDeliveryKind::EmbeddedImage,
        Some(other) => {
            if other.contains("sub") || other.contains("pgs") {
                SubtitleDeliveryKind::EmbeddedImage
            } else {
                SubtitleDeliveryKind::EmbeddedText
            }
        }
        None => SubtitleDeliveryKind::EmbeddedText,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::Duration;

    use anyhow::Result;
    use serde_json::json;
    use tempfile::tempdir;

    use super::{
        FfprobeMediaSourceProber, FfprobePayload, parse_frame_rate, subtitle_delivery_kind,
    };
    use crate::library::probe::port::MediaSourceProber;
    use volt_model::library::SubtitleDeliveryKind;

    #[test]
    fn unknown_cover_art_level_does_not_reject_the_media() -> Result<()> {
        let payload: FfprobePayload = serde_json::from_value(json!({
            "streams": [
                {"index": 0, "codec_type": "video", "codec_name": "h264", "level": 41},
                {"index": 1, "codec_type": "video", "codec_name": "mjpeg", "level": -99,
                 "disposition": {"attached_pic": 1}}
            ]
        }))?;
        let details = payload.into_technical_details();
        assert_eq!(details.video_level.as_deref(), Some("41"));
        assert_eq!(details.attachment_tracks.len(), 1);
        let unknown: FfprobePayload = serde_json::from_value(json!({
            "streams": [{"codec_type": "video", "codec_name": "h264", "level": -99}]
        }))?;
        assert_eq!(unknown.into_technical_details().video_level, None);
        Ok(())
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn probe_drains_output_larger_than_pipe_capacity() -> Result<()> {
        let temp = tempdir()?;
        let payload_path = temp.path().join("large.json");
        let mut payload = " ".repeat(256 * 1024);
        payload.push_str(r#"{"streams":[],"format":{"duration":"90"}}"#);
        fs::write(&payload_path, payload)?;
        #[cfg(unix)]
        let script_path = {
            let path = temp.path().join("fake-ffprobe.sh");
            write_executable_script(
                &path,
                &format!("#!/bin/sh\ncat '{}'\n", payload_path.display()),
            )?;
            path
        };
        #[cfg(windows)]
        let script_path = {
            let path = temp.path().join("fake-ffprobe.cmd");
            fs::write(
                &path,
                format!("@echo off\r\ntype \"{}\"\r\n", payload_path.display()),
            )?;
            path
        };
        let details =
            FfprobeMediaSourceProber::with_timeout(Some(script_path), Duration::from_secs(5))
                .probe("unused.mp4")?;
        assert_eq!(details.duration_ms, Some(90_000));
        Ok(())
    }

    #[test]
    fn frame_rate_parses_fractional_strings() {
        assert_eq!(
            parse_frame_rate(Some("24000/1001")),
            Some(23.976023976023978)
        );
        assert_eq!(parse_frame_rate(Some("0/0")), None);
        assert_eq!(parse_frame_rate(None), None);
    }

    #[test]
    fn subtitle_codecs_map_to_text_or_image_delivery() {
        assert_eq!(
            subtitle_delivery_kind(Some("subrip")),
            SubtitleDeliveryKind::EmbeddedText
        );
        assert_eq!(
            subtitle_delivery_kind(Some("hdmv_pgs_subtitle")),
            SubtitleDeliveryKind::EmbeddedImage
        );
    }

    #[test]
    fn payload_maps_ffprobe_json_into_technical_details() -> Result<()> {
        let payload: FfprobePayload = serde_json::from_value(json!({
            "format": {
                "format_name": "matroska,webm",
                "duration": "60.50",
                "bit_rate": "1200000"
            },
            "chapters": [
                {
                    "start_time": "0.0",
                    "end_time": "12.5",
                    "tags": { "title": "Cold Open" }
                },
                {
                    "start_time": "12.5",
                    "end_time": "60.5",
                    "tags": { "title": "First Contact" }
                }
            ],
            "streams": [
                {
                    "index": 0,
                    "codec_type": "video",
                    "codec_name": "h264",
                    "profile": "High",
                    "level": 41,
                    "bits_per_raw_sample": "8",
                    "refs": 4,
                    "field_order": "tt",
                    "sample_aspect_ratio": "32:27",
                    "display_aspect_ratio": "16:9",
                    "pix_fmt": "yuv420p",
                    "width": 1920,
                    "height": 1080,
                    "avg_frame_rate": "24000/1001",
                    "side_data_list": [
                        { "side_data_type": "Display Matrix", "rotation": -90 }
                    ]
                },
                {
                    "index": 1,
                    "codec_type": "audio",
                    "codec_name": "aac",
                    "profile": "HE-AAC",
                    "channels": 2,
                    "bit_rate": "192000",
                    "sample_rate": "48000",
                    "bits_per_sample": 16,
                    "channel_layout": "stereo",
                    "tags": { "language": "eng", "title": "Stereo" },
                    "disposition": { "default": 1 }
                },
                {
                    "index": 2,
                    "codec_type": "subtitle",
                    "codec_name": "subrip",
                    "tags": { "language": "eng", "title": "English" },
                    "disposition": { "default": 1, "forced": 0, "hearing_impaired": 0, "captions": 0 }
                },
                {
                    "index": 3,
                    "codec_type": "attachment",
                    "codec_name": "ttf",
                    "codec_tag_string": "[0][0][0][0]",
                    "tags": {
                        "filename": "Font.ttf",
                        "mimetype": "application/x-truetype-font",
                        "comment": "subtitle font"
                    }
                },
                {
                    "index": 4,
                    "codec_type": "video",
                    "codec_name": "mjpeg",
                    "disposition": { "attached_pic": 1 },
                    "tags": {
                        "filename": "cover.jpg",
                        "mimetype": "image/jpeg"
                    }
                }
            ]
        }))?;

        let details = payload.into_technical_details();
        assert_eq!(details.container.as_deref(), Some("matroska"));
        assert_eq!(details.video_codec.as_deref(), Some("h264"));
        assert_eq!(details.video_ref_frames, Some(4));
        assert_eq!(details.video_is_interlaced, Some(true));
        assert_eq!(details.video_rotation_degrees, Some(270));
        assert_eq!(details.video_sample_aspect_ratio.as_deref(), Some("32:27"));
        assert_eq!(details.video_display_aspect_ratio.as_deref(), Some("16:9"));
        assert_eq!(details.video_is_anamorphic, Some(true));
        assert_eq!(details.width, Some(1920));
        assert_eq!(details.audio_tracks.len(), 1);
        assert_eq!(details.audio_tracks[0].profile.as_deref(), Some("HE-AAC"));
        assert_eq!(details.audio_tracks[0].bitrate_bps, Some(192_000));
        assert_eq!(details.audio_tracks[0].sample_rate_hz, Some(48_000));
        assert_eq!(details.audio_tracks[0].bit_depth, Some(16));
        assert_eq!(details.subtitle_tracks.len(), 1);
        assert_eq!(details.attachment_tracks.len(), 2);
        assert_eq!(details.attachment_tracks[0].stream_index, 3);
        assert_eq!(details.attachment_tracks[0].codec.as_deref(), Some("ttf"));
        assert_eq!(
            details.attachment_tracks[0].file_name.as_deref(),
            Some("Font.ttf")
        );
        assert_eq!(
            details.attachment_tracks[0].mime_type.as_deref(),
            Some("application/x-truetype-font")
        );
        assert!(!details.attachment_tracks[0].attached_picture);
        assert_eq!(details.attachment_tracks[1].stream_index, 4);
        assert!(details.attachment_tracks[1].attached_picture);
        assert_eq!(details.chapters.len(), 2);
        assert_eq!(details.chapters[0].title.as_deref(), Some("Cold Open"));
        assert_eq!(details.chapters[0].start_position_ms, 0);
        assert_eq!(details.chapters[1].end_position_ms, Some(60_500));
        assert_eq!(
            details.subtitle_tracks[0].delivery_kind,
            SubtitleDeliveryKind::EmbeddedText
        );
        assert!(!details.subtitle_tracks[0].is_forced);
        assert!(!details.subtitle_tracks[0].is_sdh);
        Ok(())
    }

    #[test]
    fn payload_infers_hdr_range_from_color_transfer_and_side_data() -> Result<()> {
        let payload: FfprobePayload = serde_json::from_value(json!({
            "format": {},
            "streams": [
                {
                    "index": 0,
                    "codec_type": "video",
                    "codec_name": "hevc",
                    "bits_per_raw_sample": "10",
                    "pix_fmt": "yuv420p10le",
                    "color_space": "bt2020nc",
                    "color_transfer": "smpte2084",
                    "color_primaries": "bt2020",
                    "side_data_list": [
                        { "side_data_type": "HDR Dynamic Metadata SMPTE2094-40 (HDR10+)" }
                    ]
                }
            ]
        }))?;

        let details = payload.into_technical_details();

        assert_eq!(details.video_color_range.as_deref(), Some("hdr"));
        assert_eq!(
            details.video_color_range_type.as_deref(),
            Some("hdr10_plus")
        );
        assert_eq!(details.video_color_space.as_deref(), Some("bt2020nc"));
        assert_eq!(details.video_color_transfer.as_deref(), Some("smpte2084"));
        assert_eq!(details.video_color_primaries.as_deref(), Some("bt2020"));
        Ok(())
    }

    #[test]
    fn payload_extracts_dolby_vision_side_data() -> Result<()> {
        let payload: FfprobePayload = serde_json::from_value(json!({
            "format": {},
            "streams": [
                {
                    "index": 0,
                    "codec_type": "video",
                    "codec_name": "hevc",
                    "side_data_list": [
                        {
                            "side_data_type": "DOVI configuration record",
                            "dv_profile": 8,
                            "dv_level": 6,
                            "dv_bl_signal_compatibility_id": 1
                        }
                    ]
                }
            ]
        }))?;

        let details = payload.into_technical_details();

        assert_eq!(details.video_dovi_profile, Some(8));
        assert_eq!(details.video_dovi_level, Some(6));
        assert_eq!(details.video_dovi_bl_signal_compatibility_id, Some(1));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn probe_should_time_out_when_ffprobe_hangs() -> Result<()> {
        let temp = tempdir()?;
        let script_path = temp.path().join("fake-ffprobe.sh");
        write_executable_script(&script_path, "#!/bin/sh\nsleep 1\n")?;

        let error =
            FfprobeMediaSourceProber::with_timeout(Some(script_path), Duration::from_millis(50))
                .probe("/tmp/video.mp4")
                .expect_err("probe should time out");

        assert!(
            error.to_string().contains("timed out"),
            "unexpected error: {error}"
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn probe_should_pass_double_dash_before_the_path_argument() -> Result<()> {
        let temp = tempdir()?;
        let script_path = temp.path().join("fake-ffprobe.sh");
        write_executable_script(
            &script_path,
            "#!/bin/sh\nif [ \"$8\" != \"--\" ]; then echo \"missing path terminator\" >&2; exit 1; fi\nif [ \"$9\" != \"-clip.mp4\" ]; then echo \"unexpected path argument\" >&2; exit 1; fi\necho '{\"streams\":[],\"format\":{}}'\n",
        )?;

        let details =
            FfprobeMediaSourceProber::with_timeout(Some(script_path), Duration::from_secs(1))
                .probe("-clip.mp4")?;

        assert!(details.audio_tracks.is_empty());
        assert!(details.subtitle_tracks.is_empty());
        Ok(())
    }

    #[cfg(unix)]
    fn write_executable_script(path: &std::path::Path, contents: &str) -> Result<()> {
        use std::os::unix::fs::PermissionsExt;

        fs::write(path, contents)?;
        let mut permissions = fs::metadata(path)?.permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(path, permissions)?;
        Ok(())
    }
}
