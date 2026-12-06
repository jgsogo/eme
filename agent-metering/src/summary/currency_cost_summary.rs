//! CurrencyCostSummary domain type.

use super::*;

/// Cost totals retain the source of every amount.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CurrencyCostSummary {
    pub total_micros: u64,
    pub provider_reported_micros: u64,
    pub calculated_micros: u64,
    pub estimated_micros: u64,
    pub partial_invocations: u64,
    pub unavailable_invocations: u64,
}
