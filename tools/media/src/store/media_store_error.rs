//! MediaStoreError type.

use super::*;

/// Failures returned by the media SQLite store.
#[derive(Debug, thiserror::Error)]
pub enum MediaStoreError {
    #[error("media record was not found")]
    NotFound,
    #[error("media profile cannot be moved to a different family")]
    ProfileFamilyMismatch,
    #[error("invalid media data: {0}")]
    Invalid(String),
    #[error("media storage failed: {0}")]
    Storage(String),
    #[error("media serialization failed: {0}")]
    Serialization(String),
    #[error("pending provider authorization was not found or was already consumed")]
    PendingNotFound,
    #[error("pending provider authorization has expired")]
    PendingExpired,
}
