#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscodePlan {
    pub ffmpeg_args: Vec<String>,
}
