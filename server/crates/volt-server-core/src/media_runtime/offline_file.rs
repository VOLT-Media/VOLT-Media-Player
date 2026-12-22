use super::*;
use crate::media_runtime::stream::{OfflineFilePlan, OfflineSubtitleSource};

const KEYFRAME_INTERVAL_SECS: u64 = 4;

impl FfmpegStreamWorkerBackend {
    /// One MP4 holding the picture, every chosen audio track and the text subtitles.
    /// Progress is written to standard output in ffmpeg's key=value form.
    pub(super) fn offline_file(
        &self,
        plan: &OfflineFilePlan,
        profile: volt_model::media_runtime::EncodingProfile,
    ) -> Result<StreamWorkerCompilation> {
        let program = self
            .ffmpeg
            .path
            .clone()
            .ok_or_else(|| anyhow!("ffmpeg is not configured"))?;
        let video = &plan.video;
        let convert = match video.method {
            PlaybackMethod::HlsTranscode => true,
            PlaybackMethod::HlsRemux => false,
            PlaybackMethod::DirectFile | PlaybackMethod::Unsupported => {
                bail!("only a copied or converted picture can be written to a new file")
            }
        };

        let mut args = Args::default();
        args.extend(["-nostdin", "-hide_banner", "-loglevel", "error", "-nostats", "-y"]);
        args.extend(["-progress", "pipe:1"]);
        if convert {
            args.0.extend(self.hardware_device_args(video));
            args.0.extend(self.hardware_decode_args(video));
            if hls_source_video_requires_noautorotate(video.source_video.as_ref())
                && !args.0.iter().any(|arg| arg == "-noautorotate")
            {
                args.push("-noautorotate");
            }
        }
        args.push("-i");
        args.push(video.source_path.as_os_str());
        for track in &plan.subtitles {
            if let OfflineSubtitleSource::File(path) = &track.source {
                args.extend(["-f", "webvtt", "-i"]);
                args.push(path.as_os_str());
            }
        }

        args.extend(["-map", "0:v:0"]);
        for track in &plan.audio {
            args.push("-map");
            args.push(format!("0:{}", track.stream_index));
        }
        let mut file_input = 0;
        for track in &plan.subtitles {
            args.push("-map");
            match &track.source {
                OfflineSubtitleSource::Embedded(stream_index) => {
                    args.push(format!("0:{stream_index}"));
                }
                OfflineSubtitleSource::File(_) => {
                    file_input += 1;
                    args.push(format!("{file_input}:0"));
                }
            }
        }
        args.extend(["-dn", "-map_metadata", "-1", "-map_chapters", "-1"]);

        if convert {
            let filters = self.video_filter_chain(video);
            if !filters.is_empty() {
                args.push("-vf");
                args.push(filters.join(","));
            }
            let encoder = self.video_encoder(
                video,
                video.output_video_codec,
                video.target_video_ref_frames,
                video.target_video_level.as_deref(),
            );
            args.extend(["-c:v", encoder]);
            let mut encoder_options = video_encoder_args(
                encoder,
                video.target_video_ref_frames,
                video.target_video_level.as_deref(),
                video.target_video_bitrate_bps,
            );
            crate::media_runtime::encoding_profile::apply_profile(
                &mut encoder_options,
                encoder,
                profile,
            );
            args.0.extend(encoder_options);
            args.0.extend(hls_video_keyframe_args(
                encoder,
                KEYFRAME_INTERVAL_SECS,
                video
                    .source_video
                    .as_ref()
                    .and_then(|source| source.frame_rate_millihz),
            ));
            args.0
                .extend(output_video_codec_container_args(video.output_video_codec));
            if hls_source_video_requires_noautorotate(video.source_video.as_ref()) {
                args.extend(["-metadata:s:v:0", "rotate=0"]);
            }
        } else {
            args.extend(["-c:v", "copy"]);
            if let Some(source) = &video.source_video {
                if source
                    .codec
                    .as_deref()
                    .is_some_and(|codec| normalize_video_codec(codec) == "hevc")
                {
                    // Apple's player only opens HEVC that carries these tags.
                    let tag = if source.dovi_profile == Some(5) { "dvh1" } else { "hvc1" };
                    args.extend(["-tag:v", tag]);
                }
                if source.dovi_profile.is_some() {
                    // Without this ffmpeg drops the Dolby Vision configuration.
                    args.extend(["-strict", "unofficial"]);
                }
            }
        }

        for (index, track) in plan.audio.iter().enumerate() {
            args.push(format!("-c:a:{index}"));
            if track.copy {
                args.push("copy");
            } else {
                args.push("aac");
                args.push(format!("-b:a:{index}"));
                args.push(offline_audio_bitrate_bps(track.channels).to_string());
                args.push(format!("-ac:a:{index}"));
                args.push(track.channels.to_string());
            }
            args.describe('a', index, track.language.as_deref(), track.title.as_deref());
            args.push(format!("-disposition:a:{index}"));
            args.push(if index == 0 { "default" } else { "0" });
        }
        if !plan.subtitles.is_empty() {
            args.extend(["-c:s", "mov_text"]);
        }
        for (index, track) in plan.subtitles.iter().enumerate() {
            args.describe('s', index, track.language.as_deref(), track.title.as_deref());
            args.push(format!("-disposition:s:{index}"));
            args.push(match (track.is_forced, track.is_sdh) {
                (true, _) => "forced",
                (false, true) => "hearing_impaired",
                (false, false) => "0",
            });
        }

        args.extend(["-max_muxing_queue_size", "1024"]);
        // The index goes first, so a player can start before it has read the whole file.
        args.extend(["-movflags", "+faststart", "-f", "mp4"]);
        args.push(plan.output_path.as_os_str());

        let label = "ffmpeg-offline-file".to_string();
        Ok(StreamWorkerCompilation {
            process: ManagedProcessSpec {
                label: label.clone(),
                program,
                args: args.0.clone(),
                env: Vec::new(),
                current_dir: None,
            },
            debug_label: label,
            debug_args: args.0,
        })
    }
}

pub(crate) fn offline_audio_bitrate_bps(channels: u32) -> u64 {
    if channels > 2 { 384_000 } else { 160_000 }
}

#[derive(Default)]
struct Args(Vec<OsString>);

impl Args {
    fn push(&mut self, value: impl Into<OsString>) {
        self.0.push(value.into());
    }

    fn extend<const N: usize>(&mut self, values: [&str; N]) {
        self.0.extend(values.map(OsString::from));
    }

    /// MP4 stores three-letter languages, and shows a track's name from its handler.
    fn describe(&mut self, kind: char, index: usize, language: Option<&str>, title: Option<&str>) {
        if let Some(language) = language.and_then(three_letter_language) {
            self.push(format!("-metadata:s:{kind}:{index}"));
            self.push(format!("language={language}"));
        }
        if let Some(title) = title.map(str::trim).filter(|title| !title.is_empty()) {
            for key in ["title", "handler_name"] {
                self.push(format!("-metadata:s:{kind}:{index}"));
                self.push(format!("{key}={title}"));
            }
        }
    }
}

fn three_letter_language(language: &str) -> Option<String> {
    let language = language.trim().to_ascii_lowercase();
    let primary = language.split(['-', '_']).next()?;
    if primary.len() == 3 && primary.bytes().all(|byte| byte.is_ascii_lowercase()) {
        return Some(primary.to_string());
    }
    let code = match primary {
        "ar" => "ara", "bg" => "bul", "bn" => "ben", "ca" => "cat", "cs" => "cze",
        "cy" => "wel", "da" => "dan", "de" => "ger", "el" => "gre", "en" => "eng",
        "es" => "spa", "et" => "est", "eu" => "baq", "fa" => "per", "fi" => "fin",
        "fr" => "fre", "ga" => "gle", "gl" => "glg", "he" | "iw" => "heb", "hi" => "hin",
        "hr" => "hrv", "hu" => "hun", "id" => "ind", "is" => "ice", "it" => "ita",
        "ja" => "jpn", "ka" => "geo", "kk" => "kaz", "ko" => "kor", "lt" => "lit",
        "lv" => "lav", "mk" => "mac", "ml" => "mal", "ms" => "may", "nb" => "nob",
        "nl" => "dut", "nn" => "nno", "no" => "nor", "pl" => "pol", "pt" | "pb" => "por",
        "ro" => "rum", "ru" => "rus", "sk" => "slo", "sl" => "slv", "sq" => "alb",
        "sr" => "srp", "sv" => "swe", "ta" => "tam", "te" => "tel", "th" => "tha",
        "tl" => "tgl", "tr" => "tur", "uk" => "ukr", "ur" => "urd", "vi" => "vie",
        "zh" => "chi",
        _ => return None,
    };
    Some(code.to_string())
}

#[cfg(test)]
mod tests {
    use super::three_letter_language;

    #[test]
    fn languages_become_the_three_letter_codes_an_mp4_can_store() {
        assert_eq!(three_letter_language("en-US").as_deref(), Some("eng"));
        assert_eq!(three_letter_language("ENG").as_deref(), Some("eng"));
        assert_eq!(three_letter_language("fr").as_deref(), Some("fre"));
        assert_eq!(three_letter_language("English"), None);
        assert_eq!(three_letter_language(""), None);
    }
}
