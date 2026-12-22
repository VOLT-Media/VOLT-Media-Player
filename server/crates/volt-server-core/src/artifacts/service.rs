use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::io::{BufRead, BufReader};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::UNIX_EPOCH;

use anyhow::{Result, anyhow, bail};
use volt_model::identity::ids::{LibraryId, MediaSourceId};
use volt_model::library::{
    MediaAttachmentTrack, MediaSourceTechnicalDetails, SubtitleDeliveryKind,
};
use volt_model::player::PlayerMediaSubtitle;
use volt_model::playback::model::{
    PlaybackSubtitleRenderMode, PlaybackSubtitleTrackOption, PlaybackSubtitleTrackStatus,
    PlaybackTrackSwitchPolicy,
};

use crate::artifacts::model::{
    SeekArtifactCounts, SeekArtifactDeriveReport, SeekArtifactRecord, SeekArtifactStatus,
    SubtitleArtifactDeriveReport, SubtitleArtifactRecord, SubtitleArtifactStatus,
    SubtitleArtifactSummary, TrickplayArtifactDeriveReport, TrickplayArtifactRecord,
    TrickplayArtifactStatus,
};
use crate::artifacts::store::{
    ArtifactStore, SubtitleArtifactCandidate, TrickplayArtifactCandidate,
    TrickplayMediaSourceCandidate,
};
use crate::config::AppConfig;
use crate::library::record::MediaSourceRecord;
use crate::media_runtime::seek::{SeekArtifactBackend, SeekArtifactRequest};
use crate::media_runtime::service::MediaRuntimeService;
use crate::media_runtime::subtitle::{
    SubtitleArtifactBackend, SubtitleExtractionRequest, SubtitleFontAttachment,
    SubtitleFontAttachmentExtractionRequest,
};
use crate::media_runtime::trickplay::{TrickplayArtifactBackend, TrickplayArtifactRequest};
use crate::operations::service::OperationsService;

const SIDE_CAR_INDEX_BASE: u32 = 1_000_000;
pub const DEFAULT_TRICKPLAY_WIDTH: u32 = 320;
pub const DEFAULT_TRICKPLAY_TILE_WIDTH: u32 = 10;
pub const DEFAULT_TRICKPLAY_TILE_HEIGHT: u32 = 10;
pub const DEFAULT_TRICKPLAY_INTERVAL_MS: u64 = 10_000;
pub const DEFAULT_TRICKPLAY_QSCALE: u8 = 4;

#[derive(Debug, Clone)]
pub struct ExternalSubtitleUpload {
    pub media_source_id: MediaSourceId,
    pub source_path: String,
    pub language: String,
    pub format: String,
    pub is_forced: bool,
    pub is_sdh: bool,
    pub bytes: Vec<u8>,
}

/// Holds a file's place in the in-progress set until its subtitles are done, even if
/// the thread preparing them panics.
struct SubtitlesInProgress {
    sources: Arc<Mutex<HashSet<MediaSourceId>>>,
    media_source_id: MediaSourceId,
}

impl SubtitlesInProgress {
    fn claim(
        sources: &Arc<Mutex<HashSet<MediaSourceId>>>,
        media_source_id: MediaSourceId,
    ) -> Option<Self> {
        sources
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(media_source_id)
            .then(|| Self {
                sources: sources.clone(),
                media_source_id,
            })
    }
}

impl Drop for SubtitlesInProgress {
    fn drop(&mut self) {
        self.sources
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.media_source_id);
    }
}

#[derive(Debug, Clone)]
pub struct ArtifactService {
    store: Arc<ArtifactStore>,
    subtitles_root_dir: PathBuf,
    trickplay_root_dir: PathBuf,
    subtitle_backend: Arc<dyn SubtitleArtifactBackend>,
    seek_backend: Arc<dyn SeekArtifactBackend>,
    trickplay_backend: Arc<dyn TrickplayArtifactBackend>,
    operations: Option<OperationsService>,
    /// Files whose subtitles are being extracted for someone who is watching them.
    subtitles_in_progress: Arc<Mutex<HashSet<MediaSourceId>>>,
}

impl ArtifactService {
    pub fn new(config: &AppConfig, store: Arc<ArtifactStore>) -> Result<Self> {
        let media_runtime = MediaRuntimeService::from_config(config);
        Self::with_media_runtime(config, &media_runtime, store)
    }

    pub fn with_media_runtime(
        config: &AppConfig,
        media_runtime: &MediaRuntimeService,
        store: Arc<ArtifactStore>,
    ) -> Result<Self> {
        let subtitles_root_dir = config.subtitle_artifacts_dir.clone();
        let trickplay_root_dir = config.trickplay_artifacts_dir.clone();
        fs::create_dir_all(&subtitles_root_dir)?;
        fs::create_dir_all(&trickplay_root_dir)?;
        Ok(Self {
            store,
            subtitles_root_dir,
            trickplay_root_dir,
            subtitle_backend: media_runtime.subtitle_backend(),
            seek_backend: media_runtime.seek_backend(),
            trickplay_backend: media_runtime.trickplay_backend(),
            operations: None,
            subtitles_in_progress: Arc::default(),
        })
    }

    pub fn with_operations(mut self, operations: OperationsService) -> Self {
        self.operations = Some(operations);
        self
    }

    pub fn subtitle_tracks_for_source(
        &self,
        source: &MediaSourceRecord,
        details: &MediaSourceTechnicalDetails,
    ) -> Result<Vec<PlaybackSubtitleTrackOption>> {
        let candidates = subtitle_candidates_for_source(source, details)?;
        for stale_path in self
            .store
            .sync_subtitle_artifacts_for_source(source.id, candidates)?
        {
            let _ = fs::remove_file(stale_path);
        }
        self.cleanup_source_directory_if_unused(source.id)?;

        // A subtitle file beside the video takes milliseconds, so it is ready right away.
        for record in self.store.load_subtitle_records_for_source(source.id)? {
            if record.delivery_kind == SubtitleDeliveryKind::ExternalText
                && record.status == SubtitleArtifactStatus::Pending
            {
                self.derive_subtitle(&record)?;
            }
        }

        self.store
            .load_subtitle_records_for_source(source.id)
            .map(|records| {
                records
                    .into_iter()
                    .map(|record| subtitle_option_from_record(&record, None))
                    .collect()
            })
    }

    pub fn subtitle_artifacts_for_source(
        &self,
        media_source_id: MediaSourceId,
    ) -> Result<Vec<SubtitleArtifactSummary>> {
        self.load_records_for_source(media_source_id)
            .map(|records| {
                records
                    .into_iter()
                    .map(subtitle_summary_from_record)
                    .collect()
            })
    }

    pub(crate) fn subtitle_artifact_record(
        &self,
        media_source_id: MediaSourceId,
        stream_index: u32,
    ) -> Result<Option<SubtitleArtifactRecord>> {
        self.load_record(media_source_id, stream_index)
    }

    pub fn upload_external_subtitle(&self, upload: ExternalSubtitleUpload) -> Result<u32> {
        let language = normalized_upload_language(&upload.language)?;
        let format = normalized_upload_subtitle_format(&upload.format)?;
        let source_path = Path::new(&upload.source_path);
        let sidecar_path = unique_upload_subtitle_path(
            source_path,
            &language,
            &format,
            upload.is_forced,
            upload.is_sdh,
        )?;
        crate::safe_fs::create_new_no_follow(&sidecar_path, &upload.bytes)?;

        let stream_index = match next_external_subtitle_stream_index(
            &self.load_records_for_source(upload.media_source_id)?,
        ) {
            Ok(stream_index) => stream_index,
            Err(error) => {
                remove_file_if_exists(&sidecar_path)?;
                return Err(error);
            }
        };
        let artifact_path = self.artifact_output_path(upload.media_source_id, stream_index);
        if let Some(parent) = artifact_path.parent() {
            fs::create_dir_all(parent)?;
        }
        if let Err(error) = normalize_subtitle_sidecar(&sidecar_path, &artifact_path) {
            remove_file_if_exists(&sidecar_path)?;
            remove_file_if_exists(&artifact_path)?;
            return Err(error);
        }

        let candidate = SubtitleArtifactCandidate {
            stream_index,
            source_revision: subtitle_source_revision(&sidecar_path)?,
            subtitle_source_path: sidecar_path.display().to_string(),
            codec: Some(format),
            language: Some(language),
            title: None,
            is_default: false,
            is_forced: upload.is_forced,
            is_sdh: upload.is_sdh,
            delivery_kind: SubtitleDeliveryKind::ExternalText,
            format: Some("vtt".to_string()),
        };
        if let Err(error) = self.store.upsert_ready_subtitle_artifact(
            upload.media_source_id,
            candidate,
            artifact_path.display().to_string(),
        ) {
            remove_file_if_exists(&sidecar_path)?;
            remove_file_if_exists(&artifact_path)?;
            return Err(error);
        }
        Ok(stream_index)
    }

    pub fn delete_external_subtitle_artifact(
        &self,
        media_source_id: MediaSourceId,
        stream_index: u32,
    ) -> Result<bool> {
        let Some(record) = self.load_record(media_source_id, stream_index)? else {
            return Ok(false);
        };
        if !matches!(
            record.delivery_kind,
            SubtitleDeliveryKind::ExternalText | SubtitleDeliveryKind::ExternalImage
        ) {
            return Ok(false);
        }

        let Some(record) = self
            .store
            .delete_subtitle_artifact(media_source_id, stream_index)?
        else {
            return Ok(false);
        };

        remove_file_if_exists(Path::new(&record.subtitle_source_path))?;
        if let Some(artifact_path) = record.artifact_path.as_deref() {
            remove_file_if_exists(Path::new(artifact_path))?;
        }
        self.cleanup_source_directory_if_unused(media_source_id)?;
        Ok(true)
    }

    pub fn derive_pending_subtitles(&self, limit: u32) -> Result<SubtitleArtifactDeriveReport> {
        let limit = limit.max(1);
        let mut report = SubtitleArtifactDeriveReport {
            attempted_tracks: 0,
            ready_tracks: 0,
            failed_tracks: 0,
            last_media_source_id: None,
        };
        for record in self.list_pending_records(limit)? {
            report.attempted_tracks += 1;
            report.last_media_source_id = Some(record.media_source_id);
            if self.derive_subtitle(&record)? {
                report.ready_tracks += 1;
            } else {
                report.failed_tracks += 1;
            }
        }
        self.cleanup_orphaned_source_directories()?;
        Ok(report)
    }

    /// Extracts one pending track and records the outcome. True when it is ready.
    fn derive_subtitle(&self, record: &SubtitleArtifactRecord) -> Result<bool> {
        match self.derive_record(record) {
            Ok(artifact_path) => {
                self.mark_ready(record.media_source_id, record.stream_index, &artifact_path)?;
                Ok(true)
            }
            Err(error) => {
                self.mark_failed(
                    record.media_source_id,
                    record.stream_index,
                    &error.to_string(),
                )?;
                if let Some(operations) = self.operations.as_ref() {
                    operations.record_subtitle_artifact_failure();
                }
                Ok(false)
            }
        }
    }

    /// A text track as a WebVTT file, made now if nobody has asked for it before.
    pub(crate) fn text_subtitle_file(
        &self,
        media_source_id: MediaSourceId,
        stream_index: u32,
    ) -> Result<Option<PathBuf>> {
        let Some(record) = self.load_record(media_source_id, stream_index)? else {
            return Ok(None);
        };
        if record.status == SubtitleArtifactStatus::Pending {
            self.derive_subtitle(&record)?;
        }
        Ok(self
            .load_record(media_source_id, stream_index)?
            .filter(|record| record.status == SubtitleArtifactStatus::Ready)
            .and_then(|record| record.artifact_path)
            .map(PathBuf::from)
            .filter(|path| path.is_file()))
    }

    /// Whether a track is still waiting for extraction. Asking also starts it, in the
    /// background and with this track first: a viewer should not wait for a library job.
    pub(crate) fn subtitle_is_being_prepared(
        &self,
        media_source_id: MediaSourceId,
        stream_index: u32,
    ) -> Result<bool> {
        let pending =
            |record: &SubtitleArtifactRecord| record.status == SubtitleArtifactStatus::Pending;
        if !self
            .load_record(media_source_id, stream_index)?
            .as_ref()
            .is_some_and(pending)
        {
            return Ok(false);
        }
        let Some(in_progress) =
            SubtitlesInProgress::claim(&self.subtitles_in_progress, media_source_id)
        else {
            return Ok(true);
        };
        let artifacts = self.clone();
        std::thread::Builder::new()
            .name("volt-subtitles".to_string())
            .spawn(move || {
                let _in_progress = in_progress;
                let result = artifacts
                    .load_records_for_source(media_source_id)
                    .and_then(|mut records| {
                        records.retain(pending);
                        records.sort_by_key(|record| record.stream_index != stream_index);
                        for record in &records {
                            artifacts.derive_subtitle(record)?;
                        }
                        Ok(())
                    });
                if let Err(error) = result {
                    tracing::warn!(%media_source_id, %error, "subtitles could not be prepared");
                }
            })?;
        Ok(true)
    }

    pub fn subtitle_vtt(
        &self,
        media_source_id: MediaSourceId,
        stream_index: u32,
        media_time_origin_ms: u64,
        shift_to_origin: bool,
        range_ms: Option<Range<u64>>,
        add_vtt_time_map: bool,
    ) -> Result<Option<String>> {
        let record = self
            .load_record(media_source_id, stream_index)?
            .filter(|record| record.status == SubtitleArtifactStatus::Ready);
        let Some(record) = record else {
            return Ok(None);
        };
        let artifact_path = record
            .artifact_path
            .ok_or_else(|| anyhow!("subtitle artifact is missing a file path"))?;
        let mut contents = fs::read_to_string(artifact_path)?;
        if shift_to_origin {
            contents = shift_webvtt(&contents, media_time_origin_ms);
        }
        if let Some(range_ms) = range_ms {
            contents = filter_webvtt_range(&contents, range_ms);
        }
        if add_vtt_time_map {
            contents = add_webvtt_time_map(&contents);
        }
        Ok(Some(contents))
    }

    pub fn derive_pending_seek_artifacts(&self, limit: u32) -> Result<SeekArtifactDeriveReport> {
        let limit = limit.max(1);
        self.sync_seek_artifact_candidates(limit)?;
        let mut report = SeekArtifactDeriveReport {
            attempted_sources: 0,
            ready_sources: 0,
            failed_sources: 0,
            last_media_source_id: None,
        };
        for record in self.list_pending_seek_records(limit)? {
            report.attempted_sources += 1;
            report.last_media_source_id = Some(record.media_source_id);
            match self.derive_seek_record(&record) {
                Ok(output) => {
                    self.mark_seek_ready(record.media_source_id, &output)?;
                    report.ready_sources += 1;
                }
                Err(error) => {
                    self.mark_seek_failed(record.media_source_id, &error.to_string())?;
                    if let Some(operations) = self.operations.as_ref() {
                        operations.record_seek_artifact_failure();
                    }
                    report.failed_sources += 1;
                }
            }
        }
        Ok(report)
    }

    pub fn seek_artifact_counts(&self, root_id: Option<LibraryId>) -> Result<SeekArtifactCounts> {
        self.store.seek_artifact_counts(root_id)
    }

    pub fn ready_seek_artifact(
        &self,
        media_source_id: MediaSourceId,
    ) -> Result<Option<SeekArtifactRecord>> {
        Ok(self
            .load_seek_record(media_source_id)?
            .filter(|record| record.status == SeekArtifactStatus::Ready))
    }

    pub fn ready_trickplay_artifact(
        &self,
        media_source_id: MediaSourceId,
        width: u32,
    ) -> Result<Option<TrickplayArtifactRecord>> {
        Ok(self
            .load_trickplay_record(media_source_id, width)?
            .filter(|record| record.status == TrickplayArtifactStatus::Ready)
            .filter(|record| trickplay_tile_path(record, 0).is_file()))
    }

    pub fn derive_pending_trickplay_artifacts(
        &self,
        limit: u32,
    ) -> Result<TrickplayArtifactDeriveReport> {
        let limit = limit.max(1);
        self.sync_trickplay_artifact_candidates(limit)?;
        let mut report = TrickplayArtifactDeriveReport {
            attempted_sources: 0,
            ready_sources: 0,
            failed_sources: 0,
            last_media_source_id: None,
        };
        for record in self.list_pending_trickplay_records(limit)? {
            report.attempted_sources += 1;
            report.last_media_source_id = Some(record.media_source_id);
            match self.derive_trickplay_record(&record) {
                Ok(output) => {
                    self.mark_trickplay_ready(
                        record.media_source_id,
                        record.width,
                        output.tile_count,
                    )?;
                    report.ready_sources += 1;
                }
                Err(error) => {
                    self.mark_trickplay_failed(
                        record.media_source_id,
                        record.width,
                        &error.to_string(),
                    )?;
                    report.failed_sources += 1;
                }
            }
        }
        Ok(report)
    }

    pub(crate) fn ensure_subtitle_font_attachments(
        &self,
        source: &MediaSourceRecord,
        details: &MediaSourceTechnicalDetails,
    ) -> Result<Option<PathBuf>> {
        let fonts_dir = self.subtitle_fonts_directory(source.id);
        let attachments = subtitle_font_attachment_requests(details, &fonts_dir);
        if attachments.is_empty() {
            return Ok(None);
        }
        if attachments
            .iter()
            .all(|attachment| attachment.output_path().is_file())
        {
            return Ok(Some(fonts_dir));
        }

        let missing_attachments = attachments
            .iter()
            .filter(|attachment| !attachment.output_path().is_file())
            .cloned()
            .collect::<Vec<_>>();
        self.subtitle_backend.extract_embedded_font_attachments(
            &SubtitleFontAttachmentExtractionRequest {
                source_path: PathBuf::from(&source.path),
                attachments: missing_attachments,
                has_video_or_audio_streams: media_source_has_video_or_audio_streams(details),
            },
        )?;

        let missing = attachments
            .iter()
            .filter(|attachment| !attachment.output_path().is_file())
            .map(|attachment| attachment.output_path().display().to_string())
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            bail!(
                "subtitle font attachment extraction did not produce expected files: {}",
                missing.join(", ")
            );
        }

        Ok(Some(fonts_dir))
    }

    fn derive_record(&self, record: &SubtitleArtifactRecord) -> Result<String> {
        let output_path = self.artifact_output_path(record.media_source_id, record.stream_index);
        if let Some(parent) = output_path.parent() {
            fs::create_dir_all(parent)?;
        }
        match record.delivery_kind {
            SubtitleDeliveryKind::EmbeddedText => {
                self.subtitle_backend.extract_embedded_text_to_webvtt(
                    &SubtitleExtractionRequest {
                        source_path: PathBuf::from(&record.subtitle_source_path),
                        stream_index: record.stream_index,
                        output_path: output_path.clone(),
                    },
                )?;
            }
            SubtitleDeliveryKind::ExternalText => {
                normalize_subtitle_sidecar(Path::new(&record.subtitle_source_path), &output_path)?;
            }
            SubtitleDeliveryKind::EmbeddedImage | SubtitleDeliveryKind::ExternalImage => {
                bail!("image subtitles do not produce WebVTT artifacts");
            }
        }
        Ok(output_path.display().to_string())
    }

    fn sync_seek_artifact_candidates(&self, limit: u32) -> Result<()> {
        self.store.sync_seek_artifact_candidates(limit)
    }

    fn sync_trickplay_artifact_candidates(&self, limit: u32) -> Result<()> {
        let candidates = self
            .store
            .list_trickplay_media_source_candidates(limit)?
            .into_iter()
            .map(|candidate| self.trickplay_candidate(candidate))
            .collect::<Result<Vec<_>>>()?;
        self.store.sync_trickplay_artifact_candidates(candidates)
    }

    fn derive_seek_record(
        &self,
        record: &SeekArtifactRecord,
    ) -> Result<crate::media_runtime::seek::SeekArtifactOutput> {
        self.seek_backend
            .derive_seek_artifact(&SeekArtifactRequest {
                source_path: PathBuf::from(
                    &self
                        .store
                        .lookup_media_source_path(record.media_source_id)?,
                ),
            })
    }

    fn derive_trickplay_record(
        &self,
        record: &TrickplayArtifactRecord,
    ) -> Result<crate::media_runtime::trickplay::TrickplayArtifactOutput> {
        let source = self
            .store
            .lookup_trickplay_source_input(record.media_source_id)?;
        self.trickplay_backend
            .derive_trickplay_artifact(&TrickplayArtifactRequest {
                source_path: PathBuf::from(source.source_path),
                output_dir: PathBuf::from(&record.output_dir),
                width: record.width,
                height: record.height,
                tile_width: record.tile_width,
                tile_height: record.tile_height,
                interval_ms: record.interval_ms,
                qscale: DEFAULT_TRICKPLAY_QSCALE,
                expected_tile_count: record.tile_count,
                source_video_codec: source.video_codec,
                source_video_bit_depth: source.video_bit_depth,
            })
    }

    fn trickplay_candidate(
        &self,
        candidate: TrickplayMediaSourceCandidate,
    ) -> Result<TrickplayArtifactCandidate> {
        let width = DEFAULT_TRICKPLAY_WIDTH.min(candidate.source_width).max(1);
        let height =
            scaled_trickplay_height(candidate.source_width, candidate.source_height, width);
        let thumbnails_per_tile = DEFAULT_TRICKPLAY_TILE_WIDTH * DEFAULT_TRICKPLAY_TILE_HEIGHT;
        let thumbnail_count = thumbnail_count(candidate.duration_ms, DEFAULT_TRICKPLAY_INTERVAL_MS);
        let tile_count = thumbnail_count.div_ceil(thumbnails_per_tile).max(1);
        let output_dir = self
            .trickplay_root_dir
            .join(candidate.media_source_id.to_string())
            .join(format!(
                "{} - {}x{}",
                width, DEFAULT_TRICKPLAY_TILE_WIDTH, DEFAULT_TRICKPLAY_TILE_HEIGHT
            ))
            .to_string_lossy()
            .into_owned();
        Ok(TrickplayArtifactCandidate {
            media_source_id: candidate.media_source_id,
            source_revision: candidate.source_revision,
            width,
            height,
            tile_width: DEFAULT_TRICKPLAY_TILE_WIDTH,
            tile_height: DEFAULT_TRICKPLAY_TILE_HEIGHT,
            interval_ms: DEFAULT_TRICKPLAY_INTERVAL_MS,
            thumbnail_count,
            tile_count,
            output_dir,
        })
    }

    fn mark_ready(
        &self,
        media_source_id: MediaSourceId,
        stream_index: u32,
        artifact_path: &str,
    ) -> Result<()> {
        self.store
            .mark_subtitle_ready(media_source_id, stream_index, artifact_path)
    }

    fn mark_failed(
        &self,
        media_source_id: MediaSourceId,
        stream_index: u32,
        failure_summary: &str,
    ) -> Result<()> {
        self.store
            .mark_subtitle_failed(media_source_id, stream_index, failure_summary)
    }

    fn mark_seek_ready(
        &self,
        media_source_id: MediaSourceId,
        output: &crate::media_runtime::seek::SeekArtifactOutput,
    ) -> Result<()> {
        self.store.mark_seek_ready(media_source_id, output)
    }

    fn mark_seek_failed(
        &self,
        media_source_id: MediaSourceId,
        failure_summary: &str,
    ) -> Result<()> {
        self.store
            .mark_seek_failed(media_source_id, failure_summary)
    }

    fn mark_trickplay_ready(
        &self,
        media_source_id: MediaSourceId,
        width: u32,
        tile_count: u32,
    ) -> Result<()> {
        self.store
            .mark_trickplay_ready(media_source_id, width, tile_count)
    }

    fn mark_trickplay_failed(
        &self,
        media_source_id: MediaSourceId,
        width: u32,
        failure_summary: &str,
    ) -> Result<()> {
        self.store
            .mark_trickplay_failed(media_source_id, width, failure_summary)
    }

    fn load_records_for_source(
        &self,
        media_source_id: MediaSourceId,
    ) -> Result<Vec<SubtitleArtifactRecord>> {
        self.store.load_subtitle_records_for_source(media_source_id)
    }

    fn load_record(
        &self,
        media_source_id: MediaSourceId,
        stream_index: u32,
    ) -> Result<Option<SubtitleArtifactRecord>> {
        self.store
            .load_subtitle_record(media_source_id, stream_index)
    }

    fn load_seek_record(
        &self,
        media_source_id: MediaSourceId,
    ) -> Result<Option<SeekArtifactRecord>> {
        self.store.load_seek_record(media_source_id)
    }

    fn load_trickplay_record(
        &self,
        media_source_id: MediaSourceId,
        width: u32,
    ) -> Result<Option<TrickplayArtifactRecord>> {
        self.store.load_trickplay_record(media_source_id, width)
    }

    fn list_pending_records(&self, limit: u32) -> Result<Vec<SubtitleArtifactRecord>> {
        self.store.list_pending_subtitle_records(limit)
    }

    fn list_pending_seek_records(&self, limit: u32) -> Result<Vec<SeekArtifactRecord>> {
        self.store.list_pending_seek_records(limit)
    }

    fn list_pending_trickplay_records(&self, limit: u32) -> Result<Vec<TrickplayArtifactRecord>> {
        self.store.list_pending_trickplay_records(limit)
    }

    fn artifact_output_path(&self, media_source_id: MediaSourceId, stream_index: u32) -> PathBuf {
        self.subtitles_root_dir
            .join(media_source_id.to_string())
            .join(format!("{stream_index}.vtt"))
    }

    fn artifact_source_directory(&self, media_source_id: MediaSourceId) -> PathBuf {
        self.subtitles_root_dir.join(media_source_id.to_string())
    }

    fn subtitle_fonts_directory(&self, media_source_id: MediaSourceId) -> PathBuf {
        self.artifact_source_directory(media_source_id)
            .join("fonts")
    }

    fn cleanup_source_directory_if_unused(&self, media_source_id: MediaSourceId) -> Result<()> {
        if self.source_has_artifacts(media_source_id)? {
            return Ok(());
        }
        remove_directory_if_exists(&self.artifact_source_directory(media_source_id))
    }

    fn cleanup_orphaned_source_directories(&self) -> Result<()> {
        if !self.subtitles_root_dir.exists() {
            return Ok(());
        }
        let active_media_sources = self.active_artifact_source_ids()?;
        for entry in fs::read_dir(&self.subtitles_root_dir)? {
            let entry = match entry {
                Ok(entry) => entry,
                Err(_) => continue,
            };
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(directory_name) = path.file_name().and_then(|value| value.to_str()) else {
                continue;
            };
            if !active_media_sources.contains(directory_name) {
                remove_directory_if_exists(&path)?;
            }
        }
        Ok(())
    }

    fn source_has_artifacts(&self, media_source_id: MediaSourceId) -> Result<bool> {
        self.store.source_has_subtitle_artifacts(media_source_id)
    }

    fn active_artifact_source_ids(&self) -> Result<BTreeSet<String>> {
        self.store.active_subtitle_source_ids()
    }
}

fn media_source_revision(source: &MediaSourceRecord) -> String {
    format!(
        "{}:{}",
        source.source_signature_scheme, source.source_signature_value
    )
}

fn media_source_has_video_or_audio_streams(details: &MediaSourceTechnicalDetails) -> bool {
    details.video_codec.is_some() || !details.audio_tracks.is_empty()
}

fn normalized_upload_language(language: &str) -> Result<String> {
    let language = language.trim().to_ascii_lowercase();
    if language.is_empty() {
        bail!("subtitle language is required");
    }
    if language.contains('/') || language.contains('\\') {
        bail!("subtitle language contains invalid characters");
    }
    Ok(language)
}

fn normalized_upload_subtitle_format(format: &str) -> Result<String> {
    let format = format.trim().trim_start_matches('.').to_ascii_lowercase();
    if !matches!(format.as_str(), "srt" | "vtt" | "ass" | "ssa") {
        bail!("unsupported subtitle format: '{format}'");
    }
    Ok(format)
}

pub fn trickplay_tile_path(record: &TrickplayArtifactRecord, index: u32) -> PathBuf {
    PathBuf::from(&record.output_dir).join(format!("{index}.jpg"))
}

fn scaled_trickplay_height(source_width: u32, source_height: u32, target_width: u32) -> u32 {
    if source_width == 0 || source_height == 0 {
        return target_width.max(1);
    }
    let numerator = u64::from(source_height) * u64::from(target_width);
    let mut height = ((numerator + (u64::from(source_width) / 2)) / u64::from(source_width))
        .clamp(1, u64::from(u32::MAX)) as u32;
    if height > 1 && height % 2 == 1 {
        height += 1;
    }
    height
}

fn thumbnail_count(duration_ms: u64, interval_ms: u64) -> u32 {
    let interval_ms = interval_ms.max(1);
    let count = duration_ms.div_ceil(interval_ms).max(1);
    u32::try_from(count).unwrap_or(u32::MAX)
}

fn subtitle_font_attachment_requests(
    details: &MediaSourceTechnicalDetails,
    fonts_dir: &Path,
) -> Vec<SubtitleFontAttachment> {
    let mut seen_names = BTreeSet::new();
    details
        .attachment_tracks
        .iter()
        .filter(|attachment| is_subtitle_font_attachment(attachment))
        .filter_map(|attachment| {
            let file_name = safe_attachment_file_name(attachment)?;
            if !seen_names.insert(file_name.clone()) {
                return None;
            }
            Some(SubtitleFontAttachment {
                stream_index: attachment.stream_index,
                output_path: fonts_dir.join(file_name),
            })
        })
        .collect()
}

fn is_subtitle_font_attachment(attachment: &MediaAttachmentTrack) -> bool {
    if attachment.attached_picture
        || attachment
            .codec
            .as_deref()
            .is_some_and(|codec| codec.eq_ignore_ascii_case("mjpeg"))
    {
        return false;
    }

    let Some(file_name) = attachment.file_name.as_deref() else {
        return false;
    };
    let file_name = file_name.trim().to_ascii_lowercase();
    let extension = Path::new(&file_name)
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    if matches!(extension, "ttf" | "ttc" | "otf" | "otc" | "woff" | "woff2") {
        return true;
    }

    let mime_type = attachment
        .mime_type
        .as_deref()
        .unwrap_or_default()
        .to_ascii_lowercase();
    mime_type.contains("font") || mime_type.contains("truetype") || mime_type.contains("opentype")
}

fn safe_attachment_file_name(attachment: &MediaAttachmentTrack) -> Option<String> {
    let file_name = attachment.file_name.as_deref()?.trim();
    if file_name.is_empty() {
        return None;
    }
    let base_name = file_name
        .rsplit(['/', '\\'])
        .next()
        .and_then(|value| Path::new(value).file_name())
        .and_then(|value| value.to_str())?
        .trim();
    if base_name.is_empty() || base_name == "." || base_name == ".." {
        return None;
    }
    Some(base_name.to_string())
}

fn subtitle_candidates_for_source(
    source: &MediaSourceRecord,
    details: &MediaSourceTechnicalDetails,
) -> Result<Vec<SubtitleArtifactCandidate>> {
    let mut candidates = details
        .subtitle_tracks
        .iter()
        .map(|track| SubtitleArtifactCandidate {
            stream_index: track.stream_index,
            source_revision: media_source_revision(source),
            subtitle_source_path: source.path.clone(),
            codec: track.codec.clone(),
            language: track.language.clone(),
            title: track.title.clone(),
            is_default: track.is_default,
            is_forced: track.is_forced,
            is_sdh: track.is_sdh,
            delivery_kind: track.delivery_kind,
            format: matches!(track.delivery_kind, SubtitleDeliveryKind::EmbeddedText)
                .then(|| "vtt".to_string()),
        })
        .collect::<Vec<_>>();
    let sidecars = discover_external_sidecars(Path::new(&source.path))?;
    for (offset, sidecar) in sidecars.into_iter().enumerate() {
        candidates.push(SubtitleArtifactCandidate {
            stream_index: SIDE_CAR_INDEX_BASE + offset as u32,
            source_revision: subtitle_source_revision(&sidecar.path)?,
            subtitle_source_path: sidecar.path.display().to_string(),
            codec: Some(sidecar.codec),
            language: sidecar.language,
            title: sidecar.title,
            is_default: sidecar.is_default,
            is_forced: sidecar.is_forced,
            is_sdh: sidecar.is_sdh,
            delivery_kind: SubtitleDeliveryKind::ExternalText,
            format: Some("vtt".to_string()),
        });
    }
    candidates.sort_by_key(|candidate| candidate.stream_index);
    Ok(candidates)
}

fn unique_upload_subtitle_path(
    source_path: &Path,
    language: &str,
    format: &str,
    is_forced: bool,
    is_sdh: bool,
) -> Result<PathBuf> {
    let parent = source_path
        .parent()
        .ok_or_else(|| anyhow!("media source is missing a parent directory"))?;
    let stem = source_path
        .file_stem()
        .and_then(|value| value.to_str())
        .ok_or_else(|| anyhow!("media source is missing a valid file stem"))?;
    let mut base_name = format!("{stem}.{language}");
    if is_forced {
        base_name.push_str(".forced");
    }
    if is_sdh {
        base_name.push_str(".sdh");
    }

    // `symlink_metadata` also sees dangling symlinks, which `exists()` reports as vacant.
    let vacant = |path: &Path| fs::symlink_metadata(path).is_err();
    let first = parent.join(format!("{base_name}.{format}"));
    if vacant(&first) {
        return Ok(first);
    }
    for counter in 0..10_000 {
        let candidate = parent.join(format!("{base_name}.{counter}.{format}"));
        if vacant(&candidate) {
            return Ok(candidate);
        }
    }
    bail!("could not allocate a unique subtitle file name")
}

fn next_external_subtitle_stream_index(records: &[SubtitleArtifactRecord]) -> Result<u32> {
    let Some(max_index) = records
        .iter()
        .filter(|record| record.stream_index >= SIDE_CAR_INDEX_BASE)
        .map(|record| record.stream_index)
        .max()
    else {
        return Ok(SIDE_CAR_INDEX_BASE);
    };
    max_index
        .checked_add(1)
        .ok_or_else(|| anyhow!("no subtitle stream indexes are available"))
}

fn subtitle_option_from_record(
    record: &SubtitleArtifactRecord,
    delivery_url: Option<String>,
) -> PlaybackSubtitleTrackOption {
    let requires_transcode = matches!(
        record.delivery_kind,
        SubtitleDeliveryKind::EmbeddedImage | SubtitleDeliveryKind::ExternalImage
    );
    PlaybackSubtitleTrackOption {
        stream_index: record.stream_index,
        codec: record.codec.clone(),
        language: record.language.clone(),
        is_default: record.is_default,
        is_forced: record.is_forced,
        is_sdh: record.is_sdh,
        title: record.title.clone(),
        delivery_kind: record.delivery_kind,
        status: match record.status {
            SubtitleArtifactStatus::Ready => PlaybackSubtitleTrackStatus::Ready,
            SubtitleArtifactStatus::Pending => PlaybackSubtitleTrackStatus::Pending,
            SubtitleArtifactStatus::Failed => PlaybackSubtitleTrackStatus::Unavailable,
        },
        render_mode: if requires_transcode {
            PlaybackSubtitleRenderMode::BurnIn
        } else {
            PlaybackSubtitleRenderMode::NativeText
        },
        switch_policy: if requires_transcode {
            PlaybackTrackSwitchPolicy::RestartPlayback
        } else {
            PlaybackTrackSwitchPolicy::Seamless
        },
        requires_transcode,
        delivery_url,
    }
}

fn subtitle_summary_from_record(record: SubtitleArtifactRecord) -> SubtitleArtifactSummary {
    SubtitleArtifactSummary {
        id: format!("{}:{}", record.media_source_id, record.stream_index),
        media_source_id: record.media_source_id,
        stream_index: record.stream_index,
        codec: record.codec,
        language: record.language,
        title: record.title,
        is_default: record.is_default,
        is_forced: record.is_forced,
        is_sdh: record.is_sdh,
        delivery_kind: record.delivery_kind,
        status: record.status,
        format: record.format,
        failure_summary: record.failure_summary,
        updated_at_ms: record.updated_at_ms,
        failed_at_ms: record.failed_at_ms,
    }
}

#[derive(Debug)]
struct DiscoveredSidecar {
    path: PathBuf,
    codec: String,
    language: Option<String>,
    title: Option<String>,
    is_default: bool,
    is_forced: bool,
    is_sdh: bool,
}

/// Subtitle files beside a video, which the player offers next to the ones inside it.
pub(crate) fn subtitle_files_beside(source_path: &str) -> Vec<PlayerMediaSubtitle> {
    // A video that cannot be found right now has no list to add to.
    discover_external_sidecars(Path::new(source_path))
        .unwrap_or_default()
        .into_iter()
        .map(|sidecar| PlayerMediaSubtitle {
            language: sidecar.language,
            title: sidecar.title,
            is_forced: sidecar.is_forced,
            is_sdh: sidecar.is_sdh,
        })
        .collect()
}

fn discover_external_sidecars(source_path: &Path) -> Result<Vec<DiscoveredSidecar>> {
    let parent = source_path
        .parent()
        .ok_or_else(|| anyhow!("media source is missing a parent directory"))?;
    let stem = source_path
        .file_stem()
        .and_then(|value| value.to_str())
        .ok_or_else(|| anyhow!("media source is missing a valid file stem"))?;
    let mut directories = vec![parent.to_path_buf()];
    for extra in ["Subs", "Subtitles"] {
        let candidate = parent.join(extra);
        if candidate.is_dir() {
            directories.push(candidate);
        }
    }

    let mut matches = Vec::new();
    for directory in directories {
        let read_dir = match fs::read_dir(&directory) {
            Ok(read_dir) => read_dir,
            Err(_) => continue,
        };
        for entry in read_dir.flatten() {
            let path = entry.path();
            // Never pick up a symlinked sidecar: it could point at any server file.
            if !entry.file_type().is_ok_and(|file_type| file_type.is_file()) {
                continue;
            }
            let Some(extension) = path
                .extension()
                .and_then(|value| value.to_str())
                .map(|value| value.to_ascii_lowercase())
            else {
                continue;
            };
            if !matches!(extension.as_str(), "srt" | "vtt" | "ass" | "ssa") {
                continue;
            }
            let Some(sidecar_stem) = path.file_stem().and_then(|value| value.to_str()) else {
                continue;
            };
            let suffix = if sidecar_stem == stem {
                ""
            } else if let Some(suffix) = sidecar_stem.strip_prefix(&format!("{stem}.")) {
                suffix
            } else {
                continue;
            };
            let metadata = parse_sidecar_suffix(suffix);
            let is_default = metadata.language.is_none() && !metadata.is_forced && !metadata.is_sdh;
            matches.push(DiscoveredSidecar {
                path,
                codec: extension,
                language: metadata.language,
                title: metadata.title,
                is_default,
                is_forced: metadata.is_forced,
                is_sdh: metadata.is_sdh,
            });
        }
    }

    matches.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(matches)
}

#[derive(Debug)]
struct ParsedSidecarSuffix {
    language: Option<String>,
    title: Option<String>,
    is_forced: bool,
    is_sdh: bool,
}

fn parse_sidecar_suffix(suffix: &str) -> ParsedSidecarSuffix {
    let mut language = None;
    let mut title_tokens = Vec::new();
    let mut is_forced = false;
    let mut is_sdh = false;
    for token in suffix.split('.').filter(|token| !token.is_empty()) {
        let normalized = token.trim().to_ascii_lowercase();
        if matches!(normalized.as_str(), "forced") {
            is_forced = true;
            continue;
        }
        if matches!(normalized.as_str(), "sdh" | "hi" | "cc") {
            is_sdh = true;
            continue;
        }
        if language.is_none() && looks_like_language_token(&normalized) {
            language = Some(token.to_string());
            continue;
        }
        title_tokens.push(token.to_string());
    }
    ParsedSidecarSuffix {
        language,
        title: (!title_tokens.is_empty()).then(|| title_tokens.join(" ")),
        is_forced,
        is_sdh,
    }
}

fn looks_like_language_token(value: &str) -> bool {
    let parts = value.split('-').collect::<Vec<_>>();
    if parts.is_empty() || parts.len() > 2 {
        return false;
    }
    parts.iter().all(|part| {
        let len = part.len();
        (2..=8).contains(&len) && part.chars().all(|char| char.is_ascii_alphabetic())
    })
}

fn subtitle_source_revision(path: &Path) -> Result<String> {
    let metadata = fs::metadata(path)?;
    let modified_at_ms = metadata
        .modified()?
        .duration_since(UNIX_EPOCH)
        .map_err(|error| anyhow!("subtitle file has invalid modification time: {error}"))?
        .as_millis();
    // The suffix counts changes to the conversion, so subtitles converted before one are redone.
    Ok(format!("{}-{modified_at_ms}-v2", metadata.len()))
}

fn normalize_subtitle_sidecar(source_path: &Path, output_path: &Path) -> Result<()> {
    let extension = source_path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if fs::symlink_metadata(source_path)?.file_type().is_symlink() {
        bail!("subtitle sidecar is a symbolic link");
    }
    let contents = decode_subtitle(&fs::read(source_path)?);
    let normalized = match extension.as_str() {
        "vtt" => ensure_webvtt_header(&contents),
        "srt" => srt_to_webvtt(&contents),
        "ass" | "ssa" => ass_to_webvtt(&contents),
        _ => bail!("unsupported subtitle sidecar format: {extension}"),
    };
    fs::write(output_path, normalized)?;
    Ok(())
}

/// Reads subtitle text in whatever encoding it was saved in, with plain line endings. Many
/// downloaded subtitles are not UTF-8.
fn decode_subtitle(bytes: &[u8]) -> String {
    let encoding = match encoding_rs::Encoding::for_bom(bytes) {
        Some((encoding, _)) => encoding,
        None if std::str::from_utf8(bytes).is_ok() => encoding_rs::UTF_8,
        None => {
            let mut detector = chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Allow);
            detector.feed(bytes, true);
            detector.guess(None, chardetng::Utf8Detection::Deny)
        }
    };
    let (text, _, _) = encoding.decode(bytes);
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn ensure_webvtt_header(contents: &str) -> String {
    let trimmed = contents.trim_start_matches('\u{feff}');
    if trimmed.starts_with("WEBVTT") {
        trimmed.to_string()
    } else {
        format!("WEBVTT\n\n{trimmed}")
    }
}

/// Cues are separated by exactly one blank line, because everything that later cuts or shifts
/// the subtitles splits them there.
fn srt_to_webvtt(contents: &str) -> String {
    let mut output = vec!["WEBVTT".to_string()];
    let mut lines = contents.trim_start_matches('\u{feff}').lines().peekable();
    let mut in_cue = false;
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        let is_cue_number = trimmed.chars().all(|character| character.is_ascii_digit())
            && lines.peek().is_some_and(|next| next.contains("-->"));
        if trimmed.is_empty() || is_cue_number {
            continue;
        }
        if trimmed.contains("-->") {
            let timing = trimmed.replace(',', ".");
            output.push(String::new());
            output.push(match parse_webvtt_time_range(&timing) {
                Some((start, end)) => format!(
                    "{} --> {}",
                    format_webvtt_timestamp(start),
                    format_webvtt_timestamp(end)
                ),
                None => timing,
            });
            in_cue = true;
        } else if in_cue {
            let text = strip_ass_tags(trimmed);
            if !text.is_empty() {
                output.push(text);
            }
        }
    }
    output.push(String::new());
    output.join("\n")
}

fn ass_to_webvtt(contents: &str) -> String {
    let reader = BufReader::new(contents.as_bytes());
    let mut lines = vec!["WEBVTT".to_string(), String::new()];
    for line in reader.lines().map_while(Result::ok) {
        if !line.starts_with("Dialogue:") {
            continue;
        }
        let payload = line.trim_start_matches("Dialogue:").trim();
        let parts = payload.splitn(10, ',').collect::<Vec<_>>();
        if parts.len() < 10 {
            continue;
        }
        let start = ass_timestamp_to_webvtt(parts[1]);
        let end = ass_timestamp_to_webvtt(parts[2]);
        let text = strip_ass_tags(parts[9]);
        lines.push(format!("{start} --> {end}"));
        lines.push(text);
        lines.push(String::new());
    }
    lines.join("\n")
}

fn ass_timestamp_to_webvtt(value: &str) -> String {
    let mut segments = value.trim().split(':').collect::<Vec<_>>();
    if segments.len() != 3 {
        return value.trim().to_string();
    }
    let hours = segments.remove(0);
    let minutes = segments.remove(0);
    let (seconds, centiseconds) = segments[0].split_once('.').unwrap_or((segments[0], "0"));
    format!(
        "{hours:0>2}:{minutes:0>2}:{seconds:0>2}.{:0<3}",
        centiseconds
    )
}

fn strip_ass_tags(value: &str) -> String {
    let mut text = value.replace("\\N", "\n").replace("\\n", "\n");
    while let Some(start) = text.find("{\\") {
        if let Some(end) = text[start..].find('}') {
            text.replace_range(start..start + end + 1, "");
        } else {
            break;
        }
    }
    text
}

fn shift_webvtt(contents: &str, origin_ms: u64) -> String {
    let trimmed = contents.trim_start_matches('\u{feff}');
    let mut output = vec!["WEBVTT".to_string(), String::new()];
    let mut blocks = trimmed.split("\n\n");
    let _ = blocks.next();
    for block in blocks {
        let mut lines = block.lines().map(str::to_owned).collect::<Vec<_>>();
        if lines.is_empty() {
            continue;
        }
        let time_line_index = lines.iter().position(|line| line.contains("-->"));
        let Some(time_line_index) = time_line_index else {
            continue;
        };
        let Some((start, end)) = parse_webvtt_time_range(&lines[time_line_index]) else {
            continue;
        };
        if end <= origin_ms {
            continue;
        }
        let shifted_start = start.saturating_sub(origin_ms);
        let shifted_end = end.saturating_sub(origin_ms);
        lines[time_line_index] = format!(
            "{} --> {}",
            format_webvtt_timestamp(shifted_start),
            format_webvtt_timestamp(shifted_end)
        );
        if time_line_index > 0 {
            for line in &lines[..time_line_index] {
                output.push(line.clone());
            }
        }
        output.push(lines[time_line_index].clone());
        for line in &lines[time_line_index + 1..] {
            output.push(line.clone());
        }
        output.push(String::new());
    }
    output.join("\n")
}

fn filter_webvtt_range(contents: &str, range_ms: Range<u64>) -> String {
    let trimmed = contents.trim_start_matches('\u{feff}');
    let mut output = vec!["WEBVTT".to_string(), String::new()];
    let mut blocks = trimmed.split("\n\n");
    let _ = blocks.next();
    for block in blocks {
        let lines = block.lines().map(str::to_owned).collect::<Vec<_>>();
        if lines.is_empty() {
            continue;
        }
        let time_line_index = lines.iter().position(|line| line.contains("-->"));
        let Some(time_line_index) = time_line_index else {
            continue;
        };
        let Some((start, end)) = parse_webvtt_time_range(&lines[time_line_index]) else {
            continue;
        };
        if end <= range_ms.start || start >= range_ms.end {
            continue;
        }
        output.extend(lines);
        output.push(String::new());
    }
    output.join("\n")
}

fn add_webvtt_time_map(contents: &str) -> String {
    let trimmed = contents.trim_start_matches('\u{feff}');
    if !trimmed.starts_with("WEBVTT") || trimmed.contains("X-TIMESTAMP-MAP=") {
        return trimmed.to_string();
    }

    let mut lines = trimmed.lines();
    let Some(header) = lines.next() else {
        return "WEBVTT\nX-TIMESTAMP-MAP=MPEGTS:900000,LOCAL:00:00:00.000\n".to_string();
    };
    let mut output = vec![
        header.to_string(),
        "X-TIMESTAMP-MAP=MPEGTS:900000,LOCAL:00:00:00.000".to_string(),
    ];
    output.extend(lines.map(str::to_string));
    format!("{}\n", output.join("\n"))
}

fn remove_directory_if_exists(path: &Path) -> Result<()> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn remove_file_if_exists(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn parse_webvtt_time_range(line: &str) -> Option<(u64, u64)> {
    let (start, end) = line.split_once("-->")?;
    let start = start.trim().split_whitespace().next()?;
    let end = end.trim().split_whitespace().next()?;
    Some((parse_webvtt_timestamp(start)?, parse_webvtt_timestamp(end)?))
}

fn parse_webvtt_timestamp(value: &str) -> Option<u64> {
    let (time, millis) = value.split_once('.')?;
    let millis = millis.get(..3)?.parse::<u64>().ok()?;
    let segments = time.split(':').collect::<Vec<_>>();
    let (hours, minutes, seconds) = match segments.as_slice() {
        [hours, minutes, seconds] => (
            hours.parse::<u64>().ok()?,
            minutes.parse::<u64>().ok()?,
            seconds.parse::<u64>().ok()?,
        ),
        [minutes, seconds] => (
            0,
            minutes.parse::<u64>().ok()?,
            seconds.parse::<u64>().ok()?,
        ),
        _ => return None,
    };
    Some((((hours * 60) + minutes) * 60 + seconds) * 1000 + millis)
}

fn format_webvtt_timestamp(value_ms: u64) -> String {
    let total_seconds = value_ms / 1000;
    let millis = value_ms % 1000;
    let hours = total_seconds / 3600;
    let minutes = (total_seconds % 3600) / 60;
    let seconds = total_seconds % 60;
    format!("{hours:02}:{minutes:02}:{seconds:02}.{millis:03}")
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, channel};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use anyhow::Result;
    use tempfile::tempdir;
    use volt_model::identity::ids::{LibraryId, MediaSourceId};
    use volt_model::library::{
        MediaAttachmentTrack, MediaSourceAvailability, MediaSourceProbeStatus,
        MediaSourceTechnicalDetails, MediaSubtitleTrack, SubtitleDeliveryKind,
    };
    use volt_model::media_runtime::{
        MediaBackendCapabilities, MediaBackendKind, MediaBackendStatus, MediaHardwareAcceleration,
        MediaRuntimeState,
    };

    use super::{
        ArtifactService, SubtitleArtifactStatus, add_webvtt_time_map, ass_to_webvtt,
        decode_subtitle, filter_webvtt_range, parse_sidecar_suffix, shift_webvtt, srt_to_webvtt,
        subtitle_candidates_for_source,
        subtitle_font_attachment_requests,
    };
    use crate::config::AppConfig;
    use crate::library::record::MediaSourceRecord;
    use crate::media_runtime::service::MediaRuntimeService;
    use crate::media_runtime::subtitle::{
        SubtitleArtifactBackend, SubtitleExtractionRequest, SubtitleFontAttachmentExtractionRequest,
    };
    use crate::persistence::assembly::DatastoreAssembly;
    use crate::persistence::migrations::MigrationMode;
    use crate::persistence::sql::blocking::wait_for_sql;
    use crate::persistence::sql::runtime::{SqlArg, SqlExec, SqlRuntime};

    fn artifact_service(config: &AppConfig) -> Result<ArtifactService> {
        let datastore = wait_for_sql(DatastoreAssembly::connect(
            config.datastore_config(MigrationMode::Apply)?,
        ))?;
        ArtifactService::new(config, datastore.artifact_store())
    }

    fn artifact_service_with_subtitle_backend(
        config: &AppConfig,
        backend: Arc<dyn SubtitleArtifactBackend>,
    ) -> Result<ArtifactService> {
        let datastore = wait_for_sql(DatastoreAssembly::connect(
            config.datastore_config(MigrationMode::Apply)?,
        ))?;
        let media_runtime = MediaRuntimeService::builder(config)
            .with_subtitle_backend(backend)
            .build();
        ArtifactService::with_media_runtime(config, &media_runtime, datastore.artifact_store())
    }

    #[derive(Debug, Default)]
    struct RecordingSubtitleBackend {
        font_requests: Mutex<Vec<SubtitleFontAttachmentExtractionRequest>>,
    }

    impl RecordingSubtitleBackend {
        fn font_requests(&self) -> Vec<SubtitleFontAttachmentExtractionRequest> {
            self.font_requests.lock().expect("mutex poisoned").clone()
        }
    }

    impl SubtitleArtifactBackend for RecordingSubtitleBackend {
        fn status(&self) -> MediaBackendStatus {
            MediaBackendStatus {
                state: MediaRuntimeState::Ready,
                backend_kind: MediaBackendKind::RustInProcess,
                binary_path: None,
                version: Some("test".to_string()),
                hardware_acceleration: MediaHardwareAcceleration::None,
                capabilities: MediaBackendCapabilities {
                    can_extract_embedded_text_subtitles: true,
                    ..MediaBackendCapabilities::default()
                },
                last_error_summary: None,
            }
        }

        fn extract_embedded_text_to_webvtt(
            &self,
            _request: &SubtitleExtractionRequest,
        ) -> Result<()> {
            Ok(())
        }

        fn extract_embedded_font_attachments(
            &self,
            request: &SubtitleFontAttachmentExtractionRequest,
        ) -> Result<()> {
            self.font_requests
                .lock()
                .expect("mutex poisoned")
                .push(request.clone());
            for attachment in &request.attachments {
                if let Some(parent) = attachment.output_path().parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(attachment.output_path(), b"font")?;
            }
            Ok(())
        }
    }

    fn technical_details_with_attachments(
        attachment_tracks: Vec<MediaAttachmentTrack>,
    ) -> MediaSourceTechnicalDetails {
        MediaSourceTechnicalDetails {
            duration_ms: None,
            container: None,
            video_codec: Some("h264".to_string()),
            video_profile: None,
            video_level: None,
            video_bit_depth: None,
            video_ref_frames: None,
            video_is_interlaced: None,
            video_rotation_degrees: None,
            video_sample_aspect_ratio: None,
            video_display_aspect_ratio: None,
            video_is_anamorphic: None,
            video_chroma_subsampling: None,
            video_color_range: None,
            video_color_range_type: None,
            video_color_space: None,
            video_color_transfer: None,
            video_color_primaries: None,
            video_dovi_profile: None,
            video_dovi_level: None,
            video_dovi_bl_signal_compatibility_id: None,
            width: None,
            height: None,
            frame_rate: None,
            bitrate_bps: None,
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            attachment_tracks,
            chapters: Vec::new(),
        }
    }

    fn media_source_record(path: String) -> MediaSourceRecord {
        MediaSourceRecord {
            id: MediaSourceId::new(),
            library_root_id: LibraryId::new(),
            owner_kind: None,
            owner_id: None,
            path,
            relative_path: "Movie.mkv".to_string(),
            display_name: "Movie".to_string(),
            file_size_bytes: 5,
            modified_at_ms: 1,
            source_signature_scheme: "test".to_string(),
            source_signature_value: "sig".to_string(),
            file_signature: "fingerprint".to_string(),
            availability: MediaSourceAvailability::Available,
            probe_status: MediaSourceProbeStatus::Ready,
            probe_error: None,
            technical_details_json: None,
            created_at_ms: 1,
            updated_at_ms: 1,
            last_seen_at_ms: 1,
            unavailable_at_ms: None,
        }
    }

    #[test]
    fn parse_sidecar_suffix_extracts_language_and_flags() {
        let parsed = parse_sidecar_suffix("en.forced.sdh");
        assert_eq!(parsed.language.as_deref(), Some("en"));
        assert!(parsed.is_forced);
        assert!(parsed.is_sdh);
    }

    #[test]
    fn shift_webvtt_moves_cues_to_the_lease_origin() {
        let shifted = shift_webvtt(
            "WEBVTT\n\n00:10:00.000 --> 00:10:05.000\nHello\n\n",
            600_000,
        );
        assert!(shifted.contains("00:00:00.000 --> 00:00:05.000"));
    }

    #[test]
    fn filter_webvtt_range_keeps_only_overlapping_cues() {
        let filtered = filter_webvtt_range(
            "WEBVTT\n\n00:00:05.000 --> 00:00:07.000\nEarly\n\n00:00:30.000 --> 00:00:35.000 align:start\nMiddle\n\n00:01:00.000 --> 00:01:05.000\nLate\n\n",
            30_000..60_000,
        );

        assert!(filtered.contains("Middle"));
        assert!(filtered.contains("00:00:30.000 --> 00:00:35.000 align:start"));
        assert!(!filtered.contains("Early"));
        assert!(!filtered.contains("Late"));
    }

    #[test]
    fn add_webvtt_time_map_inserts_jellyfin_hls_map_once() {
        let mapped = add_webvtt_time_map("WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nHello\n");

        assert!(mapped.contains("X-TIMESTAMP-MAP=MPEGTS:900000,LOCAL:00:00:00.000"));
        assert_eq!(mapped.matches("X-TIMESTAMP-MAP=").count(), 1);
        assert_eq!(add_webvtt_time_map(&mapped), mapped);
    }

    #[test]
    fn srt_conversion_keeps_cues_apart_and_keeps_numbers_that_are_spoken() {
        let converted = srt_to_webvtt(
            "\u{feff}1\n0:00:01,000 --> 0:00:02,000\n{\\an8}How many?\n\n2\n00:00:03,000 --> 00:00:04,000\n42\n\n\n3\n00:00:05,000 --> 00:00:06,000\nFirst\n\nSecond\n",
        );
        assert_eq!(
            converted,
            "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nHow many?\n\n00:00:03.000 --> 00:00:04.000\n42\n\n00:00:05.000 --> 00:00:06.000\nFirst\nSecond\n"
        );

        let resumed = shift_webvtt(&converted, 2_500);
        assert!(!resumed.contains("How many?"));
        assert!(resumed.contains("00:00:00.500 --> 00:00:01.500\n42"));
        assert!(resumed.contains("First\nSecond"));
    }

    #[test]
    fn subtitles_are_read_in_the_encoding_they_were_saved_in() {
        let western = "Voilà, le garçon était déjà là. Où êtes-vous allé, chérie ?\r\n";
        let russian = "Привет, как дела? Мы давно тебя ждали, заходи скорее.\r\n";
        for (text, encoding) in [
            (western, encoding_rs::WINDOWS_1252),
            (russian, encoding_rs::WINDOWS_1251),
            (russian, encoding_rs::UTF_8),
        ] {
            let (bytes, _, _) = encoding.encode(text);
            assert_eq!(decode_subtitle(&bytes), text.replace("\r\n", "\n"));
        }
        let utf16 = [0xff, 0xfe]
            .into_iter()
            .chain(western.encode_utf16().flat_map(u16::to_le_bytes))
            .collect::<Vec<_>>();
        assert_eq!(decode_subtitle(&utf16), western.replace("\r\n", "\n"));
    }

    #[test]
    fn ass_conversion_strips_styling() {
        let converted = ass_to_webvtt(
            "[Events]\nDialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,{\\i1}Hello\\Nworld",
        );
        assert!(converted.contains("00:00:01.000 --> 00:00:03.000"));
        assert!(converted.contains("Hello\nworld"));
    }

    #[test]
    fn subtitle_candidates_include_embedded_and_sidecar_tracks() -> Result<()> {
        let temp = tempdir()?;
        let media_path = temp.path().join("Movie.mkv");
        std::fs::write(&media_path, b"video")?;
        std::fs::write(
            temp.path().join("Movie.en.srt"),
            "1\n00:00:01,000 --> 00:00:02,000\nHi\n",
        )?;
        let source = MediaSourceRecord {
            id: MediaSourceId::new(),
            library_root_id: volt_model::identity::ids::LibraryId::new(),
            owner_kind: None,
            owner_id: None,
            path: media_path.display().to_string(),
            relative_path: "Movie.mkv".to_string(),
            display_name: "Movie".to_string(),
            file_size_bytes: 5,
            modified_at_ms: 1,
            source_signature_scheme: "test".to_string(),
            source_signature_value: "sig".to_string(),
            file_signature: "fingerprint".to_string(),
            availability: MediaSourceAvailability::Available,
            probe_status: MediaSourceProbeStatus::Ready,
            probe_error: None,
            technical_details_json: None,
            created_at_ms: 1,
            updated_at_ms: 1,
            last_seen_at_ms: 1,
            unavailable_at_ms: None,
        };
        let details = MediaSourceTechnicalDetails {
            duration_ms: None,
            container: None,
            video_codec: None,
            video_profile: None,
            video_level: None,
            video_bit_depth: None,
            video_ref_frames: None,
            video_is_interlaced: None,
            video_rotation_degrees: None,
            video_sample_aspect_ratio: None,
            video_display_aspect_ratio: None,
            video_is_anamorphic: None,
            video_chroma_subsampling: None,
            video_color_range: None,
            video_color_range_type: None,
            video_color_space: None,
            video_color_transfer: None,
            video_color_primaries: None,
            video_dovi_profile: None,
            video_dovi_level: None,
            video_dovi_bl_signal_compatibility_id: None,
            width: None,
            height: None,
            frame_rate: None,
            bitrate_bps: None,
            audio_tracks: Vec::new(),
            subtitle_tracks: vec![MediaSubtitleTrack {
                stream_index: 2,
                codec: Some("subrip".to_string()),
                language: Some("eng".to_string()),
                is_default: true,
                is_forced: false,
                is_sdh: false,
                title: Some("English".to_string()),
                delivery_kind: SubtitleDeliveryKind::EmbeddedText,
            }],
            attachment_tracks: Vec::new(),
            chapters: Vec::new(),
        };
        let candidates = subtitle_candidates_for_source(&source, &details)?;
        assert_eq!(candidates.len(), 2);
        assert_eq!(candidates[0].stream_index, 2);
        assert!(candidates[1].stream_index >= 1_000_000);
        Ok(())
    }

    #[test]
    fn subtitle_font_attachment_requests_sanitize_names_and_skip_non_fonts() -> Result<()> {
        let temp = tempdir()?;
        let fonts_dir = temp.path().join("fonts");
        let details = technical_details_with_attachments(vec![
            MediaAttachmentTrack {
                stream_index: 5,
                codec: Some("ttf".to_string()),
                codec_tag: None,
                file_name: Some("Fonts/Arial.ttf".to_string()),
                mime_type: Some("application/x-truetype-font".to_string()),
                comment: None,
                attached_picture: false,
            },
            MediaAttachmentTrack {
                stream_index: 6,
                codec: Some("otf".to_string()),
                codec_tag: None,
                file_name: Some("..\\Fancy.otf".to_string()),
                mime_type: Some("font/otf".to_string()),
                comment: None,
                attached_picture: false,
            },
            MediaAttachmentTrack {
                stream_index: 7,
                codec: Some("mjpeg".to_string()),
                codec_tag: None,
                file_name: Some("cover.jpg".to_string()),
                mime_type: Some("image/jpeg".to_string()),
                comment: None,
                attached_picture: true,
            },
        ]);

        let requests = subtitle_font_attachment_requests(&details, &fonts_dir);

        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].stream_index, 5);
        assert_eq!(requests[0].output_path, fonts_dir.join("Arial.ttf"));
        assert_eq!(requests[1].stream_index, 6);
        assert_eq!(requests[1].output_path, fonts_dir.join("Fancy.otf"));
        Ok(())
    }

    #[test]
    fn ensure_subtitle_font_attachments_extracts_missing_fonts_once() -> Result<()> {
        let temp = tempdir()?;
        let media_path = temp.path().join("Movie.mkv");
        std::fs::write(&media_path, b"video")?;
        let mut config = AppConfig::default();
        config.database_path = temp.path().join("volt.sqlite3");
        config.subtitle_artifacts_dir = temp.path().join("subtitles");
        let backend = Arc::new(RecordingSubtitleBackend::default());
        let service = artifact_service_with_subtitle_backend(&config, backend.clone())?;
        let source = media_source_record(media_path.display().to_string());
        let details = technical_details_with_attachments(vec![MediaAttachmentTrack {
            stream_index: 5,
            codec: Some("ttf".to_string()),
            codec_tag: None,
            file_name: Some("Fonts/Arial.ttf".to_string()),
            mime_type: Some("application/x-truetype-font".to_string()),
            comment: None,
            attached_picture: false,
        }]);

        let fonts_dir = service
            .ensure_subtitle_font_attachments(&source, &details)?
            .expect("font attachments should produce a fonts directory");
        let cached_font_path = fonts_dir.join("Arial.ttf");

        assert!(cached_font_path.is_file());
        assert_eq!(backend.font_requests().len(), 1);
        service.ensure_subtitle_font_attachments(&source, &details)?;
        assert_eq!(backend.font_requests().len(), 1);
        Ok(())
    }

    #[test]
    fn new_service_uses_expected_paths() -> Result<()> {
        let temp = tempdir()?;
        let mut config = AppConfig::default();
        config.database_path = temp.path().join("volt.sqlite3");
        let service = artifact_service(&config)?;
        assert!(service.subtitles_root_dir.ends_with("subtitles"));
        Ok(())
    }

    #[test]
    fn cleanup_orphaned_source_directories_removes_unreferenced_artifact_dirs() -> Result<()> {
        let temp = tempdir()?;
        let database_path = temp.path().join("volt.sqlite3");

        let orphan_media_source_id = MediaSourceId::new();
        let subtitle_artifacts_dir = temp.path().join("subtitles");
        let orphan_dir = subtitle_artifacts_dir.join(orphan_media_source_id.to_string());
        std::fs::create_dir_all(&orphan_dir)?;
        std::fs::write(orphan_dir.join("1.vtt"), "WEBVTT\n")?;

        let mut config = AppConfig::default();
        config.database_path = database_path;
        config.subtitle_artifacts_dir = subtitle_artifacts_dir;
        let service = artifact_service(&config)?;

        service.cleanup_orphaned_source_directories()?;

        assert!(!orphan_dir.exists());
        Ok(())
    }

    /// Extracts only once the test lets it, and refuses stream 4.
    #[derive(Debug)]
    struct GatedSubtitleBackend {
        gate: Mutex<Receiver<()>>,
        extracted: Mutex<Vec<u32>>,
    }

    impl SubtitleArtifactBackend for GatedSubtitleBackend {
        fn status(&self) -> MediaBackendStatus {
            RecordingSubtitleBackend::default().status()
        }

        fn extract_embedded_text_to_webvtt(
            &self,
            request: &SubtitleExtractionRequest,
        ) -> Result<()> {
            self.gate.lock().expect("mutex poisoned").recv()?;
            self.extracted
                .lock()
                .expect("mutex poisoned")
                .push(request.stream_index);
            anyhow::ensure!(request.stream_index != 4, "unreadable track");
            std::fs::write(request.output_path(), "WEBVTT\n")?;
            Ok(())
        }

        fn extract_embedded_font_attachments(
            &self,
            _request: &SubtitleFontAttachmentExtractionRequest,
        ) -> Result<()> {
            Ok(())
        }
    }

    #[test]
    fn asking_for_a_pending_subtitle_extracts_the_file_once_with_that_track_first() -> Result<()> {
        let temp = tempdir()?;
        let mut config = AppConfig::default();
        config.database_path = temp.path().join("volt.sqlite3");
        config.subtitle_artifacts_dir = temp.path().join("subtitles");
        let (open_gate, gate) = channel();
        let backend = Arc::new(GatedSubtitleBackend {
            gate: Mutex::new(gate),
            extracted: Mutex::default(),
        });
        let service = artifact_service_with_subtitle_backend(&config, backend.clone())?;

        let source = media_source_record(temp.path().join("Movie.mkv").display().to_string());
        std::fs::write(&source.path, b"video")?;
        seed_corrupted_seek_artifact(
            &service,
            source.library_root_id,
            source.id,
            source.path.clone(),
            temp.path().display().to_string(),
        )?;
        let mut details = technical_details_with_attachments(Vec::new());
        details.subtitle_tracks = [2, 3, 4]
            .map(|stream_index| MediaSubtitleTrack {
                stream_index,
                codec: Some("subrip".to_string()),
                language: Some("eng".to_string()),
                is_default: false,
                is_forced: false,
                is_sdh: false,
                title: None,
                delivery_kind: SubtitleDeliveryKind::EmbeddedText,
            })
            .to_vec();
        service.subtitle_tracks_for_source(&source, &details)?;

        assert!(service.subtitle_is_being_prepared(source.id, 3)?);
        assert!(service.subtitle_is_being_prepared(source.id, 2)?);
        assert!(!service.subtitle_is_being_prepared(source.id, 99)?);
        for _ in 0..3 {
            open_gate.send(())?;
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        while !service
            .subtitles_in_progress
            .lock()
            .expect("mutex poisoned")
            .is_empty()
        {
            assert!(Instant::now() < deadline, "extraction never finished");
            std::thread::sleep(Duration::from_millis(5));
        }

        assert_eq!(
            *backend.extracted.lock().expect("mutex poisoned"),
            [3, 2, 4]
        );
        for stream_index in [2, 3, 4] {
            assert!(!service.subtitle_is_being_prepared(source.id, stream_index)?);
        }
        let status = |stream_index| -> Result<_> {
            Ok(service
                .load_record(source.id, stream_index)?
                .map(|record| record.status))
        };
        assert_eq!(status(3)?, Some(SubtitleArtifactStatus::Ready));
        assert_eq!(status(4)?, Some(SubtitleArtifactStatus::Failed));
        Ok(())
    }

    #[test]
    fn corrupted_seek_artifact_json_defaults_to_empty_points() -> Result<()> {
        let temp = tempdir()?;
        let database_path = temp.path().join("volt.sqlite3");

        let library_root_id = LibraryId::new();
        let media_source_id = MediaSourceId::new();
        let mut config = AppConfig::default();
        config.database_path = database_path;
        let service = artifact_service(&config)?;
        seed_corrupted_seek_artifact(
            &service,
            library_root_id,
            media_source_id,
            temp.path().join("Movie.mkv").display().to_string(),
            temp.path().display().to_string(),
        )?;
        let record = service
            .load_seek_record(media_source_id)?
            .expect("seek artifact row should exist");

        assert!(record.seek_points_ms.is_empty());
        assert_eq!(record.first_keyframe_ms, Some(1_000));
        Ok(())
    }

    fn seed_corrupted_seek_artifact(
        service: &ArtifactService,
        library_root_id: LibraryId,
        media_source_id: MediaSourceId,
        media_path: String,
        root_path: String,
    ) -> Result<()> {
        service
            .store
            .run_in_transaction("seed_corrupted_seek_artifact", move |tx| {
                let media_path = media_path.clone();
                let root_path = root_path.clone();
                Box::pin(async move {
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "INSERT INTO library_roots (library_root_id, name, path, created_at_ms)
                     VALUES ({}, 'Test', {}, 1)",
                        &[
                            SqlArg::Text(library_root_id.to_string()),
                            SqlArg::Text(root_path),
                        ],
                    )
                    .await?;
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "INSERT INTO media_sources (
                        media_source_id,
                        library_root_id,
                        owner_kind,
                        owner_id,
                        absolute_path,
                        relative_path,
                        display_name,
                        file_size_bytes,
                        modified_at_ms,
                        source_signature_scheme,
                        source_signature_value,
                        file_signature,
                        availability_status,
                        probe_status,
                        probe_error,
                        technical_details_json,
                        duration_ms,
                        container,
                        video_codec,
                        video_profile,
                        video_level,
                        video_bit_depth,
                        video_chroma_subsampling,
                        width,
                        height,
                        frame_rate,
                        bitrate_bps,
                        audio_tracks_json,
                        subtitle_tracks_json,
                        created_at_ms,
                        updated_at_ms,
                        last_seen_at_ms,
                        unavailable_at_ms
                    )
                    VALUES (
                        {}, {}, NULL, NULL, {}, 'Movie.mkv', 'Movie', 1, 1, 'test', 'sig-1',
                        'sig-1', 'available', 'ready', NULL, NULL, NULL, 'matroska', 'h264',
                        NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, '[]', '[]', 1, 1, 1, NULL
                    )",
                        &[
                            SqlArg::Text(media_source_id.to_string()),
                            SqlArg::Text(library_root_id.to_string()),
                            SqlArg::Text(media_path),
                        ],
                    )
                    .await?;
                    SqlRuntime::execute(
                        SqlExec::Tx(tx),
                        "INSERT INTO seek_artifacts (
                        media_source_id,
                        source_revision,
                        container,
                        status,
                        seek_points_ms_json,
                        first_keyframe_ms,
                        last_keyframe_ms,
                        max_keyframe_gap_ms,
                        failure_summary,
                        updated_at_ms,
                        failed_at_ms
                    )
                    VALUES ({}, {}, {}, 'ready', {}, {}, {}, {}, NULL, {}, NULL)",
                        &[
                            SqlArg::Text(media_source_id.to_string()),
                            SqlArg::Text("sig-1".to_string()),
                            SqlArg::Text("matroska".to_string()),
                            SqlArg::Text("{ not valid json".to_string()),
                            SqlArg::I64(1_000),
                            SqlArg::I64(2_000),
                            SqlArg::I64(1_000),
                            SqlArg::I64(42),
                        ],
                    )
                    .await?;
                    Ok(())
                })
            })
    }
}
