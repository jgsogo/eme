//! UsageRecordError domain type.

use super::*;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum UsageRecordError {
    #[error("{0} attribution must not be empty")]
    EmptyAttribution(&'static str),
    #[error("currency must be a three-letter uppercase code")]
    InvalidCurrency,
}
