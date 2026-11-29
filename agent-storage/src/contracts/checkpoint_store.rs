//! Durable checkpoint storage contract.
use super::{ExecutionCheckpoint, StorageError};
use async_trait::async_trait;
use uuid::Uuid;

/// Persists execution checkpoints, keyed by run and monotonically increasing
/// revision. Implementations reject revision regressions and conflicting writes.
#[async_trait]
pub trait CheckpointStore: Send + Sync {
    async fn save_checkpoint(&self, checkpoint: ExecutionCheckpoint) -> Result<(), StorageError>;
    async fn get_checkpoint(
        &self,
        run_id: Uuid,
    ) -> Result<Option<ExecutionCheckpoint>, StorageError>;
}
