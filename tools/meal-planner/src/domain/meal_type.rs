//! Meal categories supported by the planner.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MealType {
    Lunch,
    Dinner,
}

impl MealType {
    pub const ALL: [Self; 2] = [Self::Lunch, Self::Dinner];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Lunch => "lunch",
            Self::Dinner => "dinner",
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "lunch" => Some(Self::Lunch),
            "dinner" => Some(Self::Dinner),
            _ => None,
        }
    }
}
