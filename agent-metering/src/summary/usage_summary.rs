//! UsageSummary domain type.

use super::*;

/// Run-level totals across all model invocations, retries, and fallbacks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageSummary {
    pub invocation_count: u64,
    pub succeeded_count: u64,
    pub failed_count: u64,
    pub timed_out_count: u64,
    pub cancelled_count: u64,
    pub incomplete_invocations: u64,
    pub unpriced_invocations: u64,
    pub dimensions: BTreeMap<String, DimensionUsageSummary>,
    pub costs: BTreeMap<String, CurrencyCostSummary>,
}
