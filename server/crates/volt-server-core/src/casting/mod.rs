//! Casting to Chromecast devices from the server.
//!
//! The usual web "Cast" button only exists in Chrome, and only on HTTPS pages, so
//! it is missing on the plain-HTTP address most home servers use and on every
//! iPhone. The server is on the same network as the TV, so it talks to the
//! Chromecast itself: any browser or app can start and control a cast, and it keeps
//! playing (and saving progress) when the phone goes to sleep.
//!
//! Volt uses Google's Default Media Receiver, which needs no developer
//! registration.

pub mod device;
pub mod discovery;
pub mod player;
pub mod protocol;
#[cfg(any(test, feature = "cast-simulator"))]
pub mod simulator;

pub use device::CastDevice;
pub use discovery::{CastDirectory, CastSettings};
pub use player::{CastCommand, CastHandle, CastMedia, CastPhase, CastStatus, CastSubtitle};
pub use crate::playback::service::CHROMECAST_FAMILY;
