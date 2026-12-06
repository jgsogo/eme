//! CostEstimate domain type.

use super::*;

/// A reproducible cost calculation in integer currency micro-units.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CostEstimate {
    pub amount_micros: u64,
    pub currency: String,
    pub pricing_version: String,
    pub status: CostStatus,
    pub origin: CostOrigin,
    pub contains_estimated_usage: bool,
}

impl CostEstimate {
    /// Converts provider-reported cost without replacing or mutating the raw record.
    pub fn from_reported(cost: &ReportedCost) -> Self {
        Self {
            amount_micros: cost.amount_micros,
            currency: cost.currency.clone(),
            pricing_version: "provider".into(),
            status: CostStatus::Complete,
            origin: CostOrigin::ProviderReported,
            contains_estimated_usage: false,
        }
    }
}
