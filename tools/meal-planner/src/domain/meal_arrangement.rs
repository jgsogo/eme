//! Explicit arrangement for a meal.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MealArrangement {
    Home,
    School,
    Away,
    NotParticipating,
}

impl MealArrangement {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::School => "school",
            Self::Away => "away",
            Self::NotParticipating => "not_participating",
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "home" => Some(Self::Home),
            "school" => Some(Self::School),
            "away" => Some(Self::Away),
            "not_participating" => Some(Self::NotParticipating),
            _ => None,
        }
    }
}
