use std::fmt::Debug;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use volt_model::media_runtime::MediaBackendStatus;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtitleExtractionRequest {
    pub source_path: PathBuf,
    pub stream_index: u32,
    pub output_path: PathBuf,
}

impl SubtitleExtractionRequest {
    pub fn source_path(&self) -> &Path {
        self.source_path.as_path()
    }

    pub fn output_path(&self) -> &Path {
        self.output_path.as_path()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtitleFontAttachment {
    pub stream_index: u32,
    pub output_path: PathBuf,
}

impl SubtitleFontAttachment {
    pub fn output_path(&self) -> &Path {
        self.output_path.as_path()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtitleFontAttachmentExtractionRequest {
    pub source_path: PathBuf,
    pub attachments: Vec<SubtitleFontAttachment>,
    pub has_video_or_audio_streams: bool,
}

impl SubtitleFontAttachmentExtractionRequest {
    pub fn source_path(&self) -> &Path {
        self.source_path.as_path()
    }
}

pub trait SubtitleArtifactBackend: Debug + Send + Sync {
    fn status(&self) -> MediaBackendStatus;
    fn validate_status(&self) -> MediaBackendStatus {
        self.status()
    }
    fn extract_embedded_text_to_webvtt(&self, request: &SubtitleExtractionRequest) -> Result<()>;
    fn extract_embedded_font_attachments(
        &self,
        request: &SubtitleFontAttachmentExtractionRequest,
    ) -> Result<()>;
}

impl<T> SubtitleArtifactBackend for Arc<T>
where
    T: SubtitleArtifactBackend + ?Sized,
{
    fn status(&self) -> MediaBackendStatus {
        self.as_ref().status()
    }

    fn validate_status(&self) -> MediaBackendStatus {
        self.as_ref().validate_status()
    }

    fn extract_embedded_text_to_webvtt(&self, request: &SubtitleExtractionRequest) -> Result<()> {
        self.as_ref().extract_embedded_text_to_webvtt(request)
    }

    fn extract_embedded_font_attachments(
        &self,
        request: &SubtitleFontAttachmentExtractionRequest,
    ) -> Result<()> {
        self.as_ref().extract_embedded_font_attachments(request)
    }
}
