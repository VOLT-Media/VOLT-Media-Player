use std::sync::Once;

use tempfile::{TempDir, tempdir};

static INIT_TRACING: Once = Once::new();

pub fn temp_workspace() -> TempDir {
    tempdir().expect("temp dir")
}

pub fn init_tracing() {
    INIT_TRACING.call_once(|| {
        let _ = tracing_subscriber::fmt()
            .with_env_filter("info")
            .with_test_writer()
            .try_init();
    });
}
pub mod plugin;
