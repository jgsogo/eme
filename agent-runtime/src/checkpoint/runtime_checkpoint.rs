//! RuntimeCheckpoint type.

use super::*;

/// A snapshot captured at a safe execution boundary.
#[derive(Debug, Clone)]
pub struct RuntimeCheckpoint {
    pub run_id: Uuid,
    pub revision: u64,
    pub schema_version: u32,
    pub boundary: String,
    pub payload: serde_json::Value,
    pub created_at: DateTime<Utc>,
}
