//! DimensionUsageSummary domain type.

use super::*;

/// Totals for one normalized resource dimension.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DimensionUsageSummary {
    pub reported: u64,
    pub estimated: u64,
    pub unavailable_invocations: u64,
}
