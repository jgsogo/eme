//! ModelPricing domain type.

use super::*;

/// Rates are currency micro-units per one million resource units.
/// A missing rate means that the dimension is not priced, not that it is free.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelPricing {
    pub provider: String,
    pub model: String,
    pub version: String,
    pub currency: String,
    pub effective_from: DateTime<Utc>,
    pub effective_until: Option<DateTime<Utc>>,
    pub rates_per_million: BTreeMap<String, Option<u64>>,
}

impl ModelPricing {
    pub fn applies_to(&self, usage: &UsageRecord) -> bool {
        self.provider == usage.provider
            && self.model == usage.model
            && usage.occurred_at >= self.effective_from
            && self
                .effective_until
                .is_none_or(|until| usage.occurred_at < until)
    }

    pub fn overlaps(&self, other: &Self) -> bool {
        self.provider == other.provider
            && self.model == other.model
            && !self
                .effective_until
                .is_some_and(|until| until <= other.effective_from)
            && !other
                .effective_until
                .is_some_and(|until| until <= self.effective_from)
    }

    pub fn validate(&self) -> Result<(), PricingError> {
        if self.provider.trim().is_empty() || self.model.trim().is_empty() {
            return Err(PricingError::EmptyModelIdentity);
        }
        if self.version.trim().is_empty() {
            return Err(PricingError::EmptyVersion);
        }
        if self.currency.len() != 3 || !self.currency.bytes().all(|byte| byte.is_ascii_uppercase())
        {
            return Err(PricingError::InvalidCurrency);
        }
        if self
            .effective_until
            .is_some_and(|until| until <= self.effective_from)
        {
            return Err(PricingError::InvalidEffectiveRange);
        }
        if !self.rates_per_million.values().any(|rate| rate.is_some()) {
            return Err(PricingError::NoRates);
        }
        Ok(())
    }
}
