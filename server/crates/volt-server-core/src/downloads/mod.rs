//! Files for watching on a phone or tablet without the server: who asked for what, and
//! the conversions that make a file fit the device.

mod service;
mod store;

pub use service::{OfflineDownloadService, PreparedFile};
pub(crate) use service::PrepareRequest;
pub(crate) use store::OfflineDownloadRecord;
