//! MeteredValue domain type.

use super::*;

/// A resource quantity together with the provenance of that quantity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "source", content = "value", rename_all = "snake_case")]
pub enum MeteredValue {
    /// Explicitly reported by the provider.
    Reported(u64),
    /// Calculated by the platform or estimated from available information.
    Estimated(u64),
    /// The provider did not report this dimension, or it could not be derived.
    Unavailable,
}

impl MeteredValue {
    pub fn value(self) -> Option<u64> {
        match self {
            Self::Reported(value) | Self::Estimated(value) => Some(value),
            Self::Unavailable => None,
        }
    }

    pub fn is_estimated(self) -> bool {
        matches!(self, Self::Estimated(_))
    }
}
