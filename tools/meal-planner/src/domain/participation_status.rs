//! Distinguishes missing configuration from an explicit arrangement.

use super::{MealArrangement, ParticipationSource};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParticipationStatus {
    Unconfigured,
    Configured {
        arrangement: MealArrangement,
        source: ParticipationSource,
    },
}
