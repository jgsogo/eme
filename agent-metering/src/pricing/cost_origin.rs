//! CostOrigin domain type.

use super::*;

/// Explains where a monetary amount came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CostOrigin {
    ProviderReported,
    Calculated,
    Estimated,
}
