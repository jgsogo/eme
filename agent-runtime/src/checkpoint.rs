//! Runtime checkpoint snapshots and the persistence boundary.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use std::sync::Arc;
use uuid::Uuid;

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

/// Persists runtime snapshots without coupling the runtime to a storage backend.
#[async_trait]
pub trait CheckpointSink: Send + Sync {
    async fn save_checkpoint(&self, checkpoint: RuntimeCheckpoint) -> Result<(), String>;
}

/// Cloneable, trusted capability for writing checkpoints.
#[derive(Clone)]
pub struct CheckpointAccess(Arc<dyn CheckpointSink>);

impl CheckpointAccess {
    pub fn new(sink: Arc<dyn CheckpointSink>) -> Self {
        Self(sink)
    }

    pub async fn save(&self, checkpoint: RuntimeCheckpoint) -> Result<(), String> {
        self.0.save_checkpoint(checkpoint).await
    }
}

impl std::fmt::Debug for CheckpointAccess {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CheckpointAccess")
            .finish_non_exhaustive()
    }
}

impl PartialEq for CheckpointAccess {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for CheckpointAccess {}
