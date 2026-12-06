use std::fmt::Debug;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use volt_model::media_runtime::MediaBackendStatus;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeekArtifactRequest {
    pub source_path: PathBuf,
}

impl SeekArtifactRequest {
    pub fn source_path(&self) -> &Path {
        self.source_path.as_path()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeekArtifactOutput {
    pub seek_points_ms: Vec<u64>,
    pub first_keyframe_ms: Option<u64>,
    pub last_keyframe_ms: Option<u64>,
    pub max_keyframe_gap_ms: Option<u64>,
}

pub trait SeekArtifactBackend: Debug + Send + Sync {
    fn status(&self) -> MediaBackendStatus;
    fn validate_status(&self) -> MediaBackendStatus {
        self.status()
    }
    fn derive_seek_artifact(&self, request: &SeekArtifactRequest) -> Result<SeekArtifactOutput>;
}

impl<T> SeekArtifactBackend for Arc<T>
where
    T: SeekArtifactBackend + ?Sized,
{
    fn status(&self) -> MediaBackendStatus {
        self.as_ref().status()
    }

    fn validate_status(&self) -> MediaBackendStatus {
        self.as_ref().validate_status()
    }

    fn derive_seek_artifact(&self, request: &SeekArtifactRequest) -> Result<SeekArtifactOutput> {
        self.as_ref().derive_seek_artifact(request)
    }
}
