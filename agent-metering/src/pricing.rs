//! Versioned model pricing and deterministic integer cost calculation.

mod cost_estimate;
mod cost_origin;
mod cost_status;
mod model_pricing;
mod pricing_error;

pub use cost_estimate::CostEstimate;
pub use cost_origin::CostOrigin;
pub use cost_status::CostStatus;
pub use model_pricing::ModelPricing;
pub use pricing_error::PricingError;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use thiserror::Error;

use crate::{ReportedCost, UsageRecord};

const UNITS_PER_MILLION: u128 = 1_000_000;

/// Calculates cost using one immutable pricing version. Unknown or unpriced
/// dimensions make the result partial; estimated quantities remain marked.
pub fn calculate_cost(
    usage: &UsageRecord,
    pricing: &ModelPricing,
) -> Result<CostEstimate, PricingError> {
    pricing.validate()?;
    if !pricing.applies_to(usage) {
        return Err(PricingError::PricingDoesNotApply);
    }

    let mut amount = 0_u128;
    let mut complete = true;
    let mut contains_estimated_usage = false;
    let mut priced_dimensions = 0_usize;

    // Cached input is a subset of input_tokens; reasoning tokens are a
    // subset of output_tokens. Subtract those subsets before applying the
    // standard rates, then bill them using their dedicated rates.
    let cached_input = usage
        .usage
        .get(crate::UsageDimensions::CACHED_INPUT_TOKENS)
        .value();
    let reasoning = usage
        .usage
        .get(crate::UsageDimensions::REASONING_TOKENS)
        .value();

    for (name, quantity) in usage.usage.iter() {
        let Some(rate) = pricing.rates_per_million.get(name).copied().flatten() else {
            complete = false;
            continue;
        };
        let Some(mut value) = quantity.value() else {
            complete = false;
            continue;
        };
        if name == crate::UsageDimensions::INPUT_TOKENS {
            if let Some(cached) = cached_input {
                value = value
                    .checked_sub(cached)
                    .ok_or(PricingError::InconsistentUsage)?;
            }
        } else if name == crate::UsageDimensions::OUTPUT_TOKENS
            && let Some(reasoning) = reasoning
        {
            value = value
                .checked_sub(reasoning)
                .ok_or(PricingError::InconsistentUsage)?;
        }
        contains_estimated_usage |= quantity.is_estimated();
        let dimension_cost = u128::from(value)
            .checked_mul(u128::from(rate))
            .ok_or(PricingError::Overflow)?
            / UNITS_PER_MILLION;
        amount = amount
            .checked_add(dimension_cost)
            .ok_or(PricingError::Overflow)?;
        priced_dimensions += 1;
    }

    let status = if priced_dimensions == 0 {
        CostStatus::Unavailable
    } else if complete {
        CostStatus::Complete
    } else {
        CostStatus::Partial
    };
    Ok(CostEstimate {
        amount_micros: u64::try_from(amount).map_err(|_| PricingError::Overflow)?,
        currency: pricing.currency.clone(),
        pricing_version: pricing.version.clone(),
        status,
        origin: if contains_estimated_usage {
            CostOrigin::Estimated
        } else {
            CostOrigin::Calculated
        },
        contains_estimated_usage,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{InvocationOutcome, MeteredValue, UsageDimensions};
    use uuid::Uuid;

    fn usage(dimensions: UsageDimensions) -> UsageRecord {
        UsageRecord::new(
            Uuid::from_u128(1),
            Uuid::from_u128(2),
            1,
            "assistant",
            Some("user-1".into()),
            "openai",
            "gpt-test",
            InvocationOutcome::Succeeded,
            dimensions,
            DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z")
                .unwrap()
                .with_timezone(&Utc),
        )
        .unwrap()
    }

    fn pricing() -> ModelPricing {
        ModelPricing {
            provider: "openai".into(),
            model: "gpt-test".into(),
            version: "2026-01".into(),
            currency: "USD".into(),
            effective_from: DateTime::parse_from_rfc3339("2025-12-01T00:00:00Z")
                .unwrap()
                .with_timezone(&Utc),
            effective_until: None,
            rates_per_million: BTreeMap::from([
                (UsageDimensions::INPUT_TOKENS.into(), Some(2_000_000)),
                (UsageDimensions::OUTPUT_TOKENS.into(), Some(8_000_000)),
                (UsageDimensions::CACHED_INPUT_TOKENS.into(), Some(500_000)),
                (UsageDimensions::REASONING_TOKENS.into(), Some(8_000_000)),
            ]),
        }
    }

    #[test]
    fn calculates_cost_with_integer_arithmetic() {
        let record = usage(
            UsageDimensions::new()
                .with(UsageDimensions::INPUT_TOKENS, MeteredValue::Reported(1_000))
                .with(UsageDimensions::OUTPUT_TOKENS, MeteredValue::Reported(500)),
        );
        let cost = calculate_cost(&record, &pricing()).unwrap();
        assert_eq!(cost.amount_micros, 6_000);
        assert_eq!(cost.status, CostStatus::Partial);
        assert_eq!(cost.origin, CostOrigin::Calculated);
    }

    #[test]
    fn preserves_estimated_and_unavailable_usage_semantics() {
        let record = usage(
            UsageDimensions::new()
                .with(
                    UsageDimensions::INPUT_TOKENS,
                    MeteredValue::Estimated(1_000),
                )
                .with(UsageDimensions::OUTPUT_TOKENS, MeteredValue::Reported(0))
                .with(
                    UsageDimensions::CACHED_INPUT_TOKENS,
                    MeteredValue::Reported(0),
                )
                .with(UsageDimensions::REASONING_TOKENS, MeteredValue::Reported(0)),
        );
        let cost = calculate_cost(&record, &pricing()).unwrap();
        assert_eq!(cost.amount_micros, 2_000);
        assert_eq!(cost.status, CostStatus::Complete);
        assert_eq!(cost.origin, CostOrigin::Estimated);
        assert!(cost.contains_estimated_usage);
    }

    #[test]
    fn prices_cached_and_reasoning_subsets_without_double_counting() {
        let record = usage(
            UsageDimensions::new()
                .with(UsageDimensions::INPUT_TOKENS, MeteredValue::Reported(1_000))
                .with(UsageDimensions::OUTPUT_TOKENS, MeteredValue::Reported(600))
                .with(
                    UsageDimensions::CACHED_INPUT_TOKENS,
                    MeteredValue::Reported(400),
                )
                .with(
                    UsageDimensions::REASONING_TOKENS,
                    MeteredValue::Reported(100),
                ),
        );
        let mut price = pricing();
        price
            .rates_per_million
            .insert(UsageDimensions::REASONING_TOKENS.into(), Some(10_000_000));

        let cost = calculate_cost(&record, &price).unwrap();

        // 600 regular input * 2 + 400 cached input * 0.5
        // + 500 regular output * 8 + 100 reasoning * 10 = 6,400 micros.
        assert_eq!(cost.amount_micros, 6_400);
        assert_eq!(cost.status, CostStatus::Complete);
    }

    #[test]
    fn refuses_to_apply_a_different_model_price() {
        let record = usage(UsageDimensions::new());
        let mut price = pricing();
        price.model = "other-model".into();
        assert_eq!(
            calculate_cost(&record, &price),
            Err(PricingError::PricingDoesNotApply)
        );
    }

    #[test]
    fn missing_dimensions_are_not_silently_treated_as_zero() {
        let record = usage(
            UsageDimensions::new().with(UsageDimensions::INPUT_TOKENS, MeteredValue::Reported(10)),
        );
        let cost = calculate_cost(&record, &pricing()).unwrap();
        assert_eq!(cost.amount_micros, 20);
        assert_eq!(cost.status, CostStatus::Partial);
    }

    #[test]
    fn rejects_pricing_without_any_billable_rates() {
        let mut price = pricing();
        for rate in price.rates_per_million.values_mut() {
            *rate = None;
        }
        assert_eq!(price.validate(), Err(PricingError::NoRates));
    }

    #[test]
    fn provider_reported_cost_is_distinguished_from_calculated_cost() {
        let reported = ReportedCost::new(12_345, "USD").unwrap();
        let cost = CostEstimate::from_reported(&reported);
        assert_eq!(cost.origin, CostOrigin::ProviderReported);
        assert_eq!(cost.amount_micros, 12_345);
    }
}
