pub mod model;
pub mod runtime;
pub mod service;
pub(crate) mod store;

/// Players report every few seconds, also while paused; browsers slow a hidden tab down to
/// once a minute. After this long without a word the device is off or its tab is closed, so
/// nobody is watching. The session itself stays open for longer, so that it can carry on.
pub(crate) const SILENT_AFTER_MS: u64 = 75_000;
