//! PricingError domain type.

use super::*;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PricingError {
    #[error("pricing provider and model must not be empty")]
    EmptyModelIdentity,
    #[error("pricing version must not be empty")]
    EmptyVersion,
    #[error("currency must be a three-letter uppercase code")]
    InvalidCurrency,
    #[error("pricing effective_until must be later than effective_from")]
    InvalidEffectiveRange,
    #[error("pricing must define at least one billable rate")]
    NoRates,
    #[error("cost calculation overflowed the supported integer range")]
    Overflow,
    #[error("cached input or reasoning tokens exceed their parent token dimension")]
    InconsistentUsage,
    #[error("pricing does not apply to this usage record")]
    PricingDoesNotApply,
}
