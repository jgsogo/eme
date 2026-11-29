//! Versioned execution checkpoint representation.

/// A checkpoint captures a host-defined execution boundary. Its payload is opaque
/// to storage and must be validated by the runtime before it is used for resume.
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExecutionCheckpoint {
    pub run_id: Uuid,
    /// Monotonically increasing revision for this run.
    pub revision: u64,
    /// Version of the checkpoint payload contract.
    pub schema_version: u32,
    /// Identifies the execution boundary represented by this checkpoint.
    pub boundary: String,
    /// Serialized, host-defined state. Storage treats it as opaque data.
    pub payload: serde_json::Value,
    pub created_at: DateTime<Utc>,
}

impl ExecutionCheckpoint {
    pub fn validate(&self) -> Result<(), String> {
        if self.revision == 0 {
            return Err("checkpoint revision must be greater than zero".into());
        }
        if self.schema_version == 0 {
            return Err("checkpoint schema_version must be greater than zero".into());
        }
        if self.boundary.trim().is_empty() {
            return Err("checkpoint boundary must not be empty".into());
        }
        Ok(())
    }
}
