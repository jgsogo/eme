//! Runtime checkpoint snapshots and the persistence boundary.

mod checkpoint_access;
mod checkpoint_sink;
mod runtime_checkpoint;

pub use checkpoint_access::CheckpointAccess;
pub use checkpoint_sink::CheckpointSink;
pub use runtime_checkpoint::RuntimeCheckpoint;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use std::sync::Arc;
use uuid::Uuid;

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
