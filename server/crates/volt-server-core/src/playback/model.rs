#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaybackDecision {
    pub media_id: String,
    pub requires_transcode: bool,
}
