use volt_model::playback::session::PlaybackSession;

#[derive(Debug, Default)]
pub struct PlaybackCoordinator {
    current: Option<PlaybackSession>,
}

impl PlaybackCoordinator {
    pub fn current(&self) -> Option<&PlaybackSession> {
        self.current.as_ref()
    }
}
