use anyhow::Result;
use volt_model::library::MediaSourceTechnicalDetails;

pub trait MediaSourceProber: Clone + Send + Sync + std::fmt::Debug {
    fn probe(&self, path: &str) -> Result<MediaSourceTechnicalDetails>;
}
