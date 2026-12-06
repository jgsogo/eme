//! CheckpointSink type.

use super::*;

/// Persists runtime snapshots without coupling the runtime to a storage backend.
#[async_trait]
pub trait CheckpointSink: Send + Sync {
    async fn save_checkpoint(&self, checkpoint: RuntimeCheckpoint) -> Result<(), String>;
}
