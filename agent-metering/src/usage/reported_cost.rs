//! ReportedCost domain type.

use super::*;

/// Provider-reported monetary cost, retained separately from calculated cost.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportedCost {
    /// Currency in integer micro-units (1 USD = 1,000,000 micros).
    pub amount_micros: u64,
    pub currency: String,
}

impl ReportedCost {
    pub fn new(amount_micros: u64, currency: impl Into<String>) -> Result<Self, UsageRecordError> {
        let currency = currency.into();
        if currency.len() != 3 || !currency.bytes().all(|byte| byte.is_ascii_uppercase()) {
            return Err(UsageRecordError::InvalidCurrency);
        }
        Ok(Self {
            amount_micros,
            currency,
        })
    }
}
