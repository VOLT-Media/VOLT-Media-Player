use std::fmt::Debug;
use std::sync::Arc;

use anyhow::Result;
use volt_model::library::MediaSourceTechnicalDetails;
use volt_model::media_runtime::MediaBackendStatus;

use crate::library::probe::port::MediaSourceProber;

pub trait MediaProbeBackend: Debug + Send + Sync {
    fn status(&self) -> MediaBackendStatus;
    fn validate_status(&self) -> MediaBackendStatus {
        self.status()
    }
    fn probe(&self, path: &str) -> Result<MediaSourceTechnicalDetails>;
}

impl MediaSourceProber for Arc<dyn MediaProbeBackend> {
    fn probe(&self, path: &str) -> Result<MediaSourceTechnicalDetails> {
        self.as_ref().probe(path)
    }
}
