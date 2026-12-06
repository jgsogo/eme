//! InvocationOutcome domain type.

use super::*;

/// Whether the provider invocation completed from the platform's perspective.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InvocationOutcome {
    Succeeded,
    Failed,
    TimedOut,
    Cancelled,
}
