//! Chooses the file a phone gets when someone downloads a title to watch without the server.

use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use volt_model::library::{MediaAudioTrack, MediaSourceTechnicalDetails, SubtitleDeliveryKind};
use volt_model::playback::model::{PlaybackMethod, PlaybackProfile};

use super::decision::{
    audio_profile_supports_track, choose_audio_track, copy_video_supports_source,
    is_direct_file_compatible, media_source_is_hdr, normalize_codec, prefer_playable_audio_track,
    source_requires_tone_map_hdr_to_sdr, target_video_dimensions,
};
use super::hls::hls_source_video_from_details;
use super::PlaybackService;
use crate::authz::model::ActorContext;
use crate::library::record::MediaSourceRecord;
use crate::library::repository::LibraryRepository;
use crate::media_runtime::process::offline_file::offline_audio_bitrate_bps;
use crate::media_runtime::stream::{
    HlsOutputAudioMode, HlsOutputVideoCodec, HlsWorkerPlan, OfflineAudioTrack, OfflineFilePlan,
    OfflineSubtitleSource, OfflineSubtitleTrack,
};

const MAX_AUDIO_TRACKS: usize = 4;
const MAX_CONVERTED_CHANNELS: u32 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OfflineQuality {
    Original,
    High,
    Medium,
    Low,
}

impl OfflineQuality {
    pub const ALL: [Self; 4] = [Self::Original, Self::High, Self::Medium, Self::Low];

    /// The largest picture (width, height) and its bitrate, or `None` for the original.
    fn limits(self) -> Option<(u32, u32, u64)> {
        match self {
            Self::Original => None,
            Self::High => Some((1920, 1080, 8_000_000)),
            Self::Medium => Some((1280, 720, 4_000_000)),
            Self::Low => Some((854, 480, 1_500_000)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OfflineMethod {
    /// The library's own file.
    Direct,
    /// The same picture in a new MP4.
    Remux,
    /// A new H.264 picture.
    Convert,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfflineAudioChoice {
    pub stream_index: u32,
    pub language: Option<String>,
    pub title: Option<String>,
    pub copy: bool,
    pub channels: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfflineSubtitleChoice {
    pub stream_index: u32,
    pub external: bool,
    pub language: Option<String>,
    pub title: Option<String>,
    pub is_forced: bool,
    pub is_sdh: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfflineDownloadPlan {
    pub quality: OfflineQuality,
    pub method: OfflineMethod,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub video_bitrate_bps: Option<u64>,
    pub tone_map: bool,
    pub audio: Vec<OfflineAudioChoice>,
    pub subtitles: Vec<OfflineSubtitleChoice>,
    pub estimated_bytes: u64,
}

impl OfflineDownloadPlan {
    /// The name of the prepared file: the same choices for the same film share one.
    pub fn prepared_key(&self, source: &MediaSourceRecord) -> Result<Option<String>> {
        if self.method == OfflineMethod::Direct {
            return Ok(None);
        }
        let identity = serde_json::to_vec(&(source.id, &source.file_signature, self))?;
        Ok(Some(blake3::hash(&identity).to_hex().to_string()))
    }
}

/// `None` when this quality would not be smaller than the original.
fn plan_offline_download(
    source: &MediaSourceRecord,
    details: &MediaSourceTechnicalDetails,
    profile: &PlaybackProfile,
    quality: OfflineQuality,
    subtitles: Vec<OfflineSubtitleChoice>,
) -> Result<Option<OfflineDownloadPlan>> {
    let source_bitrate = source_bitrate_bps(source, details);
    if let Some((max_width, max_height, bitrate)) = quality.limits() {
        // A film held upright is measured on its long side too.
        let upright = details.height > details.width;
        let (max_width, max_height) = if upright {
            (max_height, max_width)
        } else {
            (max_width, max_height)
        };
        let fits = details.width.is_some_and(|width| width <= max_width)
            && details.height.is_some_and(|height| height <= max_height);
        if fits && source_bitrate.is_none_or(|source| source <= bitrate + bitrate / 4) {
            return Ok(None);
        }
        let mut limited = profile.clone();
        limited.max_width = Some(profile.max_width.unwrap_or(max_width).min(max_width));
        limited.max_height = Some(profile.max_height.unwrap_or(max_height).min(max_height));
        let target = target_video_dimensions(details, &limited);
        let video_bitrate = source_bitrate.map_or(bitrate, |source| source.min(bitrate));
        let audio = converted_audio(details, profile);
        return Ok(Some(OfflineDownloadPlan {
            quality,
            method: OfflineMethod::Convert,
            width: target.map(|size| size.width),
            height: target.map(|size| size.height),
            video_bitrate_bps: Some(video_bitrate),
            tone_map: media_source_is_hdr(details),
            estimated_bytes: estimated_bytes(source, details, video_bitrate, &audio),
            audio,
            subtitles,
        }));
    }

    let tone_map = source_requires_tone_map_hdr_to_sdr(details, profile);
    let audio_track = prefer_playable_audio_track(
        &details.audio_tracks,
        choose_audio_track(&details.audio_tracks, None)?,
        false,
        profile,
    );
    let has_external_subtitles = subtitles.iter().any(|track| track.external);
    if !has_external_subtitles
        && !tone_map
        && is_direct_file_compatible(source, details, profile, audio_track, false, 0)
    {
        return Ok(Some(OfflineDownloadPlan {
            quality,
            method: OfflineMethod::Direct,
            width: None,
            height: None,
            video_bitrate_bps: None,
            tone_map: false,
            audio: Vec::new(),
            subtitles: Vec::new(),
            estimated_bytes: source.file_size_bytes,
        }));
    }

    let audio = kept_audio(details, profile, audio_track);
    let copy_picture = !tone_map && copy_video_supports_source(profile, details);
    let target = target_video_dimensions(details, profile);
    Ok(Some(OfflineDownloadPlan {
        quality,
        method: if copy_picture {
            OfflineMethod::Remux
        } else {
            OfflineMethod::Convert
        },
        width: target.map(|size| size.width),
        height: target.map(|size| size.height),
        video_bitrate_bps: None,
        tone_map: media_source_is_hdr(details),
        audio,
        subtitles,
        estimated_bytes: source.file_size_bytes,
    }))
}

fn source_bitrate_bps(
    source: &MediaSourceRecord,
    details: &MediaSourceTechnicalDetails,
) -> Option<u64> {
    details.bitrate_bps.filter(|bitrate| *bitrate > 0).or_else(|| {
        let duration_ms = details.duration_ms.filter(|duration| *duration > 0)?;
        Some(source.file_size_bytes.saturating_mul(8_000) / duration_ms)
    })
}

fn estimated_bytes(
    source: &MediaSourceRecord,
    details: &MediaSourceTechnicalDetails,
    video_bitrate_bps: u64,
    audio: &[OfflineAudioChoice],
) -> u64 {
    let Some(duration_ms) = details.duration_ms.filter(|duration| *duration > 0) else {
        return source.file_size_bytes;
    };
    let audio_bps = audio
        .iter()
        .map(|track| offline_audio_bitrate_bps(track.channels))
        .sum::<u64>();
    (video_bitrate_bps + audio_bps).saturating_mul(duration_ms) / 8_000
}

/// The preferred track first, so that every player starts with it.
fn ordered_audio<'a>(
    details: &'a MediaSourceTechnicalDetails,
    preferred: Option<&'a MediaAudioTrack>,
) -> impl Iterator<Item = &'a MediaAudioTrack> {
    let first = preferred.map(|track| track.stream_index);
    preferred.into_iter().chain(
        details
            .audio_tracks
            .iter()
            .filter(move |track| Some(track.stream_index) != first),
    )
}

fn audio_choice(track: &MediaAudioTrack, copy: bool, max_channels: u32) -> OfflineAudioChoice {
    let channels = track.channels.filter(|channels| *channels > 0).unwrap_or(2);
    OfflineAudioChoice {
        stream_index: track.stream_index,
        language: track.language.clone(),
        title: track.title.clone(),
        copy,
        channels: if copy { channels } else { channels.min(max_channels) },
    }
}

/// Sound for an original-quality file: untouched where the device and an MP4 both allow it.
fn kept_audio(
    details: &MediaSourceTechnicalDetails,
    profile: &PlaybackProfile,
    preferred: Option<&MediaAudioTrack>,
) -> Vec<OfflineAudioChoice> {
    ordered_audio(details, preferred)
        .take(MAX_AUDIO_TRACKS)
        .map(|track| {
            let codec = track.codec.as_deref().map(normalize_codec).unwrap_or_default();
            let copy = matches!(
                codec.as_str(),
                "aac" | "mp3" | "ac3" | "eac3" | "alac" | "flac" | "opus"
            ) && audio_profile_supports_track(profile, Some(track));
            audio_choice(track, copy, MAX_CONVERTED_CHANNELS)
        })
        .collect()
}

/// Sound for a smaller file: stereo, and one track for each language.
fn converted_audio(
    details: &MediaSourceTechnicalDetails,
    profile: &PlaybackProfile,
) -> Vec<OfflineAudioChoice> {
    let preferred = details
        .audio_tracks
        .iter()
        .find(|track| track.is_default)
        .or_else(|| details.audio_tracks.first());
    let mut languages = Vec::new();
    ordered_audio(details, preferred)
        .filter(|track| {
            let new = !languages.contains(&track.language);
            languages.push(track.language.clone());
            new
        })
        .take(MAX_AUDIO_TRACKS)
        .map(|track| {
            let copy = track.codec.as_deref().map(normalize_codec).as_deref() == Some("aac")
                && track.channels.is_some_and(|channels| channels <= 2)
                && audio_profile_supports_track(profile, Some(track));
            audio_choice(track, copy, 2)
        })
        .collect()
}

impl<R> PlaybackService<R>
where
    R: LibraryRepository + Clone + 'static,
{
    /// How to make this quality for this device. A quality that would not be smaller is the
    /// original, and an error says why the title can't be downloaded at all.
    pub(crate) fn offline_download_plan(
        &self,
        actor: &ActorContext,
        source: &MediaSourceRecord,
        profile: &PlaybackProfile,
        quality: OfflineQuality,
    ) -> Result<OfflineDownloadPlan> {
        let details = source_details(source)?;
        let subtitles = self.offline_subtitles(source, &details)?;
        let plan = match plan_offline_download(source, &details, profile, quality, subtitles.clone())? {
            Some(plan) => plan,
            None => plan_offline_download(
                source,
                &details,
                profile,
                OfflineQuality::Original,
                subtitles,
            )?
            .ok_or_else(|| anyhow!("the original has no plan"))?,
        };
        self.check_offline_plan(actor, &plan)?;
        Ok(plan)
    }

    /// Whether the plan needs something this server or person doesn't have.
    fn check_offline_plan(&self, actor: &ActorContext, plan: &OfflineDownloadPlan) -> Result<()> {
        match plan.method {
            OfflineMethod::Direct => Ok(()),
            OfflineMethod::Remux if self.transcode.supports_hls_remux() => Ok(()),
            OfflineMethod::Convert if !actor.transcoding_allowed => {
                bail!("Your account can't convert videos for this device.")
            }
            OfflineMethod::Convert if self.transcode.supports_hls_transcode() => Ok(()),
            OfflineMethod::Remux | OfflineMethod::Convert => {
                bail!("This server can't prepare videos for this device.")
            }
        }
    }

    fn offline_subtitles(
        &self,
        source: &MediaSourceRecord,
        details: &MediaSourceTechnicalDetails,
    ) -> Result<Vec<OfflineSubtitleChoice>> {
        Ok(self
            .artifacts
            .subtitle_tracks_for_source(source, details)?
            .into_iter()
            .filter_map(|track| {
                let external = match track.delivery_kind {
                    SubtitleDeliveryKind::EmbeddedText => false,
                    SubtitleDeliveryKind::ExternalText => true,
                    SubtitleDeliveryKind::EmbeddedImage | SubtitleDeliveryKind::ExternalImage => {
                        return None;
                    }
                };
                Some(OfflineSubtitleChoice {
                    stream_index: track.stream_index,
                    external,
                    language: track.language,
                    title: track.title,
                    is_forced: track.is_forced,
                    is_sdh: track.is_sdh,
                })
            })
            .collect())
    }

    /// The work for ffmpeg. A subtitle file that can't be read is left out.
    pub(crate) fn offline_file_plan(
        &self,
        source: &MediaSourceRecord,
        plan: &OfflineDownloadPlan,
        output_path: &Path,
    ) -> Result<OfflineFilePlan> {
        let details = source_details(source)?;
        let mut subtitles = Vec::new();
        for track in &plan.subtitles {
            let subtitle_source = if track.external {
                let Some(path) = self.artifacts.text_subtitle_file(source.id, track.stream_index)?
                else {
                    continue;
                };
                OfflineSubtitleSource::File(path)
            } else {
                OfflineSubtitleSource::Embedded(track.stream_index)
            };
            subtitles.push(OfflineSubtitleTrack {
                source: subtitle_source,
                language: track.language.clone(),
                title: track.title.clone(),
                is_forced: track.is_forced,
                is_sdh: track.is_sdh,
            });
        }
        Ok(OfflineFilePlan {
            video: HlsWorkerPlan {
                method: match plan.method {
                    OfflineMethod::Direct => PlaybackMethod::DirectFile,
                    OfflineMethod::Remux => PlaybackMethod::HlsRemux,
                    OfflineMethod::Convert => PlaybackMethod::HlsTranscode,
                },
                source_path: PathBuf::from(&source.path),
                work_dir: output_path.parent().map(Path::to_path_buf).unwrap_or_default(),
                start_position_ms: 0,
                source_video: hls_source_video_from_details(&details),
                output_video_codec: HlsOutputVideoCodec::H264,
                target_video_ref_frames: None,
                target_video_level: None,
                target_video_width: plan.width,
                target_video_height: plan.height,
                target_video_bitrate_bps: plan.video_bitrate_bps,
                output_audio_mode: HlsOutputAudioMode::Aac,
                target_audio_bitrate_bps: None,
                target_audio_sample_rate_hz: None,
                target_audio_channels: None,
                tone_map_hdr_to_sdr: plan.tone_map,
                selected_audio_track_index: None,
                selected_subtitle_track: None,
                transcode_execution_path: None,
            },
            audio: plan
                .audio
                .iter()
                .map(|track| OfflineAudioTrack {
                    stream_index: track.stream_index,
                    language: track.language.clone(),
                    title: track.title.clone(),
                    copy: track.copy,
                    channels: track.channels,
                })
                .collect(),
            subtitles,
            output_path: output_path.to_path_buf(),
        })
    }
}

pub(crate) fn source_details(source: &MediaSourceRecord) -> Result<MediaSourceTechnicalDetails> {
    source
        .technical_details_json
        .as_deref()
        .map(serde_json::from_str)
        .transpose()?
        .ok_or_else(|| anyhow!("This title is still being scanned. Try again shortly."))
}

#[cfg(test)]
#[path = "offline_tests.rs"]
mod tests;
