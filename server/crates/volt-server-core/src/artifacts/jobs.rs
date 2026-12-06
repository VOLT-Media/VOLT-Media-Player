use std::sync::Arc;

use anyhow::Result;
use serde_json::json;
use volt_model::jobs::{JobConcurrencyPolicy, JobOwner, JobOwnerKind, JobSchedule};

use crate::artifacts::service::ArtifactService;
use crate::jobs::model::{JobExecutionOutcome, JobRegistration};
use crate::jobs::registry::{JobExecutor, RegisteredJob};
use crate::jobs::service::JobRunContext;

pub const DERIVE_PENDING_SUBTITLES_JOB_ID: &str = "artifacts.derive_pending_subtitles";
pub const DERIVE_PENDING_SEEK_ARTIFACTS_JOB_ID: &str = "artifacts.derive_pending_seek_artifacts";
pub const DERIVE_PENDING_TRICKPLAY_ARTIFACTS_JOB_ID: &str =
    "artifacts.derive_pending_trickplay_artifacts";

pub fn register_derive_pending_subtitles_job(artifacts: ArtifactService) -> RegisteredJob {
    let mut registration = JobRegistration::new(
        DERIVE_PENDING_SUBTITLES_JOB_ID,
        "Derive Pending Subtitle Artifacts",
        JobOwner {
            kind: JobOwnerKind::FirstParty,
            owner_id: "volt-core".to_string(),
            family_key: "artifacts.derive_pending_subtitles".to_string(),
        },
        JobSchedule::Manual,
    );
    registration.description = Some(
        "Extracts embedded text subtitles and normalizes sidecar subtitles into WebVTT artifacts."
            .to_string(),
    );
    registration.timeout_secs = Some(3600);
    registration.supports_cancellation = false;
    registration.concurrency_policy = JobConcurrencyPolicy::Singleton;
    RegisteredJob {
        registration,
        executor: Arc::new(DerivePendingSubtitlesExecutor { artifacts }),
    }
}

pub fn register_derive_pending_seek_artifacts_job(artifacts: ArtifactService) -> RegisteredJob {
    let mut registration = JobRegistration::new(
        DERIVE_PENDING_SEEK_ARTIFACTS_JOB_ID,
        "Derive Pending Seek Artifacts",
        JobOwner {
            kind: JobOwnerKind::FirstParty,
            owner_id: "volt-core".to_string(),
            family_key: "artifacts.derive_pending_seek_artifacts".to_string(),
        },
        JobSchedule::Manual,
    );
    registration.description =
        Some("Extracts keyframe-aligned seek maps for eligible video sources.".to_string());
    registration.timeout_secs = Some(3600);
    registration.supports_cancellation = false;
    registration.concurrency_policy = JobConcurrencyPolicy::Singleton;
    RegisteredJob {
        registration,
        executor: Arc::new(DerivePendingSeekArtifactsExecutor { artifacts }),
    }
}

pub fn register_derive_pending_trickplay_artifacts_job(
    artifacts: ArtifactService,
) -> RegisteredJob {
    let mut registration = JobRegistration::new(
        DERIVE_PENDING_TRICKPLAY_ARTIFACTS_JOB_ID,
        "Derive Pending Trickplay Artifacts",
        JobOwner {
            kind: JobOwnerKind::FirstParty,
            owner_id: "volt-core".to_string(),
            family_key: "artifacts.derive_pending_trickplay_artifacts".to_string(),
        },
        JobSchedule::Manual,
    );
    registration.description = Some(
        "Generates Jellyfin-compatible trickplay JPEG tile sheets for eligible video sources."
            .to_string(),
    );
    registration.timeout_secs = Some(3600);
    registration.supports_cancellation = false;
    registration.concurrency_policy = JobConcurrencyPolicy::Singleton;
    RegisteredJob {
        registration,
        executor: Arc::new(DerivePendingTrickplayArtifactsExecutor { artifacts }),
    }
}

#[derive(Debug)]
struct DerivePendingSubtitlesExecutor {
    artifacts: ArtifactService,
}

impl JobExecutor for DerivePendingSubtitlesExecutor {
    fn execute(&self, _context: &JobRunContext) -> Result<JobExecutionOutcome> {
        let report = self.artifacts.derive_pending_subtitles(64)?;
        Ok(JobExecutionOutcome::succeeded(json!({
            "message": "subtitle artifact pass completed",
            "attemptedTracks": report.attempted_tracks,
            "readyTracks": report.ready_tracks,
            "failedTracks": report.failed_tracks,
            "lastMediaSourceId": report.last_media_source_id.map(|id| id.to_string()),
        })))
    }
}

#[derive(Debug)]
struct DerivePendingSeekArtifactsExecutor {
    artifacts: ArtifactService,
}

impl JobExecutor for DerivePendingSeekArtifactsExecutor {
    fn execute(&self, _context: &JobRunContext) -> Result<JobExecutionOutcome> {
        let report = self.artifacts.derive_pending_seek_artifacts(64)?;
        Ok(JobExecutionOutcome::succeeded(json!({
            "message": "seek artifact pass completed",
            "attemptedSources": report.attempted_sources,
            "readySources": report.ready_sources,
            "failedSources": report.failed_sources,
            "lastMediaSourceId": report.last_media_source_id.map(|id| id.to_string()),
        })))
    }
}

#[derive(Debug)]
struct DerivePendingTrickplayArtifactsExecutor {
    artifacts: ArtifactService,
}

impl JobExecutor for DerivePendingTrickplayArtifactsExecutor {
    fn execute(&self, _context: &JobRunContext) -> Result<JobExecutionOutcome> {
        let report = self.artifacts.derive_pending_trickplay_artifacts(64)?;
        Ok(JobExecutionOutcome::succeeded(json!({
            "message": "trickplay artifact pass completed",
            "attemptedSources": report.attempted_sources,
            "readySources": report.ready_sources,
            "failedSources": report.failed_sources,
            "lastMediaSourceId": report.last_media_source_id.map(|id| id.to_string()),
        })))
    }
}
