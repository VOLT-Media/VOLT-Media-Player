use serde::{Deserialize, Serialize};
use uuid::Uuid;

macro_rules! typed_uuid {
    ($name:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub struct $name(pub Uuid);

        impl $name {
            pub fn new() -> Self {
                Self(Uuid::now_v7())
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                self.0.fmt(f)
            }
        }

        impl std::str::FromStr for $name {
            type Err = uuid::Error;

            fn from_str(value: &str) -> Result<Self, Self::Err> {
                Ok(Self(Uuid::parse_str(value)?))
            }
        }
    };
}

typed_uuid!(UserId);
typed_uuid!(SessionId);
typed_uuid!(DeviceId);
typed_uuid!(LibraryId);
typed_uuid!(MovieId);
typed_uuid!(SeriesId);
typed_uuid!(SeasonId);
typed_uuid!(EpisodeId);
typed_uuid!(MediaSourceId);
typed_uuid!(IngestCandidateId);
typed_uuid!(PlaybackSessionId);
typed_uuid!(PlaybackGrantId);
typed_uuid!(PlaylistId);
typed_uuid!(PlaylistItemId);
typed_uuid!(CollectionId);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PlaybackDecisionId(pub String);

impl PlaybackDecisionId {
    pub fn new() -> Self {
        Self(generate_opaque_id())
    }
}

impl Default for PlaybackDecisionId {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Display for PlaybackDecisionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::str::FromStr for PlaybackDecisionId {
    type Err = std::io::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        parse_opaque_id(value).map(Self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StreamLeaseId(pub String);

impl StreamLeaseId {
    pub fn new() -> Self {
        Self(generate_opaque_id())
    }
}

impl Default for StreamLeaseId {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Display for StreamLeaseId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::str::FromStr for StreamLeaseId {
    type Err = std::io::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        parse_opaque_id(value).map(Self)
    }
}

fn generate_opaque_id() -> String {
    format!("{}{}", Uuid::now_v7().simple(), Uuid::now_v7().simple())
}

fn parse_opaque_id(value: &str) -> Result<String, std::io::Error> {
    let trimmed = value.trim();
    if trimmed.len() < 16
        || !trimmed
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid opaque id",
        ));
    }
    Ok(trimmed.to_string())
}
