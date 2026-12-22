use anyhow::Result;
use volt_model::library::MediaSourceTechnicalDetails;

/// The program that reads media files isn't on this computer, so no file can be
/// read. Says nothing about the file it was asked about.
#[derive(Debug, thiserror::Error)]
#[error("FFprobe, which VOLT uses to read media files, was not found on this computer")]
pub struct MediaToolMissing;

pub trait MediaSourceProber: Clone + Send + Sync + std::fmt::Debug {
    fn probe(&self, path: &str) -> Result<MediaSourceTechnicalDetails>;
}
