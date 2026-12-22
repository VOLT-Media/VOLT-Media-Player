use std::sync::Arc;

use parking_lot::RwLock;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use volt_model::media_runtime::{
    HardwareAccelerationStatus, MediaRuntimeState, MediaRuntimeStatus,
};

use crate::config::AppConfig;
use crate::media_runtime::hardware::HardwareAccelerationService;
use crate::media_runtime::probe::MediaProbeBackend;
use crate::media_runtime::process::{
    default_probe_backend, default_seek_backend, default_stream_backend, default_subtitle_backend,
    default_trickplay_backend, derive_overall_runtime_state, validated_at_ms,
};
use crate::media_runtime::seek::SeekArtifactBackend;
use crate::media_runtime::stream::StreamWorkerBackend;
use crate::media_runtime::subtitle::SubtitleArtifactBackend;
use crate::media_runtime::trickplay::TrickplayArtifactBackend;

#[derive(Debug, Clone)]
pub struct MediaRuntimeService {
    inner: Arc<MediaRuntimeInner>,
}

#[derive(Debug)]
struct MediaRuntimeInner {
    probe_backend: Arc<dyn MediaProbeBackend>,
    seek_backend: Arc<dyn SeekArtifactBackend>,
    subtitle_backend: Arc<dyn SubtitleArtifactBackend>,
    trickplay_backend: Arc<dyn TrickplayArtifactBackend>,
    stream_backend: Arc<dyn StreamWorkerBackend>,
    hardware_acceleration: HardwareAccelerationService,
    status: RwLock<MediaRuntimeStatus>,
}

#[derive(Debug, Clone)]
pub struct MediaRuntimeBuilder {
    config: AppConfig,
    probe_backend: Option<Arc<dyn MediaProbeBackend>>,
    seek_backend: Option<Arc<dyn SeekArtifactBackend>>,
    subtitle_backend: Option<Arc<dyn SubtitleArtifactBackend>>,
    trickplay_backend: Option<Arc<dyn TrickplayArtifactBackend>>,
    stream_backend: Option<Arc<dyn StreamWorkerBackend>>,
    hardware_acceleration: Option<HardwareAccelerationService>,
}

impl MediaRuntimeService {
    pub fn builder(config: &AppConfig) -> MediaRuntimeBuilder {
        MediaRuntimeBuilder {
            config: config.clone(),
            probe_backend: None,
            seek_backend: None,
            subtitle_backend: None,
            trickplay_backend: None,
            stream_backend: None,
            hardware_acceleration: None,
        }
    }

    pub fn from_config(config: &AppConfig) -> Self {
        Self::builder(config).build()
    }

    pub fn status(&self) -> MediaRuntimeStatus {
        self.inner.status.read().clone()
    }

    pub fn validate(&self) -> MediaRuntimeStatus {
        let status = self.compute_status();
        *self.inner.status.write() = status.clone();
        status
    }

    pub fn probe_backend(&self) -> Arc<dyn MediaProbeBackend> {
        Arc::clone(&self.inner.probe_backend)
    }

    pub fn subtitle_backend(&self) -> Arc<dyn SubtitleArtifactBackend> {
        Arc::clone(&self.inner.subtitle_backend)
    }

    pub fn seek_backend(&self) -> Arc<dyn SeekArtifactBackend> {
        Arc::clone(&self.inner.seek_backend)
    }

    pub fn trickplay_backend(&self) -> Arc<dyn TrickplayArtifactBackend> {
        Arc::clone(&self.inner.trickplay_backend)
    }

    pub fn stream_backend(&self) -> Arc<dyn StreamWorkerBackend> {
        Arc::clone(&self.inner.stream_backend)
    }

    pub fn hardware_acceleration(&self) -> HardwareAccelerationService {
        self.inner.hardware_acceleration.clone()
    }

    pub fn hardware_acceleration_status(&self) -> HardwareAccelerationStatus {
        self.inner.hardware_acceleration.status()
    }

    pub fn spawn_background_tasks(&self, _shutdown: watch::Receiver<bool>) -> Vec<JoinHandle<()>> {
        let hardware = self.inner.hardware_acceleration.clone();
        vec![tokio::task::spawn_blocking(move || {
            let _ = hardware.startup_validate_now();
        })]
    }
}

impl MediaRuntimeBuilder {
    pub fn with_probe_backend(mut self, backend: Arc<dyn MediaProbeBackend>) -> Self {
        self.probe_backend = Some(backend);
        self
    }

    pub fn with_subtitle_backend(mut self, backend: Arc<dyn SubtitleArtifactBackend>) -> Self {
        self.subtitle_backend = Some(backend);
        self
    }

    pub fn with_seek_backend(mut self, backend: Arc<dyn SeekArtifactBackend>) -> Self {
        self.seek_backend = Some(backend);
        self
    }

    pub fn with_trickplay_backend(mut self, backend: Arc<dyn TrickplayArtifactBackend>) -> Self {
        self.trickplay_backend = Some(backend);
        self
    }

    pub fn with_stream_backend(mut self, backend: Arc<dyn StreamWorkerBackend>) -> Self {
        self.stream_backend = Some(backend);
        self
    }

    pub fn with_hardware_acceleration(
        mut self,
        hardware_acceleration: HardwareAccelerationService,
    ) -> Self {
        self.hardware_acceleration = Some(hardware_acceleration);
        self
    }

    pub fn build(self) -> MediaRuntimeService {
        let probe_backend = self
            .probe_backend
            .unwrap_or_else(|| default_probe_backend(&self.config));
        let subtitle_backend = self
            .subtitle_backend
            .unwrap_or_else(|| default_subtitle_backend(&self.config));
        let seek_backend = self
            .seek_backend
            .unwrap_or_else(|| default_seek_backend(&self.config));
        let trickplay_backend = self
            .trickplay_backend
            .unwrap_or_else(|| default_trickplay_backend(&self.config));
        let stream_backend = self
            .stream_backend
            .unwrap_or_else(|| default_stream_backend(&self.config));
        let hardware_acceleration = self
            .hardware_acceleration
            .unwrap_or_else(|| HardwareAccelerationService::from_config(&self.config));

        let status = compute_status(
            probe_backend.as_ref(),
            subtitle_backend.as_ref(),
            stream_backend.as_ref(),
            false,
        );
        if status.probe.state != MediaRuntimeState::Ready
            || status.stream_worker.state != MediaRuntimeState::Ready
        {
            tracing::warn!(
                ffprobe = status.probe.last_error_summary.as_deref().unwrap_or("ready"),
                ffmpeg = status.stream_worker.last_error_summary.as_deref().unwrap_or("ready"),
                "FFmpeg is not ready: new files stay out of the libraries and videos cannot be converted until FFmpeg and FFprobe are installed"
            );
        }

        MediaRuntimeService {
            inner: Arc::new(MediaRuntimeInner {
                probe_backend,
                seek_backend,
                subtitle_backend,
                trickplay_backend,
                stream_backend,
                hardware_acceleration,
                status: RwLock::new(status),
            }),
        }
    }
}

impl MediaRuntimeService {
    fn compute_status(&self) -> MediaRuntimeStatus {
        compute_status(
            self.inner.probe_backend.as_ref(),
            self.inner.subtitle_backend.as_ref(),
            self.inner.stream_backend.as_ref(),
            true,
        )
    }
}

fn compute_status(
    probe_backend: &dyn MediaProbeBackend,
    subtitle_backend: &dyn SubtitleArtifactBackend,
    stream_backend: &dyn StreamWorkerBackend,
    validate: bool,
) -> MediaRuntimeStatus {
    let probe = if validate {
        probe_backend.validate_status()
    } else {
        probe_backend.status()
    };
    let subtitle_artifacts = if validate {
        subtitle_backend.validate_status()
    } else {
        subtitle_backend.status()
    };
    let stream_worker = if validate {
        stream_backend.validate_status()
    } else {
        stream_backend.status()
    };
    MediaRuntimeStatus {
        state: derive_overall_runtime_state(&probe, &subtitle_artifacts, &stream_worker),
        last_validated_at_ms: validated_at_ms(),
        probe,
        subtitle_artifacts,
        stream_worker,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use anyhow::{Result, bail};
    use volt_model::library::MediaSourceTechnicalDetails;
    use volt_model::media_runtime::{
        MediaBackendCapabilities, MediaBackendKind, MediaBackendStatus, MediaRuntimeState,
    };

    use super::MediaRuntimeService;
    use crate::config::AppConfig;
    use crate::media_runtime::probe::MediaProbeBackend;

    #[derive(Debug)]
    struct StubProbeBackend;

    impl MediaProbeBackend for StubProbeBackend {
        fn status(&self) -> MediaBackendStatus {
            MediaBackendStatus {
                state: MediaRuntimeState::Ready,
                backend_kind: MediaBackendKind::RustInProcess,
                binary_path: None,
                version: Some("stub".to_string()),
                hardware_acceleration: volt_model::media_runtime::MediaHardwareAcceleration::None,
                capabilities: MediaBackendCapabilities {
                    can_probe_sources: true,
                    ..MediaBackendCapabilities::default()
                },
                last_error_summary: None,
            }
        }

        fn probe(&self, _path: &str) -> Result<MediaSourceTechnicalDetails> {
            bail!("unused in this test")
        }
    }

    #[test]
    fn builder_accepts_custom_probe_backends() {
        let config = AppConfig::default();
        let runtime = MediaRuntimeService::builder(&config)
            .with_probe_backend(Arc::new(StubProbeBackend))
            .build();

        let status = runtime.status();
        assert_eq!(status.probe.backend_kind, MediaBackendKind::RustInProcess);
        assert!(status.probe.capabilities.can_probe_sources);
    }
}
