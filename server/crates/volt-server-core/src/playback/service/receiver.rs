//! Streams that a TV fetches by itself.
//!
//! With AirPlay and Chromecast the TV downloads the video, not the browser or app
//! that chose it. The TV has no Volt sign-in and no approved-client token, so it is
//! given `/media/receivers/{lease}` URLs. The lease id in them is random, belongs to
//! one title for one viewer, and stops working when playback ends, the viewer signs
//! out, or their access changes. Only leases started for such a TV answer there.
//!
//! Jellyfin apps are in the same position: they sign in with a token of their own, are
//! not approved Volt clients, and hand the address to a video player that sends nothing.
use serde_json::Value;
use volt_model::playback::model::{PlaybackProfile, PlaybackSubtitleTrackOption};
use volt_model::playback::session::StreamDeliveryUrls;

/// `browser_family` of the profile Volt uses for a Chromecast.
pub const CHROMECAST_FAMILY: &str = "chromecast";

/// `browser_family` of the profile Volt uses for Jellyfin apps.
pub const JELLYFIN_FAMILY: &str = "Jellyfin";

const DECISION_KEY: &str = "receiver";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReceiverAccess {
    /// Only the Volt client itself plays the stream.
    None,
    /// The client plays it and may hand it to an AirPlay screen at any moment.
    AirPlay,
    /// The server started it on a Chromecast.
    Chromecast,
    /// A Jellyfin app plays it.
    Jellyfin,
}

impl ReceiverAccess {
    pub(super) fn for_profile(profile: &PlaybackProfile) -> Self {
        if profile.browser_family.eq_ignore_ascii_case(CHROMECAST_FAMILY) {
            Self::Chromecast
        } else if profile.browser_family == JELLYFIN_FAMILY {
            Self::Jellyfin
        } else if profile.supports_air_play == Some(true) {
            Self::AirPlay
        } else {
            Self::None
        }
    }

    pub(super) fn from_decision_json(decision_json: &str) -> Self {
        let value = serde_json::from_str::<Value>(decision_json).unwrap_or_default();
        match value.get(DECISION_KEY).and_then(Value::as_str) {
            Some("airplay") => Self::AirPlay,
            Some("chromecast") => Self::Chromecast,
            Some("jellyfin") => Self::Jellyfin,
            _ => Self::None,
        }
    }

    pub(super) fn record(self, decision: &mut Value) {
        let name = match self {
            Self::None => return,
            Self::AirPlay => "airplay",
            Self::Chromecast => "chromecast",
            Self::Jellyfin => "jellyfin",
        };
        decision[DECISION_KEY] = Value::String(name.to_string());
    }

    pub(super) fn allowed(self) -> bool {
        self != Self::None
    }

    pub(super) fn is_cast(self) -> bool {
        self == Self::Chromecast
    }

    pub(super) fn delivery(self, urls: StreamDeliveryUrls) -> StreamDeliveryUrls {
        StreamDeliveryUrls {
            file_url: urls.file_url.map(|url| self.url(url)),
            master_manifest_url: urls.master_manifest_url.map(|url| self.url(url)),
            variant_manifest_url: urls.variant_manifest_url.map(|url| self.url(url)),
        }
    }

    pub(super) fn subtitle_tracks(
        self,
        mut tracks: Vec<PlaybackSubtitleTrackOption>,
    ) -> Vec<PlaybackSubtitleTrackOption> {
        for track in &mut tracks {
            track.delivery_url = track.delivery_url.take().map(|url| self.url(url));
        }
        tracks
    }

    fn url(self, url: String) -> String {
        if self.allowed() {
            url.replacen("/media/leases/", "/media/receivers/", 1)
        } else {
            url
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_receiver_leases_get_receiver_urls() {
        let urls = || StreamDeliveryUrls {
            file_url: Some("/media/leases/abc/file".into()),
            master_manifest_url: None,
            variant_manifest_url: None,
        };
        assert_eq!(
            ReceiverAccess::None.delivery(urls()).file_url.as_deref(),
            Some("/media/leases/abc/file")
        );
        assert_eq!(
            ReceiverAccess::AirPlay.delivery(urls()).file_url.as_deref(),
            Some("/media/receivers/abc/file")
        );
    }

    #[test]
    fn access_survives_the_stored_decision() {
        for access in [
            ReceiverAccess::None,
            ReceiverAccess::AirPlay,
            ReceiverAccess::Chromecast,
            ReceiverAccess::Jellyfin,
        ] {
            let mut decision = serde_json::json!({ "id": "x" });
            access.record(&mut decision);
            assert_eq!(
                ReceiverAccess::from_decision_json(&decision.to_string()),
                access
            );
        }
        assert!(!ReceiverAccess::from_decision_json("not json").allowed());
    }
}
