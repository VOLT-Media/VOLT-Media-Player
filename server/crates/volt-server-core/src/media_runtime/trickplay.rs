use std::fmt::Debug;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use volt_model::media_runtime::MediaBackendStatus;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrickplayArtifactRequest {
    pub source_path: PathBuf,
    pub output_dir: PathBuf,
    pub width: u32,
    pub height: u32,
    pub tile_width: u32,
    pub tile_height: u32,
    pub interval_ms: u64,
    pub qscale: u8,
    pub expected_tile_count: u32,
    pub source_video_codec: Option<String>,
    pub source_video_bit_depth: Option<u32>,
}

impl TrickplayArtifactRequest {
    pub fn source_path(&self) -> &Path {
        self.source_path.as_path()
    }

    pub fn output_dir(&self) -> &Path {
        self.output_dir.as_path()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrickplayArtifactOutput {
    pub tile_count: u32,
}

pub trait TrickplayArtifactBackend: Debug + Send + Sync {
    fn status(&self) -> MediaBackendStatus;
    fn validate_status(&self) -> MediaBackendStatus {
        self.status()
    }
    fn derive_trickplay_artifact(
        &self,
        request: &TrickplayArtifactRequest,
    ) -> Result<TrickplayArtifactOutput>;
}

impl<T> TrickplayArtifactBackend for Arc<T>
where
    T: TrickplayArtifactBackend + ?Sized,
{
    fn status(&self) -> MediaBackendStatus {
        self.as_ref().status()
    }

    fn validate_status(&self) -> MediaBackendStatus {
        self.as_ref().validate_status()
    }

    fn derive_trickplay_artifact(
        &self,
        request: &TrickplayArtifactRequest,
    ) -> Result<TrickplayArtifactOutput> {
        self.as_ref().derive_trickplay_artifact(request)
    }
}
