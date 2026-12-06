//! Lifecycle state of an external provider connection.
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalConnectionStatus {
    Active,
    Broken,
    Revoked,
}
