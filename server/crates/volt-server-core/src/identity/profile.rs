use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgeGroup {
    #[default]
    Adult,
    OlderTeen,
    YoungerTeen,
    Kid,
}

impl AgeGroup {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Adult => "adult",
            Self::OlderTeen => "older_teen",
            Self::YoungerTeen => "younger_teen",
            Self::Kid => "kid",
        }
    }
    pub fn parse(value: &str) -> anyhow::Result<Self> {
        match value {
            "adult" => Ok(Self::Adult),
            "older_teen" => Ok(Self::OlderTeen),
            "younger_teen" => Ok(Self::YoungerTeen),
            "kid" => Ok(Self::Kid),
            _ => anyhow::bail!("invalid age group"),
        }
    }
    pub fn allows(self, rating: Option<&str>) -> bool {
        ViewingRule::from(self).allows(rating)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewingRule {
    pub maximum: Option<u8>,
    pub hide_unrated: bool,
}

impl From<AgeGroup> for ViewingRule {
    fn from(group: AgeGroup) -> Self {
        let maximum = match group {
            AgeGroup::Adult => None,
            AgeGroup::OlderTeen => Some(15),
            AgeGroup::YoungerTeen => Some(12),
            AgeGroup::Kid => Some(8),
        };
        Self {
            maximum,
            hide_unrated: maximum.is_some(),
        }
    }
}

impl ViewingRule {
    pub fn unrestricted(self) -> bool {
        self.maximum.is_none() && !self.hide_unrated
    }
    pub fn allows(self, rating: Option<&str>) -> bool {
        match rating.and_then(rating_age) {
            Some(age) => self.maximum.is_none_or(|max| age <= max),
            None => !self.hide_unrated,
        }
    }
}
/// Conservative viewing thresholds, not assertions about local legal admission rules.
/// Unknown labels fail closed for restricted profiles.
pub fn rating_age(rating: &str) -> Option<u8> {
    let rating = rating.trim().to_ascii_uppercase();
    match rating.as_str() {
        "U" | "G" | "TV-G" | "TV-Y" | "ALL" | "0" => Some(0),
        "TV-Y7" | "TV-Y7-FV" | "7" | "7+" => Some(7),
        "PG" | "TV-PG" => Some(8),
        "12" | "12A" | "12+" => Some(12),
        "PG-13" | "13" | "13+" => Some(13),
        "TV-14" | "14" | "14+" => Some(14),
        "15" | "15+" => Some(15),
        "16" | "16+" => Some(16),
        "R" | "NC-17" | "TV-MA" | "18" | "18+" | "R18" => Some(18),
        _ => None,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileSettings {
    pub age_group: AgeGroup,
    pub pin_enabled: bool,
    pub rule: ViewingRule,
}

pub enum PinChange {
    Keep,
    Set(String),
    Remove,
}

#[derive(Debug, Clone, Copy, Error)]
pub enum ProfileError {
    #[error("Enter your account PIN to continue.")]
    PinRequired,
    #[error("That PIN is incorrect. Please try again.")]
    IncorrectPin,
    #[error("Too many incorrect PIN attempts. Try again in five minutes.")]
    PinLocked,
    #[error("Choose a PIN with 4 to 6 digits.")]
    InvalidPin,
    #[error("This title is not available for this account's age group.")]
    ContentRestricted,
}
impl ProfileError {
    pub fn code(self) -> &'static str {
        match self {
            Self::PinRequired => "PIN_REQUIRED",
            Self::IncorrectPin => "INCORRECT_PIN",
            Self::PinLocked => "PIN_LOCKED",
            Self::InvalidPin => "INVALID_PIN",
            Self::ContentRestricted => "CONTENT_RESTRICTED",
        }
    }
}
