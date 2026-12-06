//! CheckpointAccess type.

use super::*;

/// Cloneable, trusted capability for writing checkpoints.
#[derive(Clone)]
pub struct CheckpointAccess(pub(super) Arc<dyn CheckpointSink>);

impl CheckpointAccess {
    pub fn new(sink: Arc<dyn CheckpointSink>) -> Self {
        Self(sink)
    }

    pub async fn save(&self, checkpoint: RuntimeCheckpoint) -> Result<(), String> {
        self.0.save_checkpoint(checkpoint).await
    }
}
