use anyhow::Result;

use crate::library::model::{
    LibraryRoot, LibraryWalkProgress, LibraryWalkSummary, ScannedMediaFile,
};

pub trait LibraryScanSink {
    fn push_batch(&mut self, batch: Vec<ScannedMediaFile>) -> Result<()>;

    fn report_progress(&mut self, progress: &LibraryWalkProgress) -> Result<()>;

    fn is_cancel_requested(&mut self) -> Result<bool> {
        Ok(false)
    }
}

pub trait LibraryScanner: Clone + Send + Sync + std::fmt::Debug {
    fn walk_root(
        &self,
        root: &LibraryRoot,
        sink: &mut dyn LibraryScanSink,
    ) -> Result<LibraryWalkSummary>;
}
